//! Where a stored file can be used.

use super::spots::{self, Holder};
use crate::error::AppError;
use crate::urp::{FileScope, Media, Medium, Protocol, Request, Source};
use axum::http::StatusCode;
use sha2::{Digest, Sha256};

/// The scope of a file that a channel stores. The credential counts, because a provider keeps the
/// files of each account apart.
pub fn of_channel(
    protocol: Protocol,
    provider_id: &str,
    channel_id: &str,
    base_url: &str,
    api_key: &str,
) -> FileScope {
    let mut hash = Sha256::new();
    hash.update(base_url);
    hash.update([0]);
    hash.update(api_key);
    FileScope {
        protocol,
        provider_id: Some(provider_id.to_owned()),
        channel_id: Some(channel_id.to_owned()),
        credential_scope: Some(hex::encode(hash.finalize())),
    }
}

/// The scope of an address that only its provider can open. A client of any protocol can send one.
pub fn of_address(url: &str) -> Option<FileScope> {
    // A data URL can hold megabytes, so this looks at the start first.
    let google = url
        .strip_prefix("https://generativelanguage.googleapis.com/")
        .is_some_and(|path| path.contains("/files/"));
    (google || url.starts_with("gs://")).then(|| FileScope::new(Protocol::Gemini))
}

/// Whether two protocols reach the same files. The OpenAI protocols share one storage.
pub fn shares_files(left: Protocol, right: Protocol) -> bool {
    const OPENAI: [Protocol; 3] = [
        Protocol::Responses,
        Protocol::ChatCompletion,
        Protocol::OpenaiImage,
    ];
    left == right || (OPENAI.contains(&left) && OPENAI.contains(&right))
}

/// Whether `channel` can open a file of the scope `file`. A file that a client names itself has
/// only a protocol, and fits every channel of that protocol.
pub fn fits(file: &FileScope, channel: &FileScope) -> bool {
    let FileScope {
        protocol,
        provider_id,
        channel_id,
        credential_scope,
    } = file;
    shares_files(*protocol, channel.protocol)
        && [
            (provider_id, &channel.provider_id),
            (channel_id, &channel.channel_id),
            (credential_scope, &channel.credential_scope),
        ]
        .into_iter()
        .all(|(needed, held)| needed.is_none() || needed == held)
}

/// The scopes of all files in a request. A channel can take it when it [`fits`] each of them.
pub fn of_request(request: &Request) -> Vec<&FileScope> {
    of_media(spots::media_of(&request.tools, request.input.iter()))
}

#[cfg(test)]
pub fn of_transcript(transcript: &crate::urp::Transcript) -> Vec<&FileScope> {
    of_media(spots::media_of(&[], transcript.iter()))
}

fn of_media(media: Vec<&Media>) -> Vec<&FileScope> {
    let mut found = Vec::new();
    for media in media {
        let Source::File { scope, .. } = &media.source else {
            continue;
        };
        // A client can repeat the speech of an earlier answer by its id, but cannot say which
        // channel spoke. That must not make the request ambiguous.
        let speech = media.medium == Medium::Audio && media.generated.is_some();
        if !(speech && scope.channel_id.is_none()) {
            found.push(scope);
        }
    }
    found
}

/// Ties every file that `channel` can open to that channel. Returns `false` when there is a file
/// of another channel, which keeps its scope.
///
/// The files of a request get the channel that the gateway chose, and those of a response the
/// channel that answered. A later turn then goes back to it.
pub fn stamp_scope(holder: &mut (impl Holder + ?Sized), channel: &FileScope) -> bool {
    let mut complete = true;
    for (_, scope) in files(holder) {
        complete &= tie(scope, channel).is_ok();
    }
    complete
}

/// Leaves of each scope only how the file was named, for a server with other accounts.
pub fn forget_account(holder: &mut (impl Holder + ?Sized)) {
    for (_, scope) in files(holder) {
        *scope = FileScope::new(scope.protocol);
    }
}

/// Ties each file to the scope that `known` has for its id, for a conversation that was stored in
/// its native form.
pub fn restore_scopes<'a>(
    holder: &mut (impl Holder + ?Sized),
    known: impl Fn(&str) -> Option<&'a FileScope>,
) -> Result<(), ForeignFile> {
    for (id, scope) in files(holder) {
        if let Some(channel) = known(id) {
            tie(scope, channel)?;
        }
    }
    Ok(())
}

/// A file that the channel at hand cannot open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("The file reference cannot be used with this provider or credential scope.")]
pub struct ForeignFile;

impl From<ForeignFile> for AppError {
    fn from(error: ForeignFile) -> Self {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "incompatible_file_reference",
            error.to_string(),
        )
    }
}

fn files(holder: &mut (impl Holder + ?Sized)) -> impl Iterator<Item = (&str, &mut FileScope)> {
    let is_file = |media: &Media| matches!(media.source, Source::File { .. });
    let spots = holder.spots_with(is_file).into_iter();
    spots.filter_map(|spot| match spot.source {
        Source::File { id, scope } => Some((&**id, scope)),
        _ => None,
    })
}

fn tie(scope: &mut FileScope, channel: &FileScope) -> Result<(), ForeignFile> {
    if !fits(scope, channel) {
        return Err(ForeignFile);
    }
    // The protocol tells how the file was named, so it stays.
    *scope = FileScope {
        protocol: scope.protocol,
        ..channel.clone()
    };
    Ok(())
}
