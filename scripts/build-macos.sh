#!/bin/bash
# Run from a native Apple Silicon or Intel shell with Xcode Command Line Tools.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -s)" == Darwin ]] || { echo 'Run on macOS' >&2; exit 1; }
arch="$(uname -m)"
case "$arch" in
  arm64) target=aarch64-apple-darwin ;;
  x86_64) target=x86_64-apple-darwin ;;
  *) echo "Unsupported CPU: $arch" >&2; exit 1 ;;
esac
[[ "$(rustc -vV | awk '/^host:/ {print $2}')" == "$target" ]] || {
  echo "Use the native Rust host: $target" >&2; exit 1
}
export MACOSX_DEPLOYMENT_TARGET=14.0
export SQLITE3_NO_PKG_CONFIG=1
export CARGO_TARGET_DIR="$PWD/target"
# Resolve macOS's /var alias once, before testing our no-symlinks policy.
TMPDIR="$(cd "${TMPDIR:-/tmp}" && pwd -P)/"
export TMPDIR
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build/home"$'\037'"--remap-path-prefix=$PWD=/build/trellis"
cargo fetch --locked --target "$target"
export CARGO_NET_OFFLINE=true
if [[ "${1:-}" == --test ]]; then
  RUST_TEST_NOCAPTURE=1 cargo run --locked --release -p xtask -- test
  export TRELLIS_TEST_BUNDLE=1
fi
cargo run --locked --release -p xtask -- dist "$CARGO_TARGET_DIR/macos"
