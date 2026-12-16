use super::{AppResult, internal};
use rand_core::{OsRng, RngCore};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use sha2::{Digest, Sha256};
use std::io::Write;
use totp_rs::{Algorithm, TOTP};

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

// Single-node installs keep the wrapping key outside the database. Replicas
// must share the same MONOIZE_2FA_KEY (32 random bytes encoded as hex).
fn wrapping_key(create: bool) -> AppResult<LessSafeKey> {
    let bytes = match std::env::var("MONOIZE_2FA_KEY") {
        Ok(value) => hex::decode(value.trim()).map_err(internal)?,
        Err(std::env::VarError::NotPresent) => {
            let path = std::path::Path::new("data/monoize-2fa.key");
            if create && !path.try_exists().map_err(internal)? {
                std::fs::create_dir_all("data").map_err(internal)?;
                let mut tmp = tempfile::NamedTempFile::new_in("data").map_err(internal)?;
                tmp.write_all(&random::<32>()).map_err(internal)?;
                tmp.as_file().sync_all().map_err(internal)?;
                if let Err(err) = tmp.persist_noclobber(path)
                    && err.error.kind() != std::io::ErrorKind::AlreadyExists
                {
                    return Err(internal(err));
                }
            }
            std::fs::read(path).map_err(internal)?
        }
        Err(err) => return Err(internal(err)),
    };
    Ok(LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, &bytes).map_err(internal)?,
    ))
}

fn totp(secret: Vec<u8>) -> AppResult<TOTP> {
    TOTP::new(Algorithm::SHA1, 6, 0, 30, secret).map_err(internal)
}

pub(super) fn generate(user_id: &str) -> AppResult<(String, String)> {
    let mut secret = random::<20>().to_vec();
    let base32 = totp(secret.clone())?.get_secret_base32();
    let nonce = random::<12>();
    wrapping_key(true)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(user_id.as_bytes()),
            &mut secret,
        )
        .map_err(internal)?;
    Ok((base32, hex::encode([nonce.as_slice(), &secret].concat())))
}

pub(super) fn matching_step(
    user_id: &str,
    encrypted: &str,
    code: &str,
    now: i64,
) -> AppResult<Option<i64>> {
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    let mut raw = hex::decode(encrypted).map_err(internal)?;
    let (nonce, ciphertext) = raw
        .split_at_mut_checked(12)
        .ok_or_else(|| internal("invalid secret"))?;
    let secret = wrapping_key(false)?
        .open_in_place(
            Nonce::try_assume_unique_for_key(nonce).map_err(internal)?,
            Aad::from(user_id.as_bytes()),
            ciphertext,
        )
        .map_err(internal)?;
    let totp = totp(secret.to_vec())?;
    let step = now / 30;
    Ok([step, step - 1, step + 1]
        .into_iter()
        .find(|s| totp.check(code, (*s * 30) as u64)))
}
