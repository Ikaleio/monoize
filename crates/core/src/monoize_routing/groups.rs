/// GR-C1 canonicalization for group-id lists: trim each element, drop empties,
/// deduplicate preserving first-occurrence order. Ids are opaque — never
/// lowercased or sorted, because order is routing preference for API keys.
pub fn canonicalize_group_ids(group_ids: &[String]) -> Vec<String> {
    let mut canonical: Vec<String> = Vec::with_capacity(group_ids.len());
    for id in group_ids {
        let id = id.trim();
        if id.is_empty() || canonical.iter().any(|existing| existing == id) {
            continue;
        }
        canonical.push(id.to_string());
    }
    canonical
}

/// R-GRP-1 eligibility: `None` means internal system traffic (all providers
/// eligible); otherwise the provider's group-id set must intersect
/// `effective_groups`.
pub fn is_provider_group_eligible(
    provider_group_ids: &[String],
    effective_groups: &Option<Vec<String>>,
) -> bool {
    match effective_groups {
        None => true,
        Some(groups) => provider_group_ids.iter().any(|id| groups.contains(id)),
    }
}

/// R-GRP-2 group-order priority: the index of the first effective group served
/// by the provider. Callers must only rank group-eligible providers; a
/// non-matching provider ranks last as a defensive fallback.
pub fn provider_group_rank(
    provider_group_ids: &[String],
    effective_groups: &Option<Vec<String>>,
) -> usize {
    match effective_groups {
        None => 0,
        Some(groups) => groups
            .iter()
            .position(|id| provider_group_ids.contains(id))
            .unwrap_or(usize::MAX),
    }
}
