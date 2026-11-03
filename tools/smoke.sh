#!/bin/sh
# What a release binary must do on the machine it was built for, with nothing else installed: say its version, start a
# session, run a command in its shell and read back what it printed, keep it in the history and find it there, and stop it.
# Everything goes in a runtime directory of its own, which is removed after.
#
#   sh tools/smoke.sh path/to/nmux
set -eu
[ $# -eq 1 ] || { echo "usage: sh tools/smoke.sh NMUX" >&2; exit 2; }
NMUX=$1
RUN=$(mktemp -d "${TMPDIR:-/tmp}/nmux-smoke-XXXXXX")
export NMUX_RUNTIME_DIR="$RUN/run" NMUX_HISTORY_DIR="$RUN/history" NMUX_CONFIG="$RUN/config.json" XDG_CONFIG_HOME="$RUN/config" XDG_STATE_HOME="$RUN/state"
cleanup() { "$NMUX" stop --all >/dev/null 2>&1 || true; rm -rf "$RUN"; }
trap cleanup EXIT
fail() { echo "smoke: FAIL: $*" >&2; exit 1; }

"$NMUX" --version | grep -q '^nmux [0-9]' || fail "no version"
# a shell nmux marks the prompts of: zsh where there is one, as macOS has, whose bash (3.2) is older than its marks need
SHELL=$(command -v zsh || command -v bash) || fail "no zsh or bash, which run needs for its prompts"
export SHELL
"$NMUX" new smoke -d --keep >/dev/null || fail "new"
"$NMUX" ls | grep -q smoke || fail "ls does not list it"
"$NMUX" wait smoke --prompt --timeout 20s >/dev/null || fail "no prompt"
out=$("$NMUX" run smoke --timeout 20s -- echo smoke-said-this) || fail "run"
echo "$out" | grep -q smoke-said-this || fail "run printed: $out"
"$NMUX" send smoke -- 'echo sent-and-seen' >/dev/null || fail "send"
"$NMUX" wait smoke --text 'sent-and-seen' --timeout 20s >/dev/null || fail "wait"
"$NMUX" capture smoke | grep -q sent-and-seen || fail "capture"
"$NMUX" stop smoke >/dev/null || fail "stop"
"$NMUX" search smoke-said-this | grep -q smoke-said-this || fail "search"
echo "smoke: ok ($("$NMUX" --version))"
