use anyhow::{Context, Result, ensure};
use http_body_util::{BodyExt, Full};
use hyper::{
    body::{Bytes, Incoming},
    client::conn::http1,
};
use hyper_util::rt::TokioIo;
use tokio::task::JoinSet;
use wry::http::{HeaderMap, Request, Response, Uri, header};

pub const API: &str = "/api/dashboard/";

// Dropping the response also stops the connection driver, including while
// it is waiting on a silent SSE producer.
pub struct Exchange {
    pub response: Response<Incoming>,
    _driver: JoinSet<()>,
}

fn strip_transport(headers: &mut HeaderMap) {
    headers.remove(header::CONNECTION);
    headers.remove(header::TRANSFER_ENCODING);
    headers.remove(header::CONTENT_LENGTH);
    headers.remove(header::UPGRADE);
}

pub async fn start(request: Request<Vec<u8>>) -> Result<Exchange> {
    // Both CLI and native-app launch plans may include credentials. Neither
    // the page's HTTP requests nor its stream bridge may read them.
    let path = request.uri().path();
    ensure!(
        path.trim_end_matches('/') != "/api/dashboard/service/drain",
        "Native-only endpoint"
    );
    ensure!(
        !path.starts_with("/api/dashboard/clients/")
            || !path.trim_end_matches('/').ends_with("/launch"),
        "Native-only endpoint"
    );
    send(request).await
}

#[cfg(target_os = "macos")]
pub async fn app_launch(
    path: &'static str,
) -> Result<monoize_control::ClientLaunch, crate::commands::Failure> {
    use crate::commands::Failure;
    let request = Request::post(path)
        .body(Vec::new())
        .map_err(Failure::other)?;
    let exchange = send(request).await.map_err(Failure::offline)?;
    let status = exchange.response.status();
    let body = exchange
        .response
        .into_body()
        .collect()
        .await
        .map_err(Failure::offline)?
        .to_bytes();
    if !status.is_success() {
        if let Ok(data) = serde_json::from_slice::<serde_json::Value>(&body)
            && let Some(message) = data["error"]["message"].as_str()
            && !message.trim().is_empty()
        {
            return Err(Failure::other(message));
        }
        return Err(Failure::other(status));
    }
    serde_json::from_slice(&body).map_err(|_| Failure::other("Invalid launch settings"))
}

async fn send(mut request: Request<Vec<u8>>) -> Result<Exchange> {
    let path = request.uri().path_and_query().context("Missing API path")?;
    ensure!(
        path.path().starts_with(API)
            && !path
                .path()
                .split('/')
                .any(|part| part == ".." || part == "."),
        "Invalid dashboard path"
    );
    *request.uri_mut() = Uri::builder().path_and_query(path.clone()).build()?;
    let headers = request.headers_mut();
    strip_transport(headers);
    headers.remove(header::ACCEPT_ENCODING);
    headers.insert(header::HOST, header::HeaderValue::from_static("localhost"));
    let endpoint = monoize_control::endpoint()?;
    #[cfg(unix)]
    let socket = tokio::net::UnixStream::connect(endpoint).await?;
    #[cfg(windows)]
    let socket = {
        // Concurrent dashboard requests can arrive before Lite has created the
        // next pipe instance. Wait only on ERROR_PIPE_BUSY, never replay a request.
        use tokio::net::windows::named_pipe::ClientOptions;
        use tokio::time::{Duration, Instant, sleep};
        const ERROR_PIPE_BUSY: i32 = 231;
        let deadline = Instant::now() + Duration::from_secs(1);
        let options = ClientOptions::new();
        loop {
            match options.open(&endpoint) {
                Err(e)
                    if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && Instant::now() < deadline =>
                {
                    sleep(Duration::from_millis(10)).await;
                }
                result => break result?,
            }
        }
    };
    let (mut sender, connection) = http1::Builder::new()
        .max_buf_size(32 * 1024)
        .handshake(TokioIo::new(socket))
        .await?;
    let mut driver = JoinSet::new();
    driver.spawn(async move {
        _ = connection.await;
    });
    let response = sender
        .send_request(request.map(|bytes| Full::new(Bytes::from(bytes))))
        .await?;
    Ok(Exchange {
        response,
        _driver: driver,
    })
}

pub async fn fetch(request: Request<Vec<u8>>) -> Result<Response<Vec<u8>>> {
    let exchange = start(request).await?;
    let (mut parts, body) = exchange.response.into_parts();
    let bytes = body.collect().await?.to_bytes();
    strip_transport(&mut parts.headers);
    Ok(Response::from_parts(parts, bytes.into()))
}
