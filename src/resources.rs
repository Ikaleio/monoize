//! Process-wide resource planning shared by the CLI, node settings and both servers.
mod machine;
pub(crate) mod memory;

use crate::runtime_settings::Options;
use machine::MACHINE;
use serde::Serialize;

pub(crate) const MIB: usize = 1024 * 1024;
pub(crate) const REQUEST_LIMIT: usize = 1024 * MIB;

/// Effective thread counts, fixed for the life of a Tokio runtime.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Workers {
    pub worker_threads: usize,
    pub max_blocking_threads: usize,
}

impl Workers {
    /// Construct the runtime after resolving the node's configuration.
    pub fn build(self) -> std::io::Result<tokio::runtime::Runtime> {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(self.worker_threads)
            .max_blocking_threads(self.max_blocking_threads)
            .enable_all()
            .build()
    }
}

/// Effective limits. The saved options retain zero for automatic settings.
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct Plan {
    pub cpus: usize,
    pub machine_bytes: Option<usize>,
    pub memory_limit_bytes: usize,
    pub memory_target_bytes: usize,
    pub memory_low_bytes: usize,
    pub memory_recovery_secs: usize,
    #[serde(flatten)]
    pub workers: Workers,
    pub image_transform_max_concurrency: usize,
    pub image_transform_threads: usize,
    pub responses_ws_prefix_index_max_bytes: usize,
    pub prefix_cache_max_bytes: usize,
}

fn configured(value: usize, auto: usize) -> usize {
    if value == 0 { auto.max(1) } else { value }
}

impl Options {
    /// Resolve automatic settings against the local machine, never the dashboard host of a remote node.
    pub fn resources(&self) -> Plan {
        let cpus = MACHINE.cpus;
        let auto = MACHINE.memory.map_or(512 * MIB, |n| n - n / 4);
        let limit = configured(self.memory_limit_bytes, auto);
        let target = configured(self.memory_target_bytes, limit - limit / 4).min(limit);
        let workers = Workers {
            worker_threads: configured(
                self.worker_threads,
                MACHINE
                    .tokio_workers
                    .unwrap_or_else(|| cpus.min((limit / (64 * MIB)).clamp(2, 32))),
            ),
            max_blocking_threads: configured(
                self.max_blocking_threads,
                cpus.saturating_mul(4).min(limit / (16 * MIB)).clamp(4, 128),
            ),
        };
        let images = configured(
            self.image_transform_max_concurrency,
            // Leave roughly one fifth of the CPUs for parsing, routing and
            // stream forwarding when image-heavy conversations overlap.
            (cpus - cpus.div_ceil(5))
                .min(workers.max_blocking_threads)
                .min(limit / (64 * MIB))
                .clamp(1, 16),
        );
        Plan {
            cpus,
            machine_bytes: MACHINE.memory,
            memory_limit_bytes: limit,
            memory_target_bytes: target,
            memory_low_bytes: configured(self.memory_low_bytes, target - target / 8)
                .min(target.saturating_sub(1)),
            memory_recovery_secs: self.memory_recovery_secs,
            workers,
            image_transform_max_concurrency: images,
            image_transform_threads: configured(
                self.image_transform_threads,
                (cpus / images).clamp(1, 4),
            ),
            // A ceiling, not a reservation. Keep the historical floor on small
            // nodes and let larger nodes retain more long conversations.
            responses_ws_prefix_index_max_bytes: configured(
                self.responses_ws_prefix_index_max_bytes,
                (target / 32).clamp(64 * MIB, 2048 * MIB),
            )
            .min(target),
            prefix_cache_max_bytes: target / 2,
        }
    }

    pub(crate) fn validate_resources(&self) -> Result<(), String> {
        if !matches!(self.storage.as_str(), "auto" | "tempdir" | "memory") {
            return Err("storage must be auto, tempdir or memory".into());
        }
        if self.memory_limit_bytes != 0 && self.memory_target_bytes > self.memory_limit_bytes {
            return Err("memory_target must not exceed memory_limit".into());
        }
        if self.memory_low_bytes > 0
            && self.memory_target_bytes > 0
            && self.memory_low_bytes >= self.memory_target_bytes
        {
            return Err("memory_low must be below memory_target".into());
        }
        Ok(())
    }
}

pub(crate) fn parse_size(input: &str) -> Result<usize, String> {
    let value = input.trim().to_ascii_lowercase();
    if value == "auto" {
        return Ok(0);
    }
    let split = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    let (n, suffix) = value.split_at(split);
    let factor = match suffix.trim() {
        "" | "b" => 1,
        "kb" => 1000,
        "mb" => 1_000_000,
        "gb" => 1_000_000_000,
        "kib" => 1024,
        "mib" => MIB,
        "gib" => 1024 * MIB,
        _ => return Err("expected auto, bytes or a size such as 512MiB or 1GB".into()),
    };
    n.parse::<usize>()
        .ok()
        .and_then(|v| v.checked_mul(factor))
        .ok_or_else(|| "invalid byte size".to_string())
}
