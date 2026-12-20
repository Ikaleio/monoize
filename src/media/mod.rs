mod compress;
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
    let rules: Vec<_> = policies
        .iter()
        .flat_map(|policy| policy.input_rules(model))
        .collect();
    apply_nodes(&mut req.input, OrdinaryRole::User, &rules, runtime).await
}

pub async fn apply_response_media(
    policies: &[&MediaPolicy],
    model: &str,
    resp: &mut UrpResponse,
    runtime: MediaRuntime<'_>,
) -> Result<(), String> {
    let rules: Vec<_> = policies
        .iter()
        .flat_map(|policy| policy.output_rules(model))
        .collect();
    apply_nodes(&mut resp.output, OrdinaryRole::Assistant, &rules, runtime).await
}

async fn apply_nodes(
    nodes: &mut [Node],
    role: OrdinaryRole,
    rules: &[policy::Rules<'_>],
    runtime: MediaRuntime<'_>,
) -> Result<(), String> {
    for (resolve, _) in rules {
        if let Some(config) = resolve {
            config
                .resolve_nodes(nodes.iter_mut(), runtime.http, None)
                .await?;
        }
    }
    for (_, compress) in rules {
        if let Some(config) = compress {
            compress::compress_image_nodes(nodes, role, runtime.cache, config).await?;
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct ResponseMediaStream {
    steps: Vec<StreamStep>,
}

enum StreamStep {
    Resolve(UrlResolveConfig, resolve_urls::ResolvedUrls),
    Compress(ImageCompressConfig, compress::AssistantStreamState),
}

impl ResponseMediaStream {
    pub fn new(policies: &[&MediaPolicy], model: &str) -> Self {
        let rules: Vec<_> = policies
            .iter()
            .flat_map(|policy| policy.output_rules(model))
            .collect();
        let mut steps = Vec::new();
        for (resolve, _) in &rules {
            if let Some(config) = resolve {
                steps.push(StreamStep::Resolve((*config).clone(), Default::default()));
            }
        }
        for (_, compress) in &rules {
            if let Some(config) = compress {
                steps.push(StreamStep::Compress(**config, Default::default()));
            }
        }
        Self { steps }
    }

    pub fn has_work(&self) -> bool {
        !self.steps.is_empty()
    }

    pub async fn apply(
        &mut self,
        event: &mut UrpStreamEvent,
        runtime: MediaRuntime<'_>,
    ) -> Result<(), String> {
        for step in &mut self.steps {
            match step {
                StreamStep::Resolve(config, resolved) => {
                    config.resolve_event(event, runtime.http, resolved).await?;
                }
                StreamStep::Compress(config, state) => {
                    compress::compress_stream_event(event, state, runtime.cache, config).await?;
                }
            }
        }
        Ok(())
    }
}
