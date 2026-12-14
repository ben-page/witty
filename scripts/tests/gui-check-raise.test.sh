#!/usr/bin/env bash
# Tests for scripts/gui-check-raise.sh: argument handling, the plan `--dry-run` prints per mode, and `--stop`. Nothing
# here opens a window or starts Jetty, mutter or an X server.
# Run: bash scripts/tests/gui-check-raise.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT="$HERE/scripts/gui-check-raise.sh"
TMP="$(mktemp -d)"
PIDS=()
cleanup() { for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null; done; rm -rf "$TMP"; }
trap cleanup EXIT
PASS=0; FAIL=0

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); echo "FAIL $1: $2"; }
# Stand-in binaries, so no build is needed.
mkdir -p "$TMP/bin"
for b in jetty jetty-server jetty-tray; do printf '#!/bin/sh\n' >"$TMP/bin/$b"; chmod +x "$TMP/bin/$b"; done
run() { XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-1 bash "$SCRIPT" "$@" 2>&1; }

t_help_exits_zero_and_names_the_modes() {
  out="$(run --help)"; rc=$?
  [ $rc -eq 0 ] && grep -q -- '--x11' <<<"$out" && grep -q -- '--mutter' <<<"$out" && grep -q -- '--stop' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_unknown_argument_exits_two() {
  out="$(run --nonsense)"; rc=$?
  [ $rc -eq 2 ] && grep -q -- '--nonsense' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_two_modes_exit_two() {
  out="$(run --x11 --mutter --bin-dir "$TMP/bin" --dry-run)"; rc=$?
  [ $rc -eq 2 ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_missing_binary_is_named() {
  mkdir -p "$TMP/empty"
  out="$(run --bin-dir "$TMP/empty" --dry-run)"; rc=$?
  [ $rc -eq 2 ] && grep -q "$TMP/empty/jetty" <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_default_is_wayland_on_the_live_compositor() {
  out="$(run --bin-dir "$TMP/bin" --dry-run)"; rc=$?
  [ $rc -eq 0 ] && grep -q 'WAYLAND_DISPLAY=/run/user/1000/wayland-1' <<<"$out" && ! grep -q 'DISPLAY=:0' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_x11_unsets_wayland_and_sets_display() {
  out="$(run --x11 --bin-dir "$TMP/bin" --dry-run)"; rc=$?
  [ $rc -eq 0 ] && grep -q 'env -u WAYLAND_DISPLAY DISPLAY=:0' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_mutter_uses_its_own_wayland_display_in_the_sandbox() {
  out="$(run --mutter --bin-dir "$TMP/bin" --dry-run)"; rc=$?
  [ $rc -eq 0 ] && grep -q 'mutter .*--devkit' <<<"$out" && grep -q 'WAYLAND_DISPLAY=jetty-wl' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_mutter_reaches_the_live_pipewire() {
  # The devkit viewer draws mutter's screen through PipeWire, whose socket is in the live runtime dir, not the sandbox's.
  out="$(run --mutter --bin-dir "$TMP/bin" --dry-run)"
  grep -qE 'env .*PIPEWIRE_RUNTIME_DIR=/run/user/1000 .* mutter ' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "out=$out"
}
t_mutter_itself_reaches_the_live_compositor_by_absolute_path() {
  out="$(run --mutter --bin-dir "$TMP/bin" --dry-run)"
  grep -qE 'env WAYLAND_DISPLAY=/run/user/1000/wayland-1 .* mutter ' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "out=$out"
}
t_stop_with_an_empty_argument_exits_two() {
  out="$(run --stop "" --bin-dir "$TMP/bin" --dry-run)"; rc=$?
  [ $rc -eq 2 ] && ! grep -q 'dry run' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
# sleeper <runtime-dir> <fifo>: starts `sleep 60` with XDG_RUNTIME_DIR=<runtime-dir> in its environ, sets SLEEPER to its
# pid, and returns 0 once it said `ready` on <fifo> (a bounded wait; the environ is set before the shell writes).
sleeper() {
  mkfifo "$2"
  env XDG_RUNTIME_DIR="$1" bash -c 'echo ready >"$1"; exec sleep 60' _ "$2" & SLEEPER=$!; PIDS+=("$SLEEPER")
  [ "$(timeout 10 cat "$2")" = ready ]
}
t_stop_accepts_trailing_slashes() {
  S="$TMP/sbslash"; mkdir -p "$S/run"
  sleeper "$S/run" "$TMP/sbslash.fifo" || { bad "${FUNCNAME[0]}" "the sleeper never said ready"; return; }
  mine=$SLEEPER
  out="$(run --stop "$S//")"; rc=$?
  wait "$mine"; st=$?
  [ $rc -eq 0 ] && [ $st -eq 143 ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc mine-status=$st out=$out"
}
t_the_sandbox_is_private_short_and_not_the_live_one() {
  out="$(run --bin-dir "$TMP/bin" --dry-run)"
  rd="$(sed -n 's/^ *XDG_RUNTIME_DIR=//p' <<<"$out" | head -n1)"
  ok_=1
  [ -n "$rd" ] && [ "$rd" != /run/user/1000 ] && [ ${#rd} -le 40 ] || ok_=0
  grep -q "$rd/jetty/server.sock" <<<"$out" || ok_=0
  grep -q 'XDG_STATE_HOME=' <<<"$out" && grep -q 'XDG_CONFIG_HOME=' <<<"$out" && grep -q 'JETTY_LOG=debug' <<<"$out" || ok_=0
  grep -q 'server.log' <<<"$out" && grep -q 'window.log' <<<"$out" || ok_=0
  # A dry run makes no directory.
  [ -z "$rd" ] || [ ! -e "$rd" ] || ok_=0
  [ $ok_ -eq 1 ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "runtime=$rd out=$out"
}
t_never_runs_the_installed_binaries() {
  out="$(run --bin-dir "$TMP/bin" --dry-run)"
  grep -q "$TMP/bin/jetty" <<<"$out" && ! grep -q '\.cargo/bin' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "out=$out"
}
t_stop_ends_only_the_sandboxs_processes() {
  S="$TMP/sb"; mkdir -p "$S/run"
  sleeper "$S/run" "$TMP/sb-mine.fifo" || { bad "${FUNCNAME[0]}" "the sandbox's sleeper never said ready"; return; }
  mine=$SLEEPER
  sleeper "$TMP/other" "$TMP/sb-other.fifo" || { bad "${FUNCNAME[0]}" "the other sleeper never said ready"; return; }
  other=$SLEEPER
  out="$(run --stop "$S")"; rc=$?
  wait "$mine"; st=$?
  if [ $rc -eq 0 ] && [ $st -eq 143 ] && kill -0 "$other" 2>/dev/null; then ok "${FUNCNAME[0]}"
  else bad "${FUNCNAME[0]}" "rc=$rc mine-status=$st other-alive=$(kill -0 "$other" 2>/dev/null && echo y || echo n) out=$out"; fi
}
t_stop_says_nothing_of_processes_it_cannot_read() {
  # Another user's /proc/<pid>/environ is unreadable (pid 1's is root's); stop passes over it in silence.
  S="$TMP/quiet"; mkdir -p "$S/run"
  [ -r /proc/1/environ ] && { ok "${FUNCNAME[0]} (skipped: running as root)"; return; }
  err="$(XDG_RUNTIME_DIR=/run/user/1000 bash "$SCRIPT" --stop "$S" 2>&1 >/dev/null)"; rc=$?
  [ $rc -eq 0 ] && [ -z "$err" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc stderr-lines=$(wc -l <<<"$err") first=$(head -1 <<<"$err")"
}
t_stop_without_a_sandbox_exits_two() {
  out="$(run --stop)"; rc=$?
  [ $rc -eq 2 ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}

for t in $(declare -F | awk '{print $3}' | grep '^t_'); do "$t"; done
echo "Passed: $PASS, Failed: $FAIL"
[ "$FAIL" -eq 0 ]
