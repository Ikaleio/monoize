use super::*;
use crate::timestamps::{parse, rfc3339};
use jiff::SignedDuration;
use rand_core::RngCore;
use sea_orm::FromQueryResult;
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Serialize, FromQueryResult)]
pub(crate) struct AccessToken {
    id: String,
    name: String,
    prefix: String,
    read_only: bool,
    admin: bool,
    created_at: String,
    expires_at: Option<String>,
    last_used_at: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct CreatedToken {
    #[serde(flatten)]
    item: AccessToken,
    token: String,
}

pub(crate) struct TokenGrant {
    pub user: User,
    pub read_only: bool,
    pub admin: bool,
}

fn generate_token() -> String {
    const ALPHABET: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut token = String::with_capacity(44);
    token.push_str("mat_");
    loop {
        let mut random = [0; 48];
        OsRng.fill_bytes(&mut random);
        // Reject the incomplete last block to keep every character equiprobable.
        for byte in random.into_iter().filter(|byte| *byte < 248) {
            token.push(ALPHABET[usize::from(byte % 62)] as char);
            if token.len() == 44 {
                return token;
            }
        }
    }
}

fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

impl UserStore {
    pub(crate) async fn list_access_tokens(
        &self,
        user_id: &str,
    ) -> Result<Vec<AccessToken>, String> {
        AccessToken::find_by_statement(self.db.stmt(
            "SELECT id, name, prefix, read_only, admin, created_at, expires_at, last_used_at
             FROM access_tokens WHERE user_id = $1 ORDER BY created_at DESC, id DESC",
            vec![user_id.into()],
        ))
        .all(self.db.read())
        .await
        .map_err(|error| error.to_string())
    }

    pub(crate) async fn create_access_token(
        &self,
        user_id: &str,
        name: &str,
        read_only: bool,
        admin: bool,
        created_at: Timestamp,
        expires_at: Option<Timestamp>,
    ) -> Result<Option<CreatedToken>, String> {
        let token = generate_token();
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|error| error.to_string())?;
        // Serialize the limit check with other creates for this owner on PostgreSQL.
        self.lock_user_balance_tx(&tx, user_id)
            .await
            .map_err(|e| e.message)?;
        let item = AccessToken::find_by_statement(self.db.stmt(
            "INSERT INTO access_tokens
                (id, user_id, name, prefix, token_hash, read_only, admin, created_at, expires_at)
             SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9
             WHERE (SELECT COUNT(*) FROM access_tokens WHERE user_id = $2) < 50
             RETURNING id, name, prefix, read_only, admin, created_at, expires_at, last_used_at",
            vec![
                uuid::Uuid::new_v4().to_string().into(),
                user_id.into(),
                name.into(),
                (&token[..12]).into(),
                token_hash(&token).into(),
                read_only.into(),
                admin.into(),
                rfc3339(created_at).into(),
                expires_at.map(rfc3339).into(),
            ],
        ))
        .one(&tx)
        .await
        .map_err(|error| error.to_string())?;
        tx.commit().await.map_err(|error| error.to_string())?;
        Ok(item.map(|item| CreatedToken { item, token }))
    }

    pub(crate) async fn revoke_access_token(
        &self,
        user_id: &str,
        id: &str,
    ) -> Result<bool, String> {
        let result = self
            .db
            .write()
            .await
            .execute_raw(self.db.stmt(
                "DELETE FROM access_tokens WHERE user_id = $1 AND id = $2",
                vec![user_id.into(), id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?;
        Ok(result.rows_affected() == 1)
    }

    pub(crate) async fn resolve_access_token(
        &self,
        token: &str,
    ) -> Result<Option<TokenGrant>, String> {
        if token.len() != 44 {
            return Ok(None);
        }
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                "SELECT u.*, t.id AS token_id, t.read_only, t.admin, t.expires_at, t.last_used_at
                 FROM access_tokens t JOIN users u ON t.user_id = u.id WHERE t.token_hash = $1",
                vec![token_hash(token).into()],
            ))
            .await
            .map_err(|error| error.to_string())?;
        let Some(row) = row else {
            return Ok(None);
        };
        let timestamp = |column| -> Result<Option<Timestamp>, String> {
            row.try_get::<Option<String>>("", column)
                .map_err(|error| error.to_string())?
                .as_deref()
                .map(parse)
                .transpose()
        };
        let now = Timestamp::now();
        if timestamp("expires_at")?.is_some_and(|at| at <= now) {
            return Ok(None);
        }
        let user_id: String = row.try_get("", "id").map_err(|error| error.to_string())?;
        let user = self.row_to_user(&row, self.load_user_group_ids(&user_id).await?)?;
        let cutoff = now - SignedDuration::from_mins(1);
        // Metrics and presets also authenticate on database-read-only replicas.
        if user.enabled
            && timestamp("last_used_at")?.is_none_or(|at| at <= cutoff)
            && monoize_core::runtime_settings::current().node_role != "replica"
        {
            let id: String = row
                .try_get("", "token_id")
                .map_err(|error| error.to_string())?;
            self.db
                .write()
                .await
                .execute_raw(self.db.stmt(
                    "UPDATE access_tokens SET last_used_at = $1 WHERE id = $2
                     AND (last_used_at IS NULL OR last_used_at <= $3)",
                    vec![rfc3339(now).into(), id.into(), rfc3339(cutoff).into()],
                ))
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(Some(TokenGrant {
            user,
            read_only: row
                .try_get("", "read_only")
                .map_err(|error| error.to_string())?,
            admin: row
                .try_get("", "admin")
                .map_err(|error| error.to_string())?,
        }))
    }
}
