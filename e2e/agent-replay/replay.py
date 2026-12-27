"""Run the gateway and its load generator in a private Docker network namespace."""

import argparse
import contextlib
import json
import os
import signal
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

from topology import configure

HERE = Path(__file__).resolve().parent
MACHINES = {
    "XS": (1, "512m", 5),
    "S": (2, "2g", 20),
    "M": (4, "8g", 40),
    "L": (6, "12g", 100),
    "XL": (12, "32g", 512),
}
MODES = ("lite", "serve")
IMAGE = "debian:bookworm-slim"
# The load generator with the mock upstream needs this many cores to stay out of its own way.
PEER_CPUS = 2


def docker(*args, **kwargs):
    return subprocess.run(
        ["docker", *map(str, args)],
        check=True,
        capture_output=True,
        text=True,
        **kwargs,
    ).stdout.strip()


def mount(source, dest):
    return ["--mount", f"type=bind,src={source.resolve()},dst=/{dest},readonly"]


def build(work, binary):
    arch = docker("info", "--format", "{{.Architecture}}")
    goarch = {"aarch64": "arm64", "x86_64": "amd64"}.get(arch, arch)
    env = dict(os.environ, CGO_ENABLED="0", GOOS="linux", GOARCH=goarch)
    driver = work / "driver"
    subprocess.run(
        ["go", "build", "-o", driver, "."], cwd=HERE / "driver", env=env, check=True
    )
    ca = next(
        (
            Path(p)
            for p in [
                os.getenv("SSL_CERT_FILE", ""),
                "/etc/ssl/cert.pem",
                "/etc/ssl/certs/ca-certificates.crt",
            ]
            if Path(p).is_file()
        ),
        None,
    )
    if not ca:
        raise SystemExit("Set SSL_CERT_FILE to a trusted CA bundle")
    return [
        *mount(binary, "gateway"),
        *mount(driver, "go"),
        *mount(ca, "ca.pem"),
        "-e",
        "SSL_CERT_FILE=/ca.pem",
        "-e",
        "MONOIZE_LISTEN=127.0.0.1:8181",
        "-e",
        "RUST_LOG=warn",
        "-w",
        "/app",
    ]


def split_cpus(machine):
    """Core sets of the gateway and of its peer, or none when the host has too few cores."""
    cpu, total = MACHINES[machine][0], int(docker("info", "--format", "{{.NCPU}}"))
    if total - cpu < PEER_CPUS:
        print(
            f"{machine} takes {cpu} of {total} cores. The gateway and the load generator "
            "share them, so latency includes their contention.",
            file=sys.stderr,
        )
        return None
    return f"0-{cpu - 1}", f"{cpu}-{total - 1}"


@contextlib.contextmanager
def container(args, command):
    name = "agent-replay-" + uuid.uuid4().hex[:14]
    docker(
        "run",
        "-d",
        "--name",
        name,
        "--ulimit",
        "nofile=65536:65536",
        "--log-opt",
        "max-size=2m",
        "--log-opt",
        "max-file=1",
        *args,
        IMAGE,
        *command,
    )
    try:
        yield name
    finally:
        docker("rm", "-f", name)


def seed(work, common):
    # Wait for migrations to finish and close the SQLite WAL before taking a copy.
    db = work / "base.db"
    with container(["--network", "none", *common], ["/gateway", "serve"]) as node:
        docker("exec", node, "/go", "ready")
        docker("stop", "-t", "30", node)
        docker("cp", f"{node}:/app/data/.", str(work / "seed"))
    import sqlite3

    with sqlite3.connect(work / "seed/monoize.db") as src, sqlite3.connect(db) as dst:
        src.backup(dst)
    return db


@contextlib.contextmanager
def monitor(command, path):
    with path.open("w") as out:
        proc = subprocess.Popen(
            ["docker", "exec", *command], stdout=out, stderr=subprocess.DEVNULL
        )
        try:
            yield
        finally:
            proc.terminate()
            proc.wait(timeout=5)


def targets(args, machine, mode, common, cfg, peer, cores):
    cpu, ram, disk = MACHINES[machine]
    limits = ["--cpus", str(cpu), "--memory", ram, "--memory-swap", ram]
    if cores:
        limits += ["--cpuset-cpus", cores[0]]
    if not args.no_storage_opt:
        limits += ["--storage-opt", f"size={disk}G"]
    command = ["/gateway", "lite", "-c", "/cfg/lite.toml", "--log-format", "json"]
    if mode == "serve":
        command = [
            "sh",
            "-ec",
            "mkdir -p data; cp /cfg/base.db data/monoize.db; exec /gateway serve",
        ]
    return container(
        ["--network", f"container:{peer}", *limits, *common, *mount(cfg, "cfg")],
        command,
    )


def run_case(args, work, common, cfg, machine, mode, count, case):
    flavor = "off" if args.no_compress else "on"
    name = f"{mode}-{machine}-{flavor}-{count}" + ("" if case == "mix" else f"-{case}")
    if args.layout != "legacy":
        name += "-" + args.layout
    if args.arrivals == "burst":
        name += "-burst"
    folder = args.output
    dest = folder / (name + ".json")
    if dest.exists():
        raise SystemExit(f"Select a fresh output directory. Found {dest}")
    seconds = args.seconds or {4: 60, 32: 40, 256: 30, 4096: 30}.get(count, 30)
    if case == "long":
        steps = json.loads((args.data / "paths.json").read_text())["4999"]
        seconds = args.seconds or int(len(steps) * 60 / (args.qpm or 8) + 0.99)
    print(name, seconds, "seconds", flush=True)
    cores = split_cpus(machine)
    peer_args = [
        "--network",
        "none",
        "--memory",
        "2500m",
        "--memory-swap",
        "2500m",
        "-e",
        "GOMEMLIMIT=1450MiB",
        "-e",
        f"REPLAY_LAYOUT={args.layout}",
        "-e",
        f"REPLAY_CHUNKS={args.chunks}",
        "-e",
        f"REPLAY_INTERVAL_MS={args.interval_ms}",
        "-e",
        f"REPLAY_ARRIVALS={args.arrivals}",
        *(["--cpuset-cpus", cores[1]] if cores else []),
        *mount(work / "driver", "go"),
    ]
    for item in ("requests", "variants", "paths.json"):
        peer_args.extend(mount(args.data / item, item))
    with contextlib.ExitStack() as stack:
        peer = stack.enter_context(container(peer_args, ["/go", "mock"]))
        if case != "direct":
            node = stack.enter_context(
                targets(args, machine, mode, common, cfg, peer, cores)
            )
            docker("exec", node, "/go", "ready")
            stack.enter_context(
                monitor([node, "/go", "monitor"], folder / (name + ".csv"))
            )
        stack.enter_context(
            monitor(
                [
                    peer,
                    "sh",
                    "-c",
                    "while :; do date +%s; cat /sys/fs/cgroup/memory.current; head -1 /sys/fs/cgroup/cpu.stat; sleep .75; done",
                ],
                folder / (name + ".peer"),
            )
        )
        time.sleep(1)
        result = json.loads(
            docker(
                "exec",
                peer,
                "/go",
                "run",
                count,
                seconds,
                case,
                args.qpm,
                timeout=seconds + 90,
            )
        )
        result["chunks"] = args.chunks
        result["interval_ms"] = args.interval_ms
        result["arrivals"] = args.arrivals
        result["cores"] = cores
        if case != "direct":
            time.sleep(4)
            state = json.loads(docker("inspect", node, "-f", "{{json .State}}"))
            result["state"] = {
                k: state[k] for k in ["Running", "OOMKilled", "ExitCode"]
            }
            if state["Running"]:
                result["memevents"] = docker(
                    "exec", node, "cat", "/sys/fs/cgroup/memory.events"
                )
        dest.write_text(json.dumps(result, separators=(",", ":")))
        print(
            result["ok"],
            "/",
            result["plans"],
            "TTFB µs",
            result.get("ttfb"),
            flush=True,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--binary",
        type=Path,
        required=True,
        help="Linux Monoize binary for the Docker host architecture",
    )
    parser.add_argument("--data", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--machines", choices=MACHINES, nargs="+", default=["S"])
    parser.add_argument("--modes", choices=MODES, nargs="+", default=["lite"])
    parser.add_argument(
        "--clients", type=int, choices=[4, 16, 32, 256, 4096], nargs="+", default=[4]
    )
    parser.add_argument("--seconds", type=int)
    parser.add_argument(
        "--qpm",
        type=int,
        choices=[6, 7, 8],
        default=0,
        help="Default distributes lanes over 6, 7 and 8",
    )
    parser.add_argument("--case", choices=["mix", "direct", "long"], default="mix")
    parser.add_argument("--no-compress", action="store_true")
    parser.add_argument(
        "--no-storage-opt",
        action="store_true",
        help="For engines lacking writable layer quotas",
    )
    parser.add_argument(
        "--settings", type=Path, help="Shared resource overrides as JSON"
    )
    parser.add_argument(
        "--layout", choices=["legacy", "entry", "exit"], default="legacy"
    )
    parser.add_argument(
        "--chunks",
        type=int,
        default=8,
        help="1 replays terminal-only agents, higher values pace text deltas",
    )
    parser.add_argument("--interval-ms", type=int, default=10)
    parser.add_argument(
        "--arrivals",
        choices=["even", "burst"],
        default="even",
        help="burst lets the three rates collide, for up to three times the average load",
    )
    args = parser.parse_args()
    if not 1 <= args.chunks <= 128 or not 0 <= args.interval_ms <= 1000:
        parser.error("use 1–128 chunks and 0–1000 ms spacing")
    if args.chunks * args.interval_ms >= 11000:
        parser.error("keep the output below the client timeout")
    if args.seconds is not None and args.seconds < 1:
        parser.error("seconds must be positive")
    os.umask(0o077)
    args.output.mkdir(exist_ok=True, parents=True)
    settings = json.loads(args.settings.read_text()) if args.settings else {}
    with tempfile.TemporaryDirectory(prefix="monoize-bench-") as tmp:
        work = Path(tmp)
        common = build(work, args.binary)
        db = (
            seed(work, common)
            if "serve" in args.modes and args.case != "direct"
            else None
        )
        configure(work / "config", not args.no_compress, db, settings, args.layout)
        modes = args.modes[:1] if args.case == "direct" else args.modes
        machines = args.machines[:1] if args.case == "direct" else args.machines
        for machine in machines:
            for mode in modes:
                if machine == "XS" and mode == "serve":
                    continue
                for clients in [1] if args.case == "long" else args.clients:
                    run_case(
                        args,
                        work,
                        common,
                        work / "config",
                        machine,
                        mode,
                        clients,
                        args.case,
                    )


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    main()
