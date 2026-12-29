mod api;
mod store;
pub(crate) use api::{get, update};
pub(crate) use store::{bootstrap, poll, seed};

use crate::{captcha::CapVerifier, node_config::NodeSettings};
use monoize_core::client_ip::TrustedProxyConfig;
use monoize_core::runtime_settings::{Options, current, publish, ranges};
use serde_json::Value;
use std::sync::Arc;

const SECRETS: &[&str] = &["replica_token", "cap_secret_key", "upstream_proxy_url"];

pub(crate) fn node(options: &Options) -> Result<NodeSettings, String> {
    use crate::node_config::NodeRole;
    use std::time::Duration;
    let optional = |s: &String| (!s.is_empty()).then(|| s.clone());
    Ok(NodeSettings {
        role: match options.node_role.as_str() {
            "primary" => NodeRole::Primary,
            "replica" => NodeRole::Replica,
            _ => return Err("node_role must be primary or replica".into()),
        },
        replica_primary_url: optional(&options.primary_internal_url),
        replica_token: optional(&options.replica_token),
        replica_id: optional(&options.replica_id),
        upstream_proxy_url: optional(&options.upstream_proxy_url),
        config_poll_interval: Duration::from_secs(options.config_poll_interval_seconds as u64),
        metering_ship_interval: Duration::from_secs(options.metering_ship_interval_seconds as u64),
        metering_ship_batch_max_entries: options.metering_ship_batch_max_entries,
        metering_spool_dir: std::path::PathBuf::from(&options.replica_metering_spool_dir),
        metering_spool_max_bytes: options.replica_metering_spool_max_bytes as u64,
    })
}

pub(crate) fn captcha(options: &Options) -> Result<CapVerifier, String> {
    match (
        options.cap_api_endpoint.is_empty(),
        options.cap_secret_key.is_empty(),
    ) {
        (true, true) => Ok(CapVerifier::builtin()),
        (false, false) => {
            CapVerifier::configured(&options.cap_api_endpoint, options.cap_secret_key.clone())
        }
        _ => Err("cap_api_endpoint and cap_secret_key must be configured together".into()),
    }
}

pub(crate) fn validate(options: &Options, dsn: &str) -> Result<(), String> {
    options.validate()?;
    node(options)?
        .validate_for_dsn(dsn)
        .map_err(|(_, message)| message)?;
    TrustedProxyConfig::parse(&options.trusted_proxy_cidrs)?;
    if !options.primary_internal_url.is_empty() {
        let url = reqwest::Url::parse(&options.primary_internal_url)
            .map_err(|_| "Invalid primary_internal_url")?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(
                "primary_internal_url requires an HTTP(S) base URL without credentials or query"
                    .into(),
            );
        }
    }
    captcha(options)?;
    tracing_subscriber::EnvFilter::try_new(&options.log_filter)
        .map_err(|_| "Invalid log_filter")?;
    Ok(())
}
