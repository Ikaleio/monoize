//! Which model did which part of the work behind an answer.

use crate::model_price_store::ModelPriceRecord;
use crate::urp::{BuiltinTool, Kind, Node, Role, TokenCounts, Usage};

/// The models that can appear in the usage of one answer.
#[derive(Debug, Clone, Copy, Default)]
pub struct Models<'a> {
    /// The model that the gateway asked for.
    pub asked: &'a str,
    /// Another name that the provider gives to the same model.
    pub alias: Option<&'a str>,
    /// The model that answered instead, after a provider fallback.
    pub fallback: Option<&'a str>,
    /// The model behind the image tool, whose tokens the provider counts apart.
    pub image_tool: Option<&'a str>,
}

impl<'a> Models<'a> {
    pub fn only(asked: &'a str) -> Self {
        Self {
            asked,
            ..Self::default()
        }
    }

    /// Reads the names that a response gives. `requested` is
    /// [`Head::requested_model`](crate::urp::Head::requested_model).
    ///
    /// Not every provider says that a fallback answered. `allowed` therefore holds the fallback
    /// models of the request, and is empty when the provider picks them. A name that merely differs
    /// from the request is no fallback without it.
    pub fn answered(
        mut self,
        answered: Option<&'a str>,
        requested: Option<&'a str>,
        allowed: Option<&[String]>,
    ) -> Self {
        let was_allowed = |name: &str| {
            allowed.is_some_and(|models| {
                !is_same(name, self.asked)
                    && (models.is_empty() || models.iter().any(|model| is_same(model, name)))
            })
        };
        if requested.is_some() || answered.is_some_and(was_allowed) {
            self.alias = requested;
            self.fallback = answered;
        } else {
            self.alias = answered;
        }
        self
    }

    /// The name of a run that another model did, or `None` for the one that the gateway asked for.
    fn other(&self, name: Option<&'a str>) -> Option<&'a str> {
        name.filter(|name| {
            !is_same(name, self.asked) && !self.alias.is_some_and(|alias| is_same(name, alias))
        })
    }

    fn runs(&self, usage: Option<&'a Usage>, output: &'a [Node]) -> Vec<Run<'a>> {
        let mut runs = Vec::new();
        if let Some(usage) = usage {
            let is_unnamed = usage.iterations.iter().all(|run| run.model.is_none());
            let answered = self.fallback.filter(|_| is_unnamed);
            runs.extend(usage.billable().map(|(model, counts)| Run {
                model: self.other(model.or(answered)),
                counts,
                is_apart: false,
            }));
            runs.extend(usage.tools.iter().filter_map(|used| {
                let counts = used.tokens.as_deref()?;
                let model = match used.tool {
                    BuiltinTool::ImageGeneration => self.image_tool,
                    _ => None,
                };
                (counts.input > Some(0) || counts.output > Some(0)).then_some(Run {
                    model: Some(model.unwrap_or(used.tool.as_str())),
                    counts,
                    is_apart: true,
                })
            }));
        }
        runs.extend(output.iter().filter_map(|node| {
            let Kind::Media(media) = &node.kind else {
                return None;
            };
            let author = media.generated.as_ref()?.svg_usage.as_deref()?;
            (node.role == Role::Assistant).then(|| Run {
                model: self.other(author.model.as_deref()),
                counts: &author.counts,
                is_apart: true,
            })
        }));
        runs
    }

    /// The models whose prices a settlement looks up.
    pub fn others(&self, usage: Option<&'a Usage>, output: &'a [Node]) -> Vec<&'a str> {
        let runs = self.runs(usage, output);
        let mut models: Vec<_> = runs.into_iter().filter_map(|run| run.model).collect();
        models.sort_unstable();
        models.dedup();
        models
    }

    /// Adds up the runs of each model. A run of another model without a price joins those of the
    /// model that the gateway asked for, and its name goes into the second list.
    pub(super) fn work<'p>(
        &self,
        usage: Option<&'a Usage>,
        output: &'a [Node],
        price_of: &dyn Fn(&str) -> Option<&'p ModelPriceRecord>,
    ) -> (Vec<Work<'a, 'p>>, Vec<&'a str>) {
        let mut works: Vec<Work<'a, 'p>> = Vec::new();
        let mut unpriced = Vec::new();
        for run in self.runs(usage, output) {
            let other = run.model.and_then(|model| Some((model, price_of(model)?)));
            if let Some(model) = run.model.filter(|model| !unpriced.contains(model))
                && other.is_none()
            {
                unpriced.push(model);
            }
            let model = other.map(|(model, _)| model);
            let is_apart = run.is_apart && model == run.model;
            let known = works
                .iter_mut()
                .find(|work| work.is_apart == is_apart && work.model() == model);
            match known {
                Some(work) => work.counts.add(run.counts),
                None => works.push(Work {
                    other,
                    counts: run.counts.clone(),
                    is_apart,
                }),
            }
        }
        (works, unpriced)
    }
}

struct Run<'a> {
    model: Option<&'a str>,
    counts: &'a TokenCounts,
    /// The run stood behind a tool. The tier, the region and the cache of the request do not
    /// apply to it.
    is_apart: bool,
}

/// All tokens of one model.
pub(super) struct Work<'a, 'p> {
    /// The name and the price of a model that the gateway did not ask for.
    pub other: Option<(&'a str, &'p ModelPriceRecord)>,
    pub counts: TokenCounts,
    pub is_apart: bool,
}

impl<'a> Work<'a, '_> {
    pub fn model(&self) -> Option<&'a str> {
        self.other.map(|(model, _)| model)
    }
}

fn is_same(left: &str, right: &str) -> bool {
    undated(left).eq_ignore_ascii_case(undated(right))
}

/// The name without the date of a snapshot, which is `-20260401`, `@20260401` or `-2026-04-01`.
fn undated(model: &str) -> &str {
    let cut = |length: usize| {
        let (name, date) = model.split_at_checked(model.len().checked_sub(length)?)?;
        let is_date = date
            .bytes()
            .enumerate()
            .all(|(at, byte)| match (length, at) {
                (_, 0) => matches!(byte, b'-' | b'@'),
                (11, 5 | 8) => byte == b'-',
                _ => byte.is_ascii_digit(),
            });
        (is_date && !name.is_empty()).then_some(name)
    };
    cut(9).or_else(|| cut(11)).unwrap_or(model)
}

/// Whether the provider reported any tokens. A usage object can also hold nothing but a tier.
pub fn has_counts(usage: &Usage) -> bool {
    let mut runs = usage.billable();
    runs.any(|(_, counts)| counts.input.is_some() || counts.output.is_some())
}
