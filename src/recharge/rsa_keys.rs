use super::config_str;
use base64::{Engine, engine::general_purpose::STANDARD};
use rsa::{
    PrivateKey, PublicKey,
    pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey},
    pkcs8::{DecodePrivateKey, DecodePublicKey},
};
use serde_json::Value;

fn der(raw: &str) -> Result<Vec<u8>, String> {
    // Merchants receive either a PEM block or its unwrapped base64 payload.
    let encoded: String = raw
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("-----"))
        .flat_map(str::split_whitespace)
        .collect();
    STANDARD
        .decode(encoded)
        .map_err(|_| "invalid base64 key".into())
}

pub(super) fn private(config: &Value) -> Result<PrivateKey, String> {
    let bytes = der(config_str(config, "merchant_private_key"))?;
    PrivateKey::from_pkcs8_der(&bytes)
        .or_else(|_| PrivateKey::from_pkcs1_der(&bytes))
        .map_err(|_| "invalid merchant private key".into())
}

pub(super) fn platform(config: &Value) -> Result<PublicKey, String> {
    let bytes = der(config_str(config, "platform_public_key"))?;
    PublicKey::from_public_key_der(&bytes)
        .or_else(|_| PublicKey::from_pkcs1_der(&bytes))
        .map_err(|_| "invalid platform public key".into())
}
