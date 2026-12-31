#!/usr/bin/env bash
# Tests for scripts/perf-overnight.sh against throwaway repos in a temp directory, with stub scripts and binaries.
# Run: bash scripts/tests/perf-overnight.test.sh   (prints PASS/FAIL per test and a total; exits non-zero on any failure)
#
# Safety: perf-overnight.sh finds its repository from its own path (a copy in each throwaway repo); every call runs
# inside the temp directory, and any path that is empty or outside it aborts the run before a git command can touch
# another repository. Nothing real is measured: the scripts it calls, the release binaries, cargo and the build are
# stubs that log their calls.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
cd "$TMP" || exit 99
export GIT_CEILING_DIRECTORIES="$TMP"
PASS=0; FAIL=0; FAILED=()

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }
inside() { case "${1:-}" in "$TMP"/?*) ;; *) echo "ABORT: path '${1:-}' is empty or outside $TMP" >&2; exit 99 ;; esac; }

STUBS="$TMP/stubs"; mkdir -p "$STUBS/scripts" "$STUBS/bin" "$STUBS/path"
RUN_SCRIPT=scripts/perf-overnight.sh; RUN_GLOB='overnight-*'
# shellcheck source=signal.fixture.sh
source "$HERE/scripts/tests/signal.fixture.sh"
# One stub for every script and binary: logs "<name> <args> BENCH=<v> ROUNDS=<v> PREVIEW=<v> CALLGRAPH=<v>" to $ORDER_LOG, records whether the
# inhibitor is alive, and exits with $<NAME>_RC (name upper-cased, '-' and '.' as '_').
# HOLD_STEP=<step> holds that step's call (hold_step, signal.fixture.sh): for criterion the first `cargo bench`, for any
# other the script or binary of that name.
cat > "$STUBS/stub.sh" <<'STUB'
#!/usr/bin/env bash
name="${0##*/}"; name="${name%.sh}"; var="${name//[.-]/_}"; var="${var^^}_RC"
echo "$name $* BENCH=${BENCH:-} ROUNDS=${ROUNDS:-} PREVIEW=${PREVIEW:-} CALLGRAPH=${CALLGRAPH:-}" >> "$ORDER_LOG"
if [ -n "${INHIBIT_PID_FILE:-}" ]; then
  # The inhibitor is a background process that writes its pid once it runs; when a test expects one, give it up to 5 s.
  if [ -n "${INHIBIT_EXPECTED:-}" ]; then for _ in $(seq 100); do [ -s "$INHIBIT_PID_FILE" ] && break; sleep 0.05; done; fi
  if [ -s "$INHIBIT_PID_FILE" ] && kill -0 "$(<"$INHIBIT_PID_FILE")" 2>/dev/null; then echo "$name alive" >> "$INHIBIT_LOG"; else echo "$name dead" >> "$INHIBIT_LOG"; fi
fi
step="$name"; [ "$name:${1:-}" != cargo:bench ] || step=criterion
source "$HOLD_SH"; hold_step "$step"
case "$name" in
  cargo)
    # The engine gate runs through cargo (tools/vt-reference); its exit is $ENGINE_GATE_RC.
    [[ " $* " != *" -- gate "* ]] || exit "${ENGINE_GATE_RC:-0}"
    ;;
  release-gate)
    folder="$RG_ROOT/target/gate/rg-stub"; mkdir -p "$folder"
    echo "release-gate: $folder"
    if [ "${RG_FAILING:-0}" = 1 ]; then
      printf '%s\n' 'scrolling   alacritty/witty= 0.95 (medians) PASS' 'unicode     alacritty/witty= 0.70 (medians) FAIL' \
        'dense_cells FAIL (no samples: alacritty=0 witty=3)' > "$folder/slice.txt"
    else
      echo 'scrolling   alacritty/witty= 0.95 (medians) PASS' > "$folder/slice.txt"
    fi
    ;;
  bench-slice)
    [ "${SLICE_FAILING:-0}" != 1 ] || echo 'unicode     alacritty/witty= 0.70 (medians) FAIL'
    ;;
esac
exit "${!var:-0}"
STUB
for s in release-gate bench-idle-mem bench-slice perf-latency profile-windowed bench-headless profile-headless bench-ab; do
  cp "$STUBS/stub.sh" "$STUBS/scripts/$s.sh"
done
for b in witty-drainbench cargo; do cp "$STUBS/stub.sh" "$STUBS/bin/$b"; chmod +x "$STUBS/bin/$b"; done
printf '#!/usr/bin/env bash\ntouch "$BUILD_MARKER"\nexit "${BUILD_RC:-0}"\n' > "$STUBS/build.sh"
# loginctl reports $LOCKED_HINT (default: unlocked).
printf '#!/usr/bin/env bash\necho "${LOCKED_HINT:-no}"\n' > "$STUBS/path/loginctl"; chmod +x "$STUBS/path/loginctl"
export PATH="$STUBS/path:$PATH"

setup() {
  T="$TMP/$1"; R="$T/witty"; inside "$R"; mkdir -p "$R"
  git -C "$R" init -q -b main
  git -C "$R" config user.email t@example.invalid; git -C "$R" config user.name Test
  cp -r "$HERE/scripts" "$R/"; rm -rf "$R/scripts/tests"
  echo 'target/' > "$R/.gitignore"
  git -C "$R" add .gitignore scripts; git -C "$R" commit -q --no-verify -m one
  SHA="$(git -C "$R" rev-parse HEAD)"
  ORDER_LOG="$T/order.log"; BUILD_MARKER="$T/built"; : > "$ORDER_LOG"
  echo "0.10 0.10 0.10" > "$T/load.ok"; echo "9.00 9.00 9.00" > "$T/load.high"
  echo performance > "$T/governor"; echo 2 > "$T/paranoid"; : > "$T/uinput"
  export ORDER_LOG BUILD_MARKER RG_ROOT="$R"
  export PERF_OVERNIGHT_SCRIPTS="$STUBS/scripts" PERF_OVERNIGHT_BIN="$STUBS/bin" PERF_OVERNIGHT_CARGO="$STUBS/bin/cargo"
  export PERF_OVERNIGHT_BUILD="bash $STUBS/build.sh" PERF_OVERNIGHT_DATA="$T/data" PERF_OVERNIGHT_UINPUT="$T/uinput"
  export PERF_OVERNIGHT_INHIBIT=none PERF_OVERNIGHT_LOAD_WAIT=0 INHIBIT_PID_FILE="$T/inhibit.pid" INHIBIT_LOG="$T/inhibit.log"
  export REFRESH_HZ=120 WAYLAND_DISPLAY=wayland-test SWITCH_BASE="$SHA"
  export LOADAVG_FILE="$T/load.ok" GOVERNOR_FILE="$T/governor" PARANOID_FILE="$T/paranoid"
  unset ALLOW_NOISY MAX_LOAD LOCKED_HINT BUILD_RC RG_FAILING SLICE_FAILING PERF_OVERNIGHT_SKIP_WINDOWED PERF_OVERNIGHT_SKIP_HEADLESS
  unset BENCH ROUNDS PREVIEW RELEASE_GATE_RC VT_DIFF_RC WITTY_DRAINBENCH_RC BENCH_AB_RC PROFILE_HEADLESS_RC PERF_OVERNIGHT_BASELINE HOLD_STEP HOLD_READY HOLD_GO
}
# run [ARG...]: runs perf-overnight in R (run_script).
run() { run_script "$@"; }
calls() { awk '{ print $1 }' "$ORDER_LOG" | awk '!seen[$0]++' | tr '\n' ' ' | sed 's/ $//'; }
row() { grep -E "^$1 " <<<"$OUT_TXT"; }
refused() { [ $rc -eq 2 ] && [ ! -s "$ORDER_LOG" ] && [ ! -e "$BUILD_MARKER" ] && [ ! -e "$R/target/gate" ] && [ -n "$ERR_TXT" ]; }

HEADLESS_ROWS="bench-headless bench-headless-preview thread-stats thread-stats-preview profile-headless criterion engine-gate ab-noise ab-switch
  ab-replay ab-proc-cwd ab-tray-update flood-echo idle-1 idle-10 idle-30"
HEADLESS_ROWS="${HEADLESS_ROWS//$'\n  '/ }"

t_dry_run_lists_every_step_and_does_nothing() {
  setup a; run --dry-run
  local want="release-gate profile-windowed $HEADLESS_ROWS" got
  got="$(sed -n 's/^  [a-z]* *\([a-z0-9-]*\)$/\1/p' <<<"$OUT_TXT" | tr '\n' ' ' | sed 's/ $//')"
  [ $rc -eq 0 ] && [ "$got" = "$want" ] && [ ! -s "$ORDER_LOG" ] && [ ! -e "$BUILD_MARKER" ] && [ ! -e "$R/target/gate" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc got='$got'"
}
t_full_run_in_order_exits_0() {
  setup b; run
  local want="release-gate profile-windowed bench-headless witty-drainbench profile-headless cargo bench-ab"
  [ $rc -eq 0 ] && [ "$(calls)" = "$want" ] && [ -e "$BUILD_MARKER" ] \
    && [ "$(head -1 <<<"$OUT_TXT")" = "perf-overnight: $RUN" ] && grep -q "sha: $SHA" "$RUN/env.txt" \
    && row release-gate | grep -q '^release-gate PASS ' && [ "$(grep -cE '^[a-z0-9-]+ (PASS|DONE) ' <<<"$OUT_TXT")" = 18 ] \
    && [ -s "$RUN/summary.txt" ] && grep -q '^release-gate folder: ' "$RUN/summary.txt" && [ -e "$RUN/03-bench-headless.txt" ] \
    && grep -q "^bench-ab HEAD " "$ORDER_LOG" && grep -q "^bench-ab $SHA " "$ORDER_LOG" \
    && [ "$(grep -c -- '--idle 30 --services' "$ORDER_LOG")" = 9 ] && grep -q -- '--terminals 30' "$ORDER_LOG" \
    && grep -q -- "--runs 5 --thread-stats $T/data" "$ORDER_LOG" && grep -q '^cargo run --release --locked --manifest-path tools/vt-reference/Cargo.toml -- gate ' "$ORDER_LOG" \
    && grep -q '^cargo run --release --locked --manifest-path tools/vt-reference/Cargo.toml -- bench ' "$ORDER_LOG" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc calls='$(calls)' out=$OUT_TXT"
}
t_criterion_runs_the_hot_path_benches_with_the_baseline() {
  setup c; PERF_OVERNIGHT_BASELINE=night1 run
  [ "$(grep -c -- '--save-baseline night1' "$ORDER_LOG")" = 10 ] \
    && grep -q '^cargo bench -p witty-vt --bench state_vt ' "$ORDER_LOG" && grep -q '^cargo bench -p witty-render --bench atlas ' "$ORDER_LOG" \
    && grep -q '^cargo bench -p witty-term --bench pipeline ' "$ORDER_LOG" && grep -q '^cargo bench -p witty-ui --bench grid_apply ' "$ORDER_LOG" \
    && grep -q '^cargo bench -p witty-ui --bench frame ' "$ORDER_LOG" \
    && grep -q '^cargo bench -p witty-render --bench prepare ' "$ORDER_LOG" && grep -q '^cargo bench -p vt-diff --bench feed ' "$ORDER_LOG" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "log=$(cat "$ORDER_LOG")"
}
t_failing_slice_cases_are_profiled_and_the_run_exits_1() {
  setup d; RG_FAILING=1 RELEASE_GATE_RC=1 run
  local prof; prof="$(sed -n 's/^profile-windowed \([a-z_]*\) .*/\1/p' "$ORDER_LOG" | tr '\n' ' ' | sed 's/ $//')"
  [ $rc -eq 1 ] && row release-gate | grep -q '^release-gate FAIL ' && [ "$prof" = "scrolling dense_cells unicode" ] \
    && row idle-30 | grep -q '^idle-30 DONE ' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc prof='$prof' out=$OUT_TXT"
}
t_unfit_window_environment_skips_windowed_but_runs_headless() {
  setup e; RELEASE_GATE_RC=2 run
  [ $rc -eq 1 ] && row release-gate | grep -q '^release-gate UNFIT ' && row profile-windowed | grep -q '^profile-windowed NOT RUN skipped' \
    && ! grep -q '^profile-windowed' "$ORDER_LOG" && row idle-30 | grep -q '^idle-30 DONE ' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT"
}
t_engine_gate_outcomes() {
  setup f; ENGINE_GATE_RC=3 run; local r3="$rc" o3; o3="$(row engine-gate)"
  setup f2; ENGINE_GATE_RC=2 run; local o2; o2="$(row engine-gate)"
  [ "$r3" = 1 ] && grep -q '^engine-gate FAIL ' <<<"$o3" && grep -q '^engine-gate NOT MEASURED ' <<<"$o2" \
    && row ab-noise | grep -q '^ab-noise DONE ' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "o3='$o3' o2='$o2'"
}
t_a_failing_step_is_an_error_and_the_run_continues() {
  setup g; BENCH_AB_RC=1 run
  [ $rc -eq 1 ] && row ab-noise | grep -q '^ab-noise ERROR ' && row ab-switch | grep -q '^ab-switch ERROR ' && row idle-1 | grep -q '^idle-1 DONE ' \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT"
}
t_new_baselines_run_as_the_review_asked() {
  setup g3; run
  local f="cargo test --release -p witty-server --test flood_echo -- --ignored --nocapture" b ok=1
  for b in witty-agents/replay witty-platform/proc_cwd witty-tray/update; do
    [ "$(grep -c "^bench-ab HEAD BENCH=$b ROUNDS=5 " "$ORDER_LOG")" = 1 ] || ok=0
  done
  [ $rc -eq 0 ] && [ "$ok" = 1 ] && [ "$(grep -c '^bench-headless .* PREVIEW=1 ' "$ORDER_LOG")" = 1 ] \
    && [ "$(grep -c -- "^witty-drainbench --runs 5 --thread-stats --preview $T/data " "$ORDER_LOG")" = 1 ] \
    && [ "$(grep -c "^$f " "$ORDER_LOG")" = 3 ] && [ "$(grep -c '^cargo test ' "$ORDER_LOG")" = 3 ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc ok=$ok log=$(cat "$ORDER_LOG")"
}
t_a_failing_ab_replay_is_an_error_and_flood_echo_still_runs() {
  setup g4; BENCH_AB_RC=1 run
  row ab-replay | grep -q '^ab-replay ERROR ' && row flood-echo | grep -q '^flood-echo DONE ' \
    && [ "$(grep -c '^cargo test ' "$ORDER_LOG")" = 3 ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "out=$OUT_TXT"
}
t_exit_130_stops_the_run() {
  setup h; PROFILE_HEADLESS_RC=130 run
  [ $rc -eq 130 ] && row profile-headless | grep -q 'stopped: exit 130' && row criterion | grep -q '^criterion NOT RUN' \
    && ! grep -q '^cargo' "$ORDER_LOG" && [ -s "$RUN/summary.txt" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT"
}
t_a_terminated_release_gate_stops_the_run() {
  setup h2; RELEASE_GATE_RC=143 run
  [ $rc -eq 143 ] && [ "$(calls)" = release-gate ] && row release-gate | grep -q '^release-gate NOT RUN stopped: exit 143$' \
    && row profile-windowed | grep -qx 'profile-windowed NOT RUN' && row bench-headless | grep -qx 'bench-headless NOT RUN' \
    && [ -s "$RUN/summary.txt" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc calls='$(calls)' out=$OUT_TXT"
}
# stopped_at_criterion CODE: the state a group signal during criterion leaves: the steps before it done, criterion
# stopped with CODE after its first bench, its output kept with what its cleanup printed, the steps after it not run,
# the printed summary the one in summary.txt, and the inhibitor (leader and child) gone. WHY names the first check that
# fails.
stopped_at_criterion() {
  local out=("$RUN"/*-criterion.txt)
  inhibitor_gone || return 1
  WHY="rc is not $1"; [ "$rc" -eq "$1" ] || return 1
  WHY="profile-headless row is not DONE"; row profile-headless | grep -q '^profile-headless DONE ' || return 1
  WHY="criterion row is not NOT RUN stopped: exit $1"; row criterion | grep -q "^criterion NOT RUN stopped: exit $1$" || return 1
  WHY="engine-gate row is not NOT RUN"; row engine-gate | grep -qx 'engine-gate NOT RUN' || return 1
  WHY="cargo ran $(grep -c '^cargo ' "$ORDER_LOG") times, not once"; [ "$(grep -c '^cargo ' "$ORDER_LOG")" = 1 ] || return 1
  WHY="not exactly one criterion output: ${out[*]}"; [ "${#out[@]}" = 1 ] || return 1
  WHY="the criterion output lacks the stub's cleanup line: $(tail -c 300 "${out[0]}" | tr '\n' '|')"
  grep -qx 'criterion stub: cleaned up' "${out[0]}" || return 1
  WHY="summary.txt is empty"; [ -s "$RUN/summary.txt" ] || return 1
  WHY="the printed summary is not summary.txt"; [ "$(tail -n +2 <<<"$OUT_TXT")" = "$(cat "$RUN/summary.txt")" ] || return 1
  WHY=""
}
t_hup_stops_the_run_and_keeps_the_summary() {
  signal_group h3 HUP criterion PERF_OVERNIGHT_INHIBIT="bash $STUBS/inhibit.sh" || { bad "${FUNCNAME[0]}" "the run did not start or criterion never became ready"; return; }
  stopped_at_criterion 129 && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$WHY; rc=$rc calls='$(calls)' out=$OUT_TXT err=$ERR_TXT"
}
t_term_stops_the_run_and_keeps_the_summary() {
  signal_group h4 TERM criterion PERF_OVERNIGHT_INHIBIT="bash $STUBS/inhibit.sh" || { bad "${FUNCNAME[0]}" "the run did not start or criterion never became ready"; return; }
  stopped_at_criterion 143 && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$WHY; rc=$rc calls='$(calls)' out=$OUT_TXT err=$ERR_TXT"
}
t_rehearsal_replaces_release_gate_and_says_so() {
  setup i; echo powersave > "$T/governor"; ALLOW_NOISY=1 SLICE_FAILING=1 run
  local prof; prof="$(sed -n 's/^profile-windowed \([a-z_]*\) .*/\1/p' "$ORDER_LOG" | tr '\n' ' ' | sed 's/ $//')"
  [ $rc -eq 0 ] && ! grep -q '^release-gate' "$ORDER_LOG" && grep -q '^bench-idle-mem' "$ORDER_LOG" && grep -q '^bench-slice' "$ORDER_LOG" \
    && grep -q '^perf-latency' "$ORDER_LOG" && grep -q '^REHEARSAL' <<<"$OUT_TXT" && [ "$prof" = "scrolling unicode" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc prof='$prof' out=$OUT_TXT err=$ERR_TXT"
}
t_skip_windowed_needs_no_screen() {
  setup j; REFRESH_HZ= WAYLAND_DISPLAY= LOCKED_HINT=yes PERF_OVERNIGHT_SKIP_WINDOWED=1 run
  [ $rc -eq 0 ] && ! grep -qE '^(release-gate|profile-windowed)' "$ORDER_LOG" && row idle-30 | grep -q '^idle-30 DONE ' \
    && ! row release-gate >/dev/null \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT err=$ERR_TXT"
}
t_callgraph_follows_paranoid() {
  setup k; echo 1 > "$T/paranoid"; run
  local on; on="$(grep -c '^profile-.* CALLGRAPH=1$' "$ORDER_LOG")"
  setup k2; run
  local off; off="$(grep -c '^profile-.* CALLGRAPH=$' "$ORDER_LOG")"
  [ "$on" = 5 ] && [ "$off" = 5 ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "on=$on off=$off"
}
# Launched rather than run by `run`, so a run that never stops its inhibitor fails within finish_run's bound.
t_inhibitor_held_for_every_step_then_released() {
  setup l; launch_run INHIBIT_EXPECTED=1 PERF_OVERNIGHT_INHIBIT="bash $STUBS/inhibit.sh" && finish_run || rc=255
  inhibitor_gone && [ $rc -eq 0 ] && [ -s "$INHIBIT_LOG" ] && ! grep -q ' dead$' "$INHIBIT_LOG" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$INHIBIT_LOG" 2>/dev/null)"
}
t_a_slow_inhibitor_is_held_before_the_first_step() {
  setup l2; PERF_OVERNIGHT_INHIBIT="bash $STUBS/inhibit-slow.sh" run
  inhibitor_gone && [ $rc -eq 0 ] && [ -s "$INHIBIT_LOG" ] && ! grep -q ' dead$' "$INHIBIT_LOG" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$INHIBIT_LOG" 2>/dev/null)"
}
t_an_inhibitor_that_never_holds_warns_and_the_run_goes_on() {
  setup l3; PERF_OVERNIGHT_INHIBIT=false run
  [ $rc -eq 0 ] && grep -q 'perf-overnight: the screen-lock inhibitor (false) did not take its lock' <<<"$ERR_TXT" \
    && [ -n "$(row bench-headless)" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"
}
t_a_noisy_step_is_marked() {
  setup m; LOADAVG_FILE="$T/load.high" run
  row bench-headless | grep -q '(load 9.00)' && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "out=$OUT_TXT"
}
t_build_failure_exits_2_before_measuring() {
  setup n; BUILD_RC=1 run
  [ $rc -eq 2 ] && [ ! -s "$ORDER_LOG" ] && [ ! -e "$R/target/gate" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc"
}
t_refuses_dirty_tree()          { setup o; echo junk > "$R/untracked.txt"; run; refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"; }
t_refuses_slow_governor()       { setup p; echo powersave > "$T/governor"; run; refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"; }
t_refuses_unset_refresh_hz()    { setup q; REFRESH_HZ= run; refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"; }
t_refuses_no_wayland()          { setup r; WAYLAND_DISPLAY= run; refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"; }
t_refuses_unwritable_uinput()   { setup s; PERF_OVERNIGHT_UINPUT="$T/missing" run; refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"; }
t_refuses_locked_screen()       { setup t; LOCKED_HINT=yes run; refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"; }
t_refuses_bad_switch_base()     { setup u; SWITCH_BASE=0000000 run; refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"; }
t_refuses_unknown_argument()    { setup v; run --bogus; refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"; }
t_refuses_other_checkout() {
  setup w; local other="$T/other"; inside "$other"; mkdir -p "$other"; git -C "$other" init -q -b main
  OUT_TXT="$(cd "$other" && bash "$R/scripts/perf-overnight.sh" 2>"$T/stderr")"; rc=$?; ERR_TXT="$(cat "$T/stderr")"
  refused && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT"
}

for t in $(declare -F | awk '{ print $3 }' | grep '^t_'); do "$t"; done
echo "Passed: $PASS, Failed: $FAIL"
[ "$FAIL" = 0 ] || { printf '  %s\n' "${FAILED[@]}"; exit 1; }
