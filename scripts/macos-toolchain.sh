#!/usr/bin/env bash
set -euo pipefail

python3 -m venv "$RUNNER_TEMP/zig"
"$RUNNER_TEMP/zig/bin/pip" install --quiet --only-binary=:all: --require-hashes -r /dev/stdin <<'REQUIREMENTS'
cargo-zigbuild==0.25.1 --hash=sha256:629980ec64a07528b21e0493efe88780fe7faec40a473e25fcbfcff65261b76d
ziglang==0.17.1 --hash=sha256:ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54
REQUIREMENTS

scripts/macos-sdk.sh "$RUNNER_TEMP/macos-sdk"
echo "$RUNNER_TEMP/zig/bin" >> "$GITHUB_PATH"
{
  echo "SDKROOT=$RUNNER_TEMP/macos-sdk"
  echo "CMAKE=$GITHUB_WORKSPACE/scripts/macos-cmake.sh"
  # Without this, Zig targets macOS 15 and older systems reject the binary.
  echo "MACOSX_DEPLOYMENT_TARGET=11.0"
} >> "$GITHUB_ENV"
