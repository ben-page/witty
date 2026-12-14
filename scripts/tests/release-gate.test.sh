#!/usr/bin/env bash
# Tests for scripts/release-gate.sh against throwaway repos in a temp directory, with stub gate scripts: run outcomes, D-Bus rows, SIGINT, inhibitors and summaries.
# Run: bash scripts/tests/release-gate.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
#
# Safety: release-gate.sh finds its repository from its own path (a copy in each throwaway repo), and the tests
# also run it from inside another throwaway repo; every call runs inside the temp directory, the whole run starts inside the temp directory, and any path that is empty or outside it aborts the run
# before a git command can touch another repository. The real gate scripts are never run: the stubs replace them.
# shellcheck source=release-gate.fixture.sh
source "$(dirname "${BASH_SOURCE[0]}")/release-gate.fixture.sh"

t_all_pass_runs_in_order_and_exits_0() {
  setup a; gate
  [ $rc -eq 0 ] && [ "$(order)" = "idle slice latency" ] && [ "$(grep -c -E '^(idle|slice|latency) PASS ' <<<"$OUT_TXT")" = 3 ] \
    && [ "$(head -1 <<<"$OUT_TXT")" = "release-gate: $RUN" ] \
    && grep -q "$SHA" "$RUN/env.txt" && [ -s "$RUN/idle.txt" ] && [ -s "$RUN/slice.txt" ] && [ -s "$RUN/latency.txt" ] \
    && [ "$(tail -n +2 <<<"$OUT_TXT")" = "$(cat "$RUN/summary.txt")" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT"
}
t_failed_gate_continues_and_exits_1() {
  setup b; SLICE_RC=1 gate
  [ $rc -eq 1 ] && [ "$(order)" = "idle slice latency" ] && row slice | grep -q '^slice FAIL ' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT"
}
# The real-daemon D-Bus suite is its own summary row, run after the windowed gates (it is not a measurement).
t_dbus_suite_passes_after_the_gates() {
  setup da; gate
  [ $rc -eq 0 ] && [ "$(cat "$DBUS_LOG")" = dbus ] && row dbus | grep -q '^dbus PASS .*Passed: 7, Failed: 0' && [ -s "$RUN/dbus.txt" ] \
    && [ "$(grep -n -E '^(latency|dbus) ' <<<"$OUT_TXT" | cut -d: -f2 | cut -d' ' -f1 | tr '\n' ' ')" = "latency dbus " ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$DBUS_LOG") out=$OUT_TXT"
}
t_dbus_suite_failure_fails_the_gate() {
  setup db; DBUS_RC=1 gate
  [ $rc -eq 1 ] && [ "$(order)" = "idle slice latency" ] && row dbus | grep -q '^dbus FAIL .*Passed: 5, Failed: 2' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT"
}
t_dbus_suite_is_skipped_without_dbus_daemon() {
  setup dc; RELEASE_GATE_DBUS_DAEMON=no-such-dbus-daemon-here gate
  [ $rc -eq 0 ] && [ ! -s "$DBUS_LOG" ] && row dbus | grep -q '^dbus SKIPPED .*dbus-daemon is not on PATH' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$DBUS_LOG") out=$OUT_TXT"
}
t_dbus_suite_does_not_run_after_a_stop() {
  setup dd; SLICE_RC=2 gate
  [ $rc -eq 2 ] && [ ! -s "$DBUS_LOG" ] && row dbus | grep -q '^dbus NOT RUN' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT"
}
t_missing_result_fails() {
  setup c; IDLE_QUIET=1 gate
  [ $rc -eq 1 ] && row idle | grep -q '^idle FAIL no result (exit 0) ' && [ "$(order)" = "idle slice latency" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT"
}
t_other_exit_code_fails_and_continues() {
  setup d; LATENCY_RC=101 gate
  [ $rc -eq 1 ] && row latency | grep -q '^latency FAIL ' && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT"
}
t_environment_failure_stops_with_2() {
  setup e; SLICE_RC=2 gate
  [ $rc -eq 2 ] && [ "$(order)" = "idle slice" ] && row latency | grep -q '^latency NOT RUN' && [ -s "$RUN/summary.txt" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT"
}
t_cancel_stops_with_130() {
  setup f; IDLE_RC=130 gate
  [ $rc -eq 130 ] && [ "$(order)" = "idle" ] && row slice | grep -q '^slice NOT RUN' && row latency | grep -q '^latency NOT RUN' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT"
}
t_terminated_gate_stops_the_run() {
  setup f2; IDLE_RC=143 gate
  [ $rc -eq 143 ] && [ "$(order)" = "idle" ] && row slice | grep -q '^slice NOT RUN' && row latency | grep -q '^latency NOT RUN' \
    && row idle | grep -q 'stopped: exit 143' && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT"
}
t_sigint_stops_and_keeps_partial_results() {
  setup g; inside "$R"; ready="$T/slice.ready"
  # A background job of a non-interactive shell starts with SIGINT ignored, and bash cannot trap what was ignored at
  # entry; python resets it, makes a new session, and execs the script, so the signal is real.
  (cd "$R" && SLICE_READY="$ready" exec python3 -I -c '
import os, signal, sys
signal.signal(signal.SIGINT, signal.SIG_DFL); os.setsid()
os.execvp("bash", ["bash", "scripts/release-gate.sh"])' >"$T/stdout" 2>"$T/stderr") &
  pid=$!
  for _ in $(seq 100); do [ -e "$ready" ] && break; sleep 0.1; done
  if [ ! -e "$ready" ]; then kill -KILL -- "-$pid" 2>/dev/null; wait "$pid" 2>/dev/null; bad "${FUNCNAME[0]}" "slice never became ready"; return; fi
  kill -INT -- "-$pid"
  wait "$pid"; rc=$?
  OUT_TXT="$(cat "$T/stdout")"; RUN="$(ls -d "$R"/target/gate/*/ | tail -1)"; RUN="${RUN%/}"
  [ $rc -eq 130 ] && [ "$(order)" = "idle slice" ] && row slice | grep -q '^slice NOT RUN stopped: exit 130 (' && row latency | grep -q '^latency NOT RUN (' && [ -s "$RUN/summary.txt" ] \
    && [ -s "$RUN/idle.txt" ] && row idle | grep -q '^idle PASS ' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT"
}
t_reruns_get_their_own_folders() {
  setup p; gate; gate
  [ "$(ls "$R/target/gate" | wc -l)" = 2 ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$(ls "$R/target/gate")"
}
t_summary_headlines() {
  setup q; gate
  row slice | grep -q 'lowest alacritty/jetty 0.81 (unicode)' && row slice | grep -q '(every case >= 0.80)$' \
    && row latency | grep -q 'A 7.9 ms, B 11.1 ms, Δp50 +3.2 ms (Δp50 <= one frame at 120 Hz)$' \
    && [ "$(grep -c '^  PASS ' <<<"$OUT_TXT")" = 4 ] && grep -q '^  PASS client RSS: ' <<<"$OUT_TXT" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$OUT_TXT"
}
t_exit_0_with_fail_line_is_fail() {
  setup r; IDLE_FAILLINE=1 gate
  [ $rc -eq 1 ] && row idle | grep -q '^idle FAIL ' && [ "$(order)" = "idle slice latency" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT"
}
t_slice_failures_listed_under_row() {
  setup s; SLICE_FAILING=1 gate
  [ $rc -eq 1 ] && row slice | grep -q '^slice FAIL ' \
    && grep -q '^  unicode .* 0.70 (medians) FAIL$' <<<"$OUT_TXT" \
    && grep -q '^  dense_cells  *FAIL (no samples: alacritty=0 jetty=3)$' <<<"$OUT_TXT" \
    && grep -q '^  FAIL: 2 case(s) below 0.80: unicode, dense_cells$' <<<"$OUT_TXT" \
    && ! grep -q '^  scrolling ' <<<"$OUT_TXT" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT"
}
t_inhibitor_runs_during_gates_and_is_stopped() {
  setup u; RELEASE_GATE_INHIBIT="bash $STUBS/inhibit.sh" gate
  [ $rc -eq 0 ] && [ "$(tr '\n' ' ' < "$INHIBIT_LOG")" = "idle alive slice alive latency alive " ] \
    && gone "$INHIBIT_PID_FILE" && gone "$INHIBIT_PID_FILE.child" || { bad "${FUNCNAME[0]}" "success: rc=$rc log=$(cat "$INHIBIT_LOG") err=$ERR_TXT"; return; }
  setup u2; IDLE_RC=130 RELEASE_GATE_INHIBIT="bash $STUBS/inhibit.sh" gate
  [ $rc -eq 130 ] && [ "$(tr '\n' ' ' < "$INHIBIT_LOG")" = "idle alive " ] && gone "$INHIBIT_PID_FILE" && gone "$INHIBIT_PID_FILE.child" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "stop: rc=$rc log=$(cat "$INHIBIT_LOG") err=$ERR_TXT"
}
t_a_slow_inhibitor_is_held_before_the_first_gate() {
  setup u3; RELEASE_GATE_INHIBIT="bash $STUBS/inhibit-slow.sh" gate
  [ $rc -eq 0 ] && [ "$(tr '\n' ' ' < "$INHIBIT_LOG")" = "idle alive slice alive latency alive " ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$INHIBIT_LOG") err=$ERR_TXT"
}
t_inhibitor_not_started_when_refused_or_none() {
  setup_refusal v; REFRESH_HZ= RELEASE_GATE_INHIBIT="bash $STUBS/inhibit.sh" gate; refused_rc=$rc
  [ "$refused_rc" = 2 ] && [ ! -e "$INHIBIT_PID_FILE" ] || { bad "${FUNCNAME[0]}" "refused run started it"; return; }
  setup v2; gate
  [ $rc -eq 0 ] && [ ! -e "$INHIBIT_PID_FILE" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc"
}
t_default_inhibitor_is_kde_inhibit_when_present() {
  setup w; unset RELEASE_GATE_INHIBIT; PATH="$STUBS/inh:$PATH" gate
  [ $rc -eq 0 ] && [[ "$(cat "$INHIBIT_ARGS_FILE")" == "--power --screenSaver sh -c "* ]] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc args=$(cat "$INHIBIT_ARGS_FILE" 2>&1)"
}

for t in $(declare -F | awk '$3 ~ /^t_/ {print $3}'); do "$t"; done
echo "Passed: $PASS, Failed: $FAIL"
[ "$FAIL" -eq 0 ] || { echo "failed: ${FAILED[*]}"; exit 1; }
