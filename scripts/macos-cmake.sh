#!/usr/bin/env bash
# CMake for the macOS build on Linux. Zig accepts libFuzzer flags but has no
# libFuzzer to link, so libjxl would fail on a fuzzer that Monoize never uses.
set -euo pipefail

if [[ "${1:-}" == "--build" ]]; then
  exec cmake "$@"
fi
exec cmake "$@" -DJPEGXL_ENABLE_FUZZERS=OFF
