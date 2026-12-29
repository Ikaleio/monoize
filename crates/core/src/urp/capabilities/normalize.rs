use super::ModelAliasRule;
use crate::glob::case_sensitive_glob_match;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedModelId {
    pub raw: String,
    pub canonical: String,
    pub family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<(u32, u32)>,
    #[serde(default)]
    pub tags: Vec<String>,
}

pub fn normalize_and_parse(raw: &str, aliases: &[ModelAliasRule]) -> ParsedModelId {
    parse(raw, aliases, false)
}

pub(super) fn normalize_with_sorted_aliases(
    raw: &str,
    aliases: &[ModelAliasRule],
) -> ParsedModelId {
    parse(raw, aliases, true)
}

fn parse(raw: &str, aliases: &[ModelAliasRule], sorted: bool) -> ParsedModelId {
    let mut tags = Vec::new();
    let mut name = model_name(raw, &mut tags);
    if !aliases.is_empty() {
        let mut visited = [std::ptr::null(); 4];
        for round in 0..visited.len() {
            let stem = model_stem(&name, &mut tags);
            let alias = if sorted {
                aliases
                    .iter()
                    .find(|alias| alias_matches(alias, &name, stem))
            } else {
                aliases
                    .iter()
                    .filter(|alias| alias_matches(alias, &name, stem))
                    .min_by_key(|alias| (alias.priority, &alias.id))
            };
            let Some(alias) = alias else {
                break;
            };
            let ptr = std::ptr::from_ref(alias);
            if visited[..round].contains(&ptr) {
                break;
            }
            visited[round] = ptr;
            name = model_name(&alias.target_model, &mut tags);
        }
    }

    let stem = model_stem(&name, &mut tags);
    let ModelParts {
        family,
        version,
        prefix,
        suffix,
    } = model_parts(stem);
    let features = if prefix == "gemini" {
        split_prefix(suffix, family.strip_prefix("gemini-").unwrap_or(family)).unwrap_or(suffix)
    } else {
        suffix
    };
    for tag in features.split('-') {
        push_tag(&mut tags, tag);
    }
    // Image and Nano Banana are wire features even when they are part of the family name.
    for tag in ["image", "nano-banana"] {
        if stem.contains(tag) {
            push_tag(&mut tags, tag);
        }
    }
    let family = family.to_owned();
    let canonical = if let Some((major, minor)) = version {
        let mut canonical = String::with_capacity(prefix.len() + suffix.len() + 23);
        write!(canonical, "{prefix}-{major}").unwrap();
        if minor != 0 {
            write!(canonical, ".{minor}").unwrap();
        }
        if !suffix.is_empty() {
            canonical.push('-');
            canonical.push_str(suffix);
        }
        canonical
    } else if !stem.starts_with(prefix) {
        format!("claude-{stem}")
    } else if stem.len() == name.len() {
        name.into_owned()
    } else {
        stem.to_owned()
    };
    ParsedModelId {
        raw: raw.to_owned(),
        canonical,
        family,
        version,
        tags,
    }
}

fn push_tag(tags: &mut Vec<String>, tag: &str) {
    if !tag.is_empty() && !tags.iter().any(|current| current == tag) {
        tags.push(tag.to_owned());
    }
}

fn model_name<'a>(raw: &'a str, tags: &mut Vec<String>) -> Cow<'a, str> {
    let raw = raw.trim();
    let name = raw.split_once('/').map_or(raw, |(_, model)| model);
    // Vertex resource paths may include both a publisher and a models collection.
    let name = name
        .rsplit_once('/')
        .filter(|(path, _)| {
            path.rsplit('/')
                .next()
                .is_some_and(|segment| segment.eq_ignore_ascii_case("models"))
        })
        .map_or(name, |(_, model)| model);
    let (name, extension) = name.split_once(':').unwrap_or((name, ""));
    if !extension.is_empty() {
        push_tag(tags, &lowercase(extension));
    }
    let model = lowercase(name);
    let prefix = model
        .strip_prefix("anthropic.")
        .or_else(|| model.split_once(".anthropic.").map(|(_, model)| model))
        .filter(|name| name.starts_with("claude-"))
        .map_or(0, |name| model.len() - name.len());
    match model {
        Cow::Borrowed(model) => Cow::Borrowed(&model[prefix..]),
        Cow::Owned(mut model) => {
            model.drain(..prefix);
            Cow::Owned(model)
        }
    }
}

fn lowercase(value: &str) -> Cow<'_, str> {
    if value.chars().any(char::is_uppercase) {
        Cow::Owned(value.to_lowercase())
    } else {
        Cow::Borrowed(value)
    }
}

fn model_stem<'a>(name: &'a str, tags: &mut Vec<String>) -> &'a str {
    let name = match name.split_once('@') {
        Some((name, revision)) => {
            push_tag(tags, revision);
            name
        }
        None => name,
    };
    let Some((prefix, suffix)) = name.rsplit_once('-') else {
        return name;
    };
    if is_date(suffix) {
        push_tag(tags, suffix);
        return prefix;
    }
    // Bedrock appends a wire revision after the release date (e.g. -20251101-v1:0).
    if suffix.strip_prefix('v').and_then(number).is_some()
        && let Some((prefix, date)) = prefix.rsplit_once('-')
        && is_date(date)
    {
        push_tag(tags, date);
        push_tag(tags, suffix);
        return prefix;
    }
    name
}

fn is_date(value: &str) -> bool {
    value.len() == 8 && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn number(value: &str) -> Option<u32> {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| value.parse().ok())
        .flatten()
}

type Version = (u32, u32);

fn version_prefix(value: &str) -> Option<(Version, &str)> {
    let (first, tail) = value.split_once('-').unwrap_or((value, ""));
    if let Some((major, minor)) = first.split_once('.') {
        return Some(((number(major)?, number(minor)?), tail));
    }
    let major = number(first)?;
    let (second, after_second) = tail.split_once('-').unwrap_or((tail, ""));
    if !is_date(second)
        && let Some(minor) = number(second)
    {
        return Some(((major, minor), after_second));
    }
    Some(((major, 0), tail))
}

struct ModelParts<'a> {
    family: &'a str,
    version: Option<Version>,
    prefix: &'a str,
    suffix: &'a str,
}

fn model_parts(name: &str) -> ModelParts<'_> {
    const CLAUDE_TIERS: [&str; 5] = [
        "claude-opus",
        "claude-sonnet",
        "claude-haiku",
        "claude-fable",
        "claude-mythos",
    ];
    const GEMINI_FAMILIES: [&str; 7] = [
        "gemini-flash-lite-image",
        "gemini-flash-image",
        "gemini-flash-lite",
        "gemini-flash",
        "gemini-pro",
        "gemini-nano-banana",
        "gemini-robotics-er",
    ];
    let claude_version_first = name.strip_prefix("claude-").and_then(version_prefix);
    for family in CLAUDE_TIERS {
        let tier = &family["claude-".len()..];
        if let Some(tail) = split_prefix(name, family).or_else(|| {
            if matches!(tier, "opus" | "sonnet" | "haiku") {
                split_prefix(name, tier)
            } else {
                None
            }
        }) {
            return family_first(family, tail, family);
        }
        if let Some((version, tail)) = claude_version_first
            && let Some(suffix) = split_prefix(tail, tier)
        {
            return ModelParts {
                family,
                version: Some(version),
                prefix: family,
                suffix,
            };
        }
    }
    if let Some((version, suffix)) = name.strip_prefix("gemini-").and_then(version_prefix) {
        let family = GEMINI_FAMILIES
            .into_iter()
            .find(|family| split_prefix(suffix, &family["gemini-".len()..]).is_some())
            .unwrap_or("gemini");
        return ModelParts {
            family: gemini_family(family),
            version: Some(version),
            prefix: "gemini",
            suffix,
        };
    }
    for prefix in GEMINI_FAMILIES {
        if let Some(tail) = split_prefix(name, prefix) {
            return family_first(gemini_family(prefix), tail, prefix);
        }
    }
    for (offset, _) in name.match_indices('-') {
        let tail = &name[offset + 1..];
        if tail.starts_with(|c: char| c.is_ascii_digit())
            || matches!(tail.split('-').next(), Some("preview" | "latest"))
        {
            return family_first(&name[..offset], tail, &name[..offset]);
        }
    }
    family_first(name, "", name)
}

fn gemini_family(prefix: &str) -> &str {
    match prefix {
        "gemini-robotics-er" => "robotics-er",
        "gemini-nano-banana" => "nano-banana",
        _ => prefix,
    }
}

fn split_prefix<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    match name.strip_prefix(prefix)? {
        "" => Some(""),
        rest => rest.strip_prefix('-'),
    }
}

fn family_first<'a>(family: &'a str, tail: &'a str, prefix: &'a str) -> ModelParts<'a> {
    let (version, suffix) =
        version_prefix(tail).map_or((None, tail), |(version, suffix)| (Some(version), suffix));
    ModelParts {
        family,
        version,
        prefix,
        suffix,
    }
}

fn matches_pattern(pattern: &str, value: &str) -> bool {
    if pattern.contains(['*', '?']) {
        case_sensitive_glob_match(pattern, value)
    } else {
        pattern == value
    }
}

fn alias_matches(alias: &ModelAliasRule, name: &str, stem: &str) -> bool {
    alias.enabled
        && (matches_pattern(&alias.pattern, name)
            || (stem != name && matches_pattern(&alias.pattern, stem)))
}
