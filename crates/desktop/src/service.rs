use crate::{
    Action, Proxy,
    commands::{ConfigFile, Failure},
    connection,
};
use anyhow::{Result, ensure};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use monoize_control::{ClientAppKind, ClientKind, ClientMode, ClientState, SelectProfile};
pub use monoize_control::{Profile, Service};
use std::{path::PathBuf, time::Duration};
use tokio::{sync::Notify, time::timeout};
use wry::http::{Request, header};

pub enum Update {
    Status(Box<Service>),
    Profiles(Vec<Profile>),
    Offline,
}

static RETRY: Notify = Notify::const_new();
static CONNECTED: Notify = Notify::const_new();

/// Ends the wait between two attempts, and returns when the window knows that the service runs.
pub async fn reconnect() {
    let connected = CONNECTED.notified();
    RETRY.notify_one();
    _ = timeout(Duration::from_secs(5), connected).await;
}

pub async fn watch(proxy: Proxy) {
    let initial = Duration::from_millis(250);
    let mut delay = initial;
    let mut online = None;
    loop {
        let _ = events(&proxy, &mut online, &mut delay).await;
        if online != Some(false) && proxy.send_event(Action::Service(Update::Offline)).is_err() {
            return;
        }
        // First show reconnecting after a disconnect. If the next connection
        // also fails, offer the install action again.
        online = if online == Some(true) {
            None
        } else {
            Some(false)
        };
        _ = timeout(delay, RETRY.notified()).await;
        delay = (delay * 2).min(Duration::from_secs(4));
    }
}

async fn events(proxy: &Proxy, online: &mut Option<bool>, delay: &mut Duration) -> Result<()> {
    let request = Request::get("/api/dashboard/service/stream").body(Vec::new())?;
    let stream = connection::start(request).await?;
    ensure!(stream.response.status().is_success(), "Service unavailable");
    let mut body = stream.response.into_body().into_data_stream();
    let mut pending = Vec::new();
    while let Some(chunk) = body.next().await {
        pending.extend_from_slice(&chunk?);
        while let Some(end) = pending.windows(2).position(|pair| pair == b"\n\n") {
            let update = parse(std::str::from_utf8(&pending[..end])?)?;
            pending.drain(..end + 2);
            let Some(update) = update else { continue };
            *online = Some(true);
            *delay = Duration::from_millis(250);
            if proxy.send_event(Action::Service(update)).is_err() {
                return Ok(());
            }
            CONNECTED.notify_waiters();
        }
    }
    Ok(())
}

/// Lite writes the name and the JSON of an event on one line each.
fn parse(event: &str) -> Result<Option<Update>> {
    let field = |name| event.lines().find_map(|line| line.strip_prefix(name));
    let data = field("data: ").unwrap_or_default();
    Ok(match field("event: ") {
        Some("service") => Some(Update::Status(serde_json::from_str(data)?)),
        Some("profiles") => Some(Update::Profiles(serde_json::from_str(data)?)),
        _ => None,
    })
}

pub async fn switch(name: Option<String>) -> Result<()> {
    let body = serde_json::to_vec(&SelectProfile { name })?;
    let request = Request::put("/api/dashboard/service/profile")
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)?;
    let reply = connection::fetch(request).await?;
    ensure!(
        reply.status().is_success(),
        "{}: {}",
        reply.status(),
        String::from_utf8_lossy(reply.body())
    );
    Ok(())
}

async fn clients() -> Result<Vec<ClientState>, Failure> {
    let request = Request::get("/api/dashboard/clients")
        .body(Vec::new())
        .map_err(Failure::other)?;
    let reply = connection::fetch(request).await.map_err(Failure::offline)?;
    if !reply.status().is_success() {
        return Err(Failure::other(reply.status()));
    }
    serde_json::from_slice(reply.body()).map_err(Failure::other)
}

pub fn refresh_clients(proxy: Proxy, request: u64) {
    tokio::spawn(async move {
        if let Ok(clients) = clients().await {
            let installed = clients
                .into_iter()
                .filter(|client| {
                    client
                        .apps
                        .iter()
                        .any(|app| app.kind == ClientAppKind::Cli && app.launchable)
                        && (client.client != ClientKind::Fx
                            || matches!(
                                client.active,
                                Some(ClientMode::Beside | ClientMode::Default)
                            ))
                })
                .map(|c| (c.client, c.name))
                .collect();
            _ = proxy.send_event(Action::Clients(request, installed));
        }
    });
}

pub async fn file(file: ConfigFile) -> Result<PathBuf, Failure> {
    if let ConfigFile::Client { client, path } = file {
        // Never open an arbitrary page-supplied path, including a stale preview.
        let listed = clients()
            .await?
            .into_iter()
            .find(|item| item.client == client)
            .is_some_and(|item| {
                item.export_path.as_deref() == Some(&path)
                    || item.files.iter().any(|file| file.path == path)
            });
        if !listed {
            return Err(Failure::other("File no longer listed for this client"));
        }
        return Ok(path.into());
    }
    let request = Request::get("/api/dashboard/service")
        .body(Vec::new())
        .map_err(Failure::other)?;
    let reply = connection::fetch(request).await.map_err(Failure::offline)?;
    if !reply.status().is_success() {
        return Err(Failure::other(reply.status()));
    }
    Ok(serde_json::from_slice::<Service>(reply.body())
        .map_err(Failure::other)?
        .config_path)
}
