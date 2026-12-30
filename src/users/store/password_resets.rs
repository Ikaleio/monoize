use super::email::{EmailError, digest};
use super::*;
use crate::timestamps::rfc3339;
use jiff::SignedDuration;
use rand_core::RngCore;
use serde::Serialize;

#[derive(Serialize)]
pub(crate) struct ResetLink {
    pub token: String,
    expires_at: String,
}

pub(crate) struct ResetMail {
    pub username: String,
    pub address: String,
    pub link: ResetLink,
}

impl UserStore {
    pub(crate) async fn create_reset_mail(
        &self,
        address: &str,
    ) -> Result<Option<ResetMail>, EmailError> {
        let tx = self.db.begin_write().await?;
        let lock = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let sql = format!(
            "SELECT id, username, email FROM users
             WHERE lower(email) = lower($1) AND email_verified_at IS NOT NULL{lock}"
        );
        let Some(row) = tx
            .query_one_raw(self.db.stmt(&sql, vec![address.into()]))
            .await?
        else {
            return Ok(None);
        };
        let id: String = row.try_get("", "id")?;
        let link = self.insert_reset_tx(&tx, &id, None).await?;
        tx.commit().await?;
        Ok(Some(ResetMail {
            username: row.try_get("", "username")?,
            address: row.try_get("", "email")?,
            link,
        }))
    }

    pub(crate) async fn admin_reset_link(
        &self,
        user_id: &str,
        actor: &str,
    ) -> Result<ResetLink, EmailError> {
        let tx = self.db.begin_write().await?;
        let link = self.insert_reset_tx(&tx, user_id, Some(actor)).await?;
        tx.commit().await?;
        Ok(link)
    }

    async fn insert_reset_tx(
        &self,
        tx: &DatabaseTransaction,
        user_id: &str,
        actor: Option<&str>,
    ) -> Result<ResetLink, EmailError> {
        let mut bytes = [0; 32];
        OsRng.fill_bytes(&mut bytes);
        let token = hex::encode(bytes);
        let now = Timestamp::now();
        let ttl = if actor.is_some() {
            SignedDuration::from_hours(24)
        } else {
            SignedDuration::from_mins(30)
        };
        let expires_at = rfc3339(now + ttl);
        tx.execute_raw(self.db.stmt(
            "DELETE FROM password_resets WHERE expires_at <= $1",
            vec![rfc3339(now).into()],
        ))
        .await?;
        tx.execute_raw(self.db.stmt(
            "INSERT INTO password_resets (token_hash, user_id, created_by, expires_at, created_at)
             VALUES ($1, $2, $3, $4, $5)",
            vec![
                digest(&token).into(),
                user_id.into(),
                actor.into(),
                expires_at.as_str().into(),
                rfc3339(now).into(),
            ],
        ))
        .await?;
        Ok(ResetLink { token, expires_at })
    }

    pub(crate) async fn reset_password(
        &self,
        token: &str,
        password: &str,
    ) -> Result<bool, EmailError> {
        let hash = digest(token);
        let Some(row) = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                "SELECT user_id FROM password_resets WHERE token_hash=$1 AND expires_at>$2",
                vec![hash.as_str().into(), rfc3339(Timestamp::now()).into()],
            ))
            .await?
        else {
            return Ok(false);
        };
        let id: String = row.try_get("", "user_id")?;
        let password = Self::hash_password_async(password)
            .await
            .map_err(EmailError::Storage)?;
        let tx = self.db.begin_write().await?;
        // Lock the user first so two different tokens for the same account cannot both win.
        if self.db.is_postgres() {
            tx.query_one_raw(self.db.stmt(
                "SELECT id FROM users WHERE id=$1 FOR UPDATE",
                vec![id.as_str().into()],
            ))
            .await?;
        }
        let now = rfc3339(Timestamp::now());
        let deleted = tx
            .execute_raw(self.db.stmt(
                "DELETE FROM password_resets WHERE token_hash=$1 AND expires_at>$2",
                vec![hash.into(), now.as_str().into()],
            ))
            .await?;
        if deleted.rows_affected() == 0 {
            return Ok(false);
        }
        tx.execute_raw(self.db.stmt(
            "UPDATE users SET password_hash=$1,updated_at=$2 WHERE id=$3",
            vec![password.into(), now.into(), id.as_str().into()],
        ))
        .await?;
        self.revoke_sign_in_tx(&tx, &id)
            .await
            .map_err(EmailError::Storage)?;
        tx.commit().await?;
        self.api_key_cache.invalidate_by_user_id(&id);
        Ok(true)
    }
}
