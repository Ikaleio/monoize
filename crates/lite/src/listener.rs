use super::{CompiledLiteSnapshot, clients, edit, history::History, runner::Gateway};
use crate::edit::Error;
use monoize_control::Health;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};

pub(super) type Serve = fn(
    TcpListener,
    watch::Receiver<axum::Router>,
    oneshot::Receiver<()>,
    oneshot::Sender<()>,
) -> JoinHandle<()>;

pub(super) struct Listeners {
    serve: Serve,
    history: Option<Arc<History>>,
    pub active: Option<Active>,
    pub draining: JoinSet<()>,
    cleanup: tokio::time::Interval,
}

pub(super) struct Active {
    pub gateway: Gateway,
    listen: SocketAddr,
    bound: SocketAddr,
    pub access: Arc<Access>,
    http: Http,
}

struct Http {
    task: JoinHandle<()>,
    stop: Option<oneshot::Sender<()>>,
    released: oneshot::Receiver<()>,
}

impl Http {
    fn start(serve: Serve, listener: TcpListener, gateway: &Gateway) -> Self {
        let (stop, stopping) = oneshot::channel();
        let (release, released) = oneshot::channel();
        let task = serve(listener, gateway.routes(), stopping, release);
        Self {
            task,
            stop: Some(stop),
            released,
        }
    }

    async fn release(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
            let _ = (&mut self.released).await;
        }
    }
}

impl Active {
    pub(super) async fn drain(mut self) {
        self.http.release().await;
        let _ = self.http.task.await;
        self.gateway.stop();
    }
}

#[derive(PartialEq)]
pub(super) struct Access {
    pub base_url: String,
    key: Result<Option<String>, String>,
}

impl Access {
    fn new(mut address: SocketAddr, snapshot: &CompiledLiteSnapshot) -> Arc<Self> {
        let prefix = snapshot.inbound.path_prefix().unwrap_or_default();
        if address.ip().is_unspecified() {
            address.set_ip(match address.ip() {
                IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
                IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
            });
        }
        Arc::new(Self {
            base_url: format!("http://{address}{prefix}"),
            key: snapshot.inbound.client_key.clone(),
        })
    }

    pub(super) fn client(&self) -> Result<clients::Gateway<'_>, Error> {
        let key = self.key.as_ref().map_err(edit::invalid)?;
        Ok(clients::Gateway {
            base_url: &self.base_url,
            key: key.as_deref(),
        })
    }
}

impl Listeners {
    pub(super) fn new(serve: Serve, history: Option<Arc<History>>) -> Self {
        let mut cleanup = tokio::time::interval(
            monoize_core::image_transform_cache::ImageTransformCache::default_cleanup_interval(),
        );
        cleanup.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        Self {
            serve,
            history,
            active: None,
            draining: JoinSet::new(),
            cleanup,
        }
    }

    pub(super) async fn maintain(&mut self) {
        tokio::select! {
            Some(_) = self.draining.join_next(), if !self.draining.is_empty() => {}
            _ = self.cleanup.tick() => if let Some(active)=&self.active { active.gateway.cleanup(); }
        }
    }

    pub(super) async fn shutdown(mut self) {
        self.retire();
        self.draining.join_all().await;
    }

    pub(super) fn retire(&mut self) {
        if let Some(active) = self.active.take() {
            self.draining.spawn(active.drain());
        }
    }

    pub(super) async fn apply_gateway(
        &mut self,
        snapshot: CompiledLiteSnapshot,
    ) -> Result<(), Health> {
        let listen = snapshot.listen.parse().expect("validated Lite address");
        if let Some(active) = &mut self.active
            && active.listen == listen
        {
            let access = Access::new(active.bound, &snapshot);
            active
                .gateway
                .apply(snapshot)
                .await
                .map_err(|message| Health::InvalidConfig { message })?;
            active.access = access;
        } else {
            // Never apply a loopback-only policy to an old public socket.
            let next = self.start(listen, snapshot).await;
            match next {
                Ok(next) => {
                    self.retire();
                    self.active = Some(next);
                }
                Err(error) => {
                    self.restore_listener().await?;
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    async fn start(
        &mut self,
        listen: SocketAddr,
        snapshot: CompiledLiteSnapshot,
    ) -> Result<Active, Health> {
        let failed = |e| Health::ListenFailed {
            message: format!("Cannot listen on {listen}: {e}. Choose another address or port."),
        };
        let mut bound = TcpListener::bind(listen).await;
        // Some kernels cannot bind wildcard and specific addresses on one port.
        // Wait for the accept loop, never for in-flight responses, before rebinding.
        if let Err(e) = &bound
            && e.kind() == std::io::ErrorKind::AddrInUse
            && let Some(active) = &mut self.active
            && active.bound.port() == listen.port()
            && (active.bound.ip().is_unspecified() || listen.ip().is_unspecified())
        {
            active.http.release().await;
            bound = TcpListener::bind(listen).await;
        }
        let listener = bound.map_err(failed)?;
        let bound = listener.local_addr().map_err(failed)?;
        let access = Access::new(bound, &snapshot);
        let gateway = Gateway::new(snapshot, self.history.clone())
            .await
            .map_err(|e| Health::InvalidConfig {
                message: e.message.clone(),
            })?;
        let http = Http::start(self.serve, listener, &gateway);
        Ok(Active {
            gateway,
            listen,
            bound,
            access,
            http,
        })
    }

    async fn restore_listener(&mut self) -> Result<(), Health> {
        let Some(active) = &mut self.active else {
            return Ok(());
        };
        if active.http.stop.is_some() {
            return Ok(());
        }
        match TcpListener::bind(active.bound).await {
            Ok(listener) => {
                let replacement = Http::start(self.serve, listener, &active.gateway);
                let previous = std::mem::replace(&mut active.http, replacement);
                self.draining.spawn(async move {
                    let _ = previous.task.await;
                });
                Ok(())
            }
            Err(e) => {
                let message = format!(
                    "Could not reopen {}: {e}. Choose another port.",
                    active.bound
                );
                self.retire();
                Err(Health::ListenFailed { message })
            }
        }
    }
}
