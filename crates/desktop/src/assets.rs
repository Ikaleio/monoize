use std::borrow::Cow;
use wry::http::{
    Method, Response, StatusCode,
    header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, HeaderValue, X_CONTENT_TYPE_OPTIONS},
};

const POLICY: HeaderValue = HeaderValue::from_static(
    "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
);

pub fn changes_clients(request: &wry::http::Request<Vec<u8>>) -> bool {
    let path = request.uri().path();
    matches!(*request.method(), Method::PUT | Method::DELETE)
        && (path == "/api/dashboard/clients" || path.starts_with("/api/dashboard/clients/"))
}

pub async fn api(request: wry::http::Request<Vec<u8>>) -> Response<Vec<u8>> {
    let trace = std::env::var_os("MONOIZE_DESKTOP_TRACE").map(|_| request.uri().clone());
    let mut response = crate::connection::fetch(request)
        .await
        .unwrap_or_else(|error| {
            let mut response = Response::new(
                serde_json::json!({"error":{"message":error.to_string()}})
                    .to_string()
                    .into_bytes(),
            );
            *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            response
        });
    if let Some(uri) = trace {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "Monoize page: {} {}",
            response.status().as_u16(),
            uri.path()
        );
    }
    response
        .headers_mut()
        .insert(CONTENT_SECURITY_POLICY, POLICY);
    response
        .headers_mut()
        .insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}

fn load(key: &str) -> Option<&'static [u8]> {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"))
}

pub fn serve(path: &str) -> Response<Cow<'static, [u8]>> {
    let key = path.trim_start_matches('/');
    let key = if (key.is_empty() || key == "dashboard" || key.starts_with("dashboard/"))
        && load(key).is_none()
    {
        "index.html"
    } else {
        key
    };
    let asset = load(key);
    let mime = match key.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript",
        Some("css") => "text/css",
        Some("json") => "application/json",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    };
    let mut response = Response::new(Cow::Borrowed(asset.unwrap_or_default()));
    if asset.is_none() {
        *response.status_mut() = StatusCode::NOT_FOUND;
    }
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(mime));
    headers.insert(CONTENT_SECURITY_POLICY, POLICY);
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}
