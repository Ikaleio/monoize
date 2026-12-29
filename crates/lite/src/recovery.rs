use super::LiteRuntime;
use futures_util::{StreamExt, stream};
use monoize_core::{
    gateway::Gateway, handlers::channel_probe::prepare_channel_probe, monoize_routing::recovery::*,
};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

pub(super) async fn run(state: Gateway, lite: Arc<LiteRuntime>) {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if state.background_shutdown.load(Ordering::Acquire) {
            return;
        }
        let (revision, due) = due_keys(&state);
        if due.is_empty() {
            continue;
        }
        let snapshot = lite.snapshot();
        let settings = &snapshot.runtime_config;
        let jobs = build_probe_jobs(&due, &snapshot.providers, settings);
        let gateway = &state;
        stream::iter(jobs)
            .for_each_concurrent(8, |job| async move {
                if gateway.background_shutdown.load(Ordering::Acquire)
                    || !can_dispatch(gateway, revision, job.due)
                {
                    return;
                }
                let Ok(client) = gateway.http_clients.for_channel(&job.channel.egress()) else {
                    return;
                };
                let outcome = match prepare_channel_probe(
                    gateway,
                    &client,
                    job.provider,
                    job.channel,
                    job.probe,
                    settings,
                    job.stream,
                )
                .await
                {
                    Ok(probe) => probe.send(job.timeout_ms).await,
                    Err(e) => e.into_outcome(),
                };
                update_health(gateway, revision, &job, &outcome);
            })
            .await;
    }
}
