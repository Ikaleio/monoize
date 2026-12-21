//! HTTP continuation from responses the upstream stored with `store: true`.
//!
//! The upstream keeps a stored response for the Channel's retention period
//! and accepts it as `previous_response_id` on any connection of its account.
//! A request that resends the complete history of such a response sends only
//! the input after it. A rejected parent costs one complete resend in the
//! same attempt.

use super::history::{History, Tip};
use super::pool::Anchor;
use super::report::{DispatchTransport, UpstreamDispatch};
use crate::keyed_hash::Digest;
use crate::monoize_routing::{ResponsesDialect, ResponsesOptions};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Parents kept per scope. Agent loops continue from recent responses.
const SCOPE_ENTRIES: usize = 64;
/// Parents kept in total, which bounds the map overhead beside the budget.
const MAX_ENTRIES: usize = 65_536;
/// Evictions one insert may make when the shared index budget is full.
const INSERT_EVICTIONS: usize = 8;

static INDEX: LazyLock<Mutex<Index>> = LazyLock::new(Mutex::default);

/// The upstream account and the client that may continue a stored response.
pub(crate) struct StoredScope<'a> {
    pub(crate) auth: &'a crate::auth::AuthResult,
    /// Session preference within the authenticated account and policy.
    pub(crate) transport: Option<Digest>,
    pub(crate) policy: Digest,
    pub(crate) channel_id: &'a str,
    pub(crate) base_url: &'a str,
    pub(crate) api_key: &'a str,
}

impl StoredScope<'_> {
    fn key(&self) -> Digest {
        super::policy_digest(&(
            super::principal(self.auth),
            &self.auth.transforms,
            self.policy,
            self.channel_id,
            self.base_url,
            self.api_key,
        ))
    }
}

/// A request on a Channel with stored continuation, measured before dispatch.
pub(crate) struct StoredTurn {
    key: Digest,
    hint: Option<Digest>,
    history: History,
    ttl: Duration,
}

/// The stored parent that a request continues from.
pub(crate) struct StoredParent {
    key: Digest,
    id: String,
    reused: usize,
    /// The complete request, resent when the upstream no longer holds the parent.
    full: Value,
}

impl StoredTurn {
    /// `None` unless the Channel enables stored continuation and the
    /// upstream stores the response of `body`.
    pub(crate) fn measure(
        body: &Value,
        options: ResponsesOptions,
        scope: StoredScope<'_>,
        metadata: Option<Digest>,
        cached_prefix: Option<&super::CachedInputPrefix>,
    ) -> Option<Self> {
        if !options.store_continuation
            || options.dialect != ResponsesDialect::Standard
            || body.get("store") != Some(&Value::Bool(true))
        {
            return None;
        }
        let history =
            History::measure_with_cached_prefix(body, options.dialect, metadata, cached_prefix).1?;
        Some(Self {
            key: scope.key(),
            hint: scope.transport,
            history,
            ttl: options.store_ttl(),
        })
    }

    /// Rewrites `body` to send only the input after the best stored
    /// parent. The returned parent keeps the complete request.
    pub(crate) fn continue_from_parent(&self, body: &mut Value) -> Option<StoredParent> {
        let (id, reused) = INDEX
            .lock()
            .ok()?
            .find(self.key, self.hint, &self.history)?;
        let object = body.as_object()?;
        let input = object.get("input")?.as_array()?;
        let mut delta = Map::with_capacity(object.len() + 1);
        for (key, value) in object {
            let value = if key == "input" {
                Value::Array(input[reused..].to_vec())
            } else {
                value.clone()
            };
            delta.insert(key.clone(), value);
        }
        delta.insert("previous_response_id".into(), Value::String(id.clone()));
        let full = std::mem::replace(body, Value::Object(delta));
        Some(StoredParent {
            key: self.key,
            id,
            reused,
            full,
        })
    }

    /// Indexes a completed response that the upstream stored. `output` holds
    /// the decoded output before response transforms. A later request that
    /// replays a rewritten output does not match it.
    pub(crate) fn record(self, response_id: &str, output: &[crate::urp::Node], same_family: bool) {
        if response_id.is_empty() {
            return;
        }
        let mut items =
            crate::urp::encode::openai_responses::encode_history_items(output, same_family);
        let Some(tip) = self.history.basis.completed(&mut items, true, None) else {
            return;
        };
        let expires = Instant::now() + self.ttl;
        if let Ok(mut index) = INDEX.lock() {
            index.insert(self.key, self.hint, response_id, tip, expires);
        }
    }
}

impl StoredParent {
    pub(crate) fn dispatch(&self) -> UpstreamDispatch {
        UpstreamDispatch::new(DispatchTransport::Http, Some(self.reused))
    }

    /// The upstream no longer holds the parent: forgets it and returns the
    /// complete request.
    pub(crate) fn rejected(self) -> Value {
        if let Ok(mut index) = INDEX.lock() {
            index.forget(self.key, &self.id);
        }
        self.full
    }
}

/// Whether an upstream error code says that the parent response is gone.
pub(crate) fn rejects_parent(code: Option<&str>) -> bool {
    code == Some("previous_response_not_found")
}

struct Entry {
    anchor: Arc<Anchor>,
    hint: Option<Digest>,
    expires: Instant,
    used: u64,
}

#[derive(Default)]
struct Index {
    scopes: HashMap<Digest, Vec<Entry>>,
    /// Every entry by its last use, oldest first.
    order: BTreeMap<u64, Digest>,
    clock: u64,
}

impl Index {
    fn find(
        &mut self,
        scope: Digest,
        hint: Option<Digest>,
        history: &History,
    ) -> Option<(String, usize)> {
        let Self {
            scopes,
            order,
            clock,
        } = self;
        let entries = scopes.get_mut(&scope)?;
        let now = Instant::now();
        entries.retain(|entry| {
            let live = entry.expires > now;
            if !live {
                order.remove(&entry.used);
            }
            live
        });
        let found = entries
            .iter_mut()
            .filter_map(|entry| Some((history.stored(&entry.anchor.tip)?, entry)))
            .max_by_key(|(offset, entry)| {
                (*offset, hint.is_some() && entry.hint == hint, entry.used)
            })
            .map(|(offset, entry)| {
                order.remove(&entry.used);
                *clock += 1;
                entry.used = *clock;
                order.insert(*clock, scope);
                (entry.anchor.id.clone(), offset)
            });
        if entries.is_empty() {
            scopes.remove(&scope);
        }
        found
    }

    fn insert(
        &mut self,
        scope: Digest,
        hint: Option<Digest>,
        id: &str,
        tip: Tip,
        expires: Instant,
    ) {
        self.forget(scope, id);
        while self.order.len() >= MAX_ENTRIES && self.evict_oldest() {}
        let mut anchor = Anchor::new(id, id, scope, tip.clone());
        for _ in 0..INSERT_EVICTIONS {
            if anchor.is_some() || !self.evict_oldest() {
                break;
            }
            anchor = Anchor::new(id, id, scope, tip.clone());
        }
        let Some(anchor) = anchor else {
            return;
        };
        let Self {
            scopes,
            order,
            clock,
        } = self;
        let entries = scopes.entry(scope).or_default();
        if entries.len() >= SCOPE_ENTRIES
            && let Some(index) = (0..entries.len()).min_by_key(|&index| entries[index].used)
        {
            order.remove(&entries.swap_remove(index).used);
        }
        *clock += 1;
        order.insert(*clock, scope);
        entries.push(Entry {
            anchor,
            hint,
            expires,
            used: *clock,
        });
    }

    fn forget(&mut self, scope: Digest, id: &str) {
        let Some(entries) = self.scopes.get_mut(&scope) else {
            return;
        };
        if let Some(index) = entries.iter().position(|entry| entry.anchor.id == id) {
            self.order.remove(&entries.swap_remove(index).used);
        }
        if entries.is_empty() {
            self.scopes.remove(&scope);
        }
    }

    fn evict_oldest(&mut self) -> bool {
        let Some((used, scope)) = self.order.pop_first() else {
            return false;
        };
        if let Some(entries) = self.scopes.get_mut(&scope) {
            entries.retain(|entry| entry.used != used);
            if entries.is_empty() {
                self.scopes.remove(&scope);
            }
        }
        true
    }
}
