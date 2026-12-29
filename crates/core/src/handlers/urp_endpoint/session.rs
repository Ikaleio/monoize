//! Answers that outlive the connection which asked for them.
//!
//! The other Monoize names a session in each handshake, and counts its streams across the
//! connections of a session. When a connection breaks, the requests go on, and the next connection
//! asks for the rest of each answer by the number of its stream. A session therefore has to know
//! three things about a number that it does not find: that the request never arrived, so that it
//! may be sent again, that it cannot tell, or that the session has two connections by mistake.

use super::run::Command;
use super::*;
use crate::keyed_hash::Digest;
use std::sync::{LazyLock, Mutex};
use tokio::sync::Notify;

/// How long an answer waits for its client. The other end gives up earlier.
pub(super) const HOLD_FOR: Duration = Duration::from_secs(60);

static SESSIONS: LazyLock<Mutex<HashMap<Id, Arc<Session>>>> = LazyLock::new(Mutex::default);

/// Nobody can reach the session of another credential.
type Id = (Digest, String);

pub(super) struct Session {
    id: Id,
    runs: Mutex<Runs>,
    /// The number of the current connection.
    epoch: watch::Sender<u64>,
    idle: Notify,
}

struct Runs {
    commands: HashMap<u32, mpsc::UnboundedSender<Command>>,
    /// Nothing is known about streams below this one, unless they run.
    known_from: u32,
}

pub(super) enum Started {
    Yes,
    /// A newer connection may already have said that the request never arrived.
    Stale,
    /// It runs already.
    Twice,
    /// Nothing is known about its number any more, so it may have run.
    Lost,
}

pub(super) enum Found {
    Running,
    /// It did not run, and cannot start any more.
    Absent,
    Lost,
}

impl Session {
    /// `name` is the id of the session and the number of its next stream. The connection before
    /// this one ends.
    pub(super) fn enter(identity: Digest, name: &str) -> AppResult<(Arc<Self>, u64)> {
        let parsed = name
            .rsplit_once('-')
            .filter(|(id, _)| (16..=64).contains(&id.len()))
            .and_then(|(id, next)| Some((id, next.parse().ok()?)));
        let (id, next) = parsed.ok_or_else(|| {
            let message = "malformed URP session";
            AppError::new(StatusCode::BAD_REQUEST, "invalid_session", message)
        })?;
        let id = (identity, id.to_owned());
        let mut sessions = SESSIONS.lock().unwrap();
        let session = sessions.entry(id.clone()).or_insert_with(|| {
            Arc::new(Self {
                id,
                runs: Mutex::new(Runs {
                    commands: HashMap::new(),
                    known_from: next,
                }),
                epoch: watch::Sender::new(0),
                idle: Notify::new(),
            })
        });
        // Under the lock, so that no request of the old connection starts after this.
        let _runs = session.runs.lock().unwrap();
        session.epoch.send_modify(|epoch| *epoch += 1);
        Ok((session.clone(), *session.epoch.borrow()))
    }

    /// Resolves when a newer connection took over.
    pub(super) async fn replaced(&self, epoch: u64) {
        let mut current = self.epoch.subscribe();
        let _ = current.wait_for(|current| *current != epoch).await;
    }

    /// Forgets the session unless its next connection comes in time.
    pub(super) fn leave(self: Arc<Self>, epoch: u64) {
        tokio::spawn(async move {
            tokio::time::sleep(HOLD_FOR).await;
            let mut sessions = SESSIONS.lock().unwrap();
            if *self.epoch.borrow() == epoch {
                sessions.remove(&self.id);
            }
        });
    }

    pub(super) fn start(
        &self,
        epoch: u64,
        stream: u32,
        commands: mpsc::UnboundedSender<Command>,
    ) -> Started {
        let mut runs = self.runs.lock().unwrap();
        if *self.epoch.borrow() != epoch {
            return Started::Stale;
        }
        if runs.commands.contains_key(&stream) {
            return Started::Twice;
        }
        if stream < runs.known_from {
            return Started::Lost;
        }
        runs.commands.insert(stream, commands);
        Started::Yes
    }

    pub(super) fn resume(&self, stream: u32, count: u32, outbox: &Outbox) -> Found {
        let runs = self.runs.lock().unwrap();
        let command = Command::Resume {
            count,
            outbox: outbox.clone(),
        };
        match runs.commands.get(&stream) {
            Some(commands) if commands.send(command).is_ok() => Found::Running,
            None if stream >= runs.known_from => Found::Absent,
            _ => Found::Lost,
        }
    }

    pub(super) fn confirm(&self, stream: u32, count: u32) {
        if let Some(commands) = self.runs.lock().unwrap().commands.get(&stream) {
            let _ = commands.send(Command::Confirm(count));
        }
    }

    pub(super) fn finish(&self, stream: u32) {
        if let Some(commands) = self.runs.lock().unwrap().commands.get(&stream) {
            let _ = commands.send(Command::Finish);
        }
    }

    pub(super) fn cancel(&self, stream: u32) {
        if let Some(commands) = self.runs.lock().unwrap().commands.get(&stream) {
            let _ = commands.send(Command::Cancel);
        }
    }

    /// `is_settled` says that the client has everything or wants nothing, so it never asks again.
    pub(super) fn forget(&self, stream: u32, is_settled: bool) {
        let mut runs = self.runs.lock().unwrap();
        runs.commands.remove(&stream);
        if !is_settled {
            runs.known_from = runs.known_from.max(stream.saturating_add(1));
        }
        if runs.commands.is_empty() {
            self.idle.notify_one();
        }
    }

    pub(super) fn is_idle(&self) -> bool {
        self.runs.lock().unwrap().commands.is_empty()
    }

    pub(super) async fn became_idle(&self) {
        self.idle.notified().await;
    }
}
