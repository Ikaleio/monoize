#!/usr/bin/env python3
"""Create and verify native Monoize GitHub Release assets."""

from __future__ import annotations

import argparse
import base64
from dataclasses import dataclass
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tomllib
import zipfile


PROJECT_ROOT = Path(__file__).resolve().parents[1]
DOCUMENTS = ("LICENSE", "README.md", "README.zh-CN.md")
TARGETS = {
    "x86_64-unknown-linux-musl": ("tar.gz", ""),
    "aarch64-unknown-linux-musl": ("tar.gz", ""),
    "aarch64-apple-darwin": ("tar.gz", ""),
    "x86_64-pc-windows-msvc": ("zip", ".exe"),
}
DESKTOP_INSTALLERS = (
    "windows-x64-setup.exe",
    "macos-arm64.dmg",
    "linux-x64.deb",
    "linux-arm64.deb",
    "linux-x64.rpm",
    "linux-arm64.rpm",
)


@dataclass(frozen=True)
class Product:
    """Inputs to one family of native release archives."""

    name: str
    executable: str
    documents: tuple[str, ...]
    targets: dict[str, tuple[str, str]]

    def archive_name(self, tag: str, target: str) -> str:
        """Return the basename for a supported native target."""

        archive_format, _ = self.targets[target]
        return f"{self.name}-{tag}-{target}.{archive_format}"


PRODUCTS = {
    product.name: product
    for product in (
        Product("monoize", "monoize", DOCUMENTS, TARGETS),
        Product("monoize-lite", "monoize-lite", DOCUMENTS, TARGETS),
    )
}


class ReleasePackagingError(RuntimeError):
    """A release input or generated asset violates the release contract."""


def package_version(root: Path) -> str:
    """Return the Cargo package version from the selected project root."""

    manifest = root / "Cargo.toml"
    try:
        with manifest.open("rb") as handle:
            value = tomllib.load(handle)["workspace"]["package"]["version"]
    except (OSError, KeyError, tomllib.TOMLDecodeError) as error:
        raise ReleasePackagingError(f"cannot read package version from {manifest}: {error}") from error
    if not isinstance(value, str) or not value:
        raise ReleasePackagingError(f"invalid package version in {manifest}")
    return value


def validate_tag(root: Path, tag: str) -> str:
    """Require a release tag that exactly matches the Cargo package version."""

    version = package_version(root)
    expected = f"v{version}"
    if tag != expected:
        raise ReleasePackagingError(
            f"release tag {tag!r} does not match Cargo package version {version!r}; expected {expected!r}"
        )
    return version


def release_assets(tag: str) -> dict[str, dict[str, str]]:
    """Map each supported product and target to its exact release filename."""

    assets = {
        product.name: {target: product.archive_name(tag, target) for target in product.targets}
        for product in PRODUCTS.values()
    }
    assets["monoize-desktop"] = {
        installer: f"monoize-desktop-{tag}-{installer}" for installer in DESKTOP_INSTALLERS
    }
    return assets


def sha256_file(path: Path) -> str:
    """Compute a lowercase SHA-256 digest without loading the asset at once."""

    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _tar_info(name: str, mode: int, size: int = 0, is_directory: bool = False) -> tarfile.TarInfo:
    info = tarfile.TarInfo(name)
    info.type = tarfile.DIRTYPE if is_directory else tarfile.REGTYPE
    info.mode = mode
    info.size = size
    info.uid = 0
    info.gid = 0
    info.uname = ""
    info.gname = ""
    info.mtime = 0
    return info


def _write_tar_gz(archive: Path, root_name: str, files: tuple[tuple[Path, str, int], ...]) -> None:
    with archive.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode="w", format=tarfile.GNU_FORMAT) as bundle:
                bundle.addfile(_tar_info(f"{root_name}/", 0o755, is_directory=True))
                for source, basename, mode in files:
                    info = _tar_info(f"{root_name}/{basename}", mode, source.stat().st_size)
                    with source.open("rb") as handle:
                        bundle.addfile(info, handle)


def _zip_info(name: str, mode: int, is_directory: bool = False) -> zipfile.ZipInfo:
    info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
    info.create_system = 3
    file_type = 0o040000 if is_directory else 0o100000
    info.external_attr = (file_type | mode) << 16
    info.compress_type = zipfile.ZIP_STORED if is_directory else zipfile.ZIP_DEFLATED
    return info


def _write_zip(archive: Path, root_name: str, files: tuple[tuple[Path, str, int], ...]) -> None:
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as bundle:
        bundle.writestr(_zip_info(f"{root_name}/", 0o755, is_directory=True), b"")
        for source, basename, mode in files:
            bundle.writestr(_zip_info(f"{root_name}/{basename}", mode), source.read_bytes())


def package_release(
    root: Path, tag: str, product: Product, target: str, output_dir: Path
) -> tuple[Path, Path]:
    """Build one deterministic archive and its SHA-256 sidecar."""

    validate_tag(root, tag)
    if target not in product.targets:
        raise ReleasePackagingError(f"unsupported release target for {product.name}: {target}")
    archive_format, extension = product.targets[target]
    executable_name = product.executable + extension
    executable = root / "target" / target / "release" / executable_name
    documents = tuple(root / name for name in product.documents)
    for path in (executable, *documents):
        if not path.is_file():
            raise ReleasePackagingError(f"required release file does not exist: {path}")
    output_dir.mkdir(parents=True, exist_ok=True)

    basename = product.archive_name(tag, target)
    archive = output_dir / basename
    checksum = output_dir / f"{basename}.sha256"
    root_name = basename.removesuffix(f".{archive_format}")
    files = (
        (executable, executable_name, 0o755),
        *((document, document.name, 0o644) for document in documents),
    )

    if archive_format == "tar.gz":
        _write_tar_gz(archive, root_name, files)
    else:
        _write_zip(archive, root_name, files)

    checksum.write_text(f"{sha256_file(archive)}  {archive.name}\n", encoding="utf-8", newline="\n")
    return archive, checksum


def verify_release_directory(root: Path, tag: str, directory: Path) -> tuple[Path, ...]:
    """Verify a non-empty subset of the supported target assets."""

    validate_tag(root, tag)
    if not directory.is_dir():
        raise ReleasePackagingError(f"release asset directory does not exist: {directory}")

    entries = tuple(sorted(directory.iterdir(), key=lambda path: path.name))
    if not entries:
        raise ReleasePackagingError("release asset directory contains no supported target")
    if any(entry.is_symlink() or not entry.is_file() for entry in entries):
        raise ReleasePackagingError("release asset directory contains a non-file entry")

    actual = {entry.name for entry in entries}
    allowed = {name for targets in release_assets(tag).values() for name in targets.values()}
    additional = sorted(actual - allowed - {f"{name}.sha256" for name in allowed})
    if additional:
        raise ReleasePackagingError(
            f"release asset set contains unknown files; additional={additional!r}"
        )

    for name in sorted(allowed):
        archive = directory / name
        checksum = directory / f"{name}.sha256"
        if (name in actual) != (checksum.name in actual):
            raise ReleasePackagingError(f"release asset pair is incomplete for {name}")
        if name not in actual:
            continue
        if not archive.stat().st_size:
            raise ReleasePackagingError(f"empty release asset: {name}")
        expected_line = f"{sha256_file(archive)}  {name}\n"
        try:
            actual_line = checksum.read_text(encoding="utf-8")
        except (OSError, UnicodeError) as error:
            raise ReleasePackagingError(f"cannot read checksum file {checksum}: {error}") from error
        if actual_line != expected_line:
            raise ReleasePackagingError(f"checksum mismatch or malformed checksum file: {checksum}")

    return entries


def sign_manifest(root: Path, tag: str, directory: Path, output: Path, date: str) -> tuple[Path, Path]:
    """Sign only complete, verified asset pairs belonging to a stable release."""

    if not re.fullmatch(r"v\d+\.\d+\.\d+", tag):
        raise ReleasePackagingError("updates require a stable release tag")
    verify_release_directory(root, tag, directory)
    missing = sorted(name for targets in release_assets(tag).values()
                     for name in targets.values() if not (directory / name).is_file())
    if missing:
        raise ReleasePackagingError(f"stable releases require every asset; missing={missing!r}")
    products = {}
    for product, targets in release_assets(tag).items():
        present = {}
        for target, name in targets.items():
            path = directory / name
            if path.is_file():
                present[target] = {
                    "filename": name,
                    "size": path.stat().st_size,
                    "sha256": (directory / f"{name}.sha256").read_text()[:64],
                }
        products[product] = present
    manifest = {
        "version": tag[1:],
        "tag": tag,
        "date": date,
        "notes_url": f"https://github.com/Ikaleio/monoize/releases/tag/{tag}",
        "products": products,
    }
    output.mkdir(parents=True, exist_ok=True)
    body = output / "latest.json"
    signature = output / "latest.json.sig"
    body.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
    key = os.environ.pop("MONOIZE_UPDATE_KEY", "").encode()
    if not key:
        raise ReleasePackagingError("missing update signing key")
    public = (root / "crates/update/public-key.b64").read_text().strip()
    try:
        der = subprocess.run(
            ["openssl", "pkey", "-pubout", "-outform", "DER"], input=key,
            check=True, capture_output=True,
        ).stdout
        if der != bytes.fromhex("302a300506032b6570032100") + base64.b64decode(public, validate=True):
            raise ReleasePackagingError("signing key does not match the embedded Ed25519 public key")
        subprocess.run(
            ["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", "/dev/stdin",
             "-in", body, "-out", signature], input=key, check=True, capture_output=True,
        )
    except subprocess.CalledProcessError as error:
        raise ReleasePackagingError("cannot sign the update manifest") from error
    return body, signature


def _path(value: str) -> Path:
    return Path(value).resolve()


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=_path, default=PROJECT_ROOT, help=argparse.SUPPRESS)
    subparsers = parser.add_subparsers(dest="command", required=True)

    package = subparsers.add_parser("package", help="create one target archive and checksum")
    package.add_argument("--tag", required=True)
    package.add_argument("--product", required=True, choices=tuple(PRODUCTS))
    package.add_argument("--target", required=True, choices=tuple(TARGETS))
    package.add_argument("--output-dir", type=_path, required=True)

    verify = subparsers.add_parser("verify", help="verify the available release asset directory")
    verify.add_argument("--tag", required=True)
    verify.add_argument("--directory", type=_path, required=True)

    manifest = subparsers.add_parser("manifest", help="sign the verified stable update manifest")
    manifest.add_argument("--tag", required=True)
    manifest.add_argument("--directory", type=_path, required=True)
    manifest.add_argument("--output-dir", type=_path, required=True)
    manifest.add_argument("--date", required=True)

    validate = subparsers.add_parser("validate", help="validate the tag against Cargo.toml")
    validate.add_argument("--tag", required=True)
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    try:
        if args.command == "package":
            assets = package_release(
                args.root, args.tag, PRODUCTS[args.product], args.target, args.output_dir
            )
        elif args.command == "verify":
            assets = verify_release_directory(args.root, args.tag, args.directory)
        elif args.command == "manifest":
            assets = sign_manifest(args.root, args.tag, args.directory, args.output_dir, args.date)
        else:
            print(validate_tag(args.root, args.tag))
            return 0
    except ReleasePackagingError as error:
        print(f"release packaging error: {error}", file=sys.stderr)
        return 1

    for asset in assets:
        print(os.fspath(asset))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
