use super::UserStore;
use super::groups::{Group, GroupStoreError, storage};
use sea_orm::{ConnectionTrait, TransactionTrait};
use serde::Deserialize;
use std::collections::HashSet;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetAutoGroupsInput {
    pub group_ids: Vec<String>,
}

/// Put the groups of the automatic list first, in its order. The rest keep theirs.
pub(super) fn sort_automatic_first(groups: &mut [Group]) {
    groups.sort_by_key(|group| (group.auto_position.is_none(), group.auto_position));
}

/// The groups that automatic routing tries, in order. `permitted` already has the
/// order of the automatic list, which also decides between equal multipliers.
pub(super) fn automatic_group_ids(permitted: &[Group], lowest_price: bool) -> Vec<String> {
    let mut groups: Vec<&Group> = permitted
        .iter()
        .filter(|group| group.auto_position.is_some())
        .collect();
    if lowest_price {
        groups.sort_by_cached_key(|group| {
            rust_decimal::Decimal::from_str_exact(&group.billing_ratio)
                .unwrap_or(rust_decimal::Decimal::MAX)
        });
    }
    groups.into_iter().map(|group| group.id.clone()).collect()
}

impl UserStore {
    /// Replace the list of groups that automatic routing tries.
    pub async fn set_auto_groups(&self, input: SetAutoGroupsInput) -> Result<(), GroupStoreError> {
        let invalid = |message: &str| GroupStoreError::InvalidAutoGroups(message.to_string());
        if input.group_ids.is_empty() {
            return Err(invalid("select at least one group"));
        }
        let unique: HashSet<&String> = input.group_ids.iter().collect();
        if unique.len() != input.group_ids.len() {
            return Err(invalid("group_ids contains duplicates"));
        }

        let write = self.db.write().await;
        let tx = write.begin().await.map_err(storage)?;
        tx.execute_unprepared("UPDATE monoize_groups SET auto_position = NULL")
            .await
            .map_err(storage)?;
        for (position, id) in (0_i32..).zip(&input.group_ids) {
            let updated = tx
                .execute_raw(self.db.stmt(
                    "UPDATE monoize_groups SET auto_position = $1 WHERE id = $2",
                    vec![position.into(), id.clone().into()],
                ))
                .await
                .map_err(storage)?;
            if updated.rows_affected() == 0 {
                return Err(invalid(&format!("unknown group id: {id}")));
            }
        }
        tx.commit().await.map_err(storage)?;
        self.api_key_cache.invalidate_all();
        Ok(())
    }
}
