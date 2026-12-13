#!/usr/bin/env bash
# Owner-run: the `#[ignore]`d tests the gate skips, because they need a GPU or a real D-Bus daemon.
# Usage: scripts/check-ignored.sh [gpu] [dbus]   (no argument runs both)
#   gpu   jetty-render's tests/gpu_smoke.rs (renders offscreen and sends a real validation error through the window's
#         uncaptured-error handler) and jetty-ui's app/gpu_tests.rs (the window's frames on a headless render state:
#         what the end of a frame gives back); both need a GPU adapter
#   dbus  jetty-dbus's tests/real_daemon.rs (starts a private dbus-daemon, one test thread)
# Prints `<set>: Passed: N, Failed: M` per set, summed over its commands. Exit 0 when every command of every requested
# set ran tests and none failed; 1 when a set failed, one of its commands ran zero tests (a filter that matches
# nothing exits 0 in cargo; named) or cargo failed; 2 on a bad argument or a missing dbus-daemon (named, before any
# cargo run). Runs from the repo root, with `--locked` like scripts/check.sh.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

sets=("$@")
[ ${#sets[@]} -gt 0 ] || sets=(gpu dbus)
for set in "${sets[@]}"; do
  case "$set" in
    gpu|dbus) ;;
    *) echo "usage: scripts/check-ignored.sh [gpu] [dbus]" >&2; exit 2 ;;
  esac
done
for set in "${sets[@]}"; do
  if [ "$set" = dbus ] && ! command -v dbus-daemon >/dev/null 2>&1; then
    echo "check-ignored: dbus-daemon not found; the dbus set needs it" >&2
    exit 2
  fi
done

# Runs one command of set `$set` and adds its counts to `passed` and `failed`; sets `status` to 1 when cargo failed
# or the command ran no tests (named).
run_command() {
  local out rc line p=0 f=0
  out="$("$@" 2>&1)"; rc=$?
  printf '%s\n' "$out"
  # One `test result:` line per test binary; sum them.
  while IFS= read -r line; do
    if [[ "$line" =~ ^test\ result:\ .*\ ([0-9]+)\ passed\;\ ([0-9]+)\ failed ]]; then
      p=$((p + BASH_REMATCH[1])); f=$((f + BASH_REMATCH[2]))
    fi
  done <<<"$out"
  passed=$((passed + p)); failed=$((failed + f))
  [ $rc -eq 0 ] || status=1
  if [ $((p + f)) -eq 0 ]; then
    echo "check-ignored: $set: \`$*\` ran no tests" >&2
    status=1
  fi
}

status=0
for set in "${sets[@]}"; do
  passed=0; failed=0
  case "$set" in
    gpu)
      run_command cargo test --locked -p jetty-render --test gpu_smoke -- --ignored
      run_command cargo test --locked -p jetty-ui --lib -- --ignored gpu_tests
      ;;
    dbus) run_command cargo test --locked -p jetty-dbus --test real_daemon -- --ignored --test-threads=1 ;;
  esac
  echo "$set: Passed: $passed, Failed: $failed"
  [ $failed -eq 0 ] || status=1
done
exit $status
