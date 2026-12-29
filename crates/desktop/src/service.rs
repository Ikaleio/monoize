use crate::{Action, Proxy, connection};
use anyhow::{Result, ensure};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use http_body_util::BodyExt;
use monoize_control::{ClientKind, ClientState, SelectProfile};
pub use monoize_control::{Profile, Service};
use std::{path::PathBuf, time::Duration};
use wry::http::{Request, header};

pub enum Update {
    Status(Service),
    Profiles(Vec<Profile>),
    Offline,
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
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(4));
    }
}

async fn events(proxy: &Proxy, online: &mut Option<bool>, delay: &mut Duration) -> Result<()> {
    let request = Request::get("/api/dashboard/service/stream").body(Vec::new())?;
    let stream = connection::start(request).await?;
    ensure!(stream.response.status().is_success(), "Service unavailable");
    let mut events = stream.response.into_body().into_data_stream().eventsource();
    while let Some(event) = events.next().await {
        let event = event?;
        let update = match event.event.as_str() {
            "service" => Update::Status(serde_json::from_str(&event.data)?),
            "profiles" => Update::Profiles(serde_json::from_str(&event.data)?),
            _ => continue,
        };
        *online = Some(true);
        *delay = Duration::from_millis(250);
        if proxy.send_event(Action::Service(update)).is_err() {
            break;
        }
    }
    Ok(())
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

pub async fn file(client: Option<ClientKind>) -> Result<PathBuf> {
    let path = if client.is_some() {
        "/api/dashboard/clients"
    } else {
        "/api/dashboard/service"
    };
    let reply = connection::fetch(Request::get(path).body(Vec::new())?).await?;
    ensure!(reply.status().is_success(), "{}", reply.status());
    if let Some(client) = client {
        let clients: Vec<ClientState> = serde_json::from_slice(reply.body())?;
        return clients
            .into_iter()
            .find(|c| c.client == client)
            .map(|c| c.config_path.into())
            .ok_or_else(|| anyhow::anyhow!("Client settings unavailable"));
    }
    Ok(serde_json::from_slice::<Service>(reply.body())?.config_path)
}
