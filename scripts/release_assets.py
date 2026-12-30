#!/usr/bin/env python3
"""Bind release inputs to the IDs and SHA-256 outputs of their producing jobs."""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import zipfile

from package_release import (
    PROJECT_ROOT, PRODUCTS, ReleasePackagingError, release_assets, sha256_file,
    validate_tag, verify_release_directory,
)

# Names here are job IDs, not artifact names. A build cannot claim a sibling job's outputs.
PLATFORMS = {
    "linux-x64": ("x86_64-unknown-linux-musl", "linux-x64"),
    "linux-arm64": ("aarch64-unknown-linux-musl", "linux-arm64"),
    "macos-arm64": ("aarch64-apple-darwin", "darwin-arm64"),
    "windows": ("x86_64-pc-windows-msvc", "win32-x64"),
}


def expected(tag, kind):
    """Allowed file paths per producer, including sidecars and npm package subdirectories."""
    names = release_assets(tag)
    version = tag[1:]
    if kind == "npm-set":
        return {"package-npm": {
            f"{product}/{product}-{version}{suffix}.tgz"
            for product in PRODUCTS
            for suffix in ["", *(f"-{platform}" for _, platform in PLATFORMS.values())]
        }}
    jobs = {}
    for platform, (target, suffix) in PLATFORMS.items():
        if kind == "npm":
            jobs[f"build-{platform}"] = {
                f"{product}/{product}-{version}-{suffix}.tgz" for product in PRODUCTS
            }
            continue
        files = {names[product][target] for product in PRODUCTS}
        jobs[f"build-{platform}"] = files | {name + ".sha256" for name in files}
        desktop = "windows-x64" if platform == "windows" else platform
        files = {
            name for installer, name in names["monoize-desktop"].items()
            if installer.startswith(desktop)
        }
        jobs[f"desktop-{desktop}"] = files | {name + ".sha256" for name in files}
    return jobs


def hashes(directory):
    """Hash regular files without following links out of the staging area."""
    result = {}
    for path in directory.rglob("*"):
        if path.is_symlink() or not (path.is_dir() or path.is_file()):
            raise ReleasePackagingError(f"invalid artifact entry: {path}")
        if path.is_file():
            result[path.relative_to(directory).as_posix()] = sha256_file(path)
    if not result:
        raise ReleasePackagingError(f"no files: {directory}")
    return result


def record(directory, artifact_id):
    """Emit an immutable artifact ID and its contents for a reusable build's outputs."""
    return {"artifact_id": artifact_id, "hashes": hashes(directory)}


def sources(tag, kind, complete):
    """Only trust the workflow's dependency graph, never a list of artifacts in the run."""
    allowed = expected(tag, kind)
    if "BUILD_JOBS" in os.environ:
        jobs = json.loads(os.environ["BUILD_JOBS"])
        key = "npm" if kind == "npm" else "assets"
        records = {
            job: json.loads(value)
            for job in allowed
            if (value := jobs.get(job, {}).get("outputs", {}).get(key))
        }
    else:
        records = json.loads(os.environ["ASSET_SOURCES"])
    if not records or set(records) - allowed.keys() or (complete and records.keys() != allowed.keys()):
        raise ReleasePackagingError("missing or unknown release producer")
    for job, record in records.items():
        if not re.fullmatch(r"[1-9][0-9]*", str(record["artifact_id"])):
            raise ReleasePackagingError(f"invalid artifact id for {job}")
        files = set(record["hashes"])
        if not files or files - allowed[job] or (complete and files != allowed[job]):
            raise ReleasePackagingError(f"wrong asset set for {job}: {sorted(files)}")
    return records


def download(record, directory):
    """Fetch by ID; reject unexpected names and duplicates before extracting anything."""
    url = f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/artifacts/{record['artifact_id']}/zip"
    with tempfile.TemporaryFile() as archive:
        subprocess.run(["gh", "api", url], stdout=archive, check=True)
        with zipfile.ZipFile(archive) as bundle:
            entries = [member for member in bundle.infolist() if not member.is_dir()]
            if sorted(item.filename for item in entries) != sorted(record["hashes"]):
                raise ReleasePackagingError(f"unexpected files in {url}")
            for member in entries:
                path = directory / member.filename
                path.parent.mkdir(parents=True, exist_ok=True)
                with bundle.open(member) as src, path.open("xb") as dest:
                    shutil.copyfileobj(src, dest, 1024 * 1024)
                if sha256_file(path) != record["hashes"][member.filename]:
                    raise ReleasePackagingError(f"asset differs from build output: {path}")


def collect(tag, kind, directory, complete):
    """Only publish records that were verified against each corresponding build."""
    validate_tag(PROJECT_ROOT, tag)
    records = sources(tag, kind, complete)
    for record in records.values():
        download(record, directory)
    if kind == "release":
        verify_release_directory(PROJECT_ROOT, tag, directory)
    return records


def check_draft(tag, release_id, complete, signed):
    """Recheck GitHub's server-side digests immediately before making the draft public."""
    endpoint = f"repos/{os.environ['GITHUB_REPOSITORY']}/releases/{int(release_id)}"
    release = json.loads(subprocess.check_output(["gh", "api", endpoint]))
    if not release["draft"] or release["tag_name"] != tag:
        raise ReleasePackagingError("the expected release is no longer a draft for this tag")
    wanted = {}
    for record in sources(tag, "release", complete).values():
        wanted.update(record["hashes"])
    if signed:
        metadata = json.loads(os.environ["SIGNED_HASHES"])
        if metadata.keys() != {"latest.json", "latest.json.sig"}:
            raise ReleasePackagingError("missing signed metadata")
        wanted.update(metadata)
    actual = {asset["name"]: asset.get("digest") for asset in release["assets"]}
    for name, digest in wanted.items():
        if actual.get(name) != f"sha256:{digest}":
            raise ReleasePackagingError(f"missing or altered draft asset: {name}")
    extra = set(actual) - wanted.keys()
    # A retry may find one or both files uploaded by an earlier signing attempt.
    if not signed and complete:
        extra -= {"latest.json", "latest.json.sig"}
    if extra:
        raise ReleasePackagingError(f"unexpected draft assets: {sorted(extra)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subs = parser.add_subparsers(dest="command", required=True)
    build = subs.add_parser("record")
    build.add_argument("--artifact-id", required=True)
    build.add_argument("--directory", required=True, type=Path)
    for name in ["collect", "check-draft"]:
        step = subs.add_parser(name)
        step.add_argument("--tag", required=True)
        step.add_argument("--complete", action="store_true")
        if name == "collect":
            step.add_argument("--directory", required=True, type=Path)
            step.add_argument("--kind", choices=("release", "npm", "npm-set"), default="release")
        else:
            step.add_argument("--release-id", required=True)
            step.add_argument("--signed", action="store_true")
    args = parser.parse_args()
    if args.command == "check-draft":
        check_draft(args.tag, args.release_id, args.complete, args.signed)
        return
    if args.command == "record":
        result = record(args.directory, args.artifact_id)
    else:
        result = collect(args.tag, args.kind, args.directory, args.complete)
    print(json.dumps(result, separators=(",", ":")))


if __name__ == "__main__":
    main()
