use serde::{Deserialize, Serialize};

/// The token budget that stands for each effort level, where a model takes only one of both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasoningBudgetTiers {
    pub minimal: u64,
    pub low: u64,
    pub medium: u64,
    pub high: u64,
    pub xhigh: u64,
    pub max: u64,
}

impl Default for ReasoningBudgetTiers {
    fn default() -> Self {
        Self {
            minimal: 512,
            low: 1024,
            medium: 4096,
            high: 16384,
            xhigh: 32000,
            max: 32000,
        }
    }
}

impl ReasoningBudgetTiers {
    pub(crate) fn is_valid(self) -> bool {
        self.minimal > 0
            && [
                self.minimal,
                self.low,
                self.medium,
                self.high,
                self.xhigh,
                self.max,
            ]
            .is_sorted()
    }
}
