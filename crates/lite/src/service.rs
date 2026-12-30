use super::{
    clients, control,
    edit::{self, Prepared, View},
    history::History,
    listener::{Listeners, Serve},
    reload::{Trigger, Watcher},
};
use crate::edit::{Error, ErrorCode};
use monoize_core::resources::Workers;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};
use tokio::sync::{mpsc, oneshot, watch};
use toml_edit::DocumentMut;

type Change = Box<dyn FnOnce(&mut DocumentMut, &View) -> Result<edit::Expected, Error> + Send>;
type ClientChange = Box<dyn FnOnce(&View) -> Result<Value, Error> + Send>;

pub(super) enum Call {
    Edit(Change, oneshot::Sender<Result<Arc<View>, Error>>),
    Client(ClientChange, oneshot::Sender<Result<Value, Error>>),
    Restart { resume: bool },
}

#[derive(Clone)]
pub(super) struct Control {
    pub calls: mpsc::Sender<Call>,
    pub state: watch::Receiver<Arc<View>>,
    pub history: Arc<History>,
}

impl Control {
    pub async fn client(
        &self,
        change: impl FnOnce(&View) -> Result<Value, Error> + Send + 'static,
    ) -> Result<Value, Error> {
        let (tx, rx) = oneshot::channel();
        let offline = || edit::invalid("Lite is stopping.");
        self.calls
            .send(Call::Client(Box::new(change), tx))
            .await
            .map_err(|_| offline())?;
        rx.await.map_err(|_| offline())?
    }
    pub fn view(&self) -> Arc<View> {
        self.state.borrow().clone()
    }
    pub async fn save(
        &self,
        change: impl FnOnce(&mut DocumentMut, &View) -> Result<(), Error> + Send + 'static,
    ) -> Result<Arc<View>, Error> {
        self.save_checked(move |doc, v| change(doc, v).map(|()| edit::Expected::Other))
            .await
    }
    pub async fn save_checked(
        &self,
        change: impl FnOnce(&mut DocumentMut, &View) -> Result<edit::Expected, Error> + Send + 'static,
    ) -> Result<Arc<View>, Error> {
        let (tx, rx) = oneshot::channel();
        let offline = || edit::invalid("Lite is stopping.");
        self.calls
            .send(Call::Edit(Box::new(change), tx))
            .await
            .map_err(|_| offline())?;
        rx.await.map_err(|_| offline())?
    }
}

/// Keep the private listener and its HTTP streams alive on a dedicated runtime
/// while the gateway replaces its worker pool, including during long drains.
pub fn run_service<F: Future<Output = ()>>(
    path: PathBuf,
    serve: Serve,
    shutdown: fn(Arc<AtomicBool>) -> F,
) -> Result<(), String> {
    let control_rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let history = Arc::new(History::new());
    let (calls, mut inbox) = mpsc::channel(32);
    let (updates, state) = watch::channel(Arc::new(Prepared::new(&path, None).view));
    let control = Control {
        calls,
        state,
        history: history.clone(),
    };
    // Bind before starting any public listener. Another instance may hold the lock.
    let listener = {
        let _entered = control_rt.enter();
        control::Listener::bind().map_err(|e| format!("Could not start Lite control: {e}"))?
    };
    let (stop, stopping) = oneshot::channel();
    control_rt.spawn_blocking(clients::discover_versions);
    let task = control_rt.spawn(control::serve(listener, control));
    let thread = std::thread::Builder::new()
        .name("lite-control".into())
        .spawn(move || {
            control_rt.block_on(async {
                tokio::select! {_=stopping=>{},_=task=>{}}
            });
        })
        .map_err(|e| e.to_string())?;
    let result = (|| loop {
        let workers = service_workers(&path);
        let rt = workers.build().map_err(|e| e.to_string())?;
        let shutdown = shutdown(Arc::new(AtomicBool::new(false)));
        let again = rt.block_on(async {
            let manager = Manager {
                path: path.clone(),
                workers,
                listeners: Listeners::new(serve, Some(history.clone())),
                watch: true,
                updates: &updates,
            };
            manager.run(&mut inbox, shutdown).await
        });
        if !again {
            break Ok(());
        }
    })();
    let _ = stop.send(());
    thread.join().map_err(|_| "Lite control thread failed.")?;
    result
}

fn service_workers(path: &Path) -> Workers {
    super::config::read_config(path)
        .and_then(|source| super::config::LiteConfig::parse(&source))
        .and_then(|config| config.resource_options())
        .unwrap_or_default()
        .resources()
        .workers
}

struct Manager<'a> {
    path: PathBuf,
    workers: Workers,
    listeners: Listeners,
    watch: bool,
    updates: &'a watch::Sender<Arc<View>>,
}

pub(super) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f)
        .await
        .expect("Lite file operation")
}

impl Manager<'_> {
    async fn run(
        mut self,
        inbox: &mut mpsc::Receiver<Call>,
        shutdown: impl Future<Output = ()>,
    ) -> bool {
        let mut watcher = Watcher::new(self.path.clone());
        self.reload(Trigger::Forced).await;
        tokio::pin!(shutdown);
        let mut restarting = false;
        loop {
            tokio::select! {
                _=&mut shutdown=>{restarting=false;break;}
                _=self.listeners.maintain()=>if restarting && self.listeners.draining.is_empty(){break;},
                trigger=watcher.tick(self.watch),if !restarting=>self.reload(trigger).await,
                call=inbox.recv()=>match call {
                    Some(Call::Client(change,reply))=>{
                        let view=self.current();
                        let result=if restarting {Err(edit::invalid("Lite is restarting."))} else {
                            let result=blocking(move ||change(&view)).await;
                            self.reload(Trigger::Changed).await;
                            result
                        };
                        let _=reply.send(result);
                    }
                    Some(Call::Edit(change,reply))=>{
                        let result=if restarting {Err(edit::invalid("Lite is restarting."))}else{self.save(change).await};
                        let _=reply.send(result);
                    }
                    Some(Call::Restart { resume })=>{
                        if restarting {continue;}
                        restarting=true;
                        self.listeners.retire();
                        self.updates.send_modify(|view| {
                            let view=Arc::make_mut(view);
                            view.service.serving=None;
                            view.service.draining=true;
                            view.service.restart_required=resume;
                            view.access=None;
                            view.gateway=None;
                        });
                        if !resume {restarting=false;break;}
                        if self.listeners.draining.is_empty(){break;}
                    }
                    None=>break,
                }
            }
        }
        self.listeners.shutdown().await;
        restarting
    }

    fn current(&self) -> Arc<View> {
        self.updates.borrow().clone()
    }

    async fn save(&mut self, change: Change) -> Result<Arc<View>, Error> {
        let path = self.path.clone();
        let current = self.current();
        let result = blocking(move || edit::save(&path, &current, change)).await;
        match result {
            Ok(prepared) => {
                if prepared.view.service.revision != self.updates.borrow().service.revision {
                    self.apply(prepared).await;
                }
                Ok(self.current())
            }
            Err(error) => {
                if error.code == ErrorCode::ConfigConflict {
                    self.reload(Trigger::Changed).await;
                }
                Err(error)
            }
        }
    }

    async fn reload(&mut self, trigger: Trigger) {
        let path = self.path.clone();
        let mut next = blocking(move || edit::load(&path)).await;
        if trigger == Trigger::Forced
            || next.view.service.revision != self.updates.borrow().service.revision
            || next.snapshot.is_none()
        {
            next.view.versions(&self.current());
            self.apply(next).await;
        }
    }

    async fn apply(&mut self, next: Prepared) {
        let previous = self.current();
        let mut view = next.view;

        let state = &mut view.service;
        let mut applied = false;
        if let Some(mut snapshot) = next.snapshot {
            for (provider, display) in snapshot.providers.iter_mut().zip(&view.providers) {
                for (channel, shown) in provider.channels.iter_mut().zip(&display.channels) {
                    if channel.id != shown.id {
                        channel.id.clone_from(&shown.id);
                        channel.name.clone_from(&shown.name);
                    }
                }
            }
            self.watch = snapshot.watch;
            if snapshot.providers.is_empty() {
                self.listeners.retire();
            } else {
                state.restart_required = self.workers != snapshot.options.resources().workers;
                match self.listeners.apply_gateway(snapshot).await {
                    Ok(()) => applied = true,
                    Err(health) => state.health = health,
                }
            }
        }
        if let Some(active) = &self.listeners.active {
            state.serving = Some(active.access.base_url.clone());
            state.models = if applied {
                active.gateway.models()
            } else {
                state.restart_required = previous.service.restart_required;
                previous.service.models.clone()
            };
            let access = active.access.clone();
            view.gateway = Some(active.gateway.state.clone());
            view.access = Some(access);
            if applied {
                view = blocking(move || {
                    if let Err(error) = clients::follow_gateway(&view, &previous) {
                        tracing::warn!(%error.message,"Could not refresh client settings");
                    }
                    view
                })
                .await;
            }
        }
        self.updates.send_replace(Arc::new(view));
    }
}
