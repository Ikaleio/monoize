//! Shared release verification. Callers own scheduling, proxy policy and installation.
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, Response};
use ring::signature::{ED25519, UnparsedPublicKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io, time::Duration};
use tokio::io::{AsyncWrite, AsyncWriteExt};

const RELEASES: &str = "https://monoize.dev/releases";
const PUBLIC_KEY: &str = include_str!("../public-key.b64");
const MAX_MANIFEST: usize = 64 * 1024;
const MAX_ASSET: u64 = 512 * 1024 * 1024;

/// Stable error names for the desktop subprocess. Never expose proxy credentials or redirect URLs.
#[derive(Clone, Copy, Debug)]
pub enum Error {
    Network,
    Signature,
    Manifest,
    Unavailable,
    Integrity,
    Io,
    Config,
}

impl Error {
    /// The error word used on stderr.
    pub fn code(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Signature => "signature",
            Self::Manifest => "manifest",
            Self::Unavailable => "unavailable",
            Self::Integrity => "integrity",
            Self::Io => "io",
            Self::Config => "config",
        }
    }
}

impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Io
    }
}

/// Platform used by native archives, including glibc installations of the static Linux build.
pub fn native_target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-musl"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-musl"),
        _ => None,
    }
}

#[derive(Deserialize, Serialize)]
struct Asset {
    filename: String,
    size: u64,
    sha256: String,
}

/// A signature-verified release, before platform selection.
#[derive(Deserialize)]
struct Release {
    version: String,
    tag: String,
    notes_url: String,
    products: BTreeMap<String, BTreeMap<String, Asset>>,
}

/// Exact signed bytes, safe to cache but not to trust until verified again.
pub struct Manifest {
    release: Release,
    signed: Vec<u8>,
}

/// Verified file metadata with a download URL restricted to the release origin.
#[derive(Serialize)]
pub struct Update<'a> {
    pub version: &'a str,
    pub notes_url: &'a str,
    pub download_url: String,
    #[serde(flatten)]
    asset: &'a Asset,
}

/// Use one explicit proxy, no referrer, and HTTPS at every redirect hop.
pub fn client(proxy: Option<&str>) -> Result<Client, Error> {
    let mut builder = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .referer(false);
    if let Some(url) = proxy {
        builder = builder.proxy(reqwest::Proxy::all(url).map_err(|_| Error::Network)?);
    }
    builder.build().map_err(|_| Error::Network)
}

async fn get(client: &Client, url: &str, seconds: u64) -> Result<Response, Error> {
    let response = client
        .get(url)
        .timeout(Duration::from_secs(seconds))
        .send()
        .await
        .map_err(|_| Error::Network)?;
    if !response.status().is_success() || response.url().scheme() != "https" {
        return Err(Error::Network);
    }
    Ok(response)
}

async fn read_limited(client: &Client, file: &str, limit: usize) -> Result<Vec<u8>, Error> {
    let mut response = get(client, &format!("{RELEASES}/{file}"), 8).await?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Network)? {
        if chunk.len() > limit - bytes.len() {
            return Err(Error::Manifest);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

impl Manifest {
    /// Keep the highest authenticated release even when a mirror replays an older one.
    pub fn check_floor(&self, cached: Option<&Self>) -> Result<(), Error> {
        if let Some(previous) = cached {
            let version = |m: &Self| Version::parse(&m.release.version).expect("verified version");
            if version(self) < version(previous) {
                return Err(Error::Manifest);
            }
        }
        Ok(())
    }

    /// Retrieve both files concurrently, then authenticate the exact JSON bytes.
    pub async fn fetch(client: &Client) -> Result<Self, Error> {
        let (mut signed, body) = tokio::try_join!(
            read_limited(client, "latest.json.sig", 64),
            read_limited(client, "latest.json", MAX_MANIFEST)
        )?;
        if signed.len() != 64 {
            return Err(Error::Signature);
        }
        signed.extend_from_slice(&body);
        Self::verify(signed)
    }

    /// Binary cache format: 64-byte detached Ed25519 signature followed by the original JSON.
    pub fn signed_bytes(&self) -> &[u8] {
        &self.signed
    }

    /// Re-verify a cached manifest before using any field from it.
    pub fn verify(signed: Vec<u8>) -> Result<Self, Error> {
        let (sig, body) = signed.split_at_checked(64).ok_or(Error::Signature)?;
        if body.len() > MAX_MANIFEST {
            return Err(Error::Manifest);
        }
        let key = STANDARD
            .decode(PUBLIC_KEY.trim())
            .map_err(|_| Error::Signature)?;
        UnparsedPublicKey::new(&ED25519, key)
            .verify(body, sig)
            .map_err(|_| Error::Signature)?;
        let release: Release = serde_json::from_slice(body).map_err(|_| Error::Manifest)?;
        let version = Version::parse(&release.version).map_err(|_| Error::Manifest)?;
        if !version.pre.is_empty()
            || !version.build.is_empty()
            || release.tag != format!("v{version}")
            || !release.notes_url.starts_with("https://")
        {
            return Err(Error::Manifest);
        }
        Ok(Self { release, signed })
    }

    /// Return a matching file only when its stable version is newer than the running build.
    pub fn newer(
        &self,
        product: &str,
        target: &str,
        current: &str,
    ) -> Result<Option<Update<'_>>, Error> {
        let release = &self.release;
        let parse = |v: &str| Version::parse(v).map_err(|_| Error::Manifest);
        if !parse(&release.version)?
            .cmp_precedence(&parse(current)?)
            .is_gt()
        {
            return Ok(None);
        }
        let asset = release
            .products
            .get(product)
            .and_then(|platforms| platforms.get(target))
            .ok_or(Error::Unavailable)?;
        if !(1..=MAX_ASSET).contains(&asset.size)
            || asset.sha256.len() != 64
            || !asset.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || !asset
                .filename
                .starts_with(&format!("{product}-{}-", release.tag))
            || !asset
                .filename
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err(Error::Manifest);
        }
        Ok(Some(Update {
            version: &release.version,
            notes_url: &release.notes_url,
            download_url: format!("{RELEASES}/{}/{}", release.tag, asset.filename),
            asset,
        }))
    }
}

impl Update<'_> {
    /// Authenticated basename suitable for use inside a private staging directory.
    pub fn filename(&self) -> &str {
        &self.asset.filename
    }

    /// Stream to an unpublished staging file. The caller discards it on any error.
    pub async fn download(
        &self,
        client: &Client,
        file: &mut (impl AsyncWrite + Unpin),
        mut progress: impl FnMut(u64, u64),
    ) -> Result<(), Error> {
        let mut response = get(client, &self.download_url, 600).await?;
        let size = self.asset.size;
        if response.content_length().is_some_and(|len| len != size) {
            return Err(Error::Integrity);
        }
        let mut received = 0;
        let mut digest = Sha256::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Network)? {
            received += chunk.len() as u64;
            if received > size {
                return Err(Error::Integrity);
            }
            digest.update(&chunk);
            file.write_all(&chunk).await?;
            progress(received, size);
        }
        if received != size || hex::encode(digest.finalize()) != self.asset.sha256 {
            return Err(Error::Integrity);
        }
        file.flush().await?;
        Ok(())
    }
}
