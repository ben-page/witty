#!/usr/bin/env bash
# Shared by perf-overnight.test.sh and release-gate.fixture.sh (sourced, not a suite): what a test needs to signal a
# running script and see what it leaves. The held step and the stub inhibitors, the launched run, and the checks that
# the inhibitor is gone.
#
# The sourcing file first defines TMP (its temp dir), STUBS (its stub folder, which exists) and `inside`, and sets
#   RUN_SCRIPT  the script under test, relative to the repo
#   RUN_GLOB    the names of its run folders under target/gate
# A test's setup sets R (the repo), T (the test's folder) and exports INHIBIT_PID_FILE.

# hold_step STEP, for a stub to source from $HOLD_SH: when STEP is $HOLD_STEP, writes a line to the fifo $HOLD_READY,
# then blocks on reading a line from the fifo $HOLD_GO (default $HOLD_READY.go, which nothing writes) until a signal
# stops it (60 s at most). It blocks in bash's own `read`, with no child, and prints `<step> stub: cleaned up` to its
# stdout as it exits, as a real step's cleanup prints after a signal, even when the signal lands while its stdout is
# still redirected to $HOLD_READY.
export HOLD_SH="$STUBS/hold.sh"
cat > "$HOLD_SH" <<'STUB'
hold_step() {
  [ -n "${HOLD_STEP:-}" ] && [ "$1" = "$HOLD_STEP" ] || return 0
  held_step="$1"
  local go="${HOLD_GO:-$HOLD_READY.go}" fd
  [ -p "$go" ] || mkfifo "$go"
  exec {fd}<>"$go"
  # The trap writes to the stub's stdout saved on its own fd: a signal that lands while `echo ready` still has fd 1
  # on the ready fifo runs the trap inside that redirection, and a bare `echo` would write into the fifo.
  exec {held_stdout}>&1
  trap 'echo "$held_step stub: cleaned up" >&"$held_stdout"' EXIT
  echo ready > "$HOLD_READY"
  # Short reads: bash acts on a signal that lands just before `read` blocks only once that read ends.
  local i
  for ((i = 0; i < 300; i++)); do ! read -t 0.2 -r _ <&"$fd" || break; done
}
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

# read_run: after a run whose stdout is in OUT_TXT, sets ERR_TXT (its stderr, from $T/stderr) and RUN (its newest run
# folder, if any).
read_run() {
  ERR_TXT="$(<"$T/stderr")"
  # shellcheck disable=SC2086 # RUN_GLOB is a pattern
  RUN="$(ls -d "$R"/target/gate/$RUN_GLOB/ 2>/dev/null | tail -1)"; RUN="${RUN%/}"
}
# run_script [ARG...]: runs RUN_SCRIPT in R. Sets OUT_TXT (stdout), rc, ERR_TXT and RUN.
run_script() {
  inside "$R"
  OUT_TXT="$(cd "$R" && bash "$RUN_SCRIPT" "$@" 2>"$T/stderr")"; rc=$?
  read_run
}
# launch_run [NAME=VALUE...]: starts RUN_SCRIPT in R in the background, with NAME=VALUE... added to the environment,
# its stdout in $T/stdout and its stderr in $T/stderr. Sets RUN_PID, the script's own pid, which leads a new session
# and process group, so `kill -SIG -- -$RUN_PID` signals the run as a terminal would. A background job of a
# non-interactive shell starts with SIGINT ignored, and bash cannot trap what was ignored at entry; python resets INT
# (and PIPE, which python itself ignores) to the default, makes the new session, and execs the script. A wrapper
# outside that group reports the script's pid and then its exit status on the fifo $T/run.fifo.
launch_run() {
  RUN_PID=""; inside "$R"; fifo "$T/run.fifo" || return 1; RUN_FD=$FD
  (
    cd "$R" || exit 99
    env "$@" python3 -I -c '
import os, signal, sys
signal.signal(signal.SIGINT, signal.SIG_DFL); signal.signal(signal.SIGPIPE, signal.SIG_DFL); os.setsid()
os.execvp("bash", ["bash", sys.argv[1]])' "$RUN_SCRIPT" >"$T/stdout" 2>"$T/stderr" &
    echo "$!" >&"$RUN_FD"; wait "$!"; echo "$?" >&"$RUN_FD"
  ) &
  RUN_WRAPPER=$!
  read -t 60 -r -u "$RUN_FD" RUN_PID || { echo "launch_run: no pid from the run within 60 s" >&2; return 1; }
}
# kill_run: kills the launched run's process group and, since the run's EXIT trap then never stops it, the stub
# inhibitor's group (sweep_inhibitor).
kill_run() {
  kill -KILL -- "-$RUN_PID" 2>/dev/null || kill -KILL "$RUN_PID" 2>/dev/null
  sweep_inhibitor
}
# finish_run: waits for the launched run to exit, then sets rc, OUT_TXT, ERR_TXT and RUN as run_script does. The bound
# is a liveness limit: a run still going after 60 s has its group killed, and rc is 124.
finish_run() {
  if ! read -t 60 -r -u "$RUN_FD" rc; then
    rc=124; kill_run
  fi
  wait "$RUN_WRAPPER" 2>/dev/null; exec {RUN_FD}<&-
  OUT_TXT="$(<"$T/stdout")"; read_run
}
# signal_group NAME SIG STEP [NAME=VALUE...]: a run, with NAME=VALUE... added to its environment, whose STEP is running
# when SIG is sent to its whole process group (as Ctrl-C, a closed terminal or `kill -- -PGID` sends it). Sets rc,
# OUT_TXT, ERR_TXT and RUN; returns 1 if the run did not start or STEP never became ready. `setup` is the suite's.
signal_group() {
  local name="$1" sig="$2" step="$3"; shift 3
  setup "$name"; fifo "$T/hold.ready" || return 1; local ready=$FD
  launch_run HOLD_STEP="$step" HOLD_READY="$T/hold.ready" "$@" || { exec {ready}<&-; return 1; }
  if ! await_step "$ready"; then kill_run; finish_run; exec {ready}<&-; return 1; fi
  kill "-$sig" -- "-$RUN_PID"
  finish_run; exec {ready}<&-
}
# await_step FD: waits for the held step's line on FD (liveness limit 60 s).
await_step() { read -t 60 -r -u "$1" _; }
# fifo PATH: makes the fifo PATH afresh (replacing what is there) and holds it open read-write on the fd it names in
# FD; returns 1, loudly, if it cannot. Opening it read-write never blocks, so the stub never waits on the suite, and a
# `read -t` on FD times out if the stub never writes.
fifo() {
  inside "$1"; rm -f "$1"
  mkfifo "$1" && exec {FD}<>"$1" || { echo "fifo: cannot make $1" >&2; return 1; }
}

# sweep_inhibitor: kills the stub inhibitor's group named in $INHIBIT_PID_FILE, if one started.
sweep_inhibitor() { [ ! -s "${INHIBIT_PID_FILE:-}" ] || kill -KILL -- "-$(<"$INHIBIT_PID_FILE")" 2>/dev/null; }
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
