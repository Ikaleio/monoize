use crate::{Action, Proxy, connection};
use anyhow::Result;
use http_body_util::BodyExt;
use hyper::body::Incoming;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tokio::{sync::mpsc, task::JoinHandle};
use wry::http::Request;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    Open { id: u64, path: String },
    Pull { id: u64 },
    Close { id: u64 },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Output {
    Head { id: u64, status: u16 },
    Chunk { id: u64, text: String },
    End { id: u64 },
}

struct Reader {
    credit: mpsc::Sender<()>,
    task: JoinHandle<()>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub struct Streams(HashMap<u64, Reader>);

impl Streams {
    pub fn handle(&mut self, input: Input, generation: u64, proxy: &Proxy) {
        match input {
            Input::Open { id, path } => {
                let proxy = proxy.clone();
                let (credit, rx) = mpsc::channel(1);
                let task = tokio::spawn(async move {
                    let send = |event| proxy.send_event(Action::Stream(generation, event)).is_ok();
                    let mut head = false;
                    let result = read(id, path, rx, |out| {
                        head |= matches!(out, Output::Head { .. });
                        send(out)
                    })
                    .await;
                    if result.is_err() && !head {
                        send(Output::Head { id, status: 503 });
                    }
                    send(Output::End { id });
                });
                self.0.insert(id, Reader { credit, task });
            }
            Input::Pull { id } => {
                if let Some(reader) = self.0.get(&id) {
                    _ = reader.credit.try_send(());
                } else {
                    _ = proxy.send_event(Action::Stream(generation, Output::End { id }));
                }
            }
            Input::Close { id } => {
                self.0.remove(&id);
            }
        }
    }

    pub fn finished(&mut self, id: u64) {
        self.0.remove(&id);
    }
}

async fn read(
    id: u64,
    path: String,
    mut credit: mpsc::Receiver<()>,
    mut send: impl FnMut(Output) -> bool,
) -> Result<()> {
    anyhow::ensure!(path.starts_with(connection::API), "Invalid dashboard path");
    let request = Request::get(path).body(Vec::new())?;
    let mut exchange = connection::start(request).await?;
    if !send(Output::Head {
        id,
        status: exchange.response.status().as_u16(),
    }) {
        return Ok(());
    }
    let body = exchange.response.body_mut();
    let mut pending = Vec::new();
    // The page grants exactly one chunk per ReadableStream.pull. Without a
    // credit Hyper's bounded receive buffer fills and the socket stops reading.
    while credit.recv().await.is_some() {
        let Some(text) = chunk(body, &mut pending).await? else {
            break;
        };
        if !send(Output::Chunk { id, text }) {
            break;
        }
    }
    Ok(())
}

async fn chunk(body: &mut Incoming, pending: &mut Vec<u8>) -> Result<Option<String>> {
    while let Some(frame) = body.frame().await {
        let Ok(data) = frame?.into_data() else {
            continue;
        };
        pending.extend_from_slice(&data);
        let split = match std::str::from_utf8(pending) {
            Ok(text) => text.len(),
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Err(error) => return Err(error.into()),
        };
        if split != 0 {
            let rest = pending.split_off(split);
            let bytes = std::mem::replace(pending, rest);
            return Ok(Some(String::from_utf8(bytes)?));
        }
    }
    Ok(None)
}
