//! Keeps a stored file with the account that stores it.

use super::*;
use crate::media::scope;
use crate::urp::{FileScope, Request};

/// The files that a channel can open. Another Monoize picks the account itself, so there the
/// protocol of the client stands for it.
pub(in crate::handlers) fn channel_file_scope(
    attempt: &MonoizeAttempt,
    client: DownstreamProtocol,
) -> Option<FileScope> {
    let protocol = match attempt.provider_type {
        ProviderType::Urp => attempt.source_protocol(client).wire()?,
        upstream => upstream.wire()?,
    };
    Some(scope::of_channel(
        protocol,
        &attempt.provider_id,
        &attempt.channel_id,
        &attempt.base_url,
        &attempt.api_key,
    ))
}

/// Leaves only the channels that can open every file of the request, and ties the files to the
/// account behind them.
pub(in crate::handlers) fn bind_media_request_routes(
    request: &mut Request,
    attempts: &mut Vec<MonoizeAttempt>,
    client: DownstreamProtocol,
) -> AppResult<()> {
    let files = scope::of_request(request);
    if files.is_empty() {
        return Ok(());
    }
    attempts.retain(|attempt| {
        channel_file_scope(attempt, client)
            .is_some_and(|channel| files.iter().all(|file| scope::fits(file, &channel)))
    });
    let mut channels = attempts
        .iter()
        .filter_map(|attempt| channel_file_scope(attempt, client));
    let channel = channels.next().ok_or_else(|| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "incompatible_file_reference",
            "No route matches the file reference source. Supply file bytes or a public URL.",
        )
    })?;
    if channels.any(|other| other != channel) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "ambiguous_file_reference",
            "The file reference is not bound to one provider and credential scope. Supply file bytes or use an unambiguous source route.",
        ));
    }
    scope::stamp_scope(request, &channel);
    Ok(())
}

/// Checks the files again after the rules ran, because a rule can add one.
pub(in crate::handlers) fn validate_media_request_route(
    request: &Request,
    attempt: &MonoizeAttempt,
    client: DownstreamProtocol,
) -> AppResult<()> {
    let files = scope::of_request(request);
    let channel = channel_file_scope(attempt, client);
    let fits = |file: &&FileScope| {
        channel
            .as_ref()
            .is_some_and(|channel| scope::fits(file, channel))
    };
    match files.iter().all(fits) {
        true => Ok(()),
        false => Err(scope::ForeignFile.into()),
    }
}
