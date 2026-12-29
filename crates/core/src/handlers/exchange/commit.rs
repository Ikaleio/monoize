//! The HTTP response of a client that wants a stream.
//!
//! Its status line waits for the first upstream that accepts the request. A failure before that is
//! an ordinary HTTP error, and a failure after it has to be told inside the stream.

use super::deliver::send_error;
use super::*;
use crate::error::ForwardedHeaders;
use futures_util::StreamExt as _;
use tokio::sync::{oneshot, watch};

/// How the frames of a stream are written.
pub(in crate::handlers) enum Framing {
    /// With the comment that keeps a quiet connection open.
    Sse(&'static [u8]),
    GeminiJsonArray,
}

type Waiting = oneshot::Sender<AppResult<ForwardedHeaders>>;

/// Settles once whether the response is a stream.
#[derive(Clone)]
pub(in crate::handlers) struct StreamCommit(Arc<std::sync::Mutex<Option<Waiting>>>);

impl StreamCommit {
    pub(super) fn pending(&self) -> bool {
        self.0
            .lock()
            .expect("nobody panics with this lock")
            .is_some()
    }

    /// Sends the status line. Only the first call counts.
    pub(super) fn accept(&self, headers: ForwardedHeaders) {
        if let Some(waiting) = self.take() {
            let _ = waiting.send(Ok(headers));
        }
    }

    /// Makes the response an HTTP error, or gives the error back when the stream has begun.
    fn reject(&self, error: AppError) -> Option<AppError> {
        let Some(waiting) = self.take() else {
            return Some(error);
        };
        let _ = waiting.send(Err(error));
        None
    }

    fn take(&self) -> Option<Waiting> {
        self.0.lock().expect("nobody panics with this lock").take()
    }
}

/// Dropped with the response, or with the handler that still waits for it.
pub(in crate::handlers) struct Lifetime(watch::Sender<bool>);

impl Drop for Lifetime {
    fn drop(&mut self) {
        self.0.send_replace(true);
    }
}

/// A stream that an upstream accepted.
pub(in crate::handlers) struct OpenStream {
    pub(in crate::handlers) headers: ForwardedHeaders,
    pub(in crate::handlers) events: mpsc::Receiver<Event>,
    /// Tells the exchange that the client is gone.
    pub(in crate::handlers) lifetime: Lifetime,
}

/// Runs the exchange in a task of its own, which outlives the client: it has to find out what the
/// upstream did, and settle that.
pub(in crate::handlers) async fn open_stream(
    caller: Caller,
    incoming: Incoming,
) -> AppResult<OpenStream> {
    let lifetime = Lifetime(caller.gone.clone());
    let (waiting, committed) = oneshot::channel();
    let commit = StreamCommit(Arc::new(std::sync::Mutex::new(Some(waiting))));
    let (tx, events) = mpsc::channel(8);
    crate::payload::spawn(run(caller, incoming, commit, tx));
    let headers = committed.await.map_err(|_| {
        AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "task_panic",
            "stream forwarding task ended before commit",
        )
        .with_type("server_error")
    })??;
    Ok(OpenStream {
        headers,
        events,
        lifetime,
    })
}

pub(in crate::handlers) async fn stream_response(
    caller: Caller,
    incoming: Incoming,
    framing: Framing,
) -> AppResult<axum::response::Response> {
    let started_at = Instant::now();
    let stream = open_stream(caller, incoming).await?;
    let first_event = move || {
        metrics::histogram!("monoize_stream_first_body_event_seconds")
            .record(started_at.elapsed().as_secs_f64());
    };
    let mut response = match framing {
        Framing::Sse(keep_alive) => crate::payload::sse::channel_response(
            stream.events,
            keep_alive,
            stream.lifetime,
            first_event,
        ),
        Framing::GeminiJsonArray => {
            let mut first_event = Some(first_event);
            let events = tokio_stream::wrappers::ReceiverStream::new(stream.events);
            crate::payload::sse::json_array_response(events.map(move |event| {
                let _alive = &stream.lifetime;
                if let Some(first_event) = first_event.take() {
                    first_event();
                }
                Ok::<_, std::convert::Infallible>(event)
            }))
        }
    };
    crate::error::append_forwarded_headers(&mut response, stream.headers);
    Ok(response)
}

/// The answer in one piece, or nothing for a warmup, which the connection answers itself. Also a task
/// of its own.
pub(in crate::handlers) async fn whole_response(
    caller: Caller,
    incoming: Incoming,
) -> AppResult<(Value, ForwardedHeaders)> {
    let _lifetime = Lifetime(caller.gone.clone());
    let task = crate::payload::spawn(async move {
        match Box::pin(Exchange::admit(caller, incoming, None)).await? {
            Some(exchange) => Box::pin(exchange.whole()).await,
            None => Ok((Value::Null, ForwardedHeaders::new())),
        }
    });
    match task.await {
        Ok(answer) => answer,
        Err(error) => std::panic::resume_unwind(error.into_panic()),
    }
}

async fn run(caller: Caller, incoming: Incoming, commit: StreamCommit, tx: mpsc::Sender<Event>) {
    let client = caller.client;
    let request_id = caller.request_id.clone();
    let admitted = Exchange::admit(caller, incoming, Some(commit.clone()));
    let ended = match Box::pin(admitted).await {
        // The task holds the only sender. Its drop ends the body before anything is settled.
        Ok(Some(exchange)) => Box::pin(exchange.stream(tx)).await,
        Ok(None) => Ok(()),
        Err(error) => Err((error, tx)),
    };
    match ended {
        Ok(()) => commit.accept(ForwardedHeaders::new()),
        Err((error, tx)) => {
            if let Some(error) = commit.reject(error) {
                send_error(client, request_id.as_deref(), client_error(&error), &tx).await;
            }
        }
    }
}
