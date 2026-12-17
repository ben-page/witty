#!/usr/bin/env bash
# Shared by release-gate.test.sh and release-gate-inputs.test.sh (sourced, not a suite): the temp dir, the stubs, the
# pins, the repos and the helpers. The sourcing suite defines `t_*` functions and runs them.
#
# Safety: release-gate.sh finds its repository from its own path (a copy in each throwaway repo), and the tests
# also run it from inside another throwaway repo; every call runs inside the temp directory, the whole run starts
# inside the temp directory, and any path that is empty or outside it aborts the run before a git command can touch
# another repository. The real gate scripts are never run: the stubs replace them.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
cd "$TMP" || exit 99
export GIT_CEILING_DIRECTORIES="$TMP"
PASS=0; FAIL=0; FAILED=()
# The variables the binaries read (release-gate.sh's BINARY_ENV, read from its classification block): `stage` unsets
# each, so a caller's WITTY_LOG cannot reach a run.
read -ra BINARY_ENV_NAMES <<<"$(eval "$(sed -n '/^# classification:begin/,/^# classification:end/p' "$HERE/scripts/release-gate.sh")"; echo "${BINARY_ENV[*]:-}")"
[ "${#BINARY_ENV_NAMES[@]}" -gt 0 ] || { echo "ABORT: no BINARY_ENV in release-gate.sh's classification block" >&2; exit 99; }

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }
# Abort the whole run unless $1 is a non-empty path inside $TMP.
inside() { case "${1:-}" in "$TMP"/?*) ;; *) echo "ABORT: path '${1:-}' is empty or outside $TMP" >&2; exit 99 ;; esac; }

# Stubs live outside the repos. Each gate stub appends its name to $ORDER_LOG, writes its environment to
# $STUB_ENV_DIR/<name>.env, prints canned output in the formats of the real gates and exits with $<NAME>_RC.
# After its output the slice stub, given the fifo $SLICE_READY, writes a line to it and blocks on reading a line from the
# fifo $SLICE_HOLD (the suite's release) or, without it, from a fifo nothing writes, until a signal stops it (60 s at
# most). It blocks in bash's own `read`, with no child: a signal sent at any moment after the line stops it at once.
# It then prints `slice stub: cleaned up` to its stdout as it exits, as a real gate's cleanup prints after a signal, even
# when the signal lands while its stdout is still redirected to $SLICE_READY.
STUBS="$TMP/stubs"; mkdir -p "$STUBS"
cat > "$STUBS/gate.sh" <<'STUB'
#!/usr/bin/env bash
name="$(basename "$0" .sh)"; upper="$(tr a-z A-Z <<<"$name")"
echo "$name" >> "$ORDER_LOG"
env > "$STUB_ENV_DIR/$name.env"
if [ -n "${INHIBIT_PID_FILE:-}" ]; then
  if [ -s "$INHIBIT_PID_FILE" ] && kill -0 "$(cat "$INHIBIT_PID_FILE")" 2>/dev/null; then echo "$name alive" >> "$INHIBIT_LOG"; else echo "$name dead" >> "$INHIBIT_LOG"; fi
fi
case "$name" in
  idle)
    [ "${IDLE_QUIET:-0}" = 1 ] || cat <<'OUT'
INFO idle sample window 30 s
PASS idle CPU over 30 s, server + client + tray: 0.05 % (<= 0.20)
PASS client RSS: 60000000 B (< 100000000)
PASS server RSS, idle: 5000000 B (< 10000000)
PASS server RSS after scrollback: 8000000 B (< 10000000)
OUT
    [ "${IDLE_FAILLINE:-0}" != 1 ] || echo "FAIL server RSS, idle: 12000000 B (needs < 10000000)"
    ;;
  slice)
    if [ "${SLICE_FAILING:-0}" = 1 ]; then
      cat <<'OUT'
scrolling                      alacritty=    100.0ms witty=    105.3ms  alacritty/witty= 0.95 (medians) PASS
unicode                        alacritty=    100.0ms witty=    142.9ms  alacritty/witty= 0.70 (medians) FAIL
dense_cells                    FAIL (no samples: alacritty=0 witty=3)

FAIL: 2 case(s) below 0.80: unicode, dense_cells
OUT
      exit "${SLICE_RC:-1}"
    fi
    cat <<'OUT'
scrolling                      alacritty=    100.0ms witty=    105.3ms  alacritty/witty= 0.95 (medians) PASS
unicode                        alacritty=    100.0ms witty=    123.5ms  alacritty/witty= 0.81 (medians) PASS
cat                            alacritty=    100.0ms witty=     90.9ms  alacritty/witty= 1.10 (medians) PASS

PASS: every case at or above 0.80
OUT
    if [ -n "${SLICE_READY:-}" ]; then
      hold="${SLICE_HOLD:-$SLICE_READY.never}"; [ -p "$hold" ] || mkfifo "$hold"
      # The trap writes to the stub's stdout saved on its own fd: a signal that lands while `echo ready` still has fd 1
      # on the ready fifo runs the trap inside that redirection, and a bare `echo` would write into the fifo.
      exec {stdout}>&1
      trap 'echo "slice stub: cleaned up" >&"$stdout"' EXIT
      echo ready > "$SLICE_READY"
      read -t 60 -r _ <> "$hold"
    fi
    ;;
  latency)
    cat <<'OUT'
gate medians (timeouts rank slowest): A 7.9 ms, B 11.1 ms; Δp50 = +3.2 ms; one frame at 120 Hz = 8.3 ms
gate: PASS
OUT
    ;;
esac
rc_var="${upper}_RC"; exit "${!rc_var:-0}"
STUB
for g in idle slice latency; do cp "$STUBS/gate.sh" "$STUBS/$g.sh"; done
# The real-daemon D-Bus suite: logs to $DBUS_LOG, prints the closing line of scripts/check-ignored.sh, exits $DBUS_RC.
cat > "$STUBS/dbus.sh" <<'STUB'
#!/usr/bin/env bash
echo dbus >> "$DBUS_LOG"
if [ "${DBUS_RC:-0}" = 0 ]; then echo "dbus: Passed: 7, Failed: 0"; else echo "dbus: Passed: 5, Failed: 2"; fi
exit "${DBUS_RC:-0}"
STUB
# A build that leaves a marker, and a preflight that counts its calls and exits 2 on call $PREFLIGHT_FAIL_ON.
cat > "$STUBS/build.sh" <<'STUB'
#!/usr/bin/env bash
touch "$BUILD_MARKER"
STUB
cat > "$STUBS/preflight.sh" <<'STUB'
#!/usr/bin/env bash
echo x >> "$PREFLIGHT_LOG"
[ "$(wc -l < "$PREFLIGHT_LOG")" != "${PREFLIGHT_FAIL_ON:-0}" ] || { echo "preflight: stub refusal" >&2; exit 2; }
STUB
# A stub inhibitor: records its pid, runs the command it is given (as kde-inhibit and systemd-inhibit do) as a child
# and records that child's pid, then waits for it. On TERM (trapped before the child starts) it reaps the child before
# it exits, so once the leader is reaped the child is gone too; if only the leader were signalled, it would wait for
# ever on the live child.
cat > "$STUBS/inhibit.sh" <<'STUB'
#!/usr/bin/env bash
echo $$ > "$INHIBIT_PID_FILE"
trap 'wait; exit 143' TERM
"$@" & echo "$!" > "$INHIBIT_PID_FILE.child"
wait
STUB
# The same, slow to take its lock (as on a loaded machine). It execs the command, so the command's pid is its own.
cat > "$STUBS/inhibit-slow.sh" <<'STUB'
#!/usr/bin/env bash
sleep 0.5; echo $$ > "$INHIBIT_PID_FILE"; echo $$ > "$INHIBIT_PID_FILE.child"
exec "$@"
STUB
# A kde-inhibit that logs its arguments, records its pid (its command's too: it execs it) and execs the command.
mkdir -p "$STUBS/inh"
cat > "$STUBS/inh/kde-inhibit" <<'STUB'
#!/usr/bin/env bash
echo "$*" > "$INHIBIT_ARGS_FILE"; echo $$ > "$INHIBIT_PID_FILE"; echo $$ > "$INHIBIT_PID_FILE.child"
exec "${@:3}"
STUB
chmod +x "$STUBS/inh/kde-inhibit"
# A fake loginctl for the default preflight's lock check: the screen is unlocked.
mkdir -p "$STUBS/bin"; printf '#!/usr/bin/env bash\necho no\n' > "$STUBS/bin/loginctl"; chmod +x "$STUBS/bin/loginctl"
# A dbus-daemon for the refusal of a tray run without one: only looked up on PATH (the stub gates start no bus).
printf '#!/usr/bin/env bash\nexit 1\n' > "$STUBS/bin/dbus-daemon"; chmod +x "$STUBS/bin/dbus-daemon"
# The refusals before the build read the screen lock through loginctl and look up dbus-daemon: every test sees the
# unlocked screen and the stub daemon.
export PATH="$STUBS/bin:$PATH"

# The reference tools, pinned in bench-common.sh (read from there, so the tests follow a pin change). Stub tools under
# $BENCH_TOOLS print the pinned versions; the vtebench checkout is a directory whose `.git/head` the stub git below
# reports (a throwaway repository cannot hold the pinned commit) and
# whose `.git/status` it prints for `status` (empty by default); the test file is the real one, made once by
# bench-setup.sh's own generator and hard-linked into each setup.
pin() { grep -E "^$1=" "$HERE/scripts/bench-common.sh" | head -1 | cut -d= -f2; }
P_ALA="$(pin PIN_ALACRITTY)"; P_HYP="$(pin PIN_HYPERFINE)"; P_VTE="$(pin PIN_VTEBENCH)"
P_SIZE="$(pin PIN_DATA_SIZE)"; P_SHA="$(pin PIN_DATA_SHA256)"
eval "$(sed -n '/^make_data() {/,/^}/p' "$HERE/scripts/bench-setup.sh")"
make_data "$TMP/data.txt"
REAL_GIT="$(command -v git)"
printf '#!/usr/bin/env bash\nif [ "${1:-}" = -C ] && [ "${3:-}" = status ] && [ "$(basename "$2")" = vtebench ]; then cat "$2/.git/status" 2>/dev/null; exit 0; fi\nif [ "${1:-}" = -C ] && [ "${3:-}" = rev-parse ] && [ "${4:-}" = HEAD ] && [ "$(basename "$2")" = vtebench ]; then cat "$2/.git/head"; exit 0; fi\nexec %s "$@"\n' "$REAL_GIT" > "$STUBS/bin/git"
chmod +x "$STUBS/bin/git"
# stub_tool NAME VERSION: an executable that prints `NAME VERSION` for --version.
stub_tool() { printf '#!/bin/sh\necho "%s %s"\n' "$1" "$2" > "$BENCH_TOOLS/tools/bin/$1"; chmod +x "$BENCH_TOOLS/tools/bin/$1"; }
# pinned_tools: BENCH_TOOLS holding every reference tool on its pin.
pinned_tools() {
  BENCH_TOOLS="$T/bench-tools"; inside "$BENCH_TOOLS"; mkdir -p "$BENCH_TOOLS/tools/bin" "$BENCH_TOOLS/vtebench/.git" "$BENCH_TOOLS/vtebench/benchmarks" "$BENCH_TOOLS/vtebench/target/release"
  stub_tool alacritty "$P_ALA"; stub_tool hyperfine "$P_HYP"
  echo "$P_VTE" > "$BENCH_TOOLS/vtebench/.git/head"; : > "$BENCH_TOOLS/vtebench/target/release/vtebench"; chmod +x "$BENCH_TOOLS/vtebench/target/release/vtebench"
  ln "$TMP/data.txt" "$BENCH_TOOLS/spike-100mb.txt"
  export BENCH_TOOLS
}

# new_repo DIR: a repo R at DIR with a clean tree, the scripts committed, and SHA its head.
new_repo() {
  R="$1"; inside "$R"; mkdir -p "$R"
  git -C "$R" init -q -b main
  git -C "$R" config user.email t@example.invalid; git -C "$R" config user.name Test
  cp -r "$HERE/scripts" "$R/"; rm -rf "$R/scripts/tests"
  echo 'target/' > "$R/.gitignore"
  git -C "$R" add .gitignore scripts; git -C "$R" commit -q --no-verify -m one
  SHA="$(git -C "$R" rev-parse HEAD)"
}
# stage NAME: this test's folder T, logs, pinned tools and the environment every test shares; individual tests override it.
stage() {
  T="$TMP/$1"; inside "$T"; mkdir -p "$T/env"
  ORDER_LOG="$T/order.log"; STUB_ENV_DIR="$T/env"; BUILD_MARKER="$T/built"; PREFLIGHT_LOG="$T/preflight.log"
  : > "$ORDER_LOG"; : > "$PREFLIGHT_LOG"; pinned_tools
  echo "0.10 0.10 0.10" > "$T/load.ok"; echo "9.00 9.00 9.00" > "$T/load.high"; echo performance > "$T/governor"
  DBUS_LOG="$T/dbus.log"; : > "$DBUS_LOG"; GATE_PID=""; export ORDER_LOG STUB_ENV_DIR BUILD_MARKER PREFLIGHT_LOG DBUS_LOG
  export RELEASE_GATE_DBUS="bash $STUBS/dbus.sh" RELEASE_GATE_DBUS_DAEMON=sh
  export RELEASE_GATE_IDLE="$STUBS/idle.sh" RELEASE_GATE_SLICE="$STUBS/slice.sh" RELEASE_GATE_LATENCY="$STUBS/latency.sh"
  export RELEASE_GATE_BUILD="bash $STUBS/build.sh" RELEASE_GATE_PREFLIGHT=true RELEASE_GATE_LOAD_WAIT=0
  unset BENCH_DBUS_DAEMON # the remaining seam: the run looks up dbus-daemon, the stub on PATH
  export RELEASE_GATE_INHIBIT=none INHIBIT_PID_FILE="$T/inhibit.pid" INHIBIT_LOG="$T/inhibit.log" INHIBIT_ARGS_FILE="$T/inhibit.args"
  export REFRESH_HZ=120 LOADAVG_FILE="$T/load.ok" GOVERNOR_FILE="$T/governor" RELEASE_GATE_TEST=1
  unset CASES ROUNDS RUNS MAX_SECS COLS ROWS SPIKE_BIN SPIKE SUMMARY_ONLY TRAY_RUNS IDLE_AGENT BENCH_TRAY MAX_LOAD
  unset DBUS_RC ALLOW_NOISY IDLE_RC SLICE_RC LATENCY_RC IDLE_QUIET SLICE_READY SLICE_HOLD PREFLIGHT_FAIL_ON IDLE_FAILLINE SLICE_FAILING
  unset "${BINARY_ENV_NAMES[@]}"
}
# setup NAME: a fresh repo of its own, clean tree.
setup() { new_repo "$TMP/$1/witty"; stage "$1"; }
# setup_refusal NAME: for a case that asserts `refused`. The suite's first call builds one repo; later calls reuse it,
# each deleting R/target (so a run's leftovers cannot satisfy or defeat `refused`). A case that uses it writes nothing
# into R outside target/: the next case runs on the same tree and needs it clean.
setup_refusal() {
  if [ -z "${REFUSAL_R:-}" ]; then new_repo "$TMP/refusal-repo/witty"; REFUSAL_R="$R"
  else R="$REFUSAL_R"; inside "$R/target"; rm -rf "$R/target"; fi
  stage "$1"
}
# Run release-gate in R. Sets OUT_TXT (stdout), ERR_TXT (stderr), rc and RUN (the newest run folder, if any).
gate() {
  inside "$R"
  OUT_TXT="$(cd "$R" && bash scripts/release-gate.sh 2>"$T/stderr")"; rc=$?
  ERR_TXT="$(cat "$T/stderr")"
  RUN="$(ls -d "$R"/target/gate/*/ 2>/dev/null | tail -1)"; RUN="${RUN%/}"
}
# launch_gate [NAME=VALUE...]: starts release-gate in R in the background, with NAME=VALUE... added to the environment,
# its stdout in $T/stdout and its stderr in $T/stderr. Sets GATE_PID, the script's own pid, which leads a new session
# and process group, so `kill -SIG -- -$GATE_PID` signals the run as a terminal would. A background job of a
# non-interactive shell starts with SIGINT ignored, and bash cannot trap what was ignored at entry; python resets INT
# (and PIPE, which python itself ignores) to the default, makes the new session, and execs the script. A wrapper
# outside that group reports the script's pid and then its exit status on the fifo $T/gate.fifo.
launch_gate() {
  GATE_PID=""; inside "$R"; fifo "$T/gate.fifo" || return 1; GATE_FD=$FD
  (
    cd "$R" || exit 99
    env "$@" python3 -I -c '
import os, signal
signal.signal(signal.SIGINT, signal.SIG_DFL); signal.signal(signal.SIGPIPE, signal.SIG_DFL); os.setsid()
os.execvp("bash", ["bash", "scripts/release-gate.sh"])' >"$T/stdout" 2>"$T/stderr" &
    echo "$!" >&"$GATE_FD"; wait "$!"; echo "$?" >&"$GATE_FD"
  ) &
  GATE_WRAPPER=$!
  read -t 60 -r -u "$GATE_FD" GATE_PID || { echo "launch_gate: no pid from the run within 60 s" >&2; return 1; }
}
# kill_run: kills the launched run's process group and, since the run's EXIT trap then never stops it, the stub
# inhibitor's group (sweep_inhibitor).
kill_run() {
  kill -KILL -- "-$GATE_PID" 2>/dev/null || kill -KILL "$GATE_PID" 2>/dev/null
  sweep_inhibitor
}
# sweep_inhibitor: kills the stub inhibitor's group named in $INHIBIT_PID_FILE, if one started.
sweep_inhibitor() { [ ! -s "${INHIBIT_PID_FILE:-}" ] || kill -KILL -- "-$(cat "$INHIBIT_PID_FILE")" 2>/dev/null; }
# finish_gate: waits for the launched run to exit, then sets rc, OUT_TXT, ERR_TXT and RUN as `gate` does. The bound is
# a liveness limit: a run still going after 60 s has its group killed, and rc is 124.
finish_gate() {
  if ! read -t 60 -r -u "$GATE_FD" rc; then
    rc=124; kill_run
  fi
  wait "$GATE_WRAPPER" 2>/dev/null; exec {GATE_FD}<&-
  OUT_TXT="$(cat "$T/stdout")"; ERR_TXT="$(cat "$T/stderr")"
  RUN="$(ls -d "$R"/target/gate/*/ 2>/dev/null | tail -1)"; RUN="${RUN%/}"
}
# fifo PATH: makes the fifo PATH afresh (replacing what is there) and holds it open read-write on the fd it names in
# FD; returns 1, loudly, if it cannot. Opening it read-write never blocks, so the stub never waits on the suite, and a
# `read -t` on FD times out if the stub never writes.
fifo() {
  inside "$1"; rm -f "$1"
  mkfifo "$1" && exec {FD}<>"$1" || { echo "fifo: cannot make $1" >&2; return 1; }
}
# await_slice FD: waits for the slice stub's line on FD (liveness limit 60 s).
await_slice() { read -t 60 -r -u "$1" _; }

order() { tr '\n' ' ' < "$ORDER_LOG" | sed 's/ $//'; }
row() { grep -E "^$1 " <<<"$OUT_TXT"; }
# A refusal exits 2 before anything: no gate ran, no build, no run folder.
refused() {
  [ $rc -eq 2 ] && [ ! -s "$ORDER_LOG" ] && [ ! -e "$BUILD_MARKER" ] && [ ! -e "$R/target/gate" ] && [ -n "$ERR_TXT" ]
}
# The inhibitor must be alive while each gate runs and gone (with its child) after the run.
# gone PIDFILE: the pid PIDFILE names (it must name one) is no longer running; otherwise WHY says what was found.
gone() {
  local pid
  pid="$(cat "$1" 2>/dev/null)"; [ -n "$pid" ] || { WHY="no pid in $(basename "$1")"; return 1; }
  kill -0 "$pid" 2>/dev/null || return 0
  WHY="$(basename "$1") pid $pid still there: $(awk '/^(State|PPid):/ {printf "%s %s ", $1, $2}' "/proc/$pid/status" 2>/dev/null)"
  return 1
}
# inhibitor_gone: the stub inhibitor's leader and child are gone (WHY names the one that is not). It then sweeps the
# inhibitor's group either way, so a run that never stopped it leaks nothing; a test calls it before its other checks,
# which may stop the && chain.
inhibitor_gone() {
  local r=1
  gone "$INHIBIT_PID_FILE" && gone "$INHIBIT_PID_FILE.child" && r=0
  sweep_inhibitor; return "$r"
}
