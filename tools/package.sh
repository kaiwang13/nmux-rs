#!/bin/sh
# Packs a built nmux for a release: OUTDIR/nmux-ASSET.tar.gz, holding nmux, its LICENSE and README, and its .sha256.
#
#   sh tools/package.sh TARGET ASSET OUTDIR       # e.g. x86_64-unknown-linux-musl linux-x64 dist
#
# The binary is the one `cargo build --release --target TARGET` left. ASSET is how install.sh names a machine: linux-x64,
# linux-arm64, darwin-x64 or darwin-arm64.
set -eu
[ $# -eq 3 ] || { echo "usage: sh tools/package.sh TARGET ASSET OUTDIR" >&2; exit 2; }
TARGET=$1 ASSET=$2 OUT=$3
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN=${CARGO_TARGET_DIR:-$ROOT/target}/$TARGET/release/nmux
[ -x "$BIN" ] || { echo "package: no $BIN; build it first" >&2; exit 1; }

mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
mkdir "$STAGE/nmux-$ASSET"
cp "$BIN" "$STAGE/nmux-$ASSET/nmux"
cp "$ROOT/LICENSE" "$ROOT/README.md" "$STAGE/nmux-$ASSET/"
( cd "$STAGE" && tar -czf "$OUT/nmux-$ASSET.tar.gz" "nmux-$ASSET" )
if command -v sha256sum >/dev/null 2>&1; then sum=$(sha256sum "$OUT/nmux-$ASSET.tar.gz" | cut -d' ' -f1)
else sum=$(shasum -a 256 "$OUT/nmux-$ASSET.tar.gz" | cut -d' ' -f1); fi
printf '%s  %s\n' "$sum" "nmux-$ASSET.tar.gz" > "$OUT/nmux-$ASSET.tar.gz.sha256"
echo "package: $OUT/nmux-$ASSET.tar.gz ($("$BIN" --version))"
