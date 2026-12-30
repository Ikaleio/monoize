use super::extract::Query;
use super::session_helpers::get_current_user;
use crate::{
    app::AppState,
    users::home::{Filter, UsageQuery},
};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use jiff::{
    SignedDuration, Timestamp,
    tz::{AmbiguousOffset, TimeZone},
};
use monoize_core::error::{AppError, AppResult};
use serde::Deserialize;

const DAY: i64 = 86_400_000;

fn invalid() -> AppError {
    AppError::new(
        StatusCode::BAD_REQUEST,
        "invalid_usage_query",
        "Invalid usage range or filter",
    )
}

fn internal(error: String) -> AppError {
    tracing::error!(%error, "Could not load personal usage");
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "Could not load usage",
    )
}

#[derive(Deserialize)]
pub(crate) struct Params {
    from: i64,
    to: i64,
    model: Option<String>,
    key: Option<String>,
    previous: Option<i64>,
    step: Option<i64>,
    timezone: Option<String>,
    session: Option<String>,
    series: Option<String>,
    #[serde(default)]
    failed: bool,
    #[serde(default)]
    page: u32,
}

impl Params {
    // The same boundaries drive aggregation, labels, rates and request drill-down.
    // Local wall time can skip an hour or occur twice at a DST transition.
    fn boundaries(&self, step: i64) -> AppResult<Vec<i64>> {
        let zone =
            TimeZone::get(self.timezone.as_deref().unwrap_or("UTC")).map_err(|_| invalid())?;
        let wall = |ms| {
            Timestamp::from_millisecond(ms)
                .map(|t| zone.to_datetime(t))
                .map_err(|_| invalid())
        };
        let start = wall(self.from)?;
        let end = wall(self.to)?;
        let midnight = start.start_of_day();
        let elapsed = start.duration_since(midnight).as_millis() as i64;
        let mut times = vec![self.from];
        // Sub-hour buckets advance by elapsed time; both instances of a repeated
        // hour then fall on the same local clock grid without skipping a sample.
        if step <= 3_600_000 {
            let mut cursor = self.from + step - elapsed % step;
            while cursor < self.to {
                times.push(cursor);
                cursor += step;
            }
        } else {
            let mut local = midnight + SignedDuration::from_millis(elapsed / step * step);
            while local <= end {
                let mut append = |offset: jiff::tz::Offset| -> AppResult<()> {
                    let at = offset
                        .to_timestamp(local)
                        .map_err(|_| invalid())?
                        .as_millisecond();
                    if at > self.from && at < self.to {
                        times.push(at);
                    }
                    Ok(())
                };
                match zone.to_ambiguous_timestamp(local).offset() {
                    AmbiguousOffset::Unambiguous { offset } => append(offset)?,
                    AmbiguousOffset::Fold { before, after } => {
                        append(before)?;
                        append(after)?;
                    }
                    AmbiguousOffset::Gap { .. } => {}
                }
                local = local
                    .checked_add(SignedDuration::from_millis(step))
                    .map_err(|_| invalid())?;
            }
        }
        if times.len() > 128 {
            return Err(invalid());
        }
        times.push(self.to);
        Ok(times)
    }

    fn parse(self) -> AppResult<UsageQuery> {
        let len = self.to.checked_sub(self.from).ok_or_else(invalid)?;
        let previous = self.previous.unwrap_or(self.from);
        let step = self.step.unwrap_or(len);
        if self.from < 0
            || !(1..=31 * DAY).contains(&len)
            || self.step.is_some_and(|width| !(1..=DAY).contains(&width))
            || (len - 1) / step >= 128
            || !(0..=self.from).contains(&previous)
            || self.from - previous > 31 * DAY
            || self
                .session
                .as_ref()
                .is_some_and(|id| monoize_core::client_sessions::normalize(id).as_ref() != Some(id))
        {
            return Err(invalid());
        }
        let boundaries = if self.step.is_some() {
            self.boundaries(step)?
        } else {
            vec![self.from, self.to]
        };
        let filter = self
            .series
            .as_deref()
            .map(serde_json::from_str::<Filter>)
            .transpose()
            .map_err(|_| invalid())?;
        if filter
            .as_ref()
            .is_some_and(|f| f.ids.is_empty() || f.ids.len() > 5)
        {
            return Err(invalid());
        }
        Ok(UsageQuery {
            from: self.from,
            to: self.to,
            previous,
            boundaries,
            model: self.model,
            key: self.key,
            session: self.session,
            filter,
            failed: self.failed,
            page: self.page,
        })
    }
}

pub(crate) async fn summary(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<Params>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let q = params.parse()?;
    if q.previous > q.from - (q.to - q.from)
        || q.filter.is_some()
        || q.session.is_some()
        || q.failed
    {
        return Err(invalid());
    }
    let db = state.full_db();
    if let Some(cached) = db
        .user_store
        .try_home_usage_cached(&user.id, &q)
        .await
        .map_err(internal)?
    {
        return Ok(Json(cached));
    }
    let _report = super::report_slot().await?;
    db.user_store
        .home_usage(&user.id, &q)
        .await
        .map(Json)
        .map_err(internal)
}

pub(crate) async fn requests(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<Params>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let q = params.parse()?;
    let _report = super::report_slot().await?;
    state
        .full_db()
        .user_store
        .home_requests(&user.id, &q)
        .await
        .map(Json)
        .map_err(internal)
}

#[derive(Deserialize)]
pub(crate) struct Recent {
    model: String,
    key: Option<String>,
}

pub(crate) async fn recent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<Recent>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let _report = super::report_slot().await?;
    let to = Timestamp::now().as_millisecond();
    state
        .full_db()
        .user_store
        .home_recent(
            &user.id,
            to - 30 * DAY,
            to,
            &params.model,
            params.key.as_deref(),
        )
        .await
        .map(Json)
        .map_err(internal)
}
