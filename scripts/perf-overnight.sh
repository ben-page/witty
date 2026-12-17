#!/usr/bin/env bash
# Overnight performance run: every measurement the performance wave starts from (#172; the wave is #5), the windowed
# gates and the headless baselines, in one unattended run, into one folder.
#
# Usage: REFRESH_HZ=<your monitor's Hz> scripts/perf-overnight.sh [--dry-run]
#   --dry-run  prints the steps it would run and exits 0; it builds and measures nothing.
#   Prints `perf-overnight: <folder>` first and the summary last. The folder is
#   target/gate/overnight-<short sha>-<UTC time>/ (`.2`, `.3` appended if it exists) and holds env.txt, one
#   NN-<step>.txt per step (its stdout and stderr), profile/ (the perf reports), and summary.txt.
#
# Steps, in order (windowed first, while the session is freshly left; the headless part does not need the screen):
#   windowed  release-gate        scripts/release-gate.sh: idle and memory, slice throughput against Alacritty,
#                                 latency with the probe-anchored trace split (perf-latency.sh runs latency-split.sh)
#             profile-windowed    scripts/profile-windowed.sh for `scrolling` and for each slice case that failed
#   headless  bench-headless      A=witty-drainbench ROUNDS=5 scripts/bench-headless.sh (`cat` and every vtebench case)
#             bench-headless-preview   the same with PREVIEW=1 (the link-preview scan on; #469)
#             thread-stats        witty-drainbench --runs 5 --thread-stats on the 100 MB file
#             thread-stats-preview     the same with --preview (#469)
#             profile-headless    scripts/profile-headless.sh for cat, scrolling, scrolling_fullscreen and dense_cells
#             criterion           cargo bench for the hot-path benches standards §3 names, each saved as the baseline
#                                 $PERF_OVERNIGHT_BASELINE (default wave-base)
#             engine-gate         ADR-0020's engine speed and memory gate, then its throughput table over the three
#                                 engines: `cargo run --release --locked --manifest-path tools/vt-reference/Cargo.toml
#                                 -- gate`, then `-- bench` (the reference engines live outside the workspace, ADR-0059)
#             ab-noise            scripts/bench-ab.sh HEAD (the A/A noise floor)
#             ab-switch           scripts/bench-ab.sh $SWITCH_BASE (default 8530aaa, the last commit on rio-vt)
#             ab-replay, ab-proc-cwd, ab-tray-update   scripts/bench-ab.sh HEAD with ROUNDS=5 for the benches
#                                 witty-agents/replay (#131), witty-platform/proc_cwd (#540) and witty-tray/update (#540)
#             flood-echo          cargo test --release -p witty-server --test flood_echo -- --ignored --nocapture, 3 runs
#                                 (the flood echo timings; #528)
#             idle-1, idle-10, idle-30   witty-drainbench --idle 30 --services with 1, 10 and 30 terminals, 3 runs each
# Each step waits up to PERF_OVERNIGHT_LOAD_WAIT seconds (default 1800) for the 1-minute load average to fall under
# MAX_LOAD (default 1.0); a step that starts above it is marked "(load L)" in the summary. With
# kernel.perf_event_paranoid <= 1 the profiles get call graphs (CALLGRAPH=1).
#
# Outcomes per step: release-gate PASS (exit 0), FAIL (1), UNFIT (2: the environment was refused; the rest of the
#   windowed part is skipped, the headless part still runs). engine-gate PASS (0), NOT MEASURED (2), FAIL (3),
#   ERROR (other). Every other step DONE (0) or ERROR (non-zero). A failing step never stops the run; exit 129, 130
#   or 143 from a step, or Ctrl-C, HUP or TERM, does. Steps after a stop are NOT RUN. The summary is written to
#   summary.txt, then printed, in every case.
# Exit:  0 every step PASS or DONE · 1 any other outcome · 2 refused (below) or the build failed · 129 hung up (HUP: the
#   terminal closed) · 130 cancelled (Ctrl-C) · 143 terminated (TERM); the last three also when a step exits with them
#
# Refuses (exit 2, before building anything): uncommitted changes; being run from inside a different checkout;
#   a CPU governor other than `performance` (unless ALLOW_NOISY=1); SWITCH_BASE not a commit; and, for the windowed
#   part, REFRESH_HZ unset, no Wayland session, /dev/uinput not writable, or a locked screen.
# ALLOW_NOISY=1 makes a rehearsal (not gate-grade): the governor is not checked, release-gate.sh (which refuses
#   ALLOW_NOISY) is replaced by its three gate scripts run one by one with ALLOW_NOISY=1, and the summary says so.
#
# Environment: REFRESH_HZ, MAX_LOAD, ALLOW_NOISY, SWITCH_BASE, PERF_OVERNIGHT_LOAD_WAIT, PERF_OVERNIGHT_BASELINE,
#   PERF_OVERNIGHT_SKIP_WINDOWED=1 (headless part only; no screen needed), PERF_OVERNIGHT_SKIP_HEADLESS=1,
#   and for tests: PERF_OVERNIGHT_SCRIPTS (the folder of the scripts it calls), PERF_OVERNIGHT_BIN (the release
#   binaries), PERF_OVERNIGHT_CARGO, PERF_OVERNIGHT_BUILD, PERF_OVERNIGHT_DATA, PERF_OVERNIGHT_UINPUT,
#   PERF_OVERNIGHT_INHIBIT (as RELEASE_GATE_INHIBIT; `none` disables it), GOVERNOR_FILE, LOADAVG_FILE, PARANOID_FILE.
#
# Before bed: `sudo cpupower frequency-set -g performance`; optionally `sudo sysctl -w kernel.perf_event_paranoid=1`;
#   approve the screen-share dialog once with `LATENCY_TARGET=witty REFRESH_HZ=<Hz> scripts/perf-latency.sh`; turn
#   off automatic screen locking if neither kde-inhibit nor systemd-inhibit exists (or the run warns that its inhibitor
#   did not take its lock; scripts/inhibitor.sh); start this script and leave the keyboard and mouse alone.
#   Morning: restore the governor and `sudo sysctl -w kernel.perf_event_paranoid=2`.
# To abort: Ctrl-C (exit 130); the folder and the summary are kept. HUP (129) and TERM (143) stop it the same way. A
#   signal to the process group (Ctrl-C, a closed terminal, `kill -- -PGID`) stops the run at once; a signal to the
#   script's pid alone stops it after the running command exits (a step's command, the build, or the load wait's 10 s
#   sleep), because bash runs a trap only after the foreground command ends.
set -uo pipefail

SCRIPTS="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
START="$PWD"
ROOT="$(git -C "$SCRIPTS" rev-parse --show-toplevel)" || { echo "perf-overnight: $SCRIPTS is not inside a git repository" >&2; exit 2; }
cd "$ROOT" || exit 2

DRY=0
case "${1:-}" in
  "") ;;
  --dry-run) DRY=1 ;;
  *) echo "perf-overnight: unknown argument '$1' (usage: scripts/perf-overnight.sh [--dry-run])" >&2; exit 2 ;;
esac

S="${PERF_OVERNIGHT_SCRIPTS:-$SCRIPTS}"
BIN="${PERF_OVERNIGHT_BIN:-$ROOT/target/release}"
CARGO="${PERF_OVERNIGHT_CARGO:-cargo}"
BUILD="${PERF_OVERNIGHT_BUILD:-cargo build --release --workspace}"
LOAD_WAIT="${PERF_OVERNIGHT_LOAD_WAIT:-1800}"
BASELINE="${PERF_OVERNIGHT_BASELINE:-wave-base}"
SWITCH_BASE="${SWITCH_BASE:-8530aaa}"
NOISY=0; [ "${ALLOW_NOISY:-}" != 1 ] || NOISY=1
WINDOWED=1; [ "${PERF_OVERNIGHT_SKIP_WINDOWED:-}" != 1 ] || WINDOWED=0
HEADLESS=1; [ "${PERF_OVERNIGHT_SKIP_HEADLESS:-}" != 1 ] || HEADLESS=0
WAYLAND_CASES=(scrolling)
HEADLESS_CASES=(cat scrolling scrolling_fullscreen dense_cells)

# The steps, in order: "<part> <name>". The names are the summary's row names and the step functions' suffixes.
STEPS=()
if [ "$WINDOWED" = 1 ]; then
  if [ "$NOISY" = 1 ]; then STEPS+=("windowed idle" "windowed slice" "windowed latency")
  else STEPS+=("windowed release-gate"); fi
  STEPS+=("windowed profile-windowed")
fi
if [ "$HEADLESS" = 1 ]; then
  STEPS+=("headless bench-headless" "headless bench-headless-preview" "headless thread-stats" "headless thread-stats-preview"
          "headless profile-headless" "headless criterion" "headless engine-gate" "headless ab-noise" "headless ab-switch"
          "headless ab-replay" "headless ab-proc-cwd" "headless ab-tray-update" "headless flood-echo"
          "headless idle-1" "headless idle-10" "headless idle-30")
fi

if [ "$DRY" = 1 ]; then
  echo "perf-overnight: dry run; would build with: $BUILD"
  [ "$NOISY" = 0 ] || echo "perf-overnight: REHEARSAL (ALLOW_NOISY=1): not gate-grade"
  for s in "${STEPS[@]}"; do echo "  ${s% *}  ${s#* }"; done
  exit 0
fi

# Refusals: before anything is built or created.
[ "${#STEPS[@]}" -gt 0 ] || { echo "perf-overnight: both parts skipped; nothing to run" >&2; exit 2; }
[ -z "$(git status --porcelain)" ] || { echo "perf-overnight: uncommitted changes; commit them first" >&2; exit 2; }
CWD_TOP="$(git -C "$START" rev-parse --show-toplevel 2>/dev/null)" || CWD_TOP=""
[ -z "$CWD_TOP" ] || [ "$CWD_TOP" = "$ROOT" ] || { echo "perf-overnight: run from $CWD_TOP, but this script belongs to $ROOT; run it from its own checkout" >&2; exit 2; }
GOV="$(cat "${GOVERNOR_FILE:-/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor}" 2>/dev/null || echo n/a)"
if [ "$GOV" != performance ]; then
  [ "$NOISY" = 1 ] || { echo "perf-overnight: CPU governor is '$GOV', not 'performance'; set it first (or ALLOW_NOISY=1 for a rehearsal)" >&2; exit 2; }
  echo "perf-overnight: CPU governor is '$GOV'; continuing because ALLOW_NOISY=1 (not gate-grade)" >&2
fi
if [ "$HEADLESS" = 1 ]; then
  git cat-file -e "$SWITCH_BASE^{commit}" 2>/dev/null || { echo "perf-overnight: SWITCH_BASE '$SWITCH_BASE' is not a commit" >&2; exit 2; }
fi
if [ "$WINDOWED" = 1 ]; then
  [ -n "${REFRESH_HZ:-}" ] || { echo "perf-overnight: set REFRESH_HZ to your monitor's refresh rate in Hz (or PERF_OVERNIGHT_SKIP_WINDOWED=1)" >&2; exit 2; }
  export REFRESH_HZ
  [ -n "${WAYLAND_DISPLAY:-}" ] || { echo "perf-overnight: no Wayland session (WAYLAND_DISPLAY unset); the windowed part needs one" >&2; exit 2; }
  UINPUT="${PERF_OVERNIGHT_UINPUT:-/dev/uinput}"
  [ -w "$UINPUT" ] || { echo "perf-overnight: $UINPUT is not writable; the latency probe needs it" >&2; exit 2; }
  LOCK="$(loginctl show-session "${XDG_SESSION_ID:-}" -p LockedHint --value 2>/dev/null || true)"
  [ "$LOCK" = no ] || { echo "perf-overnight: the screen is locked or its state is unknown (LockedHint='$LOCK'); unlock it" >&2; exit 2; }
fi
PARANOID="$(cat "${PARANOID_FILE:-/proc/sys/kernel/perf_event_paranoid}" 2>/dev/null || echo 2)"
CALLGRAPH=""; if [ "$PARANOID" -le 1 ] 2>/dev/null; then CALLGRAPH=1; fi

# INTERRUPTED: 0, or the exit code of the signal that stops the run.
INTERRUPTED=0
trap 'INTERRUPTED=130' INT
trap 'INTERRUPTED=143' TERM
trap 'INTERRUPTED=129' HUP

echo "perf-overnight: building" >&2
bash -c "$BUILD" >&2; brc=$?
if [ "$INTERRUPTED" != 0 ]; then echo "perf-overnight: stopped during the build" >&2; exit "$INTERRUPTED"; fi
[ "$brc" != 130 ] || { echo "perf-overnight: cancelled during the build" >&2; exit 130; }
[ "$brc" = 0 ] || { echo "perf-overnight: build failed" >&2; exit 2; }

SHA="$(git rev-parse HEAD)"
mkdir -p target/gate || { echo "perf-overnight: cannot create target/gate" >&2; exit 2; }
BASE="target/gate/overnight-$(git rev-parse --short HEAD)-$(date -u +%Y%m%dT%H%M%SZ)"
RUN="$BASE"; n=1
until mkdir "$RUN" 2>/dev/null; do
  n=$((n+1)); RUN="$BASE.$n"
  [ "$n" -le 100 ] || { echo "perf-overnight: cannot create a run folder under $ROOT/target/gate" >&2; exit 2; }
done
RUN="$ROOT/$RUN"; mkdir -p "$RUN/profile"
echo "perf-overnight: $RUN"

# bench-common.sh is only ever sourced in a subshell (it exports BENCH_TAG and OWNER_PID).
DATA="${PERF_OVERNIGHT_DATA:-$( (source "$SCRIPTS/bench-common.sh" >/dev/null 2>&1; echo "$DATA") )}"
{
  ( source "$SCRIPTS/bench-common.sh" >/dev/null 2>&1; env_report ) 2>/dev/null || true
  echo "governor (read): $GOV"
  echo "perf_event_paranoid: $PARANOID (call graphs: ${CALLGRAPH:-no})"
  echo "sha: $SHA"
  echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "refresh_hz: ${REFRESH_HZ:-n/a}"
  echo "switch_base: $SWITCH_BASE ($(git rev-parse "$SWITCH_BASE^{commit}" 2>/dev/null || echo n/a))"
  echo "allow_noisy: $NOISY"
} > "$RUN/env.txt" 2>&1

# Screen-lock inhibitor for the whole run, held before the first step.
source "$SCRIPTS/inhibitor.sh"
trap stop_inhibitor EXIT

load_now() { cut -d' ' -f1 "${LOADAVG_FILE:-/proc/loadavg}" 2>/dev/null || echo 0; }
quiet() { awk -v l="$1" -v m="${MAX_LOAD:-1.0}" 'BEGIN { exit !(l < m) }'; }
wait_for_load() {
  local waited=0 load
  while :; do
    load="$(load_now)"
    quiet "$load" && return 0
    [ "$waited" -lt "$LOAD_WAIT" ] || return 0
    [ "$INTERRUPTED" = 0 ] || return 0
    echo "perf-overnight: load average $load is not under ${MAX_LOAD:-1.0}; waiting ($waited of $LOAD_WAIT s)" >&2
    sleep 10; waited=$((waited+10))
  done
}

# keep_profiles <prefix>: copies target/profile/<prefix>-*.txt (the reports; the .data recordings stay) into the run.
keep_profiles() { cp "$ROOT"/target/profile/"$1"-*.txt "$RUN/profile/" 2>/dev/null || true; }

# The slice output to read failing cases from: release-gate's slice.txt, or the rehearsal's slice step.
SLICE_OUT=""
failing_cases() {
  [ -n "$SLICE_OUT" ] && [ -s "$SLICE_OUT" ] || return 0
  grep -E '( FAIL$| FAIL \(no samples)' "$SLICE_OUT" | awk '{ print $1 }' | sort -u
}

# going <rc>: returns 0 while the run goes on after a command that exited <rc>; else the code that stops it: a trapped
# signal's, or <rc> if it is 129, 130 or 143.
going() {
  [ "$INTERRUPTED" = 0 ] || return "$INTERRUPTED"
  case "$1" in 129|130|143) return "$1" ;; esac
  return 0
}
# one <rc>: inside a step's loop, records a failed command in the caller's `rc` and returns the code that stops the run,
# if one does (going), so the loop returns it: `one "$?" || return`.
one() {
  going "$1" || return
  [ "$1" = 0 ] || rc=1
  return 0
}

# Step functions: each prints to stdout/stderr (captured into NN-<name>.txt) and returns the step's exit code.
step_release-gate() {
  local out rc folder
  out="$(mktemp)"
  # tee ignores INT, TERM and HUP, so a signal to the process group still lets it record what the gate prints as it
  # stops.
  bash "$S/release-gate.sh" 2>&1 | ( trap '' INT TERM HUP; exec tee "$out" ); rc="${PIPESTATUS[0]}"
  folder="$(sed -n 's/^release-gate: \(\/.*\)$/\1/p;T;q' "$out")"
  rm -f "$out"
  if [ -n "$folder" ]; then echo "$folder" > "$RUN/release-gate-folder.txt"; SLICE_OUT="$folder/slice.txt"; fi
  return "$rc"
}
step_idle()    { bash "$S/bench-idle-mem.sh"; }
step_slice()   { OUT="$RUN/slice" bash "$S/bench-slice.sh"; }
step_latency() { LATENCY_TARGET=witty bash "$S/perf-latency.sh"; }
step_profile-windowed() {
  local c rc=0 cases
  cases="$( { printf '%s\n' "${WAYLAND_CASES[@]}"; failing_cases; } | awk '!seen[$0]++')"
  for c in $cases; do
    echo "== profile-windowed $c"
    CALLGRAPH="$CALLGRAPH" bash "$S/profile-windowed.sh" "$c"; one "$?" || return
  done
  keep_profiles windowed
  return "$rc"
}
step_bench-headless() { A="$BIN/witty-drainbench" ROUNDS=5 OUT="$RUN/bench-headless" bash "$S/bench-headless.sh"; }
step_bench-headless-preview() { A="$BIN/witty-drainbench" ROUNDS=5 PREVIEW=1 OUT="$RUN/bench-headless-preview" bash "$S/bench-headless.sh"; }
step_thread-stats()   { "$BIN/witty-drainbench" --runs 5 --thread-stats "$DATA"; }
step_thread-stats-preview() { "$BIN/witty-drainbench" --runs 5 --thread-stats --preview "$DATA"; }
step_profile-headless() {
  local c rc=0
  for c in "${HEADLESS_CASES[@]}"; do
    echo "== profile-headless $c"
    DRAINBENCH="$BIN/witty-drainbench" CALLGRAPH="$CALLGRAPH" bash "$S/profile-headless.sh" "$c"; one "$?" || return
  done
  keep_profiles headless
  return "$rc"
}
step_criterion() {
  local pb rc=0
  for pb in "witty-vt state_vt" "witty-vt history" "witty-vt search" "witty-term pipeline" "witty-ui grid_apply" \
            "witty-ui frame" "witty-render prepare" "witty-render build_row" "witty-render atlas" "vt-diff feed"; do
    echo "== cargo bench -p ${pb% *} --bench ${pb#* } -- --save-baseline $BASELINE"
    $CARGO bench -p "${pb% *}" --bench "${pb#* }" -- --save-baseline "$BASELINE"; one "$?" || return
  done
  return "$rc"
}
VT_REFERENCE=(run --release --locked --manifest-path tools/vt-reference/Cargo.toml --)
step_engine-gate() {
  local rc
  $CARGO "${VT_REFERENCE[@]}" gate; rc=$?
  going "$rc" || return
  echo "== vt-reference bench"
  $CARGO "${VT_REFERENCE[@]}" bench || [ "$rc" != 0 ] || rc=1
  return "$rc"
}
step_ab-noise()  { bash "$S/bench-ab.sh" HEAD; }
step_ab-switch() { bash "$S/bench-ab.sh" "$SWITCH_BASE"; }
step_ab-replay()     { BENCH=witty-agents/replay ROUNDS=5 bash "$S/bench-ab.sh" HEAD; }
step_ab-proc-cwd()   { BENCH=witty-platform/proc_cwd ROUNDS=5 bash "$S/bench-ab.sh" HEAD; }
step_ab-tray-update() { BENCH=witty-tray/update ROUNDS=5 bash "$S/bench-ab.sh" HEAD; }
step_flood-echo() {
  local i rc=0
  for i in 1 2 3; do
    echo "== flood echo, run $i"
    $CARGO test --release -p witty-server --test flood_echo -- --ignored --nocapture; one "$?" || return
  done
  return "$rc"
}
idle_n() {
  local i rc=0
  for i in 1 2 3; do
    echo "== idle, $1 terminal(s), run $i"
    "$BIN/witty-drainbench" --idle 30 --services --cwd "$ROOT" --terminals "$1"; one "$?" || return
  done
  return "$rc"
}
step_idle-1()  { idle_n 1; }
step_idle-10() { idle_n 10; }
step_idle-30() { idle_n 30; }

# outcome <name> <rc>: the summary word for a finished step.
outcome() {
  case "$1:$2" in
    release-gate:0|idle:0|slice:0|latency:0|engine-gate:0) echo PASS ;;
    release-gate:1|idle:1|slice:1|latency:1|engine-gate:3)  echo FAIL ;;
    release-gate:2|idle:2|slice:2|latency:2) echo UNFIT ;;
    engine-gate:2) echo "NOT MEASURED" ;;
    *:0) echo DONE ;;
    *) echo ERROR ;;
  esac
}

declare -A RESULT NOTE
STOP=0          # 0, or the exit code that stopped the run
WINDOWED_OFF=0  # 1 once the environment was refused for the windowed part
i=0
start_inhibitor perf-overnight "overnight performance run" "${PERF_OVERNIGHT_INHIBIT:-}"
for s in "${STEPS[@]}"; do
  part="${s% *}"; name="${s#* }"; i=$((i+1))
  [ "$STOP" = 0 ] || break
  [ "$INTERRUPTED" = 0 ] || { STOP=$INTERRUPTED; break; }
  if [ "$part" = windowed ] && [ "$WINDOWED_OFF" = 1 ]; then NOTE[$name]="skipped: the windowed environment was refused"; continue; fi
  wait_for_load
  [ "$INTERRUPTED" = 0 ] || { STOP=$INTERRUPTED; break; }
  load="$(load_now)"; quiet "$load" || NOTE[$name]="(load $load)"
  out="$RUN/$(printf '%02d' "$i")-$name.txt"
  echo "perf-overnight: running $name" >&2
  t0=$(date +%s)
  # tee ignores INT, TERM and HUP, so a signal to the process group still lets it record what the step printed while
  # it stops, and the step's cleanup output finds its pipe open.
  "step_$name" > >( trap '' INT TERM HUP; exec tee "$out" >&2 ) 2>&1; rc=$?
  wait $! 2>/dev/null
  dur=$(( $(date +%s) - t0 ))
  going "$rc"; stop=$?
  if [ "$stop" != 0 ]; then
    STOP=$stop; NOTE[$name]="stopped: exit $stop"; break
  fi
  RESULT[$name]="$(outcome "$name" "$rc")"
  NOTE[$name]="${NOTE[$name]:+${NOTE[$name]} }exit $rc, ${dur} s, $(basename "$out")"
  [ "$name" != slice ] || SLICE_OUT="$out"
  [ "${RESULT[$name]}" != UNFIT ] || WINDOWED_OFF=1
done

summary() {
  local s name res
  echo "perf-overnight summary ($(git rev-parse --short HEAD), REFRESH_HZ=${REFRESH_HZ:-n/a})"
  [ "$NOISY" = 0 ] || echo "REHEARSAL (ALLOW_NOISY=1): not gate-grade"
  for s in "${STEPS[@]}"; do
    name="${s#* }"; res="${RESULT[$name]:-NOT RUN}"
    echo "$name $res${NOTE[$name]:+ ${NOTE[$name]}}"
  done
  [ ! -s "$RUN/release-gate-folder.txt" ] || echo "release-gate folder: $(cat "$RUN/release-gate-folder.txt")"
  echo "folder: $RUN"
}
# Written before it is printed: printing to a hung-up terminal fails, and the file must still hold it.
summary > "$RUN/summary.txt"; cat "$RUN/summary.txt"
# A signal after the steps' own checks (during the summary) still sets the exit code.
[ "$INTERRUPTED" = 0 ] || STOP=$INTERRUPTED
[ "$STOP" = 0 ] || exit "$STOP"
for s in "${STEPS[@]}"; do
  case "${RESULT[${s#* }]:-NOT RUN}" in PASS|DONE) ;; *) exit 1 ;; esac
done
exit 0
