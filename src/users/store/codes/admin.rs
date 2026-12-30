use super::*;
use rand_core::RngCore;
use std::fmt::Write;

const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

fn generate_code() -> String {
    let mut code = String::with_capacity(19);
    let mut bytes = [0u8; 20];
    // Reject the incomplete final alphabet instead of biasing the first letters.
    let bound = 256 / ALPHABET.len() * ALPHABET.len();
    loop {
        OsRng.fill_bytes(&mut bytes);
        for byte in bytes {
            if byte as usize >= bound {
                continue;
            }
            if matches!(code.len(), 4 | 9 | 14) {
                code.push('-');
            }
            code.push(ALPHABET[byte as usize % ALPHABET.len()] as char);
            if code.len() == 19 {
                return code;
            }
        }
    }
}

fn escape_pattern(value: &str) -> String {
    format!(
        "%{}%",
        value
            .replace('!', "!!")
            .replace('%', "!%")
            .replace('_', "!_")
    )
}

fn filtered_codes(kind: CodeKind, filter: CodeFilter) -> (String, Vec<SeaValue>) {
    let mut sql = format!(
        "FROM (SELECT *, {} AS status FROM {}) c WHERE 1 = 1",
        kind.status_sql(),
        kind.table()
    );
    let mut values = vec![crate::timestamps::rfc3339(Timestamp::now()).into()];
    if let Some(status) = filter.status {
        values.push(status.into());
        write!(sql, " AND status = ${}", values.len()).unwrap();
    }
    if let Some(batch_id) = filter.batch_id {
        values.push(batch_id.into());
        write!(sql, " AND batch_id = ${}", values.len()).unwrap();
    }
    if let Some(search) = filter
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        values.push(escape_pattern(search).into());
        let n = values.len();
        write!(
            sql,
            " AND (lower(code) LIKE lower(${n}) ESCAPE '!' \
                     OR lower(replace(code, '-', '')) LIKE lower(${n}) ESCAPE '!' \
                     OR lower(note) LIKE lower(${n}) ESCAPE '!')"
        )
        .unwrap();
    }
    (sql, values)
}

impl UserStore {
    pub(crate) async fn list_codes(
        &self,
        kind: CodeKind,
        filter: CodeFilter,
    ) -> Result<CodePage, CodeError> {
        let limit = filter.limit.unwrap_or(50);
        let offset = filter.offset.unwrap_or(0);
        let (from, mut values) = filtered_codes(kind, filter);
        let read = self.db.read_snapshot().await?;
        let total = read
            .query_one_raw(
                self.db
                    .stmt(&format!("SELECT COUNT(*) AS total {from}"), values.clone()),
            )
            .await?
            .expect("count query returns a row")
            .try_get("", "total")?;
        let n = values.len() + 1;
        values.extend([limit.into(), offset.into()]);
        let sql = format!(
            "SELECT c.*, (SELECT name FROM billing_plans WHERE id = c.plan_id) AS plan_name \
             {from} ORDER BY c.created_at DESC, c.id DESC LIMIT ${n} OFFSET ${}",
            n + 1
        );
        let rows = read.query_all_raw(self.db.stmt(&sql, values)).await?;
        read.commit().await?;
        let items = rows
            .iter()
            .map(|row| CodeItem::from_row(kind, row, row.try_get("", "plan_name")?))
            .collect::<Result<_, CodeError>>()?;
        Ok(CodePage { items, total })
    }

    async fn code_plan_name_tx(
        &self,
        tx: &DatabaseTransaction,
        plan_id: Option<&str>,
    ) -> Result<Option<String>, CodeError> {
        let Some(id) = plan_id else { return Ok(None) };
        let lock = if self.db.is_postgres() {
            " FOR SHARE"
        } else {
            ""
        };
        let plan = tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT name FROM billing_plans WHERE id = $1{lock}"),
                vec![id.into()],
            ))
            .await?;
        Ok(plan.map(|row| row.try_get("", "name")).transpose()?)
    }

    async fn lock_invite_groups_tx(
        &self,
        tx: &DatabaseTransaction,
        group_ids: &[String],
    ) -> Result<(), CodeError> {
        if group_ids.is_empty() {
            return Ok(());
        }
        let lock = if self.db.is_postgres() {
            " FOR SHARE"
        } else {
            ""
        };
        let ids = (1..=group_ids.len())
            .map(|n| format!("${n}"))
            .collect::<Vec<_>>()
            .join(",");
        let rows = tx
            .query_all_raw(self.db.stmt(
                &format!("SELECT id FROM monoize_groups WHERE id IN ({ids}) ORDER BY id{lock}"),
                group_ids.iter().map(|id| id.as_str().into()).collect(),
            ))
            .await?;
        if rows.len() != group_ids.len() {
            return Err(CodeError::UnknownGroup);
        }
        Ok(())
    }

    pub(crate) async fn create_codes(
        &self,
        kind: CodeKind,
        actor: &str,
        input: NewCodes,
    ) -> Result<Vec<CodeItem>, CodeError> {
        let tx = self.db.begin_write().await?;
        self.lock_invite_groups_tx(&tx, &input.group_ids).await?;
        let name = self
            .code_plan_name_tx(&tx, input.plan_id.as_deref())
            .await?;
        if input.plan_id.is_some() && name.is_none() {
            return Err(CodeError::UnknownPlan);
        }
        let (detail, value) = match kind {
            CodeKind::Invite => ("group_ids", serialize_group_ids_json(&input.group_ids)?),
            CodeKind::Redemption => ("batch_id", uuid::Uuid::new_v4().to_string()),
        };
        let shared: Vec<SeaValue> = vec![
            crate::timestamps::rfc3339(Timestamp::now()).into(),
            actor.into(),
            input.note.into(),
            input.limit.into(),
            input.expires_at.into(),
            input.credit.to_string().into(),
            input.plan_id.into(),
            input.plan_duration_seconds.into(),
            value.into(),
        ];
        let mut items = Vec::with_capacity(input.count);
        // Reuse the grant's bind arguments, staying below SQLite's 999-parameter limit.
        while items.len() < input.count {
            let size = (input.count - items.len()).min(450);
            let mut sql = format!(
                "INSERT INTO {} (created_at, created_by, note, {}, expires_at, credit_nano_usd, \
                 plan_id, plan_duration_seconds, {detail}, id, code) VALUES ",
                kind.table(),
                kind.limit()
            );
            let mut values = Vec::with_capacity(shared.len() + size * 2);
            values.extend_from_slice(&shared);
            for row in 0..size {
                if row > 0 {
                    sql.push(',');
                }
                let n = values.len() + 1;
                write!(sql, "($1,$2,$3,$4,$5,$6,$7,$8,$9,${n},${})", n + 1).unwrap();
                values.push(uuid::Uuid::new_v4().to_string().into());
                values.push(input.code.clone().unwrap_or_else(generate_code).into());
            }
            write!(
                sql,
                " ON CONFLICT DO NOTHING RETURNING *, {} AS status",
                kind.status_sql()
            )
            .unwrap();
            let rows = tx.query_all_raw(self.db.stmt(&sql, values)).await?;
            if rows.len() != size {
                return Err(CodeError::DuplicateCode);
            }
            for row in &rows {
                items.push(CodeItem::from_row(kind, row, name.clone())?);
            }
        }
        tx.commit().await?;
        Ok(items)
    }

    pub(crate) async fn update_code(
        &self,
        kind: CodeKind,
        id: &str,
        patch: CodePatch,
    ) -> Result<CodeItem, CodeError> {
        let tx = self.db.begin_write().await?;
        let table = kind.table();
        let field = kind.limit();
        let lock = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let row = tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT * FROM {table} WHERE id = $1{lock}"),
                vec![id.into()],
            ))
            .await?
            .ok_or(CodeError::NotFound)?;
        let plan_id: Option<String> = row.try_get("", "plan_id")?;
        let limit = patch.limit.unwrap_or(row.try_get("", field)?);
        let used: i64 = row.try_get("", "used_count")?;
        if limit.is_some_and(|n| n < used) {
            return Err(CodeError::LimitTooLow);
        }
        let name = self.code_plan_name_tx(&tx, plan_id.as_deref()).await?;
        let enabled = patch
            .enabled
            .unwrap_or(decode_required_bool(&row, "enabled")?);
        let expires = patch.expires_at.unwrap_or(row.try_get("", "expires_at")?);
        let sql = format!(
            "UPDATE {table} SET note = COALESCE($2, note), enabled = $3, expires_at = $4, {field} = $5 \
             WHERE id = $6 RETURNING *, {} AS status",
            kind.status_sql()
        );
        let updated = tx
            .query_one_raw(self.db.stmt(
                &sql,
                vec![
                    crate::timestamps::rfc3339(Timestamp::now()).into(),
                    patch.note.into(),
                    i32::from(enabled).into(),
                    expires.into(),
                    limit.into(),
                    id.into(),
                ],
            ))
            .await?
            .ok_or(CodeError::NotFound)?;
        let item = CodeItem::from_row(kind, &updated, name)?;
        if item.status == "active" && item.plan_id.is_some() && item.plan_name.is_none() {
            return Err(CodeError::PlanUnavailable);
        }
        tx.commit().await?;
        Ok(item)
    }

    pub(crate) async fn delete_codes(
        &self,
        kind: CodeKind,
        ids: Vec<String>,
    ) -> Result<u64, CodeError> {
        let tx = self.db.begin_write().await?;
        let mut deleted = 0;
        for chunk in ids.chunks(900) {
            let params = (1..=chunk.len())
                .map(|n| format!("${n}"))
                .collect::<Vec<_>>()
                .join(",");
            let result = tx
                .execute_raw(self.db.stmt(
                    &format!("DELETE FROM {} WHERE id IN ({params})", kind.table()),
                    chunk.iter().map(|id| id.as_str().into()).collect(),
                ))
                .await?;
            deleted += result.rows_affected();
        }
        tx.commit().await?;
        Ok(deleted)
    }

    pub(crate) async fn code_uses(
        &self,
        kind: CodeKind,
        id: &str,
    ) -> Result<Vec<CodeUse>, CodeError> {
        let (table, key) = kind.uses();
        let read = self.db.read_snapshot().await?;
        if read
            .query_one_raw(self.db.stmt(
                &format!("SELECT id FROM {} WHERE id = $1", kind.table()),
                vec![id.into()],
            ))
            .await?
            .is_none()
        {
            return Err(CodeError::NotFound);
        }
        let rows = read
            .query_all_raw(self.db.stmt(
                &format!(
                    "SELECT user_id, username, created_at FROM {table} WHERE {key} = $1 \
                      ORDER BY created_at DESC, user_id DESC"
                ),
                vec![id.into()],
            ))
            .await?;
        read.commit().await?;
        rows.iter()
            .map(|row| {
                Ok(CodeUse {
                    user_id: row.try_get("", "user_id")?,
                    username: row.try_get("", "username")?,
                    created_at: row.try_get("", "created_at")?,
                })
            })
            .collect()
    }

    pub(in crate::users) async fn active_code_count_tx(
        &self,
        tx: &DatabaseTransaction,
        plan_id: &str,
    ) -> Result<i64, String> {
        let sql = format!(
            "SELECT (SELECT COUNT(*) FROM invite_codes WHERE plan_id = $2 AND {} = 'active') + \
                    (SELECT COUNT(*) FROM redemption_codes WHERE plan_id = $2 AND {} = 'active') AS total",
            CodeKind::Invite.status_sql(),
            CodeKind::Redemption.status_sql()
        );
        tx.query_one_raw(self.db.stmt(
            &sql,
            vec![
                crate::timestamps::rfc3339(Timestamp::now()).into(),
                plan_id.into(),
            ],
        ))
        .await
        .map_err(|e| e.to_string())?
        .expect("count query returns a row")
        .try_get("", "total")
        .map_err(|e| e.to_string())
    }

    pub(in crate::users) async fn cascade_deleted_group_invites(
        &self,
        tx: &DatabaseTransaction,
        id: &str,
    ) -> Result<(), crate::users::GroupStoreError> {
        use crate::users::GroupStoreError::Storage;
        use crate::users::groups::{GROUP_CASCADE_UPDATE_CHUNK_ROWS, group_ids_bulk_update};
        let lock = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let rows = tx.query_all_raw(self.db.stmt(
            &format!("SELECT id, group_ids FROM invite_codes WHERE group_ids LIKE $1 ESCAPE '!' ORDER BY id{lock}"),
            vec![escape_pattern(id).into()],
        )).await.map_err(|e| Storage(e.to_string()))?;
        let mut updates = Vec::new();
        for row in rows {
            let raw: String = row
                .try_get("", "group_ids")
                .map_err(|e| Storage(e.to_string()))?;
            let mut ids =
                parse_group_ids_json(Some(&raw), "invite_codes.group_ids").map_err(Storage)?;
            if ids.iter().any(|gid| gid == id) {
                ids.retain(|gid| gid != id);
                let key = row.try_get("", "id").map_err(|e| Storage(e.to_string()))?;
                updates.push((key, serialize_group_ids_json(&ids).map_err(Storage)?));
            }
        }
        for chunk in updates.chunks(GROUP_CASCADE_UPDATE_CHUNK_ROWS) {
            let (sql, values) = group_ids_bulk_update("invite_codes", chunk);
            tx.execute_raw(self.db.stmt(&sql, values))
                .await
                .map_err(|e| Storage(e.to_string()))?;
        }
        Ok(())
    }
}
