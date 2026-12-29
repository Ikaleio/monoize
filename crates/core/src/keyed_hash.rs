//! Keyed 128-bit hashing for in-memory indexes on hot paths.
//!
//! The secret is random per process. Every digest made with it lives only in
//! memory, so nothing needs it after a restart, and no client can craft
//! colliding inputs without it.

use std::sync::LazyLock;
use xxhash_rust::xxh3::{Xxh3, Xxh3Builder};

pub(crate) type Digest = [u8; 16];

static SECRET: LazyLock<[u8; 192]> = LazyLock::new(|| {
    let mut secret = [0; 192];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut secret)
        .expect("system randomness");
    secret
});

/// A fresh streaming hasher under the process secret.
pub(crate) fn hasher() -> Xxh3 {
    Xxh3Builder::new().with_secret(*SECRET).build()
}

pub(crate) fn digest(hasher: &Xxh3) -> Digest {
    hasher.digest128().to_le_bytes()
}

/// One-shot digest of a short input.
pub(crate) fn digest_bytes(input: &[u8]) -> Digest {
    xxhash_rust::xxh3::xxh3_128_with_secret(input, &*SECRET).to_le_bytes()
}
