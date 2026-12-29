//! Rules that an operator writes in JavaScript.
//!
//! ```js
//! transform({
//!   request(req) { req.set("temperature", 0.2) },
//!   node(node) { if (node.type === "reasoning") return DROP },
//!   text(chunk) { return chunk.toUpperCase() },
//!   replace: { "colour": "color", "sk-": { with: "sk-***" } },
//! })
//! ```
//!
//! `node`, `text`, `whole` and `replace` are the hooks of an [`OutputRule`], so a script never sees
//! whether the client asked for a stream.

mod host;
mod replace;
mod session;
mod subject;

use crate::custom_transforms::SandboxLimits;
use monoize_core::payload;
use monoize_core::transforms::output::{Opening, OutputRule, Surface, Verdict, Words, rewrite};
use monoize_core::transforms::{Context, Outcome, Rule, ToolRenames};
use monoize_core::transforms::{Phase, TransformError};
use monoize_core::urp::{Node, Request};
use replace::{Place, Replacer};
use serde::Deserialize;
use serde_json::{Value, json};
use session::{Host, Session};
use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use subject::{Subject, opening_facts};

#[derive(Clone)]
pub struct Script {
    pub id: Arc<str>,
    pub source: Arc<str>,
    pub config: Value,
}

/// What a script says about itself.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Description {
    hooks: Vec<String>,
    replace: Vec<replace::Rule>,
    pub config_schema: Option<Value>,
}

impl Description {
    fn has(&self, hook: &str) -> bool {
        self.hooks.iter().any(|known| known == hook)
    }

    /// Whether the script has a part in this phase.
    pub fn covers(&self, phase: Phase) -> bool {
        match phase {
            Phase::Request => self.has("request"),
            Phase::Response => ["node", "text", "whole", "replace"]
                .iter()
                .any(|hook| self.has(hook)),
        }
    }
}

/// Runs the top level of a script before it is saved, without any of its hooks.
pub fn check(source: &str, limits: SandboxLimits) -> Result<Description, String> {
    let host = Host {
        script_id: "check".to_owned(),
        http: None,
    };
    describe(&Session::open(source, host, limits)?)
}

fn describe(session: &Session) -> Result<Description, String> {
    let text: String = session.call("describe", (), None)?;
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

impl Script {
    fn open(&self, context: &Context) -> Result<Session, String> {
        let host = Host {
            script_id: self.id.to_string(),
            http: context.http.clone(),
        };
        let session = Session::open(&self.source, host, SandboxLimits::current())?;
        let upstream = context.target.provider_type;
        let facts = json!({"config": self.config, "upstream": upstream}).to_string();
        session.call::<_, ()>("begin", facts, None)?;
        Ok(session)
    }

    fn failed(&self, error: String) -> TransformError {
        TransformError::Apply(format!("custom transform '{}': {error}", self.id))
    }
}

impl Rule for Script {
    fn request(
        &self,
        request: &mut Request,
        context: &Context,
        renames: &mut ToolRenames,
    ) -> Outcome<()> {
        let session = self.open(context).map_err(|error| self.failed(error))?;
        let subject = Subject::of_request(std::mem::take(request), std::mem::take(renames));
        let (subject, result) =
            session.with_subject(subject, |session| session.call("request", (), None));
        let (changed, updated) = subject.into_parts();
        *request = changed;
        *renames = updated;
        result.map_err(|error| self.failed(error))
    }

    fn output(&self, context: &Context) -> Option<Box<dyn OutputRule>> {
        Some(Box::new(ScriptOutput {
            script: self.clone(),
            context: context.clone(),
            running: None,
            places: HashMap::new(),
        }))
    }

    fn is_slow(&self) -> bool {
        true
    }
}

struct ScriptOutput {
    script: Script,
    context: Context,
    /// Starts with the first node.
    running: Option<Running>,
    /// How far `replace` read each run of words.
    places: HashMap<Words, Place>,
}

struct Running {
    session: Session,
    replacer: Replacer,
    has_text: bool,
}

impl Running {
    /// Runs `replace` on a complete text, also when it is on disk.
    fn replace(&self, surface: Surface, text: &mut String) -> io::Result<bool> {
        let mut place = Place::default();
        if !payload::has_large_text(text) {
            return Ok(self.replacer.apply(surface, &mut place, text, true));
        }
        if !self.replacer.covers(surface) {
            return Ok(false);
        }
        let mut changed = false;
        let new = payload::rewrite_large(text, |piece, is_last| {
            changed |= self.replacer.apply(surface, &mut place, piece, is_last);
        })?;
        if changed {
            *text = new;
        }
        Ok(changed)
    }
}

impl ScriptOutput {
    fn running(&mut self) -> Outcome<&Running> {
        if self.running.is_none() {
            let start = || {
                let session = self.script.open(&self.context)?;
                let mut about = describe(&session)?;
                Ok(Running {
                    replacer: Replacer::new(std::mem::take(&mut about.replace)),
                    has_text: about.has("text"),
                    session,
                })
            };
            self.running = Some(start().map_err(|error| self.script.failed(error))?);
        }
        let missing = || self.script.failed("did not start".to_owned());
        self.running.as_ref().ok_or_else(missing)
    }

    fn change(&mut self, at: Words, chunk: &mut String, is_last: bool) -> Outcome<bool> {
        // Only a complete response has such a text. A sandbox could not hold it.
        if payload::has_large_text(chunk) {
            let result = self.running()?.replace(at.surface, chunk);
            return result.map_err(|error| self.script.failed(error.to_string()));
        }
        let mut place = self.places.remove(&at).unwrap_or_default();
        let running = self.running()?;
        let replacer = &running.replacer;
        let mut changed = replacer.apply(at.surface, &mut place, chunk, is_last);
        let mut result = Ok(None);
        if running.has_text && at.surface != Surface::Arguments && !chunk.is_empty() {
            result = running.session.call("text", at.node, Some(chunk.as_str()));
        }
        let words: Option<String> = result.map_err(|error| self.script.failed(error))?;
        if let Some(words) = words.filter(|words| words != chunk) {
            *chunk = words;
            changed = true;
        }
        if !is_last {
            self.places.insert(at, place);
        }
        Ok(changed)
    }
}

impl OutputRule for ScriptOutput {
    fn open(&mut self, index: u32, opening: &Opening<'_>) -> Outcome<Verdict> {
        let facts = opening_facts(opening).to_string();
        let running = self.running()?;
        let edits = running.has_text || !running.replacer.is_empty();
        let edits_arguments =
            opening.kind == "tool_call" && running.replacer.covers(Surface::Arguments);
        let verdict: Result<Option<String>, _> =
            running.session.call("node", index, Some(facts.as_str()));
        let verdict = verdict.map_err(|error| self.script.failed(error))?;
        Ok(match verdict.as_deref() {
            Some("drop") => Verdict::Drop,
            Some(_) => Verdict::Hold,
            None if edits_arguments => Verdict::EditArguments,
            None if edits => Verdict::Edit,
            None => Verdict::Keep,
        })
    }

    fn words(&mut self, at: Words, chunk: &mut String) -> Outcome<bool> {
        self.change(at, chunk, false)
    }

    fn rest(&mut self, at: Words, chunk: &mut String) -> Outcome<bool> {
        if !self.places.get(&at).is_some_and(Place::is_held) {
            self.places.remove(&at);
            return Ok(false);
        }
        let mut end = String::new();
        let changed = self.change(at, &mut end, true)?;
        chunk.push_str(&end);
        Ok(changed)
    }

    fn whole(&mut self, node: &mut Node) -> Outcome<bool> {
        let running = self.running()?;
        rewrite(node, |surface, text| running.replace(surface, text))
            .map_err(|error| self.script.failed(error.to_string()))?;
        let facts = json!([0, opening_facts(&Opening::of(node))]).to_string();
        let empty = Node::new(node.role.clone(), monoize_core::urp::Kind::Empty);
        let subject = Subject::of_node(std::mem::replace(node, empty));
        let running = self.running()?;
        let (subject, result) = running
            .session
            .with_subject(subject, |session| session.call("whole", facts, None));
        let keep: bool = result.map_err(|error| self.script.failed(error))?;
        let Some(changed) = subject.into_node() else {
            return Ok(false);
        };
        *node = changed;
        Ok(keep)
    }
}
