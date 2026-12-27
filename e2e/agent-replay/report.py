"""Build an offline report from measurement files, excluding request content."""

import argparse
import csv
import itertools
import json
import math
from pathlib import Path

MIB = 1 << 20


def pct(values):
    x = sorted(values)
    return (
        [round(x[math.ceil(len(x) * q) - 1] / 1000, 2) for q in (0.5, 0.9, 0.99)]
        if x
        else [None] * 3
    )


def resources(samples, record):
    def peak(field):
        observations = [float(row[field]) for row in samples if row.get(field)]
        return max(observations) if observations else None

    def mib(field):
        value = peak(field)
        return None if value is None else round(value / MIB, 2)

    summary = {
        "layout": record.get("layout", "legacy"),
        "http_503": record["errors"].get("http503", 0),
        "pressure_rejections": peak("rejected"),
        "prefix_misses": peak("prefix_misses"),
        "index_rejections": peak("index_rejections"),
        "pressure_samples": sum(row.get("pressure") == "1" for row in samples),
        "metrics_ok": sum(row.get("metrics_ok") == "1" for row in samples),
        "sample_count": len(samples),
        "inbound_http": sum(row.get("in") == "http" for row in record["rows"]),
        "inbound_mux": sum(row.get("in") == "mux" for row in record["rows"]),
        "inbound_codex": sum(row.get("in") == "codex" for row in record["rows"]),
        "inbound_warm": record.get("warmHubs"),
        "output_chunks": record["upstream"].get("output_chunks"),
        "input_images": sum(row["images"] for row in record["rows"]),
        "upstream_images": sum(
            record["upstream"].get(k, 0) for k in ("jpeg", "webp", "png", "jxl")
        ),
    }
    for field in (
        "direct",
        "overflow",
        "migration",
        "disk_peak",
        "spool_written",
        "prefix_bytes",
        "snapshot_bytes",
        "pool_bytes",
        "cgroup_working",
    ):
        summary[field + "_mib"] = mib(field)
    written = [peak(k) for k in ("direct", "overflow", "migration")]
    summary["payload_disk_mib"] = (
        round(sum(written) / MIB, 2) if None not in written else None
    )
    for label in ("inline", "disk", "unchanged", "miss"):
        key = "image_" + label
        summary[key] = peak(key)
    for field in ("pool_entries", "pool_evictions"):
        summary[field] = peak(field)
    for cache in ("http", "upstream"):
        hit, miss = peak(cache + "_hit"), peak(cache + "_miss")
        summary[cache + "_prefix_hit_pct"] = (
            round(100 * hit / (hit + miss), 2) if hit or miss else None
        )
    lookups = sum(
        summary["image_" + k] or 0 for k in ("inline", "disk", "unchanged", "miss")
    )
    summary["image_hit_pct"] = (
        round(100 * (lookups - summary["image_miss"]) / lookups, 2) if lookups else None
    )
    for timer in (
        "image_permit_wait",
        "image_memory_wait",
        "image_blocking_queue",
        "image_codec",
        "image_cache_write",
        "post_receive_prep",
        "responses_ws_first_frame",
        "health_lock",
        "affinity_lock",
        "runtime_schedule_lag",
    ):
        count = peak(timer + "_n")
        summary[timer + "_n"] = count
        summary[timer + "_mean_ms"] = (
            round(1000 * peak(timer + "_s") / count, 3) if count else None
        )
    for phase in (
        "to_mock_us",
        "at_mock_us",
        "from_mock_us",
        "mux_queue_us",
        "handshake_us",
    ):
        for i, pct in enumerate(("p50", "p90", "p99"), 1):
            summary[phase[:-3] + "_" + pct + "_ms"] = (
                round(record[phase][i] / 1000, 3) if phase in record else None
            )
    return summary


def summarize(path, version):
    record = json.loads(path.read_text())
    if "plans" not in record:
        raise ValueError(f"Missing result in {path}")
    sample = path.with_suffix(".csv")
    series = []
    samples = []
    if sample.exists():
        with sample.open() as f:
            for r in csv.DictReader(f):
                if not r.get("rss") or not r.get("io"):
                    continue
                samples.append(r)
                series.append(
                    [
                        round(int(r["ms"]) / 1000, 2),
                        *[
                            round(int(r[k]) / MIB, 2)
                            for k in (
                                "rss",
                                "cgroup",
                                "estimated",
                                "cache",
                                "work",
                                "spool",
                                "limit",
                                "target",
                            )
                        ],
                        *[int(r[k]) for k in ("pressure", "spills", "decodes")],
                        round(int(r["io"]) / MIB, 2),
                        int(r["cpuus"]),
                        round(float(r.get("disk_live") or 0) / MIB, 2),
                        round(float(r.get("prefix_bytes") or 0) / MIB, 2),
                        round(float(r.get("snapshot_bytes") or 0) / MIB, 2),
                    ]
                )
    peer = path.with_suffix(".peer")
    if path.stem == "direct":
        peer = path.with_suffix(".samples")
    cpu = []
    mem = []
    if peer.exists():
        lines = peer.read_text().splitlines()
        for i in range(0, len(lines) - 2, 3):
            if "usage_usec" in lines[i + 2]:
                cpu.append((int(lines[i]), int(lines[i + 2].split()[1])))
                mem.append(int(lines[i + 1]))
    peak = lambda i: max([s[i] for s in series], default=0)
    u = record["upstream"]
    # Include any drain overrun in throughput, and count all scheduled turns.
    window = max(record["secs"], record["elapsed"])
    planned = record["plans"]
    ok = record["ok"]
    name = path.stem
    elapsed = sum(max(0, b[0] - a[0]) for a, b in itertools.pairwise(series) if a[9])
    ws = u.get("ws", 0)
    http = u.get("http", 0)
    p50, p90, p99 = pct([r["ttfb"] for r in record["rows"] if not r["error"]])
    agent = [
        r["ttfb"] for r in record["rows"] if r["kind"] != "Clean" and not r["error"]
    ]
    clean = [
        r["ttfb"] for r in record["rows"] if r["kind"] == "Clean" and not r["error"]
    ]
    values = {
        "run": name,
        "version": version,
        "planned": planned,
        "sent": record["sent"],
        "ok": ok,
        "success_pct": round(ok * 100 / planned, 2) if planned else None,
        "seconds": round(window, 2),
        "planned_qps": round(planned / record["secs"], 3),
        "sent_qps": round(record["sent"] / window, 3),
        "ok_qps": round(ok / window, 3),
        "peak_inflight": record["peak"],
        "p50_ms": p50,
        "p90_ms": p90,
        "p99_ms": p99,
        "scheduled_delay_p99_ms": record.get("delay", [0, 0, 0, 0])[3] / 1000,
        "e2e_p99_ms": record.get("e2e", [0, 0, 0, 0])[3] / 1000,
        "peak_rss_mib": peak(1),
        "peak_cgroup_mib": peak(2),
        "target_mib": peak(8),
        "limit_mib": peak(7),
        "peak_cache_mib": peak(4),
        "peak_spool_mib": peak(6),
        "peak_work_mib": peak(5),
        "pressure_s": round(elapsed, 2),
        "spills": peak(10),
        "decodes": peak(11),
        "process_writes_mib": peak(12),
        "cpu_seconds": round(peak(13) / 1e6, 2),
        "peer_peak_mib": round(max(mem, default=0) / MIB, 2),
        "peer_cpu_seconds": round((cpu[-1][1] - cpu[0][1]) / 1e6, 2) if cpu else 0,
        "ws": ws,
        "http": http,
        "ws_pct": round(100 * ws / max(1, ws + http), 2),
        "warm": record.get("warm", {}).get("opened", 0),
        "channels": sum(k.startswith("channel") for k in u),
        "mux_peak": u.get("parallel", 0),
        "delta": u.get("delta", 0),
        "client_delta": record["followups"],
        "clean_delta": u.get("clean_delta", 0),
        "wrong_thread": u.get("wrong_thread", 0),
        "missed": record["missed"],
        "failures": planned - ok,
        "handshake_503": record["errors"].get("handshake503", 0),
        "timeouts": record["errors"].get("timeout", 0),
        "oom": record.get("state", {}).get("OOMKilled", False),
        **resources(samples, record),
    }
    for kind, durations in [("agent", agent), ("clean", clean)]:
        values.update(
            {
                kind + "_" + key + "_ms": v
                for key, v in zip(("p50", "p90", "p99"), pct(durations), strict=True)
            }
        )
    return {
        "m": values,
        "errors": record["errors"],
        "series": series,
        "detail": record["rows"] if record["clients"] == 1 else [],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", type=Path)
    parser.add_argument("--recheck", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    data = []
    for folder, label in [(args.runs, "initial"), (args.recheck, "recheck")]:
        if folder:
            for path in sorted(folder.glob("*.json")):
                data.append(summarize(path, label))
    write_report(data, args.output)


def write_report(data, output):
    output.mkdir(exist_ok=True, parents=True)
    if not data:
        raise SystemExit("No results found")
    with (output / "summary.csv").open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=list(data[0]["m"]))
        writer.writeheader()
        writer.writerows(d["m"] for d in data)
    payload = json.dumps(data, ensure_ascii=False, separators=(",", ":")).replace(
        "<", "\\u003c"
    )
    html = Path(__file__).with_name("report.html").read_text()
    (output / "index.html").write_text(html.replace("/*RESULTS*/[]", payload))
    print(f"{len(data)} runs in {output}")


if __name__ == "__main__":
    main()
