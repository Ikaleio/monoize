//! The conversations that `previous_response_id` continues.

use super::incoming::{HistoryTurn, Incoming};
use super::*;
use crate::media::{Holder, scope};
use crate::upstream_websocket::{ResponsesWsTurn, ResponsesWsTurnState};
use crate::urp::{
    End, EventKind, FileScope, Head, Request, Response, Role, Status, StreamEvent, Transcript,
};

#[path = "responses_history_store.rs"]
mod store;

pub(crate) use store::ResponseHistoryStore;
use store::{HistoryEntry, PendingInput};

fn invalid(message: &str, param: &str, code: &str) -> AppError {
    let mut error = AppError::new(StatusCode::BAD_REQUEST, code, message);
    error.param = Some(param.to_string());
    error
}

fn http_scope(auth: &crate::auth::AuthResult, headers: &HeaderMap, request: &Request) -> String {
    let session = extract_client_session_id(headers);
    // Explicit HTTP lookup must not bind a per-turn prompt cache key.
    let identity =
        crate::upstream_websocket::session_identity(headers, session.as_deref(), request);
    hex::encode(crate::upstream_websocket::policy_digest(&(
        &auth.tenant_id,
        &auth.user_id,
        &auth.api_key_id,
        auth.internal_source,
        &auth.transforms,
        identity,
    )))
}

/// The codec keeps a member that it cannot read for the provider. The gateway answers these two on
/// its own, so it has to say what is wrong with them.
fn reject_unreadable(request: &Request) -> AppResult<()> {
    let Some(native) = &request.native else {
        return Ok(());
    };
    for (path, _) in native.unknown() {
        let message = match path.as_str() {
            "previous_response_id" => "previous_response_id must be a string",
            "store" => "store must be a boolean",
            _ => continue,
        };
        return Err(invalid(message, &path, "invalid_request"));
    }
    Ok(())
}

/// The provider keeps a conversation in the account of a channel, which many users share. The
/// gateway did not see it start, so it neither knows whose it is nor what it holds.
pub(super) fn refuse_conversation(request: &Request) -> AppResult<()> {
    match request.history.conversation {
        None => Ok(()),
        Some(_) => Err(invalid(
            "stored conversations are not supported; use previous_response_id or send the whole history in input",
            "conversation",
            "unsupported_conversation",
        )),
    }
}

fn prepend_previous_response(
    state: &Gateway,
    request: &mut Request,
    id: &str,
    scope: &str,
) -> AppResult<()> {
    if request.history.conversation.is_some() {
        return Err(invalid(
            "conversation and previous_response_id are mutually exclusive",
            "previous_response_id",
            "invalid_request",
        ));
    }
    let missing = || {
        invalid(
            "the previous response is not available",
            "previous_response_id",
            "previous_response_not_found",
        )
    };
    let parts = {
        let mut cache = state.response_history.lock().unwrap();
        cache.cleanup();
        cache.touch(id, scope)
    }
    .ok_or_else(missing)?;
    let stored = store::load(&parts).ok_or_else(missing)?;
    let input = &mut request.input;
    let new = input.split_off(input.instructions());
    input.append(stored);
    input.append(new);
    Ok(())
}

/// Puts the conversation that the request continues in front of its input, and gives the turn its
/// place in the history.
pub(super) fn prepare(
    state: &Gateway,
    auth: &crate::auth::AuthResult,
    incoming: &mut Incoming,
    ws_turn: Option<&ResponsesWsTurn>,
    headers: &HeaderMap,
) -> AppResult<()> {
    let request = &mut incoming.request;
    reject_unreadable(request)?;
    let store = request.history.store.unwrap_or(true);
    incoming.history = Some(match ws_turn {
        // The connection already put the conversation together, and only it knows the lineage.
        Some(turn) => {
            if turn.principal != crate::upstream_websocket::principal(auth) {
                return Err(invalid(
                    "connection principal changed",
                    "authorization",
                    "invalid_request",
                ));
            }
            scope::restore_scopes(&mut request.input, |id| turn.file_scopes.get(id))?;
            HistoryTurn {
                id: turn.public_response_id.clone(),
                scope: String::new(),
                store,
                previous_id: turn.previous_response_id.clone(),
            }
        }
        None => {
            let scope = http_scope(auth, headers, request);
            let previous_id = request.history.previous_id.take();
            if let Some(id) = &previous_id {
                prepend_previous_response(state, request, id, &scope)?;
            }
            HistoryTurn {
                id: format!("resp_monoize_{}", uuid::Uuid::new_v4().simple()),
                scope,
                store,
                previous_id,
            }
        }
    });
    // An upstream keeps a response only for a client that asked for it.
    request.history.store.get_or_insert(false);
    Ok(())
}

/// Follows the answer of one turn: gives it the id that the client knows, and keeps it for a later
/// `previous_response_id`.
///
/// Local history serves that member whatever the upstream does with `store`. The ids of WebSocket
/// turns belong to their connection and never enter it.
pub(super) struct HistoryContext {
    cache: Arc<std::sync::Mutex<ResponseHistoryStore>>,
    /// The fallback for a response without an id.
    id: String,
    scope: String,
    previous_id: Option<String>,
    /// The conversation until [`Self::store_input`] writes it down.
    asked: Option<Transcript>,
    input: Option<PendingInput>,
    channel: Option<FileScope>,
    ws_turn: Option<Arc<ResponsesWsTurnState>>,
    public_id: Option<String>,
    finished: Option<HistoryEntry>,
}

impl HistoryContext {
    /// Takes the input as it stands, so its files have to be tied to a channel before. `None` for a
    /// request that [`prepare`] did not see.
    pub(super) fn new(
        state: &Gateway,
        incoming: &Incoming,
        ws_turn: Option<&ResponsesWsTurn>,
    ) -> Option<Self> {
        let turn = incoming.history.as_ref()?;
        let input = &incoming.request.input;
        // A client that sends the answers back keeps the conversation itself and does not ask for
        // them by id, unless it wants them stored.
        let replaces = matches!(
            incoming.request.compaction,
            Some(crate::urp::Compact::Now { .. })
        );
        let keeps_itself = !turn.store
            && turn.previous_id.is_none()
            && input.iter().any(|node| node.role == Role::Assistant);
        // The checkpoint itself is the next input, not an addition to the original conversation.
        // This also applies to native streams, whose frames pass through without buffering.
        let asked = if turn.scope.is_empty() || keeps_itself {
            None
        } else if replaces {
            Some(Transcript::default())
        } else {
            Some(Transcript {
                messages: input.messages.clone(),
                nodes: input.nodes[input.instructions()..].to_vec(),
            })
        };
        Some(Self {
            cache: state.response_history.clone(),
            id: turn.id.clone(),
            scope: turn.scope.clone(),
            previous_id: turn.previous_id.clone().filter(|_| !replaces),
            asked,
            input: None,
            channel: None,
            ws_turn: ws_turn.map(|turn| turn.state.clone()),
            public_id: None,
            finished: None,
        })
    }

    /// Writes the conversation down. That takes long, so the first words of the answer go out
    /// before. The whole answer can take an hour, which is too long to hold the texts for.
    pub(super) fn store_input(&mut self) {
        if let Some(asked) = self.asked.take() {
            let candidate = {
                let cache = self.cache.lock().unwrap();
                cache.candidate(&self.scope, self.previous_id.as_deref())
            };
            self.input = PendingInput::new(&asked, candidate);
        }
    }

    /// The channel that answers, which stores the files of the answer.
    pub(super) fn set_channel(&mut self, scope: FileScope) {
        if let Some(turn) = &self.ws_turn {
            turn.set_file_scope(scope.clone());
        }
        self.channel = Some(scope);
    }

    /// Handles a batch of events, as the client is going to get them.
    pub(super) fn events(&mut self, events: &mut [StreamEvent]) {
        let ends = events
            .iter()
            .any(|event| matches!(event.kind, EventKind::Done { .. }));
        if ends {
            self.store_input();
        }
        let keeps = ends && self.owns_files(events);
        for event in events {
            match &mut event.kind {
                EventKind::Start { head } | EventKind::Progress { head } => self.name(head),
                EventKind::Done {
                    messages,
                    output,
                    end,
                } if keeps => {
                    let nodes = output.iter().map(|entry| entry.node.clone());
                    let output = Transcript::new(messages.iter().cloned(), nodes);
                    self.finish(&output, end);
                }
                _ => {}
            }
        }
    }

    /// Handles a complete answer, as the client is going to get it.
    pub(super) fn response(&mut self, response: &mut Response) {
        self.name(&mut response.head);
        self.store_input();
        if self.owns_files(&mut response.output) {
            self.finish(&response.output, &response.end);
        }
    }

    /// Keeps the answer. The caller waits until it was written in the protocol of the client.
    pub(super) fn commit(self) {
        if let Some(entry) = self.finished {
            let id = self.public_id.unwrap_or(self.id);
            self.cache.lock().unwrap().insert(id, entry);
        }
    }

    /// The id is that of the upstream, unless there is none or the connection set another one
    /// before. A WebSocket turn learns the result.
    fn name(&mut self, head: &mut Head) {
        let id = self.public_id.get_or_insert_with(|| {
            let turn = self.ws_turn.as_deref();
            if let Some(id) = turn.and_then(ResponsesWsTurnState::public_response_id) {
                return id;
            }
            let id = match head.id.as_str() {
                "" => self.id.clone(),
                id => id.to_owned(),
            };
            if let Some(turn) = turn {
                turn.set_public_response_id(id.clone());
            }
            id
        });
        head.id.clone_from(id);
    }

    /// Ties the files of the answer to the channel. A later turn could not use one that belongs
    /// elsewhere, so such an answer is not kept.
    fn owns_files(&self, answer: &mut (impl Holder + ?Sized)) -> bool {
        self.input.is_some()
            && self
                .channel
                .as_ref()
                .is_some_and(|channel| scope::stamp_scope(answer, channel))
    }

    fn finish(&mut self, output: &Transcript, end: &End) {
        if !matches!(end.status, Status::Completed | Status::Incomplete) {
            return;
        }
        if let Some(input) = self.input.take() {
            self.finished = input.finish(self.scope.clone(), output);
        }
    }
}

#[cfg(test)]
#[path = "responses_history_tests.rs"]
mod tests;
