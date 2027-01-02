use super::*;

impl SettingsStore {
    pub async fn new(db: DbPool) -> Result<Self, String> {
        let store = Self { db };
        store.ensure_defaults().await?;
        store.migrate_transform_rule_ids().await?;
        Ok(store)
    }

    /// Replica-side constructor per PRP11: performs no writes because defaults and
    /// canonicalization markers are guaranteed to exist once the primary has started.
    pub async fn new_read_only(db: DbPool) -> Result<Self, String> {
        Ok(Self { db })
    }

    async fn ensure_defaults(&self) -> Result<(), String> {
        let defaults = SystemSettings::default();
        let rows = settings_rows(settings_values(&defaults)?, Timestamp::now());
        let write = self.db.write().await;
        system_settings::Entity::insert_many(rows)
            .on_conflict_do_nothing()
            .exec(&*write)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn get(&self, key: &str) -> Result<Option<String>, String> {
        let row = system_settings::Entity::find_by_id(key.to_string())
            .one(self.db.read())
            .await
            .map_err(|e| e.to_string())?;

        Ok(row.map(|r| r.value))
    }

    pub(crate) async fn session_settings(&self) -> Result<SessionSettings, String> {
        let rows = system_settings::Entity::find()
            .filter(system_settings::Column::Key.is_in(["session_ttl_days", "cookie_secure"]))
            .all(self.db.read())
            .await
            .map_err(|error| error.to_string())?;
        let value = |key: &str| {
            rows.iter()
                .find(|row| row.key == key)
                .map(|row| row.value.as_str())
        };
        Ok(SessionSettings {
            ttl_days: value("session_ttl_days")
                .and_then(|days| days.parse().ok())
                .filter(|days| *days > 0)
                .unwrap_or(7),
            cookie_secure: value("cookie_secure") == Some("true"),
        })
    }

    pub async fn get_api_key_max_per_user(&self) -> Result<i64, String> {
        Ok(self
            .get("api_key_max_per_user")
            .await?
            .and_then(|value| value.parse().ok())
            .filter(|value| *value > 0)
            .unwrap_or(1000))
    }

    pub async fn get_public_settings(&self) -> Result<PublicSettings, String> {
        const PUBLIC_KEYS: &[&str] = &[
            "oauth",
            "smtp_host",
            "smtp_from",
            "site_public_origin",
            "email_verification_required",
            "registration_mode",
            "captcha_enabled",
            "cookie_secure",
            "site_name",
            "site_description",
            "api_base_url",
        ];
        let rows = system_settings::Entity::find()
            .filter(system_settings::Column::Key.is_in(PUBLIC_KEYS.iter().copied()))
            .all(self.db.read())
            .await
            .map_err(|error| error.to_string())?;
        let defaults = SystemSettings::default();
        let mut has_host = false;
        let mut has_from = false;
        let mut has_origin = false;
        let mut public = PublicSettings {
            password_signup: true,
            login_providers: Vec::new(),
            email_enabled: false,
            email_verification_required: false,
            registration_mode: defaults.registration_mode,
            captcha_enabled: defaults.captcha_enabled,
            cookie_secure: defaults.cookie_secure,
            site_name: defaults.site_name,
            site_description: defaults.site_description,
            api_base_url: defaults.api_base_url,
            cap_api_endpoint: None,
        };
        for row in rows {
            match row.key.as_str() {
                "registration_mode" => {
                    public.registration_mode = RegistrationMode::decode(&row.value)?;
                }
                "captcha_enabled" => {
                    public.captcha_enabled = decode_captcha_enabled(&row.value)?;
                }
                "cookie_secure" => public.cookie_secure = row.value == "true",
                "oauth" => {
                    let config = oauth::OAuthSettings::decode(&row.value)?;
                    public.password_signup = config.password_signup;
                    public.login_providers = config.public();
                }
                "smtp_host" => has_host = !row.value.trim().is_empty(),
                "smtp_from" => has_from = !row.value.trim().is_empty(),
                "site_public_origin" => has_origin = !row.value.trim().is_empty(),
                "email_verification_required" => {
                    public.email_verification_required = row.value == "true"
                }
                "site_name" => public.site_name = row.value,
                "site_description" => public.site_description = row.value,
                "api_base_url" => public.api_base_url = row.value,
                _ => {}
            }
        }
        public.email_enabled = has_host && has_from && has_origin;
        Ok(public)
    }

    pub async fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let now = crate::timestamps::rfc3339(Timestamp::now());

        let model = system_settings::ActiveModel {
            key: Set(key.to_string()),
            value: Set(value.to_string()),
            updated_at: Set(now),
        };

        let insert = system_settings::Entity::insert(model).on_conflict(
            OnConflict::column(system_settings::Column::Key)
                .update_columns([
                    system_settings::Column::Value,
                    system_settings::Column::UpdatedAt,
                ])
                .to_owned(),
        );

        let _write_guard = self.db.write().await;
        insert
            .exec(&*_write_guard)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn get_all(&self) -> Result<SystemSettings, String> {
        let rows = system_settings::Entity::find()
            .filter(system_settings::Column::Key.not_like("runtime/%"))
            .filter(system_settings::Column::Key.not_like("updates/%"))
            .all(self.db.read())
            .await
            .map_err(|e| e.to_string())?;

        Self::decode_settings(rows)
    }

    // Public email requests do not need routing policies, pricing maps or their credentials.
    pub(crate) async fn mail_settings(&self) -> Result<SystemSettings, String> {
        use system_settings::Column::Key;
        let rows = system_settings::Entity::find()
            .filter(
                sea_orm::Condition::any()
                    .add(Key.starts_with("smtp_"))
                    .add(Key.is_in([
                        "site_name",
                        "site_public_origin",
                        "email_verification_required",
                        "registration_mode",
                    ])),
            )
            .all(self.db.read())
            .await
            .map_err(|e| e.to_string())?;
        Self::decode_settings(rows)
    }

    fn decode_settings(rows: Vec<system_settings::Model>) -> Result<SystemSettings, String> {
        let mut settings = SystemSettings::default();
        let mut latest_update = settings.updated_at;

        for row in rows {
            if let Ok(updated_at) = crate::timestamps::parse(&row.updated_at) {
                latest_update = latest_update.max(updated_at);
            }

            match row.key.as_str() {
                "registration_mode" => {
                    settings.registration_mode = RegistrationMode::decode(&row.value)?;
                }
                "captcha_enabled" => {
                    settings.captcha_enabled = decode_captcha_enabled(&row.value)?;
                }
                "session_ttl_days" => {
                    settings.session_ttl_days = row.value.parse().unwrap_or(7);
                }
                "api_key_max_per_user" => {
                    settings.api_key_max_per_user = row.value.parse().unwrap_or(1000);
                }
                "site_name" => {
                    settings.site_name = row.value;
                }
                "site_description" => {
                    settings.site_description = row.value;
                }
                "site_public_origin" => settings.site_public_origin = row.value.trim().to_owned(),
                "oauth" => settings.oauth = oauth::OAuthSettings::decode(&row.value)?,
                "cookie_secure" => settings.cookie_secure = row.value == "true",
                "api_base_url" => {
                    settings.api_base_url = row.value;
                }
                key if migration::POLICY_KEYS.contains(&key) => {
                    settings.decode_policy(key, &row.value)?
                }
                "global_model_redirects" => {
                    if let Ok(rules) = serde_json::from_str::<Vec<ModelRedirectRule>>(&row.value)
                        && validate_model_redirects(&rules).is_ok()
                    {
                        settings.global_model_redirects = rules;
                    }
                }
                "pricing_model_aliases" => {
                    let aliases = serde_json::from_str(&row.value)
                        .map_err(|e| format!("invalid pricing_model_aliases: {e}"))?;
                    validate_pricing_model_aliases(&aliases)?;
                    settings.pricing_model_aliases = aliases;
                }
                "reasoning_suffix_map" => {
                    if let Ok(map) = serde_json::from_str(&row.value) {
                        settings.reasoning_suffix_map = map;
                    }
                }
                "codex_model_ids" => {
                    if let Ok(mut model_ids) = serde_json::from_str::<Vec<String>>(&row.value) {
                        canonicalize_codex_model_ids(&mut model_ids);
                        settings.codex_model_ids = model_ids;
                    }
                }
                "dashboard_performance_group_ids" => {
                    if let Ok(mut group_ids) = serde_json::from_str::<Vec<String>>(&row.value) {
                        canonicalize_ordered_string_ids(&mut group_ids);
                        settings.dashboard_performance_group_ids = group_ids;
                    }
                }
                "dashboard_performance_model_ids" => {
                    if let Ok(mut model_ids) = serde_json::from_str::<Vec<String>>(&row.value) {
                        canonicalize_ordered_string_ids(&mut model_ids);
                        settings.dashboard_performance_model_ids = model_ids;
                    }
                }
                "allow_free_when_unpriced" => {
                    settings.allow_free_when_unpriced = row.value.parse().unwrap_or(false);
                }
                "allow_free_when_missing_usage" => {
                    settings.allow_free_when_missing_usage = row.value.parse().unwrap_or(false);
                }
                "tool_prices" => {
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&row.value)
                        && validate_tool_prices(&value).is_ok()
                    {
                        settings.tool_prices = value;
                    }
                }
                "price_sync_new_api_base_url" => {
                    settings.price_sync_new_api_base_url = row.value;
                }
                "price_sync_new_api_token" => {
                    settings.price_sync_new_api_token = row.value;
                }
                "price_sync_auto_enabled" => {
                    settings.price_sync_auto_enabled = row.value.parse().unwrap_or(true);
                }
                "check_updates" => settings.check_updates = row.value == "true",
                "email_verification_required" => {
                    settings.email_verification_required = row.value == "true"
                }
                key if key.starts_with("smtp_") => settings.smtp.decode(key, row.value)?,
                _ => decode_routing_setting(&mut settings, row)?,
            }
        }

        settings.lower_transform_rules()?;
        settings.updated_at = latest_update;
        Ok(settings)
    }

    pub async fn update_all(
        &self,
        settings: &SystemSettings,
        save_classification_rules: bool,
    ) -> Result<SystemSettings, String> {
        let mut settings = settings.clone();
        settings.lower_transform_rules()?;
        canonicalize_codex_model_ids(&mut settings.codex_model_ids);
        canonicalize_ordered_string_ids(&mut settings.dashboard_performance_group_ids);
        canonicalize_ordered_string_ids(&mut settings.dashboard_performance_model_ids);
        settings.monoize_request_capture_max_total_bytes =
            clamp_request_capture_max_total_bytes(settings.monoize_request_capture_max_total_bytes);
        settings.monoize_affinity_idle_ttl_seconds =
            settings.monoize_affinity_idle_ttl_seconds.max(1);
        let mut values = settings_values(&settings)?;
        values.push((
            "codex_model_ids",
            serde_json::to_string(&settings.codex_model_ids).map_err(|e| e.to_string())?,
        ));
        if save_classification_rules {
            values.push((
                FAILURE_CLASSIFICATION_RULES_KEY,
                serde_json::to_string(&settings.monoize_failure_classification_rules)
                    .map_err(|error| error.to_string())?,
            ));
        }

        let committed_at = Timestamp::now();
        let transaction = self.db.begin_write().await.map_err(|e| e.to_string())?;
        save_values(&transaction, values, committed_at).await?;
        bump_config_epoch_in_tx(&self.db, &transaction).await?;
        transaction.commit().await.map_err(|e| e.to_string())?;
        settings.updated_at = committed_at;
        Ok(settings)
    }

    // Serialize first-account selection across primary processes and observe
    // registration policy changes committed while the password was being hashed.
    pub(crate) async fn lock_registration_policy(
        db: &DbPool,
        tx: &sea_orm::DatabaseTransaction,
    ) -> Result<(RegistrationMode, bool, oauth::OAuthSettings), String> {
        let lock = if db.is_postgres() { " FOR UPDATE" } else { "" };
        let select =
            format!("SELECT value FROM system_settings WHERE key = 'registration_mode'{lock}");
        let row = match tx
            .query_one_raw(db.stmt(&select, vec![]))
            .await
            .map_err(|e| e.to_string())?
        {
            Some(row) => row,
            None => {
                // Fresh migrated databases may not have run SettingsStore::ensure_defaults yet.
                tx.execute_raw(db.stmt(
                    "INSERT INTO system_settings (key, value, updated_at) VALUES ('registration_mode', 'open', $1) ON CONFLICT (key) DO NOTHING",
                    vec![crate::timestamps::rfc3339(Timestamp::now()).into()],
                ))
                .await
                .map_err(|e| e.to_string())?;
                tx.query_one_raw(db.stmt(&select, vec![]))
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "missing registration_mode".to_string())?
            }
        };
        let mode = RegistrationMode::decode(
            &row.try_get::<String>("", "value")
                .map_err(|e| e.to_string())?,
        )?;
        // Query after acquiring the row lock so PostgreSQL READ COMMITTED observes updates
        // committed alongside registration_mode in update_all.
        let required = tx
            .query_one_raw(db.stmt(
                "SELECT value FROM system_settings WHERE key = 'email_verification_required'",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?
            .map(|row| row.try_get::<String>("", "value"))
            .transpose()
            .map_err(|e| e.to_string())?
            .is_some_and(|value| value == "true");
        let methods = tx
            .query_one_raw(db.stmt(
                "SELECT value FROM system_settings WHERE key = 'oauth'",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?
            .map(|row| row.try_get::<String>("", "value"))
            .transpose()
            .map_err(|e| e.to_string())?
            .as_deref()
            .map(oauth::OAuthSettings::decode)
            .transpose()?
            .unwrap_or_default();
        Ok((mode, required, methods))
    }

    pub async fn is_captcha_enabled(&self) -> Result<bool, String> {
        match self.get("captcha_enabled").await? {
            Some(raw) => decode_captcha_enabled(&raw),
            None => Ok(true),
        }
    }

    pub async fn get_reasoning_suffix_map(&self) -> Result<HashMap<String, String>, String> {
        match self.get("reasoning_suffix_map").await? {
            Some(json_str) => serde_json::from_str(&json_str)
                .map_err(|e| format!("invalid reasoning_suffix_map JSON: {e}")),
            None => Ok(default_reasoning_suffix_map()),
        }
    }
}

fn decode_routing_setting(
    settings: &mut SystemSettings,
    row: system_settings::Model,
) -> Result<(), String> {
    match row.key.as_str() {
        "monoize_honor_rate_limit" => {
            settings.monoize_honor_rate_limit = row.value.parse().unwrap_or(false);
        }
        FAILURE_CLASSIFICATION_RULES_KEY => {
            let value = serde_json::from_str(&row.value)
                .map_err(|error| format!("invalid {FAILURE_CLASSIFICATION_RULES_KEY}: {error}"))?;
            settings.monoize_failure_classification_rules =
                parse_failure_classification_rules(&value)
                    .map_err(|(path, error)| format!("invalid {path}: {error}"))?;
        }
        "monoize_active_probe_interval_seconds" => {
            settings.monoize_active_probe_interval_seconds = row.value.parse().unwrap_or(30);
        }
        "monoize_active_probe_success_threshold" => {
            settings.monoize_active_probe_success_threshold = row.value.parse().unwrap_or(1);
        }
        "monoize_active_probe_stream" => {
            settings.monoize_active_probe_stream = row.value.parse().unwrap_or(true)
        }
        "monoize_active_probe_model" => {
            let trimmed = row.value.trim();
            settings.monoize_active_probe_model = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        "monoize_passive_failure_threshold" => {
            settings.monoize_passive_failure_threshold = row.value.parse().unwrap_or(3);
        }
        "monoize_passive_cooldown_seconds" => {
            settings.monoize_passive_cooldown_seconds = row.value.parse().unwrap_or(60);
        }
        "monoize_passive_window_seconds" => {
            settings.monoize_passive_window_seconds = row.value.parse().unwrap_or(30);
        }
        "monoize_passive_rate_limit_cooldown_seconds" => {
            settings.monoize_passive_rate_limit_cooldown_seconds = row.value.parse().unwrap_or(15);
        }
        "monoize_request_timeout_ms" => {
            settings.monoize_request_timeout_ms = row.value.parse().unwrap_or(30000);
        }
        "monoize_stream_idle_timeout_ms" if let Ok(ms) = row.value.parse() => {
            settings.monoize_stream_idle_timeout_ms = ms;
        }
        "monoize_disconnect_mode" => {
            settings.monoize_disconnect_mode =
                DisconnectMode::parse(&row.value).unwrap_or_default();
        }
        "monoize_protocol_tool_rules" => {
            settings.monoize_protocol_tool_rules = serde_json::from_str(&row.value)
                .map_err(|e| format!("invalid monoize_protocol_tool_rules JSON: {e}"))?;
        }
        "monoize_reasoning_budget_tiers" => {
            settings.monoize_reasoning_budget_tiers = serde_json::from_str(&row.value)
                .map_err(|e| format!("invalid monoize_reasoning_budget_tiers JSON: {e}"))?;
        }
        "monoize_request_capture_enabled" => {
            settings.monoize_request_capture_enabled = row.value.parse().unwrap_or(false);
        }
        "monoize_request_capture_max_total_bytes" => {
            settings.monoize_request_capture_max_total_bytes =
                clamp_request_capture_max_total_bytes(
                    row.value
                        .parse()
                        .unwrap_or(DEFAULT_REQUEST_CAPTURE_MAX_TOTAL_BYTES),
                );
        }
        "monoize_mask_sensitive_info" => {
            settings.monoize_mask_sensitive_info = row.value.parse().unwrap_or(true);
        }
        "monoize_ssrf_protection_enabled" => {
            settings.monoize_ssrf_protection_enabled = row.value.parse().unwrap_or(true);
        }
        "monoize_ssrf_allowlist" => {
            let entries: Vec<String> = serde_json::from_str(&row.value)
                .map_err(|e| format!("invalid monoize_ssrf_allowlist JSON: {e}"))?;
            if monoize_core::ssrf::SsrfPolicy::compile(true, &entries).is_ok() {
                settings.monoize_ssrf_allowlist = entries;
            }
        }
        "monoize_affinity_enabled" => {
            settings.monoize_affinity_enabled = row.value.parse().unwrap_or(true);
        }
        "monoize_affinity_idle_ttl_seconds" => {
            settings.monoize_affinity_idle_ttl_seconds =
                row.value.parse::<u64>().unwrap_or(30 * 60).max(1);
        }
        "monoize_affinity_failback_mode" => {
            settings.monoize_affinity_failback_mode =
                AffinityFailbackMode::parse(&row.value).unwrap_or_default();
        }
        "monoize_affinity_failback_delay_seconds" => {
            settings.monoize_affinity_failback_delay_seconds = row.value.parse().unwrap_or(5 * 60);
        }
        _ => {}
    }
    Ok(())
}

fn settings_values(settings: &SystemSettings) -> Result<Vec<(&'static str, String)>, String> {
    let mut values = vec![
        (
            "registration_mode",
            settings.registration_mode.as_str().into(),
        ),
        (
            "oauth",
            serde_json::to_string(&settings.oauth).map_err(|e| e.to_string())?,
        ),
        ("captcha_enabled", settings.captcha_enabled.to_string()),
        ("session_ttl_days", settings.session_ttl_days.to_string()),
        (
            "api_key_max_per_user",
            settings.api_key_max_per_user.to_string(),
        ),
        ("site_name", settings.site_name.clone()),
        ("site_description", settings.site_description.clone()),
        ("site_public_origin", settings.site_public_origin.clone()),
        ("cookie_secure", settings.cookie_secure.to_string()),
        ("api_base_url", settings.api_base_url.clone()),
        (
            "global_model_redirects",
            serde_json::to_string(&settings.global_model_redirects).map_err(|e| e.to_string())?,
        ),
        (
            "pricing_model_aliases",
            serde_json::to_string(&settings.pricing_model_aliases).map_err(|e| e.to_string())?,
        ),
        (
            "reasoning_suffix_map",
            serde_json::to_string(&settings.reasoning_suffix_map).map_err(|e| e.to_string())?,
        ),
        (
            "dashboard_performance_group_ids",
            serde_json::to_string(&settings.dashboard_performance_group_ids)
                .map_err(|e| e.to_string())?,
        ),
        (
            "dashboard_performance_model_ids",
            serde_json::to_string(&settings.dashboard_performance_model_ids)
                .map_err(|e| e.to_string())?,
        ),
        (
            "monoize_affinity_enabled",
            settings.monoize_affinity_enabled.to_string(),
        ),
        (
            "monoize_affinity_idle_ttl_seconds",
            settings
                .monoize_affinity_idle_ttl_seconds
                .max(1)
                .to_string(),
        ),
        (
            "monoize_affinity_failback_mode",
            settings.monoize_affinity_failback_mode.as_str().to_string(),
        ),
        (
            "monoize_affinity_failback_delay_seconds",
            settings.monoize_affinity_failback_delay_seconds.to_string(),
        ),
        (
            "allow_free_when_unpriced",
            settings.allow_free_when_unpriced.to_string(),
        ),
        (
            "allow_free_when_missing_usage",
            settings.allow_free_when_missing_usage.to_string(),
        ),
        (
            "tool_prices",
            serde_json::to_string(&settings.tool_prices).map_err(|e| e.to_string())?,
        ),
        (
            "price_sync_new_api_base_url",
            settings.price_sync_new_api_base_url.clone(),
        ),
        (
            "price_sync_new_api_token",
            settings.price_sync_new_api_token.clone(),
        ),
        (
            "price_sync_auto_enabled",
            settings.price_sync_auto_enabled.to_string(),
        ),
        ("check_updates", settings.check_updates.to_string()),
    ];

    values.push((
        "email_verification_required",
        settings.email_verification_required.to_string(),
    ));
    values.extend(settings.smtp.values());
    values.extend(settings.policy_values()?);
    append_routing_values(&mut values, settings)?;
    Ok(values)
}

fn append_routing_values(
    values: &mut Vec<(&'static str, String)>,
    settings: &SystemSettings,
) -> Result<(), String> {
    values.extend([
        (
            "monoize_honor_rate_limit",
            settings.monoize_honor_rate_limit.to_string(),
        ),
        (
            "monoize_active_probe_interval_seconds",
            settings.monoize_active_probe_interval_seconds.to_string(),
        ),
        (
            "monoize_active_probe_success_threshold",
            settings.monoize_active_probe_success_threshold.to_string(),
        ),
        (
            "monoize_active_probe_stream",
            settings.monoize_active_probe_stream.to_string(),
        ),
        (
            "monoize_active_probe_model",
            settings
                .monoize_active_probe_model
                .clone()
                .unwrap_or_default(),
        ),
        (
            "monoize_passive_failure_threshold",
            settings.monoize_passive_failure_threshold.to_string(),
        ),
        (
            "monoize_passive_cooldown_seconds",
            settings.monoize_passive_cooldown_seconds.to_string(),
        ),
        (
            "monoize_passive_window_seconds",
            settings.monoize_passive_window_seconds.to_string(),
        ),
        (
            "monoize_passive_rate_limit_cooldown_seconds",
            settings
                .monoize_passive_rate_limit_cooldown_seconds
                .to_string(),
        ),
        (
            "monoize_request_timeout_ms",
            settings.monoize_request_timeout_ms.to_string(),
        ),
        (
            "monoize_stream_idle_timeout_ms",
            settings.monoize_stream_idle_timeout_ms.to_string(),
        ),
        (
            "monoize_disconnect_mode",
            settings.monoize_disconnect_mode.as_str().to_string(),
        ),
        (
            "monoize_protocol_tool_rules",
            serde_json::to_string(&settings.monoize_protocol_tool_rules)
                .map_err(|e| e.to_string())?,
        ),
        (
            "monoize_reasoning_budget_tiers",
            serde_json::to_string(&settings.monoize_reasoning_budget_tiers)
                .map_err(|e| e.to_string())?,
        ),
        (
            "monoize_request_capture_enabled",
            settings.monoize_request_capture_enabled.to_string(),
        ),
        (
            "monoize_request_capture_max_total_bytes",
            settings.monoize_request_capture_max_total_bytes.to_string(),
        ),
        (
            "monoize_mask_sensitive_info",
            settings.monoize_mask_sensitive_info.to_string(),
        ),
        (
            "monoize_ssrf_protection_enabled",
            settings.monoize_ssrf_protection_enabled.to_string(),
        ),
        (
            "monoize_ssrf_allowlist",
            serde_json::to_string(&settings.monoize_ssrf_allowlist).map_err(|e| e.to_string())?,
        ),
    ]);
    Ok(())
}

fn settings_rows(
    values: Vec<(&str, String)>,
    timestamp: Timestamp,
) -> impl Iterator<Item = system_settings::ActiveModel> {
    let updated_at = crate::timestamps::rfc3339(timestamp);
    values
        .into_iter()
        .map(move |(key, value)| system_settings::ActiveModel {
            key: Set(key.to_owned()),
            value: Set(value),
            updated_at: Set(updated_at.clone()),
        })
}

pub(super) async fn save_values(
    tx: &sea_orm::DatabaseTransaction,
    values: Vec<(&str, String)>,
    timestamp: Timestamp,
) -> Result<(), String> {
    system_settings::Entity::insert_many(settings_rows(values, timestamp))
        .on_conflict(
            OnConflict::column(system_settings::Column::Key)
                .update_columns([
                    system_settings::Column::Value,
                    system_settings::Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec(tx)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}
