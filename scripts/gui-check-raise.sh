#!/usr/bin/env bash
# Owner-run: a sandboxed Witty for the raise hand checks (#434, #448). It never touches the live Witty on the default
# socket: every run gets a fresh, short XDG_RUNTIME_DIR (mode 0700; sun_path is 108 bytes), XDG_STATE_HOME and
# XDG_CONFIG_HOME under one sandbox directory, runs this branch's binaries (never ~/.cargo/bin) with WITTY_LOG=debug,
# and stops only the processes whose /proc/<pid>/environ holds the sandbox's XDG_RUNTIME_DIR.
#
# Usage: scripts/gui-check-raise.sh [--x11 | --mutter] [--bin-dir DIR] [--dry-run]
#        scripts/gui-check-raise.sh --stop SANDBOX
#   (default)     Wayland on the live compositor (KWin): windows through its Wayland socket.
#   --x11         the windows and the tray on X11 through Xwayland (`env -u WAYLAND_DISPLAY DISPLAY=:0`).
#   --mutter      a nested mutter (`mutter --devkit`, run in the sandbox) with Witty's windows on its Wayland display.
#   --bin-dir D   where witty, witty-server and witty-tray are (default: target/debug of this checkout).
#   --dry-run     print the sandbox and the commands, start nothing, make no directory.
#   --stop SBX    stop what the sandbox SBX (printed by a run) started, and nothing else.
# A run starts `witty`, prints the sandbox paths and the logs to read, and waits for Enter (or Ctrl-C), then stops the
# sandbox's processes. The server starts the tray beside itself, from the same environment, so `--x11` puts the tray
# on X11 too. Window logs: $SANDBOX/window.log (every window process shares it); the server's, and the tray's:
# $XDG_STATE_HOME/witty/server.log.
# The sandbox keeps the session D-Bus: the tray and notification checks need the desktop's real tray host and
# notification server.
# Exit: 0 done, 1 a start failed, 2 a bad argument or a missing binary.
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MUTTER_DISPLAY=witty-wl

usage() { sed -n '/^# Usage:/,/^# Exit:/p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }
die() { echo "gui-check-raise: $*" >&2; exit 2; }

# Stops every process of this user whose environment holds XDG_RUNTIME_DIR=$1/run, and nothing else.
stop_sandbox() {
  local run="$1/run" env pid
  [ -d "$1" ] || die "no such sandbox: $1"
  for env in /proc/[0-9]*/environ; do
    pid="${env#/proc/}"; pid="${pid%/environ}"
    [ "$pid" = "$$" ] && continue
    # Another user's environ is unreadable, and a process can exit mid-loop: both are passed over in silence.
    if grep -qzxF "XDG_RUNTIME_DIR=$run" "$env" 2>/dev/null; then
      kill "$pid" 2>/dev/null && echo "stopped $pid"
    fi
  done
  return 0
}

mode=wayland bin_dir="$ROOT/target/debug" dry=0 stop=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --x11|--mutter)
      [ "$mode" = wayland ] || die "give one of --x11 and --mutter, not both"
      mode="${1#--}" ;;
    --bin-dir) [ $# -ge 2 ] || die "--bin-dir needs a directory"; bin_dir="$2"; shift ;;
    --dry-run) dry=1 ;;
    --stop)
      [ $# -ge 2 ] && [ -n "$2" ] || die "--stop needs the sandbox directory a run printed"
      stop="$2"; shift
      while [ "${#stop}" -gt 1 ] && [ "${stop%/}" != "$stop" ]; do stop="${stop%/}"; done ;;
    *) die "unknown argument: $1 (see --help)" ;;
  esac
  shift
done

if [ -n "$stop" ]; then stop_sandbox "$stop"; exit 0; fi

for b in witty witty-server witty-tray; do
  [ -x "$bin_dir/$b" ] || die "$bin_dir/$b is missing or not executable (build it, or pass --bin-dir)"
done
bin_dir="$(cd "$bin_dir" && pwd)"
[ "$mode" != mutter ] || command -v mutter >/dev/null || [ "$dry" -eq 1 ] || die "mutter is not installed (sudo pacman -S --needed mutter)"

# The live compositor's socket, absolute, for the default mode.
live_wayland="${WAYLAND_DISPLAY:-wayland-0}"
case "$live_wayland" in /*) ;; *) live_wayland="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/$live_wayland" ;; esac

if [ "$dry" -eq 1 ]; then SB="$(mktemp -u -d /tmp/jr.XXXXXX)"; else SB="$(mktemp -d /tmp/jr.XXXXXX)"; fi
RUN="$SB/run" STATE="$SB/state" CONF="$SB/config" WLOG="$SB/window.log" MLOG="$SB/mutter.log"
SBENV=("XDG_RUNTIME_DIR=$RUN" "XDG_STATE_HOME=$STATE" "XDG_CONFIG_HOME=$CONF" "WITTY_LOG=debug")
case "$mode" in
  wayland) CLIENT=(env "WAYLAND_DISPLAY=$live_wayland" "${SBENV[@]}" "$bin_dir/witty") ;;
  x11)     CLIENT=(env -u WAYLAND_DISPLAY DISPLAY=:0 "${SBENV[@]}" "$bin_dir/witty") ;;
  mutter)  CLIENT=(env -u DISPLAY "WAYLAND_DISPLAY=$MUTTER_DISPLAY" "${SBENV[@]}" "$bin_dir/witty") ;;
esac
# mutter's devkit viewer draws its screen through PipeWire, whose socket is in the live runtime dir; without it mutter
# fails ("Failed to connect pipewire context"), and a check run so saw Witty's connection end in Broken pipe.
live_pipewire="${PIPEWIRE_RUNTIME_DIR:-${XDG_RUNTIME_DIR:-/run/user/$(id -u)}}"
MUTTER=(env "WAYLAND_DISPLAY=$live_wayland" "PIPEWIRE_RUNTIME_DIR=$live_pipewire" "${SBENV[@]}" mutter --wayland --no-x11 --devkit --wayland-display "$MUTTER_DISPLAY")

report() {
  echo "sandbox ($mode):  $SB"
  echo "  XDG_RUNTIME_DIR=$RUN"
  echo "  XDG_STATE_HOME=$STATE"
  echo "  XDG_CONFIG_HOME=$CONF"
  echo "  socket:       $RUN/witty/server.sock (not the live one)"
  echo "  WITTY_LOG=debug"
  [ "$mode" = mutter ] && echo "  mutter:       ${MUTTER[*]}"
  echo "  client:       ${CLIENT[*]}"
  echo "logs to read:"
  echo "  window logs:  $WLOG"
  echo "  server+tray:  $STATE/witty/server.log"
  [ "$mode" = mutter ] && echo "  mutter:       $MLOG"
  echo "stop with:      scripts/gui-check-raise.sh --stop $SB"
}
if [ "$dry" -eq 1 ]; then echo "dry run: nothing started"; report; exit 0; fi

mkdir -p "$STATE" "$CONF" && install -d -m 0700 "$RUN" || { echo "gui-check-raise: cannot make $SB" >&2; exit 1; }
# The sandbox is stopped once, by whichever comes first: Enter, Ctrl-C, TERM or exit. A second Ctrl-C while it stops is
# ignored rather than starting the sweep again.
stopped=0
finish() {
  trap '' INT TERM
  [ "$stopped" -eq 1 ] && return 0
  stopped=1
  echo; echo "stopping the sandbox"
  stop_sandbox "$SB"
}
trap 'finish; exit 0' INT TERM
trap finish EXIT
report

if [ "$mode" = mutter ]; then
  "${MUTTER[@]}" >"$MLOG" 2>&1 &
  for _ in $(seq 1 150); do [ -S "$RUN/$MUTTER_DISPLAY" ] && break; sleep 0.1; done
  [ -S "$RUN/$MUTTER_DISPLAY" ] || { echo "gui-check-raise: mutter made no $RUN/$MUTTER_DISPLAY; see $MLOG" >&2; exit 1; }
fi

"${CLIENT[@]}" 2>>"$WLOG" &
client=$!
if [ -t 0 ]; then
  read -r -p "Running. Press Enter to stop the sandbox. " _
else
  wait "$client"
fi
