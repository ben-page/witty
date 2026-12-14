set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"
STARTED=()
cleanup() {
  local p
  for p in "${STARTED[@]}"; do kill "$p" 2>/dev/null; done
  rm -rf "$TMP"
}
trap cleanup EXIT
cd "$TMP" || exit 99
export GIT_CEILING_DIRECTORIES="$TMP"
PASS=0; FAIL=0; FAILED=()

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }
# Abort the whole run unless $1 is a non-empty path inside $TMP.
inside() { case "${1:-}" in "$TMP"/?*) ;; *) echo "ABORT: path '${1:-}' is empty or outside $TMP" >&2; exit 99 ;; esac; }

PAD="$(head -c 100000 /dev/zero | tr '\0' 'x')" # one variable may hold at most 128 KB
N=0

# start_tagged ENV...: starts a bash that starts a sleep, both carrying exactly ENV... as their environment, and
# waits (at most 10 s) until the sleep is forked. Sets WRAP (the bash pid) and SLEEP (the sleep pid); both are recorded for cleanup.
start_tagged() {
  N=$((N+1)); local fifo="$TMP/ready$N"; inside "$fifo"; mkfifo "$fifo"
  env -i "$@" "$(command -v bash)" -c 'sleep 300 & echo $! >"$1"; wait' _ "$fifo" >/dev/null 2>&1 </dev/null &
  WRAP=$!; STARTED+=("$WRAP")
  # Open the fifo read-write first: that never blocks, so a writer that never starts times out instead of hanging.
  local fd
  exec {fd}<>"$fifo"
  if ! read -t 10 -r -u "$fd" SLEEP; then
    exec {fd}<&-
    bad "start_tagged" "no sleep pid within 10 s for: $*"; echo "Passed: $PASS, Failed: $FAIL"; exit 1
  fi
  exec {fd}<&-; STARTED+=("$SLEEP")
}
# scan TAG [COMM]: own_pids as bench-common.sh runs it for a benchmark tagged TAG; the first output line is the
# scanning subshell's own pid.
scan() {
  local tag=$1; shift; inside "$TMP/out"
  ( export BENCH_TAG="$tag"; BENCH_HEADLESS=1 OUT="$TMP/out"; source "$HERE/scripts/bench-common.sh"
    echo "$BASHPID"; own_pids "$@" )
}
has() { grep -qx "$1" <<<"$2"; }


# A stub dbus-daemon: writes its pid to BUS_STUB_PIDFILE (when set), listens on the path of its
# `--address=unix:path=P` argument, and blocks until a signal. A second stub exits at once without listening.
BUS_STUB="$TMP/bus-stub"; BUS_SILENT="$TMP/bus-silent"
cat >"$BUS_STUB" <<'STUB'
#!/usr/bin/env bash
[ -z "${BUS_STUB_PIDFILE:-}" ] || echo $$ >"$BUS_STUB_PIDFILE"
exec python3 -I -c '
import signal, socket, sys
addr = [a for a in sys.argv[1:] if a.startswith("--address=unix:path=")][0]
s = socket.socket(socket.AF_UNIX)
s.bind(addr[len("--address=unix:path="):])
s.listen(1)
signal.pause()' "$@"
STUB
printf '#!/usr/bin/env bash\nexit 0\n' >"$BUS_SILENT"
chmod +x "$BUS_STUB" "$BUS_SILENT"

# A launcher script for a signal test: sources bench-common.sh as a windowed script does (so `bench_traps` is whatever
# the library sets up), starts a tagged sleep, reports its JROOT and the sleep's pid, and waits to be signalled.
write_probe() {
  inside "$1"
  cat >"$1" <<PROBE
set -euo pipefail
OUT="$TMP/probe-out"
source "$HERE/scripts/bench-common.sh"
# The test waits on this marker: kill_own is cleanup_common's first call after it ignores signals, so the marker means
# cleanup has started with signals ignored, and a slow cleanup is told from one that never runs.
eval "orig_\$(declare -f kill_own)"
MARK="\$1.trap"
kill_own() { echo started >"\$MARK"; sleep "\${PROBE_TRAP_DELAY:-0}"; orig_kill_own; }
echo "\$JROOT" >"\$1.jroot"
# PROBE_BUS=1: start the private session bus and write what the run hands its binaries.
if [ "\${PROBE_BUS:-}" = 1 ]; then
  private_bus_start
  echo "\$BENCH_BUS" >"\$1.bus"
  echo "\${JENV[*]}" >"\$1.jenv"
  "\${JENV[@]}" printenv DBUS_SESSION_BUS_ADDRESS >"\$1.printenv"
  cp "\$JROOT/bench-bus.conf" "\$1.conf"
fi
sleep 300 &
echo \$! >"\$1.sleep"
echo ready >"\$1"
wait
PROBE
}
# probe_signal NAME SIG [SIG...]: starts the probe under a private TMPDIR, sends SIG once it is ready, then each later
# SIG once its cleanup has started (the marker exists), and waits (bounded) for it to exit. Sets PRC (its exit code, or no-trap / killed when its trap never started / it never exited), PJROOT
# (its temp dir), PSLEEP (the tagged sleep's pid). A real INT needs a process whose SIGINT is not ignored (a background
# job of a non-interactive shell ignores it): python resets it.
probe_signal() {
  local name=$1 sig=$2 d="$TMP/$1" i
  mkdir -p "$d/tmp"; inside "$d/probe.sh"; write_probe "$d/probe.sh"
  (cd "$d" && TMPDIR="$d/tmp" exec python3 -I -c '
import os, signal, sys
signal.signal(signal.SIGINT, signal.SIG_DFL); os.setsid()
os.execvp("bash", ["bash", sys.argv[1], sys.argv[1]])' "$d/probe.sh" >"$d/stdout" 2>"$d/stderr") &
  local pid=$!; STARTED+=("$pid")
  for i in $(seq 100); do [ -s "$d/probe.sh.sleep" ] && [ "$(cat "$d/probe.sh" 2>/dev/null)" = ready ] && break; sleep 0.1; done
  PJROOT="$(cat "$d/probe.sh.jroot" 2>/dev/null)"; PSLEEP="$(cat "$d/probe.sh.sleep" 2>/dev/null)"
  [ -n "$PSLEEP" ] && STARTED+=("$PSLEEP")
  kill "-$sig" "$pid" 2>/dev/null
  # Decide on what the probe does, not on how busy the machine is: wait for its trap to start (60 s), then for it to
  # exit (120 s). Both bounds are far past any load, and only a hung probe reaches them, so it fails instead of hanging.
  for i in $(seq 600); do [ -e "$d/probe.sh.trap" ] && break; sleep 0.1; done
  if [ ! -e "$d/probe.sh.trap" ]; then kill -KILL -- "-$pid" 2>/dev/null; wait "$pid" 2>/dev/null; PRC=no-trap; return; fi
  local more; for more in "${@:3}"; do kill "-$more" "$pid" 2>/dev/null; done
  for i in $(seq 1200); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
  if kill -0 "$pid" 2>/dev/null; then kill -KILL "$pid" 2>/dev/null; wait "$pid" 2>/dev/null; PRC=killed; return; fi
  wait "$pid"; PRC=$?
}
probe_result() { # NAME EXPECTED_RC [LABEL]: the probe exited with it, removed its temp dir and stopped its sleep
  local gone=1 i label=${3:-$1}
  if [ -n "$PSLEEP" ]; then
    for i in $(seq 40); do kill -0 "$PSLEEP" 2>/dev/null || { gone=0; break; }; sleep 0.1; done
  fi
  [ "$PRC" = "$2" ] && [ -n "$PJROOT" ] && [ ! -e "$PJROOT" ] && [ -z "$(ls -A "$TMP/$1/tmp")" ] && [ "$gone" = 0 ] \
    && ok "$label" || bad "$label" "rc=$PRC (want $2) jroot=$PJROOT exists=$([ -e "$PJROOT" ] && echo yes || echo no) tmp=$(ls -A "$TMP/$1/tmp") sleep-gone=$gone"
}

# A stub jetty-server: writes `pid`, `tray` (JETTY_TRAY) and `bus` (DBUS_SESSION_BUS_ADDRESS) lines to SERVER_STUB_LOG,
# listens on $XDG_RUNTIME_DIR/jetty/server.sock, and blocks until a signal.
SERVER_STUB="$TMP/server-stub"
cat >"$SERVER_STUB" <<'STUB'
#!/usr/bin/env bash
printf 'pid %s\ntray %s\nbus %s\n' "$$" "${JETTY_TRAY:-}" "${DBUS_SESSION_BUS_ADDRESS:-}" >"$SERVER_STUB_LOG"
mkdir -p "$XDG_RUNTIME_DIR/jetty"
exec python3 -I -c '
import signal, socket, sys
s = socket.socket(socket.AF_UNIX)
s.bind(sys.argv[1])
s.listen(1)
signal.pause()' "$XDG_RUNTIME_DIR/jetty/server.sock"
STUB
chmod +x "$SERVER_STUB"
