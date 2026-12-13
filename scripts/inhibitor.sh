# A screen-lock inhibitor held for a whole run (sourced, not executed), for release-gate.sh and perf-overnight.sh.
#
# start_inhibitor NAME WHY PREFIX: PREFIX is a command that holds the inhibition while it runs the command given after
# it (empty: `kde-inhibit --power --screenSaver`, else `systemd-inhibit --what=idle:sleep --who=NAME --why=WHY`, else
# none, with a warning; `none`: none). It returns once that command has started, so the lock is held before the run's
# first step; or, with a warning, once the prefix has exited or INHIBIT_WAIT_TENTHS tenths of a second have passed.
# NAME prefixes the warnings. stop_inhibitor releases it (the caller traps it on EXIT); its own session, so the kill
# takes its children too.
INHIBIT_PID=""
INHIBIT_DIR=""
INHIBIT_WAIT_TENTHS=100
start_inhibitor() {
  local name="$1" why="$2" cmd="$3" held i
  if [ -z "$cmd" ]; then
    if command -v kde-inhibit >/dev/null 2>&1; then cmd="kde-inhibit --power --screenSaver"
    elif command -v systemd-inhibit >/dev/null 2>&1; then cmd="systemd-inhibit --what=idle:sleep --who=$name --why=\"$why\""
    else echo "$name: no kde-inhibit or systemd-inhibit; turn off automatic screen locking and blanking for this run" >&2; return 0
    fi
  fi
  [ "$cmd" != none ] || return 0
  INHIBIT_DIR="$(mktemp -d)" || {
    echo "$name: no temporary folder for the screen-lock inhibitor; turn off automatic screen locking and blanking for this run" >&2
    return 0
  }
  held="$INHIBIT_DIR/held"
  # Both inhibit tools take the lock before they start their command: the command marks it held, then blocks.
  setsid bash -c "$cmd sh -c 'touch \"\$0\" && exec sleep infinity' \"\$1\"" _ "$held" >/dev/null 2>&1 </dev/null &
  INHIBIT_PID=$!
  for ((i = 0; i < INHIBIT_WAIT_TENTHS; i++)); do
    [ ! -e "$held" ] || return 0
    kill -0 "$INHIBIT_PID" 2>/dev/null || break
    sleep 0.1
  done
  [ ! -e "$held" ] || return 0
  echo "$name: the screen-lock inhibitor ($cmd) did not take its lock; turn off automatic screen locking and blanking for this run" >&2
}
stop_inhibitor() {
  [ -z "$INHIBIT_PID" ] || { kill -- "-$INHIBIT_PID" 2>/dev/null || kill "$INHIBIT_PID" 2>/dev/null; wait "$INHIBIT_PID" 2>/dev/null; }
  INHIBIT_PID=""
  [ -z "$INHIBIT_DIR" ] || rm -rf "$INHIBIT_DIR"
  INHIBIT_DIR=""
}
