//! Cross-process exclusion for the per-user service. Never unlink the locked inode.
use std::{
    fs,
    time::{Duration, Instant},
};

pub(super) fn lock(operation: &str) -> Result<fs::File, String> {
    let dir = monoize_control::config_dir().ok_or("Set HOME to manage Lite.")?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = fs::OpenOptions::new()
        .write(true)
        .read(true)
        .create(true)
        .truncate(false)
        .open(dir.join("lifecycle.lock"))
        .map_err(|e| e.to_string())?;
    let description = dir.join("lifecycle.operation");
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(fs::TryLockError::WouldBlock) => {
                let owner =
                    fs::read_to_string(description).unwrap_or_else(|_| "another operation".into());
                return Err(format!(
                    "Lite is busy with {}; retry after it finishes.",
                    owner.trim()
                ));
            }
            Err(fs::TryLockError::Error(e)) => return Err(e.to_string()),
        }
    }
    fs::write(description, operation).map_err(|e| e.to_string())?;
    Ok(file)
}
