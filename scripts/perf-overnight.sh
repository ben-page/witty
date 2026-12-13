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
#   headless  bench-headless      A=jetty-drainbench ROUNDS=5 scripts/bench-headless.sh (`cat` and every vtebench case)
#             thread-stats        jetty-drainbench --runs 5 --thread-stats on the 100 MB file
#             profile-headless    scripts/profile-headless.sh for cat, scrolling, scrolling_fullscreen and dense_cells
#             criterion           cargo bench for the hot-path benches standards §3 names, each saved as the baseline
#                                 $PERF_OVERNIGHT_BASELINE (default wave-base)
#             engine-gate         ADR-0020's engine speed and memory gate, then its throughput table over the three
#                                 engines: `cargo run --release --locked --manifest-path tools/vt-reference/Cargo.toml
#                                 -- gate`, then `-- bench` (the reference engines live outside the workspace, ADR-0031)
#             ab-noise            scripts/bench-ab.sh HEAD (the A/A noise floor)
#             ab-switch           scripts/bench-ab.sh $SWITCH_BASE (default 8530aaa, the last commit on rio-vt)
#             idle-1, idle-10, idle-30   jetty-drainbench --idle 30 --services with 1, 10 and 30 terminals, 3 runs each
# Each step waits up to PERF_OVERNIGHT_LOAD_WAIT seconds (default 1800) for the 1-minute load average to fall under
# MAX_LOAD (default 1.0); a step that starts above it is marked "(load L)" in the summary. With
# kernel.perf_event_paranoid <= 1 the profiles get call graphs (CALLGRAPH=1).
#
# Outcomes per step: release-gate PASS (exit 0), FAIL (1), UNFIT (2: the environment was refused; the rest of the
#   windowed part is skipped, the headless part still runs). engine-gate PASS (0), NOT MEASURED (2), FAIL (3),
#   ERROR (other). Every other step DONE (0) or ERROR (non-zero). A failing step never stops the run; exit 130 from
#   a step, or Ctrl-C, does. Steps after a stop are NOT RUN.
# Exit:  0 every step PASS or DONE · 1 any other outcome · 2 refused (below) or the build failed · 130 cancelled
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
#   approve the screen-share dialog once with `LATENCY_TARGET=jetty REFRESH_HZ=<Hz> scripts/perf-latency.sh`; turn
#   off automatic screen locking if neither kde-inhibit nor systemd-inhibit exists; start this script and leave the
#   keyboard and mouse alone. Morning: restore the governor and `sudo sysctl -w kernel.perf_event_paranoid=2`.
# To abort: Ctrl-C (exit 130); the folder and the summary are kept.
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
  STEPS+=("headless bench-headless" "headless thread-stats" "headless profile-headless" "headless criterion"
          "headless engine-gate" "headless ab-noise" "headless ab-switch" "headless idle-1" "headless idle-10" "headless idle-30")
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

INTERRUPTED=0
trap 'INTERRUPTED=1' INT

echo "perf-overnight: building" >&2
bash -c "$BUILD" >&2; brc=$?
[ "$brc" != 130 ] && [ "$INTERRUPTED" = 0 ] || { echo "perf-overnight: cancelled during the build" >&2; exit 130; }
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

INHIBIT_PID=""
start_inhibitor() {
  local cmd="${PERF_OVERNIGHT_INHIBIT:-}"
  if [ -z "$cmd" ]; then
    if command -v kde-inhibit >/dev/null 2>&1; then cmd="kde-inhibit --power --screenSaver sleep infinity"
    elif command -v systemd-inhibit >/dev/null 2>&1; then cmd='systemd-inhibit --what=idle:sleep --who=perf-overnight --why="overnight performance run" sleep infinity'
    else echo "perf-overnight: no kde-inhibit or systemd-inhibit; turn off automatic screen locking and blanking for this run" >&2; return 0
    fi
  fi
  [ "$cmd" != none ] || return 0
  setsid bash -c "$cmd" >/dev/null 2>&1 </dev/null &
  INHIBIT_PID=$!
}
stop_inhibitor() {
  [ -z "$INHIBIT_PID" ] || { kill -- "-$INHIBIT_PID" 2>/dev/null || kill "$INHIBIT_PID" 2>/dev/null; wait "$INHIBIT_PID" 2>/dev/null; }
  INHIBIT_PID=""
}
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

# one <rc>: inside a step's loop, records a failed command in the caller's `rc` and returns 1 if the run was cancelled
# (the command exited 130 or Ctrl-C was pressed), so the loop stops with 130.
one() {
  [ "$1" != 130 ] && [ "$INTERRUPTED" = 0 ] || return 1
  [ "$1" = 0 ] || rc=1
  return 0
}

# Step functions: each prints to stdout/stderr (captured into NN-<name>.txt) and returns the step's exit code.
step_release-gate() {
  local out rc folder
  out="$(mktemp)"
  bash "$S/release-gate.sh" 2>&1 | ( trap '' INT; exec tee "$out" ); rc="${PIPESTATUS[0]}"
  folder="$(sed -n 's/^release-gate: \(\/.*\)$/\1/p' "$out" | head -1)"
  rm -f "$out"
  if [ -n "$folder" ]; then echo "$folder" > "$RUN/release-gate-folder.txt"; SLICE_OUT="$folder/slice.txt"; fi
  return "$rc"
}
step_idle()    { bash "$S/bench-idle-mem.sh"; }
step_slice()   { OUT="$RUN/slice" bash "$S/bench-slice.sh"; }
step_latency() { LATENCY_TARGET=jetty bash "$S/perf-latency.sh"; }
step_profile-windowed() {
  local c rc=0 cases
  cases="$( { printf '%s\n' "${WAYLAND_CASES[@]}"; failing_cases; } | awk '!seen[$0]++')"
  for c in $cases; do
    echo "== profile-windowed $c"
    CALLGRAPH="$CALLGRAPH" bash "$S/profile-windowed.sh" "$c"; one "$?" || return 130
  done
  keep_profiles windowed
  return "$rc"
}
step_bench-headless() { A="$BIN/jetty-drainbench" ROUNDS=5 OUT="$RUN/bench-headless" bash "$S/bench-headless.sh"; }
step_thread-stats()   { "$BIN/jetty-drainbench" --runs 5 --thread-stats "$DATA"; }
step_profile-headless() {
  local c rc=0
  for c in "${HEADLESS_CASES[@]}"; do
    echo "== profile-headless $c"
    DRAINBENCH="$BIN/jetty-drainbench" CALLGRAPH="$CALLGRAPH" bash "$S/profile-headless.sh" "$c"; one "$?" || return 130
  done
  keep_profiles headless
  return "$rc"
}
step_criterion() {
  local pb rc=0
  for pb in "jetty-vt state_vt" "jetty-vt history" "jetty-vt search" "jetty-term pipeline" "jetty-ui grid_apply" \
            "jetty-render prepare" "jetty-render build_row" "jetty-render atlas" "vt-diff feed"; do
    echo "== cargo bench -p ${pb% *} --bench ${pb#* } -- --save-baseline $BASELINE"
    $CARGO bench -p "${pb% *}" --bench "${pb#* }" -- --save-baseline "$BASELINE"; one "$?" || return 130
  done
  return "$rc"
}
VT_REFERENCE=(run --release --locked --manifest-path tools/vt-reference/Cargo.toml --)
step_engine-gate() {
  local rc
  $CARGO "${VT_REFERENCE[@]}" gate; rc=$?
  [ "$rc" != 130 ] && [ "$INTERRUPTED" = 0 ] || return 130
  echo "== vt-reference bench"
  $CARGO "${VT_REFERENCE[@]}" bench || [ "$rc" != 0 ] || rc=1
  return "$rc"
}
step_ab-noise()  { bash "$S/bench-ab.sh" HEAD; }
step_ab-switch() { bash "$S/bench-ab.sh" "$SWITCH_BASE"; }
idle_n() {
  local i rc=0
  for i in 1 2 3; do
    echo "== idle, $1 terminal(s), run $i"
    "$BIN/jetty-drainbench" --idle 30 --services --cwd "$ROOT" --terminals "$1"; one "$?" || return 130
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
start_inhibitor
for s in "${STEPS[@]}"; do
  part="${s% *}"; name="${s#* }"; i=$((i+1))
  [ "$STOP" = 0 ] || break
  [ "$INTERRUPTED" = 0 ] || { STOP=130; break; }
  if [ "$part" = windowed ] && [ "$WINDOWED_OFF" = 1 ]; then NOTE[$name]="skipped: the windowed environment was refused"; continue; fi
  wait_for_load
  [ "$INTERRUPTED" = 0 ] || { STOP=130; break; }
  load="$(load_now)"; quiet "$load" || NOTE[$name]="(load $load)"
  out="$RUN/$(printf '%02d' "$i")-$name.txt"
  echo "perf-overnight: running $name" >&2
  t0=$(date +%s)
  "step_$name" > >( trap '' INT; exec tee "$out" >&2 ) 2>&1; rc=$?
  wait $! 2>/dev/null
  dur=$(( $(date +%s) - t0 ))
  if [ "$rc" = 130 ] || [ "$INTERRUPTED" != 0 ]; then
    STOP=130; NOTE[$name]="stopped: exit 130"; break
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
summary | tee "$RUN/summary.txt"
[ "$STOP" = 0 ] || exit "$STOP"
for s in "${STEPS[@]}"; do
  case "${RESULT[${s#* }]:-NOT RUN}" in PASS|DONE) ;; *) exit 1 ;; esac
done
exit 0
