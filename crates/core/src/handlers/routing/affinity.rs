//! Keeps a conversation on the channel that served it last, where its prompt is cached.

use super::*;
use crate::monoize_routing::{
    AffinityFailbackMode, ChannelAffinityBinding, ChannelAffinityCache, ChannelAffinityKey,
    channel_affinity_max_entries,
};

/// The key of a channel binding, and its hash for the request log.
type AffinityKey = (ChannelAffinityKey, String);

/// The keys of a conversation, the most telling first: the identifier that the client gave it, and
/// how it begins.
fn affinity_keys_for_request(
    urp: &RequestRoutingMeta,
    auth: &crate::auth::AuthResult,
) -> Option<(AffinityKey, Option<AffinityKey>)> {
    let (tenant_prefix, tenant_id) = auth
        .api_key_id
        .as_deref()
        .map(|id| ("api_key:", id))
        .or_else(|| auth.user_id.as_deref().map(|id| ("user:", id)))?;
    let key = |kind: &str, value: &str| {
        let mut hasher = xxhash_rust::xxh3::Xxh3::new();
        hasher.update(b"v1|");
        hasher.update(tenant_prefix.as_bytes());
        hasher.update(tenant_id.as_bytes());
        hasher.update(b"|model:");
        hasher.update(urp.model.as_bytes());
        hasher.update(b"|");
        hasher.update(kind.as_bytes());
        hasher.update(value.as_bytes());
        let key = ChannelAffinityKey(hasher.digest128());
        (key, format!("{:016x}", hasher.digest()))
    };
    let explicit = urp.affinity_explicit.as_deref();
    let opening = urp.affinity_opening.as_deref();
    let mut keys = explicit
        .map(|value| key("explicit:", value))
        .into_iter()
        .chain(opening.map(|value| key("prefix:", value)));
    Some((keys.next()?, keys.next()))
}

/// The channel that `key` is bound to, and its place among `attempts` if it is a candidate. Drops
/// an expired binding.
fn find_binding(
    cache: &mut ChannelAffinityCache,
    key: &ChannelAffinityKey,
    attempts: &[MonoizeAttempt],
    now: i64,
) -> Option<(ChannelAffinityBinding, Option<usize>)> {
    let binding = cache.get(key)?;
    let position = attempts
        .iter()
        .position(|attempt| attempt.is_bound(binding));
    let expired = now >= binding.expires_at
        || position.is_some_and(|pos| {
            let attempt = &attempts[pos];
            let idle_ttl = attempt.affinity_idle_ttl_seconds;
            !attempt.affinity_enabled
                || now >= channel_affinity_expires_at(binding.last_used_at, idle_ttl)
        });
    if expired {
        cache.remove(key);
        return None;
    }
    Some((binding.clone(), position))
}

pub(super) async fn apply_channel_affinity(
    state: &Gateway,
    urp: &RequestRoutingMeta,
    auth: &crate::auth::AuthResult,
    mut attempts: Vec<MonoizeAttempt>,
) -> AppResult<Vec<MonoizeAttempt>> {
    if auth.pinned_channel_id.is_some() || attempts.is_empty() {
        return Ok(attempts);
    }
    let Some(((key, key_hash), opening)) = affinity_keys_for_request(urp, auth) else {
        return Ok(attempts);
    };
    let opening = opening.map(|(key, _)| key);
    let now = now_ts();
    let binding = {
        let mut guard = state.lock_affinity();
        if !attempts
            .first()
            .is_some_and(|attempt| attempt.affinity_current(state))
        {
            return Ok(attempts);
        }
        find_binding(&mut guard, &key, &attempts, now).or_else(|| {
            // A branch can get an identifier of its own. The upstream still knows its beginning.
            find_binding(&mut guard, &opening?, &attempts, now)
                .filter(|(_, position)| position.is_some())
        })
    };
    let had_binding = binding.is_some();

    let mut bound_target = None;
    if let Some((binding, position)) = binding {
        let target = format!("{}/{}", binding.provider_id, binding.channel_id);
        if let Some(pos) = position {
            let bound_attempt = &attempts[pos];
            let failback_delay =
                i64::try_from(bound_attempt.affinity_failback_delay_seconds).unwrap_or(i64::MAX);
            let failback_due = bound_attempt.affinity_failback_mode
                == AffinityFailbackMode::PreferHigherPriority
                && now.saturating_sub(binding.bound_at) >= failback_delay
                && attempts[..pos]
                    .iter()
                    .any(|attempt| attempt.provider_id.as_str() != binding.provider_id.as_ref());
            if !failback_due {
                attempts[..=pos].rotate_right(1);
                attempts[0].affinity_hit = Some(true);
            }
        }
        bound_target = Some(target);
    }

    let affinity_should_run =
        had_binding || attempts.iter().any(|attempt| attempt.affinity_enabled);
    if !affinity_should_run {
        return Ok(attempts);
    }
    for attempt in &mut attempts {
        attempt.affinity_key = Some(key);
        attempt.affinity_opening_key = opening;
        attempt.affinity_key_hash = Some(key_hash.clone());
        attempt.affinity_hit.get_or_insert(false);
        attempt.affinity_target = bound_target
            .clone()
            .or_else(|| Some(format!("{}/{}", attempt.provider_id, attempt.channel_id)));
    }

    Ok(attempts)
}

fn channel_affinity_expires_at(now: i64, idle_ttl_seconds: u64) -> i64 {
    let idle_ttl_seconds = i64::try_from(idle_ttl_seconds).unwrap_or(i64::MAX);
    now.saturating_add(idle_ttl_seconds.max(1))
}

impl MonoizeAttempt {
    fn affinity_current(&self, state: &Gateway) -> bool {
        state.affinity_generation.load(Ordering::Acquire)
            == self.snapshot.config.affinity_generation
            && state.routing_config_revision.load(Ordering::Acquire) == self.routing_config_revision
    }

    fn affinity_keys(&self) -> impl Iterator<Item = ChannelAffinityKey> {
        self.affinity_key
            .into_iter()
            .chain(self.affinity_opening_key)
    }

    fn is_bound(&self, binding: &ChannelAffinityBinding) -> bool {
        *self.provider_id == *binding.provider_id && *self.channel_id == *binding.channel_id
    }

    fn bind(&self, cache: &mut ChannelAffinityCache, key: ChannelAffinityKey) {
        let now = now_ts();
        let expires_at = channel_affinity_expires_at(now, self.affinity_idle_ttl_seconds);
        if let Some(existing) = cache.get_mut(&key)
            && self.is_bound(existing)
        {
            if self.affinity_hit != Some(true) {
                existing.bound_at = now;
            }
            existing.last_used_at = now;
            existing.expires_at = expires_at;
            return;
        }
        if !cache.contains_key(&key) && cache.len() >= channel_affinity_max_entries() {
            return;
        }
        let provider_id = cache.intern_id(&self.provider_id);
        let channel_id = cache.intern_id(&self.channel_id);
        cache.insert(
            key,
            ChannelAffinityBinding {
                provider_id,
                channel_id,
                bound_at: now,
                last_used_at: now,
                expires_at,
            },
        );
    }
}

/// Binds a conversation to the channel that just served it.
pub(in crate::handlers) async fn refresh_channel_affinity(
    state: &Gateway,
    attempt: &MonoizeAttempt,
) {
    if attempt.affinity_key.is_none() {
        return;
    }
    let mut guard = state.lock_affinity();
    if !attempt.affinity_current(state) {
        return;
    }
    for key in attempt.affinity_keys() {
        if attempt.affinity_enabled {
            attempt.bind(&mut guard, key);
        } else {
            guard.remove(&key);
        }
    }
}

pub(super) async fn clear_channel_affinity(state: &Gateway, attempt: &MonoizeAttempt) {
    let mut guard = state.lock_affinity();
    if !attempt.affinity_current(state) {
        return;
    }
    if let Some(key) = &attempt.affinity_key {
        guard.remove(key);
    }
    // Another conversation with the same beginning may do well on another channel.
    if let Some(key) = &attempt.affinity_opening_key
        && guard
            .get(key)
            .is_some_and(|binding| attempt.is_bound(binding))
    {
        guard.remove(key);
    }
}
