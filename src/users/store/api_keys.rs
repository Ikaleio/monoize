use super::*;
use crate::users::ApiKeyGroupRoutingMode;
use monoize_core::monoize_routing::ResponsesWsMode;

const API_KEY_SELECT_COLUMNS: &str = "a.id, a.user_id, a.name, a.key_prefix, a.key, a.created_at, \
    a.expires_at, a.last_used_at, a.enabled, a.sub_account_enabled, a.sub_account_balance_nano, \
    a.model_limits, a.ip_whitelist, a.group_routing_mode, a.group_ids, a.max_multiplier, \
    a.media_policy_json, a.downstream_wire_json, a.capability_overrides_json, \
    a.transforms, a.model_redirects, a.reasoning_envelope_enabled, a.request_capture_mode, \
    a.request_capture_retention, a.responses_ws_mode, u.role AS owner_role";

fn optional_timestamp(row: &QueryResult, column: &str) -> Result<Option<Timestamp>, String> {
    row.try_get::<Option<String>>("", column)
        .map_err(|e| e.to_string())?
        .map(|value| crate::timestamps::parse(&value))
        .transpose()
        .map_err(|e| e.to_string())
}

fn initial_balance(input: &CreateApiKeyInput, is_admin: bool) -> Result<i128, String> {
    if input.sub_account_balance_nano_usd.is_some() && !is_admin {
        return Err("only admins may set an initial sub-account balance".to_string());
    }
    let initial_sub_account_balance = match input.sub_account_balance_nano_usd.as_deref() {
        Some(raw) => {
            let parsed = parse_nano_usd(raw)?;
            if raw != parsed.to_string() || parsed < 0 {
                return Err(
                    "initial sub-account balance must be a canonical non-negative integer"
                        .to_string(),
                );
            }
            parsed
        }
        None => 0,
    };
    if initial_sub_account_balance != 0 && !input.sub_account_enabled {
        return Err(
            "a non-zero sub-account balance requires sub-account billing to be enabled".to_string(),
        );
    }
    Ok(initial_sub_account_balance)
}

impl UserStore {
    async fn selected_key_groups(
        &self,
        user_id: &str,
        input: &CreateApiKeyInput,
    ) -> Result<Vec<String>, String> {
        if input.group_routing_mode != ApiKeyGroupRoutingMode::Custom {
            if !input.group_ids.is_empty() {
                return Err("group_ids requires group_routing_mode custom".to_string());
            }
            return Ok(Vec::new());
        }
        let owner = self
            .get_user_by_id(user_id)
            .await?
            .ok_or_else(|| "user not found".to_string())?;

        let group_ids = canonicalize_group_ids(&input.group_ids);
        if group_ids.is_empty() {
            return Err(
                "group_ids must be non-empty when group_routing_mode is custom".to_string(),
            );
        }
        self.validate_api_key_group_selection(&owner, &group_ids)
            .await?;
        Ok(group_ids)
    }

    pub async fn create_api_key(
        &self,
        user_id: &str,
        name: &str,
        expires_at: Option<Timestamp>,
    ) -> Result<(ApiKey, String), String> {
        self.create_api_key_extended(
            user_id,
            CreateApiKeyInput {
                name: name.to_string(),
                expires_in_days: expires_at
                    .map(|e| e.duration_since(Timestamp::now()).as_secs() / 86_400),
                sub_account_enabled: false,
                sub_account_balance_nano_usd: None,
                model_limits: Vec::new(),
                ip_whitelist: Vec::new(),
                group_routing_mode: ApiKeyGroupRoutingMode::Auto,
                group_ids: Vec::new(),
                max_multiplier: None,
                transforms: Vec::new(),
                media_policy: MediaPolicy::default(),
                downstream_wire: Default::default(),
                capability_overrides: Vec::new(),
                model_redirects: Vec::new(),
                reasoning_envelope_enabled: true,
                request_capture_mode: RequestCaptureMode::Off,
                request_capture_retention: RequestCaptureRetention::default(),
                responses_ws_mode: ResponsesWsMode::Auto,
            },
            false,
            false,
        )
        .await
    }

    async fn record_initial_balance(
        &self,
        tx: &DatabaseTransaction,
        user_id: &str,
        id: &str,
        balance: i128,
        now: Timestamp,
    ) -> Result<(), String> {
        self.insert_billing_ledger_tx(
            tx,
            BillingLedgerEntry {
                user_id,
                kind: "admin_sub_account_adjustment",
                delta_nano_usd: balance,
                balance_after_nano_usd: Some(balance),
                meta: &serde_json::json!({ "api_key_id": id, "initial": true }),
                created_at_rfc3339: &crate::timestamps::rfc3339(now),
            },
        )
        .await
        .map_err(|e| e.message)?;
        Ok(())
    }

    fn prepare_create_api_key_input(
        &self,
        input: &mut CreateApiKeyInput,
        is_admin: bool,
    ) -> Result<Vec<monoize_core::monoize_routing::redirects::CompiledModelRedirectRule>, String>
    {
        validate_positive_max_multiplier(input.max_multiplier)?;
        lower_legacy_transform_rules(
            &mut input.transforms,
            &mut input.media_policy,
            &mut input.downstream_wire,
            &mut input.capability_overrides,
        )?;
        validate_api_key_policies(Some(&input.media_policy), &input.capability_overrides)?;
        monoize_core::transforms::legacy::validate_downstream_wire(&input.downstream_wire)?;
        validate_api_key_transforms(&input.transforms, is_admin, &self.custom_transforms.get())?;
        let compiled = compile_model_redirects(&input.model_redirects)?;
        input.ip_whitelist = canonicalize_ip_whitelist(&input.ip_whitelist)?;
        input.model_limits = canonicalize_group_ids(&input.model_limits);
        Ok(compiled)
    }

    pub async fn create_api_key_extended(
        &self,
        user_id: &str,
        mut input: CreateApiKeyInput,
        caller_is_admin: bool,
        owner_is_admin: bool,
    ) -> Result<(ApiKey, String), String> {
        let compiled_model_redirects =
            self.prepare_create_api_key_input(&mut input, owner_is_admin)?;
        let initial_sub_account_balance = initial_balance(&input, caller_is_admin)?;
        let group_ids = self.selected_key_groups(user_id, &input).await?;
        let id = uuid::Uuid::new_v4().to_string();
        let key = format!("sk-{}", uuid::Uuid::new_v4().to_string().replace("-", ""));
        let key_prefix = key[..12].to_string();
        let now = Timestamp::now();
        let expires_at = input
            .expires_in_days
            .map(|days| crate::timestamps::expires_after_days(now, days))
            .transpose()?;

        let model_limits_json =
            serde_json::to_string(&input.model_limits).map_err(|e| e.to_string())?;
        let ip_whitelist_json =
            serde_json::to_string(&input.ip_whitelist).map_err(|e| e.to_string())?;
        let group_ids_json = serialize_group_ids_json(&group_ids)?;
        let model_redirects_json =
            serde_json::to_string(&input.model_redirects).map_err(|e| e.to_string())?;
        let [media_json, wire_json, caps_json] =
            crate::legacy_transform_migration::encode_policy_columns(
                &input.media_policy,
                &input.downstream_wire,
                &input.capability_overrides,
            )?;

        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|e| e.to_string())?;
        self.lock_user_balance_tx(&tx, user_id)
            .await
            .map_err(|e| e.message)?;
        tx.execute_raw(self.db.stmt(
                r#"INSERT INTO api_keys (id, user_id, name, key_prefix, key, created_at, expires_at, enabled,
                       sub_account_enabled, sub_account_balance_nano, model_limits, ip_whitelist,
                       group_routing_mode, group_ids, max_multiplier, transforms, model_redirects,
                       reasoning_envelope_enabled, request_capture_mode, request_capture_retention, responses_ws_mode,
                       media_policy_json, downstream_wire_json, capability_overrides_json)
                   VALUES ($1, $2, $3, $4, $5, $6, $7, 1, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22, $23)"#,
                vec![
                    id.clone().into(),
                    user_id.into(),
                    input.name.clone().into(),
                    key_prefix.clone().into(),
                    key.clone().into(),
                    crate::timestamps::rfc3339(now).into(),
                    expires_at.map(crate::timestamps::rfc3339).into(),
                    SeaValue::Int(Some(if input.sub_account_enabled { 1 } else { 0 })),
                    initial_sub_account_balance.to_string().into(),
                    model_limits_json.into(),
                    ip_whitelist_json.into(),
                    input.group_routing_mode.as_str().into(),
                    group_ids_json.into(),
                    input.max_multiplier.map(|v| v.to_string()).into(),
                    serde_json::to_string(&input.transforms).map_err(|e| e.to_string())?.into(),
                    model_redirects_json.into(),
                    SeaValue::Int(Some(if input.reasoning_envelope_enabled { 1 } else { 0 })),
                    input.request_capture_mode.as_str().into(),
                    input.request_capture_retention.as_str().into(),
                    input.responses_ws_mode.as_str().into(),
                    media_json,
                    wire_json,
                    caps_json,
                ],
            ))
            .await
            .map_err(|e| e.to_string())?;
        if initial_sub_account_balance != 0 {
            self.record_initial_balance(&tx, user_id, &id, initial_sub_account_balance, now)
                .await?;
        }
        tx.commit().await.map_err(|e| e.to_string())?;

        let api_key = ApiKey {
            id,
            user_id: user_id.to_string(),
            name: input.name,
            key_prefix,
            key: key.clone(),
            created_at: now,
            expires_at,
            last_used_at: None,
            enabled: true,
            sub_account_enabled: input.sub_account_enabled,
            sub_account_balance_nano: initial_sub_account_balance.to_string(),
            model_limits: input.model_limits,
            ip_whitelist: input.ip_whitelist,
            group_routing_mode: input.group_routing_mode,
            group_ids,
            max_multiplier: input.max_multiplier,
            transforms: input.transforms,
            media_policy: input.media_policy,
            downstream_wire: input.downstream_wire,
            capability_overrides: input.capability_overrides,
            model_redirects: input.model_redirects,
            compiled_model_redirects,
            reasoning_envelope_enabled: input.reasoning_envelope_enabled,
            request_capture_mode: input.request_capture_mode,
            request_capture_retention: input.request_capture_retention,
            responses_ws_mode: input.responses_ws_mode,
        };

        Ok((api_key, key))
    }

    pub async fn create_api_key_extended_with_limit(
        &self,
        user_id: &str,
        input: CreateApiKeyInput,
        caller_is_admin: bool,
        owner_is_admin: bool,
        max_per_user: i64,
    ) -> Result<(ApiKey, String), CreateApiKeyWithLimitError> {
        if max_per_user <= 0 {
            return Err(CreateApiKeyWithLimitError::InvalidRequest(
                "api_key_max_per_user must be positive".to_string(),
            ));
        }
        let _creation_guard = self.api_key_creation_lock.lock().await;
        let count = self
            .count_user_api_keys(user_id)
            .await
            .map_err(CreateApiKeyWithLimitError::InvalidRequest)?;
        if count >= max_per_user {
            return Err(CreateApiKeyWithLimitError::LimitReached {
                limit: max_per_user,
            });
        }
        self.create_api_key_extended(user_id, input, caller_is_admin, owner_is_admin)
            .await
            .map_err(CreateApiKeyWithLimitError::InvalidRequest)
    }

    pub async fn get_api_key_by_prefix(&self, prefix: &str) -> Result<Option<ApiKey>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!(
                    "SELECT {API_KEY_SELECT_COLUMNS} FROM api_keys a \
                     JOIN users u ON u.id = a.user_id WHERE a.key_prefix = $1"
                ),
                vec![prefix.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;

        match row {
            Some(row) => Ok(Some(self.row_to_api_key(&row).await?)),
            None => Ok(None),
        }
    }

    pub async fn get_api_key_by_key(&self, key: &str) -> Result<Option<ApiKey>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!(
                    "SELECT {API_KEY_SELECT_COLUMNS} FROM api_keys a \
                     JOIN users u ON u.id = a.user_id WHERE a.key = $1"
                ),
                vec![key.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;

        match row {
            Some(row) => Ok(Some(self.row_to_api_key(&row).await?)),
            None => Ok(None),
        }
    }

    pub(super) async fn get_api_key_auth_candidate(
        &self,
        key: &str,
    ) -> Result<Option<(ApiKey, User)>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!(
                    "SELECT {API_KEY_SELECT_COLUMNS},
                            u.id AS owner_id, u.username AS owner_username,
                            u.password_hash AS owner_password_hash,
                            u.created_at AS owner_created_at, u.updated_at AS owner_updated_at,
                            u.last_login_at AS owner_last_login_at, u.enabled AS owner_enabled,
                            u.balance_nano_usd AS owner_balance_nano_usd,
                            u.balance_unlimited AS owner_balance_unlimited,
                            u.email AS owner_email, u.email_verified_at,
                            u.include_public_groups AS owner_include_public_groups
                     FROM api_keys a
                     JOIN users u ON u.id = a.user_id
                     WHERE a.key = $1
                     LIMIT 1"
                ),
                vec![key.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let Some(row) = row else {
            return Ok(None);
        };
        let api_key = self.row_to_api_key(&row).await?;
        let owner_id: String = row.try_get("", "owner_id").map_err(|e| e.to_string())?;
        let role_raw: String = row.try_get("", "owner_role").map_err(|e| e.to_string())?;
        let role = UserRole::from_str(&role_raw).ok_or_else(|| "invalid role".to_string())?;
        let parse_time = |column: &str| -> Result<Timestamp, String> {
            crate::timestamps::parse(
                &row.try_get::<String>("", column)
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())
        };
        let last_login_at = row
            .try_get::<Option<String>>("", "owner_last_login_at")
            .map_err(|e| e.to_string())?
            .map(|value| crate::timestamps::parse(&value))
            .transpose()
            .map_err(|e| e.to_string())?;
        let balance_nano_usd: String = row
            .try_get("", "owner_balance_nano_usd")
            .map_err(|e| e.to_string())?;
        parse_nano_usd(&balance_nano_usd)
            .map_err(|e| format!("invalid persisted user balance: {e}"))?;
        let owner_enabled = decode_required_bool(&row, "owner_enabled")?;
        let include_public_groups = decode_required_bool(&row, "owner_include_public_groups")?;
        let group_ids = self.load_user_group_ids(&owner_id).await?;
        let user = User {
            id: owner_id,
            username: row
                .try_get("", "owner_username")
                .map_err(|e| e.to_string())?,
            password_hash: row
                .try_get("", "owner_password_hash")
                .map_err(|e| e.to_string())?,
            role,
            created_at: parse_time("owner_created_at")?,
            updated_at: parse_time("owner_updated_at")?,
            last_login_at,
            enabled: owner_enabled,
            balance_nano_usd,
            balance_unlimited: row
                .try_get::<i32>("", "owner_balance_unlimited")
                .map_err(|e| e.to_string())?
                == 1,
            email_verified: row
                .try_get::<Option<String>>("", "email_verified_at")
                .map_err(|e| e.to_string())?
                .is_some(),
            email: row
                .try_get::<Option<String>>("", "owner_email")
                .map_err(|e| e.to_string())?,
            include_public_groups,
            group_ids,
        };
        Ok(Some((api_key, user)))
    }

    pub async fn list_user_api_keys(&self, user_id: &str) -> Result<Vec<ApiKey>, String> {
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                &format!(
                    "SELECT {API_KEY_SELECT_COLUMNS} FROM api_keys a \
                     JOIN users u ON u.id = a.user_id \
                     WHERE a.user_id = $1 ORDER BY a.created_at DESC, a.id DESC"
                ),
                vec![user_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;

        let mut api_keys = Vec::with_capacity(rows.len());
        for row in &rows {
            api_keys.push(self.row_to_api_key(row).await?);
        }
        Ok(api_keys)
    }

    pub async fn count_user_api_keys(&self, user_id: &str) -> Result<i64, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                "SELECT COUNT(*) AS cnt FROM api_keys WHERE user_id = $1",
                vec![user_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "count query returned no row".to_string())?;
        row.try_get("", "cnt").map_err(|e| e.to_string())
    }

    pub async fn get_api_key_for_user(
        &self,
        id: &str,
        user_id: &str,
    ) -> Result<Option<ApiKey>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!(
                    "SELECT {API_KEY_SELECT_COLUMNS} FROM api_keys a \
                     JOIN users u ON u.id = a.user_id \
                     WHERE a.id = $1 AND a.user_id = $2"
                ),
                vec![id.into(), user_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        match row {
            Some(row) => Ok(Some(self.row_to_api_key(&row).await?)),
            None => Ok(None),
        }
    }

    pub async fn filter_user_api_key_ids(
        &self,
        user_id: &str,
        ids: &[String],
    ) -> Result<Vec<String>, String> {
        if ids.len() > api_key_batch_delete_max_ids() {
            return Err(format!(
                "batch delete accepts at most {} ids",
                api_key_batch_delete_max_ids()
            ));
        }
        let mut ids = ids.to_vec();
        ids.sort();
        ids.dedup();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = (0..ids.len())
            .map(|index| format!("${}", index + 2))
            .collect::<Vec<_>>()
            .join(", ");
        let mut values: Vec<SeaValue> = Vec::with_capacity(ids.len() + 1);
        values.push(user_id.into());
        values.extend(ids.iter().cloned().map(Into::into));
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                &format!(
                    "SELECT id FROM api_keys WHERE user_id = $1 AND id IN ({placeholders}) ORDER BY id"
                ),
                values,
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.into_iter()
            .map(|row| row.try_get("", "id").map_err(|e| e.to_string()))
            .collect()
    }

    pub async fn update_api_key_last_used(&self, id: &str) -> Result<(), String> {
        let now = Timestamp::now();
        self.db
            .write()
            .await
            .execute_raw(self.db.stmt(
                "UPDATE api_keys SET last_used_at = $1 WHERE id = $2 AND (last_used_at IS NULL OR last_used_at < $1)",
                vec![crate::timestamps::rfc3339(now).into(), id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn validate_api_key(&self, key: &str) -> Result<Option<(ApiKey, User)>, String> {
        if key.len() < 12 || key.len() > MAX_FORWARDING_API_KEY_BYTES {
            return Ok(None);
        }

        let mut loader = None;
        loop {
            let revision = self.custom_transforms.revision();
            if let Some((cached_key, cached_user)) = self.api_key_cache.get(key, revision) {
                let now = Timestamp::now();
                let not_expired = cached_key
                    .expires_at
                    .is_none_or(|expires_at| expires_at >= now);
                let is_valid = cached_key.enabled
                    && cached_user.enabled
                    && not_expired
                    && key == cached_key.key;
                if is_valid {
                    self.last_used_batcher.record(&cached_key.id, now);
                    return Ok(Some((cached_key, cached_user)));
                }

                self.api_key_cache.invalidate(key);
            }

            if loader.is_none() {
                loader = Some(self.api_key_cache.loads.lock(key).await);
                continue;
            }
            let started = std::time::Instant::now();
            let (api_key, user) = match self.get_api_key_auth_candidate(key).await? {
                Some(candidate) => candidate,
                None => return Ok(None),
            };

            if !api_key.enabled {
                return Ok(None);
            }

            if let Some(expires_at) = api_key.expires_at
                && expires_at < Timestamp::now()
            {
                return Ok(None);
            }

            if key != api_key.key {
                return Ok(None);
            }

            if !user.enabled {
                return Ok(None);
            }

            if revision != self.custom_transforms.revision()
                || !self.api_key_cache.insert_if_current(
                    key.to_string(),
                    started,
                    revision,
                    api_key.clone(),
                    user.clone(),
                )
            {
                continue;
            }

            self.last_used_batcher.record(&api_key.id, Timestamp::now());

            return Ok(Some((api_key, user)));
        }
    }

    pub async fn get_api_key_by_id(&self, id: &str) -> Result<Option<ApiKey>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!(
                    "SELECT {API_KEY_SELECT_COLUMNS} FROM api_keys a \
                     JOIN users u ON u.id = a.user_id WHERE a.id = $1"
                ),
                vec![id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;

        match row {
            Some(row) => Ok(Some(self.row_to_api_key(&row).await?)),
            None => Ok(None),
        }
    }

    pub async fn batch_delete_api_keys(&self, ids: &[String]) -> Result<usize, String> {
        self.delete_api_keys_transactional(ids).await
    }

    pub async fn delete_api_key(&self, id: &str) -> Result<(), String> {
        self.delete_api_keys_transactional(&[id.to_string()])
            .await?;
        Ok(())
    }

    pub(crate) async fn row_to_api_key(&self, row: &QueryResult) -> Result<ApiKey, String> {
        let sub_account_enabled = decode_required_bool(row, "sub_account_enabled")?;
        let sub_account_balance_nano: String = row
            .try_get("", "sub_account_balance_nano")
            .map_err(|e| e.to_string())?;
        parse_nano_usd(&sub_account_balance_nano)
            .map_err(|e| format!("invalid persisted sub-account balance: {e}"))?;

        let model_limits_str: String = row
            .try_get("", "model_limits")
            .map_err(|error| format!("invalid persisted model_limits: {error}"))?;
        let model_limits = parse_persisted_json_array(&model_limits_str, "model_limits")?;

        let ip_whitelist_str: String = row
            .try_get("", "ip_whitelist")
            .map_err(|error| format!("invalid persisted ip_whitelist: {error}"))?;
        let ip_whitelist: Vec<String> =
            parse_persisted_json_array(&ip_whitelist_str, "ip_whitelist")?;
        let ip_whitelist = canonicalize_ip_whitelist(&ip_whitelist)
            .map_err(|error| format!("invalid persisted ip_whitelist: {error}"))?;
        let group_routing_mode_raw: String = row
            .try_get("", "group_routing_mode")
            .map_err(|error| format!("invalid persisted group_routing_mode: {error}"))?;
        let group_routing_mode = ApiKeyGroupRoutingMode::parse(&group_routing_mode_raw)
            .ok_or_else(|| {
                format!("invalid persisted group_routing_mode: {group_routing_mode_raw:?}")
            })?;
        let group_ids_raw = row
            .try_get::<Option<String>>("", "group_ids")
            .map_err(|error| format!("invalid persisted api_keys.group_ids: {error}"))?;
        let group_ids = parse_group_ids_json(group_ids_raw.as_deref(), "api_keys.group_ids")?;

        let max_multiplier = row
            .try_get::<Option<String>>("", "max_multiplier")
            .map_err(|e| e.to_string())?
            .map(|value| value.parse())
            .transpose()
            .map_err(|e: String| format!("invalid persisted max_multiplier: {e}"))?;
        validate_positive_max_multiplier(max_multiplier)
            .map_err(|error| format!("invalid persisted max_multiplier: {error}"))?;
        let model_redirects_str: String = row
            .try_get("", "model_redirects")
            .map_err(|error| format!("invalid persisted model_redirects: {error}"))?;
        let user_id: String = row.try_get("", "user_id").map_err(|e| e.to_string())?;
        let owner_role = row
            .try_get::<String>("", "owner_role")
            .map_err(|error| format!("invalid persisted owner_role: {error}"))?;
        let is_admin = UserRole::from_str(&owner_role)
            .ok_or_else(|| format!("invalid persisted owner_role: {owner_role:?}"))?
            .can_manage_system();
        let mut transforms = policy_column(row, "transforms")?;
        let mut media_policy = policy_column(row, "media_policy_json")?;
        let mut downstream_wire = policy_column(row, "downstream_wire_json")?;
        let mut capability_overrides = policy_column(row, "capability_overrides_json")?;
        lower_legacy_transform_rules(
            &mut transforms,
            &mut media_policy,
            &mut downstream_wire,
            &mut capability_overrides,
        )?;
        super::sanitize_api_key_policies(&mut media_policy, &mut capability_overrides);
        let transforms =
            sanitize_api_key_transforms(transforms, is_admin, &self.custom_transforms.get());
        let model_redirects: Vec<ModelRedirectRule> =
            parse_persisted_json_array(&model_redirects_str, "model_redirects")?;
        let compiled_model_redirects = compile_model_redirects(&model_redirects)
            .map_err(|error| format!("invalid persisted model_redirects: {error}"))?;
        let reasoning_envelope_enabled = decode_required_bool(row, "reasoning_envelope_enabled")?;
        let request_capture_mode = decode_request_capture_mode(row)?;
        let request_capture_retention = decode_request_capture_retention(row)?;
        let responses_ws_mode = row
            .try_get::<Option<String>>("", "responses_ws_mode")
            .map_err(|error| format!("invalid persisted responses_ws_mode: {error}"))?
            .as_deref()
            .and_then(ResponsesWsMode::parse)
            .unwrap_or_default();

        Ok(ApiKey {
            id: row.try_get("", "id").map_err(|e| e.to_string())?,
            user_id,
            name: row.try_get("", "name").map_err(|e| e.to_string())?,
            key_prefix: row.try_get("", "key_prefix").map_err(|e| e.to_string())?,
            key: row.try_get("", "key").map_err(|e| e.to_string())?,
            created_at: crate::timestamps::parse(
                &row.try_get::<String>("", "created_at")
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?,
            expires_at: optional_timestamp(row, "expires_at")?,
            last_used_at: optional_timestamp(row, "last_used_at")?,
            enabled: decode_required_bool(row, "enabled")?,
            sub_account_enabled,
            sub_account_balance_nano,
            model_limits,
            ip_whitelist,
            group_routing_mode,
            group_ids,
            max_multiplier,
            transforms,
            media_policy,
            downstream_wire,
            capability_overrides,
            model_redirects,
            compiled_model_redirects,
            reasoning_envelope_enabled,
            request_capture_mode,
            request_capture_retention,
            responses_ws_mode,
        })
    }
}
