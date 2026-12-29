use super::*;
use axum::extract::Query;
use axum::http::Uri;

fn invalid_query(message: &'static str) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
}

fn page<'a>(uri: &Uri, ids: &'a [VisibleModel]) -> AppResult<(&'a [VisibleModel], bool)> {
    let Query(params) = Query::<Vec<(String, String)>>::try_from_uri(uri)
        .map_err(|_| invalid_query("invalid model query"))?;
    let mut limit = None;
    let mut cursor = None;
    let mut stages = Vec::new();
    for (name, value) in params {
        match name.as_str() {
            "limit" => {
                if limit.is_some() {
                    return Err(invalid_query("duplicate limit"));
                }
                let size = value
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=1000).contains(n));
                limit = Some(
                    size.ok_or_else(|| invalid_query("limit must be an integer from 1 to 1000"))?,
                );
            }
            "before_id" | "after_id" => {
                if cursor.is_some() {
                    return Err(invalid_query("specify only one model cursor"));
                }
                cursor = Some((name == "before_id", value));
            }
            "lifecycle[]" => {
                if stages.len() == 3
                    || !matches!(value.as_str(), "active" | "deprecated" | "retired")
                {
                    return Err(invalid_query("invalid model lifecycle filter"));
                }
                stages.push(value);
            }
            _ => {}
        }
    }
    // The routing catalog only publishes active logical models.
    if !stages.is_empty() && !stages.iter().any(|stage| stage == "active") {
        return Ok((&[], false));
    }
    let limit = limit.unwrap_or(20);
    let mut start = 0;
    if let Some((before, id)) = cursor {
        let index = ids
            .binary_search_by(|m| m.id.as_ref().cmp(&id))
            .map_err(|_| invalid_query("invalid model cursor"))?;
        if before {
            start = index.saturating_sub(limit);
            return Ok((&ids[start..index], start > 0));
        }
        start = index + 1;
    }
    let end = (start + limit).min(ids.len());
    Ok((&ids[start..end], end < ids.len()))
}

pub(super) async fn discover(
    state: &Gateway,
    uri: &Uri,
    ids: &[VisibleModel],
    model: Option<&VisibleModel>,
) -> AppResult<Response> {
    let (ids, has_more) = match model {
        Some(id) => (std::slice::from_ref(id), false),
        None => page(uri, ids)?,
    };
    let targets: Vec<_> = ids.iter().map(|model| model.target.as_ref()).collect();
    let limits = state
        .host
        .token_limits(&targets, false)
        .await
        .map_err(|err| {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "model_store_error", err)
        })?;
    let descriptor = |model: &VisibleModel| {
        let id = model.id.as_ref();
        let metadata = limits.get(model.target.as_ref());
        json!({
            "id": id,
            "type": "model",
            "display_name": id,
            "created_at": "1970-01-01T00:00:00Z",
            "capabilities": null,
            "line": null,
            "lifecycle": "active",
            "deprecated_at": null,
            "retires_at": null,
            "max_input_tokens": metadata.and_then(|m| m.max_input_tokens),
            "max_tokens": metadata.and_then(|m| m.max_output_tokens),
        })
    };
    if let Some(id) = model {
        return Ok(Json(descriptor(id)).into_response());
    }
    #[derive(serde::Serialize)]
    struct Page<'a> {
        data: Vec<Value>,
        first_id: Option<&'a str>,
        last_id: Option<&'a str>,
        has_more: bool,
    }
    Ok(Json(Page {
        data: ids.iter().map(descriptor).collect(),
        first_id: ids.first().map(|m| m.id.as_ref()),
        last_id: ids.last().map(|m| m.id.as_ref()),
        has_more,
    })
    .into_response())
}
