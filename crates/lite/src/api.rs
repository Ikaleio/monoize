mod keys;
mod providers;
use super::{
    clients,
    control::Restart,
    edit::{self, View},
    service::{Control, blocking},
};
use crate::edit::{Error, ErrorCode};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, Request, State},
    http::{Method, StatusCode, header},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post, put},
};
use futures_util::{StreamExt, stream};
use monoize_control::{ClientKind, ClientSettings, ClientState, Profile, SelectProfile, Service};
use monoize_core::error::AppError;

// Dashboard errors have explicit codes, not model-protocol error classifications.
struct DashboardError(AppError);
type DashboardResult<T> = Result<T, DashboardError>;
impl From<AppError> for DashboardError {
    fn from(error: AppError) -> Self {
        Self(error)
    }
}
impl IntoResponse for DashboardError {
    fn into_response(self) -> Response {
        let e = self.0;
        (e.status,Json(json!({"error":{"code":e.code,"message":e.message,"type":e.error_type,"param":e.param}}))).into_response()
    }
}
use serde::Deserialize;
use serde_json::{Value, json};
use std::{convert::Infallible, sync::Arc, time::Duration};

/// Change the TCP bind address.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listen {
    listen: String,
}

/// Ordered selection of configured providers.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveProfile {
    name: String,
    providers: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewRevision {
    revision: Option<String>,
}

pub(super) fn routes() -> Router<Control> {
    let routes = Router::new();
    #[cfg(windows)]
    let routes = routes.route("/service/drain", post(|| async { transition(false) }));
    routes
        .merge(providers::routes())
        .merge(keys::routes())
        .merge(super::history::routes())
        .route("/service", get(service).patch(listen))
        .route("/service/profile", put(select))
        .route("/service/restart", post(restart))
        .route("/service/stream", get(events))
        .route("/profiles", get(profiles).post(create_profile))
        .route(
            "/profiles/{name}",
            put(update_profile).delete(delete_profile),
        )
        .route("/clients", get(client_list).delete(undo_all))
        .route("/clients/{client}", put(connect).delete(undo))
        .route("/clients/{client}/preview", post(preview))
        .route("/clients/{client}/launch", post(launch))
        .route("/settings", get(settings).put(update_settings))
        .method_not_allowed_fallback(not_found)
        .fallback(not_found)
        .layer(axum::middleware::from_fn(json_errors))
}

async fn not_found() -> Response {
    AppError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        "Unknown dashboard endpoint",
    )
    .into_response()
}

// Axum normally answers malformed JSON, paths and query strings with plain text.
async fn json_errors(request: Request, next: axum::middleware::Next) -> Response {
    if request.method() == Method::HEAD {
        return not_found().await;
    }
    let lite = matches!(
        request
            .uri()
            .path()
            .trim_start_matches('/')
            .split('/')
            .next(),
        Some("service" | "clients" | "profiles")
    );
    let response = next.run(request).await;
    if response.status().is_client_error()
        && response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().starts_with(b"text/plain"))
    {
        return AppError::new(
            response.status(),
            if lite { "invalid" } else { "invalid_request" },
            "Invalid dashboard request",
        )
        .into_response();
    }
    response
}

fn api_error(error: Error) -> AppError {
    let (status, code) = match error.code {
        ErrorCode::NotFound => (StatusCode::NOT_FOUND, "not_found"),
        ErrorCode::AlreadyExists => (StatusCode::CONFLICT, "already_exists"),
        ErrorCode::File => (StatusCode::INTERNAL_SERVER_ERROR, "file"),
        ErrorCode::ConfigConflict => (StatusCode::CONFLICT, "config_conflict"),
        ErrorCode::RoleConflict(blocker, blocked) => {
            return AppError::new(StatusCode::CONFLICT, "role_conflict", error.message)
                .with_param(format!("{blocker},{blocked}"));
        }
        ErrorCode::RoleRuleConflict(role, number) => {
            return AppError::new(StatusCode::CONFLICT, "role_rule_conflict", error.message)
                .with_param(format!("{role},{number}"));
        }
        ErrorCode::ProviderConflict => {
            return AppError::new(StatusCode::CONFLICT, "provider_conflict", error.message)
                .with_param("expected_updated_at");
        }
        ErrorCode::Invalid => (StatusCode::BAD_REQUEST, "invalid"),
    };
    AppError::new(status, code, error.message)
}

fn console_error(error: Error) -> AppError {
    if error.code == ErrorCode::Invalid {
        AppError::new(StatusCode::BAD_REQUEST, "invalid_request", error.message)
    } else {
        api_error(error)
    }
}

async fn service(State(control): State<Control>) -> Json<Service> {
    Json(control.view().service.clone())
}

#[derive(Deserialize)]
struct Revision {
    revision: String,
}
impl Revision {
    fn check(&self, view: &View) -> Result<(), Error> {
        if self.revision == view.service.revision {
            Ok(())
        } else {
            Err(edit::stale())
        }
    }
}

async fn listen(
    State(control): State<Control>,
    Query(revision): Query<Revision>,
    Json(input): Json<Listen>,
) -> DashboardResult<Json<Service>> {
    let view = control
        .save(move |doc, v| {
            revision.check(v)?;
            if input.listen.trim() != v.service.listen {
                edit::set_field(doc.as_table_mut(), "listen", input.listen.trim());
            }
            Ok(())
        })
        .await
        .map_err(api_error)?;
    Ok(Json(view.service.clone()))
}

async fn select(
    State(control): State<Control>,
    Json(input): Json<SelectProfile>,
) -> DashboardResult<Json<Service>> {
    let view = control
        .save(move |doc, v| {
            if let Some(name) = &input.name
                && !v.profiles.iter().any(|p| &p.name == name)
            {
                return Err(edit::error(ErrorCode::NotFound, "Profile not found."));
            }
            edit::activate(doc, input.name.as_deref());
            Ok(())
        })
        .await
        .map_err(api_error)?;
    Ok(Json(view.service.clone()))
}

async fn restart() -> impl IntoResponse {
    transition(true)
}

fn transition(resume: bool) -> impl IntoResponse {
    (
        StatusCode::ACCEPTED,
        Extension(Restart { resume }),
        [(header::CONNECTION, "close")],
        Json(json!({})),
    )
}

async fn events(State(control): State<Control>) -> impl IntoResponse {
    let stream = stream::unfold(
        (control.state, None::<Arc<View>>),
        |(mut receiver, old)| async move {
            if old.is_some() {
                receiver.changed().await.ok()?;
            }
            let view = receiver.borrow_and_update().clone();
            let mut events = Vec::with_capacity(2);
            if old.as_ref().is_none_or(|p| p.service != view.service) {
                events.push(Ok::<_, Infallible>(
                    Event::default()
                        .event("service")
                        .json_data(&view.service)
                        .unwrap(),
                ));
            }
            if old.as_ref().is_none_or(|p| p.profiles != view.profiles) {
                events.push(Ok(Event::default()
                    .event("profiles")
                    .json_data(&view.profiles)
                    .unwrap()));
            }
            Some((stream::iter(events), (receiver, Some(view))))
        },
    )
    .flatten();
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(12)))
}

async fn profiles(State(control): State<Control>) -> Json<Vec<Profile>> {
    Json(control.view().profiles.clone())
}

async fn create_profile(
    State(c): State<Control>,
    Query(r): Query<Revision>,
    Json(input): Json<SaveProfile>,
) -> DashboardResult<Json<Profile>> {
    save_profile(c, r, None, input).await
}

async fn update_profile(
    State(c): State<Control>,
    Path(name): Path<String>,
    Query(r): Query<Revision>,
    Json(input): Json<SaveProfile>,
) -> DashboardResult<Json<Profile>> {
    save_profile(c, r, Some(name), input).await
}

async fn save_profile(
    control: Control,
    revision: Revision,
    previous: Option<String>,
    input: SaveProfile,
) -> DashboardResult<Json<Profile>> {
    let name = input.name.clone();
    let view = control
        .save(move |doc, v| {
            revision.check(v)?;
            edit::save_profile(doc, previous.as_deref(), &input.name, &input.providers)
        })
        .await
        .map_err(api_error)?;
    Ok(Json(
        view.profiles
            .iter()
            .find(|p| p.name == name)
            .unwrap()
            .clone(),
    ))
}

async fn delete_profile(
    State(control): State<Control>,
    Path(name): Path<String>,
    Query(revision): Query<Revision>,
) -> DashboardResult<Json<Value>> {
    control
        .save(move |doc, v| {
            revision.check(v)?;
            edit::remove_profile(doc, &name)
        })
        .await
        .map_err(api_error)?;
    Ok(Json(json!({})))
}

async fn client_list(State(control): State<Control>) -> DashboardResult<Json<Vec<ClientState>>> {
    let view = control.view();
    blocking(move || clients::states(&view))
        .await
        .map(Json)
        .map_err(|e| api_error(e).into())
}

async fn connect(
    State(control): State<Control>,
    Path(client): Path<ClientKind>,
    Query(rev): Query<PreviewRevision>,
    Json(input): Json<ClientSettings>,
) -> DashboardResult<Json<Value>> {
    control
        .client(move |view| {
            clients::change(view, client, clients::Action::Set(input, rev.revision))
        })
        .await
        .map(Json)
        .map_err(|e| api_error(e).into())
}

async fn preview(
    State(control): State<Control>,
    Path(client): Path<ClientKind>,
    Json(input): Json<ClientSettings>,
) -> DashboardResult<Json<Value>> {
    let view = control.view();
    blocking(move || clients::change(&view, client, clients::Action::Preview(input)))
        .await
        .map(Json)
        .map_err(|e| api_error(e).into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LaunchTarget {
    app: Option<monoize_control::ClientAppKind>,
}

async fn launch(
    State(control): State<Control>,
    Path(client): Path<ClientKind>,
    Query(target): Query<LaunchTarget>,
) -> DashboardResult<Json<Value>> {
    use monoize_control::ClientAppKind;
    let action = match target.app {
        None | Some(ClientAppKind::Cli) => clients::Action::Launch,
        Some(kind) => clients::Action::App(kind),
    };
    control
        .client(move |view| clients::change(view, client, action))
        .await
        .map(Json)
        .map_err(|e| api_error(e).into())
}

async fn undo_all(State(control): State<Control>) -> DashboardResult<Json<Value>> {
    control
        .client(|_| Ok(json!(clients::undo(None)?)))
        .await
        .map(Json)
        .map_err(|e| api_error(e).into())
}

async fn undo(
    State(control): State<Control>,
    Path(client): Path<ClientKind>,
) -> DashboardResult<Json<Value>> {
    control
        .client(move |_| Ok(json!(clients::undo(Some(client))?)))
        .await
        .map(Json)
        .map_err(|e| api_error(e).into())
}

async fn settings(State(control): State<Control>) -> Response {
    Json(&control.view().settings).into_response()
}
async fn update_settings(
    State(control): State<Control>,
    Json(input): Json<edit::SettingsPatch>,
) -> DashboardResult<Response> {
    let view = control
        .save(move |doc, v| input.apply(doc, v))
        .await
        .map_err(console_error)?;
    Ok(Json(&view.settings).into_response())
}
