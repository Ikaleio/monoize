use super::request_log_sql::{
    POSTGRES_LOG_BATCH, REQUEST_LOG_BATCH_BYTES, REQUEST_LOG_UNARMED_MARKER, SpoolRequestLog,
};
use jiff::Timestamp;

#[derive(Debug, Clone)]
pub(super) struct SpoolFileRef {
    pub(super) path: std::path::PathBuf,
    pub(super) bytes: u64,
}

pub(super) fn initialize_spool(
    spool_dir: &std::path::Path,
    max_entry_bytes: u64,
) -> Result<Vec<SpoolFileRef>, String> {
    std::fs::create_dir_all(spool_dir).map_err(|error| error.to_string())?;
    let mut directory_changed = false;
    for entry in std::fs::read_dir(spool_dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if file_name.starts_with(".tmp-") || file_name.starts_with(".admission-tmp-") {
            if entry
                .metadata()
                .map_err(|error| error.to_string())?
                .is_file()
            {
                std::fs::remove_file(&path).map_err(|error| error.to_string())?;
                directory_changed = true;
            }
            continue;
        }
        let Some(stable_name) = file_name.strip_prefix(".admission-") else {
            continue;
        };
        let metadata = entry.metadata().map_err(|error| error.to_string())?;
        if !metadata.is_file() {
            continue;
        }
        if metadata.len() > max_entry_bytes {
            return Err(format!(
                "request-log admission marker {} exceeds entry quota",
                path.display()
            ));
        }
        let encoded = std::fs::read(&path).map_err(|error| error.to_string())?;
        if encoded == REQUEST_LOG_UNARMED_MARKER {
            std::fs::remove_file(&path).map_err(|error| error.to_string())?;
            directory_changed = true;
            continue;
        }
        serde_json::from_slice::<SpoolRequestLog>(&encoded).map_err(|error| {
            format!(
                "request-log admission marker {} is not recoverable: {error}",
                path.display()
            )
        })?;
        let final_path = spool_dir.join(format!("{stable_name}.json"));
        if final_path.exists() {
            std::fs::remove_file(&path).map_err(|error| error.to_string())?;
        } else {
            std::fs::rename(&path, &final_path).map_err(|error| error.to_string())?;
        }
        directory_changed = true;
    }
    if directory_changed {
        sync_directory(spool_dir)?;
    }

    let mut files = Vec::new();
    for entry in std::fs::read_dir(spool_dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("json" | "batch")
        ) {
            continue;
        }
        let meta = entry.metadata().map_err(|e| e.to_string())?;
        if meta.is_file() {
            files.push(SpoolFileRef {
                path,
                bytes: meta.len(),
            });
        }
    }
    files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

#[cfg(not(windows))]
fn sync_directory(directory: &std::path::Path) -> Result<(), String> {
    std::fs::File::open(directory)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| error.to_string())
}

#[cfg(windows)]
fn sync_directory(directory: &std::path::Path) -> Result<(), String> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(directory)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| error.to_string())
}

// This path runs only after a failed DB commit or failed replica delivery.
// Publish the whole group atomically. A crash after the DB commit but before
// file removal is safe because the DB key is the admission UUID.
pub(crate) fn journal_charges(path: &std::path::Path, encoded: &[u8]) -> Result<(), String> {
    write_durable_file(path, encoded)?;
    // A first failure can also have created the charges/ subdirectory.
    sync_directory(
        path.parent()
            .and_then(std::path::Path::parent)
            .expect("charge spool root"),
    )
}

pub(crate) fn failure_batch_path(dir: &std::path::Path) -> std::path::PathBuf {
    let id = uuid::Uuid::new_v4().simple();
    dir.join(format!(
        "{:020}-{id}.batch",
        Timestamp::now().as_millisecond()
    ))
}

pub(super) fn write_failed_batch(
    dir: &std::path::Path,
    encoded: &[u8],
) -> Result<SpoolFileRef, String> {
    let path = failure_batch_path(dir);
    write_durable_file(&path, encoded)?;
    Ok(SpoolFileRef {
        path,
        bytes: encoded.len() as u64,
    })
}

pub(super) fn write_durable_file(path: &std::path::Path, encoded: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let dir = path.parent().expect("spool file directory");
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let id = uuid::Uuid::new_v4().simple();
    let tmp = dir.join(format!(".tmp-{id}"));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(encoded)?;
        file.sync_data()?;
        std::fs::rename(&tmp, path)
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(error.to_string());
    }
    sync_directory(dir)
}

fn max_batch_file_bytes(max_entry_bytes: u64) -> u64 {
    max_entry_bytes.max(REQUEST_LOG_BATCH_BYTES) + POSTGRES_LOG_BATCH as u64 + 1
}

pub(super) fn encode_batch_segments(
    logs: &[SpoolRequestLog],
    max_entry_bytes: u64,
) -> Result<Vec<Vec<u8>>, String> {
    if logs.is_empty() {
        return Ok(Vec::new());
    }
    let max_segment = max_batch_file_bytes(max_entry_bytes);
    let encoded = serde_json::to_vec(logs).map_err(|e| e.to_string())?;
    if logs.len() <= POSTGRES_LOG_BATCH && encoded.len() as u64 <= max_segment {
        return Ok(vec![encoded]);
    }
    let mut segments = Vec::new();
    let mut current = Vec::new();
    let mut count = 0usize;
    for log in logs {
        let mut elem = serde_json::to_vec(log).map_err(|e| e.to_string())?;
        // Reconciliation can attach ledger metadata after initial admission.
        // Trim optional large blobs only if a single row exceeds the segment cap.
        if elem.len() as u64 + 2 > max_segment {
            let mut trimmed = log.clone();
            trimmed.tried_providers_json = None;
            trimmed.error_message = None;
            trimmed.usage_breakdown_json = None;
            elem = serde_json::to_vec(&trimmed).map_err(|e| e.to_string())?;
            if elem.len() as u64 + 2 > max_segment {
                trimmed.billing_breakdown_json = None;
                elem = serde_json::to_vec(&trimmed).map_err(|e| e.to_string())?;
            }
            if elem.len() as u64 + 2 > max_segment {
                return Err("request log entry exceeds maximum spool batch size".to_string());
            }
        }
        // Account for `,` separator + closing `]` when appending to a non-empty array.
        if count > 0
            && (count >= POSTGRES_LOG_BATCH
                || (current.len() + elem.len() + 2) as u64 > max_segment)
        {
            current.push(b']');
            segments.push(std::mem::take(&mut current));
            count = 0;
        }
        if count == 0 {
            current.push(b'[');
        } else {
            current.push(b',');
        }
        current.extend_from_slice(&elem);
        count += 1;
    }
    if count > 0 {
        current.push(b']');
        segments.push(current);
    }
    Ok(segments)
}

pub(super) fn write_failed_batches(
    dir: &std::path::Path,
    segments: &[Vec<u8>],
) -> Result<Vec<SpoolFileRef>, String> {
    let mut files = Vec::with_capacity(segments.len());
    for segment in segments {
        match write_failed_batch(dir, segment) {
            Ok(file) => files.push(file),
            Err(error) => {
                for written in &files {
                    let _ = std::fs::remove_file(&written.path);
                }
                return Err(error);
            }
        }
    }
    Ok(files)
}

pub(super) fn read_failed_batch(
    files: Vec<SpoolFileRef>,
    max_entry_bytes: u64,
) -> Result<(Vec<SpoolFileRef>, Vec<SpoolRequestLog>), String> {
    let mut logs = Vec::new();
    for file in &files {
        let segment = file.path.extension().is_some_and(|ext| ext == "batch");
        let max = if segment {
            max_batch_file_bytes(max_entry_bytes)
        } else {
            max_entry_bytes
        };
        if file.bytes > max {
            return Err(format!("oversized log file {}", file.path.display()));
        }
        let raw =
            std::fs::read(&file.path).map_err(|e| format!("read {}: {e}", file.path.display()))?;
        if segment {
            logs = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        } else {
            logs.push(serde_json::from_slice(&raw).map_err(|e| e.to_string())?);
        }
    }
    if logs.is_empty() || logs.len() > POSTGRES_LOG_BATCH {
        return Err("invalid request-log batch size".to_string());
    }
    Ok((files, logs))
}
