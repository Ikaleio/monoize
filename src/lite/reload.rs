use super::{CompiledLiteSnapshot, LiteRunArgs, load_config};
use std::fs::Metadata;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};
use tokio::task::JoinHandle;

// An editor may rename a replacement over the original without changing its size or mtime.
fn signature(metadata: io::Result<Metadata>) -> Result<(SystemTime, u64, u64, u64), io::ErrorKind> {
    let metadata = metadata.map_err(|error| error.kind())?;
    #[cfg(unix)]
    let (dev, ino) = {
        use std::os::unix::fs::MetadataExt;
        (metadata.dev(), metadata.ino())
    };
    #[cfg(not(unix))]
    let (dev, ino) = (0, 0);
    let modified = metadata.modified().map_err(|error| error.kind())?;
    Ok((modified, metadata.len(), dev, ino))
}

pub fn spawn_reload<F, Fut>(
    args: LiteRunArgs,
    mut watch: bool,
    shutdown: Arc<AtomicBool>,
    mut apply: F,
) -> JoinHandle<()>
where
    F: FnMut(CompiledLiteSnapshot) -> Fut + Send + 'static,
    Fut: Future<Output = Result<(), String>> + Send,
{
    let mut previous = watch.then(|| signature(std::fs::metadata(&args.config)));
    #[cfg(unix)]
    let mut hup = {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::hangup()) {
            Ok(signal) => Some(signal),
            Err(error) => {
                tracing::error!(%error, "could not listen for SIGHUP");
                None
            }
        }
    };
    let args = Arc::new(args);
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(Duration::from_millis(400));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let forced = tokio::select! {
                _ = timer.tick() => false,
                _ = async {
                    #[cfg(unix)]
                    if let Some(signal) = hup.as_mut() && signal.recv().await.is_some() {
                        return;
                    }
                    std::future::pending::<()>().await;
                } => true,
            };
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            if !forced && !watch {
                continue;
            }
            let current = signature(tokio::fs::metadata(&args.config).await);
            if !forced && previous == Some(current) {
                continue;
            }
            previous = Some(current);
            let input = Arc::clone(&args);
            let loaded = tokio::task::spawn_blocking(move || load_config(&input))
                .await
                .map_err(|error| error.to_string())
                .flatten();
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            let result = match loaded {
                Ok(snapshot) => {
                    let next_watch = snapshot.watch;
                    apply(snapshot).await.inspect(|()| watch = next_watch)
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(()) => tracing::info!(path = %args.config.display(), "Lite config reloaded"),
                Err(error) => {
                    tracing::error!(%error, "Lite reload rejected; keeping current config")
                }
            }
        }
    })
}
