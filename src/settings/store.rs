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
        self.set_if_not_exists(
            "registration_enabled",
            &serde_json::to_string(&defaults.registration_enabled).unwrap(),
        )
        .await?;
        self.set_if_not_exists("captcha_enabled", &defaults.captcha_enabled.to_string())
            .await?;
        self.set_if_not_exists("session_ttl_days", &defaults.session_ttl_days.to_string())
            .await?;
        self.set_if_not_exists(
            "api_key_max_per_user",
            &defaults.api_key_max_per_user.to_string(),
        )
        .await?;
        self.set_if_not_exists("site_name", &defaults.site_name)
            .await?;
        self.set_if_not_exists("site_description", &defaults.site_description)
            .await?;
        self.set_if_not_exists("api_base_url", &defaults.api_base_url)
            .await?;
        self.set_if_not_exists(
            "global_transforms",
            &serde_json::to_string(&defaults.global_transforms)
                .unwrap_or_else(|_| "[]".to_string()),
        )
        .await?;
        self.set_if_not_exists(
            "global_model_redirects",
            &serde_json::to_string(&defaults.global_model_redirects)
                .unwrap_or_else(|_| "[]".to_string()),
        )
        .await?;
        self.set_if_not_exists(
            "pricing_model_aliases",
            &serde_json::to_string(&defaults.pricing_model_aliases).map_err(|e| e.to_string())?,
        )
        .await?;
        self.set_if_not_exists(
            "reasoning_suffix_map",
            &serde_json::to_string(&defaults.reasoning_suffix_map).unwrap(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_honor_rate_limit",
            &defaults.monoize_honor_rate_limit.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_active_probe_interval_seconds",
            &defaults.monoize_active_probe_interval_seconds.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_active_probe_success_threshold",
            &defaults.monoize_active_probe_success_threshold.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_active_probe_stream",
            &defaults.monoize_active_probe_stream.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_active_probe_model",
            &defaults
                .monoize_active_probe_model
                .clone()
                .unwrap_or_default(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_passive_failure_threshold",
            &defaults.monoize_passive_failure_threshold.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_passive_cooldown_seconds",
            &defaults.monoize_passive_cooldown_seconds.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_passive_window_seconds",
            &defaults.monoize_passive_window_seconds.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_passive_rate_limit_cooldown_seconds",
            &defaults
                .monoize_passive_rate_limit_cooldown_seconds
                .to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_request_timeout_ms",
            &defaults.monoize_request_timeout_ms.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_stream_idle_timeout_ms",
            &defaults.monoize_stream_idle_timeout_ms.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_enable_estimated_billing",
            &defaults.monoize_enable_estimated_billing.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_extra_fields_whitelist",
            &serde_json::to_string(&defaults.monoize_extra_fields_whitelist)
                .unwrap_or_else(|_| "{}".to_string()),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_billing_sensitive_fields",
            &serde_json::to_string(&defaults.monoize_billing_sensitive_fields)
                .map_err(|e| e.to_string())?,
        )
        .await?;
        self.set_if_not_exists(
            "monoize_protocol_tool_rules",
            &serde_json::to_string(&defaults.monoize_protocol_tool_rules)
                .map_err(|e| e.to_string())?,
        )
        .await?;
        self.set_if_not_exists(
            "monoize_reasoning_budget_tiers",
            &serde_json::to_string(&defaults.monoize_reasoning_budget_tiers)
                .map_err(|e| e.to_string())?,
        )
        .await?;
        self.set_if_not_exists(
            "monoize_strip_cross_protocol_nested_extra",
            &defaults
                .monoize_strip_cross_protocol_nested_extra
                .to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_request_capture_enabled",
            &defaults.monoize_request_capture_enabled.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_request_capture_max_total_bytes",
            &defaults.monoize_request_capture_max_total_bytes.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_mask_sensitive_info",
            &defaults.monoize_mask_sensitive_info.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_affinity_enabled",
            &defaults.monoize_affinity_enabled.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_affinity_idle_ttl_seconds",
            &defaults.monoize_affinity_idle_ttl_seconds.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_affinity_failback_mode",
            defaults.monoize_affinity_failback_mode.as_str(),
        )
        .await?;
        self.set_if_not_exists(
            "monoize_affinity_failback_delay_seconds",
            &defaults.monoize_affinity_failback_delay_seconds.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "allow_free_when_unpriced",
            &defaults.allow_free_when_unpriced.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "allow_free_when_missing_usage",
            &defaults.allow_free_when_missing_usage.to_string(),
        )
        .await?;
        self.set_if_not_exists(
            "tool_prices",
            &serde_json::to_string(&defaults.tool_prices).unwrap_or_else(|_| "{}".to_string()),
        )
        .await?;
        self.set_if_not_exists(
            "price_sync_new_api_base_url",
            &defaults.price_sync_new_api_base_url,
        )
        .await?;
        self.set_if_not_exists(
            "price_sync_new_api_token",
            &defaults.price_sync_new_api_token,
        )
        .await?;
        self.set_if_not_exists(
            "price_sync_auto_enabled",
            &defaults.price_sync_auto_enabled.to_string(),
        )
        .await?;
        self.set_if_not_exists("recharge_public_origin", &defaults.recharge_public_origin)
            .await?;
        self.set_if_not_exists(
            "dashboard_performance_group_ids",
            &serde_json::to_string(&defaults.dashboard_performance_group_ids)
                .unwrap_or_else(|_| "[]".to_string()),
        )
        .await?;
        self.set_if_not_exists(
            "dashboard_performance_model_ids",
            &serde_json::to_string(&defaults.dashboard_performance_model_ids)
                .unwrap_or_else(|_| "[]".to_string()),
        )
        .await?;
        Ok(())
    }

    async fn set_if_not_exists(&self, key: &str, value: &str) -> Result<(), String> {
        let now = Utc::now().to_rfc3339();
        // INSERT ... ON CONFLICT DO NOTHING — works cross-DB via sea-query
        let insert = system_settings::Entity::insert(system_settings::ActiveModel {
            key: Set(key.to_string()),
            value: Set(value.to_string()),
            updated_at: Set(now),
        })
        .on_conflict(
            OnConflict::column(system_settings::Column::Key)
                .do_nothing()
                .to_owned(),
        )
        .do_nothing();

        let _write_guard = self.db.write().await;
        insert
            .exec(&*_write_guard)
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

    pub async fn get_session_ttl_days(&self) -> Result<i64, String> {
        Ok(self
            .get("session_ttl_days")
            .await?
            .and_then(|value| value.parse().ok())
            .filter(|value| *value > 0)
            .unwrap_or(7))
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
        const PUBLIC_KEYS: [&str; 5] = [
            "registration_enabled",
            "captcha_enabled",
            "site_name",
            "site_description",
            "api_base_url",
        ];
        let rows = system_settings::Entity::find()
            .filter(system_settings::Column::Key.is_in(PUBLIC_KEYS))
            .all(self.db.read())
            .await
            .map_err(|error| error.to_string())?;
        let defaults = SystemSettings::default();
        let mut public = PublicSettings {
            registration_enabled: defaults.registration_enabled,
            captcha_enabled: defaults.captcha_enabled,
            site_name: defaults.site_name,
            site_description: defaults.site_description,
            api_base_url: defaults.api_base_url,
            cap_api_endpoint: None,
        };
        for row in rows {
            match row.key.as_str() {
                "registration_enabled" => {
                    public.registration_enabled = decode_registration_enabled(&row.value)?;
                }
                "captcha_enabled" => {
                    public.captcha_enabled = decode_captcha_enabled(&row.value)?;
                }
                "site_name" => public.site_name = row.value,
                "site_description" => public.site_description = row.value,
                "api_base_url" => public.api_base_url = row.value,
                _ => {}
            }
        }
        Ok(public)
    }

    pub async fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let now = Utc::now().to_rfc3339();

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
            .all(self.db.read())
            .await
            .map_err(|e| e.to_string())?;

        let mut settings = SystemSettings::default();
        let mut latest_update = settings.updated_at;

        for row in rows {
            if let Ok(updated_at) = DateTime::parse_from_rfc3339(&row.updated_at) {
                let updated_at = updated_at.with_timezone(&Utc);
                if updated_at > latest_update {
                    latest_update = updated_at;
                }
            }

            match row.key.as_str() {
                "registration_enabled" => {
                    settings.registration_enabled = decode_registration_enabled(&row.value)?;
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
                "api_base_url" => {
                    settings.api_base_url = row.value;
                }
                "global_transforms" => {
                    if let Ok(mut transforms) =
                        serde_json::from_str::<Vec<TransformRuleConfig>>(&row.value)
                    {
                        canonicalize_transform_rules(&mut transforms);
                        settings.global_transforms = transforms;
                    }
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
                "monoize_honor_rate_limit" => {
                    settings.monoize_honor_rate_limit = row.value.parse().unwrap_or(false);
                }
                FAILURE_CLASSIFICATION_RULES_KEY => {
                    let value = serde_json::from_str(&row.value).map_err(|error| {
                        format!("invalid {FAILURE_CLASSIFICATION_RULES_KEY}: {error}")
                    })?;
                    settings.monoize_failure_classification_rules =
                        parse_failure_classification_rules(&value)
                            .map_err(|(path, error)| format!("invalid {path}: {error}"))?;
                }
                "monoize_active_probe_interval_seconds" => {
                    settings.monoize_active_probe_interval_seconds =
                        row.value.parse().unwrap_or(30);
                }
                "monoize_active_probe_success_threshold" => {
                    settings.monoize_active_probe_success_threshold =
                        row.value.parse().unwrap_or(1);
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
                    settings.monoize_passive_rate_limit_cooldown_seconds =
                        row.value.parse().unwrap_or(15);
                }
                "monoize_request_timeout_ms" => {
                    settings.monoize_request_timeout_ms = row.value.parse().unwrap_or(30000);
                }
                "monoize_stream_idle_timeout_ms" => {
                    settings.monoize_stream_idle_timeout_ms = row.value.parse().unwrap_or(120000);
                }
                "monoize_enable_estimated_billing" => {
                    settings.monoize_enable_estimated_billing = row.value.parse().unwrap_or(true);
                }
                "monoize_extra_fields_whitelist" => {
                    if let Ok(map) = serde_json::from_str(&row.value) {
                        settings.monoize_extra_fields_whitelist = map;
                    }
                }
                "monoize_billing_sensitive_fields" => {
                    settings.monoize_billing_sensitive_fields = serde_json::from_str(&row.value)
                        .map_err(|e| {
                            format!("invalid monoize_billing_sensitive_fields JSON: {e}")
                        })?;
                }
                "monoize_protocol_tool_rules" => {
                    settings.monoize_protocol_tool_rules = serde_json::from_str(&row.value)
                        .map_err(|e| format!("invalid monoize_protocol_tool_rules JSON: {e}"))?;
                }
                "monoize_reasoning_budget_tiers" => {
                    settings.monoize_reasoning_budget_tiers = serde_json::from_str(&row.value)
                        .map_err(|e| format!("invalid monoize_reasoning_budget_tiers JSON: {e}"))?;
                }
                "monoize_strip_cross_protocol_nested_extra" => {
                    settings.monoize_strip_cross_protocol_nested_extra =
                        row.value.parse().unwrap_or(true);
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
                    settings.monoize_affinity_failback_delay_seconds =
                        row.value.parse().unwrap_or(5 * 60);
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
                "recharge_public_origin" => {
                    settings.recharge_public_origin = row.value.trim().to_string();
                }
                _ => {}
            }
        }

        settings.updated_at = latest_update;
        Ok(settings)
    }

    pub async fn update_all(
        &self,
        settings: &SystemSettings,
        save_classification_rules: bool,
    ) -> Result<SystemSettings, String> {
        let mut settings = settings.clone();
        canonicalize_transform_rules(&mut settings.global_transforms);
        canonicalize_codex_model_ids(&mut settings.codex_model_ids);
        canonicalize_ordered_string_ids(&mut settings.dashboard_performance_group_ids);
        canonicalize_ordered_string_ids(&mut settings.dashboard_performance_model_ids);
        settings.monoize_request_capture_max_total_bytes =
            clamp_request_capture_max_total_bytes(settings.monoize_request_capture_max_total_bytes);
        settings.monoize_affinity_idle_ttl_seconds =
            settings.monoize_affinity_idle_ttl_seconds.max(1);
        let mut values = vec![
            (
                "registration_enabled",
                settings.registration_enabled.to_string(),
            ),
            ("captcha_enabled", settings.captcha_enabled.to_string()),
            ("session_ttl_days", settings.session_ttl_days.to_string()),
            (
                "api_key_max_per_user",
                settings.api_key_max_per_user.to_string(),
            ),
            ("site_name", settings.site_name.clone()),
            ("site_description", settings.site_description.clone()),
            ("api_base_url", settings.api_base_url.clone()),
            (
                "global_transforms",
                serde_json::to_string(&settings.global_transforms).map_err(|e| e.to_string())?,
            ),
            (
                "global_model_redirects",
                serde_json::to_string(&settings.global_model_redirects)
                    .map_err(|e| e.to_string())?,
            ),
            (
                "pricing_model_aliases",
                serde_json::to_string(&settings.pricing_model_aliases)
                    .map_err(|e| e.to_string())?,
            ),
            (
                "reasoning_suffix_map",
                serde_json::to_string(&settings.reasoning_suffix_map).map_err(|e| e.to_string())?,
            ),
            (
                "codex_model_ids",
                serde_json::to_string(&settings.codex_model_ids).map_err(|e| e.to_string())?,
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
                "monoize_enable_estimated_billing",
                settings.monoize_enable_estimated_billing.to_string(),
            ),
            (
                "monoize_extra_fields_whitelist",
                serde_json::to_string(&settings.monoize_extra_fields_whitelist)
                    .map_err(|e| e.to_string())?,
            ),
            (
                "monoize_billing_sensitive_fields",
                serde_json::to_string(&settings.monoize_billing_sensitive_fields)
                    .map_err(|e| e.to_string())?,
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
                "monoize_strip_cross_protocol_nested_extra",
                settings
                    .monoize_strip_cross_protocol_nested_extra
                    .to_string(),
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
            (
                "recharge_public_origin",
                settings.recharge_public_origin.clone(),
            ),
        ];

        if save_classification_rules {
            values.push((
                FAILURE_CLASSIFICATION_RULES_KEY,
                serde_json::to_string(&settings.monoize_failure_classification_rules)
                    .map_err(|error| error.to_string())?,
            ));
        }

        let committed_at = Utc::now();
        let updated_at = committed_at.to_rfc3339();
        let models = values
            .into_iter()
            .map(|(key, value)| system_settings::ActiveModel {
                key: Set(key.to_string()),
                value: Set(value),
                updated_at: Set(updated_at.clone()),
            })
            .collect::<Vec<_>>();
        let transaction = self.db.begin_write().await.map_err(|e| e.to_string())?;
        system_settings::Entity::insert_many(models)
            .on_conflict(
                OnConflict::column(system_settings::Column::Key)
                    .update_columns([
                        system_settings::Column::Value,
                        system_settings::Column::UpdatedAt,
                    ])
                    .to_owned(),
            )
            .exec(&*transaction)
            .await
            .map_err(|e| e.to_string())?;
        bump_config_epoch_in_tx(&self.db, &transaction).await?;
        transaction.commit().await.map_err(|e| e.to_string())?;
        settings.updated_at = committed_at;
        Ok(settings)
    }

    async fn migrate_transform_rule_ids(&self) -> Result<(), String> {
        let Some(raw) = self.get("global_transforms").await? else {
            return Ok(());
        };
        let Ok(mut transforms) = serde_json::from_str::<Vec<TransformRuleConfig>>(&raw) else {
            tracing::warn!("skip invalid global_transforms during transform id migration");
            return Ok(());
        };
        if !canonicalize_transform_rules(&mut transforms) {
            return Ok(());
        }
        self.set(
            "global_transforms",
            &serde_json::to_string(&transforms).map_err(|e| e.to_string())?,
        )
        .await
    }

    pub async fn is_registration_enabled(&self) -> Result<bool, String> {
        match self.get("registration_enabled").await? {
            Some(raw) => decode_registration_enabled(&raw),
            None => Ok(true),
        }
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
