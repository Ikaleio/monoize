//! Rules that change a request or a response in its URP form.
//!
//! A [`Definition`] describes a kind of rule for the dashboard and turns a stored configuration into
//! a [`Rule`]. A [`Plan`] holds the rules of one request in the order in which they run. A rule
//! handles a response once, and [`output`] runs it on a stream and on a complete response alike.

pub mod fields;
pub mod output;
mod renames;
pub mod rules;
pub mod script;
mod stored;

pub use renames::ToolRenames;
pub use stored::*;

use crate::urp::{Request, Response, StreamEvent};
use output::{OutputRule, OutputStep};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::sync::Arc;

pub type Outcome<T> = Result<T, TransformError>;

/// A kind of rule.
pub struct Definition {
    pub id: &'static str,
    pub name: LocalizedText,
    pub description: LocalizedText,
    pub phases: &'static [Phase],
    pub scopes: &'static [TransformScope],
    /// The JSON Schema of the configuration, from which the dashboard builds a form.
    pub schema: fn() -> Value,
    /// Whether the rule means something to the upstream.
    pub fits: fn(TransformTarget) -> bool,
    /// Checks a configuration, also when an operator saves it.
    pub compile: fn(Phase, Value) -> Outcome<Arc<dyn Rule>>,
}

/// What a rule can know apart from the request.
#[derive(Clone)]
pub struct Context {
    pub username: Option<String>,
    pub api_key_id: Option<String>,
    pub target: TransformTarget,
    /// For the fetches of a script.
    pub http: Option<crate::ssrf::UntrustedHttpClient>,
}

/// A rule with its configuration.
pub trait Rule: Send + Sync {
    fn request(
        &self,
        _request: &mut Request,
        _context: &Context,
        _renames: &mut ToolRenames,
    ) -> Outcome<()> {
        Ok(())
    }

    /// The part for one response, with its own state.
    fn output(&self, _context: &Context) -> Option<Box<dyn OutputRule>> {
        None
    }

    /// Whether the rule can take long, so that it has to stay off the async threads.
    fn is_slow(&self) -> bool {
        false
    }
}

/// Finds the scripts of the operator, whose ids start with `js:`.
pub trait Scripts {
    /// `None` when the script was deleted or turned off, or has no part in this phase.
    fn compile(&self, id: &str, phase: Phase, config: &Value) -> Option<Arc<dyn Rule>>;
}

pub fn definition(id: &str) -> Option<&'static Definition> {
    rules::ALL.iter().copied().find(|known| known.id == id)
}

/// The rules of one request.
pub struct Plan {
    steps: Vec<Step>,
    renames: ToolRenames,
}

struct Step {
    id: Box<str>,
    scope: TransformScope,
    phase: Phase,
    rule: Arc<dyn Rule>,
}

/// The stored rules by the place where an operator or a user set them.
#[derive(Clone, Copy)]
pub struct RuleSets<'a> {
    pub provider: &'a [TransformRuleConfig],
    pub global: &'a [TransformRuleConfig],
    pub api_key: &'a [TransformRuleConfig],
}

impl Plan {
    /// Picks the rules for a model. A request passes from the key to the provider, and a response
    /// the other way.
    pub fn new(
        sets: RuleSets<'_>,
        scripts: &dyn Scripts,
        model: &str,
        target: TransformTarget,
    ) -> Outcome<Self> {
        let provider = (TransformScope::Provider, sets.provider);
        let global = (TransformScope::Global, sets.global);
        let api_key = (TransformScope::ApiKey, sets.api_key);
        let mut steps = Vec::new();
        for (phase, order) in [
            (Phase::Request, [api_key, global, provider]),
            (Phase::Response, [provider, global, api_key]),
        ] {
            for (scope, rules) in order {
                let wanted = rules
                    .iter()
                    .filter(|rule| rule.enabled && rule.phase == phase && applies(rule, model));
                for stored in wanted {
                    let id = canonical_transform_id(&stored.transform);
                    if let Some(rule) = compile(id, stored, scripts, target)? {
                        steps.push(Step {
                            id: id.into(),
                            scope,
                            phase,
                            rule,
                        });
                    }
                }
            }
        }
        Ok(Self {
            steps,
            renames: ToolRenames::default(),
        })
    }

    /// Rules without a place of their own, all for one phase.
    pub fn of(rules: Vec<Arc<dyn Rule>>, phase: Phase) -> Self {
        let steps = rules.into_iter().map(|rule| Step {
            id: "".into(),
            scope: TransformScope::Provider,
            phase,
            rule,
        });
        Self {
            steps: steps.collect(),
            renames: ToolRenames::default(),
        }
    }

    /// The rules in the order in which they run, for the request log.
    pub fn rules(&self) -> impl Iterator<Item = (TransformScope, &str, Phase)> {
        self.steps
            .iter()
            .map(|step| (step.scope, &*step.id, step.phase))
    }

    fn phase(&self, phase: Phase) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(move |step| step.phase == phase)
    }

    pub async fn request(&mut self, request: &mut Request, context: &Arc<Context>) -> Outcome<()> {
        for index in 0..self.steps.len() {
            if self.steps[index].phase != Phase::Request {
                continue;
            }
            let rule = Arc::clone(&self.steps[index].rule);
            if !rule.is_slow() {
                rule.request(request, context, &mut self.renames)?;
                continue;
            }
            let context = Arc::clone(context);
            let mut moved = std::mem::take(request);
            let mut renames = std::mem::take(&mut self.renames);
            let work = move || {
                let result = rule.request(&mut moved, &context, &mut renames);
                (moved, renames, result)
            };
            let (changed, renames, result) = off_thread(work).await?;
            *request = changed;
            self.renames = renames;
            result?;
        }
        Ok(())
    }

    /// The part of the plan for one response.
    pub fn output(&self, context: &Context) -> OutputPlan {
        let mut steps = Vec::new();
        if !self.renames.is_empty() {
            steps.push((false, OutputStep::new(self.renames.restore())));
        }
        steps.extend(self.phase(Phase::Response).filter_map(|step| {
            let rule = step.rule.output(context)?;
            Some((step.rule.is_slow(), OutputStep::new(rule)))
        }));
        OutputPlan { steps }
    }
}

fn applies(rule: &TransformRuleConfig, model: &str) -> bool {
    rule.models.as_ref().is_none_or(|patterns| {
        patterns
            .iter()
            .any(|pattern| model_glob_match(pattern, model))
    })
}

/// `None` when the rule has nothing to do here.
fn compile(
    id: &str,
    stored: &TransformRuleConfig,
    scripts: &dyn Scripts,
    target: TransformTarget,
) -> Outcome<Option<Arc<dyn Rule>>> {
    if let Some(known) = definition(id) {
        let fits = known.phases.contains(&stored.phase) && (known.fits)(target);
        return fits
            .then(|| (known.compile)(stored.phase, stored.config.clone()))
            .transpose();
    }
    if !id.starts_with(crate::transforms::CUSTOM_TRANSFORM_ID_PREFIX) {
        return Err(TransformError::NotFound(id.to_owned()));
    }
    Ok(scripts.compile(id, stored.phase, &stored.config))
}

/// The rules at work on one response.
pub struct OutputPlan {
    /// Whether the rule is slow, and the rule.
    steps: Vec<(bool, OutputStep)>,
}

impl From<Vec<Box<dyn OutputRule>>> for OutputPlan {
    /// Rules of the gateway itself, which are never slow.
    fn from(rules: Vec<Box<dyn OutputRule>>) -> Self {
        let steps = rules.into_iter().map(|rule| (false, OutputStep::new(rule)));
        Self {
            steps: steps.collect(),
        }
    }
}

impl OutputPlan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub async fn response(&mut self, mut response: Response) -> Outcome<Response> {
        for (is_slow, step) in &mut self.steps {
            if !*is_slow {
                step.response(&mut response)?;
                continue;
            }
            let run = move |step: &mut OutputStep| step.response(&mut response).map(|()| response);
            response = step.run_off_thread(run).await?;
        }
        Ok(response)
    }

    /// Runs the rules on the events of one native frame.
    pub async fn events(&mut self, mut batch: Vec<StreamEvent>) -> Outcome<Vec<StreamEvent>> {
        for (is_slow, step) in &mut self.steps {
            // Most events of a stream do not concern a rule, and a thread is not free.
            batch = if *is_slow && step.needs_rule(&batch) {
                step.run_off_thread(move |step| step.events(batch)).await?
            } else {
                step.events(batch)?
            };
        }
        Ok(batch)
    }
}

impl OutputStep {
    async fn run_off_thread<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut OutputStep) -> Outcome<T> + Send + 'static,
    ) -> Outcome<T> {
        let mut step = self.take();
        let (step, result) = off_thread(move || {
            let result = work(&mut step);
            (step, result)
        })
        .await?;
        *self = step;
        result
    }
}

/// Runs work that can block. Large texts of the request stay readable.
async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Outcome<T> {
    crate::payload::spawn_blocking(work)
        .await
        .map_err(|error| TransformError::Apply(error.to_string()))
}

fn invalid(error: impl Into<String>) -> TransformError {
    TransformError::InvalidConfig(error.into())
}

/// Reads a configuration. A rule that was stored without one gets the defaults.
fn parse<T: DeserializeOwned>(config: Value) -> Outcome<T> {
    let config = match config {
        Value::Null => Value::Object(Map::new()),
        config => config,
    };
    serde_json::from_value(config).map_err(|error| invalid(error.to_string()))
}

fn no_config() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}
