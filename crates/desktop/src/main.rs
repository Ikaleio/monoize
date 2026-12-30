#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod apps;
#[cfg(not(desktop_dev))]
mod assets;
mod commands;
mod connection;
mod instance;
mod page;
mod preferences;
mod service;
mod streams;
mod terminal;
mod tray;
mod updates;

use anyhow::Result;
use commands::{Failure, Outcome, Shell};
use monoize_control::ClientKind;
use page::{Message, Page};
use preferences::{Frame, Preferences};
use serde::Serialize;
use serde_json::json;
use service::{Profile, Service, Update};
use tao::{
    event::{Event, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
};
use tray::Tray;

type Proxy = EventLoopProxy<Action>;
type Host = EventLoopWindowTarget<Action>;

enum Action {
    Open,
    Settings,
    Quit,
    Switch(Option<String>),
    #[cfg(not(desktop_dev))]
    ClientsChanged,
    Clients(u64, Vec<(ClientKind, String)>),
    Launch(ClientKind),
    Page(u64, String),
    Completed(u64, u64, Result<Outcome, Failure>),
    Service(Update),
    DailyCheck,
    UpdateState(updates::State),
    Stream(u64, streams::Output),
    Error(Failure),
}

struct Desktop {
    proxy: Proxy,
    tray: Tray,
    prefs: Preferences,
    frame: Option<Frame>,
    page: Option<Page>,
    generation: u64,
    service: Option<Service>,
    profiles: Vec<Profile>,
    client_request: u64,
    status: &'static str,
    settings: bool,
    check_engine: bool,
    update: updates::State,
    error: Option<Failure>,
}

impl Desktop {
    fn start(proxy: Proxy) -> Result<Self> {
        let (prefs, error) = match Preferences::load() {
            Ok(prefs) => (prefs, None),
            Err(e) => (Preferences::default(), Some(Failure::other(e))),
        };
        tokio::spawn(service::watch(proxy.clone()));
        tokio::spawn(updates::schedule(proxy.clone()));
        Ok(Self {
            tray: Tray::new(prefs.language, &proxy)?,
            proxy,
            prefs,
            frame: Frame::load(),
            page: None,
            generation: 0,
            service: None,
            profiles: Vec::new(),
            client_request: 0,
            status: "connecting",
            settings: false,
            check_engine: true,
            update: updates::State::Idle,
            error,
        })
    }

    fn open(&mut self, host: &Host) -> Result<()> {
        if let Some(page) = &self.page {
            page.window.set_minimized(false);
            page.window.set_focus();
            self.notifications()?;
        } else {
            in_dock(host, true);
            self.generation += 1;
            self.page = Some(Page::open(
                host,
                self.proxy.clone(),
                self.generation,
                self.prefs,
                self.frame,
            )?);
        }
        Ok(())
    }

    fn refresh_clients(&mut self) {
        self.client_request += 1;
        service::refresh_clients(self.proxy.clone(), self.client_request);
    }

    fn close(&mut self) -> Result<()> {
        if let Some(page) = self.page.take() {
            let frame = Frame::capture(&page.window).or(self.frame);
            drop(page);
            if self.service.is_some() {
                self.refresh_clients();
            }
            if let Some(frame) = frame {
                self.frame = Some(frame);
                frame.save()?;
            }
        }
        Ok(())
    }

    fn send(&self, detail: &impl Serialize) -> Result<()> {
        if let Some(page) = self.page.as_ref().filter(|page| page.ready) {
            page.send(detail)?;
        }
        Ok(())
    }

    fn notifications(&mut self) -> Result<()> {
        if self.page.as_ref().is_some_and(|page| page.ready) {
            if self.settings {
                self.send(&json!({"event":"settings","data":null}))?;
                self.settings = false;
            }
            if let Some(error) = self.error.take() {
                self.send(&json!({"event":"error","data":error}))?;
            }
        }
        Ok(())
    }

    fn status(&self) -> Result<()> {
        self.send(&json!({"type":"service","status":self.status}))
    }

    fn service(&mut self, update: Update) -> Result<()> {
        let previous = self.status;
        match update {
            Update::Status(service) => {
                // A reinstall closes the subscription; its replacement must not
                // trigger another install if the service still reports the old version.
                if std::mem::take(&mut self.check_engine)
                    && service
                        .executable
                        .as_deref()
                        .is_none_or(commands::owns_engine)
                {
                    let version = service.version.clone();
                    let proxy = self.proxy.clone();
                    tokio::spawn(async move {
                        if let Err(error) = commands::update(version).await {
                            _ = proxy.send_event(Action::Error(error));
                        }
                    });
                }
                if self.service.is_none() {
                    self.refresh_clients();
                }
                self.service = Some(*service);
                self.status = "online";
            }
            Update::Profiles(profiles) => self.profiles = profiles,
            Update::Offline => {
                self.status = if self.service.take().is_some() {
                    "connecting"
                } else {
                    "missing"
                };
                self.profiles.clear();
                self.tray.clients.clear();
            }
        }
        if self.status != previous {
            self.status()?;
        }
        self.tray.update(self.service.as_ref(), &self.profiles)
    }

    fn dispatch(&mut self, body: &str) -> Result<()> {
        let message = match serde_json::from_str::<Message>(body) {
            Ok(message) => message,
            Err(_) => {
                #[derive(serde::Deserialize)]
                struct Id {
                    id: u64,
                }
                if let Ok(Id { id }) = serde_json::from_str(body) {
                    return self.send(&json!({"id":id,"error":Failure::other("Invalid request")}));
                }
                return Ok(());
            }
        };
        let generation = self.generation;
        let Some(page) = &mut self.page else {
            return Ok(());
        };
        match message {
            Message::Update { desktop_update } => {
                self.update.request(desktop_update, &self.proxy);
                self.update_state()?;
            }
            Message::Stream(input) => page.streams.handle(input, generation, &self.proxy),
            Message::Shell {
                id,
                shell: Shell::Ready,
            } => {
                page.ready = true;
                self.send(&json!({"id":id,"value":null}))?;
                self.status()?;
                self.update_state()?;
                self.notifications()?;
            }
            Message::Shell { id, shell } => {
                if matches!(shell, Shell::Install) {
                    self.check_engine = false;
                }
                let proxy = self.proxy.clone();
                if matches!(shell, Shell::LaunchClient { .. }) && self.service.is_none() {
                    return self.send(
                        &json!({"id":id,"error":Failure::offline("Monoize Lite is not running.")}),
                    );
                }
                let command = commands::run(shell, &page.window);
                tokio::spawn(async move {
                    let result = command.await;
                    _ = proxy.send_event(Action::Completed(generation, id, result));
                });
            }
        }
        Ok(())
    }

    fn update_state(&self) -> Result<()> {
        self.send(&json!({"type":"update","state":self.update}))
    }

    fn complete(
        &mut self,
        generation: u64,
        id: u64,
        result: Result<Outcome, Failure>,
    ) -> Result<()> {
        let result = result.and_then(|outcome| {
            if let Outcome::Command(command) = outcome {
                return Ok(Some(command));
            }
            if let Outcome::Preferences(prefs) = outcome {
                self.prefs = prefs;
                self.tray.language(prefs.language).map_err(Failure::other)?;
                self.tray
                    .update(self.service.as_ref(), &self.profiles)
                    .map_err(Failure::other)?;
                if let Some(page) = &self.page {
                    page.theme(prefs).map_err(Failure::other)?;
                }
            }
            Ok(None)
        });
        // A reopened webview starts its own sequence of request IDs.
        if generation == self.generation {
            match result {
                Ok(value) => self.send(&json!({"id":id,"value":value}))?,
                Err(error) => self.send(&json!({"id":id,"error":error}))?,
            }
        }
        Ok(())
    }

    fn handle(&mut self, action: Action, host: &Host) -> Result<()> {
        match action {
            Action::Open => self.open(host)?,
            Action::Settings => {
                self.settings = true;
                self.open(host)?;
            }
            Action::Page(generation, body) => {
                if self.generation == generation {
                    self.dispatch(&body)?;
                }
            }
            #[cfg(not(desktop_dev))]
            Action::ClientsChanged => {
                if self.service.is_some() {
                    self.refresh_clients();
                }
            }
            Action::Clients(request, clients) => {
                if self.service.is_some() && request == self.client_request {
                    self.tray.clients = clients;
                    self.tray.update(self.service.as_ref(), &self.profiles)?;
                }
            }
            Action::Launch(client) => {
                self.open(host)?;
                if self.service.is_none() {
                    return Ok(());
                }
                if let Some(page) = &self.page {
                    let choose = terminal::choose(client, &page.window);
                    let proxy = self.proxy.clone();
                    tokio::spawn(async move {
                        if let Err(error) = choose.await {
                            _ = proxy.send_event(Action::Error(error));
                        }
                    });
                }
            }
            Action::Switch(name) => {
                let proxy = self.proxy.clone();
                tokio::spawn(async move {
                    if let Err(error) = service::switch(name).await {
                        _ = proxy.send_event(Action::Error(Failure::other(error)));
                    }
                });
            }
            Action::Completed(generation, id, result) => self.complete(generation, id, result)?,
            Action::Service(update) => self.service(update)?,
            Action::DailyCheck => self.update.daily(&self.proxy),
            Action::UpdateState(state) => {
                self.update = state;
                self.update_state()?;
            }
            Action::Stream(generation, event) => {
                if generation == self.generation {
                    if let streams::Output::End { id } = event
                        && let Some(page) = &mut self.page
                    {
                        page.streams.finished(id);
                    }
                    self.send(&event)?;
                }
            }
            Action::Error(error) => {
                self.error = Some(error);
                self.tray.update(self.service.as_ref(), &self.profiles)?;
                self.open(host)?;
            }
            Action::Quit => self.close()?,
        }
        Ok(())
    }
}

/// On macOS, the app is in the Dock and the app switcher only while its window is open.
fn in_dock(_host: &Host, _visible: bool) {
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopWindowTargetExtMacOS};
        _host.set_activation_policy_at_runtime(if _visible {
            ActivationPolicy::Regular
        } else {
            ActivationPolicy::Accessory
        });
    }
}

fn main() -> Result<()> {
    let Some(listener) = instance::claim()? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let _guard = runtime.enter();
    let events = EventLoopBuilder::<Action>::with_user_event().build();
    let proxy = events.create_proxy();
    instance::listen(listener, proxy.clone())?;
    let mut desktop = None;
    events.run(move |event, host, flow| {
        *flow = ControlFlow::Wait;
        if matches!(event, Event::NewEvents(StartCause::Init)) {
            match Desktop::start(proxy.clone()) {
                Ok(mut app) => {
                    if std::env::args_os().any(|arg| arg == preferences::BACKGROUND) {
                        in_dock(host, false);
                    } else if let Err(error) = app.open(host) {
                        eprintln!("{error:#}");
                        *flow = ControlFlow::Exit;
                    }
                    desktop = Some(app);
                }
                Err(error) => {
                    eprintln!("{error:#}");
                    *flow = ControlFlow::Exit;
                }
            }
            return;
        }
        let Some(app) = &mut desktop else { return };
        let result = match event {
            Event::UserEvent(action) => {
                if matches!(action, Action::Quit) {
                    *flow = ControlFlow::Exit;
                }
                app.handle(action, host)
            }
            Event::Reopen { .. } => app.open(host),
            Event::WindowEvent {
                window_id, event, ..
            } => match app.page.as_ref().filter(|p| p.window.id() == window_id) {
                Some(_) if matches!(event, WindowEvent::CloseRequested) => {
                    in_dock(host, false);
                    app.close()
                }
                Some(page) if matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_)) => {
                    app.frame = Frame::capture(&page.window).or(app.frame);
                    Ok(())
                }
                Some(page) if matches!(event, WindowEvent::ThemeChanged(_)) => {
                    page.theme(app.prefs)
                }
                _ => Ok(()),
            },
            Event::LoopDestroyed => app.close(),
            _ => Ok(()),
        };
        if let Err(error) = result {
            eprintln!("{error:#}");
        }
    })
}
