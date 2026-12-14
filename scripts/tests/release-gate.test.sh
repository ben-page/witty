#!/usr/bin/env bash
# Tests for scripts/release-gate.sh against throwaway repos in a temp directory, with stub gate scripts: run outcomes, D-Bus rows, signals, inhibitors and summaries.
# Run: bash scripts/tests/release-gate.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
# Safety: see release-gate.fixture.sh.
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
t_hung_up_gate_stops_the_run() {
  setup f3; IDLE_RC=129 gate
  [ $rc -eq 129 ] && [ "$(order)" = "idle" ] && row slice | grep -q '^slice NOT RUN' && row latency | grep -q '^latency NOT RUN' \
    && row idle | grep -q 'stopped: exit 129' && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT"
}
# signal_group NAME SIG [NAME=VALUE...]: a run whose slice gate is running when SIG is sent to its whole process group
# (as Ctrl-C or a closed terminal sends it). Sets rc, OUT_TXT and RUN; returns 1 if the run did not start or slice
# never became ready.
signal_group() {
  local name="$1" sig="$2"; shift 2
  setup "$name"; fifo "$T/slice.ready" || return 1; local ready=$FD
  launch_gate SLICE_READY="$T/slice.ready" "$@" || { exec {ready}<&-; return 1; }
  if ! await_slice "$ready"; then kill_run; finish_gate; exec {ready}<&-; return 1; fi
  kill "-$sig" -- "-$GATE_PID"
  finish_gate; exec {ready}<&-
}
# stopped_at_slice CODE: the state a group signal during slice leaves: idle passed, slice stopped with CODE and its
# partial output kept with what its cleanup printed, latency and dbus not run, and the printed summary is the one in
# summary.txt.
stopped_at_slice() {
  [ "$rc" -eq "$1" ] && [ "$(order)" = "idle slice" ] && row slice | grep -q "^slice NOT RUN stopped: exit $1 (" \
    && row latency | grep -q '^latency NOT RUN (' && [ ! -s "$DBUS_LOG" ] \
    && [ -s "$RUN/idle.txt" ] && row idle | grep -q '^idle PASS ' \
    && grep -q '^scrolling ' "$RUN/slice.txt" && grep -qx 'slice stub: cleaned up' "$RUN/slice.txt" \
    && [ -s "$RUN/summary.txt" ] && [ "$(tail -n +2 <<<"$OUT_TXT")" = "$(cat "$RUN/summary.txt")" ]
}
t_sigint_stops_and_keeps_partial_results() {
  signal_group g INT || { bad "${FUNCNAME[0]}" "the run did not start or slice never became ready"; return; }
  stopped_at_slice 130 && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT"
}
t_hup_to_the_group_stops_and_keeps_partial_results() {
  signal_group g2 HUP RELEASE_GATE_INHIBIT="bash $STUBS/inhibit.sh" || { bad "${FUNCNAME[0]}" "the run did not start or slice never became ready"; return; }
  stopped_at_slice 129 && gone "$INHIBIT_PID_FILE" && gone "$INHIBIT_PID_FILE.child" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT err=$ERR_TXT"
}
t_term_to_the_group_stops_and_keeps_partial_results() {
  signal_group g3 TERM RELEASE_GATE_INHIBIT="bash $STUBS/inhibit.sh" || { bad "${FUNCNAME[0]}" "the run did not start or slice never became ready"; return; }
  stopped_at_slice 143 && gone "$INHIBIT_PID_FILE" && gone "$INHIBIT_PID_FILE.child" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT err=$ERR_TXT"
}
# A signal to the script's pid alone waits for the running gate: bash runs a trap only after the foreground command ends.
t_term_to_the_script_alone_stops_after_the_running_gate() {
  setup g4; local ready="" hold=""
  fifo "$T/slice.ready" && ready=$FD && fifo "$T/slice.hold" && hold=$FD \
    && launch_gate SLICE_READY="$T/slice.ready" SLICE_HOLD="$T/slice.hold" && await_slice "$ready" || {
    [ -z "${GATE_PID:-}" ] || { kill_run; finish_gate; }
    [ -z "$ready" ] || exec {ready}<&-; [ -z "$hold" ] || exec {hold}<&-
    bad "${FUNCNAME[0]}" "the run did not start or slice never became ready"; return
  }
  kill -TERM "$GATE_PID"
  echo go >&"$hold"
  finish_gate; exec {ready}<&- {hold}<&-
  [ $rc -eq 143 ] && [ "$(order)" = "idle slice" ] && row slice | grep -q '^slice PASS ' \
    && row latency | grep -q '^latency NOT RUN (' && [ ! -s "$DBUS_LOG" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$(order) out=$OUT_TXT err=$ERR_TXT"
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
# Launched rather than run by `gate`, so a run that never stops its inhibitor fails within finish_gate's bound.
t_inhibitor_runs_during_gates_and_is_stopped() {
  setup u; launch_gate RELEASE_GATE_INHIBIT="bash $STUBS/inhibit.sh" && finish_gate || rc=255
  [ $rc -eq 0 ] && [ "$(tr '\n' ' ' < "$INHIBIT_LOG")" = "idle alive slice alive latency alive " ] \
    && gone "$INHIBIT_PID_FILE" && gone "$INHIBIT_PID_FILE.child" || { bad "${FUNCNAME[0]}" "success: rc=$rc log=$(cat "$INHIBIT_LOG") err=$ERR_TXT"; return; }
  setup u2; launch_gate IDLE_RC=130 RELEASE_GATE_INHIBIT="bash $STUBS/inhibit.sh" && finish_gate || rc=255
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
