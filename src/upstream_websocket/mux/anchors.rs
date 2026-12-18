use super::super::*;
use history::{Digest, ProjectedBase};
use pool::Anchor;
use tokio::time::Instant;

const MAX_HUB_ANCHORS: usize = 4096;
const MAX_IDENTITY_ANCHORS: usize = 64;

/// Single authority over the three continuation-anchor indices on a `Hub`
/// (`by_key`, `by_identity`, `order`) so they can never drift out of sync.
#[derive(Default)]
pub(super) struct AnchorIndex {
    by_key: HashMap<(Digest, String), Arc<Anchor>>,
    by_identity: HashMap<Digest, VecDeque<String>>,
    order: VecDeque<(Digest, String, Instant)>,
}

impl AnchorIndex {
    pub(super) fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    pub(super) fn contains_identity(&self, identity: &Digest) -> bool {
        self.by_identity.contains_key(identity)
    }

    pub(super) fn clear(&mut self) {
        self.by_key.clear();
        self.by_identity.clear();
        self.order.clear();
    }

    pub(super) fn prune(&mut self, now: Instant) {
        let ttl = Duration::from_secs(
            crate::runtime_settings::current().responses_pool_session_ttl_secs as u64,
        );
        while let Some((_, _, inserted)) = self.order.front() {
            if now.saturating_duration_since(*inserted) < ttl
                && self.by_key.len() <= MAX_HUB_ANCHORS
            {
                break;
            }
            if let Some((identity, public, _)) = self.order.pop_front() {
                self.remove(identity, &public);
            }
        }
    }

    pub(super) fn remove(&mut self, identity: Digest, public: &str) {
        if self.by_key.remove(&(identity, public.to_owned())).is_some()
            && let Some(list) = self.by_identity.get_mut(&identity)
        {
            list.retain(|p| p != public);
            if list.is_empty() {
                self.by_identity.remove(&identity);
            }
        }
    }

    pub(super) fn publish(&mut self, identity: Digest, anchor: Arc<Anchor>) {
        let now = Instant::now();
        self.prune(now);
        let public = anchor.public.clone();
        let key = (identity, public.clone());
        let existed = self.by_key.insert(key, anchor).is_some();
        if !existed {
            let list = self.by_identity.entry(identity).or_default();
            while list.len() >= MAX_IDENTITY_ANCHORS {
                if let Some(oldest) = list.pop_front() {
                    self.by_key.remove(&(identity, oldest));
                }
            }
            list.push_back(public.clone());
            self.order.push_back((identity, public, now));
            while self.by_key.len() > MAX_HUB_ANCHORS {
                if let Some((old_id, old_pub, _)) = self.order.pop_front() {
                    self.remove(old_id, &old_pub);
                } else {
                    break;
                }
            }
        }
    }

    pub(super) fn get_explicit(
        &self,
        identity: Digest,
        public: &str,
        policy: Digest,
    ) -> Option<Arc<Anchor>> {
        self.by_key
            .get(&(identity, public.to_owned()))
            .filter(|a| a.policy == policy)
            .cloned()
    }

    pub(super) fn collect_for_identity(
        &self,
        identity: Digest,
        policy: Digest,
    ) -> Option<Vec<Arc<Anchor>>> {
        let publics = self.by_identity.get(&identity)?;
        Some(
            publics
                .iter()
                .filter_map(|p| self.by_key.get(&(identity, p.clone())))
                .filter(|a| a.policy == policy)
                .cloned()
                .collect(),
        )
    }
}

pub(super) fn match_explicit(
    history: &History,
    anchor: Arc<Anchor>,
) -> Option<(Arc<Anchor>, usize, Option<ProjectedBase>)> {
    let matched = history.explicit(&anchor.tip)?;
    Some((anchor, matched.offset, matched.projected_base))
}

pub(super) fn match_best_tail(
    history: &History,
    candidates: Vec<Arc<Anchor>>,
) -> Option<(Arc<Anchor>, usize, Option<ProjectedBase>)> {
    candidates
        .into_iter()
        .filter_map(|anchor| {
            let len = history.tail(&anchor.tip)?;
            Some((anchor, len, None))
        })
        .max_by_key(|(_, len, _)| *len)
}
