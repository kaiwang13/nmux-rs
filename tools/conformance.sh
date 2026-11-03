#!/bin/sh
# Runs Node's suites in ../nmux that take another implementation against this binary: the conformance suite, which runs the
# command, and the integration suites that start sessions through the SDK or run a holder of their own. This binary is the
# command (NMUX_BIN), the server (NMUX_SERVER_BIN) and the holder (NMUX_HOLDER_BIN). The few of their tests that look inside
# Node's own server or holder run Node's code. The arguments go to node --test, before the files. NMUX_TARGET builds and tests
# the binary for that target instead, as a release ships it: x86_64-unknown-linux-musl, say.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TARGET=${NMUX_TARGET:-}
cargo build --release --manifest-path "$ROOT/Cargo.toml" -p nmux ${TARGET:+--target "$TARGET"}
BIN=${CARGO_TARGET_DIR:-$ROOT/target}/${TARGET:+$TARGET/}release/nmux
cd "$ROOT/../nmux"
NMUX_BIN=$BIN NMUX_SERVER_BIN=$BIN NMUX_HOLDER_BIN=$BIN exec node --test "$@" test/conformance/*.test.js \
  test/integration/cli.test.js test/integration/history.test.js test/integration/managed.test.js \
  test/integration/flow.test.js test/integration/plain-session.test.js
