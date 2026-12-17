#!/usr/bin/env bash
# Tests for scripts/release-gate.sh against throwaway repos in a temp directory, with stub gate scripts: refusals, pins, env.txt, knobs, seams, labels, build command and latency.
# Run: bash scripts/tests/release-gate-inputs.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
# Safety: see release-gate.fixture.sh.
# shellcheck source=release-gate.fixture.sh
source "$(dirname "${BASH_SOURCE[0]}")/release-gate.fixture.sh"

t_refuses_dirty_tree() {
  setup h; echo junk > "$R/untracked.txt"; gate
  refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"
}
t_refuses_unset_refresh_hz() {
  setup_refusal i; REFRESH_HZ= gate
  refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"
}
t_refuses_allow_noisy() {
  setup_refusal j; ALLOW_NOISY=1 gate
  refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"
}
# bench-idle-mem.sh sets BENCH_TRAY from TRAY_RUNS and the other gates need it off, so a caller's value other than
# empty or 0 is refused before the build, naming why. 0 runs, and env.txt records it as a knob.
t_refuses_bench_tray() {
  local msg="" v
  for v in 1 yes; do
    setup_refusal "bt$v"; BENCH_TRAY=$v gate
    { refused && grep -qF "BENCH_TRAY=$v" <<<"$ERR_TXT" && grep -qF 'bench-idle-mem.sh sets it from TRAY_RUNS' <<<"$ERR_TXT"; } \
      || msg+=" [$v: rc=$rc err=$ERR_TXT]"
  done
  setup bt0; BENCH_TRAY=0 gate
  { [ $rc -eq 0 ] && grep -qx 'knob: BENCH_TRAY=0' "$RUN/env.txt"; } || msg+=" [0: rc=$rc err=$ERR_TXT env=$(grep knob "$RUN/env.txt" 2>&1)]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}
# A tray run (TRAY_RUNS unset or 1) needs the idle gate's private bus daemon (BENCH_DBUS_DAEMON's program, else
# dbus-daemon) on PATH: without it the run is refused before the build, naming the program and TRAY_RUNS=0, which
# skips the tray and runs.
t_refuses_a_missing_bus_daemon() {
  local msg="" tray
  for tray in unset 1; do
    setup_refusal "bd$tray"; [ "$tray" = unset ] || export TRAY_RUNS=$tray
    BENCH_DBUS_DAEMON=no-such-daemon gate
    { refused && grep -qF no-such-daemon <<<"$ERR_TXT" && grep -qF 'TRAY_RUNS=0' <<<"$ERR_TXT"; } || msg+=" [$tray: rc=$rc err=$ERR_TXT]"
  done
  setup bd0; TRAY_RUNS=0 BENCH_DBUS_DAEMON=no-such-daemon gate
  [ $rc -eq 0 ] || msg+=" [TRAY_RUNS=0: rc=$rc err=$ERR_TXT]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}
t_preflight_refusal_before_a_gate_stops() {
  setup k; RELEASE_GATE_PREFLIGHT="bash $STUBS/preflight.sh" PREFLIGHT_FAIL_ON=2 gate
  [ $rc -eq 2 ] && [ "$(order)" = "idle" ] && row slice | grep -q '^slice NOT RUN stopped: exit 2, preflight refused (' && row latency | grep -q '^latency NOT RUN (' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT"
}
t_preflight_cancel_stops_with_130() {
  setup k2; cat > "$STUBS/preflight130.sh" <<'STUB'
#!/usr/bin/env bash
echo x >> "$PREFLIGHT_LOG"
[ "$(wc -l < "$PREFLIGHT_LOG")" != 2 ] || exit 130
STUB
  RELEASE_GATE_PREFLIGHT="bash $STUBS/preflight130.sh" gate
  [ $rc -eq 130 ] && [ "$(order)" = "idle" ] && row slice | grep -q '^slice NOT RUN stopped: exit 130, preflight refused (' && row latency | grep -q '^latency NOT RUN (' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT"
}
t_build_cancel_exits_130() {
  setup k3; printf '#!/usr/bin/env bash\nexit 130\n' > "$STUBS/build130.sh"
  RELEASE_GATE_BUILD="bash $STUBS/build130.sh" gate
  [ $rc -eq 130 ] && [ ! -s "$ORDER_LOG" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) err=$ERR_TXT"
}
t_load_wait_times_out_into_preflight() {
  setup l; unset RELEASE_GATE_PREFLIGHT; LOADAVG_FILE="$T/load.high" MAX_LOAD=1.0 PATH="$STUBS/bin:$PATH" gate
  [ $rc -eq 2 ] && grep -q 'load average 9.00 is not under 1.0' <<<"$ERR_TXT" && [ ! -s "$ORDER_LOG" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"
}
# The governor and the screen lock are checked after the other refusals and before the build, so a refused run
# builds nothing (#80): exit 2, the build stub never ran, no gate ran.
t_governor_checked_before_build() {
  setup_refusal g1; echo powersave > "$T/governor"; gate
  refused && grep -q 'powersave' <<<"$ERR_TXT" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT built=$(ls "$BUILD_MARKER" 2>&1)"
}
t_screen_lock_checked_before_build() {
  setup_refusal g2; mkdir -p "$T/lockbin"; printf '#!/usr/bin/env bash\necho yes\n' > "$T/lockbin/loginctl"; chmod +x "$T/lockbin/loginctl"
  PATH="$T/lockbin:$PATH" gate
  refused && grep -q 'locked' <<<"$ERR_TXT" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT built=$(ls "$BUILD_MARKER" 2>&1)"
}
t_latency_gets_witty_and_refresh_hz() {
  setup m; gate
  grep -qx 'LATENCY_TARGET=witty' "$STUB_ENV_DIR/latency.env" && grep -qx 'REFRESH_HZ=120' "$STUB_ENV_DIR/latency.env" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$(grep -E 'LATENCY|REFRESH' "$STUB_ENV_DIR/latency.env")"
}
t_slice_out_is_in_run_folder() {
  setup n; gate
  grep -qx "OUT=$RUN/slice" "$STUB_ENV_DIR/slice.env" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$(grep '^OUT=' "$STUB_ENV_DIR/slice.env") run=$RUN"
}
# The default preflight path (sources bench-common.sh in a subshell, with a fake loginctl on PATH for the lock check)
# must leave none of its helper state in any gate's environment.
t_gates_inherit_no_bench_state() {
  setup o; unset RELEASE_GATE_PREFLIGHT; PATH="$STUBS/bin:$PATH" gate
  leaked="$(cat "$STUB_ENV_DIR"/*.env | grep -E '^(BENCH_TAG|OWNER_PID|JROOT|BENCH_HEADLESS)=')"
  [ $rc -eq 0 ] && [ "$(order)" = "idle slice latency" ] && [ -z "$leaked" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) leaked=$leaked err=$ERR_TXT"
}
t_refuses_running_from_another_checkout() {
  setup t; O="$T/other"; inside "$O"; mkdir -p "$O"; git -C "$O" init -q -b main
  OUT_TXT="$(cd "$O" && bash "$R/scripts/release-gate.sh" 2>"$T/stderr")"; rc=$?; ERR_TXT="$(cat "$T/stderr")"
  [ $rc -eq 2 ] && [ ! -s "$ORDER_LOG" ] && [ ! -e "$BUILD_MARKER" ] && [ ! -e "$R/target/gate" ] && [ ! -e "$O/target/gate" ] \
    && grep -q "$R" <<<"$ERR_TXT" && grep -q "$O" <<<"$ERR_TXT" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"
}
# The reference tools are checked before the build: each way of being off the pins refuses with exit 2, names the tool
# with what was found and the pin, and points at scripts/bench-setup.sh.
t_refuses_reference_tools_off_the_pins() {
  local msg="" n=0 case_ want
  for case_ in "alacritty|alacritty: found 0.16.0, pinned $P_ALA" "hyperfine|hyperfine: found no version" "hyperfine-missing|hyperfine: missing" \
               "vtebench|vtebench: found commit 0123456789012345678901234567890123456789, pinned $P_VTE" "data-truncated|data: found 1000 bytes, pinned $P_SIZE" \
               "data-edited|data: found sha256 " "data-missing|data: missing"; do
    n=$((n+1)); setup_refusal "x$n"
    case "${case_%%|*}" in
      alacritty) stub_tool alacritty 0.16.0 ;;
      hyperfine) printf '#!/bin/sh\nexit 1\n' > "$BENCH_TOOLS/tools/bin/hyperfine" ;;
      hyperfine-missing) rm "$BENCH_TOOLS/tools/bin/hyperfine" ;;
      vtebench) echo 0123456789012345678901234567890123456789 > "$BENCH_TOOLS/vtebench/.git/head" ;;
      data-truncated) rm "$BENCH_TOOLS/spike-100mb.txt"; head -c 1000 "$TMP/data.txt" > "$BENCH_TOOLS/spike-100mb.txt" ;;
      data-edited) rm "$BENCH_TOOLS/spike-100mb.txt"; { head -c "$((P_SIZE - 1))" "$TMP/data.txt"; printf X; } > "$BENCH_TOOLS/spike-100mb.txt" ;;
      data-missing) rm "$BENCH_TOOLS/spike-100mb.txt" ;;
    esac
    want="${case_#*|}"; gate
    { refused && grep -qF "$want" <<<"$ERR_TXT" && grep -q 'scripts/bench-setup.sh' <<<"$ERR_TXT"; } || msg+=" [${case_%%|*} rc=$rc err=$ERR_TXT]"
  done
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}
t_names_every_offending_tool_at_once() {
  setup_refusal y; stub_tool alacritty 0.16.0; rm "$BENCH_TOOLS/tools/bin/hyperfine"; gate
  refused && grep -q '^alacritty: ' <<<"$ERR_TXT" && grep -q '^hyperfine: ' <<<"$ERR_TXT" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"
}
t_env_txt_names_the_reference_versions() {
  setup z; gate
  [ $rc -eq 0 ] && grep -qx "alacritty: $P_ALA" "$RUN/env.txt" && grep -qx "hyperfine: $P_HYP" "$RUN/env.txt" \
    && grep -qx "vtebench commit: $P_VTE" "$RUN/env.txt" && grep -qx "test file: $P_SIZE bytes, sha256 $P_SHA" "$RUN/env.txt" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc env=$(cat "$RUN/env.txt")"
}
SEAMS=(RELEASE_GATE_IDLE RELEASE_GATE_SLICE RELEASE_GATE_LATENCY RELEASE_GATE_DBUS RELEASE_GATE_DBUS_DAEMON RELEASE_GATE_BUILD RELEASE_GATE_PREFLIGHT GOVERNOR_FILE LOADAVG_FILE
  BENCH_DBUS_DAEMON)
# Every knob set is written to env.txt as `knob: NAME=value` (quoted when it holds a space) and named on the summary's
# first line, a default value too; with none set both say so. The run keeps no bench-internal state from the caller.
t_knobs_are_recorded_and_named_in_the_summary() {
  local msg=""
  # The reference tools at the default place (<primary clone>/target/bench-tools, here the throwaway repo's own).
  setup ka; mv "$BENCH_TOOLS" "$R/target-tools"; mkdir -p "$R/target"; mv "$R/target-tools" "$R/target/bench-tools"; unset BENCH_TOOLS
  unset RELEASE_GATE_INHIBIT RELEASE_GATE_LOAD_WAIT; PATH="$STUBS/inh:$PATH" gate
  { inhibitor_gone && [ $rc -eq 0 ] && grep -qx 'knobs: none set' "$RUN/env.txt" \
    && [ "$(head -1 "$RUN/summary.txt")" = 'TEST RUN; knobs: none; binary env: none' ]; } \
    || msg+=" [none: rc=$rc env=$(grep -i knob "$RUN/env.txt") first=$(head -1 "$RUN/summary.txt") inhibitor=$(cat "$INHIBIT_PID_FILE" 2>&1)]"
  setup kb; CASES=scrolling ROUNDS=3 gate
  { [ $rc -eq 0 ] && grep -qx 'knob: CASES=scrolling' "$RUN/env.txt" && grep -qx 'knob: ROUNDS=3' "$RUN/env.txt" \
    && [ "$(head -1 "$RUN/summary.txt")" = "TEST RUN; knobs: BENCH_TOOLS=$BENCH_TOOLS CASES=scrolling RELEASE_GATE_INHIBIT=none RELEASE_GATE_LOAD_WAIT=0 ROUNDS=3; binary env: none" ]; } \
    || msg+=" [set: rc=$rc env=$(grep -i knob "$RUN/env.txt") first=$(head -1 "$RUN/summary.txt")]"
  setup kc; CASES='scrolling cat' gate
  { [ $rc -eq 0 ] && grep -qx "knob: CASES='scrolling cat'" "$RUN/env.txt" && head -1 "$RUN/summary.txt" | grep -qF "CASES='scrolling cat'"; } \
    || msg+=" [space: rc=$rc env=$(grep -i knob "$RUN/env.txt")]"
  setup ke; MAX_LOAD=1.0 RELEASE_GATE_LOAD_WAIT=300 gate  # documented defaults, set explicitly: still named
  { [ $rc -eq 0 ] && grep -qx 'knob: MAX_LOAD=1.0' "$RUN/env.txt" && grep -qx 'knob: RELEASE_GATE_LOAD_WAIT=300' "$RUN/env.txt" \
    && head -1 "$RUN/summary.txt" | grep -q ' MAX_LOAD=1.0 ' && head -1 "$RUN/summary.txt" | grep -qE ' RELEASE_GATE_LOAD_WAIT=300( |;|$)'; } \
    || msg+=" [default: rc=$rc env=$(grep -i knob "$RUN/env.txt") first=$(head -1 "$RUN/summary.txt")]"
  setup kd; BENCH_TAG=x OWNER_PID=1 JROOT=/nonexistent BENCH_HEADLESS=1 BENCH_NO_OUT=1 gate
  { [ $rc -eq 0 ] && ! cat "$STUB_ENV_DIR"/*.env | grep -qE '^(BENCH_TAG|OWNER_PID|JROOT|BENCH_HEADLESS|BENCH_NO_OUT)='; } \
    || msg+=" [internal: rc=$rc]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}
# Every BINARY_ENV name set (the empty string too) is written to env.txt as `binary env: NAME=value` (quoted as a knob
# is) and named on the summary's first line; with none set both say so. The session's and Witty's handoff
# variables are not recorded: a run started from a Witty terminal carries WITTY_TERMINAL_ID. Nor is WITTY_TRAY: the
# gate scripts set it for every binary they start, so a caller's never reaches one. DRI_PRIME and
# WGPU_VALIDATION stand for the names listed by hand (read inside a library).
t_binary_env_is_recorded_and_named_in_the_summary() {
  local msg="" lines first
  setup be1; gate
  lines="$(grep '^binary env' "$RUN/env.txt")"; first="$(head -1 "$RUN/summary.txt")"
  { [ $rc -eq 0 ] && [ "$lines" = 'binary env: none set' ] && [[ "$first" == *'; binary env: none' ]]; } \
    || msg+=" [none: rc=$rc lines=$lines first=$first]"
  setup be2; DRI_PRIME=1 WITTY_LOG='debug,witty=trace' WGPU_POWER_PREF=high WGPU_VALIDATION=1 gate
  lines="$(grep '^binary env' "$RUN/env.txt")"; first="$(head -1 "$RUN/summary.txt")"
  { [ $rc -eq 0 ] && [ "$lines" = $'binary env: DRI_PRIME=1\nbinary env: WITTY_LOG=debug,witty=trace\nbinary env: WGPU_POWER_PREF=high\nbinary env: WGPU_VALIDATION=1' ] \
    && [[ "$first" == *'; binary env: DRI_PRIME=1 WITTY_LOG=debug,witty=trace WGPU_POWER_PREF=high WGPU_VALIDATION=1' ]]; } \
    || msg+=" [set: rc=$rc lines=$lines first=$first]"
  setup be3; WITTY_TERMINAL_ID=7 HOME=/x WITTY_TRAY=1 gate
  lines="$(grep '^binary env' "$RUN/env.txt")"; first="$(head -1 "$RUN/summary.txt")"
  { [ $rc -eq 0 ] && [ "$lines" = 'binary env: none set' ] && [[ "$first" == *'; binary env: none' ]] \
    && ! grep -qE 'WITTY_TERMINAL_ID|\bHOME=|WITTY_TRAY' "$RUN/env.txt" "$RUN/summary.txt"; } \
    || msg+=" [handoff: rc=$rc lines=$lines first=$first err=$ERR_TXT]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}
# A seam replaces what is measured or judged: any one set (the empty string too) is refused, before the build, unless
# RELEASE_GATE_TEST is exactly 1.
t_seams_are_refused_without_the_test_flag() {
  local msg="" seam s n=0 v
  for seam in "${SEAMS[@]}"; do
    for v in "$STUBS/idle.sh" "" ; do
      n=$((n+1)); setup_refusal "sf$n"; unset RELEASE_GATE_TEST; for s in "${SEAMS[@]}"; do unset "$s"; done
      export "$seam=$v"; gate
      { refused && grep -qF "$seam" <<<"$ERR_TXT" && grep -qF RELEASE_GATE_TEST <<<"$ERR_TXT"; } || msg+=" [$seam='$v' rc=$rc err=$ERR_TXT]"
    done
  done
  setup_refusal sg; RELEASE_GATE_TEST=0 gate
  refused || msg+=" [RELEASE_GATE_TEST=0 rc=$rc]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}
# With the flag, the run says so in env.txt (with each seam in use) and on the summary's first line.
t_test_run_is_labelled() {
  setup tr; gate
  { [ $rc -eq 0 ] && head -1 "$RUN/summary.txt" | grep -q '^TEST RUN' && grep -qx 'TEST RUN (RELEASE_GATE_TEST=1)' "$RUN/env.txt" \
    && grep -qx "seam: RELEASE_GATE_IDLE=$STUBS/idle.sh" "$RUN/env.txt" && grep -qx 'seam: RELEASE_GATE_PREFLIGHT=true' "$RUN/env.txt"; } \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc first=$(head -1 "$RUN/summary.txt") env=$(cat "$RUN/env.txt")"
}
# Run the real perf-latency.sh in R with a stub cargo (logging to $CARGO_LOG) and a stub probe at target/release (logging
# its argv to $PROBE_LOG), under a timeout, so nothing builds, opens a window or waits. Extra environment goes first.
latency() {
  local bin="$TMP/cargo-bin"
  mkdir -p "$bin" "$R/target/release" "$R/spike"
  printf '#!/bin/sh\necho "$*" >> "$CARGO_LOG"\n' > "$bin/cargo"; chmod +x "$bin/cargo"
  printf '#!/bin/sh\necho "$*" >> "$PROBE_LOG"\n' > "$R/target/release/latency-probe"; chmod +x "$R/target/release/latency-probe"
  export CARGO_LOG="$TMP/cargo.log" PROBE_LOG="$TMP/probe.log"; : > "$CARGO_LOG"; : > "$PROBE_LOG"
  ( cd "$R" && env "$@" PATH="$bin:$PATH" timeout 60 bash scripts/perf-latency.sh >"$T/lat.out" 2>"$T/lat.err" ); rc=$?
}
# The default build builds each app alone (one command in bench-common.sh, with --locked) and so does the latency
# script's witty target: building them together unifies features and changes the binaries.
t_gate_and_latency_use_one_build_command() {
  local want pkg dir n msg="" bin="$TMP/cargo-bin"
  mkdir -p "$bin"; printf '#!/bin/sh\necho "$*" >> "$CARGO_LOG"\n' > "$bin/cargo"; chmod +x "$bin/cargo"
  want="$(cd "$HERE/scripts" && bash -c 'source ./install.sh; apps' | while read -r dir pkg; do echo "build --release --locked -p $pkg"; done)"
  n="$(wc -l <<<"$want")"
  export CARGO_LOG="$TMP/cargo.log"
  setup bc; unset RELEASE_GATE_BUILD; : > "$CARGO_LOG"; PATH="$bin:$PATH" gate
  { [ $rc -eq 0 ] && [ "$(cat "$CARGO_LOG")" = "$want" ]; } || msg+=" [gate rc=$rc log=$(cat "$CARGO_LOG")]"
  latency LATENCY_TARGET=witty
  { [ "$(head -n "$n" "$CARGO_LOG")" = "$want" ] && [ "$(sed -n "$((n+1))p" "$CARGO_LOG")" = "build --release --locked -p witty-latency-probe" ]; } \
    || msg+=" [latency log=$(cat "$CARGO_LOG")]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}
# The latency gate measures the pinned Alacritty (BENCH_TOOLS), whatever the probe's preset would find; without the
# pinned tool it stops before building or running anything.
t_latency_gate_runs_the_pinned_alacritty() {
  local msg="" want
  setup lp; latency LATENCY_TARGET=spike
  want="compare alacritty spike --gate --alacritty $BENCH_TOOLS/tools/bin/alacritty --refresh-hz 120"
  { [ $rc -eq 0 ] && [ "$(cat "$PROBE_LOG")" = "$want" ]; } || msg+=" [rc=$rc probe argv=$(cat "$PROBE_LOG") want=$want]"
  rm "$BENCH_TOOLS/tools/bin/alacritty"; latency LATENCY_TARGET=spike
  { [ $rc -ne 0 ] && [ ! -s "$PROBE_LOG" ] && [ ! -s "$CARGO_LOG" ] && grep -qF "scripts/bench-setup.sh" "$T/lat.err"; } \
    || msg+=" [unpinned rc=$rc probe=$(cat "$PROBE_LOG") cargo=$(cat "$CARGO_LOG") err=$(cat "$T/lat.err")]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

for t in $(declare -F | awk '$3 ~ /^t_/ {print $3}'); do "$t"; done
echo "Passed: $PASS, Failed: $FAIL"
[ "$FAIL" -eq 0 ] || { echo "failed: ${FAILED[*]}"; exit 1; }
