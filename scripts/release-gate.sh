#!/usr/bin/env bash
# Release gate: runs the three windowed gates in one sitting, then prints and saves a pass/fail summary.
#   1. scripts/bench-idle-mem.sh   idle CPU and memory
#   2. scripts/bench-slice.sh      scroll/cat throughput against Alacritty (its defaults)
#   3. scripts/perf-latency.sh     keystroke latency against Alacritty, LATENCY_TARGET=witty
# After them (they are not disturbed, and it is no measurement) it runs witty-dbus's real-daemon test suite, the
#   `#[ignore]`d tests against a private dbus-daemon, through scripts/check-ignored.sh dbus (the one definition of that
#   command); it is skipped, with a line saying so, when dbus-daemon is not on PATH.
# Usage: REFRESH_HZ=<your monitor's Hz> scripts/release-gate.sh     (from a clean checkout; takes about 25 minutes)
#   Prints `release-gate: <folder>` first and the summary table last; the folder is
#   target/gate/<short sha>-<UTC time>/ (`.2`, `.3` appended if it exists) and holds env.txt (environment, full
#   sha, date), idle.txt, slice.txt, latency.txt, dbus.txt (each gate's stdout and stderr), summary.txt and slice/.
#   It runs on any clean commit and does not check the branch (a release is a commit on main). It measures the
#   checkout the script lives in (as the gate scripts do), so run it from that checkout's own copy.
# Refuses (exit 2, before building anything): uncommitted changes, REFRESH_HZ unset or empty, ALLOW_NOISY=1
#   (a noisy run is not gate-grade; use the individual scripts for those), BENCH_TRAY set to anything but empty or 0
#   (bench-idle-mem.sh sets it from TRAY_RUNS, and the other gates need it off), a tray run (TRAY_RUNS unset or 1)
#   without the idle gate's bus daemon on PATH (BENCH_DBUS_DAEMON's program, else dbus-daemon; TRAY_RUNS=0 skips the
#   tray), being run from inside a different git checkout than the script's own, a CPU governor other than
#   `performance`, a locked screen, and reference tools (Alacritty, hyperfine, vtebench, the 100 MB test file) that
#   are missing or off the pins in bench-common.sh: it names each with what it found and points to
#   scripts/bench-setup.sh, which installs them (the pin check is last, so a refused run builds nothing).
# Before each gate it waits up to RELEASE_GATE_LOAD_WAIT seconds (default 300, polling every 10 s) for the 1-minute
# load average to fall under MAX_LOAD (default 1.0), then runs the preflight (governor, load, screen lock).
# Gate outcomes: exit 0 is PASS only with the gate's pass line present and no fail line (slice `PASS: every case`,
#   idle a `PASS ` line and no `FAIL ` line, latency `gate: PASS`). Exit 1, any other exit 0, or any other
#   non-zero exit except 2, 129, 130 and 143 is FAIL, and the run continues. Exit 2 stops the run; so do 129, 130 and
#   143. Gates after a stop are NOT RUN. The summary is written to summary.txt, then printed, in every case.
# D-Bus suite outcome: PASS (exit 0), FAIL (any other exit: the gate fails, exit 1), SKIPPED (no dbus-daemon: the gate
#   does not fail) or NOT RUN (the run stopped before it); one `dbus` row in the summary.
# Exit:  0 all gates pass (a skipped D-Bus suite does not fail the gate) · 1 a gate or the D-Bus suite failed · 2 refused, preflight refused, build failed or a gate reported an
#   unfit environment · 129 hung up (HUP: the terminal closed) · 130 cancelled (Ctrl-C) · 143 terminated (TERM); the
#   last three also when a gate exits with them
# Environment: REFRESH_HZ (required). Every variable the gate scripts read is classified once, in the block below
#   `set -uo pipefail`, which the repo tests read.
#   Seams replace what is measured or judged, so any one set (the empty string too) is refused (exit 2, before the
#   build) unless RELEASE_GATE_TEST=1, which labels the run TEST RUN in env.txt and on the summary's first line:
#   RELEASE_GATE_IDLE, RELEASE_GATE_SLICE, RELEASE_GATE_LATENCY   paths of the gate scripts
#   RELEASE_GATE_DBUS       command for the real-daemon D-Bus suite (default: scripts/check-ignored.sh dbus)
#   RELEASE_GATE_DBUS_DAEMON  the program looked up on PATH to decide whether that suite runs (default: dbus-daemon)
#   RELEASE_GATE_BUILD      build command (default: bench-common.sh's build_release_apps, each app alone, --locked)
#   RELEASE_GATE_PREFLIGHT  command run before each gate (default: bench-common.sh's `preflight`, in a subshell)
#   GOVERNOR_FILE, LOADAVG_FILE   what the governor and load checks read
#   BENCH_DBUS_DAEMON       the program the idle gate runs as its private session bus (default: dbus-daemon)
#   Knobs change how a run measures or waits: each one set (a default value too) is written to env.txt and named on
#   the summary's first line, so a stale `CASES=scrolling` shows. BENCH_TOOLS (the reference tools; default <primary
#   clone>/target/bench-tools), MAX_LOAD, CASES, ROUNDS, RUNS, MAX_SECS, COLS, ROWS, SPIKE, SPIKE_BIN, SUMMARY_ONLY,
#   TRAY_RUNS, IDLE_AGENT (as in the gate scripts), BENCH_TRAY (only empty or 0; refused above), and
#   RELEASE_GATE_LOAD_WAIT  seconds
#   RELEASE_GATE_INHIBIT    a command that holds an inhibition while it runs the command given after it, held for
#                           the whole run, from before the first gate to every exit, to stop the screen locking
#                           (default: `kde-inhibit --power --screenSaver`, else `systemd-inhibit --what=idle:sleep
#                           ...`, else none with a warning; scripts/inhibitor.sh); `none` disables it
#   The variables the binaries read that change a run (BINARY_ENV in the block: WITTY_LOG, WGPU_POWER_PREF, ...) are
#   recorded the same way, as `binary env: NAME=value` lines and `binary env: <names>` (or `none`) on the first line.
#   The session's and the handoff variables (BINARY_ENV_UNRECORDED: HOME, WITTY_TERMINAL_ID, ...) are not.
# Needs a graphical Wayland session and /dev/uinput access. While it runs it opens terminal windows and types
# into them, so do not touch the keyboard or mouse until it finishes. It holds a screen-lock inhibitor (above); with
# none available, turn off automatic screen locking first. The first latency run opens a screen-share dialog: approve
# it beforehand with a separate `LATENCY_TARGET=witty REFRESH_HZ=<Hz> scripts/perf-latency.sh` run (the choice is
# saved), so it does not appear mid-run.
# To abort: press Ctrl-C in the terminal running this script (exit 130); the folder and the summary are kept. HUP (129)
# and TERM (143) stop it the same way. A signal to the process group (Ctrl-C, a closed terminal, `kill -- -PGID`)
# stops the run at once; a signal to the script's pid alone stops it after the running step exits (a gate, the build,
# or the load wait's 10 s sleep), because bash runs a trap only after the foreground command ends.
set -uo pipefail

# classification:begin
# Every variable the gate scripts read from the environment with a default; scripts/tests/repo.test.sh fails on one
# not listed here.
SEAMS=(RELEASE_GATE_IDLE RELEASE_GATE_SLICE RELEASE_GATE_LATENCY RELEASE_GATE_DBUS RELEASE_GATE_DBUS_DAEMON RELEASE_GATE_BUILD RELEASE_GATE_PREFLIGHT GOVERNOR_FILE LOADAVG_FILE
  BENCH_DBUS_DAEMON)
KNOBS=(BENCH_TOOLS BENCH_TRAY CASES COLS IDLE_AGENT MAX_LOAD MAX_SECS RELEASE_GATE_INHIBIT RELEASE_GATE_LOAD_WAIT ROUNDS ROWS RUNS
  SPIKE SPIKE_BIN SUMMARY_ONLY TRAY_RUNS)
REQUIRED=(REFRESH_HZ)
INTERNAL=(
  'RELEASE_GATE_TEST|the test flag itself: it permits the seams and labels the run'
  'ALLOW_NOISY|refused above (exit 2), so it is never set in a run'
  'BENCH_TAG|handoff inside a gate script: marks the processes it started; the gate unsets a caller'"'"'s'
  'OWNER_PID|handoff inside a gate script: which shell cleans up; the gate unsets a caller'"'"'s'
  'JROOT|handoff inside a gate script: its private XDG root; the gate unsets a caller'"'"'s'
  'BENCH_HEADLESS|set by the gate for its own sourcing of bench-common.sh; the gate unsets a caller'"'"'s'
  'BENCH_NO_OUT|set by the gate for its own sourcing of bench-common.sh; the gate unsets a caller'"'"'s'
  'BENCH_BUS|set by bench-common.sh'"'"'s private_bus_start in the idle gate'"'"'s own shell; sourcing bench-common.sh clears a caller'"'"'s'
  'OUT|set by the gate for the slice gate (the run folder); a caller'"'"'s value is overridden'
  'LATENCY_TARGET|set by the gate to witty for the latency gate; a caller'"'"'s value is overridden'
  'WAYLAND_DISPLAY|the graphical session: the compositor the windows reach; not chosen per run'
  'XDG_RUNTIME_DIR|the session'"'"'s: where the compositor'"'"'s socket is; the gate scripts give the binaries their own (bench-common.sh'"'"'s JENV)'
  'XDG_SESSION_ID|the graphical session: whose screen lock is checked; not chosen per run'
  'XDG_SESSION_TYPE|the graphical session, recorded in env.txt, not chosen per run'
  'XDG_CURRENT_DESKTOP|the graphical session, recorded in env.txt, not chosen per run'
)
# Every variable the binaries under apps/ read that changes what they do in a run: each one set (the empty string
# too) is written to env.txt and named on the summary's first line. scripts/tests/repo.test.sh fails on a read it sees
# in neither this list nor the next; the names read through a closure or inside a library are listed by hand.
BINARY_ENV=(WITTY_LATENCY_TRACE WITTY_LOG WITTY_TAKEOVER_FAIL WITTY_TAKEOVER_HOLD WITTY_TAKEOVER_HOLD_BIND
  WITTY_TAKEOVER_PROTO WITTY_TEST_PANIC_FILE WGPU_POWER_PREF)
BINARY_ENV+=(WITTY_TEST_HOLD_KEEPER WITTY_TEST_HOLD_START WITTY_TEST_KILL_AFTER_REGISTER)
# Read inside libraries, so listed by hand: the variables that choose the GPU, its driver or wgpu's backend. WGPU_BACKEND
# (egui-wgpu's default setup, which witty-ui keeps); DRI_PRIME, MESA_LOADER_DRIVER_OVERRIDE and MESA_VK_DEVICE_SELECT
# (Mesa); VK_ICD_FILENAMES and VK_DRIVER_FILES (the Vulkan loader); __NV_PRIME_RENDER_OFFLOAD (NVIDIA's driver).
BINARY_ENV+=(DRI_PRIME MESA_LOADER_DRIVER_OVERRIDE MESA_VK_DEVICE_SELECT VK_DRIVER_FILES VK_ICD_FILENAMES WGPU_BACKEND
  __NV_PRIME_RENDER_OFFLOAD)
# Read by wgpu through egui-wgpu's default setup (its instance flags and backend options), listed by hand: the ones
# that change a run's cost (validation, debug, labels) or the adapter and GL context chosen, on Linux.
BINARY_ENV+=(WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER WGPU_DEBUG WGPU_DISCARD_HAL_LABELS WGPU_GLES_MINOR_VERSION
  WGPU_GL_DEBUG_FNS WGPU_GPU_BASED_VALIDATION WGPU_STRICT_WEBGPU_COMPLIANCE WGPU_VALIDATION)
# What the binaries read that is not recorded: the session's, the user's own setup, and the handoffs between
# processes (a run started from a Witty terminal carries Witty's own; recording them would name them on every such run).
# A name the gate scripts read too is also in INTERNAL, with the same reason (scripts/tests/repo.test.sh checks it).
BINARY_ENV_UNRECORDED=(
  'HOME|the session'"'"'s; the gate scripts set the XDG folders derived from it (bench-common.sh'"'"'s JENV)'
  'XDG_RUNTIME_DIR|the session'"'"'s: where the compositor'"'"'s socket is; the gate scripts give the binaries their own (bench-common.sh'"'"'s JENV)'
  'XDG_STATE_HOME|the session'"'"'s; the gate scripts set their own (bench-common.sh'"'"'s JENV)'
  'XDG_CONFIG_HOME|the session'"'"'s; the gate scripts set their own (bench-common.sh'"'"'s JENV)'
  'XDG_DATA_HOME|the session'"'"'s: where an opened file'"'"'s desktop app is named from'
  'XDG_DATA_DIRS|the session'"'"'s: where an opened file'"'"'s desktop app is named from, and passed on to a fish terminal'
  'WAYLAND_DISPLAY|the graphical session: the compositor the windows reach; not chosen per run'
  'WAYLAND_SOCKET|handoff from a parent: the one Wayland connection it opened for the window, so no second one is made'
  'DISPLAY|the graphical session, not chosen per run'
  'DBUS_SESSION_BUS_ADDRESS|the session'"'"'s bus, passed on to the terminals; not chosen per run (the idle gate gives the binaries a private one: bench-common.sh'"'"'s private_bus_start)'
  'SSH_AUTH_SOCK|the session'"'"'s agent, passed on to the terminals (apps/client client_env)'
  'XDG_ACTIVATION_TOKEN|handoff from the launcher: the token that raises the new window, one per launch'
  'DESKTOP_STARTUP_ID|handoff from the launcher: the X11 startup id, one per launch'
  'WITTY_TERMINAL_ID|handoff to the hook client: set in every shell Witty starts, read only by `witty-server hook`'
  'WITTY_HOOK_SOCKET|handoff to the hook client: set in every shell Witty starts, read only by `witty-server hook`'
  'WITTY_GIT_ASKPASS_SOCKET|private socket for one Git command and its prompt helper'
  'WITTY_GIT_ASKPASS_OWNER|server process expected by the prompt helper for this command'
  'WITTY_GIT_ASKPASS_CAPS|single-use capabilities for a private Git prompt, never record'
  'WITTY_TRAY_LAUNCH_TOKEN|handoff to the tray helper: says which launch of the server it is, one per launch'
  'SHELL|the user'"'"'s: the terminals'"'"' last fallback shell, after the setting and the passwd entry'
  'ZDOTDIR|the user'"'"'s zsh setup, passed on to a zsh terminal (witty-pty integration, through shells.rs)'
  'VISUAL|the user'"'"'s editor, run only when a file is opened in it from a terminal'
  'EDITOR|the user'"'"'s editor, run only when a file is opened in it from a terminal'
  'CLAUDE_CONFIG_DIR|the user'"'"'s Claude Code folder (else $HOME/.claude), where the agent hooks go (witty-agents from_vars)'
  'WITTY_PLATFORM_REDIRECT_CHILD|read only by witty-platform'"'"'s own unit test (an inline test module, in unix/process.rs)'
  'WITTY_TEST_ZONE_CHILD|read only by witty-platform'"'"'s own unit test (an inline test module, in unix/time.rs)'
  'WITTY_PLATFORM_PARENT_DEATH_CHILD|read only by witty-platform'"'"'s own unit test (an inline test module, in unix/parent_death.rs)'
  'WITTY_TRAY|the gate scripts set it (witty_server_start from BENCH_TRAY; the latency probe sets 0), so a caller'"'"'s value never reaches a measured binary'
)
# classification:end

# A caller's bench-internal state must not reach the gate scripts: they would take it for their own.
unset BENCH_TAG OWNER_PID JROOT BENCH_HEADLESS BENCH_NO_OUT

SCRIPTS="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
START="$PWD"
# The root is the checkout this script lives in, as for the gate scripts: running it from another checkout must not
# build and label one tree while measuring another.
ROOT="$(git -C "$SCRIPTS" rev-parse --show-toplevel)" || { echo "release-gate: $SCRIPTS is not inside a git repository" >&2; exit 2; }
cd "$ROOT" || exit 2

# Refusals: before anything is built or created.
[ -z "$(git status --porcelain)" ] || { echo "release-gate: uncommitted changes; commit or stash them first" >&2; exit 2; }
[ -n "${REFRESH_HZ:-}" ] || { echo "release-gate: set REFRESH_HZ to your monitor's refresh rate in Hz" >&2; exit 2; }
[ "${ALLOW_NOISY:-}" != 1 ] || { echo "release-gate: refuses ALLOW_NOISY=1 (not gate-grade); use the individual scripts for noisy runs" >&2; exit 2; }
export REFRESH_HZ
# Seams: refused unless this is a test run (a seam set to the empty string is set).
if [ "${RELEASE_GATE_TEST:-}" != 1 ]; then
  used=()
  for v in "${SEAMS[@]}"; do [ -z "${!v+x}" ] || used+=("$v"); done
  [ "${#used[@]}" = 0 ] || {
    echo "release-gate: ${used[*]} replace(s) what the gate measures or judges; refused unless RELEASE_GATE_TEST=1 (a test run)" >&2
    exit 2
  }
fi
# The tray. bench-idle-mem.sh sets BENCH_TRAY from TRAY_RUNS, and the other gates start no private bus and refuse it
# on, so a caller's value would stop the run at the slice gate, after the idle gate has run.
case ${BENCH_TRAY:-0} in
  0 | "") ;;
  *) echo "release-gate: refuses BENCH_TRAY=$BENCH_TRAY: bench-idle-mem.sh sets it from TRAY_RUNS, and the other gates need it off; unset it (TRAY_RUNS=0 runs the idle gate without the tray)" >&2; exit 2 ;;
esac
# A tray run needs the program the idle gate runs as its private session bus (bench-common.sh's private_bus_start).
if [ "${TRAY_RUNS:-1}" != 0 ]; then
  BUS_DAEMON="${BENCH_DBUS_DAEMON:-dbus-daemon}"
  command -v "$BUS_DAEMON" >/dev/null \
    || { echo "release-gate: $BUS_DAEMON is not on PATH; the idle gate runs the tray on a private bus it starts (TRAY_RUNS=0 skips the tray)" >&2; exit 2; }
fi
# Run from a checkout other than the script's own: refuse (a git work tree's toplevel from the original directory).
CWD_TOP="$(git -C "$START" rev-parse --show-toplevel 2>/dev/null)" || CWD_TOP=""
[ -z "$CWD_TOP" ] || [ "$CWD_TOP" = "$ROOT" ] || { echo "release-gate: run from $CWD_TOP, but this script belongs to $ROOT; run it from its own checkout" >&2; exit 2; }
# The machine must be fit to measure, checked before the build: the governor must be `performance` and the screen
# unlocked (as bench-common.sh's `preflight` judges them). Same exit code (2) as the refusals above.
GOV="$(cat "${GOVERNOR_FILE:-/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor}" 2>/dev/null || echo n/a)"
[ "$GOV" = performance ] || { echo "release-gate: CPU governor is '$GOV', not 'performance'; set it before a release gate" >&2; exit 2; }
LOCK="$(loginctl show-session "${XDG_SESSION_ID:-}" -p LockedHint --value 2>/dev/null || true)"
[ "$LOCK" = no ] || { echo "release-gate: the screen is locked or its state is unknown (LockedHint='$LOCK'); unlock it and keep it unlocked" >&2; exit 2; }
# The reference tools must be exactly the pinned ones (bench-common.sh's check_pins names each that is not). BENCH_TOOLS
# is where scripts/bench-setup.sh installed them.
( BENCH_HEADLESS=1 BENCH_NO_OUT=1; source "$SCRIPTS/bench-common.sh"; check_pins ) \
  || { echo "release-gate: the reference tools above are missing or off their pins; run scripts/bench-setup.sh" >&2; exit 2; }

IDLE="${RELEASE_GATE_IDLE:-$SCRIPTS/bench-idle-mem.sh}"
SLICE="${RELEASE_GATE_SLICE:-$SCRIPTS/bench-slice.sh}"
LATENCY="${RELEASE_GATE_LATENCY:-$SCRIPTS/perf-latency.sh}"
BUILD="${RELEASE_GATE_BUILD:-$(printf 'BENCH_HEADLESS=1 BENCH_NO_OUT=1; source %q; build_release_apps' "$SCRIPTS/bench-common.sh")}"
LOAD_WAIT="${RELEASE_GATE_LOAD_WAIT:-300}"
DBUS="${RELEASE_GATE_DBUS:-$(printf 'bash %q dbus' "$SCRIPTS/check-ignored.sh")}"
DBUS_DAEMON="${RELEASE_GATE_DBUS_DAEMON:-dbus-daemon}"

# INTERRUPTED: 0, or the exit code of the signal that stops the run.
INTERRUPTED=0
trap 'INTERRUPTED=130' INT
trap 'INTERRUPTED=143' TERM
trap 'INTERRUPTED=129' HUP

echo "release-gate: building" >&2
bash -c "$BUILD" >&2; brc=$?
if [ "$INTERRUPTED" != 0 ]; then echo "release-gate: stopped during the build" >&2; exit "$INTERRUPTED"; fi
[ "$brc" != 130 ] || { echo "release-gate: cancelled during the build" >&2; exit 130; }
[ "$brc" = 0 ] || { echo "release-gate: build failed" >&2; exit 2; }

SHA="$(git rev-parse HEAD)"
mkdir -p target/gate || { echo "release-gate: cannot create target/gate" >&2; exit 2; }
BASE="target/gate/$(git rev-parse --short HEAD)-$(date -u +%Y%m%dT%H%M%SZ)"
RUN="$BASE"; n=1
until mkdir "$RUN" 2>/dev/null; do
  n=$((n+1)); RUN="$BASE.$n"
  [ "$n" -le 100 ] || { echo "release-gate: cannot create a run folder under $ROOT/target/gate" >&2; exit 2; }
done
RUN="$ROOT/$RUN"
echo "release-gate: $RUN"

# quote VALUE: the value as one shell word, unambiguous when it holds a space.
quote() { case "$1" in *[!A-Za-z0-9_@%+=:,./-]*|"") printf "'%s'" "${1//\'/\'\\\'\'}" ;; *) printf '%s' "$1" ;; esac; }
# The knobs set in the environment and the seams in use, for env.txt and the summary's first line (a default value is
# named too).
KNOB_LINES=""; KNOB_WORDS=""; SEAM_LINES=""
while read -r v; do
  [ -z "${!v+x}" ] || { KNOB_LINES+="knob: $v=$(quote "${!v}")"$'\n'; KNOB_WORDS+=" $v=$(quote "${!v}")"; }
done < <(printf '%s\n' "${KNOBS[@]}" | LC_ALL=C sort)
for v in "${SEAMS[@]}"; do [ -z "${!v+x}" ] || SEAM_LINES+="seam: $v=$(quote "${!v}")"$'\n'; done
[ -n "$KNOB_LINES" ] || KNOB_LINES="knobs: none set"$'\n'
[ -n "$KNOB_WORDS" ] || KNOB_WORDS=" none"
# The binaries' variables set in the environment, likewise.
BINARY_LINES=""; BINARY_WORDS=""
while read -r v; do
  [ -z "${!v+x}" ] || { BINARY_LINES+="binary env: $v=$(quote "${!v}")"$'\n'; BINARY_WORDS+=" $v=$(quote "${!v}")"; }
done < <(printf '%s\n' "${BINARY_ENV[@]}" | LC_ALL=C sort)
[ -n "$BINARY_LINES" ] || BINARY_LINES="binary env: none set"$'\n'
[ -n "$BINARY_WORDS" ] || BINARY_WORDS=" none"
FIRST="knobs:$KNOB_WORDS; binary env:$BINARY_WORDS"
KNOBS_ENV="$KNOB_LINES$BINARY_LINES"
if [ "${RELEASE_GATE_TEST:-}" = 1 ]; then
  KNOBS_ENV="TEST RUN (RELEASE_GATE_TEST=1)"$'\n'"$SEAM_LINES$KNOB_LINES$BINARY_LINES"
  FIRST="TEST RUN; $FIRST"
fi
KNOBS_ENV="${KNOBS_ENV%$'\n'}"

# bench-common.sh is only ever sourced in a subshell: it exports BENCH_TAG and OWNER_PID, and a gate script that
# inherited OWNER_PID would treat its own shell as foreign.
common() { ( BENCH_HEADLESS=1 OUT="$RUN/slice"; source "$SCRIPTS/bench-common.sh"; "$@" ); }
{
  common env_report
  echo "$KNOBS_ENV"
  echo "sha: $SHA"
  echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
} > "$RUN/env.txt" 2>&1

# Screen-lock inhibitor for the whole run, held before the first step.
source "$SCRIPTS/inhibitor.sh"
trap stop_inhibitor EXIT

run_preflight() {
  if [ -n "${RELEASE_GATE_PREFLIGHT:-}" ]; then bash -c "$RELEASE_GATE_PREFLIGHT"; else common preflight; fi
}

# Waits up to LOAD_WAIT seconds for the load average to fall under MAX_LOAD; the preflight judges the result.
wait_for_load() {
  local waited=0 max="${MAX_LOAD:-1.0}" load
  while :; do
    load="$(cut -d' ' -f1 "${LOADAVG_FILE:-/proc/loadavg}" 2>/dev/null || echo 0)"
    awk -v l="$load" -v m="$max" 'BEGIN { exit !(l < m) }' && return 0
    [ "$waited" -lt "$LOAD_WAIT" ] || return 0
    [ "$INTERRUPTED" = 0 ] || return 0
    echo "release-gate: load average $load is not under $max; waiting ($waited of $LOAD_WAIT s)" >&2
    sleep 10; waited=$((waited+10))
  done
}

declare -A RESULT RC STOPNOTE
STOP=0     # 0, or the exit code the run stops with
ANYFAIL=0
GATES=(idle slice latency)

# passed <gate> <file>: exit 0 counts as PASS only with the gate's pass line present and no fail line.
passed() {
  case "$1" in
    idle)    grep -Eq '^PASS ' "$2" && ! grep -Eq '^FAIL ' "$2" ;;
    slice)   grep -Eq '^PASS: every case' "$2" && ! grep -Eq '(^FAIL: | FAIL$| FAIL \(no samples)' "$2" ;;
    latency) grep -Eq '^gate: PASS' "$2" && ! grep -Eq '^gate: FAIL' "$2" ;;
  esac
}

# have_result <gate> <file>: does the output hold the gate's result line?
have_result() {
  case "$1" in
    idle)    grep -Eq '^(PASS|FAIL) ' "$2" ;;
    slice)   grep -Eq 'alacritty/witty= *[0-9]' "$2" ;;
    latency) grep -Eq '^gate: (PASS|FAIL)' "$2" ;;
  esac
}

run_gate() {
  local gate="$1" script="$2" out="$RUN/$1.txt" rc
  [ "$STOP" = 0 ] || return 0
  [ "$INTERRUPTED" = 0 ] || { STOP=$INTERRUPTED; return 0; }
  wait_for_load
  [ "$INTERRUPTED" = 0 ] || { STOP=$INTERRUPTED; return 0; }
  run_preflight; rc=$?
  if [ "$rc" != 0 ]; then
    if [ "$INTERRUPTED" != 0 ]; then rc=$INTERRUPTED; elif [ "$rc" != 130 ]; then rc=2; fi
    STOP=$rc; STOPNOTE[$gate]="stopped: exit $rc, preflight refused"; return 0
  fi
  echo "release-gate: running $gate" >&2
  # tee ignores INT, TERM and HUP, so a signal to the process group still lets it record what the gate printed while
  # it stops, and the gate's cleanup output finds its pipe open.
  case "$gate" in
    idle)    bash "$script" 2>&1 | ( trap '' INT TERM HUP; exec tee "$out" >&2 ) ;;
    slice)   OUT="$RUN/slice" bash "$script" 2>&1 | ( trap '' INT TERM HUP; exec tee "$out" >&2 ) ;;
    latency) LATENCY_TARGET=witty bash "$script" 2>&1 | ( trap '' INT TERM HUP; exec tee "$out" >&2 ) ;;
  esac
  rc="${PIPESTATUS[0]}"; RC[$gate]=$rc
  case "$rc" in
    2|129|130|143) STOPNOTE[$gate]="stopped: exit $rc"; STOP=$rc ;;
    0)   if passed "$gate" "$out"; then RESULT[$gate]=PASS; else RESULT[$gate]=FAIL; ANYFAIL=1; fi ;;
    *)   RESULT[$gate]=FAIL; ANYFAIL=1 ;;
  esac
  [ "$INTERRUPTED" = 0 ] || STOP=$INTERRUPTED
}

# run_dbus: the real-daemon D-Bus suite, after the windowed gates. Not a measurement, so no load wait or preflight; it
# runs only on a run that was not stopped, and is SKIPPED (not failed) without dbus-daemon.
run_dbus() {
  local out="$RUN/dbus.txt" rc
  [ "$STOP" = 0 ] && [ "$INTERRUPTED" = 0 ] || return 0
  if ! command -v "$DBUS_DAEMON" >/dev/null 2>&1; then
    RESULT[dbus]=SKIPPED
    echo "release-gate: skipped the real-daemon D-Bus suite: dbus-daemon is not on PATH" >&2
    return 0
  fi
  echo "release-gate: running dbus" >&2
  bash -c "$DBUS" 2>&1 | ( trap '' INT TERM HUP; exec tee "$out" >&2 )
  rc="${PIPESTATUS[0]}"; RC[dbus]=$rc
  case "$rc" in
    0)           RESULT[dbus]=PASS ;;
    129|130|143) STOPNOTE[dbus]="stopped: exit $rc"; STOP=$rc ;;
    *)           RESULT[dbus]=FAIL; ANYFAIL=1 ;;
  esac
  [ "$INTERRUPTED" = 0 ] || STOP=$INTERRUPTED
}

# headline <gate>: the one-line result for the summary row.
headline() {
  local gate="$1" out="$RUN/$1.txt" lines
  if ! have_result "$gate" "$out" 2>/dev/null; then echo "no result (exit ${RC[$gate]})"; return; fi
  case "$gate" in
    idle)
      lines="$(grep -Ec '^(PASS|FAIL) ' "$out")"
      echo "$(grep -Ec '^PASS ' "$out") of $lines checks pass" ;;
    slice)
      grep 'alacritty/witty=' "$out" | sed -E 's/^(.*[^ ]) +alacritty=.*alacritty\/witty= *([0-9.]+).*/\2 \1/' \
        | sort -g | head -1 | sed -E 's/^([0-9.]+) (.*)$/lowest alacritty\/witty \1 (\2)/' ;;
    latency)
      sed -nE 's/^gate medians[^:]*: A ([0-9.]+) ms, B ([0-9.]+) ms; Δp50 = ([+-]?[0-9.]+) ms.*/A \1 ms, B \2 ms, Δp50 \3 ms/p' "$out" \
        | head -1 | grep . || echo "gate line only; see latency.txt" ;;
  esac
}

threshold() {
  case "$1" in
    idle)
      local counted="server + client + tray"
      [ "${TRAY_RUNS:-1}" != 0 ] || counted="server + client; tray NOT MEASURED, TRAY_RUNS=0"
      echo "idle CPU <= 0.20 % ($counted); client RSS < 100,000,000 B; server RSS < 10,000,000 B, plus scrollback" ;;
    slice)   echo "every case >= 0.80" ;;
    latency) echo "Δp50 <= one frame at $REFRESH_HZ Hz" ;;
  esac
}

# dbus_row: the summary row of the D-Bus suite.
dbus_row() {
  local res="${RESULT[dbus]:-NOT RUN}" counts
  case "$res" in
    "NOT RUN") echo "dbus NOT RUN${STOPNOTE[dbus]:+ ${STOPNOTE[dbus]}} (real-daemon suite: every test passes)" ;;
    SKIPPED)   echo "dbus SKIPPED the real-daemon suite was skipped because dbus-daemon is not on PATH" ;;
    *)         counts="$(grep -E '^dbus: Passed: [0-9]+, Failed: [0-9]+' "$RUN/dbus.txt" 2>/dev/null | tail -1 | sed 's/^dbus: //')"
               echo "dbus $res ${counts:-no result (exit ${RC[dbus]})} (real-daemon suite: every test passes)" ;;
  esac
}

summary() {
  local gate res
  echo "$FIRST"
  echo "release-gate summary ($(git rev-parse --short HEAD), REFRESH_HZ=$REFRESH_HZ)"
  for gate in "${GATES[@]}"; do
    res="${RESULT[$gate]:-NOT RUN}"
    case "$res" in
      "NOT RUN") echo "$gate NOT RUN${STOPNOTE[$gate]:+ ${STOPNOTE[$gate]}} ($(threshold "$gate"))"; continue ;;
      *) echo "$gate $res $(headline "$gate") ($(threshold "$gate"))" ;;
    esac
    [ "$gate" != slice ] || grep -E '( FAIL$|^FAIL: | FAIL \(no samples)' "$RUN/slice.txt" | sed 's/^/  /'
    [ "$gate" != idle ] || grep -E '^(PASS|FAIL) ' "$RUN/idle.txt" | sed 's/^/  /'
    [ "$gate" != latency ] || grep -E '^  - ' "$RUN/latency.txt" 2>/dev/null
  done
  dbus_row
}

start_inhibitor release-gate "release gate running" "${RELEASE_GATE_INHIBIT:-}"
run_gate idle "$IDLE"
run_gate slice "$SLICE"
run_gate latency "$LATENCY"
run_dbus

# Written before it is printed: printing to a hung-up terminal fails, and the file must still hold it.
summary > "$RUN/summary.txt"; cat "$RUN/summary.txt"
# A signal after the steps' own checks (during the summary, or after a skipped D-Bus suite) still sets the exit code.
[ "$INTERRUPTED" = 0 ] || STOP=$INTERRUPTED
if [ "$STOP" != 0 ]; then exit "$STOP"; fi
[ "$ANYFAIL" = 0 ] || exit 1
exit 0
