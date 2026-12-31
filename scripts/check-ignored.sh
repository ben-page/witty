#!/usr/bin/env bash
# Owner-run tests the gate skips. No arguments runs gpu, dbus, x11, wayland and fonts.
# Usage: scripts/check-ignored.sh [gpu] [dbus] [x11] [wayland] [fonts] [pty] [latency] [systemd]
#   gpu   witty-render's tests/gpu_smoke.rs (renders offscreen and sends a real validation error through the window's
#         uncaptured-error handler) and witty-ui's app/gpu_tests.rs (the window's frames on a headless render state:
#         what the end of a frame gives back, and where it paints the panes); both need a GPU adapter
#   dbus  witty-dbus's tests/real_daemon.rs (starts a private dbus-daemon, one test thread)
#   x11   witty-platform's Xvfb tests (the X11 key tap and its keymap, filter `x11`; need Xvfb, setxkbmap and xkbcomp)
#         and witty-client-app's tests/x11_raise.rs (raising Witty's windows on Xvfb under Openbox and xfwm4) and
#         tests/x11_keys.rs (keypad keys on Witty's window under Openbox); the client's need Xvfb, openbox, xfwm4,
#         dbus-run-session and lavapipe, and fail naming one that is missing; builds witty-server and witty-keeper
#         first, which they need beside witty
#   wayland witty-client-app's tests/wayland_raise.rs (raising Witty's windows under headless mutter; needs mutter,
#         dbus-run-session and lavapipe, and fails naming one that is missing); builds witty-server and witty-keeper
#         first, as x11 does
#   fonts system JetBrains Mono, DejaVu Sans Mono, Noto Sans Mono CJK SC, Noto Sans CJK JP and Noto Color Emoji
#   pty   20 s paste progress trace under output flood on a Linux PTY
#   latency interactive Wayland desktop only. Needs PipeWire screen sharing, /dev/uinput and Alacritty.
#         Builds the spike. Follow the capture prompt, then leave the keyboard and mouse alone.
#   systemd witty-server-app's tests/memory_kill.rs (a memory kill in one terminal, what the server and the
#         terminals' programs outlive, and a window the tray opens, on the real systemd user manager; needs cgroup v2,
#         for the memory kill also the memory controller and systemd 259, and for the tray dbus-daemon and busctl; a
#         test fails naming what it misses; one test thread); builds witty-keeper and witty-tray first, which it needs
#         beside witty-server
# Prints `<set>: Passed: N, Failed: M` per set, summed over its commands. Exit 0 when every command of every requested
# set ran tests and none failed; 1 when a set failed, one of its commands ran zero tests (a filter that matches
# nothing exits 0 in cargo; named), a build failed (named) or cargo failed; 2 on a bad argument or a missing
# dbus-daemon, systemd-run or busctl (named, before any cargo run). Runs from the repo root, with `--locked` like
# scripts/check.sh.
set -uo pipefail
shopt -s lastpipe  # Keep run_command's counters in this shell while streaming prompts.
cd "$(dirname "${BASH_SOURCE[0]}")/.."

sets=("$@")
[ ${#sets[@]} -gt 0 ] || sets=(gpu dbus x11 wayland fonts)
for set in "${sets[@]}"; do
  case "$set" in
    gpu|dbus|x11|wayland|fonts|pty|latency|systemd) ;;
    *) echo "usage: scripts/check-ignored.sh [gpu] [dbus] [x11] [wayland] [fonts] [pty] [latency] [systemd]" >&2; exit 2 ;;
  esac
done
for set in "${sets[@]}"; do
  case "$set" in
    dbus) needs=(dbus-daemon) ;;
    systemd) needs=(systemd-run dbus-daemon busctl) ;;
    *) needs=() ;;
  esac
  for tool in "${needs[@]}"; do
    if ! command -v "$tool" >/dev/null 2>&1; then
      echo "check-ignored: $tool not found; the $set set needs it" >&2
      exit 2
    fi
  done
done

# Runs one command of set `$set` and adds its counts to `passed` and `failed`; sets `status` to 1 when cargo failed
# or the command ran no tests (named).
run_command() {
  local rc line p=0 f=0
  # One `test result:` line per test binary; sum them.
  "$@" 2>&1 | while IFS= read -r line || [ -n "$line" ]; do
    printf '%s\n' "$line"
    if [[ "$line" =~ ^test\ result:\ .*\ ([0-9]+)\ passed\;\ ([0-9]+)\ failed ]]; then
      p=$((p + BASH_REMATCH[1])); f=$((f + BASH_REMATCH[2]))
    fi
  done
  rc=${PIPESTATUS[0]}
  passed=$((passed + p)); failed=$((failed + f))
  if [ $((p + f)) -eq 0 ]; then
    echo "check-ignored: $set: \`$*\` ran no tests" >&2
    rc=1
  fi
  if [ $rc -ne 0 ] || [ $f -ne 0 ]; then
    status=1
    return 1
  fi
}

# Runs a build step of set `$set`; sets `status` to 1 when it fails (named).
run_build() {
  if ! "$@"; then
    echo "check-ignored: $set: \`$*\` failed" >&2
    status=1
    return 1
  fi
}

# The capture check needs motion and the timings need stillness. Each test owns the desktop
# alone. Stop at the first failure, before any later test can inject keys.
run_latency() {
  local probe=(cargo test --release --locked -p witty-latency-probe --test live -- --ignored --exact --nocapture)
  echo "Owner only. Wayland screen sharing, /dev/uinput and Alacritty required. The probe types into real windows."
  # The preset looks under spike/target even when CARGO_TARGET_DIR is set.
  run_build cargo build --release --locked --manifest-path spike/Cargo.toml --workspace --target-dir spike/target || return 1
  echo "Approve screen sharing if asked. Scroll or drag only during the NOW prompt."
  run_command "${probe[@]}" live_capture_delivers_frames || return 1
  echo "Hands off the keyboard and mouse during timing. The probe types a period and Backspace."
  run_command "${probe[@]}" live_uinput_device_creates_and_drops || return 1
  run_command "${probe[@]}" live_alacritty_is_plausible || return 1
  run_command "${probe[@]}" live_gate_spike_vs_alacritty
}

status=0
for set in "${sets[@]}"; do
  passed=0; failed=0
  case "$set" in
    gpu)
      run_command cargo test --locked -p witty-render --test gpu_smoke -- --ignored
      run_command cargo test --locked -p witty-ui --lib -- --ignored gpu_tests
      ;;
    dbus) run_command cargo test --locked -p witty-dbus --test real_daemon -- --ignored --test-threads=1 ;;
    x11)
      run_build cargo build --locked -p witty-server-app -p witty-keeper-app
      run_command cargo test --locked -p witty-platform --features wayland,x11 --lib -- --ignored x11
      run_command cargo test --locked -p witty-client-app --test x11_raise -- --ignored
      run_command cargo test --locked -p witty-client-app --test x11_keys -- --ignored
      ;;
    wayland)
      run_build cargo build --locked -p witty-server-app -p witty-keeper-app
      run_command cargo test --locked -p witty-client-app --test wayland_raise -- --ignored
      ;;
    fonts) run_command cargo test --locked -p witty-render --lib -- --ignored atlas::fonts::tests:: flag::tests:: ;;
    pty) run_command cargo test --locked -p witty-pty --test pty -- --ignored --exact --nocapture large_paste_flood_progress_trace ;;
    latency) run_latency ;;
    systemd)
      run_build cargo build --locked -p witty-keeper-app -p witty-tray-app
      run_command cargo test --locked -p witty-server-app --test memory_kill -- --ignored --test-threads=1
      ;;
  esac
  echo "$set: Passed: $passed, Failed: $failed"
  [ $failed -eq 0 ] || status=1
done
exit $status
