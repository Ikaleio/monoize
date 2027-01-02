use super::identities::Identity;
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
    pub(crate) async fn has_registered_users(
        &self,
        conn: &impl ConnectionTrait,
    ) -> Result<bool, String> {
        conn.query_one_raw(self.db.stmt(
            "SELECT 1 FROM users WHERE substr(lower(username), 1, 9) != '_monoize_' LIMIT 1",
            vec![],
        ))
        .await
        .map(|row| row.is_some())
        .map_err(|e| e.to_string())
    }

    pub(crate) async fn check_registration_invite(
        &self,
        invite: Option<&str>,
    ) -> Result<(), RegisterUserError> {
        let code = invite
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(RegisterUserError::InviteRequired)?;
        self.check_usable_invite_on(self.db.read(), code, false)
            .await
            .map_err(RegisterUserError::Invite)?;
        Ok(())
    }

    pub(crate) async fn register_user_atomic(
        &self,
        username: &str,
        password: &str,
        invite: Option<&str>,
        session_ttl_days: i64,
        proof: Option<email::Proof<'_>>,
        identity: Option<&Identity>,
    ) -> Result<RegisteredUser, RegisterUserError> {
        let invite = invite.map(str::trim).filter(|code| !code.is_empty());
        let password_hash = if identity.is_some() {
            String::new()
        } else {
            Self::hash_password_async(password).await?
        };
        let _registration_guard = self.registration_lock.lock().await;
        let tx = self.db.begin_write().await?;
        let (mode, email_required, methods) =
            SettingsStore::lock_registration_policy(&self.db, &tx).await?;
        let first = !self.has_registered_users(&*tx).await?;
        let allowed = match identity {
            Some(id) => {
                !first
                    && id.enabled(&methods)
                    && methods.enabled(id.provider).is_some_and(|p| p.signup)
            }
            None => first || methods.password_signup,
        };
        if !allowed {
            return Err(RegisterUserError::RegistrationDisabled);
        }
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
        // The operator could enable verification while the password is being hashed.
        if !first && email_required && proof.is_none() {
            return Err(RegisterUserError::Email(email::EmailError::Required));
        }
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
        if first {
            // The operator pays the upstreams, so a new site must not refuse its owner.
            tx.execute_raw(self.db.stmt(
                "UPDATE users SET balance_unlimited = 1 WHERE id = $1",
                vec![user.id.clone().into()],
            ))
            .await?;
            user.balance_unlimited = true;
        }
        if let Some(id) = identity
            && !self.attach_identity(&tx, &user.id, id).await?
        {
            return Err(RegisterUserError::IdentityTaken);
        }
        if let Some(proof) = proof {
            let address = proof.address;
            self.consume_code_tx(&tx, proof)
                .await
                .map_err(RegisterUserError::Email)?;
            self.set_email_tx(&tx, &user.id, Some(address)).await?;
            self.set_verified_tx(&tx, &user.id, true)
                .await
                .map_err(RegisterUserError::Email)?;
            user.email = Some(address.to_owned());
            user.email_verified = true;
        }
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
