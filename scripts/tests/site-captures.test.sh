#!/usr/bin/env bash
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../site/captures" && pwd)"
TMP="$(mktemp -d)" || exit 1
trap 'rm -rf "$TMP"' EXIT
source "$HERE/lib.sh" || exit 1
PASS=0; FAIL=0
export VK_ICD_FILENAMES="$TMP/mock.json"
touch "$VK_ICD_FILENAMES"

the_env_has_no_way_to_the_callers_session() {
  local result
  result="$(DISPLAY=:0 WAYLAND_DISPLAY=wayland-1 XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$UID}" capture_env "$TMP" 51)" || return 1
  diff -u - <(echo "$result" | sort) <<VALUES
CAPTURE_DIR=$TMP
DBUS_SESSION_BUS_ADDRESS=unix:path=$TMP/no-bus
DISPLAY=:51
HOME=$TMP/home
LANG=en_US.UTF-8
PATH=/usr/bin:/bin
USER=demo
VK_ICD_FILENAMES=$TMP/mock.json
WGPU_BACKEND=vulkan
WINIT_X11_SCALE_FACTOR=1.5
WITTY_LOG=info
XDG_CONFIG_HOME=$TMP/config
XDG_RUNTIME_DIR=$TMP/run
XDG_STATE_HOME=$TMP/state
VALUES
}

# Rejections must happen before importing Xlib, even without site packages.
refused() {
  local msg
  msg="$(python3 -S "$HERE/focus.py" "$TMP" "$@" 2>&1)" && return 1
  [[ "$msg" == "Refusing display"* ]]
}

only_known_capture_names_are_allowed() {
  local msg
  msg="$(bash "$HERE/capture.sh" --only ../unexpected 2>&1)" && return 1
  [[ $msg == "Unknown capture:"* ]]
}

display_zero_is_refused() {
  local n
  for n in 0 00; do
    echo "$n" >"$TMP/display"
    if capture_env "$TMP" "$n" >/dev/null; then return 1; fi
    refused ":$n" || return 1
  done
}

shortcut_refuses_an_unverified_display() {
  echo 51 >"$TMP/display"
  refused :52 --tab-two && refused :0 --tab-two
}

focus_refuses_a_display_it_did_not_start() {
  echo 51 >"$TMP/display"
  refused :52 && refused ""
}

outside_tmp_is_refused() {
  ! capture_env "$TMP/../../etc" 51 >/dev/null
}

stop_run_spares_other_processes() {
  local a b result=1
  XDG_RUNTIME_DIR="$TMP/run" sleep 15 & a=$!
  XDG_RUNTIME_DIR="$TMP/run-other" sleep 15 & b=$!
  for _ in {1..100}; do
    if grep -zFxq "XDG_RUNTIME_DIR=$TMP/run" "/proc/$a/environ" &&
       grep -zFxq "XDG_RUNTIME_DIR=$TMP/run-other" "/proc/$b/environ"; then break; fi
    sleep .01
  done
  stop_run "$TMP" || return 1
  if ! kill -0 "$a" 2>/dev/null && kill -0 "$b" 2>/dev/null; then result=0; fi
  kill "$a" "$b" 2>/dev/null
  wait "$a" "$b" 2>/dev/null
  return "$result"
}

cleanup_removes_tmp_even_if_stop_fails() {
  local status=0
  mkdir "$TMP/scratch" || return 1
  # Use a fresh shell so the test runner's conditional doesn't disable errexit.
  bash -eu -s "$TMP/scratch" <<SCRIPT || status=$?
tmp=\$1
run=\$tmp/scene
stop_run() { return 17; }
$(sed -n '/^cleanup() {/,/^trap cleanup EXIT/p' "$HERE/capture.sh")
SCRIPT
  [[ $status == 17 && ! -e $TMP/scratch ]]
}

the_scripts_name_no_home_path() {
  grep -rn '/home/' "$HERE"
  [[ $? == 1 ]]
}

export LC_ALL=C
for test in the_env_has_no_way_to_the_callers_session only_known_capture_names_are_allowed display_zero_is_refused \
  shortcut_refuses_an_unverified_display focus_refuses_a_display_it_did_not_start outside_tmp_is_refused stop_run_spares_other_processes \
  cleanup_removes_tmp_even_if_stop_fails the_scripts_name_no_home_path; do
  if "$test"; then echo "PASS $test"; ((PASS+=1))
  else echo "FAIL $test"; ((FAIL+=1)); fi
done
echo "Passed: $PASS, Failed: $FAIL"
[[ $FAIL == 0 ]]
