use super::*;
use crate::settings::{RegistrationMode, SettingsStore};
use codes::CodeKind;

pub(crate) struct RegisteredUser {
    pub user: User,
    pub session: Session,
    pub active_plan_group_ids: Option<Vec<String>>,
}

impl From<sea_orm::DbErr> for RegisterUserError {
    fn from(error: sea_orm::DbErr) -> Self {
        Self::Storage(error.to_string())
    }
}

impl From<String> for RegisterUserError {
    fn from(error: String) -> Self {
        Self::Storage(error)
    }
}

impl UserStore {
    pub(crate) async fn register_user_atomic(
        &self,
        username: &str,
        password: &str,
        invite: Option<&str>,
        session_ttl_days: i64,
    ) -> Result<RegisteredUser, RegisterUserError> {
        let invite = invite.map(str::trim).filter(|code| !code.is_empty());
        let password_hash = Self::hash_password_async(password).await?;
        let _registration_guard = self.registration_lock.lock().await;
        let tx = self.db.begin_write().await?;
        let mode = SettingsStore::lock_registration_mode(&self.db, &tx).await?;
        let first = tx
            .query_one_raw(self.db.stmt(
                "SELECT 1 FROM users WHERE substr(lower(username), 1, 9) != '_monoize_' LIMIT 1",
                vec![],
            ))
            .await?
            .is_none();
        let (role, invite) = if first {
            (UserRole::SuperAdmin, None)
        } else {
            match mode {
                RegistrationMode::Closed => return Err(RegisterUserError::RegistrationDisabled),
                RegistrationMode::Invite if invite.is_none() => {
                    return Err(RegisterUserError::InviteRequired);
                }
                _ => (UserRole::User, invite),
            }
        };
        // Reject invalid, expired, or exhausted invites before probing username uniqueness.
        let locked_invite = match invite {
            Some(code) => Some(
                self.lock_usable_invite_tx(&tx, code)
                    .await
                    .map_err(RegisterUserError::Invite)?,
            ),
            None => None,
        };
        let mut user = self
            .insert_user_tx(&tx, username, password_hash, role, true, Vec::new())
            .await?
            .ok_or(RegisterUserError::UsernameExists)?;
        let mut active_plan_group_ids = None;
        let granted_invite = locked_invite.is_some();
        if let Some((row, now)) = locked_invite {
            let grant = self
                .apply_locked_code_tx(&tx, &user, 0, CodeKind::Invite, row, now)
                .await
                .map_err(RegisterUserError::Invite)?;
            user.balance_nano_usd = grant.balance_nano_usd;
            user.group_ids = grant.group_ids;
            active_plan_group_ids = grant.plan.map(|plan| plan.group_ids);
        }
        let session = self
            .insert_session(&*tx, &user.id, session_ttl_days)
            .await?;
        tx.commit().await?;
        if granted_invite {
            self.invalidate_code_grant(&user.id);
        }
        Ok(RegisteredUser {
            user,
            session,
            active_plan_group_ids,
        })
    }
}
