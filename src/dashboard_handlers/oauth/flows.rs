use super::*;
use openidconnect::CsrfToken;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const LIFETIME: Duration = Duration::from_secs(600);
const CAPACITY: usize = 4096;
const COOKIE: &str = "monoize_oauth";

pub(super) fn random() -> String {
    CsrfToken::new_random().secret().to_owned()
}

#[derive(Deserialize, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Action {
    Login,
    Link,
    Verify,
}

#[derive(Clone)]
pub(super) struct Binding {
    pub uid: String,
    session: [u8; 32],
}

impl Binding {
    pub fn new(headers: &HeaderMap, uid: String) -> Result<Self, Failure> {
        let token = extract_session_token(headers).ok_or(Failure::Expired)?;
        Ok(Self {
            uid,
            session: Sha256::digest(token).into(),
        })
    }

    pub fn matches(&self, headers: &HeaderMap, uid: &str) -> bool {
        uid == self.uid
            && extract_session_token(headers).is_some_and(|s| Sha256::digest(s)[..] == self.session)
    }
}

pub(super) struct Started {
    pub provider: Provider,
    pub action: Action,
    pub binding: Option<Binding>,
    pub csrf: String,
    pub authorization: providers::Authorization,
    pub stamp: [u8; 32],
    pub invite: String,
}

#[derive(Clone)]
pub(super) struct Proof {
    pub identity: Identity,
    pub action: Action,
    pub binding: Option<Binding>,
    pub stamp: [u8; 32],
    pub owner: Option<String>,
    pub invite: String,
}

enum Step {
    Start(Box<Started>),
    Ready(Box<Proof>),
}

/// Only the primary serves dashboard callbacks. Bound outstanding requests like passkey ceremonies.
#[derive(Default)]
pub(crate) struct Flows(Mutex<HashMap<String, (Instant, Step)>>);

fn key(headers: &HeaderMap) -> Result<&str, Failure> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find_map(|(k, v)| (k == COOKIE).then_some(v))
        .ok_or(Failure::Expired)
}

impl Flows {
    fn put(&self, step: Step, origin: &str, same_site: &str) -> Result<String, Failure> {
        let token = random();
        let mut entries = self.0.lock().map_err(|_| Failure::Expired)?;
        entries.retain(|_, (created, _)| created.elapsed() < LIFETIME);
        if entries.len() >= CAPACITY {
            return Err(Failure::Expired);
        }
        entries.insert(token.clone(), (Instant::now(), step));
        let secure = if origin.starts_with("https://") {
            "; Secure"
        } else {
            ""
        };
        Ok(format!(
            "{COOKIE}={token}; Path=/api/dashboard/auth; HttpOnly; SameSite={same_site}{secure}; Max-Age={}",
            LIFETIME.as_secs()
        ))
    }

    pub(super) fn start(&self, flow: Started, origin: &str) -> Result<String, Failure> {
        // Only the short-lived challenge cookie is needed on the cross-site GET.
        self.put(Step::Start(Box::new(flow)), origin, "Lax")
    }

    pub(super) fn take(
        &self,
        headers: &HeaderMap,
        id: Provider,
        state: Option<&str>,
    ) -> Result<Started, Failure> {
        let key = key(headers)?;
        let mut entries = self.0.lock().map_err(|_| Failure::Expired)?;
        let Some((created, Step::Start(flow))) = entries.get(key) else {
            return Err(Failure::Expired);
        };
        if created.elapsed() >= LIFETIME || flow.provider != id || state != Some(flow.csrf.as_str())
        {
            return Err(Failure::Expired);
        }
        match entries.remove(key) {
            Some((_, Step::Start(flow))) => Ok(*flow),
            _ => Err(Failure::Expired),
        }
    }

    pub(super) fn save(&self, proof: Proof, origin: &str) -> Result<String, Failure> {
        self.put(Step::Ready(Box::new(proof)), origin, "Strict")
    }

    pub(super) async fn proof(state: &AppState, headers: &HeaderMap) -> Result<Proof, Failure> {
        let proof = {
            let entries = state.oauth_flows.0.lock().map_err(|_| Failure::Expired)?;
            match entries.get(key(headers)?) {
                Some((at, Step::Ready(proof))) if at.elapsed() < LIFETIME => proof.as_ref().clone(),
                _ => return Err(Failure::Expired),
            }
        };
        let config = Config::load(state, proof.identity.provider).await?;
        if config.stamp != proof.stamp {
            return Err(Failure::Expired);
        }
        Ok(proof)
    }

    pub(super) fn remove(&self, headers: &HeaderMap) -> Result<(), Failure> {
        self.0
            .lock()
            .map_err(|_| Failure::Expired)?
            .remove(key(headers)?)
            .ok_or(Failure::Expired)?;
        Ok(())
    }
}
