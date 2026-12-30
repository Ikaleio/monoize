use super::{MAX_GROUP_IDS, UserStore};
use crate::users::GroupStoreError;
use monoize_core::monoize_routing::groups::canonicalize_group_ids;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use std::collections::HashMap;

fn group_storage_err(error: impl std::fmt::Display) -> GroupStoreError {
    GroupStoreError::Storage(error.to_string())
}

impl UserStore {
    pub(crate) async fn load_authorized_users_map(
        &self,
    ) -> Result<HashMap<String, Vec<String>>, String> {
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                "SELECT group_id, user_id FROM user_groups ORDER BY group_id ASC, user_id ASC",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let mut by_group: HashMap<String, Vec<String>> = HashMap::new();
        for row in rows {
            let group_id: String = row.try_get("", "group_id").map_err(|e| e.to_string())?;
            let user_id: String = row.try_get("", "user_id").map_err(|e| e.to_string())?;
            by_group.entry(group_id).or_default().push(user_id);
        }
        Ok(by_group)
    }

    pub(crate) async fn load_authorized_users_for_group(
        &self,
        group_id: &str,
    ) -> Result<Vec<String>, String> {
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                "SELECT user_id FROM user_groups WHERE group_id = $1 ORDER BY user_id ASC",
                vec![group_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.into_iter()
            .map(|row| row.try_get("", "user_id").map_err(|e| e.to_string()))
            .collect()
    }

    pub(crate) async fn replace_group_authorized_users_tx(
        &self,
        tx: &DatabaseTransaction,
        group_id: &str,
        user_ids: &[String],
    ) -> Result<(), GroupStoreError> {
        tx.execute_raw(self.db.stmt(
            "DELETE FROM user_groups WHERE group_id = $1",
            vec![group_id.into()],
        ))
        .await
        .map_err(group_storage_err)?;
        for user_id in user_ids {
            tx.execute_raw(self.db.stmt(
                "INSERT INTO user_groups (user_id, group_id) VALUES ($1, $2) \
                 ON CONFLICT (user_id, group_id) DO NOTHING",
                vec![user_id.clone().into(), group_id.into()],
            ))
            .await
            .map_err(group_storage_err)?;
        }
        Ok(())
    }

    pub(crate) async fn load_user_group_ids(&self, user_id: &str) -> Result<Vec<String>, String> {
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                "SELECT group_id FROM user_groups WHERE user_id = $1 ORDER BY group_id ASC",
                vec![user_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.into_iter()
            .map(|row| row.try_get("", "group_id").map_err(|e| e.to_string()))
            .collect()
    }

    pub(super) async fn load_user_groups_map(
        &self,
        read: &DatabaseTransaction,
        users: &[crate::users::User],
    ) -> Result<HashMap<String, Vec<String>>, String> {
        let mut values = Vec::new();
        let filter = super::user_page_filter(users, &mut values);
        let rows = read
            .query_all_raw(self.db.stmt(
                &format!("SELECT user_id, group_id FROM user_groups WHERE 1=1{filter} ORDER BY user_id ASC, group_id ASC"),
                values,
            ))
            .await
            .map_err(|e| e.to_string())?;
        let mut by_user: HashMap<String, Vec<String>> = HashMap::new();
        for row in rows {
            let user_id: String = row.try_get("", "user_id").map_err(|e| e.to_string())?;
            let group_id: String = row.try_get("", "group_id").map_err(|e| e.to_string())?;
            by_user.entry(user_id).or_default().push(group_id);
        }
        Ok(by_user)
    }

    pub(crate) async fn replace_user_groups_tx(
        &self,
        tx: &DatabaseTransaction,
        user_id: &str,
        group_ids: &[String],
    ) -> Result<(), String> {
        tx.execute_raw(self.db.stmt(
            "DELETE FROM user_groups WHERE user_id = $1",
            vec![user_id.into()],
        ))
        .await
        .map_err(|e| e.to_string())?;
        for group_id in group_ids {
            tx.execute_raw(self.db.stmt(
                "INSERT INTO user_groups (user_id, group_id) VALUES ($1, $2) \
                 ON CONFLICT (user_id, group_id) DO NOTHING",
                vec![user_id.into(), group_id.clone().into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub(crate) async fn validate_assigned_group_ids(
        &self,
        group_ids: &[String],
    ) -> Result<Vec<String>, String> {
        let canonical = canonicalize_group_ids(group_ids);
        if canonical.len() > MAX_GROUP_IDS {
            return Err(format!("at most {MAX_GROUP_IDS} groups can be assigned"));
        }
        if let Some(unknown) = self.find_unknown_group_id(&canonical).await? {
            return Err(format!("unknown group id: {unknown}"));
        }
        Ok(canonical)
    }
}
