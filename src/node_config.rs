use monoize_core::http_clients::validate_http_proxy_url;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeRole {
    Primary,
    Replica,
}

impl NodeRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            NodeRole::Primary => "primary",
            NodeRole::Replica => "replica",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NodeSettings {
    pub role: NodeRole,
    pub replica_primary_url: Option<String>,
    pub replica_token: Option<String>,
    /// Optional fixed replica identity (`MONOIZE_REPLICA_ID`); validated per M9 on replicas.
    pub replica_id: Option<String>,
    pub upstream_proxy_url: Option<String>,
    pub config_poll_interval: Duration,
    pub metering_ship_interval: Duration,
    pub metering_ship_batch_max_entries: usize,
    pub metering_spool_dir: PathBuf,
    pub metering_spool_max_bytes: u64,
}

impl NodeSettings {
    pub fn primary_default() -> Self {
        crate::app::options::node(&monoize_core::runtime_settings::Options::default())
            .expect("valid default node")
    }

    /// Cross-field validation per PRP3–PRP5 and PX2. `database_dsn` participates in the
    /// replica-requires-PostgreSQL rule because backend selection is DSN-driven (DB4).
    pub fn validate(&self) -> Result<(), (&'static str, String)> {
        if let Some(proxy_url) = &self.upstream_proxy_url {
            validate_http_proxy_url(proxy_url).map_err(|detail| {
                (
                    "upstream_proxy_config_invalid",
                    format!("`MONOIZE_UPSTREAM_PROXY_URL` {detail}"),
                )
            })?;
        }
        if let Some(id) = &self.replica_id
            && crate::replica::metering::parse_uuid_v4(id).is_none()
        {
            return Err(("replica_id_invalid", "replica_id must be a UUID v4".into()));
        }
        Ok(())
    }

    pub fn validate_for_dsn(&self, database_dsn: &str) -> Result<(), (&'static str, String)> {
        self.validate()?;
        if self
            .replica_token
            .as_deref()
            .is_some_and(|token| !token.is_empty() && token.chars().count() < 32)
        {
            return Err((
                "replica_token_too_short",
                "`MONOIZE_REPLICA_TOKEN` must contain at least 32 characters".to_string(),
            ));
        }
        if self.role == NodeRole::Replica {
            let lowered = database_dsn.to_ascii_lowercase();
            if lowered.starts_with("sqlite://")
                || lowered.starts_with("sqlite:")
                || lowered.contains(":memory:")
            {
                return Err((
                    "replica_requires_postgres",
                    "a replica node requires a PostgreSQL DSN; SQLite is not supported for replicas".to_string(),
                ));
            }
            let url_ok = self
                .replica_primary_url
                .as_deref()
                .and_then(|raw| reqwest::Url::parse(raw).ok())
                .is_some_and(|url| matches!(url.scheme(), "http" | "https"));
            if !url_ok {
                return Err((
                    "replica_primary_url_required",
                    "`MONOIZE_PRIMARY_INTERNAL_URL` must be set to an absolute http(s) URL on a replica"
                        .to_string(),
                ));
            }
            if self.replica_token.as_deref().unwrap_or("").is_empty() {
                return Err((
                    "replica_token_required",
                    "`MONOIZE_REPLICA_TOKEN` must be set to a non-empty value on a replica"
                        .to_string(),
                ));
            }
        }
        Ok(())
    }

    pub fn is_replica(&self) -> bool {
        self.role == NodeRole::Replica
    }
}
