use super::{AppResult, internal};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use totp_rs::{Algorithm, Secret, TOTP};

pub(super) fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

pub(super) fn digest(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

pub(super) fn recovery_codes() -> Vec<String> {
    (0..8)
        .map(|_| {
            let raw = hex::encode_upper(random::<12>());
            format!(
                "{}-{}-{}-{}",
                &raw[..6],
                &raw[6..12],
                &raw[12..18],
                &raw[18..]
            )
        })
        .collect()
}

pub(super) fn recovery_hash(value: &str) -> String {
    digest(&value.replace(['-', ' '], "").to_ascii_uppercase())
}

fn totp(secret: Vec<u8>) -> AppResult<TOTP> {
    TOTP::new(Algorithm::SHA1, 6, 0, 30, secret).map_err(internal)
}

pub(super) fn generate() -> AppResult<String> {
    Ok(totp(random::<20>().to_vec())?.get_secret_base32())
}

pub(super) fn matching_step(secret: &str, code: &str, now: i64) -> AppResult<Option<i64>> {
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    let bytes = Secret::Encoded(secret.to_owned())
        .to_bytes()
        .map_err(internal)?;
    let totp = totp(bytes)?;
    let step = now / 30;
    Ok([step, step - 1, step + 1]
        .into_iter()
        .find(|s| totp.check(code, (*s * 30) as u64)))
}
