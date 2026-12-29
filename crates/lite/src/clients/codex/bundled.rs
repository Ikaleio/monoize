//! Codex supplies its own prompts. Only the merged key-scoped model list belongs to a connection.
use crate::clients::{Action, Error, Plan, detect, files};
use monoize_core::handlers::codex_catalog;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(in crate::clients) const CACHE: &str = "codex-bundled.json";

fn stamp(path: &Path) -> Option<String> {
    let meta = path.metadata().ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(format!(
        "{}:{}:{}",
        path.display(),
        meta.len(),
        modified.as_nanos()
    ))
}

fn parse(text: &str) -> Option<Value> {
    let data: Value = serde_json::from_str(text).ok()?;
    let models = data["models"].as_array()?;
    (!models.is_empty() && models.iter().all(|m| m["slug"].is_string())).then_some(data)
}

pub(in crate::clients) fn cached_version(program: &Path) -> Option<String> {
    let cache = files::contents(&files::private(CACHE).ok()?).ok()??;
    let saved = parse(&cache)?;
    if saved["stamp"] != stamp(program)? {
        return None;
    }
    saved["version"].as_str().map(str::to_owned)
}

pub(super) fn catalog(plan: &mut Plan<'_>) -> Result<Option<PathBuf>, Error> {
    let cache = files::owned(&files::private(CACHE)?)?;
    let mut data = cache.source.as_deref().and_then(parse);
    let program = if plan.launch.program.is_empty() {
        detect::program("codex")
    } else {
        Some(PathBuf::from(&plan.launch.program))
    };
    if let Some(path) = program
        && let Some(current) = stamp(&path)
        && data.as_ref().is_none_or(|prior| prior["stamp"] != current)
        && let Some(mut export) =
            detect::output(&path, &["debug", "models", "--bundled"]).and_then(|text| parse(&text))
    {
        export["version"] = detect::version(&path, true).into();
        export["stamp"] = current.into();
        if !matches!(plan.action, Action::Preview(_)) {
            cache.replace(Some(&export.to_string()), Some(0o600))?;
        }
        data = Some(export);
    }
    let Some(merged) = data.and_then(|data| codex_catalog(data, &plan.catalog.models)) else {
        return Ok(None);
    };
    let path = files::private("codex-models.json")?;
    plan.owned(&path, merged.to_string())?;
    Ok(Some(path))
}
