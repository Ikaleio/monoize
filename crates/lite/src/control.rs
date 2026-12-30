use super::service::{Call, Control};
use axum::{Router, body::Body};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Semaphore;
use tower::ServiceExt;

#[cfg(unix)]
pub(super) struct Listener {
    socket: tokio::net::UnixListener,
    path: std::path::PathBuf,
    _lock: std::fs::File,
}

#[cfg(unix)]
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
impl Listener {
    pub(super) fn lock(path: &std::path::Path) -> io::Result<std::fs::File> {
        use std::fs::{self, OpenOptions};
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
        let dir = path.parent().unwrap();
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        if !dir.symlink_metadata()?.is_dir() {
            return Err(io::Error::other(
                "The control directory must not be a symlink.",
            ));
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        // Hold the lock through unlink, bind and final cleanup. Two recovering
        // processes must never each decide the other's new socket is stale.
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(dir.join("lite.lock"))?;
        lock.try_lock()
            .map_err(|_| io::Error::new(io::ErrorKind::AddrInUse, "Lite is already running."))?;
        Ok(lock)
    }
    pub(super) fn bind() -> io::Result<Self> {
        use std::{fs, os::unix::fs::FileTypeExt};
        let path = monoize_control::endpoint()?;
        let lock = Self::lock(&path)?;
        if let Ok(meta) = path.symlink_metadata()
            && meta.file_type().is_socket()
        {
            fs::remove_file(&path)?;
        }
        let socket = tokio::net::UnixListener::bind(&path)?;
        Ok(Self {
            socket,
            path,
            _lock: lock,
        })
    }

    async fn accept(&self) -> io::Result<tokio::net::UnixStream> {
        self.socket.accept().await.map(|(stream, _)| stream)
    }
}

#[cfg(windows)]
use interprocess::os::windows::{
    named_pipe::{PipeListenerOptions, pipe_mode::Bytes, tokio as pipe},
    security_descriptor::SecurityDescriptor,
};

#[cfg(windows)]
pub(super) struct Listener(pipe::PipeListener<Bytes, Bytes>);

#[cfg(windows)]
impl Listener {
    pub(super) fn bind() -> io::Result<Self> {
        let sid = super::install::user_sid()?;
        let acl = widestring::U16CString::from_str(format!("D:P(A;;GA;;;{sid})"))
            .map_err(io::Error::other)?;
        let descriptor = SecurityDescriptor::deserialize(&acl)?;
        PipeListenerOptions::new()
            .path(monoize_control::endpoint()?.as_path())
            .accept_remote(false)
            .security_descriptor(Some(descriptor))
            .create_tokio_duplex::<Bytes>()
            .map(Self)
    }

    async fn accept(&self) -> io::Result<pipe::PipeStream<Bytes, Bytes>> {
        self.0.accept().await
    }
}

pub(super) async fn serve(listener: Listener, mut control: Control) {
    // The installer must see the first real load, not the placeholder used
    // to create the watch channel before the gateway runtime starts.
    if control.state.changed().await.is_err() {
        return;
    }
    let calls = control.calls.clone();
    let router = Router::new().nest("/api/dashboard", super::api::routes().with_state(control));
    let slots = Arc::new(Semaphore::new(64));
    loop {
        let slot = slots.clone().acquire_owned().await.unwrap();
        let stream = match listener.accept().await {
            Ok(s) => s,
            Err(error) => {
                tracing::warn!(%error,"could not accept a control connection");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let calls = calls.clone();
        let router = router.clone();
        tokio::spawn(async move {
            let _slot = slot;
            // Restart replies close this HTTP connection. Wait for Hyper to flush
            // the response (or for the peer to go away) before draining the gateway.
            let restart = AtomicBool::new(false);
            let resume = AtomicBool::new(false);
            let service =
                hyper::service::service_fn(|request: hyper::Request<hyper::body::Incoming>| {
                    let restart = &restart;
                    let resume = &resume;
                    let router = router.clone();
                    async move {
                        let response = router.oneshot(request.map(Body::new)).await?;
                        if let Some(action) = response.extensions().get::<Restart>() {
                            resume.store(action.resume, Ordering::Relaxed);
                            restart.store(true, Ordering::Relaxed);
                        }
                        Ok::<_, std::convert::Infallible>(response)
                    }
                });
            let result = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(30))
                .serve_connection(TokioIo::new(stream), service)
                .await;
            if restart.into_inner() {
                let _ = calls
                    .send(Call::Restart {
                        resume: resume.into_inner(),
                    })
                    .await;
            }
            if let Err(error) = result {
                tracing::debug!(%error,"control connection closed");
            }
        });
    }
}

#[derive(Clone)]
pub(super) struct Restart {
    pub resume: bool,
}
