#!/usr/bin/env bash
private_dir() {
  local base path
  base=$(realpath -e "${TMPDIR:-/tmp}") || return 1
  path=$(realpath -m -- "$1") || return 1
  [[ "$path" == "$base"/* && "$1" != *$'\n'* ]]
}

capture_env() {
  local tmp=$1 n=$2 icd
  private_dir "$tmp" && [[ $n =~ ^[1-9][0-9]*$ ]] || return 1
  for icd in "${VK_ICD_FILENAMES:-}" /usr/share/vulkan/icd.d/lvp_icd*.json; do
    if [[ -f $icd && $icd != *$'\n'* ]]; then break; fi
  done
  [[ -f $icd ]] || { echo "Missing lavapipe ICD" >&2; return 1; }
  mkdir -p -m 700 "$tmp/run" || return 1
  cat <<VALUES
PATH=/usr/bin:/bin
HOME=$tmp/home
USER=demo
LANG=en_US.UTF-8
DISPLAY=:$n
WINIT_X11_SCALE_FACTOR=1.5
XDG_RUNTIME_DIR=$tmp/run
XDG_STATE_HOME=$tmp/state
XDG_CONFIG_HOME=$tmp/config
DBUS_SESSION_BUS_ADDRESS=unix:path=$tmp/no-bus
WGPU_BACKEND=vulkan
VK_ICD_FILENAMES=$icd
WITTY_LOG=info
CAPTURE_DIR=$tmp
VALUES
}

stop_run() {
  private_dir "$1" || return 1
  # Pin the PID before inspecting environ so even PID reuse cannot redirect a signal.
  python3 -I - "$1" <<'PY'
import os, signal, sys, time
from pathlib import Path

target = os.fsencode("XDG_RUNTIME_DIR=" + sys.argv[1] + "/run")
for attempt in range(30):
    found = False
    for proc in Path("/proc").glob("[0-9]*"):
        try:
            fd = os.pidfd_open(int(proc.name))
            try:
                if target in (proc / "environ").read_bytes().split(b"\0"):
                    signal.pidfd_send_signal(fd, signal.SIGTERM if attempt < 20 else signal.SIGKILL)
                    found = True
            finally:
                os.close(fd)
        except (PermissionError, ProcessLookupError, FileNotFoundError):
            continue
    if not found:
        break
    time.sleep(.05)
else:
    sys.exit("Capture processes did not stop")
PY
}
