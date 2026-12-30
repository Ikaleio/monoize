use super::{users::USER_SELECT_COLUMNS, *};
use std::fmt::Write;

// Bound secondary queries to the page. Unpaginated exports can exceed SQL bind limits.
pub(crate) fn user_page_filter(users: &[User], values: &mut Vec<SeaValue>) -> String {
    if users.is_empty() {
        return String::from(" AND 1 = 0");
    }
    if users.len() > 200 {
        return String::new();
    }
    let mut filter = String::from(" AND user_id IN (");
    for (i, user) in users.iter().enumerate() {
        if i != 0 {
            filter.push(',');
        }
        values.push(user.id.as_str().into());
        write!(filter, "${}", values.len()).unwrap();
    }
    filter.push(')');
    filter
}

impl UserStore {
    pub(crate) async fn list_users(
        &self,
        username: Option<String>,
        search: Option<String>,
        limit: Option<i64>,
        offset: i64,
    ) -> Result<(Vec<User>, i64), String> {
        let mut filter =
            String::from("FROM users WHERE substr(lower(username), 1, 9) != '_monoize_'");
        let mut values = Vec::new();
        if let Some(name) = username {
            filter.push_str(" AND username = $1");
            values.push(name.into());
        }
        if let Some(search) = search.filter(|s| !s.is_empty()) {
            let contains = if self.db.is_postgres() {
                "strpos"
            } else {
                "instr"
            };
            values.push(search.into());
            let n = values.len();
            write!(
                filter,
                " AND ({contains}(lower(username), lower(${n})) > 0 \
                OR {contains}(lower(email), lower(${n})) > 0)"
            )
            .unwrap();
        }
        let read = self.db.read_snapshot().await?;
        let mut sql =
            format!("SELECT {USER_SELECT_COLUMNS} {filter} ORDER BY created_at DESC, id DESC");
        let total = if limit.is_some() || offset != 0 {
            let row = read
                .query_one_raw(self.db.stmt(
                    &format!("SELECT COUNT(*) AS total {filter}"),
                    values.clone(),
                ))
                .await
                .map_err(|e| e.to_string())?
                .ok_or("missing user count")?;
            match limit {
                Some(limit) => {
                    values.push(limit.into());
                    let l = values.len();
                    values.push(offset.into());
                    let o = values.len();
                    write!(sql, " LIMIT ${l} OFFSET ${o}").unwrap();
                }
                None if self.db.is_postgres() => {
                    values.push(offset.into());
                    write!(sql, " OFFSET ${}", values.len()).unwrap();
                }
                None => {
                    values.push(offset.into());
                    write!(sql, " LIMIT -1 OFFSET ${}", values.len()).unwrap();
                }
            }
            Some(row.try_get("", "total").map_err(|e| e.to_string())?)
        } else {
            None
        };
        let rows = read
            .query_all_raw(self.db.stmt(&sql, values))
            .await
            .map_err(|e| e.to_string())?;
        let mut users = rows
            .iter()
            .map(|row| self.row_to_user(row, Vec::new()))
            .collect::<Result<Vec<_>, _>>()?;
        if !users.is_empty() {
            let mut groups = self.load_user_groups_map(&read, &users).await?;
            for user in &mut users {
                user.group_ids = groups.remove(&user.id).unwrap_or_default();
            }
        }
        read.commit().await.map_err(|e| e.to_string())?;
        let total = total.unwrap_or(users.len() as i64);
        Ok((users, total))
    }
}
