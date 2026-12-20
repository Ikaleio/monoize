mod compress;
pub(crate) mod pixels;
mod policy;
mod resolve_urls;

use crate::image_transform_cache::ImageTransformCache;
use crate::urp::{Node, OrdinaryRole, UrpRequest, UrpResponse, UrpStreamEvent};
use std::sync::Arc;

pub(crate) use compress::FastCache;
pub use compress::{
    AlphaFormat, ImageCompressConfig, OutputFormat, canonicalize_image_compress_value,
};
pub use policy::{MediaPolicy, ScopedMediaOverride, ScopedMediaRule};
pub use resolve_urls::UrlResolveConfig;

#[derive(Clone, Copy)]
pub struct MediaRuntime<'a> {
    pub cache: &'a Arc<ImageTransformCache>,
    pub http: &'a crate::ssrf::UntrustedHttpClient,
}

pub async fn apply_request_media(
    policies: &[&MediaPolicy],
    model: &str,
    req: &mut UrpRequest,
    runtime: MediaRuntime<'_>,
) -> Result<(), String> {
    let rules = MediaPolicy::resolve_input_layers(policies, model);
    apply_nodes(&mut req.input, OrdinaryRole::User, rules, runtime).await
}

pub async fn apply_response_media(
    policies: &[&MediaPolicy],
    model: &str,
    resp: &mut UrpResponse,
    runtime: MediaRuntime<'_>,
) -> Result<(), String> {
    let rules = MediaPolicy::resolve_output_layers(policies, model);
    apply_nodes(&mut resp.output, OrdinaryRole::Assistant, rules, runtime).await
}

async fn apply_nodes(
    nodes: &mut [Node],
    role: OrdinaryRole,
    (resolve, compress): policy::Rules<'_>,
    runtime: MediaRuntime<'_>,
) -> Result<(), String> {
    if let Some(config) = resolve {
        config
            .resolve_nodes(nodes.iter_mut(), runtime.http, None)
            .await?;
    }
    if let Some(config) = compress {
        compress::compress_image_nodes(nodes, role, runtime.cache, config).await?;
    }
    Ok(())
}

#[derive(Default)]
pub struct ResponseMediaStream {
    resolve: Option<(UrlResolveConfig, resolve_urls::ResolvedUrls)>,
    compress: Option<(ImageCompressConfig, compress::AssistantStreamState)>,
}

impl ResponseMediaStream {
    pub fn new(policies: &[&MediaPolicy], model: &str) -> Self {
        let (resolve, compress) = MediaPolicy::resolve_output_layers(policies, model);
        Self {
            resolve: resolve.map(|config| (config.clone(), Default::default())),
            compress: compress.map(|config| (*config, Default::default())),
        }
    }

    pub fn has_work(&self) -> bool {
        self.resolve.is_some() || self.compress.is_some()
    }

    pub async fn apply(
        &mut self,
        event: &mut UrpStreamEvent,
        runtime: MediaRuntime<'_>,
    ) -> Result<(), String> {
        if let Some((config, resolved)) = &mut self.resolve {
            config.resolve_event(event, runtime.http, resolved).await?;
        }
        if let Some((config, state)) = &mut self.compress {
            compress::compress_stream_event(event, state, runtime.cache, config).await?;
        }
        Ok(())
    }
}
