//! Translates between effort levels and token budgets.

use crate::urp::{Effort, reasoning::ReasoningBudgetTiers};

/// Prefer the next lower supported level. If thinking cannot be turned off, ask for
/// the cheapest level instead of silently falling back to a model's (often high) default.
pub(super) fn supported(requested: Effort, levels: &[Effort]) -> Effort {
    if levels.is_empty() || levels.contains(&requested) {
        return requested;
    }
    const ORDER: [Effort; 7] = [
        Effort::None,
        Effort::Minimal,
        Effort::Low,
        Effort::Medium,
        Effort::High,
        Effort::XHigh,
        Effort::Max,
    ];
    let Some(index) = ORDER.iter().position(|level| *level == requested) else {
        return requested;
    };
    ORDER[..=index]
        .iter()
        .rev()
        .chain(&ORDER[index + 1..])
        .find(|level| levels.contains(level) && (index == 0 || **level != Effort::None))
        .cloned()
        .unwrap_or(requested)
}

/// `None` for a level that only its provider knows.
pub(super) fn budget_of(effort: &Effort, tiers: &ReasoningBudgetTiers) -> Option<u64> {
    Some(match effort {
        Effort::None => 0,
        Effort::Minimal => tiers.minimal,
        Effort::Low => tiers.low,
        Effort::Medium => tiers.medium,
        Effort::High => tiers.high,
        Effort::XHigh => tiers.xhigh,
        Effort::Max => tiers.max,
        Effort::Other(_) => return None,
    })
}

/// The lowest level that covers the budget.
pub(super) fn effort_for(budget: u64, tiers: &ReasoningBudgetTiers) -> Effort {
    if budget == 0 {
        return Effort::None;
    }
    [
        (tiers.minimal, Effort::Minimal),
        (tiers.low, Effort::Low),
        (tiers.medium, Effort::Medium),
        (tiers.high, Effort::High),
        (tiers.xhigh, Effort::XHigh),
    ]
    .into_iter()
    .find_map(|(limit, effort)| (budget <= limit).then_some(effort))
    .unwrap_or(Effort::Max)
}
