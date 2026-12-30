use super::extract::{Json, Query};
use super::session_helpers::{get_current_user, require_admin};
use crate::{app::AppState, users::User};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
};
use futures_util::{StreamExt, stream};
use jiff::Timestamp;
use monoize_core::error::{AppError, AppResult};
use sea_orm::{ConnectionTrait, DbErr, FromQueryResult, Value};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeSet, HashMap},
    convert::Infallible,
};

// Match site-wide, direct recipient, explicitly assigned group, or public group when enabled.
const AUDIENCE: &str = "(a.site_wide = 1
    OR EXISTS (SELECT 1 FROM announcement_users u WHERE u.announcement_id = a.id AND u.user_id = $1)
    OR EXISTS (SELECT 1 FROM announcement_groups g JOIN user_groups ug ON ug.group_id = g.group_id WHERE g.announcement_id = a.id AND ug.user_id = $1)
    OR ($2 = 1 AND EXISTS (SELECT 1 FROM announcement_groups g JOIN monoize_groups mg ON mg.id = g.group_id WHERE g.announcement_id = a.id AND mg.user_selectable = 1)))";
const ACTIVE: &str = "a.publish_at_ms <= $3 AND (a.expires_at_ms IS NULL OR a.expires_at_ms > $3)";
const FIELDS: &str = "a.id, a.revision, a.title, a.content, a.publish_at_ms, a.expires_at_ms";

fn audience_args(user: &User, now: i64) -> Vec<Value> {
    vec![
        user.id.as_str().into(),
        i32::from(user.include_public_groups).into(),
        now.into(),
    ]
}

#[derive(Serialize, FromQueryResult)]
struct Announcement {
    id: String,
    revision: i64,
    title: String,
    content: String,
    publish_at_ms: i64,
    expires_at_ms: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnnouncementInput {
    title: String,
    content: String,
    publish_at_ms: Option<i64>,
    expires_at_ms: Option<i64>,
    site_wide: bool,
    #[serde(default)]
    group_ids: BTreeSet<String>,
    #[serde(default)]
    user_ids: BTreeSet<String>,
}

#[derive(Deserialize)]
pub struct RevisionQuery {
    revision: Option<i64>,
}

fn storage(error: DbErr) -> AppError {
    tracing::error!(%error, "announcement storage failed");
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "storage_error",
        "Announcements unavailable",
    )
}

fn invalid(message: &str) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_announcement", message)
}

fn changed() -> AppError {
    AppError::new(
        StatusCode::CONFLICT,
        "announcement_changed",
        "The announcement was changed or removed. Check the latest version and try again.",
    )
}

fn missing() -> AppError {
    AppError::new(
        StatusCode::NOT_FOUND,
        "announcement_unavailable",
        "Announcement unavailable",
    )
}

fn private(value: impl Serialize) -> Response {
    ([(header::CACHE_CONTROL, "private, no-store")], Json(value)).into_response()
}

/// Save the schedule and all validated recipients in a single transaction.
pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<AnnouncementInput>,
) -> AppResult<Response> {
    require_admin(&headers, &state).await?;
    save(&state, input, None).await
}

/// Replace an announcement only if the administrator edited the current revision.
pub async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<RevisionQuery>,
    Json(input): Json<AnnouncementInput>,
) -> AppResult<Response> {
    require_admin(&headers, &state).await?;
    let revision = query.revision.ok_or_else(|| invalid("Missing revision"))?;
    save(&state, input, Some((id, revision))).await
}

async fn save(
    state: &AppState,
    input: AnnouncementInput,
    existing: Option<(String, i64)>,
) -> AppResult<Response> {
    let title = input.title.trim();
    let content = input.content.trim();
    if title.is_empty()
        || title.chars().count() > 160
        || title.contains('\0')
        || content.is_empty()
        || content.chars().count() > 50_000
        || content.contains('\0')
    {
        return Err(invalid(
            "Provide a title (1–160 characters) and content (1–50000 characters)",
        ));
    }
    let publish_at_ms = match input.publish_at_ms {
        Some(time) => time,
        None if existing.is_none() => Timestamp::now().as_millisecond(),
        None => return Err(invalid("Missing publication time")),
    };
    if jiff::Timestamp::from_millisecond(publish_at_ms).is_err()
        || input.expires_at_ms.is_some_and(|end| {
            end <= publish_at_ms || jiff::Timestamp::from_millisecond(end).is_err()
        })
    {
        return Err(invalid(
            "Invalid schedule: expiration must follow publication",
        ));
    }
    if input.site_wide != (input.group_ids.is_empty() && input.user_ids.is_empty()) {
        return Err(invalid("Choose everyone or at least one group or user"));
    }

    let db = &state.full_db().db_pool;
    let tx = db.begin_write().await.map_err(storage)?;
    let (id, previous) = match existing {
        Some((id, revision)) => (id, Some(revision)),
        None => (uuid::Uuid::new_v4().to_string(), None),
    };
    let mut args = vec![
        id.as_str().into(),
        title.into(),
        content.into(),
        publish_at_ms.into(),
        input.expires_at_ms.into(),
        i32::from(input.site_wide).into(),
    ];
    let revision = if let Some(previous) = previous {
        args.push(previous.into());
        let result = tx
            .execute_raw(db.stmt(
                "UPDATE announcements SET title = $2, content = $3, publish_at_ms = $4,
             expires_at_ms = $5, site_wide = $6, revision = revision + 1
             WHERE id = $1 AND revision = $7",
                args,
            ))
            .await
            .map_err(storage)?;
        if result.rows_affected() == 0 {
            return Err(changed());
        }
        for table in ["announcement_groups", "announcement_users"] {
            tx.execute_raw(db.stmt(
                &format!("DELETE FROM {table} WHERE announcement_id = $1"),
                vec![id.as_str().into()],
            ))
            .await
            .map_err(storage)?;
        }
        previous + 1
    } else {
        tx.execute_raw(db.stmt(
            "INSERT INTO announcements (id, title, content, publish_at_ms, expires_at_ms, site_wide)
             VALUES ($1, $2, $3, $4, $5, $6)",
            args,
        )).await.map_err(storage)?;
        1
    };

    // INSERT ... SELECT validates a batch without a round trip per recipient.
    for (ids, sql) in [
        (
            input.group_ids,
            "INSERT INTO announcement_groups (announcement_id, group_id)
            SELECT $1, id FROM monoize_groups WHERE id IN",
        ),
        (
            input.user_ids,
            "INSERT INTO announcement_users (announcement_id, user_id)
            SELECT $1, id FROM users WHERE substr(lower(username), 1, 9) != '_monoize_' AND id IN",
        ),
    ] {
        let ids: Vec<_> = ids.into_iter().collect();
        for batch in ids.chunks(500) {
            let params = (2..=batch.len() + 1)
                .map(|n| format!("${n}"))
                .collect::<Vec<_>>()
                .join(",");
            let mut args = vec![id.as_str().into()];
            args.extend(batch.iter().map(|target| Value::from(target.as_str())));
            let inserted = tx
                .execute_raw(db.stmt(&format!("{sql} ({params})"), args))
                .await
                .map_err(storage)?;
            if inserted.rows_affected() != batch.len() as u64 {
                return Err(invalid("Unknown recipient"));
            }
        }
    }
    tx.commit().await.map_err(storage)?;
    state.announcement_changes.send_replace(());
    Ok(private(json!({
        "id": id,
        "revision": revision,
        "publish_at_ms": publish_at_ms,
    })))
}

/// List schedules, including unpublished announcements, for administrators only.
pub async fn manage(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    require_admin(&headers, &state).await?;
    let db = &state.full_db().db_pool;
    let sql = format!(
        "SELECT {FIELDS}, a.site_wide FROM announcements a ORDER BY a.publish_at_ms DESC, a.id DESC"
    );
    let rows = db
        .read()
        .query_all_raw(db.stmt(&sql, vec![]))
        .await
        .map_err(storage)?;
    // Fetch the two sets together without multiplying group and user rows in a join.
    let targets = db
        .read()
        .query_all_raw(db.stmt(
            "SELECT announcement_id, group_id AS target, 0 AS direct FROM announcement_groups
         UNION ALL SELECT announcement_id, user_id, 1 FROM announcement_users
         ORDER BY announcement_id, target",
            vec![],
        ))
        .await
        .map_err(storage)?;
    let mut groups = HashMap::<String, Vec<String>>::new();
    let mut users = HashMap::<String, Vec<String>>::new();
    for target in targets {
        let map = if target.try_get::<i32>("", "direct").map_err(storage)? == 1 {
            &mut users
        } else {
            &mut groups
        };
        let id = target.try_get("", "announcement_id").map_err(storage)?;
        map.entry(id)
            .or_default()
            .push(target.try_get("", "target").map_err(storage)?);
    }
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let announcement = Announcement::from_query_result(&row, "").map_err(storage)?;
        let group_ids = groups.remove(&announcement.id).unwrap_or_default();
        let user_ids = users.remove(&announcement.id).unwrap_or_default();
        items.push(json!({
            "announcement": announcement,
            "site_wide": row.try_get::<i32>("", "site_wide").map_err(storage)? == 1,
            "group_count": group_ids.len(),
            "user_count": user_ids.len(),
            "group_ids": group_ids,
            "user_ids": user_ids,
        }));
    }
    Ok(private(
        json!({"now_ms": Timestamp::now().as_millisecond(), "items": items}),
    ))
}

/// Withdraw the revision the administrator confirmed, including its receipts.
pub async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<RevisionQuery>,
) -> AppResult<Response> {
    require_admin(&headers, &state).await?;
    let revision = query.revision.ok_or_else(|| invalid("Missing revision"))?;
    let db = &state.full_db().db_pool;
    let result = db
        .write()
        .await
        .execute_raw(db.stmt(
            "DELETE FROM announcements WHERE id = $1 AND revision = $2",
            vec![id.into(), revision.into()],
        ))
        .await
        .map_err(storage)?;
    if result.rows_affected() == 0 {
        return Err(changed());
    }
    state.announcement_changes.send_replace(());
    Ok(private(json!({"success": true})))
}

/// Return the next unread announcement and a wake-up time, never future content.
pub async fn pending(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    let user = get_current_user(&headers, &state).await?;
    let now = Timestamp::now().as_millisecond();
    let db = &state.full_db().db_pool;
    let pending_sql = format!(
        "SELECT {FIELDS} FROM announcements a WHERE {AUDIENCE} AND {ACTIVE}
         AND NOT EXISTS (SELECT 1 FROM announcement_ack r WHERE r.announcement_id = a.id
                         AND r.user_id = $1 AND r.revision = a.revision)
         ORDER BY a.publish_at_ms, a.id LIMIT 1"
    );
    let item = Announcement::find_by_statement(db.stmt(&pending_sql, audience_args(&user, now)))
        .one(db.read())
        .await
        .map_err(storage)?;
    let next_sql = format!(
        "SELECT a.publish_at_ms FROM announcements a WHERE {AUDIENCE} AND a.publish_at_ms > $3
         ORDER BY a.publish_at_ms LIMIT 1"
    );
    let next = db
        .read()
        .query_one_raw(db.stmt(&next_sql, audience_args(&user, now)))
        .await
        .map_err(storage)?
        .map(|row| row.try_get::<i64>("", "publish_at_ms"))
        .transpose()
        .map_err(storage)?;
    Ok(private(
        json!({"now_ms": now, "next_publish_at_ms": next, "item": item}),
    ))
}

/// Return active announcements for this recipient, including those already acknowledged.
pub async fn history(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    let user = get_current_user(&headers, &state).await?;
    let now = Timestamp::now().as_millisecond();
    let db = &state.full_db().db_pool;
    let sql = format!(
        "SELECT {FIELDS} FROM announcements a WHERE {AUDIENCE} AND {ACTIVE}
         ORDER BY a.publish_at_ms DESC, a.id DESC"
    );
    let items = Announcement::find_by_statement(db.stmt(&sql, audience_args(&user, now)))
        .all(db.read())
        .await
        .map_err(storage)?;
    Ok(private(json!({"now_ms": now, "items": items})))
}

/// An acknowledgement belongs only to the signed-in recipient and is idempotent across tabs.
pub async fn acknowledge(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<RevisionQuery>,
) -> AppResult<Response> {
    let user = get_current_user(&headers, &state).await?;
    let db = &state.full_db().db_pool;
    let conn = db.write().await;
    let mut args = audience_args(&user, Timestamp::now().as_millisecond());
    args.push(id.into());
    // An already-open pre-upgrade tab can acknowledge only the original publication.
    args.push(query.revision.unwrap_or(1).into());
    let sql = format!(
        "INSERT INTO announcement_ack (user_id, announcement_id, revision)
         SELECT $1, a.id, a.revision FROM announcements a
         WHERE a.id = $4 AND a.revision = $5 AND {AUDIENCE} AND {ACTIVE}
         ON CONFLICT (user_id, announcement_id) DO UPDATE SET revision = excluded.revision
         WHERE announcement_ack.revision <= excluded.revision"
    );
    let result = conn
        .execute_raw(db.stmt(&sql, args))
        .await
        .map_err(storage)?;
    if result.rows_affected() == 0 {
        return Err(missing());
    }
    Ok(private(json!({"success": true})))
}

/// Send only invalidations. The authenticated feed checks membership and timing on each fetch.
pub async fn stream(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    get_current_user(&headers, &state).await?;
    let changes = state.announcement_changes.subscribe();
    let events = stream::unfold(changes, |mut changes| async move {
        changes.changed().await.ok()?;
        Some((
            Ok::<_, Infallible>(Event::default().data("refresh")),
            changes,
        ))
    })
    .take_until(monoize_core::gateway::tasks::wait_for_shutdown(
        state.gateway.background_shutdown,
    ));
    Ok((
        [
            ("x-accel-buffering", "no"),
            ("cache-control", "no-store, no-transform"),
        ],
        Sse::new(events).keep_alive(KeepAlive::default()),
    )
        .into_response())
}
