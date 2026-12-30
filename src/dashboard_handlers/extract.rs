use axum::{
    extract::{FromRequest, FromRequestParts, OptionalFromRequest, Request},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use monoize_core::error::{AppError, AppResult};
use serde::{Serialize, de::DeserializeOwned};

pub struct Json<T>(pub T);
pub struct Query<T>(pub T);

fn invalid(message: String) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
}

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Json<T> {
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> AppResult<Self> {
        <axum::Json<T> as FromRequest<S>>::from_request(req, state)
            .await
            .map(|axum::Json(body)| Self(body))
            .map_err(|err| invalid(err.body_text()))
    }
}

impl<T: DeserializeOwned, S: Send + Sync> OptionalFromRequest<S> for Json<T> {
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> AppResult<Option<Self>> {
        <axum::Json<T> as OptionalFromRequest<S>>::from_request(req, state)
            .await
            .map(|value| value.map(|axum::Json(body)| Self(body)))
            .map_err(|err| invalid(err.body_text()))
    }
}

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for Query<T> {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> AppResult<Self> {
        axum::extract::Query::from_request_parts(parts, state)
            .await
            .map(|axum::extract::Query(params)| Self(params))
            .map_err(|err| invalid(err.body_text()))
    }
}
