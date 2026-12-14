#!/usr/bin/env bash
# Tests for thread_snap, thread_report and seed_tray_hints in scripts/bench-idle-mem.sh, loaded by name, and for its refusals. The script
# runs only in a throwaway repo whose binaries are empty, non-executable files, with no display and a powersave
# governor file, so it refuses before it starts any process and no window can open.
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

# A thread that exits between the directory check and the reads leaves `tid|||comm`: it has no CPU reading, so it
# is left out of the report (it would show a negative CPU).
t_thread_report_skips_a_thread_with_no_reading() {
  local pid=999999 out
  printf '1|1000000|5|keep\n2|2000000|5|gone\n' >"$SNAP/$pid.before"
  printf '1|6000000|7|keep\n2|||gone\n3|||new\n' >"$SNAP/$pid.after"
  out="$(thread_report "$pid")"
  grep -qF 'keep[1]: cpu 5.000 ms, voluntary switches 2' <<<"$out" && [ "$(grep -c . <<<"$out")" -eq 1 ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "got: $out"
}

# A tray run (TRAY_RUNS unset: the default) without a dbus-daemon is unfit (exit 2) before preflight, naming the
# program, and leaves no temp dir. With TRAY_RUNS=0 it starts no bus and reaches preflight, which refuses the governor.
# Any other TRAY_RUNS is refused before either.
t_a_tray_run_without_a_daemon_is_unfit() {
  local d="$TMP/nobus" msg="" out rc tray
  mkdir -p "$d/repo/target/release" "$d/tmp" "$d/tools/tools/bin" "$d/bin"
  git -C "$d/repo" init -q -b main; cp -r "$HERE/scripts" "$d/repo/"; rm -rf "$d/repo/scripts/tests"
  : >"$d/repo/target/release/jetty"; : >"$d/repo/target/release/jetty-server"; : >"$d/repo/target/release/jetty-tray"
  : >"$d/tools/tools/bin/alacritty"
  echo powersave >"$d/governor"
  local -a extra
  for tray in unset 0 yes; do
    extra=(); [ "$tray" = unset ] || extra=("TRAY_RUNS=$tray")
    out="$(cd "$d/repo" && env -i PATH="/usr/bin:/bin" HOME="$d" TMPDIR="$d/tmp" BENCH_TOOLS="$d/tools" SPIKE_BIN="$d/bin" \
      GIT_CEILING_DIRECTORIES="$TMP" GOVERNOR_FILE="$d/governor" BENCH_DBUS_DAEMON=no-such-daemon "${extra[@]}" \
      timeout 60 bash scripts/bench-idle-mem.sh 2>&1 </dev/null)"; rc=$? # 60 s: a liveness bound; it exits at once
    if [ "$tray" = unset ]; then
      [ $rc -eq 2 ] && grep -q no-such-daemon <<<"$out" && ! grep -q 'preflight:' <<<"$out" || msg+=" [default: rc=$rc out=$(head -c 300 <<<"$out")]"
    elif [ "$tray" = yes ]; then
      [ $rc -eq 2 ] && grep -q "TRAY_RUNS must be 0 or 1, not 'yes'" <<<"$out" && ! grep -qE 'preflight:|no-such-daemon' <<<"$out" \
        || msg+=" [TRAY_RUNS=yes: rc=$rc out=$(head -c 300 <<<"$out")]"
    else
      [ $rc -eq 2 ] && grep -q "^preflight: CPU governor is 'powersave'" <<<"$out" && ! grep -q no-such-daemon <<<"$out" \
        || msg+=" [TRAY_RUNS=0: rc=$rc out=$(head -c 300 <<<"$out")]"
    fi
    [ -z "$(ls -A "$d/tmp")" ] || msg+=" [$tray: temp left: $(ls -A "$d/tmp")]"
  done
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# A tray run (TRAY_RUNS unset or 1) needs the tray binary: without target/release/jetty-tray it stops at `require`
# (exit 1, naming it) before the bus or preflight, and leaves no temp dir. TRAY_RUNS=0 runs no tray and does not need it.
t_a_tray_run_requires_the_tray_binary() {
  local d="$TMP/notray" msg="" out rc tray
  mkdir -p "$d/repo/target/release" "$d/tmp" "$d/tools/tools/bin" "$d/bin"
  git -C "$d/repo" init -q -b main; cp -r "$HERE/scripts" "$d/repo/"; rm -rf "$d/repo/scripts/tests"
  : >"$d/repo/target/release/jetty"; : >"$d/repo/target/release/jetty-server"; : >"$d/tools/tools/bin/alacritty"
  echo powersave >"$d/governor"
  local -a extra
  for tray in unset 1 0; do
    extra=(); [ "$tray" = unset ] || extra=("TRAY_RUNS=$tray")
    out="$(cd "$d/repo" && env -i PATH="/usr/bin:/bin" HOME="$d" TMPDIR="$d/tmp" BENCH_TOOLS="$d/tools" SPIKE_BIN="$d/bin" \
      GIT_CEILING_DIRECTORIES="$TMP" GOVERNOR_FILE="$d/governor" BENCH_DBUS_DAEMON=no-such-daemon "${extra[@]}" \
      timeout 60 bash scripts/bench-idle-mem.sh 2>&1 </dev/null)"; rc=$? # 60 s: a liveness bound; it exits at once
    if [ "$tray" = 0 ]; then
      [ $rc -eq 2 ] && grep -q "^preflight: CPU governor is 'powersave'" <<<"$out" && ! grep -q jetty-tray <<<"$out" \
        || msg+=" [TRAY_RUNS=0: rc=$rc out=$(head -c 300 <<<"$out")]"
    else
      [ $rc -eq 1 ] && grep -q '^missing: .*/target/release/jetty-tray ' <<<"$out" && ! grep -qE 'preflight:|no-such-daemon' <<<"$out" \
        || msg+=" [$tray: rc=$rc out=$(head -c 300 <<<"$out")]"
    fi
    [ -z "$(ls -A "$d/tmp")" ] || msg+=" [$tray: temp left: $(ls -A "$d/tmp")]"
  done
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# On the private bus the tray finds neither a tray host nor a notification service, and the first time in a state dir
# it sends the hint the client shows as a notice for 6 s, inside the idle gate's measured window. seed_tray_hints
# writes the record the tray leaves after that hint (jetty-tray's FileHints: `tray` then `notifications`, one per line,
# mode 600 in a 700 folder), and the script runs it before it starts the first server.
t_the_tray_hint_is_recorded_before_the_first_server() {
  local d="$TMP/hints" msg="" f seed server
  mkdir -p "$d/state"
  eval "$(sed -n '/^seed_tray_hints() {/,/^}/p' "$HERE/scripts/bench-idle-mem.sh")"
  if declare -F seed_tray_hints >/dev/null; then
    ( JROOT="$d"; seed_tray_hints ) || msg+=" [seed_tray_hints failed]"
    f="$d/state/jetty/tray-hints"
    cmp -s "$f" <(printf 'tray\nnotifications\n') || msg+=" [content: $(od -c "$f" 2>&1 | head -3)]"
    [ "$(stat -c %a "$f" 2>&1)" = 600 ] && [ "$(stat -c %a "$d/state/jetty" 2>&1)" = 700 ] \
      || msg+=" [modes: file $(stat -c %a "$f" 2>&1), folder $(stat -c %a "$d/state/jetty" 2>&1)]"
  else
    msg+=" [bench-idle-mem.sh defines no seed_tray_hints]"
  fi
  # The first call of each (not its definition, not a comment), by line.
  seed="$(grep -nE '^[[:space:]]*seed_tray_hints([[:space:]]|$)' "$HERE/scripts/bench-idle-mem.sh" | head -1 | cut -d: -f1)"
  server="$(grep -nE '^[[:space:]]*jetty_server_start([[:space:]]|$)' "$HERE/scripts/bench-idle-mem.sh" | head -1 | cut -d: -f1)"
  [ -n "$seed" ] && [ -n "$server" ] && [ "$seed" -lt "$server" ] || msg+=" [first seed call at line '$seed', first server start at '$server']"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

for t in $(declare -F | awk '{print $3}' | grep '^t_'); do $t; done
echo "Passed: $PASS, Failed: $FAIL"
[ $FAIL -eq 0 ] || { printf 'failed: %s\n' "${FAILED[@]}"; exit 1; }
