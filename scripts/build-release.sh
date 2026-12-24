#!/usr/bin/env bash
# Build a Linux arm64 release for Aquifer without shipping it.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
sha=$(git rev-parse HEAD)
export XTRACKR_BUILD_SHA=$sha
cargo zigbuild --release --target aarch64-unknown-linux-gnu.2.35 -p xtrackr --bin xtrackr
bin=target/aarch64-unknown-linux-gnu/release/xtrackr
release_dir=target/aquifer-release
mkdir -p "$release_dir"
install -m 755 "$bin" "$release_dir/xtrackr"
