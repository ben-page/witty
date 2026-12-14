#!/usr/bin/env bash
# Tests for thread_snap and thread_report in scripts/bench-idle-mem.sh. The script is never run: its two functions are
# loaded by name, so no window opens.
# Run: bash scripts/tests/bench-idle-mem.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"
STARTED=()
cleanup() {
  local p
  for p in "${STARTED[@]}"; do kill "$p" 2>/dev/null; wait "$p" 2>/dev/null; done
  rm -rf "$TMP"
}
trap cleanup EXIT
cd "$TMP" || exit 99
PASS=0; FAIL=0; FAILED=()

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }

eval "$(sed -n '/^thread_snap() {/,/^}/p' "$HERE/scripts/bench-idle-mem.sh")"
eval "$(sed -n '/^thread_report() {/,/^}/p' "$HERE/scripts/bench-idle-mem.sh")"
SNAP="$TMP/snap"; mkdir -p "$SNAP"

t_thread_snap_of_a_gone_process_prints_nothing() {
  local pid out
  true & pid=$!; wait "$pid"
  out="$(thread_snap "$pid" 2>&1)"
  [ -z "$out" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "want nothing, got: $out"
}

# A thread whose comm holds a bar: the snapshot keeps comm last, and the report rejoins it.
t_thread_report_keeps_a_comm_holding_a_bar() {
  local fifo="$TMP/hold" ready="$TMP/ready" pid line fd rd
  mkfifo "$fifo" "$ready"
  # Read-write opens never block. The background bash renames itself, says so, then blocks in builtin read.
  exec {fd}<>"$fifo" {rd}<>"$ready"
  bash -c 'printf "a|b" >/proc/$BASHPID/comm; echo ready >"$2"; read -r _ <"$1"' _ "$fifo" "$ready" &
  pid=$!; STARTED+=("$pid")
  if ! read -t 60 -r -u "$rd" _; then exec {rd}<&- {fd}<&-; bad "${FUNCNAME[0]}" "child not ready"; return; fi
  thread_snap "$pid" >"$SNAP/$pid.before"
  thread_snap "$pid" >"$SNAP/$pid.after"
  line="$(thread_report "$pid")"
  printf 'x\n' >&"$fd"
  exec {rd}<&- {fd}<&-
  wait "$pid" 2>/dev/null
  grep -qF "a|b[$pid]" <<<"$line" && grep -qE 'cpu [0-9.]+ ms' <<<"$line" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "got: $line"
}

for t in $(declare -F | awk '{print $3}' | grep '^t_'); do $t; done
echo "Passed: $PASS, Failed: $FAIL"
[ $FAIL -eq 0 ] || { printf 'failed: %s\n' "${FAILED[@]}"; exit 1; }
