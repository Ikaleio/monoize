use super::*;

/// Fields to update on one user. An absent field leaves its stored value unchanged.
#[derive(Default)]
pub struct UpdateUserInput<'a> {
    pub username: Option<&'a str>,
    pub password: Option<&'a str>,
    pub role: Option<UserRole>,
    pub enabled: Option<bool>,
    pub balance_nano_usd: Option<&'a str>,
    pub balance_unlimited: Option<bool>,
    pub email: Option<Option<&'a str>>,
    pub include_public_groups: Option<bool>,
    pub group_ids: Option<&'a [String]>,
}

const USER_SELECT_COLUMNS: &str = "id, username, password_hash, role, created_at, updated_at, \
     last_login_at, enabled, balance_nano_usd, balance_unlimited, email, include_public_groups";

impl UserStore {
    pub fn hash_password(password: &str) -> Result<String, String> {
        let salt = SaltString::generate(&mut OsRng);
        let argon2 = Argon2::default();
        argon2
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|e| e.to_string())
    }

    pub fn verify_password(password: &str, hash: &str) -> Result<bool, String> {
        let parsed_hash = PasswordHash::new(hash).map_err(|e| e.to_string())?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed_hash)
            .is_ok())
    }

    /// Runs Argon2 outside the Tokio worker pool so request futures remain schedulable.
    pub async fn hash_password_async(password: &str) -> Result<String, String> {
        let password = password.to_string();
        tokio::task::spawn_blocking(move || Self::hash_password(&password))
            .await
            .map_err(|error| format!("password hashing task failed: {error}"))?
    }

    pub async fn verify_password_async(password: &str, hash: &str) -> Result<bool, String> {
        let password = password.to_string();
        let hash = hash.to_string();
        tokio::task::spawn_blocking(move || Self::verify_password(&password, &hash))
            .await
            .map_err(|error| format!("password verification task failed: {error}"))?
    }

    pub async fn user_count(&self) -> Result<i64, String> {
        let row = self.db.read()
            .query_one_raw(self.db.stmt(
                "SELECT COUNT(*) as count FROM users WHERE substr(lower(username), 1, 9) != '_monoize_'",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let row = row.ok_or_else(|| "no count row".to_string())?;
        row.try_get::<i64>("", "count").map_err(|e| e.to_string())
    }

    /// Create a user with `include_public_groups` and optional private `group_ids`.
    pub async fn create_user(
        &self,
        username: &str,
        password: &str,
        role: UserRole,
        include_public_groups: bool,
        group_ids: &[String],
    ) -> Result<User, String> {
        let id = uuid::Uuid::new_v4().to_string();
        let password_hash = Self::hash_password_async(password).await?;
        let now = Timestamp::now();
        let group_ids = self.validate_assigned_group_ids(group_ids).await?;

        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|e| e.to_string())?;
        tx.execute_raw(self.db.stmt(
            r#"INSERT INTO users (id, username, password_hash, role, created_at, updated_at, enabled, balance_nano_usd, balance_unlimited, include_public_groups)
               VALUES ($1, $2, $3, $4, $5, $6, 1, '0', 0, $7)"#,
            vec![
                id.clone().into(),
                username.into(),
                password_hash.clone().into(),
                role.as_str().into(),
                crate::timestamps::rfc3339(now).into(),
                crate::timestamps::rfc3339(now).into(),
                SeaValue::Int(Some(if include_public_groups { 1 } else { 0 })),
            ],
        ))
        .await
        .map_err(|e| e.to_string())?;
        if !group_ids.is_empty() {
            self.replace_user_groups_tx(&tx, &id, &group_ids).await?;
        }
        tx.commit().await.map_err(|e| e.to_string())?;

        Ok(User {
            id,
            username: username.to_string(),
            password_hash,
            role,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            enabled: true,
            balance_nano_usd: "0".to_string(),
            balance_unlimited: false,
            email: None,
            include_public_groups,
            group_ids,
        })
    }

    pub async fn register_user_atomic(
        &self,
        username: &str,
        password: &str,
        registration_enabled: bool,
    ) -> Result<User, RegisterUserError> {
        let _registration_guard = self.registration_lock.lock().await;
        let user_count = self
            .user_count()
            .await
            .map_err(RegisterUserError::Storage)?;
        if user_count != 0 && !registration_enabled {
            return Err(RegisterUserError::RegistrationDisabled);
        }
        if self
            .get_user_by_username(username)
            .await
            .map_err(RegisterUserError::Storage)?
            .is_some()
        {
            return Err(RegisterUserError::UsernameExists);
        }
        let role = if user_count == 0 {
            UserRole::SuperAdmin
        } else {
            UserRole::User
        };
        self.create_user(username, password, role, true, &[])
            .await
            .map_err(RegisterUserError::Storage)
    }

    pub async fn get_user_by_id(&self, id: &str) -> Result<Option<User>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!("SELECT {USER_SELECT_COLUMNS} FROM users WHERE id = $1"),
                vec![id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;

        if let Some(row) = row {
            let group_ids = self.load_user_group_ids(id).await?;
            Ok(Some(self.row_to_user(&row, group_ids)?))
        } else {
            Ok(None)
        }
    }

    pub async fn get_user_by_username(&self, username: &str) -> Result<Option<User>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!("SELECT {USER_SELECT_COLUMNS} FROM users WHERE username = $1"),
                vec![username.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;

        if let Some(row) = row {
            let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
            let group_ids = self.load_user_group_ids(&id).await?;
            Ok(Some(self.row_to_user(&row, group_ids)?))
        } else {
            Ok(None)
        }
    }

    pub async fn list_users(&self) -> Result<Vec<User>, String> {
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                &format!(
                    "SELECT {USER_SELECT_COLUMNS} FROM users \
                     WHERE substr(lower(username), 1, 9) != '_monoize_' \
                     ORDER BY created_at DESC, id DESC"
                ),
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let mut groups_map = self.load_all_user_groups_map().await?;
        rows.iter()
            .map(|row| {
                let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
                let group_ids = groups_map.remove(&id).unwrap_or_default();
                self.row_to_user(row, group_ids)
            })
            .collect()
    }

    pub async fn update_user(&self, id: &str, input: UpdateUserInput<'_>) -> Result<(), String> {
        let UpdateUserInput {
            username,
            password,
            role,
            enabled,
            balance_nano_usd,
            balance_unlimited,
            email,
            include_public_groups,
            group_ids,
        } = input;
        let revokes_sessions = password.is_some() || role.is_some() || enabled == Some(false);
        if balance_nano_usd.is_some() || balance_unlimited.is_some() {
            self.wait_for_balance_writes(id)
                .await
                .map_err(|error| error.message)?;
        }
        let password_hash = match password {
            Some(password) => Some(Self::hash_password_async(password).await?),
            None => None,
        };
        let validated_groups = match group_ids {
            Some(ids) => Some(self.validate_assigned_group_ids(ids).await?),
            None => None,
        };
        let mut set_clauses = Vec::new();
        let mut values: Vec<SeaValue> = Vec::new();
        let mut idx = 1usize;

        if let Some(u) = username {
            set_clauses.push(format!("username = ${idx}"));
            values.push(u.into());
            idx += 1;
        }
        if let Some(password_hash) = password_hash {
            set_clauses.push(format!("password_hash = ${idx}"));
            values.push(password_hash.into());
            idx += 1;
        }
        if let Some(r) = role {
            set_clauses.push(format!("role = ${idx}"));
            values.push(r.as_str().into());
            idx += 1;
        }
        if let Some(e) = enabled {
            set_clauses.push(format!("enabled = ${idx}"));
            values.push(SeaValue::Int(Some(if e { 1 } else { 0 })));
            idx += 1;
        }
        if let Some(balance) = balance_nano_usd {
            parse_nano_usd(balance)?;
            set_clauses.push(format!("balance_nano_usd = ${idx}"));
            values.push(balance.into());
            idx += 1;
        }
        if let Some(unlimited) = balance_unlimited {
            set_clauses.push(format!("balance_unlimited = ${idx}"));
            values.push(SeaValue::Int(Some(if unlimited { 1 } else { 0 })));
            idx += 1;
        }
        if let Some(email_opt) = email {
            match email_opt {
                Some(e) if !e.trim().is_empty() => {
                    set_clauses.push(format!("email = ${idx}"));
                    values.push(e.trim().into());
                    idx += 1;
                }
                _ => {
                    set_clauses.push("email = NULL".to_string());
                }
            }
        }
        if let Some(include_public) = include_public_groups {
            set_clauses.push(format!("include_public_groups = ${idx}"));
            values.push(SeaValue::Int(Some(if include_public { 1 } else { 0 })));
            idx += 1;
        }
        if set_clauses.is_empty() && validated_groups.is_none() {
            return Ok(());
        }

        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|e| e.to_string())?;
        if !set_clauses.is_empty() {
            set_clauses.push(format!("updated_at = ${idx}"));
            values.push(crate::timestamps::rfc3339(Timestamp::now()).into());
            idx += 1;
            values.push(id.into());
            let query = format!(
                "UPDATE users SET {} WHERE id = ${idx}",
                set_clauses.join(", ")
            );
            tx.execute_raw(self.db.stmt(&query, values))
                .await
                .map_err(|e| e.to_string())?;
        }
        if let Some(ids) = &validated_groups {
            self.replace_user_groups_tx(&tx, id, ids).await?;
        }
        if revokes_sessions {
            self.delete_user_sessions_tx(&tx, id).await?;
        }

        tx.commit().await.map_err(|e| e.to_string())?;

        self.api_key_cache.invalidate_by_user_id(id);
        if balance_nano_usd.is_some() || balance_unlimited.is_some() {
            self.balance_cache.invalidate(id);
        }

        Ok(())
    }

    pub async fn admin_update_user_atomic(
        &self,
        id: &str,
        input: AdminUpdateUserInput,
        actor_user_id: &str,
    ) -> Result<(), BalanceMutationError> {
        let Some(parsed) = parse_admin_user_update(input)? else {
            return Ok(());
        };
        let password_hash = match parsed.password.as_deref() {
            Some(password) => Some(Self::hash_password_async(password).await?),
            None => None,
        };
        let validated_groups = match parsed.group_ids.as_deref() {
            Some(ids) => Some(self.validate_assigned_group_ids(ids).await?),
            None => None,
        };
        if parsed.has_balance_change {
            self.wait_for_balance_writes(id)
                .await
                .map_err(|error| error.message)?;
        }

        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|e| e.to_string())?;
        let current = self
            .lock_user_balance_tx(&tx, id)
            .await
            .map_err(|error| error.message)?;
        if parsed
            .expected_balance
            .is_some_and(|expected| expected != current.balance)
        {
            return Err(BalanceMutationError::BalanceChanged);
        }
        let new_balance = match (parsed.balance, parsed.delta) {
            (Some(balance), _) => balance,
            (None, Some(delta)) => current
                .balance
                .checked_add(delta)
                .ok_or_else(|| "invalid balance: delta overflow".to_string())?,
            (None, None) => current.balance,
        };
        let writes_balance = parsed.balance.is_some() || parsed.delta.is_some();
        let new_unlimited = parsed.balance_unlimited.unwrap_or(current.unlimited);
        let now = crate::timestamps::rfc3339(Timestamp::now());
        let (sql, values) = build_admin_user_update_sql(AdminUserUpdateRow {
            id,
            username: parsed.username,
            password_hash,
            role: parsed.role,
            enabled: parsed.enabled,
            new_balance: writes_balance.then_some(new_balance),
            new_unlimited: parsed.balance_unlimited.map(|_| new_unlimited),
            email: parsed.email,
            include_public_groups: parsed.include_public_groups,
            now: &now,
        });
        tx.execute_raw(self.db.stmt(&sql, values))
            .await
            .map_err(|e| e.to_string())?;

        if let Some(ids) = &validated_groups {
            self.replace_user_groups_tx(&tx, id, ids).await?;
        }
        if parsed.revokes_sessions {
            self.delete_user_sessions_tx(&tx, id).await?;
        }
        if parsed.disable_two_factor {
            tx.execute_raw(self.db.stmt(
                "DELETE FROM user_two_factor WHERE user_id = $1",
                vec![id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        }
        if parsed.has_balance_change {
            self.record_admin_balance_adjustment_tx(
                &tx,
                AdminBalanceAdjustment {
                    user_id: id,
                    actor_user_id,
                    current,
                    new_balance,
                    new_unlimited,
                    note: parsed.balance_note,
                    now: &now,
                },
            )
            .await?;
        }
        tx.commit().await.map_err(|e| e.to_string())?;
        self.api_key_cache.invalidate_by_user_id(id);
        if parsed.has_balance_change {
            self.balance_cache.invalidate(id);
        }
        Ok(())
    }

    async fn record_admin_balance_adjustment_tx(
        &self,
        tx: &DatabaseTransaction,
        adj: AdminBalanceAdjustment<'_>,
    ) -> Result<(), BalanceMutationError> {
        let delta = adj
            .new_balance
            .checked_sub(adj.current.balance)
            .ok_or_else(|| "balance delta overflow".to_string())?;
        let mut meta = serde_json::json!({
            "actor_user_id": adj.actor_user_id,
            "before_balance_nano_usd": adj.current.balance.to_string(),
            "after_balance_nano_usd": adj.new_balance.to_string(),
            "before_balance_unlimited": adj.current.unlimited,
            "after_balance_unlimited": adj.new_unlimited,
        });
        if let Some(note) = adj.note {
            meta["note"] = Value::String(note);
        }
        self.insert_billing_ledger_tx(
            tx,
            BillingLedgerEntry {
                user_id: adj.user_id,
                kind: "admin_adjustment",
                delta_nano_usd: delta,
                balance_after_nano_usd: Some(adj.new_balance),
                meta: &meta,
                created_at_rfc3339: adj.now,
            },
        )
        .await
        .map_err(|error| error.message)?;
        Ok(())
    }

    pub async fn delete_user(&self, id: &str) -> Result<(), String> {
        self.wait_for_balance_writes(id)
            .await
            .map_err(|error| error.message)?;
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|e| e.to_string())?;
        let user_lock_sql = if self.db.is_postgres() {
            "SELECT id FROM users WHERE id = $1 FOR UPDATE"
        } else {
            "SELECT id FROM users WHERE id = $1"
        };
        let user = tx
            .query_one_raw(self.db.stmt(user_lock_sql, vec![id.into()]))
            .await
            .map_err(|e| e.to_string())?;
        if user.is_none() {
            return Err("user not found".to_string());
        }
        tx.execute_raw(self.db.stmt(
            "DELETE FROM user_groups WHERE user_id = $1",
            vec![id.into()],
        ))
        .await
        .map_err(|e| e.to_string())?;
        let result = tx
            .execute_raw(
                self.db
                    .stmt("DELETE FROM users WHERE id = $1", vec![id.into()]),
            )
            .await
            .map_err(|e| e.to_string())?;
        if result.rows_affected() != 1 {
            return Err("user not found".to_string());
        }
        tx.commit().await.map_err(|e| e.to_string())?;
        self.api_key_cache.invalidate_by_user_id(id);
        self.balance_cache.invalidate(id);
        self.plan_access.invalidate(id);
        self.sub_account_balance_cache.invalidate_all();
        Ok(())
    }

    pub async fn update_last_login(&self, id: &str) -> Result<(), String> {
        let now = Timestamp::now();
        self.db
            .write()
            .await
            .execute_raw(self.db.stmt(
                "UPDATE users SET last_login_at = $1 WHERE id = $2",
                vec![crate::timestamps::rfc3339(now).into(), id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        self.api_key_cache.invalidate_by_user_id(id);
        Ok(())
    }

    pub(crate) fn row_to_user(
        &self,
        row: &QueryResult,
        group_ids: Vec<String>,
    ) -> Result<User, String> {
        let role_str: String = row.try_get("", "role").map_err(|e| e.to_string())?;
        let role = UserRole::from_str(&role_str).ok_or_else(|| "invalid role".to_string())?;

        let last_login_at: Option<String> = row
            .try_get("", "last_login_at")
            .map_err(|e| e.to_string())?;
        let last_login_at = last_login_at
            .map(|s| crate::timestamps::parse(&s))
            .transpose()
            .map_err(|e| e.to_string())?;
        let include_public_groups = decode_required_bool(row, "include_public_groups")?;
        let balance_nano_usd: String = row
            .try_get("", "balance_nano_usd")
            .map_err(|e| e.to_string())?;
        parse_nano_usd(&balance_nano_usd)
            .map_err(|e| format!("invalid persisted user balance: {e}"))?;

        Ok(User {
            id: row.try_get("", "id").map_err(|e| e.to_string())?,
            username: row.try_get("", "username").map_err(|e| e.to_string())?,
            password_hash: row
                .try_get("", "password_hash")
                .map_err(|e| e.to_string())?,
            role,
            created_at: crate::timestamps::parse(
                &row.try_get::<String>("", "created_at")
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?,
            updated_at: crate::timestamps::parse(
                &row.try_get::<String>("", "updated_at")
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?,
            last_login_at,
            enabled: decode_required_bool(row, "enabled")?,
            balance_nano_usd,
            balance_unlimited: row
                .try_get::<i32>("", "balance_unlimited")
                .map_err(|e| e.to_string())?
                == 1,
            email: row
                .try_get::<Option<String>>("", "email")
                .map_err(|e| e.to_string())?,
            include_public_groups,
            group_ids,
        })
    }
}

struct ParsedAdminUserUpdate {
    disable_two_factor: bool,
    username: Option<String>,
    password: Option<String>,
    role: Option<UserRole>,
    enabled: Option<bool>,
    balance: Option<i128>,
    delta: Option<i128>,
    expected_balance: Option<i128>,
    balance_note: Option<String>,
    balance_unlimited: Option<bool>,
    email: Option<Option<String>>,
    include_public_groups: Option<bool>,
    group_ids: Option<Vec<String>>,
    has_balance_change: bool,
    revokes_sessions: bool,
}

struct AdminUserUpdateRow<'a> {
    id: &'a str,
    username: Option<String>,
    password_hash: Option<String>,
    role: Option<UserRole>,
    enabled: Option<bool>,
    new_balance: Option<i128>,
    new_unlimited: Option<bool>,
    email: Option<Option<String>>,
    include_public_groups: Option<bool>,
    now: &'a str,
}

struct AdminBalanceAdjustment<'a> {
    user_id: &'a str,
    actor_user_id: &'a str,
    current: LockedUserBalance,
    new_balance: i128,
    new_unlimited: bool,
    note: Option<String>,
    now: &'a str,
}

fn parse_admin_user_update(
    input: AdminUpdateUserInput,
) -> Result<Option<ParsedAdminUserUpdate>, BalanceMutationError> {
    let AdminUpdateUserInput {
        disable_two_factor,
        username,
        password,
        role,
        enabled,
        balance_nano_usd,
        balance_delta_nano_usd,
        expected_balance_nano_usd,
        balance_note,
        balance_unlimited,
        email,
        include_public_groups,
        group_ids,
    } = input;
    if balance_nano_usd.is_some() && balance_delta_nano_usd.is_some() {
        return Err("balance and balance delta are mutually exclusive"
            .to_string()
            .into());
    }
    if expected_balance_nano_usd.is_some() && balance_nano_usd.is_none() {
        return Err("expected balance requires an absolute balance"
            .to_string()
            .into());
    }
    let has_balance_change = balance_nano_usd.is_some()
        || balance_delta_nano_usd.is_some()
        || balance_unlimited.is_some();
    let revokes_sessions = password.is_some() || role.is_some() || enabled == Some(false);
    if username.is_none()
        && password.is_none()
        && role.is_none()
        && enabled.is_none()
        && !has_balance_change
        && !disable_two_factor
        && email.is_none()
        && include_public_groups.is_none()
        && group_ids.is_none()
    {
        return Ok(None);
    }
    Ok(Some(ParsedAdminUserUpdate {
        disable_two_factor,
        username,
        password,
        role,
        enabled,
        balance: balance_nano_usd
            .as_deref()
            .map(parse_nano_usd)
            .transpose()?,
        delta: balance_delta_nano_usd
            .as_deref()
            .map(parse_nano_usd)
            .transpose()?,
        expected_balance: expected_balance_nano_usd
            .as_deref()
            .map(parse_nano_usd)
            .transpose()?,
        balance_note,
        balance_unlimited,
        email,
        include_public_groups,
        group_ids,
        has_balance_change,
        revokes_sessions,
    }))
}

fn build_admin_user_update_sql(row: AdminUserUpdateRow<'_>) -> (String, Vec<SeaValue>) {
    let mut set_clauses = Vec::new();
    let mut values: Vec<SeaValue> = Vec::new();
    let mut idx = 1usize;

    if let Some(username) = row.username {
        set_clauses.push(format!("username = ${idx}"));
        values.push(username.into());
        idx += 1;
    }
    if let Some(password_hash) = row.password_hash {
        set_clauses.push(format!("password_hash = ${idx}"));
        values.push(password_hash.into());
        idx += 1;
    }
    if let Some(role) = row.role {
        set_clauses.push(format!("role = ${idx}"));
        values.push(role.as_str().into());
        idx += 1;
    }
    if let Some(enabled) = row.enabled {
        set_clauses.push(format!("enabled = ${idx}"));
        values.push(SeaValue::Int(Some(if enabled { 1 } else { 0 })));
        idx += 1;
    }
    if let Some(new_balance) = row.new_balance {
        set_clauses.push(format!("balance_nano_usd = ${idx}"));
        values.push(new_balance.to_string().into());
        idx += 1;
    }
    if let Some(new_unlimited) = row.new_unlimited {
        set_clauses.push(format!("balance_unlimited = ${idx}"));
        values.push(SeaValue::Int(Some(if new_unlimited { 1 } else { 0 })));
        idx += 1;
    }
    if let Some(email) = row.email {
        match email
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(email) => {
                set_clauses.push(format!("email = ${idx}"));
                values.push(email.into());
                idx += 1;
            }
            None => set_clauses.push("email = NULL".to_string()),
        }
    }
    if let Some(include_public_groups) = row.include_public_groups {
        set_clauses.push(format!("include_public_groups = ${idx}"));
        values.push(SeaValue::Int(Some(if include_public_groups {
            1
        } else {
            0
        })));
        idx += 1;
    }
    set_clauses.push(format!("updated_at = ${idx}"));
    values.push(row.now.into());
    idx += 1;
    values.push(row.id.into());
    (
        format!(
            "UPDATE users SET {} WHERE id = ${idx}",
            set_clauses.join(", ")
        ),
        values,
    )
}
