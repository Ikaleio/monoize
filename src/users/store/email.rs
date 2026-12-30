use super::*;
use crate::timestamps::{parse, rfc3339};
use jiff::SignedDuration;
use rand_core::RngCore;
use sea_orm::{DbErr, SqlErr};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EmailError {
    Required,
    CodeRequired,
    Invalid,
    Expired,
    InUse,
    Storage(String),
}

impl From<DbErr> for EmailError {
    fn from(error: DbErr) -> Self {
        Self::Storage(error.to_string())
    }
}

pub(crate) struct Proof<'a> {
    pub address: &'a str,
    purpose: String,
    hash: String,
}

pub(crate) fn purpose(user_id: Option<&str>) -> String {
    match user_id {
        Some(id) => format!("verify:{id}"),
        None => "registration".into(),
    }
}

pub(super) fn digest(value: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(value))
}

pub(crate) const COOLDOWN: i64 = 60;

impl UserStore {
    pub(crate) async fn reserve_email(
        &self,
        address: &str,
        ip: &str,
        reset: bool,
    ) -> Result<Option<i64>, EmailError> {
        let address = digest(format!("{reset}:address:{}", address.to_lowercase()));
        let ip = digest(format!("{reset}:ip:{ip}"));
        let tx = self.db.begin_write().await?;
        if self.db.is_postgres() {
            // Different primary processes can serve requests for the same mailbox or IP.
            for key in [&address, &ip] {
                tx.execute_raw(self.db.stmt(
                    "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
                    vec![key.as_str().into()],
                ))
                .await?;
            }
        }
        let now = Timestamp::now();
        tx.execute_raw(self.db.stmt(
            "DELETE FROM email_sends WHERE created_at <= $1",
            vec![rfc3339(now - SignedDuration::from_hours(1)).into()],
        ))
        .await?;
        let rows = tx
            .query_all_raw(self.db.stmt(
                "SELECT address_hash, ip_hash, created_at FROM email_sends
             WHERE address_hash = $1 OR ip_hash = $2",
                vec![address.as_str().into(), ip.as_str().into()],
            ))
            .await?;
        let mut address_count = 0;
        let mut ip_count = 0;
        let mut address_first = now;
        let mut ip_first = now;
        let mut allow_at = now;
        for row in rows {
            let at =
                parse(&row.try_get::<String>("", "created_at")?).map_err(EmailError::Storage)?;
            if row.try_get::<String>("", "address_hash")? == address {
                address_count += 1;
                address_first = address_first.min(at);
                allow_at = allow_at.max(at + SignedDuration::from_secs(COOLDOWN));
            }
            if row.try_get::<String>("", "ip_hash")? == ip {
                ip_count += 1;
                ip_first = ip_first.min(at);
            }
        }
        if address_count >= 5 {
            allow_at = allow_at.max(address_first + SignedDuration::from_hours(1));
        }
        if ip_count >= 20 {
            allow_at = allow_at.max(ip_first + SignedDuration::from_hours(1));
        }
        if allow_at > now {
            return Ok(Some(
                ((allow_at - now).as_millis() as i64 + 999).max(1000) / 1000,
            ));
        }
        tx.execute_raw(self.db.stmt(
            "INSERT INTO email_sends (address_hash,ip_hash,created_at) VALUES ($1,$2,$3)",
            vec![address.into(), ip.into(), rfc3339(now).into()],
        ))
        .await?;
        tx.commit().await?;
        Ok(None)
    }

    pub(crate) async fn issue_email_code(
        &self,
        address: &str,
        user_id: Option<&str>,
    ) -> Result<String, EmailError> {
        let random = loop {
            let n = OsRng.next_u32();
            if n < 4_294_000_000 {
                break n % 1_000_000;
            }
        };
        let code = format!("{random:06}");
        self.store_email_code(address, user_id, &code).await?;
        Ok(code)
    }

    /// Store an unmatchable code hash for an already-verified address so sign-up
    /// requests and follow-up probes match unknown addresses in timing and state.
    pub(crate) async fn issue_decoy_email_code(&self, address: &str) -> Result<(), EmailError> {
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        let decoy = format!("decoy:{}", hex::encode(bytes));
        self.store_email_code(address, None, &decoy).await
    }

    async fn store_email_code(
        &self,
        address: &str,
        user_id: Option<&str>,
        secret: &str,
    ) -> Result<(), EmailError> {
        let hash = Self::hash_password_async(secret)
            .await
            .map_err(EmailError::Storage)?;
        let tx = self.db.begin_write().await?;
        let now = Timestamp::now();
        tx.execute_raw(self.db.stmt(
            "DELETE FROM email_codes WHERE expires_at <= $1",
            vec![rfc3339(now).into()],
        ))
        .await?;
        tx.execute_raw(self.db.stmt(
            "INSERT INTO email_codes (address, purpose, code_hash, attempts, expires_at, created_at)
             VALUES ($1, $2, $3, 0, $4, $5)
             ON CONFLICT (address, purpose) DO UPDATE SET code_hash = excluded.code_hash,
             attempts = 0, expires_at = excluded.expires_at, created_at = excluded.created_at",
            vec![
                address.to_lowercase().into(),
                purpose(user_id).into(),
                hash.into(),
                rfc3339(now + SignedDuration::from_mins(10)).into(),
                rfc3339(now).into(),
            ],
        ))
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn check_email_code<'a>(
        &self,
        address: &'a str,
        user_id: Option<&str>,
        code: &str,
    ) -> Result<Proof<'a>, EmailError> {
        let code = code.trim();
        if code.is_empty() {
            return Err(EmailError::CodeRequired);
        }
        let purpose = purpose(user_id);
        let key = address.to_lowercase();
        let now = rfc3339(Timestamp::now());
        // Reserve one attempt atomically before Argon2 so parallel guesses cannot exceed 5.
        let row = self
            .db
            .write()
            .await
            .query_one_raw(self.db.stmt(
                "UPDATE email_codes SET attempts = attempts + 1
                 WHERE address = $1 AND purpose = $2 AND attempts < 5 AND expires_at > $3
                 RETURNING code_hash",
                vec![
                    key.as_str().into(),
                    purpose.as_str().into(),
                    now.as_str().into(),
                ],
            ))
            .await?;
        let Some(row) = row else {
            let existing = self
                .db
                .read()
                .query_one_raw(self.db.stmt(
                    "SELECT expires_at FROM email_codes WHERE address = $1 AND purpose = $2",
                    vec![key.as_str().into(), purpose.as_str().into()],
                ))
                .await?;
            if existing
                .map(|r| r.try_get::<String>("", "expires_at"))
                .transpose()?
                .is_some_and(|exp| exp <= now)
            {
                return Err(EmailError::Expired);
            }
            return Err(EmailError::Invalid);
        };
        let hash: String = row.try_get("", "code_hash")?;
        if code.len() != 6
            || !code.bytes().all(|b| b.is_ascii_digit())
            || !Self::verify_password_async(code, &hash)
                .await
                .map_err(EmailError::Storage)?
        {
            return Err(EmailError::Invalid);
        }
        // A valid code does not burn a wrong-try slot (e.g. if registration fails on username).
        // Matching code_hash prevents touching a code re-issued while Argon2 was running.
        self.db
            .write()
            .await
            .execute_raw(self.db.stmt(
                "UPDATE email_codes SET attempts = CASE WHEN attempts > 0 THEN attempts - 1 ELSE 0 END
                 WHERE address = $1 AND purpose = $2 AND code_hash = $3",
                vec![key.into(), purpose.as_str().into(), hash.as_str().into()],
            ))
            .await?;
        Ok(Proof {
            address,
            purpose,
            hash,
        })
    }

    pub(super) async fn consume_code_tx(
        &self,
        tx: &DatabaseTransaction,
        proof: Proof<'_>,
    ) -> Result<(), EmailError> {
        let deleted = tx
            .execute_raw(self.db.stmt(
                "DELETE FROM email_codes WHERE address = $1 AND purpose = $2
             AND code_hash = $3 AND attempts < 5 AND expires_at > $4",
                vec![
                    proof.address.to_lowercase().into(),
                    proof.purpose.into(),
                    proof.hash.into(),
                    rfc3339(Timestamp::now()).into(),
                ],
            ))
            .await?;
        if deleted.rows_affected() == 0 {
            return Err(EmailError::Invalid);
        }
        Ok(())
    }

    pub(super) async fn set_email_tx(
        &self,
        tx: &DatabaseTransaction,
        id: &str,
        address: Option<&str>,
    ) -> Result<(), String> {
        let address = address.map(str::trim).filter(|s| !s.is_empty());
        let changed = tx
            .execute_raw(self.db.stmt(
                "UPDATE users SET email = $1, email_verified_at = NULL, updated_at = $2
             WHERE id = $3 AND email IS DISTINCT FROM $1",
                vec![address.into(), rfc3339(Timestamp::now()).into(), id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        if changed.rows_affected() != 0 {
            self.revoke_email_proofs_tx(tx, id)
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    async fn revoke_email_proofs_tx(
        &self,
        tx: &DatabaseTransaction,
        id: &str,
    ) -> Result<(), DbErr> {
        tx.execute_raw(self.db.stmt(
            "DELETE FROM password_resets WHERE user_id=$1 AND created_by IS NULL",
            vec![id.into()],
        ))
        .await?;
        tx.execute_raw(self.db.stmt(
            "DELETE FROM email_codes WHERE purpose=$1",
            vec![purpose(Some(id)).into()],
        ))
        .await?;
        Ok(())
    }

    pub(super) async fn set_verified_tx(
        &self,
        tx: &DatabaseTransaction,
        id: &str,
        verified: bool,
    ) -> Result<(), EmailError> {
        let now = rfc3339(Timestamp::now());
        if verified {
            let result = tx
                .execute_raw(self.db.stmt(
                    "UPDATE users SET email_verified_at = COALESCE(email_verified_at, $1), updated_at = $2
                     WHERE id = $3 AND email IS NOT NULL",
                    vec![now.as_str().into(), now.into(), id.into()],
                ))
                .await
                .map_err(|error| match error.sql_err() {
                    Some(SqlErr::UniqueConstraintViolation(_)) => EmailError::InUse,
                    _ => error.into(),
                })?;
            if result.rows_affected() == 0 {
                return Err(EmailError::Required);
            }
        } else {
            let cleared = tx
                .execute_raw(self.db.stmt(
                    "UPDATE users SET email_verified_at = NULL, updated_at = $1
                     WHERE id = $2 AND email_verified_at IS NOT NULL",
                    vec![now.into(), id.into()],
                ))
                .await?;
            if cleared.rows_affected() != 0 {
                self.revoke_email_proofs_tx(tx, id).await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn verify_email(&self, id: &str, proof: Proof<'_>) -> Result<(), EmailError> {
        let tx = self.db.begin_write().await?;
        let lock = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let user = tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT id FROM users WHERE id=$1 AND email=$2{lock}"),
                vec![id.into(), proof.address.into()],
            ))
            .await?;
        if user.is_none() {
            return Err(EmailError::Invalid);
        }
        self.consume_code_tx(&tx, proof).await?;
        self.set_verified_tx(&tx, id, true).await?;
        tx.commit().await?;
        self.api_key_cache.invalidate_by_user_id(id);
        Ok(())
    }

    pub(crate) async fn verified_account(
        &self,
        address: &str,
    ) -> Result<Option<(String, String)>, EmailError> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                "SELECT username, email FROM users
             WHERE lower(email) = lower($1) AND email_verified_at IS NOT NULL",
                vec![address.into()],
            ))
            .await?;
        row.map(|row| Ok((row.try_get("", "username")?, row.try_get("", "email")?)))
            .transpose()
    }
}
