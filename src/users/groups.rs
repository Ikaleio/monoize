use super::UserStore;
use super::store::parse_group_ids_json;
use jiff::Timestamp;
use sea_orm::{
    ConnectionTrait, DatabaseTransaction, QueryResult, TransactionTrait, Value as SeaValue,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// One `monoize_groups` registry row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub description: String,
    pub user_selectable: bool,
    pub sort_order: i32,
    /// Place in the list that automatic routing tries. `None`: not in the list.
    pub auto_position: Option<i32>,
    pub billing_ratio: String,
    #[serde(default)]
    pub authorized_user_ids: Vec<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateGroupInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub user_selectable: bool,
    /// Append the group to the list that automatic routing tries.
    #[serde(default)]
    pub add_to_auto: bool,
    /// Omitted: append after the current last group.
    #[serde(default)]
    pub sort_order: Option<i32>,
    #[serde(default)]
    pub billing_ratio: Option<String>,
    #[serde(default)]
    pub authorized_user_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateGroupInput {
    pub name: Option<String>,
    pub description: Option<String>,
    pub user_selectable: Option<bool>,
    pub sort_order: Option<i32>,
    pub billing_ratio: Option<String>,
    pub authorized_user_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReorderGroupsInput {
    pub group_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupStoreError {
    NotFound,
    NameExists,
    InvalidName,
    InvalidDescription,
    InvalidBillingRatio,
    InvalidReorder(String),
    InvalidAutoGroups(String),
    PlanRequiresGroup,
    Storage(String),
}

const GROUP_COLUMNS: &str = "id, name, description, user_selectable, sort_order, \
     auto_position, billing_ratio, created_at, updated_at";

pub(super) fn storage(error: impl std::fmt::Display) -> GroupStoreError {
    GroupStoreError::Storage(error.to_string())
}

fn validate_name(raw: &str) -> Result<String, GroupStoreError> {
    let name = raw.trim().to_string();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(GroupStoreError::InvalidName);
    }
    Ok(name)
}

fn validate_description(raw: &str) -> Result<String, GroupStoreError> {
    let description = raw.trim().to_string();
    if description.chars().count() > 256 {
        return Err(GroupStoreError::InvalidDescription);
    }
    Ok(description)
}

fn validate_billing_ratio(raw: &str) -> Result<String, GroupStoreError> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.starts_with('+')
        || raw.starts_with('-')
        || !raw
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
        || raw.bytes().filter(|byte| *byte == b'.').count() > 1
    {
        return Err(GroupStoreError::InvalidBillingRatio);
    }
    let value = rust_decimal::Decimal::from_str_exact(raw)
        .map_err(|_| GroupStoreError::InvalidBillingRatio)?;
    if value.is_sign_negative() || value.scale() > 9 {
        return Err(GroupStoreError::InvalidBillingRatio);
    }
    let canonical = value.normalize();
    if canonical.trunc().to_string().trim_start_matches('-').len() > 12 {
        return Err(GroupStoreError::InvalidBillingRatio);
    }
    Ok(canonical.to_string())
}

fn parse_time(row: &QueryResult, column: &str) -> Result<Timestamp, GroupStoreError> {
    let raw: String = row.try_get("", column).map_err(storage)?;
    crate::timestamps::parse(&raw).map_err(storage)
}

fn row_to_group(
    row: &QueryResult,
    authorized_user_ids: Vec<String>,
) -> Result<Group, GroupStoreError> {
    Ok(Group {
        id: row.try_get("", "id").map_err(storage)?,
        name: row.try_get("", "name").map_err(storage)?,
        description: row.try_get("", "description").map_err(storage)?,
        user_selectable: row.try_get::<i32>("", "user_selectable").map_err(storage)? != 0,
        sort_order: row.try_get("", "sort_order").map_err(storage)?,
        auto_position: row.try_get("", "auto_position").map_err(storage)?,
        billing_ratio: row.try_get("", "billing_ratio").map_err(storage)?,
        authorized_user_ids,
        created_at: parse_time(row, "created_at")?,
        updated_at: parse_time(row, "updated_at")?,
    })
}

fn is_name_unique_violation(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    (lower.contains("unique") || lower.contains("duplicate"))
        && (lower.contains("name") || lower.contains("uq_monoize_groups_name_lower"))
}

pub(super) const GROUP_CASCADE_UPDATE_CHUNK_ROWS: usize = 250;

pub(super) fn group_ids_bulk_update(
    table: &str,
    entries: &[(String, String)],
) -> (String, Vec<SeaValue>) {
    let mut values: Vec<SeaValue> = Vec::with_capacity(entries.len() * 2);
    let mut cases = Vec::with_capacity(entries.len());
    let mut ids = Vec::with_capacity(entries.len());
    for (id, group_ids_json) in entries {
        let id_index = values.len() + 1;
        values.push(id.clone().into());
        ids.push(format!("${id_index}"));
        let group_ids_index = values.len() + 1;
        values.push(group_ids_json.clone().into());
        cases.push(format!("WHEN ${id_index} THEN ${group_ids_index}"));
    }
    (
        format!(
            "UPDATE {table} SET group_ids = CASE id {} ELSE group_ids END WHERE id IN ({})",
            cases.join(" "),
            ids.join(", ")
        ),
        values,
    )
}

fn api_key_group_cascade_bulk_update(
    entries: &[(String, String, String)],
) -> (String, Vec<SeaValue>) {
    let mut values: Vec<SeaValue> = Vec::with_capacity(entries.len() * 3);
    let mut group_cases = Vec::with_capacity(entries.len());
    let mut mode_cases = Vec::with_capacity(entries.len());
    let mut ids = Vec::with_capacity(entries.len());
    for (id, group_ids_json, mode) in entries {
        let id_index = values.len() + 1;
        values.push(id.clone().into());
        ids.push(format!("${id_index}"));
        let group_ids_index = values.len() + 1;
        values.push(group_ids_json.clone().into());
        group_cases.push(format!("WHEN ${id_index} THEN ${group_ids_index}"));
        let mode_index = values.len() + 1;
        values.push(mode.clone().into());
        mode_cases.push(format!("WHEN ${id_index} THEN ${mode_index}"));
    }
    (
        format!(
            "UPDATE api_keys SET group_ids = CASE id {} ELSE group_ids END, \
             group_routing_mode = CASE id {} ELSE group_routing_mode END WHERE id IN ({})",
            group_cases.join(" "),
            mode_cases.join(" "),
            ids.join(", ")
        ),
        values,
    )
}

fn canonicalize_user_ids(ids: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let trimmed = id.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

impl UserStore {
    /// List every registry row in canonical `sort_order`.
    pub async fn list_groups(&self) -> Result<Vec<Group>, String> {
        let mut groups = self.routing_groups().await?;
        let mut authorized = self.load_authorized_users_map().await?;
        for group in &mut groups {
            group.authorized_user_ids = authorized.remove(&group.id).unwrap_or_default();
        }
        Ok(groups)
    }

    /// Routing uses the authenticated user's own grants. Leave the registry's
    /// reverse membership lists empty to avoid scanning every user on each request.
    pub(crate) async fn routing_groups(&self) -> Result<Vec<Group>, String> {
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                &format!(
                    "SELECT {GROUP_COLUMNS} FROM monoize_groups \
                     ORDER BY sort_order ASC, created_at ASC, id ASC"
                ),
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.iter()
            .map(|row| row_to_group(row, Vec::new()).map_err(|error| format!("{error:?}")))
            .collect()
    }

    /// `group_id -> billing_ratio` for every registry row, served from the snapshot cache.
    pub async fn group_billing_ratios(&self) -> Result<Arc<HashMap<String, String>>, String> {
        let db = self.db.clone();
        self.group_ratio_cache
            .get_or_load(move || async move {
                let rows = db
                    .read()
                    .query_all_raw(db.stmt("SELECT id, billing_ratio FROM monoize_groups", vec![]))
                    .await
                    .map_err(|e| e.to_string())?;
                rows.iter()
                    .map(|row| {
                        Ok((
                            row.try_get::<String>("", "id").map_err(|e| e.to_string())?,
                            row.try_get::<String>("", "billing_ratio")
                                .map_err(|e| e.to_string())?,
                        ))
                    })
                    .collect()
            })
            .await
    }

    pub async fn get_group_by_id(&self, id: &str) -> Result<Option<Group>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!("SELECT {GROUP_COLUMNS} FROM monoize_groups WHERE id = $1"),
                vec![id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        match row {
            Some(row) => {
                let authorized = self.load_authorized_users_for_group(id).await?;
                Ok(Some(
                    row_to_group(&row, authorized).map_err(|e| format!("{e:?}"))?,
                ))
            }
            None => Ok(None),
        }
    }

    /// Every element must reference an existing registry row.
    /// Returns the first unknown id, or `None` when all ids exist.
    pub async fn find_unknown_group_id(
        &self,
        group_ids: &[String],
    ) -> Result<Option<String>, String> {
        for id in group_ids {
            if self.get_group_by_id(id).await?.is_none() {
                return Ok(Some(id.clone()));
            }
        }
        Ok(None)
    }

    pub async fn create_group(&self, input: CreateGroupInput) -> Result<Group, GroupStoreError> {
        let name = validate_name(&input.name)?;
        let description = validate_description(&input.description)?;
        let billing_ratio = match input.billing_ratio.as_deref() {
            Some(raw) => validate_billing_ratio(raw)?,
            None => "1".to_string(),
        };
        let authorized_user_ids = input
            .authorized_user_ids
            .as_deref()
            .map(canonicalize_user_ids)
            .unwrap_or_default();
        let id = uuid::Uuid::new_v4().to_string();
        let now = Timestamp::now();

        if self.group_name_exists(None, &name).await? {
            return Err(GroupStoreError::NameExists);
        }
        let sort_order = match input.sort_order {
            Some(value) => value,
            None => self.next_position("sort_order").await?,
        };
        let auto_position = if input.add_to_auto {
            Some(self.next_position("auto_position").await?)
        } else {
            None
        };
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(storage)?;
        let result = tx
            .execute_raw(self.db.stmt(
                "INSERT INTO monoize_groups (id, name, description, user_selectable, sort_order, auto_position, billing_ratio, created_at, updated_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8)",
                vec![
                    id.clone().into(),
                    name.clone().into(),
                    description.clone().into(),
                    SeaValue::Int(Some(if input.user_selectable { 1 } else { 0 })),
                    SeaValue::Int(Some(sort_order)),
                    auto_position.into(),
                    billing_ratio.clone().into(),
                    crate::timestamps::rfc3339(now).into(),
                ],
            ))
            .await;
        if let Err(error) = result {
            let message = error.to_string();
            if is_name_unique_violation(&message) {
                return Err(GroupStoreError::NameExists);
            }
            return Err(GroupStoreError::Storage(message));
        }
        if !authorized_user_ids.is_empty() {
            self.replace_group_authorized_users_tx(&tx, &id, &authorized_user_ids)
                .await?;
        }
        tx.commit().await.map_err(storage)?;

        self.api_key_cache.invalidate_all();
        self.group_ratio_cache.invalidate();
        Ok(Group {
            id,
            name,
            description,
            user_selectable: input.user_selectable,
            sort_order,
            auto_position,
            billing_ratio,
            authorized_user_ids,
            created_at: now,
            updated_at: now,
        })
    }

    pub async fn update_group(
        &self,
        id: &str,
        input: UpdateGroupInput,
    ) -> Result<Group, GroupStoreError> {
        let name = input.name.as_deref().map(validate_name).transpose()?;
        let description = input
            .description
            .as_deref()
            .map(validate_description)
            .transpose()?;
        let billing_ratio = input
            .billing_ratio
            .as_deref()
            .map(validate_billing_ratio)
            .transpose()?;
        let authorized_user_ids = input
            .authorized_user_ids
            .as_deref()
            .map(canonicalize_user_ids);

        let existing = self
            .get_group_by_id(id)
            .await
            .map_err(GroupStoreError::Storage)?
            .ok_or(GroupStoreError::NotFound)?;

        if let Some(name) = &name
            && self.group_name_exists(Some(id), name).await?
        {
            return Err(GroupStoreError::NameExists);
        }

        let mut set_clauses = Vec::new();
        let mut values: Vec<SeaValue> = Vec::new();
        let mut idx = 1usize;
        if let Some(name) = &name {
            set_clauses.push(format!("name = ${idx}"));
            values.push(name.clone().into());
            idx += 1;
        }
        if let Some(description) = &description {
            set_clauses.push(format!("description = ${idx}"));
            values.push(description.clone().into());
            idx += 1;
        }
        if let Some(user_selectable) = input.user_selectable {
            set_clauses.push(format!("user_selectable = ${idx}"));
            values.push(SeaValue::Int(Some(if user_selectable { 1 } else { 0 })));
            idx += 1;
        }
        if let Some(sort_order) = input.sort_order {
            set_clauses.push(format!("sort_order = ${idx}"));
            values.push(SeaValue::Int(Some(sort_order)));
            idx += 1;
        }
        if let Some(billing_ratio) = &billing_ratio {
            set_clauses.push(format!("billing_ratio = ${idx}"));
            values.push(billing_ratio.clone().into());
            idx += 1;
        }
        if set_clauses.is_empty() && authorized_user_ids.is_none() {
            return Ok(existing);
        }
        let now = Timestamp::now();
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(storage)?;
        if !set_clauses.is_empty() {
            set_clauses.push(format!("updated_at = ${idx}"));
            values.push(crate::timestamps::rfc3339(now).into());
            idx += 1;
            values.push(id.into());
            let result = tx
                .execute_raw(self.db.stmt(
                    &format!(
                        "UPDATE monoize_groups SET {} WHERE id = ${idx}",
                        set_clauses.join(", ")
                    ),
                    values,
                ))
                .await;
            if let Err(error) = result {
                let message = error.to_string();
                if is_name_unique_violation(&message) {
                    return Err(GroupStoreError::NameExists);
                }
                return Err(GroupStoreError::Storage(message));
            }
        }
        if let Some(ids) = &authorized_user_ids {
            self.replace_group_authorized_users_tx(&tx, id, ids).await?;
        }
        tx.commit().await.map_err(storage)?;

        self.api_key_cache.invalidate_all();
        self.group_ratio_cache.invalidate();

        Ok(Group {
            id: existing.id,
            name: name.unwrap_or(existing.name),
            description: description.unwrap_or(existing.description),
            user_selectable: input.user_selectable.unwrap_or(existing.user_selectable),
            sort_order: input.sort_order.unwrap_or(existing.sort_order),
            auto_position: existing.auto_position,
            billing_ratio: billing_ratio.unwrap_or(existing.billing_ratio),
            authorized_user_ids: authorized_user_ids.unwrap_or(existing.authorized_user_ids),
            created_at: existing.created_at,
            updated_at: now,
        })
    }

    pub async fn reorder_groups(&self, input: ReorderGroupsInput) -> Result<(), GroupStoreError> {
        if input.group_ids.len() > 199 {
            return Err(GroupStoreError::InvalidReorder(
                "group reorder accepts at most 199 ids".to_string(),
            ));
        }

        let mut unique_ids = HashSet::new();
        for id in &input.group_ids {
            if !unique_ids.insert(id.clone()) {
                return Err(GroupStoreError::InvalidReorder(
                    "group_ids contains duplicates".to_string(),
                ));
            }
        }

        let write = self.db.write().await;
        let tx = write.begin().await.map_err(storage)?;
        if self.db.is_postgres() {
            tx.execute_unprepared("LOCK TABLE monoize_groups IN SHARE ROW EXCLUSIVE MODE")
                .await
                .map_err(storage)?;
        }

        let rows = tx
            .query_all_raw(
                self.db
                    .stmt("SELECT id FROM monoize_groups ORDER BY id", vec![]),
            )
            .await
            .map_err(storage)?;
        if rows.len() != input.group_ids.len() {
            return Err(GroupStoreError::InvalidReorder(
                "group_ids must contain all groups exactly once".to_string(),
            ));
        }
        let existing_ids: HashSet<String> = rows
            .into_iter()
            .map(|row| row.try_get("", "id").map_err(storage))
            .collect::<Result<_, _>>()?;
        if existing_ids != unique_ids {
            return Err(GroupStoreError::InvalidReorder(
                "group_ids must contain all groups exactly once".to_string(),
            ));
        }
        if input.group_ids.is_empty() {
            tx.commit().await.map_err(storage)?;
            return Ok(());
        }

        let mut values = Vec::with_capacity(input.group_ids.len() * 2 + 1);
        let mut cases = Vec::with_capacity(input.group_ids.len());
        for (sort_order, id) in input.group_ids.iter().enumerate() {
            let id_index = values.len() + 1;
            values.push(id.clone().into());
            let sort_order_index = values.len() + 1;
            values.push(SeaValue::Int(Some(sort_order as i32)));
            cases.push(format!("WHEN ${id_index} THEN ${sort_order_index}"));
        }
        let updated_at_index = values.len() + 1;
        values.push(crate::timestamps::rfc3339(Timestamp::now()).into());
        tx.execute_raw(self.db.stmt(
            &format!(
                "UPDATE monoize_groups \
                 SET sort_order = CASE id {} END, updated_at = ${updated_at_index}",
                cases.join(" ")
            ),
            values,
        ))
        .await
        .map_err(storage)?;
        tx.commit().await.map_err(storage)?;
        self.api_key_cache.invalidate_all();
        self.group_ratio_cache.invalidate();
        Ok(())
    }

    /// Delete a group and cascade cleanup across `user_groups`, `api_keys`,
    /// `monoize_providers`, `billing_plans`, `invite_codes`, and `announcement_groups`.
    pub async fn delete_group(&self, id: &str) -> Result<(), GroupStoreError> {
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(storage)?;
        let lock = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        tx.query_one_raw(self.db.stmt(
            &format!("SELECT id FROM monoize_groups WHERE id = $1{lock}"),
            vec![id.into()],
        ))
        .await
        .map_err(storage)?
        .ok_or(GroupStoreError::NotFound)?;
        // Finish any concurrent invite registration before removing user memberships.
        self.cascade_deleted_group_invites(&tx, id).await?;

        tx.execute_raw(self.db.stmt(
            "DELETE FROM user_groups WHERE group_id = $1",
            vec![id.into()],
        ))
        .await
        .map_err(storage)?;
        tx.execute_raw(self.db.stmt(
            "DELETE FROM announcement_groups WHERE group_id = $1",
            vec![id.into()],
        ))
        .await
        .map_err(storage)?;

        self.cascade_deleted_group_keys(&tx, id).await?;
        self.cascade_deleted_group_providers(&tx, id).await?;
        self.cascade_deleted_group_plans(&tx, id).await?;

        let result = tx
            .execute_raw(
                self.db
                    .stmt("DELETE FROM monoize_groups WHERE id = $1", vec![id.into()]),
            )
            .await
            .map_err(storage)?;
        if result.rows_affected() != 1 {
            return Err(GroupStoreError::NotFound);
        }

        tx.commit().await.map_err(storage)?;
        self.api_key_cache.invalidate_all();
        self.group_ratio_cache.invalidate();
        Ok(())
    }

    async fn group_name_exists(
        &self,
        exclude_id: Option<&str>,
        name: &str,
    ) -> Result<bool, GroupStoreError> {
        let (sql, values): (&str, Vec<SeaValue>) = match exclude_id {
            Some(id) => (
                "SELECT COUNT(*) AS cnt FROM monoize_groups WHERE lower(name) = lower($1) AND id != $2",
                vec![name.into(), id.into()],
            ),
            None => (
                "SELECT COUNT(*) AS cnt FROM monoize_groups WHERE lower(name) = lower($1)",
                vec![name.into()],
            ),
        };
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(sql, values))
            .await
            .map_err(storage)?
            .ok_or_else(|| GroupStoreError::Storage("count query returned no row".to_string()))?;
        let count: i64 = row.try_get("", "cnt").map_err(storage)?;
        Ok(count > 0)
    }

    async fn next_position(&self, column: &str) -> Result<i32, GroupStoreError> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!("SELECT CAST(COALESCE(MAX({column}), -1) + 1 AS INTEGER) AS next_position FROM monoize_groups"),
                vec![],
            ))
            .await
            .map_err(storage)?
            .ok_or_else(|| GroupStoreError::Storage("max query returned no row".to_string()))?;
        row.try_get("", "next_position").map_err(storage)
    }

    async fn cascade_deleted_group_keys(
        &self,
        tx: &DatabaseTransaction,
        id: &str,
    ) -> Result<(), GroupStoreError> {
        let rows = tx
            .query_all_raw(self.db.stmt(
                "SELECT id, group_routing_mode, group_ids FROM api_keys",
                vec![],
            ))
            .await
            .map_err(storage)?;
        let mut key_updates: Vec<(String, String, String)> = Vec::new();
        for row in rows {
            let row_id: String = row.try_get("", "id").map_err(storage)?;
            let mode: String = row.try_get("", "group_routing_mode").map_err(storage)?;
            let raw: Option<String> = row.try_get("", "group_ids").map_err(storage)?;
            let group_ids = parse_group_ids_json(raw.as_deref(), "api_keys.group_ids")
                .map_err(GroupStoreError::Storage)?;
            if !group_ids.iter().any(|gid| gid == id) {
                continue;
            }
            let remaining: Vec<String> = group_ids.into_iter().filter(|gid| gid != id).collect();
            let next_mode = if remaining.is_empty() && mode == "custom" {
                "auto".to_string()
            } else {
                mode
            };
            key_updates.push((
                row_id,
                serde_json::to_string(&remaining).map_err(storage)?,
                next_mode,
            ));
        }
        for chunk in key_updates.chunks(GROUP_CASCADE_UPDATE_CHUNK_ROWS) {
            let (sql, values) = api_key_group_cascade_bulk_update(chunk);
            tx.execute_raw(self.db.stmt(&sql, values))
                .await
                .map_err(storage)?;
        }
        Ok(())
    }

    async fn cascade_deleted_group_providers(
        &self,
        tx: &DatabaseTransaction,
        id: &str,
    ) -> Result<(), GroupStoreError> {
        let fallback_row = tx
            .query_one_raw(self.db.stmt(
                "SELECT id FROM monoize_groups WHERE id != $1 ORDER BY sort_order ASC, created_at ASC, id ASC LIMIT 1",
                vec![id.into()],
            ))
            .await
            .map_err(storage)?;
        let fallback_group_id: Option<String> = fallback_row
            .map(|row| row.try_get("", "id").map_err(storage))
            .transpose()?;

        let rows = tx
            .query_all_raw(
                self.db
                    .stmt("SELECT id, group_ids FROM monoize_providers", vec![]),
            )
            .await
            .map_err(storage)?;
        let mut provider_updates: Vec<(String, String)> = Vec::new();
        for row in rows {
            let row_id: String = row.try_get("", "id").map_err(storage)?;
            let raw: Option<String> = row.try_get("", "group_ids").map_err(storage)?;
            let group_ids = parse_group_ids_json(raw.as_deref(), "monoize_providers.group_ids")
                .map_err(GroupStoreError::Storage)?;
            if !group_ids.iter().any(|gid| gid == id) {
                continue;
            }
            let mut remaining: Vec<String> =
                group_ids.into_iter().filter(|gid| gid != id).collect();
            if remaining.is_empty()
                && let Some(fallback) = &fallback_group_id
            {
                remaining.push(fallback.clone());
            }
            provider_updates.push((row_id, serde_json::to_string(&remaining).map_err(storage)?));
        }
        for chunk in provider_updates.chunks(GROUP_CASCADE_UPDATE_CHUNK_ROWS) {
            let (sql, values) = group_ids_bulk_update("monoize_providers", chunk);
            tx.execute_raw(self.db.stmt(&sql, values))
                .await
                .map_err(storage)?;
        }
        Ok(())
    }

    async fn cascade_deleted_group_plans(
        &self,
        tx: &DatabaseTransaction,
        id: &str,
    ) -> Result<(), GroupStoreError> {
        let rows = tx
            .query_all_raw(
                self.db
                    .stmt("SELECT id, group_ids FROM billing_plans", vec![]),
            )
            .await
            .map_err(storage)?;
        let mut plan_updates: Vec<(String, String)> = Vec::new();
        for row in rows {
            let row_id: String = row.try_get("", "id").map_err(storage)?;
            let raw: Option<String> = row.try_get("", "group_ids").map_err(storage)?;
            let group_ids = parse_group_ids_json(raw.as_deref(), "billing_plans.group_ids")
                .map_err(GroupStoreError::Storage)?;
            if !group_ids.iter().any(|gid| gid == id) {
                continue;
            }
            let remaining: Vec<String> = group_ids.into_iter().filter(|gid| gid != id).collect();
            if remaining.is_empty() {
                return Err(GroupStoreError::PlanRequiresGroup);
            }
            plan_updates.push((row_id, serde_json::to_string(&remaining).map_err(storage)?));
        }
        for chunk in plan_updates.chunks(GROUP_CASCADE_UPDATE_CHUNK_ROWS) {
            let (sql, values) = group_ids_bulk_update("billing_plans", chunk);
            tx.execute_raw(self.db.stmt(&sql, values))
                .await
                .map_err(storage)?;
        }
        Ok(())
    }
}
