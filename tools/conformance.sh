#!/bin/sh
# Runs the conformance suite in ../nmux against this binary. Anything after the first argument goes to node --test.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cargo build --release --manifest-path "$ROOT/Cargo.toml" -p nmux
BIN=${CARGO_TARGET_DIR:-$ROOT/target}/release/nmux
cd "$ROOT/../nmux"
NMUX_BIN=$BIN exec node --test "$@" test/conformance/*.test.js
