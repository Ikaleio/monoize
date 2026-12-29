//! What HTTP tells in front of an answer or in its place, for a request on the socket.

use crate::error::ForwardedHeaders;
use axum::http::{Response, StatusCode};
use bytes::Bytes;
use serde::{Deserialize, Serialize};

/// An HTTP response. Only an error has a body here, because an answer follows in batches.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Reply {
    status: u16,
    /// Names and values. A name can come twice.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    headers: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    body: String,
}

impl Reply {
    pub(crate) fn new(status: StatusCode, headers: &ForwardedHeaders, body: String) -> Self {
        let header = |(name, value): &(axum::http::HeaderName, axum::http::HeaderValue)| {
            Some((name.to_string(), value.to_str().ok()?.to_owned()))
        };
        Self {
            status: status.as_u16(),
            headers: headers.iter().filter_map(header).collect(),
            body,
        }
    }

    pub(crate) fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub(crate) fn to_json(&self) -> Bytes {
        let json = serde_json::to_vec(self).expect("a reply is plain JSON");
        json.into()
    }

    pub(crate) fn into_response(self) -> Option<Response<String>> {
        let response = Response::builder().status(self.status);
        let headers = self.headers.into_iter();
        let response = headers.fold(response, |response, (name, value)| {
            response.header(name, value)
        });
        response.body(self.body).ok()
    }
}
