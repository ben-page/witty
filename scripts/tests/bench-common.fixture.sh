#!/usr/bin/env bash
# Shared by bench-common.test.sh and bench-common-inputs.test.sh (sourced, not a suite): the temp dir and its cleanup,
# the counters, `inside`, and `scan`/`has` (own_pids as a benchmark runs it). The sourcing suite defines `t_*`
# functions and runs them.
#
# Safety: the whole run starts inside the temp directory, git stops there (GIT_CEILING_DIRECTORIES), and the paths
# a test builds go through `inside`, which aborts the run on one that is empty or outside it. Only processes a test
# started are signalled: the pids it records in STARTED (killed at exit), a signal probe's own process group, and what
# bench-common.sh's kill_own finds carrying the run's own BENCH_TAG. The signal probes run in their own TMPDIR and
# session. The process suite (bench-common.test.sh) stubs replace dbus-daemon (BENCH_DBUS_DAEMON) and jetty-server
# (JETTY_SERVER). The windowed scripts run only into a refusal (`require`, the tray guard, or preflight on a powersave
# governor file), with empty binaries and no display, before they start a server, a client or a reference tool, so
# nothing opens a window.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"
STARTED=()
cleanup() {
  local p
  for p in "${STARTED[@]}"; do kill "$p" 2>/dev/null; done
  rm -rf "$TMP"
}
trap cleanup EXIT
cd "$TMP" || exit 99
export GIT_CEILING_DIRECTORIES="$TMP"
PASS=0; FAIL=0; FAILED=()

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }
# Abort the whole run unless $1 is a non-empty path inside $TMP.
inside() { case "${1:-}" in "$TMP"/?*) ;; *) echo "ABORT: path '${1:-}' is empty or outside $TMP" >&2; exit 99 ;; esac; }

# scan TAG [COMM]: own_pids as bench-common.sh runs it for a benchmark tagged TAG; the first output line is the
# scanning subshell's own pid.
scan() {
  local tag=$1; shift; inside "$TMP/out"
  ( export BENCH_TAG="$tag"; BENCH_HEADLESS=1 OUT="$TMP/out"; source "$HERE/scripts/bench-common.sh"
    echo "$BASHPID"; own_pids "$@" )
}
has() { grep -qx "$1" <<<"$2"; }
