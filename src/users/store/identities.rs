use super::*;
use crate::settings::oauth::{OAuthSettings, Provider};
use serde::Serialize;

#[derive(Clone, Serialize)]
pub(crate) struct Identity {
    pub provider: Provider,
    #[serde(skip)]
    pub issuer: String,
    #[serde(skip)]
    pub subject: String,
    pub display_name: String,
    pub picture: Option<String>,
}

impl Identity {
    pub(crate) fn enabled(&self, settings: &OAuthSettings) -> bool {
        settings
            .enabled(self.provider)
            .is_some_and(|config| self.provider.issuer(config) == self.issuer)
    }
}

impl UserStore {
    pub(crate) async fn identity_owner(
        &self,
        identity: &Identity,
    ) -> Result<Option<String>, String> {
        let query = self.db.stmt(
            "SELECT user_id FROM user_identities
             WHERE provider = $1 AND issuer = $2 AND subject = $3",
            vec![
                identity.provider.id().into(),
                identity.issuer.clone().into(),
                identity.subject.clone().into(),
            ],
        );
        let row = self
            .db
            .read()
            .query_one_raw(query)
            .await
            .map_err(|e| e.to_string())?;
        row.map(|r| r.try_get("", "user_id"))
            .transpose()
            .map_err(|e| e.to_string())
    }

    pub(crate) async fn attach_identity(
        &self,
        tx: &DatabaseTransaction,
        uid: &str,
        identity: &Identity,
    ) -> Result<bool, sea_orm::DbErr> {
        let query = self.db.stmt(
            "INSERT INTO user_identities
                (user_id, provider, issuer, subject, display_name, picture, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT DO NOTHING",
            vec![
                uid.into(),
                identity.provider.id().into(),
                identity.issuer.clone().into(),
                identity.subject.clone().into(),
                identity.display_name.clone().into(),
                identity.picture.clone().into(),
                Timestamp::now().to_string().into(),
            ],
        );
        let result = tx.execute_raw(query).await?;
        Ok(result.rows_affected() == 1)
    }

    pub(crate) async fn identities(
        &self,
        conn: &impl ConnectionTrait,
        uid: &str,
    ) -> Result<Vec<Identity>, String> {
        let query = self.db.stmt(
            "SELECT provider, issuer, subject, display_name, picture
             FROM user_identities WHERE user_id = $1 ORDER BY created_at",
            vec![uid.into()],
        );
        let rows = conn.query_all_raw(query).await.map_err(|e| e.to_string())?;
        rows.into_iter()
            .map(|row| {
                let value = |name: &str| row.try_get::<String>("", name).map_err(|e| e.to_string());
                let provider = serde_json::from_value(Value::String(value("provider")?))
                    .map_err(|e| e.to_string())?;
                Ok(Identity {
                    provider,
                    issuer: value("issuer")?,
                    subject: value("subject")?,
                    display_name: value("display_name")?,
                    picture: row.try_get("", "picture").map_err(|e| e.to_string())?,
                })
            })
            .collect()
    }
}
