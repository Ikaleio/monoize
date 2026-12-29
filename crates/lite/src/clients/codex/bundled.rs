//! Keep the client's own model instructions on disk alongside our key-scoped catalog.

use crate::clients::{Error, Format, Plan, detect, files};
use monoize_core::handlers::codex_catalog;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CACHE: &str = "codex-bundled.json";
const CATALOG: &str = "codex-models.json";

pub(super) fn catalog(plan: &mut Plan<'_>) -> Result<Option<PathBuf>, Error> {
    let cache = plan.target(&files::private(CACHE)?, Format::Private)?;
    let previous = cache.file.source.as_deref().and_then(parse);
    let program = if plan.launch.program.is_empty() {
        detect::program("codex")
    } else {
        Some(PathBuf::from(&plan.launch.program))
    };
    let fresh = program
        .as_deref()
        .and_then(|path| refresh(path, previous.as_ref()));
    let (export, text) = match fresh {
        Some(export) => {
            let text = export.to_string();
            (export, text)
        }
        None => match (previous, &cache.file.source) {
            (Some(export), Some(text)) => (export, text.clone()),
            _ => return Ok(None),
        },
    };
    let count = export["models"].as_array().map_or(0, Vec::len);
    let Some(merged) = codex_catalog(export, &plan.catalog.models) else {
        return Ok(None);
    };
    let summary = describe(count, &text);
    plan.add_generated(cache, text, summary)?;
    let path = files::private(CATALOG)?;
    let target = plan.target(&path, Format::Private)?;
    let count = merged["models"].as_array().unwrap().len();
    let text = merged.to_string();
    let summary = describe(count, &text);
    plan.add_generated(target, text, summary)?;
    Ok(Some(path))
}

fn describe(count: usize, text: &str) -> String {
    let digest = hex::encode(Sha256::digest(text.as_bytes()));
    format!("{count} models (SHA-256: {digest})")
}

fn parse(text: &str) -> Option<Value> {
    let catalog: Value = serde_json::from_str(text).ok()?;
    let models = catalog.get("models")?.as_array()?;
    if models.is_empty() || models.iter().any(|m| !m["slug"].is_string()) {
        return None;
    }
    Some(catalog)
}

fn refresh(path: &Path, previous: Option<&Value>) -> Option<Value> {
    let version = detect::version(path, true)?;
    let mut binary = File::open(path).ok()?;
    let metadata = binary.metadata().ok()?;
    let modified = metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    let stamp = format!(
        "{}:{}:{}",
        path.display(),
        metadata.len(),
        modified.as_nanos()
    );
    if let Some(prior) = previous
        && prior["version"] == version
        && prior["stamp"] == stamp
    {
        return None;
    }
    let mut digest = Sha256::new();
    io::copy(&mut binary, &mut digest).ok()?;
    let hash = hex::encode(digest.finalize());
    if let Some(prior) = previous
        && prior["version"] == version
        && prior["sha256"] == hash
    {
        let mut unchanged = prior.clone();
        unchanged["stamp"] = stamp.into();
        return Some(unchanged);
    }
    let mut catalog = parse(&export(path)?)?;
    catalog["version"] = version.into();
    catalog["sha256"] = hash.into();
    catalog["stamp"] = stamp.into();
    Some(catalog)
}

/// The normal CLI startup installs helper links in CODEX_HOME even for an offline dump.
fn export(path: &Path) -> Option<String> {
    let home = tempfile::tempdir().ok()?;
    // Use a file rather than a pipe: this catalog exceeds pipe capacity before the child exits.
    let mut output = tempfile::tempfile().ok()?;
    let mut child = Command::new(path)
        .args(["debug", "models", "--bundled"])
        .env("CODEX_HOME", home.path())
        .current_dir(home.path())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(output.try_clone().ok()?)
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    output.rewind().ok()?;
    let mut text = String::new();
    output
        .take(16 * 1024 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}
