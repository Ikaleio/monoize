use std::fs::Metadata;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

type Signature = Result<(SystemTime, u64, u64, u64, std::fs::Permissions), io::ErrorKind>;

#[derive(PartialEq)]
pub(super) enum Trigger {
    Changed,
    Forced,
}

// An editor may rename a replacement over the original without changing its size or mtime.
fn signature(metadata: io::Result<Metadata>) -> Signature {
    let metadata = metadata.map_err(|error| error.kind())?;
    #[cfg(unix)]
    let (dev, ino) = {
        use std::os::unix::fs::MetadataExt;
        (metadata.dev(), metadata.ino())
    };
    #[cfg(not(unix))]
    let (dev, ino) = (0, 0);
    let modified = metadata.modified().map_err(|error| error.kind())?;
    Ok((modified, metadata.len(), dev, ino, metadata.permissions()))
}

pub(super) struct Watcher {
    path: PathBuf,
    previous: Signature,
    timer: tokio::time::Interval,
    #[cfg(unix)]
    hup: Option<tokio::signal::unix::Signal>,
}

impl Watcher {
    pub(super) fn new(path: PathBuf) -> Self {
        let mut timer = tokio::time::interval(Duration::from_millis(400));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        #[cfg(unix)]
        let hup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())
            .inspect_err(|error| tracing::error!(%error, "could not listen for SIGHUP"))
            .ok();
        Self {
            previous: signature(std::fs::metadata(&path)),
            path,
            timer,
            #[cfg(unix)]
            hup,
        }
    }

    pub(super) async fn tick(&mut self, enabled: bool) -> Trigger {
        loop {
            tokio::select! {
                _ = self.timer.tick(), if enabled => {
                    let current = signature(tokio::fs::metadata(&self.path).await);
                    if current != self.previous {
                        self.previous = current;
                        return Trigger::Changed;
                    }
                }
                _ = async {
                    #[cfg(unix)]
                    if let Some(signal) = self.hup.as_mut() && signal.recv().await.is_some() {
                        return;
                    }
                    std::future::pending::<()>().await;
                } => return Trigger::Forced,
            }
        }
    }
}
