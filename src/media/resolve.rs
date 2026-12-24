//! Replaces the address of an image with its bytes.

use super::bytes::infer_mime;
use super::spots::Spot;
use crate::payload;
use crate::ssrf::UntrustedHttpClient;
use crate::urp::{Medium, Source};
use base64::Engine as _;
use base64::engine::general_purpose::{GeneralPurpose, STANDARD};
use futures_util::{StreamExt as _, stream};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Write as _};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UrlResolveConfig {
    pub timeout_seconds: u64,
    pub max_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roles: Option<Vec<String>>,
}

impl Default for UrlResolveConfig {
    fn default() -> Self {
        Self {
            timeout_seconds: 30,
            max_bytes: 20 * 1024 * 1024,
            roles: None,
        }
    }
}

/// Fetches each address once. A stream names the same image several times.
pub(super) struct Resolver {
    config: UrlResolveConfig,
    /// `None` for an address that failed. It fails for the whole response, so that the final output
    /// does not differ from what the client already has.
    known: HashMap<String, Option<Fetched>>,
}

#[derive(Clone)]
struct Fetched {
    media_type: Option<String>,
    data: String,
}

impl Resolver {
    pub(super) fn new(config: UrlResolveConfig) -> Self {
        Self {
            config,
            known: HashMap::new(),
        }
    }

    /// Returns whether an image changed. One that cannot be fetched keeps its address.
    pub(super) async fn run(&mut self, spots: &mut [Spot<'_>], http: &UntrustedHttpClient) -> bool {
        let Self { config, known } = self;
        let mut wanted = Vec::new();
        for spot in &*spots {
            if let Some(url) = config.address(spot)
                && !known.contains_key(url)
            {
                known.insert(url.to_owned(), None);
                wanted.push(url.to_owned());
            }
        }
        let parallel = crate::runtime_settings::current()
            .resources()
            .image_transform_max_concurrency;
        let mut results = stream::iter(wanted.into_iter().map(async |url| {
            let result = fetch(http, &url, config).await;
            (url, result)
        }))
        .buffer_unordered(parallel);
        while let Some((url, result)) = results.next().await {
            match result {
                Ok(image) => {
                    known.insert(url, Some(image));
                }
                Err(error) => {
                    tracing::warn!(%error, "keep the address of an image that cannot be fetched");
                }
            }
        }
        let mut changed = false;
        for spot in spots {
            let image = config.address(spot).and_then(|url| known.get(url));
            if let Some(Some(Fetched { media_type, data })) = image {
                spot.replace(media_type.clone(), data.clone());
                changed = true;
            }
        }
        changed
    }
}

impl UrlResolveConfig {
    /// The address of an image that the rule covers.
    fn address<'a>(&self, spot: &'a Spot<'_>) -> Option<&'a str> {
        let covered = self
            .roles
            .as_ref()
            .is_none_or(|roles| roles.iter().any(|role| role == spot.role.as_str()));
        match &*spot.source {
            Source::Url { url } if covered && spot.medium == Medium::Image => Some(url),
            _ => None,
        }
    }
}

async fn fetch(
    http: &UntrustedHttpClient,
    url: &str,
    config: &UrlResolveConfig,
) -> Result<Fetched, String> {
    let timeout = Duration::from_secs(config.timeout_seconds);
    let max_bytes = config.max_bytes;
    let too_large = || format!("image exceeds {max_bytes} bytes: {url}");
    let mut response = http.get(url, timeout, "image/*, */*;q=0.8").await?;
    if !response.status().is_success() {
        return Err(format!("HTTP {} for {url}", response.status()));
    }
    let length = response.content_length();
    if length.is_some_and(|length| length > max_bytes as u64) {
        return Err(too_large());
    }
    let named = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty() && name != "application/octet-stream");

    let mut body = Body::default();
    let mut total = 0;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("failed to read body for {url}: {error}"))?
    {
        total += chunk.len();
        if total > max_bytes {
            return Err(too_large());
        }
        body.push(&chunk).await?;
    }
    let data = body.finish().await?;
    let address = reqwest::Url::parse(url).ok();
    let path = address.as_ref().map(reqwest::Url::path);
    let media_type = named.or_else(|| infer_mime(&data, path).map(str::to_owned));
    Ok(Fetched { media_type, data })
}

type Encoder = base64::write::EncoderWriter<'static, GeneralPurpose, payload::SpoolWriter>;

/// Bytes that become Base64. Many of them go to disk, when the request has a place for them.
#[derive(Default)]
struct Body {
    pending: Vec<u8>,
    file: Option<Encoder>,
}

impl Body {
    async fn push(&mut self, chunk: &[u8]) -> Result<(), String> {
        self.pending.extend_from_slice(chunk);
        if self.pending.len() >= payload::SPOOL_IO_CHUNK && payload::current().is_some() {
            let bytes = std::mem::take(&mut self.pending);
            self.file = Some(write(self.file.take(), bytes).await?);
        }
        Ok(())
    }

    async fn finish(self) -> Result<String, String> {
        let Self { pending, file } = self;
        let large = file.is_some() || pending.len() > payload::CHUNK * 3 / 4;
        let Some(scope) = payload::current().filter(|_| large) else {
            return Ok(STANDARD.encode(&pending));
        };
        let mut encoder = write(file, pending).await?;
        off_thread(move || Ok(scope.insert(encoder.finish()?.finish()?))).await
    }
}

async fn write(file: Option<Encoder>, bytes: Vec<u8>) -> Result<Encoder, String> {
    let permit = payload::acquire_spool_io_permit().await;
    off_thread(move || {
        let _permit = permit;
        let mut encoder = match file {
            Some(encoder) => encoder,
            None => Encoder::new(payload::SpoolWriter::new()?, &STANDARD),
        };
        encoder.write_all(&bytes)?;
        Ok(encoder)
    })
    .await
}

async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, String> {
    let result = tokio::task::spawn_blocking(work).await;
    result
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}
