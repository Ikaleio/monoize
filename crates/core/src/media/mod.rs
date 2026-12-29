//! What the gateway does with media, whatever the protocol.
//!
//! - [`apply_request`] and [`Output`] fetch and compress images as a [`MediaPolicy`] says.
//! - [`scope`] tells which channel can open a stored file.
//! - [`check`] refuses media that no provider reads.
//! - [`mask`] fits the mask of an image edit to the provider.

mod attachment;
pub(crate) mod bytes;
pub(crate) mod check;
mod compress;
pub(crate) mod mask;
mod pixels;
mod policy;
mod resolve;
pub(crate) mod scope;
mod spots;

pub use attachment::{Attachment, Content};
pub(crate) use compress::FastCache;
pub use compress::{
    AlphaFormat, ImageCompressConfig, OutputFormat, canonicalize_image_compress_value,
};
pub use policy::{MediaPolicy, ScopedMediaOverride, ScopedMediaRule};
pub use resolve::UrlResolveConfig;
pub use spots::{Holder, Spot};

use crate::image_transform_cache::ImageTransformCache;
use crate::urp::{Medium, Request, Response, Role, StreamEvent};
use compress::{Calls, Compressor};
use resolve::Resolver;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(crate) struct MediaRuntime<'a> {
    pub cache: &'a Arc<ImageTransformCache>,
    pub http: &'a crate::ssrf::UntrustedHttpClient,
}

/// Fetches and compresses the images of a request.
pub(crate) async fn apply_request(
    policies: &[&MediaPolicy],
    model: &str,
    request: &mut Request,
    runtime: MediaRuntime<'_>,
) -> Result<(), String> {
    let (resolve, compress) = MediaPolicy::resolve_input_layers(policies, model);
    if let Some(config) = resolve {
        let mut resolver = Resolver::new(config.clone());
        resolver.run(&mut request.spots(), runtime.http).await;
    }
    let Some(config) = compress else {
        return Ok(());
    };
    let mut compressor = Compressor::new(runtime.cache, config);
    let mut spots = request.spots();
    // A mask has to keep the size of its image and its transparency.
    if spots.iter().any(Spot::is_mask) {
        return Ok(());
    }
    compressor.spots(&mut spots, &Role::User).await?;
    let arguments = compress::in_nodes(&mut request.input.nodes);
    compressor.arguments(arguments).await
}

/// Fetches and compresses the images of one response, complete or in pieces.
pub(crate) struct Output {
    resolve: Option<Resolver>,
    compress: Option<ImageCompressConfig>,
    calls: Calls,
}

impl Output {
    pub fn new(policies: &[&MediaPolicy], model: &str) -> Self {
        let (resolve, compress) = MediaPolicy::resolve_output_layers(policies, model);
        Self {
            resolve: resolve.cloned().map(Resolver::new),
            compress: compress.copied(),
            calls: Calls::default(),
        }
    }

    pub fn has_work(&self) -> bool {
        self.resolve.is_some() || self.compress.is_some()
    }

    pub async fn response(
        &mut self,
        mut response: Response,
        runtime: MediaRuntime<'_>,
    ) -> Result<Response, String> {
        if self.images(&mut response.output, runtime).await?
            && let Some(native) = &mut response.head.native
        {
            spots::forget_bytes_at_top(native);
        }
        if let Some(config) = &self.compress {
            let arguments = compress::in_nodes(&mut response.output.nodes);
            Compressor::new(runtime.cache, config)
                .arguments(arguments)
                .await?;
        }
        Ok(response)
    }

    /// Takes the events of one native frame.
    pub async fn events(
        &mut self,
        mut events: Vec<StreamEvent>,
        runtime: MediaRuntime<'_>,
    ) -> Result<Vec<StreamEvent>, String> {
        if self.images(events.as_mut_slice(), runtime).await? {
            let frames = events.iter_mut().filter_map(|event| event.frame.as_mut());
            for native in frames.filter_map(|frame| frame.native.as_mut()) {
                spots::forget_bytes_at_top(native);
            }
        }
        if let Some(config) = &self.compress {
            let arguments = self.calls.in_events(&mut events);
            Compressor::new(runtime.cache, config)
                .arguments(arguments)
                .await?;
        }
        Ok(events)
    }

    /// Returns whether an image changed.
    async fn images(
        &mut self,
        holder: &mut (impl Holder + ?Sized),
        runtime: MediaRuntime<'_>,
    ) -> Result<bool, String> {
        let mut spots = holder.spots();
        if spots.is_empty() {
            return Ok(false);
        }
        let mut changed = false;
        if let Some(resolver) = &mut self.resolve {
            changed |= resolver.run(&mut spots, runtime.http).await;
        }
        if let Some(config) = &self.compress {
            let mut compressor = Compressor::new(runtime.cache, config);
            changed |= compressor.spots(&mut spots, &Role::Assistant).await?;
        }
        Ok(changed)
    }
}

/// Names the type of generated speech after the `audio.format` of the request. A Chat answer does
/// not repeat it, and a client of another protocol needs it.
pub(crate) fn name_speech(holder: &mut (impl Holder + ?Sized), format: &str) {
    let Some(media_type) = bytes::speech_type(format) else {
        return;
    };
    for spot in holder.spots() {
        if spot.medium == Medium::Audio && *spot.role == Role::Assistant {
            spot.media_type.get_or_insert_with(|| media_type.to_owned());
        }
    }
}
