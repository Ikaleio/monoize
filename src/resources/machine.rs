use std::sync::LazyLock;

pub(super) struct Machine {
    pub cpus: usize,
    pub memory: Option<usize>,
    pub tokio_workers: Option<usize>,
    #[cfg(target_os = "linux")]
    group: Option<Cgroup>,
}

pub(super) static MACHINE: LazyLock<Machine> = LazyLock::new(|| {
    #[cfg(target_os = "linux")]
    let (total, group) = memory();
    #[cfg(not(target_os = "linux"))]
    let total = memory();
    Machine {
        cpus: std::thread::available_parallelism().map_or(2, usize::from),
        memory: total.filter(|&bytes| bytes > 0),
        #[cfg(target_os = "linux")]
        group,
        tokio_workers: std::env::var("TOKIO_WORKER_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|n| (1..=1024).contains(n)),
    }
});

#[cfg(target_os = "macos")]
fn memory() -> Option<usize> {
    let output = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()?;
    std::str::from_utf8(&output.stdout)
        .ok()?
        .trim()
        .parse()
        .ok()
}

#[cfg(target_os = "linux")]
struct Cgroup {
    dir: std::path::PathBuf,
    limit: usize,
    v2: bool,
}

#[cfg(target_os = "linux")]
fn memory() -> (Option<usize>, Option<Cgroup>) {
    use std::{fs::read_to_string, path::Path};

    let host = read_to_string("/proc/meminfo").ok().and_then(|text| {
        let kb = text.lines().find_map(|s| s.strip_prefix("MemTotal:"))?;
        kb.split_whitespace()
            .next()?
            .parse::<usize>()
            .ok()?
            .checked_mul(1024)
    });
    let mut group_limit: Option<Cgroup> = None;
    // A delegated group may be unlimited while its parent has a finite cap.
    let groups = read_to_string("/proc/self/cgroup").unwrap_or_default();
    for (root, file, v2) in [
        ("/sys/fs/cgroup", "memory.max", true),
        ("/sys/fs/cgroup/memory", "memory.limit_in_bytes", false),
    ] {
        let group = groups
            .lines()
            .find_map(|line| {
                let mut parts = line.splitn(3, ':');
                parts.next()?;
                let names = parts.next()?;
                let matches = if v2 {
                    names.is_empty()
                } else {
                    names.split(',').any(|s| s == "memory")
                };
                matches.then(|| parts.next()).flatten()
            })
            .unwrap_or("/");
        let root = Path::new(root);
        let mut dir = root.to_owned();
        for part in Path::new(group).components() {
            if let std::path::Component::Normal(name) = part {
                dir.push(name);
            }
        }
        for path in dir.ancestors().take_while(|path| path.starts_with(root)) {
            if let Some(bytes) = read_to_string(path.join(file))
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok())
                .filter(|&bytes| bytes > 0 && (bytes as u64) < (1u64 << 60))
                && group_limit.as_ref().is_none_or(|old| bytes < old.limit)
            {
                group_limit = Some(Cgroup {
                    dir: path.to_owned(),
                    limit: bytes,
                    v2,
                });
            }
        }
    }
    let limit = group_limit
        .as_ref()
        .map_or(host, |g| Some(host.map_or(g.limit, |n| n.min(g.limit))));
    (limit, group_limit)
}

// Cgroup usage includes kernel allocations and other charged pages invisible to RSS.
// Clean inactive file pages are reclaimable, unlike anonymous or dirty memory.
#[cfg(target_os = "linux")]
pub(super) fn group_usage() -> Option<(usize, usize)> {
    use std::fs::read_to_string;
    let group = MACHINE.group.as_ref()?;
    let file = if group.v2 {
        "memory.current"
    } else {
        "memory.usage_in_bytes"
    };
    let total = read_to_string(group.dir.join(file))
        .ok()?
        .trim()
        .parse::<usize>()
        .ok()?;
    let stats = read_to_string(group.dir.join("memory.stat")).unwrap_or_default();
    let counter = |key: &str| -> Option<usize> {
        stats.lines().find_map(|line| {
            let (name, n) = line.split_once(' ')?;
            (name == key).then(|| n.parse().ok())?
        })
    };
    let value = |key| counter(key).unwrap_or_default();
    // A huge page stays charged after the process gave a part of it back. The kernel splits it once
    // the group needs memory, and no counter shows it until then.
    let counted = ["anon", "file", "kernel", "sock"].map(counter);
    let counted = counted.into_iter().sum::<Option<usize>>();
    let total = counted.map_or(total, |counted| total.min(counted));
    let inactive = if group.v2 {
        value("inactive_file")
    } else {
        value("total_inactive_file")
    };
    let dirty = if group.v2 {
        value("file_dirty")
    } else {
        value("total_dirty")
    };
    Some((total, total.saturating_sub(inactive.saturating_sub(dirty))))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn group_usage() -> Option<(usize, usize)> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn memory() -> Option<usize> {
    None
}
