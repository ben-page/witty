#!/usr/bin/env bash
# Tests for own_pids in scripts/bench-common.sh against processes the test starts itself.
# Run: bash scripts/tests/bench-common.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
#
# Safety: every process the test starts is recorded by pid and only those pids are ever signalled. bench-common.sh is
# sourced in a subshell with BENCH_HEADLESS=1 and OUT inside the temp directory, as release-gate.sh does.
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

t_vte_edits_allows_only_the_workspace_append() {
  local d="$TMP/vte" msg="" got
  inside "$d"; mkdir -p "$d/benchmarks/cat"
  git -C "$d" init -q -b main
  printf '[package]\nname = "vtebench"\n' >"$d/Cargo.toml"; echo '/target/' >"$d/.gitignore"; echo cat >"$d/benchmarks/cat/benchmark"
  git -C "$d" add Cargo.toml .gitignore benchmarks
  git -C "$d" -c user.name=Test -c user.email=t@example.invalid commit -q --no-verify -m one
  local orig; orig="$(cat "$d/Cargo.toml")"
  # want_none/want_line NAME [PATH]: vte_edits prints nothing / a line naming PATH for the checkout as left; it is then reset.
  edits() { (source "$HERE/scripts/bench-common.sh"; VTE_DIR="$d"; vte_edits); }
  reset() { git -C "$d" reset -q --hard; git -C "$d" clean -qfd; mkdir -p "$d/target"; }
  want_none() { got="$(edits)"; [ -z "$got" ] || msg+=" [$1 printed: $got]"; reset; }
  want_line() { got="$(edits)"; grep -q "$2" <<<"$got" || msg+=" [$1 printed '$got', not $2]"; reset; }
  want_none clean
  printf '\n[workspace]\n' >>"$d/Cargo.toml"; want_none append
  mkdir -p "$d/target/release"; echo x >"$d/target/release/vtebench"; want_none target
  printf '\n[workspace]\nextra = 1\n' >>"$d/Cargo.toml"; want_line append_plus_line Cargo.toml
  { sed '1d' "$d/Cargo.toml"; printf '\n[workspace]\n'; } >"$d/c.new"; mv "$d/c.new" "$d/Cargo.toml"; want_line deleted_line Cargo.toml
  echo more >>"$d/benchmarks/cat/benchmark"; want_line benchmark benchmarks/cat/benchmark
  echo x >"$d/benchmarks/x"; want_line untracked benchmarks/x
  echo '# c' >>"$d/Cargo.toml"; git -C "$d" add Cargo.toml; want_line staged Cargo.toml
  echo more >>"$d/benchmarks/cat/benchmark"
  got="$(source "$HERE/scripts/bench-common.sh"; VTE_DIR="$d"; PIN_VTEBENCH="$(git -C "$d" rev-parse HEAD)"; pin_status vtebench)"
  grep -q "^vtebench: $(git -C "$d" rev-parse HEAD) has local edits: .*benchmarks/cat/benchmark" <<<"$got" \
    || msg+=" [pin_status printed: $got]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}
t_vte_edits_reports_what_it_cannot_read() {
  local d="$TMP/vte2" msg="" got
  inside "$d"; mkdir -p "$d/plain" "$d/sp" "$d/nonl"
  # A directory that is no repository, and a missing one: the failure is a line, and the pin reports it.
  for dir in "$d/plain" "$d/missing"; do
    got="$(source "$HERE/scripts/bench-common.sh"; VTE_DIR="$dir"; vte_edits)"
    grep -q "git status failed in $dir" <<<"$got" || msg+=" [$dir vte_edits printed: $got]"
    got="$(source "$HERE/scripts/bench-common.sh"; VTE_DIR="$dir"; PIN_VTEBENCH=abc; vte_head() { echo abc; }; pin_status vtebench)"
    grep -q "^vtebench: abc has local edits: .*git status failed in $dir" <<<"$got" || msg+=" [$dir pin_status printed: $got]"
  done
  edits() { (source "$HERE/scripts/bench-common.sh"; VTE_DIR="$1"; vte_edits); }
  commit() { git -C "$1" add -A; git -C "$1" -c user.name=Test -c user.email=t@example.invalid commit -q --no-verify -m one; }
  # A path with a space and a rename are named; a committed Cargo.toml without a final newline takes the append.
  git -C "$d/sp" init -q -b main; echo a >"$d/sp/a b"; echo r >"$d/sp/old"; printf '[package]' >"$d/sp/Cargo.toml"; commit "$d/sp"
  echo more >>"$d/sp/a b"; got="$(edits "$d/sp")"; grep -q 'a b' <<<"$got" || msg+=" [space printed: $got]"
  git -C "$d/sp" checkout -q -- .; git -C "$d/sp" mv old new; got="$(edits "$d/sp")"
  grep -q 'old' <<<"$got" && grep -q 'new' <<<"$got" || msg+=" [rename printed: $got]"
  git -C "$d/sp" reset -q --hard
  printf '\n[workspace]\n' >>"$d/sp/Cargo.toml"; got="$(edits "$d/sp")"; [ -z "$got" ] || msg+=" [no final newline printed: $got]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# jetty_config writes the shell list the server runs. For a checkout path holding a quote, a backslash or a command
# substitution, the TOML must parse and its third item, run by sh, must enter that folder and run nothing else.
t_jetty_config_runs_in_an_awkward_folder() {
  local d="$TMP/jc" f got ran msg="" cmd err rc
  local folders=("it's" 'a"b' 'a\b' 'a b' '$(touch pwned)' '50%')
  mkdir -p "$d/jroot/cfg/jetty" "$TMP/out"; inside "$d/jroot/cfg/jetty"
  for f in "${folders[@]}"; do
    mkdir -p "$d/run/$f"; inside "$d/run/$f"
    cmd="$(cd "$d/run" && BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; JROOT=$2; jetty_config "cd $(sh_quote "$3") && pwd"' _ \
      "$HERE/scripts/bench-common.sh" "$d/jroot" "$d/run/$f" 2>&1)" || { msg+=" [$f: jetty_config: $(head -c 150 <<<"$cmd")]"; continue; }
    got="$(python3 -I -c '
import sys, tomllib
with open(sys.argv[1], "rb") as fh:
    v = tomllib.load(fh)["shell"]
assert v[:2] == ["sh", "-c"] and len(v) == 3, v
sys.stdout.write(v[2])' "$d/jroot/cfg/jetty/config.toml" 2>&1)" || { msg+=" [$f: toml: $(head -c 150 <<<"$got")]"; continue; }
    ran="$(cd "$d" && sh -c "$got" 2>&1)"
    [ "$ran" = "$d/run/$f" ] || msg+=" [$f: ran: $(head -c 150 <<<"$ran")]"
  done
  mkdir -p "$d/run/a"$'\n'"b"
  err="$(BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; JROOT=$2; jetty_config "cd $(sh_quote "$3") && pwd"' _ \
    "$HERE/scripts/bench-common.sh" "$d/jroot" "$d/run/a"$'\n'"b" 2>&1 >/dev/null)"; rc=$?
  [ $rc -eq 2 ] && [ -n "$err" ] || msg+=" [newline folder: rc=$rc err=$err]"
  if [ -e "$d/pwned" ] || [ -e "$d/run/pwned" ]; then msg+=" [pwned exists]"; fi
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# TOML rejects a raw control character in a basic string, and the server would then keep its defaults and run the login
# shell: jetty_config refuses such a command (stderr, status 2) and leaves the config as it was.
t_jetty_config_refuses_a_control_character() {
  local d="$TMP/jcc" msg="" rc err c
  mkdir -p "$d/jroot/cfg/jetty" "$TMP/out"; inside "$d/jroot/cfg/jetty"
  printf 'old\n' >"$d/jroot/cfg/jetty/config.toml"
  for c in $'a\nb' $'a\rb' $'a\001b' $'a\177b'; do
    err="$(BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; JROOT=$2; jetty_config "$3"' _ "$HERE/scripts/bench-common.sh" "$d/jroot" "$c" 2>&1 >/dev/null)"; rc=$?
    [ $rc -eq 2 ] && [ -n "$err" ] || msg+=" [$(printf %q "$c"): rc=$rc err=$err]"
  done
  [ "$(cat "$d/jroot/cfg/jetty/config.toml")" = old ] || msg+=" [config was overwritten]"
  err="$(BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; JROOT=$2; jetty_config "$3"' _ "$HERE/scripts/bench-common.sh" "$d/jroot" $'a\tb' 2>&1)" \
    || msg+=" [a tab was refused: $err]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# sh_words WORD...: the words as one sh command string; sh -c of it sees exactly those words.
t_sh_words_round_trips_awkward_words() {
  local d="$TMP/sw" got want msg="" cmd
  mkdir -p "$d"; inside "$d"
  local words=("it's" 'a"b' 'a\b' 'a b' '$(touch pwned)' '50%' '' '*')
  cmd="$(BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; shift; sh_words "$@"' _ "$HERE/scripts/bench-common.sh" "${words[@]}" 2>&1)"
  got="$(cd "$d" && sh -c "set -- $cmd; for a in \"\$@\"; do printf '<%s>' \"\$a\"; done")"
  want="$(printf '<%s>' "${words[@]}")"
  [ "$got" = "$want" ] || msg+=" [want $want got $got]"
  [ -e "$d/pwned" ] && msg+=" [pwned exists]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# The reference Alacritty is always started on its defaults: every start of "$ALACRITTY" (continuation lines joined)
# passes the shared array as its first words, and the array holds exactly those four words.
t_the_reference_alacritty_runs_on_its_defaults() {
  local starts f msg="" args n
  # One line per start: file:line:text. A start is any use of $ALACRITTY that is not a tool check, a version probe, the
  # probe's own --alacritty option (only that argument is removed from the line; the probe adds the options itself), the
  # definition or a comment.
  starts="$(for f in "$HERE"/scripts/*.sh; do
    awk -v f="$f" '
      { if (buf == "") start = NR; buf = buf $0
        if ($0 ~ /\\$/) { sub(/\\$/, " ", buf); next }
        print f ":" start ":" buf; buf = "" }' "$f"
  done | sed 's/--alacritty "\$ALACRITTY"//g' | grep -E '\$\{?ALACRITTY\}?' \
    | grep -vE '^[^:]*:[0-9]+:[[:space:]]*#|require_tools|tool_version|ALACRITTY=' || true)"
  while IFS= read -r n; do
    [ -n "$n" ] || continue
    grep -qE '\$\{?ALACRITTY\}?"? +"\$\{ALACRITTY_ARGS\[@\]\}"' <<<"$n" || msg+=" [without the args: $n]"
  done <<<"$starts"
  n="$(grep -c . <<<"$starts")"
  [ "$n" -eq 3 ] || msg+=" [want 3 starts (1 idle-mem, 2 slice), found $n]"
  args="$(BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; echo "${#ALACRITTY_ARGS[@]} ${ALACRITTY_ARGS[*]}"' _ "$HERE/scripts/bench-common.sh" 2>&1)"
  [ "$args" = "4 --config-file /dev/null -o general.live_config_reload=false" ] || msg+=" [array: $args]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# A path that goes into a shell string goes through sh_quote or sh_words. The windowed scripts open windows and cannot
# run here, so this reads them. It scans every line that builds or hands over a command string (a jetty_config,
# hyperfine or `sh -c` line, and the assignments to work, a, IN_ROOT and JENV_STR), continuations joined. It removes
# each `$(sh_quote "…")` / `$(sh_words …)` segment whose arguments are quoted or literal, and fails closed: every
# `$VAR` left must be on the allowlist below. Limit: `$(sh_quote "$JETTY $JETTY_GRID")` (two words as one) passes.
t_command_strings_quote_every_path() {
  local f lines msg="" n=0 line rest prev v seen
  # Names that are not paths, each with its reason.
  local allow=' $ a work IN_ROOT JENV_STR JETTY_GRID MAX_SECS round '
  # $: a pid. a, work, IN_ROOT, JENV_STR: strings built from sh_quote/sh_words earlier (their own lines are scanned).
  # JETTY_GRID: two fixed words (--grid COLSxROWS). MAX_SECS: a number. round: a loop counter.
  lines="$(for f in bench-slice profile-windowed bench-idle-mem bench-common; do
    awk -v f="$f.sh" '
      { if (buf == "") start = NR; buf = buf $0
        if ($0 ~ /\\$/) { sub(/\\$/, " ", buf); next }
        print f ":" start ":" buf; buf = "" }' "$HERE/scripts/$f.sh"
  done | grep -E 'jetty_config "|^[^:]*:[0-9]+:[[:space:]]*hf |sh -c "|sh -c \$\(sh_quote|spike_server_start|^[^:]*:[0-9]+:[[:space:]]*(work|a|IN_ROOT|JENV_STR)=' \
    | grep -vE '^[^:]*:[0-9]+:[[:space:]]*#' || true)"
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    n=$((n+1)); rest="${line#*:*:}"
    # run_bounded's own words are argv; only its sh -c text is a string.
    case "$rest" in *run_bounded*) rest="sh -c ${rest#*sh -c }" ;; esac
    while prev="$rest"; rest="$(sed -E 's/\$\(sh_(quote|words)( +("[^"()]*"|[^ "$()]+))+\)//g' <<<"$rest")"; [ "$rest" != "$prev" ]; do :; done
    for v in $(grep -oE '\$(\$|\{?[A-Za-z_][A-Za-z0-9_]*)' <<<"$rest" | sed -E 's/^\$\{?//'); do
      case "$allow" in *" $v "*) ;; *) msg+=" [bare \$$v: ${line:0:150}]" ;; esac
    done
  done <<<"$lines"
  [ "$n" -ge 14 ] || msg+=" [only $n command-string lines found; the scan is stale]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

for t in $(declare -F | awk '{print $3}' | grep '^t_'); do $t; done
echo "Passed: $PASS, Failed: $FAIL"
[ $FAIL -eq 0 ] || { printf 'failed: %s\n' "${FAILED[@]}"; exit 1; }
