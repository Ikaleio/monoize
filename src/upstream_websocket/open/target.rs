//! The upstream WebSocket endpoint of one Responses attempt and the pool
//! scope (route, identity and policy) its turns share.

use super::super::*;

const DYNAMIC_AFFINITY_HEADERS: [&str; 2] = ["x-session-affinity", "x-opencode-session"];
const PER_REQUEST_HEADERS: [&str; 1] = ["x-client-request-id"];

#[derive(Clone)]
pub(crate) struct UpstreamWsTarget {
    pub(crate) pool: Arc<WsPool>,
    pub(crate) options: ResponsesOptions,
    pub(crate) identity: Option<history::Digest>,
    pub(crate) policy: history::Digest,
    pub(crate) provider_id: String,
    pub(crate) base_url: String,
    pub(crate) static_base_url: String,
    pub(crate) static_headers: Vec<(String, String)>,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) proxy: Option<String>,
    pub(crate) timeout_ms: u64,
    pub(crate) channel_id: String,
    pub(crate) upstream_model: String,
}

impl UpstreamWsTarget {
    pub(in crate::upstream_websocket) fn warm_floor(&self) -> usize {
        if self.options.dialect == ResponsesDialect::Standard
            && self.options.transport != ResponsesTransport::Http
        {
            usize::from(self.options.min_warm_connections.min(256))
        } else {
            0
        }
    }

    pub(in crate::upstream_websocket) fn has_dynamic_affinity(&self) -> bool {
        self.headers.iter().any(|(name, _)| {
            DYNAMIC_AFFINITY_HEADERS
                .iter()
                .any(|h| name.eq_ignore_ascii_case(h))
        })
    }

    fn advisory_header(&self, name: &str) -> bool {
        [
            "session-id",
            "thread-id",
            "x-session-affinity",
            "x-opencode-session",
            "x-codex-turn-metadata",
        ]
        .iter()
        .any(|h| name.eq_ignore_ascii_case(h))
            && !self
                .static_headers
                .iter()
                .any(|(h, _)| name.eq_ignore_ascii_case(h))
    }

    fn route_digest(
        &self,
        base_url: &str,
        raw_headers: &[(String, String)],
        parent: bool,
    ) -> history::Digest {
        // Channel-level physical transport identity ONLY:
        // excludes `upstream_model`, `policy`, continuation/fork/warm options,
        // per-request IDs, and global `generation` so compatible requests share
        // the physical WS pool while distinct handshake headers stay isolated.
        let mut headers = std::collections::BTreeMap::new();
        for (name, value) in raw_headers {
            if PER_REQUEST_HEADERS
                .iter()
                .any(|h| name.eq_ignore_ascii_case(h))
                || (parent && self.advisory_header(name))
            {
                continue;
            }
            headers.insert(name.to_ascii_lowercase(), value.as_str());
        }
        history::digest(&(
            &self.provider_id,
            &self.channel_id,
            base_url,
            headers,
            &self.proxy,
            self.options.dialect,
            self.options.transport,
            self.options.multiplex,
            self.options.max_named_streams,
            self.options.max_active_streams,
            self.timeout_ms,
            crate::runtime_settings::current().responses_ws_message_max_bytes,
        ))
    }

    pub(in crate::upstream_websocket) fn route(&self) -> history::Digest {
        self.route_digest(&self.base_url, &self.headers, false)
    }

    /// Only a verified continuation may cross rotating session headers.
    /// Cold traffic still requires the exact physical handshake route.
    pub(in crate::upstream_websocket) fn parent_route(
        &self,
        route: history::Digest,
    ) -> history::Digest {
        if self.options.auto_prefix && self.headers.iter().any(|(h, _)| self.advisory_header(h)) {
            self.route_digest(&self.base_url, &self.headers, true)
        } else {
            route
        }
    }

    pub(in crate::upstream_websocket) fn static_route(&self) -> history::Digest {
        let mut headers = std::collections::BTreeMap::new();
        for (name, value) in &self.static_headers {
            if DYNAMIC_AFFINITY_HEADERS
                .iter()
                .chain(PER_REQUEST_HEADERS.iter())
                .any(|h| name.eq_ignore_ascii_case(h))
            {
                continue;
            }
            headers.insert(name.to_ascii_lowercase(), value.as_str());
        }
        history::digest(&(
            &self.provider_id,
            &self.channel_id,
            &self.static_base_url,
            headers,
            &self.proxy,
            self.options.dialect,
            self.options.transport,
            self.options.multiplex,
            self.options.max_named_streams,
            self.options.max_active_streams,
            self.timeout_ms,
            crate::runtime_settings::current().responses_ws_message_max_bytes,
        ))
    }

    pub(super) fn scope(
        &self,
        auth: &crate::auth::AuthResult,
        turn: &ResponsesWsTurn,
    ) -> pool::Scope {
        let generation = self.pool.generation();
        let route = self.route();
        let static_route = self.static_route();
        let has_dynamic_affinity = self.has_dynamic_affinity();
        let owner = if turn.detached || self.options.fork == Some(true) {
            policy_digest(&(principal(auth), &auth.transforms))
        } else {
            policy_digest(&(
                principal(auth),
                &auth.transforms,
                "ws",
                turn.connection_id,
                turn.body_session,
            ))
        };
        let hint = self.identity.or_else(|| {
            (!turn.detached)
                .then(|| history::digest(&("ws", turn.connection_id, turn.body_session)))
        });
        pool::Scope {
            route,
            parent_route: self.parent_route(route),
            static_route,
            has_dynamic_affinity,
            identity: Some(owner),
            hint,
            generation,
            policy: self.policy,
        }
    }
}
