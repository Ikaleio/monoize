use crate::urp::{ImageSource, Node, OrdinaryRole, UrpStreamEvent};
use base64::Engine as _;
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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

pub(super) type ResolvedUrls = HashMap<String, ImageSource>;

impl UrlResolveConfig {
    fn allows(&self, role: OrdinaryRole) -> bool {
        let Some(roles) = &self.roles else {
            return true;
        };
        let name = match role {
            OrdinaryRole::User => "user",
            OrdinaryRole::Assistant => "assistant",
            OrdinaryRole::System => "system",
            OrdinaryRole::Developer => "developer",
        };
        roles.iter().any(|allowed| allowed == name)
    }

    pub(super) async fn resolve_event(
        &self,
        event: &mut UrpStreamEvent,
        client: &crate::ssrf::UntrustedHttpClient,
        resolved: &mut ResolvedUrls,
    ) -> Result<(), String> {
        match event {
            UrpStreamEvent::NodeDone { node, .. } => {
                self.resolve_nodes(std::iter::once(node), client, Some(resolved))
                    .await
            }
            UrpStreamEvent::ResponseDone { output, .. } => {
                self.resolve_nodes(
                    output.iter_mut().map(|entry| &mut entry.node),
                    client,
                    Some(resolved),
                )
                .await
            }
            _ => Ok(()),
        }
    }

    pub(super) async fn resolve_nodes<'a>(
        &self,
        nodes: impl Iterator<Item = &'a mut Node>,
        client: &crate::ssrf::UntrustedHttpClient,
        mut resolved: Option<&mut ResolvedUrls>,
    ) -> Result<(), String> {
        let mut tasks = Vec::new();
        for (node_idx, node) in nodes.enumerate() {
            let Node::Image { role, source, .. } = node else {
                continue;
            };
            let ImageSource::Url { url, .. } = source else {
                continue;
            };
            if url.starts_with("data:") || !self.allows(*role) {
                continue;
            }
            if let Some(hit) = resolved.as_ref().and_then(|cache| cache.get(url)) {
                *source = hit.clone();
                continue;
            }
            let client = client.clone();
            let url = url.clone();
            let timeout = Duration::from_secs(self.timeout_seconds);
            let max_bytes = self.max_bytes;
            tasks.push(async move {
                let result = fetch_image_as_base64(&client, &url, timeout, max_bytes).await;
                (node_idx, source, result)
            });
        }

        let parallel = crate::runtime_settings::current()
            .resources()
            .image_transform_max_concurrency;
        let mut results = stream::iter(tasks).buffer_unordered(parallel);
        while let Some((node_idx, source, result)) = results.next().await {
            match result {
                Ok(image) => {
                    // The terminal snapshot repeats images already delivered via NodeDone.
                    if let Some(cache) = resolved.as_deref_mut()
                        && let ImageSource::Url { url, .. } = source
                    {
                        cache.insert(std::mem::take(url), image.clone());
                    }
                    *source = image;
                }
                Err(e) => {
                    tracing::warn!(node_idx, error = %e, "image_resolve_urls: failed to fetch image, keeping original URL");
                }
            }
        }
        Ok(())
    }
}

async fn fetch_image_as_base64(
    client: &crate::ssrf::UntrustedHttpClient,
    url: &str,
    timeout: Duration,
    max_bytes: usize,
) -> Result<ImageSource, String> {
    let mut resp = client.get(url, timeout, "image/*, */*;q=0.8").await?;

    if !resp.status().is_success() {
        return Err(format!("HTTP {} for {url}", resp.status()));
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or(s).trim().to_string())
        .filter(|ct| !ct.is_empty() && ct != "application/octet-stream")
        .unwrap_or_else(|| infer_media_type_from_url(url));

    if resp
        .content_length()
        .is_some_and(|length| length > max_bytes as u64)
    {
        return Err(format!("image exceeds {max_bytes} bytes: {url}"));
    }
    let mut bytes = Vec::new();
    let payload = crate::payload::current();
    let mut writer = None;
    let mut total = 0usize;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("failed to read body for {url}: {e}"))?
    {
        if chunk.len() > max_bytes.saturating_sub(total) {
            return Err(format!("image exceeds {max_bytes} bytes: {url}"));
        }
        total += chunk.len();
        bytes.extend_from_slice(&chunk);
        if payload.is_some() && bytes.len() >= crate::payload::SPOOL_IO_CHUNK {
            writer = Some(write_image_chunk(writer, std::mem::take(&mut bytes)).await?);
        }
    }

    let b64 = if let Some(payload) = payload
        && (writer.is_some() || bytes.len() > crate::payload::CHUNK * 3 / 4)
    {
        let mut writer = write_image_chunk(writer, bytes).await?;
        let spool = tokio::task::spawn_blocking(move || writer.finish()?.finish())
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        payload.insert(spool)
    } else {
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    };
    Ok(ImageSource::Base64 {
        media_type: content_type,
        data: b64,
    })
}

type EncodedImage = base64::write::EncoderWriter<
    'static,
    base64::engine::GeneralPurpose,
    crate::payload::SpoolWriter,
>;

async fn write_image_chunk(
    writer: Option<EncodedImage>,
    bytes: Vec<u8>,
) -> Result<EncodedImage, String> {
    use std::io::Write;
    let permit = crate::payload::acquire_spool_io_permit().await;
    tokio::task::spawn_blocking(move || -> std::io::Result<_> {
        let _permit = permit;
        let mut out = match writer {
            Some(writer) => writer,
            None => EncodedImage::new(
                crate::payload::SpoolWriter::new()?,
                &base64::engine::general_purpose::STANDARD,
            ),
        };
        out.write_all(&bytes)?;
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

fn infer_media_type_from_url(url: &str) -> String {
    let path = url.split('?').next().unwrap_or(url);
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "avif" => "image/avif",
        "jxl" => "image/jxl",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tiff" | "tif" => "image/tiff",
        "ico" => "image/x-icon",
        "qoi" => "image/qoi",
        _ => "application/octet-stream",
    }
    .to_string()
}
