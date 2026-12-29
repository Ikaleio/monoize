//! Shared HTTP listener, connection backpressure and graceful shutdown.
use crate::error::AppError;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};

/// Read a shutdown timeout from the environment.
pub fn shutdown_window(name: &'static str, default_secs: u32) -> Duration {
    let seconds = match std::env::var(name) {
        Ok(value) => value.trim().parse::<u32>().unwrap_or_else(|_| {
            tracing::warn!(
                name,
                default_secs,
                "invalid shutdown duration; using default"
            );
            default_secs
        }),
        Err(_) => default_secs,
    };
    Duration::from_secs(seconds.into())
}

/// Map listener errors to the startup error reported by both entry points.
pub fn listen_io_error(e: std::io::Error) -> AppError {
    AppError::new(
        axum::http::StatusCode::BAD_REQUEST,
        "listen_failed",
        e.to_string(),
    )
}

/// Keep the bound socket when rebuilding a runtime with new worker settings.
pub fn bind_or_reuse_listener(
    socket: &mut Option<std::net::TcpListener>,
    listen: &str,
) -> Result<TcpListener, AppError> {
    if socket.is_none() {
        let listener = std::net::TcpListener::bind(listen).map_err(listen_io_error)?;
        listener.set_nonblocking(true).map_err(listen_io_error)?;
        *socket = Some(listener);
    }
    let std_listener = socket
        .as_ref()
        .expect("bound listening socket")
        .try_clone()
        .map_err(listen_io_error)?;
    TcpListener::from_std(std_listener).map_err(listen_io_error)
}

/// Accept connections until signaled, then return the tasks to drain.
pub async fn serve(
    mut listener: TcpListener,
    active: tokio::sync::watch::Receiver<axum::Router>,
    mut stopping: tokio::sync::oneshot::Receiver<()>,
    ws_force_close: tokio::sync::watch::Sender<()>,
) -> tokio::task::JoinSet<()> {
    let mut connections = tokio::task::JoinSet::new();
    let (graceful, _) = tokio::sync::watch::channel(());
    loop {
        tokio::select! {
            biased;
            _ = &mut stopping => break,
            Some(result) = connections.join_next() => {
                if let Err(error) = result {
                    tracing::warn!(%error, "HTTP connection task failed");
                }
            }
            (stream, peer) = axum::serve::Listener::accept(&mut listener) => {
                if let Err(error) = stream.set_nodelay(true) {
                    tracing::warn!(%error, "could not enable TCP_NODELAY");
                }
                connections.spawn(serve_connection(
                    stream, peer, active.clone(), graceful.subscribe(), ws_force_close.clone(),
                ));
            }
        }
    }
    // Closing the sender signals every connection, even if not yet polled.
    drop(graceful);
    connections
}

async fn serve_connection(
    stream: TcpStream,
    peer: SocketAddr,
    active: tokio::sync::watch::Receiver<axum::Router>,
    mut graceful: tokio::sync::watch::Receiver<()>,
    ws_force_close: tokio::sync::watch::Sender<()>,
) {
    use hyper::body::Body as _;
    use hyper_util::rt::{TokioExecutor, TokioIo};
    use hyper_util::server::conn::auto::Builder;
    use tower::ServiceExt;

    let service = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
        let mut req = req.map(|incoming| {
            let body = axum::body::Body::new(incoming);
            if body.is_end_stream() {
                body
            } else {
                axum::body::Body::new(ClientIo::new(body))
            }
        });
        req.extensions_mut()
            .insert(axum::extract::ConnectInfo(peer));
        if req.method() == hyper::Method::CONNECT
            || req.headers().contains_key(hyper::header::UPGRADE)
        {
            req.extensions_mut().insert(ws_force_close.subscribe());
        }
        active.borrow().clone().oneshot(req)
    });
    let mut builder = Builder::new(TokioExecutor::new());
    // The request line and headers must fit; bodies stream through this buffer.
    builder.http1().max_buf_size(64 * 1024);
    builder.http2().enable_connect_protocol();
    let io = TokioIo::new(ClientIo::new(stream));
    let connection = builder.serve_connection_with_upgrades(io, service);
    tokio::pin!(connection);
    let result = tokio::select! {
        result = &mut connection => result,
        _ = graceful.changed() => {
            connection.as_mut().graceful_shutdown();
            connection.await
        }
    };
    if let Err(error) = result {
        tracing::trace!(%error, "HTTP connection closed");
    }
}

// Time only backpressure on an actual response write or an awaited upload
// frame. A quiet websocket or a slow upstream must not trip either deadline.
struct ClientIo<T> {
    inner: T,
    deadline: Option<Pin<Box<tokio::time::Sleep>>>,
    stalled: bool,
}

impl<T> ClientIo<T> {
    fn new(inner: T) -> Self {
        Self {
            inner,
            deadline: None,
            stalled: false,
        }
    }

    fn progress<U>(
        &mut self,
        cx: &mut Context<'_>,
        result: Poll<U>,
        timeout: impl FnOnce() -> U,
    ) -> Poll<U> {
        if result.is_ready() {
            self.stalled = false;
            return result;
        }
        if !self.stalled {
            self.stalled = true;
            let until = tokio::time::Instant::now() + Duration::from_secs(120);
            if let Some(deadline) = &mut self.deadline {
                deadline.as_mut().reset(until);
            } else {
                self.deadline = Some(Box::pin(tokio::time::sleep_until(until)));
            }
        }
        self.deadline
            .as_mut()
            .unwrap()
            .as_mut()
            .poll(cx)
            .map(|()| timeout())
    }
}

impl AsyncRead for ClientIo<TcpStream> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for ClientIo<TcpStream> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        self.progress(cx, result, || Err(io::ErrorKind::TimedOut.into()))
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
        self.progress(cx, result, || Err(io::ErrorKind::TimedOut.into()))
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

impl hyper::body::Body for ClientIo<axum::body::Body> {
    type Data = axum::body::Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        let result = Pin::new(&mut self.inner).poll_frame(cx);
        self.progress(cx, result, || {
            Some(Err(axum::Error::new(io::Error::from(
                io::ErrorKind::TimedOut,
            ))))
        })
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.inner.size_hint()
    }
}

/// Wait for process termination and signal background workers.
pub async fn shutdown_signal(background_shutdown: Arc<AtomicBool>) {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install ctrl+c handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    let signal = tokio::select! {
        _ = ctrl_c => "SIGINT",
        _ = terminate => "SIGTERM",
    };
    background_shutdown.store(true, Ordering::Release);
    tracing::info!(signal, "received shutdown signal");
}
