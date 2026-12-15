#!/usr/bin/env bash
# Tests for scripts/bench-common.sh's processes: own_pids against processes the test starts itself, the signal probe, the private bus and the tray guard.
# Run: bash scripts/tests/bench-common.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
# Safety: see bench-common.fixture.sh.
# shellcheck source=bench-common.fixture.sh
source "$(dirname "${BASH_SOURCE[0]}")/bench-common.fixture.sh"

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
  # Ready within 60 s, a liveness bound past any load (private_bus_start alone may take 5 s); the poll ends as soon
  # as the probe is ready.
  for i in $(seq 600); do [ -s "$d/probe.sh.sleep" ] && [ "$(cat "$d/probe.sh" 2>/dev/null)" = ready ] && break; sleep 0.1; done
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
  # The probe has exited; its killed sleep lingers until it is reaped (by the probe, or once orphaned by whoever adopts
  # it): wait for that up to 60 s, a liveness bound past any load (the poll ends as soon as it is gone).
  if [ -n "$PSLEEP" ]; then
    for i in $(seq 600); do kill -0 "$PSLEEP" 2>/dev/null || { gone=0; break; }; sleep 0.1; done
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

t_own_pids_finds_a_process_with_a_large_environment() {
  local tag="t-big-$$-$RANDOM" out
  start_tagged "BENCH_TAG=$tag" "P1=$PAD" "P2=$PAD" "P3=$PAD"
  out="$(scan "$tag")"
  has "$SLEEP" "$out" && has "$WRAP" "$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "want $SLEEP $WRAP in: $(echo $out)"
}
t_own_pids_finds_a_tag_after_the_padding() {
  local tag="t-late-$$-$RANDOM" out
  start_tagged "P1=$PAD" "P2=$PAD" "P3=$PAD" "BENCH_TAG=$tag"
  out="$(scan "$tag")"
  # The wrapper holds the environment in the order the test built (the tag last); bash reorders the sleep's.
  has "$WRAP" "$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "want $WRAP in: $(echo $out)"
}
t_own_pids_ignores_look_alike_tags() {
  local tag="t-like-$$-$RANDOM" out
  start_tagged "BENCH_TAG=${tag}x"; local a=$SLEEP aw=$WRAP
  start_tagged "XBENCH_TAG=$tag"; local b=$SLEEP bw=$WRAP
  start_tagged "BENCH_TAG=$tag"
  out="$(scan "$tag")"
  has "$SLEEP" "$out" && ! has "$a" "$out" && ! has "$aw" "$out" && ! has "$b" "$out" && ! has "$bw" "$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "want only $SLEEP, not $a $aw $b $bw; got: $(echo $out)"
}
t_own_pids_never_lists_the_scanner() {
  local tag="t-self-$$-$RANDOM" out self p; local known=" "
  start_tagged "BENCH_TAG=$tag" "P1=$PAD" "P2=$PAD" "P3=$PAD"; known=" $WRAP $SLEEP "
  out="$(scan "$tag")"; self="$(head -n1 <<<"$out")"
  for p in $(tail -n +2 <<<"$out"); do
    case "$known" in *" $p "*) ;; *) bad "${FUNCNAME[0]}" "pid $p is not a process the test started (known:$known)"; return ;; esac
  done
  has "$SLEEP" "$out" && [ "$self" != "$SLEEP" ] && ! tail -n +2 <<<"$out" | grep -qxE "$$|$BASHPID|$self" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "out: $(echo $out) test=$$ scanner=$self"
}
t_own_pids_filters_by_command_name() {
  local tag="t-comm-$$-$RANDOM" out
  start_tagged "BENCH_TAG=$tag"
  out="$(scan "$tag" sleep)"
  has "$SLEEP" "$out" && ! has "$WRAP" "$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "want only $SLEEP, not $WRAP; got: $(echo $out)"
}

t_term_exits_143_and_cleans_up() { probe_signal ${FUNCNAME[0]} TERM; probe_result ${FUNCNAME[0]} 143; }
t_int_exits_130_and_cleans_up() { probe_signal ${FUNCNAME[0]} INT; probe_result ${FUNCNAME[0]} 130; }
# A signal during cleanup is ignored: the delay holds cleanup open while the second and third signals arrive.
t_second_signal_during_cleanup_is_ignored() { PROBE_TRAP_DELAY=2 probe_signal ${FUNCNAME[0]} TERM INT TERM; probe_result ${FUNCNAME[0]} 143; }
t_hangup_during_cleanup_is_ignored() { PROBE_TRAP_DELAY=2 probe_signal ${FUNCNAME[0]} TERM INT HUP; probe_result ${FUNCNAME[0]} 143; }

# The private session bus: its address is under the run's JROOT and replaces the caller's in what the binaries get
# (JENV), the config activates nothing, and the daemon stops and JROOT goes when the run is terminated. The probe's
# folder has a short name: a unix socket's path holds at most 107 bytes.
t_private_bus_overrides_the_callers_and_dies_with_the_run() {
  local name=${FUNCNAME[0]} d="$TMP/pb" msg="" bus pid i gone=1
  mkdir -p "$d"; inside "$d/stub.pid"
  PROBE_BUS=1 BENCH_DBUS_DAEMON="$BUS_STUB" BUS_STUB_PIDFILE="$d/stub.pid" \
    DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent/owner-bus probe_signal pb TERM
  pid="$(cat "$d/stub.pid" 2>/dev/null)"; [ -z "$pid" ] || STARTED+=("$pid")
  bus="$(cat "$d/probe.sh.bus" 2>/dev/null)"
  [ -n "$PJROOT" ] && [ "$bus" = "unix:path=$PJROOT/run/bench-bus" ] || msg+=" [address '$bus', jroot '$PJROOT']"
  [ "$(cat "$d/probe.sh.printenv" 2>/dev/null)" = "$bus" ] || msg+=" [JENV gives '$(cat "$d/probe.sh.printenv" 2>&1)']"
  grep -qF "DBUS_SESSION_BUS_ADDRESS=$bus" "$d/probe.sh.jenv" 2>/dev/null || msg+=" [JENV: $(cat "$d/probe.sh.jenv" 2>&1)]"
  { grep -qF '<type>session</type>' "$d/probe.sh.conf" && grep -qF "<listen>$bus</listen>" "$d/probe.sh.conf" \
    && ! grep -q servicedir "$d/probe.sh.conf"; } 2>/dev/null || msg+=" [config: $(cat "$d/probe.sh.conf" 2>&1)]"
  if [ -n "$pid" ]; then # a liveness bound: the poll ends as soon as the daemon is gone
    for i in $(seq 600); do kill -0 "$pid" 2>/dev/null || { gone=0; break; }; sleep 0.1; done
  fi
  [ "$gone" = 0 ] || msg+=" [daemon '$pid' still running]"
  [ -z "$msg" ] && probe_result pb 143 "$name" || bad "$name" "$msg rc=$PRC stderr=$(head -c 300 "$d/stderr")"
}
# No daemon, or one that exits without listening: private_bus_start returns 1 naming it, and the run leaves no temp dir.
t_private_bus_without_a_daemon_fails_naming_it() {
  local d="$TMP/nobus" msg="" daemon out
  mkdir -p "$d/tmp"; inside "$d/tmp"
  for daemon in no-such-daemon "$BUS_SILENT"; do
    out="$(cd "$d" && TMPDIR="$d/tmp" OUT="$d/out" BENCH_DBUS_DAEMON="$daemon" bash -c \
      'source "$1"; private_bus_start || echo "rc=$? bus=${BENCH_BUS:-}"' _ "$HERE/scripts/bench-common.sh" 2>&1)"
    grep -qx 'rc=1 bus=' <<<"$out" && grep -qF "$daemon" <<<"$(grep -v '^rc=' <<<"$out")" && [ -z "$(ls -A "$d/tmp")" ] \
      || msg+=" [$daemon: out=$out tmp=$(ls -A "$d/tmp")]"
  done
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# A server with its tray on needs the private bus: jetty_server_start refuses (status 2, naming private_bus_start)
# while BENCH_BUS is unset, so under `set -e` the script exits 2 and its EXIT trap still cleans up. After
# private_bus_start, or with the tray off, it starts the server; with the bus, the server gets its address. A caller's
# BENCH_BUS does not count: it names no bus this run started.
t_a_tray_server_needs_the_private_bus() {
  local d="$TMP/jss" msg="" out rc tray bus pid i gone
  mkdir -p "$d/tmp"; inside "$d/tmp"
  # run_start NAME TRAY BUS [CALLER_BUS]: jetty_server_start as a windowed script calls it, after private_bus_start
  # when BUS is 1, with BENCH_BUS=CALLER_BUS exported by the caller when given.
  run_start() {
    rm -f "$d/$1.log"
    local -a caller=(); [ -z "${4:-}" ] || caller=("BENCH_BUS=$4")
    out="$(cd "$d" && env "${caller[@]}" TMPDIR="$d/tmp" OUT="$d/out" BENCH_TRAY="$2" BENCH_DBUS_DAEMON="$BUS_STUB" SERVER_STUB_LOG="$d/$1.log" \
      bash -c 'source "$1"; JETTY_SERVER=$2; [ "$3" = 0 ] || private_bus_start; jetty_server_start; echo "started bus=${BENCH_BUS:-}"' \
      _ "$HERE/scripts/bench-common.sh" "$SERVER_STUB" "$3" 2>&1)"; rc=$?
    pid="$(sed -n 's/^pid //p' "$d/$1.log" 2>/dev/null)"; [ -z "$pid" ] || STARTED+=("$pid")
    gone=1
    if [ -n "$pid" ]; then # a liveness bound: the poll ends as soon as the stub server is gone
      for i in $(seq 600); do kill -0 "$pid" 2>/dev/null || { gone=0; break; }; sleep 0.1; done
    fi
    [ -z "$(ls -A "$d/tmp")" ] || msg+=" [$1: temp left: $(ls -A "$d/tmp")]"
    [ -z "$pid" ] || [ "$gone" = 0 ] || msg+=" [$1: stub server $pid still running]"
  }
  run_start refused 1 0
  [ $rc -eq 2 ] && grep -q private_bus_start <<<"$out" && ! grep -q '^started' <<<"$out" && [ ! -e "$d/refused.log" ] \
    || msg+=" [tray on, no bus: rc=$rc out=$out log=$(cat "$d/refused.log" 2>&1)]"
  run_start caller 1 0 unix:path=/nonexistent/caller-bus
  [ $rc -eq 2 ] && grep -q private_bus_start <<<"$out" && ! grep -q '^started' <<<"$out" && [ ! -e "$d/caller.log" ] \
    || msg+=" [tray on, the caller's BENCH_BUS: rc=$rc out=$out log=$(cat "$d/caller.log" 2>&1)]"
  run_start bus 1 1
  bus="$(sed -n 's/^started bus=//p' <<<"$out")"
  [ $rc -eq 0 ] && [ -n "$bus" ] && grep -qx 'tray 1' "$d/bus.log" && grep -qxF "bus $bus" "$d/bus.log" \
    || msg+=" [tray on, bus: rc=$rc out=$out log=$(cat "$d/bus.log" 2>&1)]"
  for tray in 0 ""; do
    run_start "off$tray" "$tray" 0
    [ $rc -eq 0 ] && grep -q '^started' <<<"$out" && grep -qx 'tray 0' "$d/off$tray.log" \
      || msg+=" [tray '$tray', no bus: rc=$rc out=$out log=$(cat "$d/off$tray.log" 2>&1)]"
  done
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# A throwaway copy of the scripts with nothing built, as release-gate.test.sh's `setup` makes, and empty tool directories.
# The two scripts run below reach `require` before they start any process, so no window can open.
t_missing_requirement_leaves_no_temp_dir() {
  local d="$TMP/mr" s rc out msg="" want
  mkdir -p "$d/repo" "$d/tmp" "$d/tools" "$d/bin"; inside "$d/repo"
  git -C "$d/repo" init -q -b main; cp -r "$HERE/scripts" "$d/repo/"; rm -rf "$d/repo/scripts/tests"
  # A missing reference tool names bench-setup.sh; a missing Jetty binary names the build.
  for s in "bench-idle-mem.sh|bench-setup.sh" "profile-windowed.sh cat|build_release_apps"; do
    want="${s#*|}"; s="${s%%|*}"
    # shellcheck disable=SC2086 # the entry is a script and its arguments
    out="$(cd "$d/repo" && env -i PATH="/usr/bin:/bin" HOME="$d" TMPDIR="$d/tmp" BENCH_TOOLS="$d/tools" SPIKE_BIN="$d/bin" \
      GIT_CEILING_DIRECTORIES="$TMP" timeout 30 bash scripts/${s%% *} ${s#"${s%% *}"} 2>&1 </dev/null)"; rc=$?
    [ $rc -ne 0 ] && [ $rc -ne 124 ] && grep -q "^missing:.*$want" <<<"$out" && [ -z "$(ls -A "$d/tmp")" ] \
      || msg+=" [$s rc=$rc tmp=$(ls -A "$d/tmp" | head -3 | tr '\n' ' ') out=$(head -c 200 <<<"$out")]"
    rm -rf "${d:?}/tmp"; mkdir -p "$d/tmp"
  done
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# bench-slice.sh starts no private bus, so with BENCH_TRAY on it stops at the tray guard (exit 2, naming
# private_bus_start) before preflight; with it off the same run reaches preflight, which refuses the powersave governor.
# A throwaway copy of the scripts whose binaries and reference tools are empty, non-executable files, run with no
# display: it stops before it starts any process, so no window can open.
t_bench_slice_refuses_the_tray_before_preflight() {
  local d="$TMP/slice" msg="" out rc tray
  mkdir -p "$d/repo/target/release" "$d/tmp" "$d/tools/tools/bin" "$d/tools/vtebench/target/release" \
    "$d/tools/vtebench/benchmarks/dense_cells" "$d/bin"
  inside "$d/repo"
  git -C "$d/repo" init -q -b main; cp -r "$HERE/scripts" "$d/repo/"; rm -rf "$d/repo/scripts/tests"
  : >"$d/repo/target/release/jetty"; : >"$d/repo/target/release/jetty-server"
  : >"$d/tools/tools/bin/alacritty"; : >"$d/tools/tools/bin/hyperfine"; : >"$d/tools/spike-100mb.txt"
  : >"$d/tools/vtebench/target/release/vtebench"
  echo powersave >"$d/governor"
  for tray in 1 0; do
    out="$(cd "$d/repo" && env -i PATH="/usr/bin:/bin" HOME="$d" TMPDIR="$d/tmp" BENCH_TOOLS="$d/tools" SPIKE_BIN="$d/bin" \
      GIT_CEILING_DIRECTORIES="$TMP" GOVERNOR_FILE="$d/governor" BENCH_TRAY="$tray" \
      timeout 60 bash scripts/bench-slice.sh 2>&1 </dev/null)"; rc=$? # 60 s: a liveness bound; it exits at once
    if [ "$tray" = 1 ]; then
      [ $rc -eq 2 ] && grep -q 'private_bus_start' <<<"$out" && ! grep -q 'preflight:' <<<"$out" \
        || msg+=" [BENCH_TRAY=1: rc=$rc out=$(head -c 300 <<<"$out")]"
    else
      [ $rc -eq 2 ] && grep -q "^preflight: CPU governor is 'powersave'" <<<"$out" && ! grep -q private_bus_start <<<"$out" \
        || msg+=" [BENCH_TRAY=0: rc=$rc out=$(head -c 300 <<<"$out")]"
    fi
    [ -z "$(ls -A "$d/tmp")" ] || msg+=" [$tray: temp left: $(ls -A "$d/tmp")]"
  done
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

for t in $(declare -F | awk '{print $3}' | grep '^t_'); do $t; done
echo "Passed: $PASS, Failed: $FAIL"
[ $FAIL -eq 0 ] || { printf 'failed: %s\n' "${FAILED[@]}"; exit 1; }
