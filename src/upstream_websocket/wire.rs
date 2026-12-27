use super::*;
use crate::resources::memory::{Charge, Kind};

use futures_util::{SinkExt, StreamExt};
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncBufRead, AsyncRead, AsyncWrite, BufReader, ReadBuf};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::{
    Role, WebSocketConfig,
    frame::{FrameHeader, coding::OpCode},
};

pub(crate) fn message_max_bytes() -> usize {
    crate::runtime_settings::current().responses_ws_message_max_bytes
}

pub(super) trait WsIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T> WsIo for T where T: AsyncRead + AsyncWrite + Unpin + Send {}
pub(super) type BoxedIo = Box<dyn WsIo>;

// Tungstenite retains its peak read and write Vec capacities for the life of a
// socket. Keep read-ahead in a small outer BufReader capped at WS frame
// boundaries so we can reclaim codec buffers whenever a connection handled a
// medium/large (>=12 KiB) message or write batch, without rebuilding on tiny deltas.
pub(super) const FRAME_BUF_SIZE: usize = 2048;
pub(super) const READ_BUF_SIZE: usize = 2 * 1024;
const WRITE_BUF_SIZE: usize = 4 * 1024;
const RECLAIM_THRESHOLD: usize = 12 * 1024;

pub(super) fn ws_config() -> WebSocketConfig {
    let max = message_max_bytes();
    WebSocketConfig::default()
        .read_buffer_size(READ_BUF_SIZE)
        .write_buffer_size(WRITE_BUF_SIZE)
        .max_write_buffer_size(max.max(256 * 1024))
        .max_message_size(Some(max))
        .max_frame_size(Some(max))
}

// Tungstenite also uses this capacity as the maximum read size. Client uploads
// arrive in large frames, whereas upstream sockets mostly carry short deltas.
fn server_config() -> WebSocketConfig {
    ws_config().read_buffer_size(16 * 1024)
}

pub(super) struct FrameIo {
    io: BufReader<BoxedIo>,
    upgrade: Option<u32>,
    header: [u8; 14],
    filled: usize,
    remaining: u64,
    msg_bytes: usize,
    incoming: Charge,
    ws_read_dirty: bool,
    downstream: bool,
}

impl FrameIo {
    pub(super) fn new(io: BoxedIo, client: bool) -> Self {
        Self {
            io: BufReader::with_capacity(FRAME_BUF_SIZE, io),
            upgrade: client.then_some(0),
            header: [0; 14],
            filled: 0,
            remaining: 0,
            msg_bytes: 0,
            incoming: Charge::new(Kind::Work),
            ws_read_dirty: false,
            downstream: !client,
        }
    }
}

impl AsyncRead for FrameIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        dst: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        // Bypass the small BufReader for large frame bodies while stopping at
        // the exact frame boundary so codec reclamation never drops bytes.
        if this.remaining >= FRAME_BUF_SIZE as u64 && dst.remaining() >= FRAME_BUF_SIZE {
            let count = dst.remaining().min(this.remaining as usize);
            let mut frame = ReadBuf::new(dst.initialize_unfilled_to(count));
            std::task::ready!(Pin::new(&mut this.io).poll_read(cx, &mut frame))?;
            let read = frame.filled().len();
            this.remaining -= read as u64;
            if read > 0 {
                this.ws_read_dirty = true;
            }
            dst.advance(read);
            return Poll::Ready(Ok(()));
        }
        let input = std::task::ready!(Pin::new(&mut this.io).poll_fill_buf(cx))?;
        let mut n = input.len().min(dst.remaining());
        if let Some(tail) = &mut this.upgrade {
            // A 101 and the first WS frame may occupy the same TLS record.
            for (i, byte) in input[..n].iter().enumerate() {
                *tail = (*tail << 8) | u32::from(*byte);
                if *tail == u32::from_be_bytes(*b"\r\n\r\n") {
                    n = i + 1;
                    this.upgrade = None;
                    break;
                }
            }
        } else {
            if this.remaining == 0 {
                let old = this.filled;
                let take = n.min(this.header.len() - old);
                this.header[old..old + take].copy_from_slice(&input[..take]);
                this.filled += take;
                let mut cursor = io::Cursor::new(&this.header[..this.filled]);
                if let Some((header, len)) =
                    FrameHeader::parse(&mut cursor).map_err(io::Error::other)?
                {
                    if len > i64::MAX as u64
                        || header.len(len) != cursor.position() as usize
                        || (matches!(header.opcode, OpCode::Control(_)) && len > 125)
                    {
                        return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
                    }
                    if matches!(header.opcode, OpCode::Data(_)) {
                        let total = this
                            .msg_bytes
                            .saturating_add(usize::try_from(len).unwrap_or(usize::MAX));
                        if total > message_max_bytes() {
                            return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
                        }
                        // The server briefly owns both the wire buffer and the parsed request.
                        let growth =
                            total.saturating_sub(this.msg_bytes.max(crate::payload::CHUNK));
                        let bytes = if this.downstream {
                            growth.saturating_mul(2)
                        } else {
                            growth
                        };
                        if !this.incoming.try_grow(bytes) {
                            return Poll::Ready(Err(io::Error::other(
                                "WebSocket message exceeds node memory budget",
                            )));
                        }
                        this.msg_bytes = total;
                    }
                    this.remaining = len + cursor.position() - old as u64;
                    this.filled = 0;
                }
            }
            if this.remaining > 0 {
                n = (n as u64).min(this.remaining) as usize;
                this.remaining -= n as u64;
            }
        }
        if n > 0 && this.upgrade.is_none() {
            this.ws_read_dirty = true;
        }
        dst.put_slice(&input[..n]);
        Pin::new(&mut this.io).consume(n);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for FrameIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(self.io.get_mut()).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.io.get_mut()).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.io.get_mut()).poll_shutdown(cx)
    }
}

pub(crate) struct WireSocket {
    inner: Option<WebSocketStream<FrameIo>>,
    role: Role,
    reclaim_after_read: bool,
    pending_reclaim_on_flush: bool,
    batch_write_bytes: usize,
}

impl WireSocket {
    pub(super) fn from_client_stream(stream: WebSocketStream<FrameIo>, role: Role) -> Self {
        Self {
            inner: Some(stream),
            role,
            reclaim_after_read: false,
            pending_reclaim_on_flush: false,
            batch_write_bytes: 0,
        }
    }

    pub(crate) async fn server(io: hyper::upgrade::Upgraded) -> Self {
        let io = FrameIo::new(Box::new(hyper_util::rt::TokioIo::new(io)), false);
        let ws = WebSocketStream::from_raw_socket(io, Role::Server, Some(server_config())).await;
        Self {
            inner: Some(ws),
            role: Role::Server,
            reclaim_after_read: false,
            pending_reclaim_on_flush: false,
            batch_write_bytes: 0,
        }
    }

    async fn reclaim_codec(&mut self) {
        if let Some(ws) = self.inner.take() {
            let mut io = ws.into_inner();
            io.ws_read_dirty = false;
            io.msg_bytes = 0;
            self.reclaim_after_read = false;
            self.pending_reclaim_on_flush = false;
            self.batch_write_bytes = 0;
            let config = match self.role {
                Role::Server => server_config(),
                Role::Client => ws_config(),
            };
            self.inner = Some(WebSocketStream::from_raw_socket(io, self.role, Some(config)).await);
        }
    }

    pub(crate) async fn next(&mut self) -> Option<Result<Message, WsError>> {
        self.next_charged()
            .await
            .map(|result| result.map(|(message, _)| message))
    }

    // Downstream messages may sit in the pump or parser after the frame
    // buffer is detached. Transfer its reservation along with the bytes.
    pub(crate) async fn next_charged(&mut self) -> Option<Result<(Message, Charge), WsError>> {
        loop {
            let stream = self.inner.as_mut()?;
            let msg = match stream.next().await? {
                Ok(msg) => msg,
                Err(e) => return Some(Err(e)),
            };
            let mut charge = Charge::new(Kind::Work);
            match &msg {
                Message::Ping(_) => {
                    // Tungstenite queues the matching pong itself.
                    if let Err(e) = stream.flush().await {
                        return Some(Err(e));
                    }
                    continue;
                }
                Message::Close(_) => {
                    let _ = stream.flush().await;
                }
                Message::Text(_) | Message::Binary(_) => {
                    let frame_io = stream.get_mut();
                    frame_io.msg_bytes = 0;
                    std::mem::swap(&mut frame_io.incoming, &mut charge);
                    frame_io.ws_read_dirty = false;
                    if msg.len() >= RECLAIM_THRESHOLD || self.reclaim_after_read {
                        // FrameIo stopped at the exact frame end; Tungstenite's
                        // internal read buffer is empty and all writes flushed.
                        self.reclaim_codec().await;
                    }
                }
                _ => {}
            }
            return Some(Ok((msg, charge)));
        }
    }

    pub(crate) async fn feed(&mut self, message: Message) -> Result<(), WsError> {
        self.batch_write_bytes = self.batch_write_bytes.saturating_add(message.len());
        if self.batch_write_bytes >= RECLAIM_THRESHOLD {
            self.pending_reclaim_on_flush = true;
        }
        let ws = self.inner.as_mut().ok_or(WsError::AlreadyClosed)?;
        ws.feed(message).await
    }

    pub(crate) async fn flush(&mut self) -> Result<(), WsError> {
        let ws = self.inner.as_mut().ok_or(WsError::AlreadyClosed)?;
        ws.flush().await?;
        self.batch_write_bytes = 0;
        if self.pending_reclaim_on_flush {
            self.pending_reclaim_on_flush = false;
            let io = ws.get_ref();
            if !io.ws_read_dirty && io.msg_bytes == 0 && io.remaining == 0 && io.filled == 0 {
                self.reclaim_codec().await;
            } else {
                self.reclaim_after_read = true;
            }
        }
        Ok(())
    }

    pub(crate) async fn send(&mut self, message: Message) -> Result<(), WsError> {
        self.feed(message).await?;
        self.flush().await
    }
}

pub(super) const HEARTBEAT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HeartbeatState {
    Idle,
    Active,
    WaitingPong,
}

pub(super) struct TungsteniteResponsesWs {
    pub(super) inner: WireSocket,
    pub(super) turn_state: Option<String>,
    pub(super) heartbeat_sleep: Pin<Box<tokio::time::Sleep>>,
    pub(super) heartbeat_state: HeartbeatState,
    /// Set once the transport ended: the upstream close frame, or 1006.
    pub(super) close: Option<UpstreamCloseFrame>,
}

enum Inbound {
    Text(String),
    Binary(bytes::Bytes),
}

impl TungsteniteResponsesWs {
    async fn next_inbound(&mut self) -> Result<Option<Inbound>, String> {
        let next = self.read_inbound().await;
        if self.close.is_none() && !matches!(next, Ok(Some(_))) {
            self.close = Some(UpstreamCloseFrame::abnormal());
        }
        next
    }

    async fn read_inbound(&mut self) -> Result<Option<Inbound>, String> {
        loop {
            // Preserve the ping deadline across select! cancellation by a
            // sibling write or a pool handoff. Only reset the timer wheel entry
            // when the sleep actually fires (or on pong), avoiding millions of
            // per-frame timer registrations on active mux hubs.
            let message = tokio::select! {
                biased;
                next = self.inner.next() => match next {
                    Some(message) => message.map_err(|e| e.to_string())?,
                    None => break,
                },
                () = self.heartbeat_sleep.as_mut() => {
                    match self.heartbeat_state {
                        HeartbeatState::Active => {
                            self.heartbeat_state = HeartbeatState::Idle;
                            self.heartbeat_sleep.as_mut().reset(tokio::time::Instant::now() + HEARTBEAT);
                            continue;
                        }
                        HeartbeatState::WaitingPong => {
                            metrics::counter!("monoize_responses_ws_ping_timeout_total").increment(1);
                            return Err("upstream WebSocket heartbeat timed out".into());
                        }
                        HeartbeatState::Idle => {
                            self.heartbeat_state = HeartbeatState::WaitingPong;
                            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
                            self.heartbeat_sleep.as_mut().reset(deadline);
                            tokio::time::timeout_at(deadline, self.inner.send(Message::Ping(bytes::Bytes::new())))
                                .await.map_err(|_| "upstream WebSocket ping write timed out".to_owned())?
                                .map_err(|e| e.to_string())?;
                            metrics::counter!("monoize_responses_ws_ping_total").increment(1);
                            continue;
                        }
                    }
                }
            };
            if self.heartbeat_state == HeartbeatState::WaitingPong {
                self.heartbeat_state = HeartbeatState::Idle;
                self.heartbeat_sleep
                    .as_mut()
                    .reset(tokio::time::Instant::now() + HEARTBEAT);
            } else {
                self.heartbeat_state = HeartbeatState::Active;
            }
            match message {
                Message::Text(text) => {
                    metrics::counter!("monoize_responses_ws_received_bytes_total")
                        .increment(text.len() as u64);
                    return Ok(Some(Inbound::Text(text.as_str().to_owned())));
                }
                Message::Binary(data) => {
                    metrics::counter!("monoize_responses_ws_received_bytes_total")
                        .increment(data.len() as u64);
                    return Ok(Some(Inbound::Binary(data)));
                }
                Message::Close(frame) => {
                    self.close = Some(frame.map_or_else(UpstreamCloseFrame::no_status, |f| {
                        UpstreamCloseFrame {
                            code: f.code.into(),
                            reason: f.reason.as_str().to_owned(),
                        }
                    }));
                    break;
                }
                _ => {}
            }
        }
        Ok(None)
    }
}

#[async_trait]
impl ResponsesWsSession for TungsteniteResponsesWs {
    fn handshake_turn_state(&self) -> Option<String> {
        self.turn_state.clone()
    }

    fn take_close_frame(&mut self) -> Option<UpstreamCloseFrame> {
        self.close.take()
    }

    async fn send_text(&mut self, text: String) -> Result<(), String> {
        self.inner
            .send(Message::Text(text.into()))
            .await
            .map_err(|e| e.to_string())
    }

    async fn next_text(&mut self) -> Result<Option<String>, String> {
        match self.next_inbound().await? {
            Some(Inbound::Text(text)) => Ok(Some(text)),
            Some(Inbound::Binary(_)) => Err("upstream WebSocket sent a binary frame".into()),
            None => Ok(None),
        }
    }

    async fn next_frame(&mut self) -> Result<Option<UpstreamFrame>, String> {
        Ok(self.next_inbound().await?.map(|inbound| match inbound {
            Inbound::Text(text) => UpstreamFrame::text(text),
            Inbound::Binary(data) => UpstreamFrame {
                binary: Some(data),
                ..UpstreamFrame::text(String::new())
            },
        }))
    }

    async fn close(&mut self) {
        let _ = timeout(
            Duration::from_secs(1),
            self.inner.send(Message::Close(None)),
        )
        .await;
    }
}
