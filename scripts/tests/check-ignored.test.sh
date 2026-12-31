#!/usr/bin/env bash
# Tests for scripts/check-ignored.sh, with a stand-in `cargo` that prints canned `test result:` lines. No real cargo,
# no dbus-daemon, no systemd, no GPU and no X server is needed.
# Run: bash scripts/tests/check-ignored.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0; FAILED=()
SYS_PATH="/usr/local/bin:/usr/bin:/bin"

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }
# Points D at a fresh sandbox: $D/bin holds the stand-ins, $D/cargo.log one line per cargo call. The stand-in cargo
# prints $D/render.out for a call naming witty-render, $D/ui.out for one naming witty-ui (5 passed unless a test
# writes it), $D/dbus.out for one naming witty-dbus, $D/platform.out for one naming witty-platform (3 passed unless a
# test writes it), $D/keys.out for one naming x11_keys (1 passed unless a test writes it) and $D/x11.out for any other
# naming witty-client-app (the x11 and wayland sets; 2 passed unless a test writes it), $D/single.out for one naming
# memory_kill, then exits with $CARGO_RC (default 0), or with $BUILD_RC (default 0) for a `cargo build`.
# $D/bin/dbus-daemon, systemd-run and busctl are stand-ins too; $D/nodbus is a PATH with every tool but those three.
sandbox() {
  D="$TMP/$1"; mkdir -p "$D/bin" "$D/nodbus"
  cat >"$D/bin/cargo" <<STUB
#!/bin/sh
echo "\$*" >>"$D/cargo.log"
case "\$*" in
  *atlas::fonts::tests::*) cat "$D/fonts.out" ;;
  *witty-render*) cat "$D/render.out" ;;
  *witty-ui*) cat "$D/ui.out" ;;
  *witty-dbus*) cat "$D/dbus.out" ;;
  *witty-platform*) cat "$D/platform.out" ;;
  *witty-pty*) echo "paste trace"; cat "$D/single.out" ;;
  *live_capture_delivers_frames*)
    echo "NOW: scroll a page"
    if [ -p "$D/seen" ]; then timeout 5 head -n1 <"$D/seen" >/dev/null || exit 1; fi
    cat "$D/capture.out" ;;
  *witty-latency-probe*) echo "timing"; cat "$D/single.out" ;;
  *x11_keys*) cat "$D/keys.out" ;;
  *witty-client-app*) cat "$D/x11.out" ;;
  *memory_kill*) cat "$D/single.out" ;;
  build\ *) exit \${BUILD_RC:-0} ;;
esac
exit \${CARGO_RC:-0}
STUB
  printf '#!/bin/sh\nexit 0\n' >"$D/bin/dbus-daemon"
  cp "$D/bin/dbus-daemon" "$D/bin/systemd-run"
  cp "$D/bin/dbus-daemon" "$D/bin/busctl"
  chmod +x "$D/bin/cargo" "$D/bin/dbus-daemon" "$D/bin/systemd-run" "$D/bin/busctl"
  for tool in bash dirname grep awk sed cat; do ln -s "$(PATH="$SYS_PATH" command -v "$tool")" "$D/nodbus/$tool"; done
  ln -s "$D/bin/cargo" "$D/nodbus/cargo"
  result() { printf 'test result: %s. %s passed; %s failed; %s ignored; 0 measured; 0 filtered out; finished in 0.01s\n' "$@"; }
  result ok 5 0 0 >"$D/ui.out"; result ok 2 0 0 >"$D/x11.out"; result ok 3 0 0 >"$D/platform.out"
  result ok 1 0 0 >"$D/keys.out"
  result ok 8 0 0 >"$D/fonts.out"
  result ok 1 0 0 >"$D/capture.out"
  result ok 1 0 0 >"$D/single.out"
}
run() { PATH="$D/bin:$SYS_PATH" bash "$HERE/scripts/check-ignored.sh" "$@" 2>&1; }

t_zero_tests_run_fails() {
  sandbox a; result ok 0 0 5 >"$D/render.out"; result ok 0 0 5 >"$D/ui.out"; result ok 7 0 0 >"$D/dbus.out"
  out="$(run)"; rc=$?
  [ $rc -ne 0 ] && grep -q '^gpu: Passed: 0, Failed: 0' <<<"$out" && grep -q '^dbus: Passed: 7, Failed: 0' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_counts_are_summed_across_binaries() {
  sandbox b; { result ok 3 0 0; result ok 2 0 1; } >"$D/render.out"; result ok 4 0 0 >"$D/ui.out"
  result ok 7 0 0 >"$D/dbus.out"
  out="$(run gpu)"; rc=$?
  [ $rc -eq 0 ] && grep -q '^gpu: Passed: 9, Failed: 0' <<<"$out" && ! grep -q '^dbus:' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_a_failed_test_fails_the_run() {
  sandbox c; { result ok 3 0 0; result FAILED 1 2 0; } >"$D/render.out"; result ok 1 0 0 >"$D/ui.out"
  result ok 7 0 0 >"$D/dbus.out"
  out="$(run)"; rc=$?
  [ $rc -ne 0 ] && grep -q '^gpu: Passed: 5, Failed: 2' <<<"$out" && grep -q '^dbus: Passed: 7, Failed: 0' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_a_cargo_failure_with_no_result_line_fails() {
  sandbox d; : >"$D/render.out"; : >"$D/ui.out"
  out="$(CARGO_RC=101 run gpu)"; rc=$?
  [ $rc -ne 0 ] && grep -q '^gpu: Passed: 0, Failed: 0' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_cargo_exit_code_fails_a_set_that_counts_green() {
  sandbox e; result ok 5 0 0 >"$D/render.out"
  out="$(CARGO_RC=101 run gpu)"; rc=$?
  [ $rc -ne 0 ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_one_command_of_a_set_running_no_tests_fails_it() {
  sandbox j; result ok 5 0 0 >"$D/render.out"; result ok 0 0 0 >"$D/ui.out"
  out="$(run gpu)"; rc=$?
  [ $rc -ne 0 ] && grep -q '^gpu: Passed: 5, Failed: 0' <<<"$out" && grep -q 'witty-ui.*ran no tests' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_the_sets_run_locked_with_the_headers_flags() {
  sandbox f; result ok 5 0 0 >"$D/render.out"; result ok 7 0 0 >"$D/dbus.out"
  out="$(run)"; rc=$?
  want="test --locked -p witty-render --test gpu_smoke -- --ignored
test --locked -p witty-ui --lib -- --ignored gpu_tests
test --locked -p witty-dbus --test real_daemon -- --ignored --test-threads=1
build --locked -p witty-server-app -p witty-keeper-app
test --locked -p witty-platform --features wayland,x11 --lib -- --ignored x11
test --locked -p witty-client-app --test x11_raise -- --ignored
test --locked -p witty-client-app --test x11_keys -- --ignored
build --locked -p witty-server-app -p witty-keeper-app
test --locked -p witty-client-app --test wayland_raise -- --ignored
test --locked -p witty-render --lib -- --ignored atlas::fonts::tests:: flag::tests::"
  [ $rc -eq 0 ] && [ "$(cat "$D/cargo.log")" = "$want" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_a_font_failure_alone_blocks_a_release() {
  sandbox missingfont; result ok 5 0 0 >"$D/render.out"; result ok 7 0 0 >"$D/dbus.out"
  result FAILED 7 1 0 >"$D/fonts.out"
  out="$(run)"; rc=$?
  [ $rc -eq 1 ] && grep -q '^fonts: Passed: 7, Failed: 1' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_missing_dbus_daemon_is_refused() {
  sandbox g; result ok 5 0 0 >"$D/render.out"
  out="$(PATH="$D/nodbus" bash "$HERE/scripts/check-ignored.sh" 2>&1)"; rc=$?
  [ $rc -eq 2 ] && grep -q 'dbus-daemon' <<<"$out" && [ ! -e "$D/cargo.log" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_gpu_alone_does_not_need_dbus_daemon() {
  sandbox h; result ok 5 0 0 >"$D/render.out"
  out="$(PATH="$D/nodbus" bash "$HERE/scripts/check-ignored.sh" gpu 2>&1)"; rc=$?
  [ $rc -eq 0 ] && grep -q '^gpu: Passed: 10, Failed: 0' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_x11_alone_builds_the_desks_binaries_then_runs_its_tests() {
  sandbox k
  out="$(run x11)"; rc=$?
  want="build --locked -p witty-server-app -p witty-keeper-app
test --locked -p witty-platform --features wayland,x11 --lib -- --ignored x11
test --locked -p witty-client-app --test x11_raise -- --ignored
test --locked -p witty-client-app --test x11_keys -- --ignored"
  [ $rc -eq 0 ] && grep -q '^x11: Passed: 6, Failed: 0' <<<"$out" && ! grep -q '^gpu:\|^dbus:' <<<"$out" \
    && [ "$(cat "$D/cargo.log")" = "$want" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_a_failed_build_fails_the_x11_set() {
  sandbox l
  out="$(BUILD_RC=101 run x11)"; rc=$?
  [ $rc -eq 1 ] && grep -q 'x11: `cargo build .*` failed' <<<"$out" && grep -q '^x11: Passed: 6, Failed: 0' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_the_x11_set_fails_when_the_platform_set_runs_no_tests() {
  sandbox o; result ok 0 0 0 >"$D/platform.out"
  out="$(run x11)"; rc=$?
  [ $rc -eq 1 ] && grep -q 'x11: `cargo test .*witty-platform.*` ran no tests' <<<"$out" \
    && grep -q '^x11: Passed: 3, Failed: 0' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_the_x11_set_fails_when_the_keypad_test_runs_no_tests() {
  sandbox p; result ok 0 0 0 >"$D/keys.out"
  out="$(run x11)"; rc=$?
  [ $rc -eq 1 ] && grep -q 'x11: `cargo test .*x11_keys.*` ran no tests' <<<"$out" \
    && grep -q '^x11: Passed: 5, Failed: 0' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_wayland_alone_builds_the_desks_binaries_then_runs_its_test() {
  sandbox m
  out="$(run wayland)"; rc=$?
  want="build --locked -p witty-server-app -p witty-keeper-app
test --locked -p witty-client-app --test wayland_raise -- --ignored"
  [ $rc -eq 0 ] && grep -q '^wayland: Passed: 2, Failed: 0' <<<"$out" && ! grep -q '^gpu:\|^dbus:\|^x11:' <<<"$out" \
    && [ "$(cat "$D/cargo.log")" = "$want" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_a_failed_build_fails_the_wayland_set() {
  sandbox n
  out="$(BUILD_RC=101 run wayland)"; rc=$?
  [ $rc -eq 1 ] && grep -q 'wayland: `cargo build .*` failed' <<<"$out" \
    && grep -q '^wayland: Passed: 2, Failed: 0' <<<"$out" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_systemd_alone_builds_the_helpers_then_runs_its_test() {
  sandbox q
  out="$(run systemd)"; rc=$?
  want="build --locked -p witty-keeper-app -p witty-tray-app
test --locked -p witty-server-app --test memory_kill -- --ignored --test-threads=1"
  [ $rc -eq 0 ] && grep -q '^systemd: Passed: 1, Failed: 0' <<<"$out" && ! grep -q '^gpu:\|^dbus:' <<<"$out" \
    && [ "$(cat "$D/cargo.log")" = "$want" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_missing_systemd_run_is_refused() {
  sandbox r
  out="$(PATH="$D/nodbus" bash "$HERE/scripts/check-ignored.sh" systemd 2>&1)"; rc=$?
  [ $rc -eq 2 ] && grep -q 'systemd-run' <<<"$out" && [ ! -e "$D/cargo.log" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_systemd_without_the_trays_bus_tools_is_refused() {
  local missing other wrong=""
  for missing in dbus-daemon busctl; do
    sandbox "s-$missing"
    for other in systemd-run dbus-daemon busctl; do
      [ "$other" = "$missing" ] || ln -s "$D/bin/$other" "$D/nodbus/$other"
    done
    out="$(PATH="$D/nodbus" bash "$HERE/scripts/check-ignored.sh" systemd 2>&1)"; rc=$?
    [ $rc -eq 2 ] && grep -q "$missing not found" <<<"$out" && [ ! -e "$D/cargo.log" ] \
      || wrong+=" $missing: rc=$rc out=$out"
  done
  [ -z "$wrong" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$wrong"
}
t_unknown_set_is_refused() {
  sandbox i; out="$(run gpu bogus)"; rc=$?
  [ $rc -eq 2 ] && grep -qi 'usage' <<<"$out" && [ ! -e "$D/cargo.log" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}

t_fonts_and_pty_run_the_system_fonts_and_print_the_trace() {
  sandbox fonts
  out="$(run fonts pty)"; rc=$?
  want="test --locked -p witty-render --lib -- --ignored atlas::fonts::tests:: flag::tests::
test --locked -p witty-pty --test pty -- --ignored --exact --nocapture large_paste_flood_progress_trace"
  [ $rc -eq 0 ] && [ "$(cat "$D/cargo.log")" = "$want" ] && grep -q '^fonts: Passed: 8, Failed: 0' <<<"$out" \
    && grep -q '^pty: Passed: 1, Failed: 0' <<<"$out" && grep -q 'paste trace' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}

t_latency_streams_the_capture_prompt_then_runs_the_timings_serially() {
  sandbox live
  # The stand-in waits for the reader to see NOW before it can finish. Keep both FIFO ends
  # open so the reader can still acknowledge a late prompt after the stand-in times out.
  mkfifo "$D/seen"
  exec {seen}<>"$D/seen"
  out="$(run latency | while IFS= read -r line; do
    echo "$line"
    if [[ $line = NOW:* ]]; then echo yes >&"$seen"; fi
  done)"; rc=$?
  exec {seen}>&-
  probe="test --release --locked -p witty-latency-probe --test live -- --ignored --exact --nocapture"
  want="build --release --locked --manifest-path spike/Cargo.toml --workspace --target-dir spike/target
$probe live_capture_delivers_frames
$probe live_uinput_device_creates_and_drops
$probe live_alacritty_is_plausible
$probe live_gate_spike_vs_alacritty"
  [ $rc -eq 0 ] && [ "$(cat "$D/cargo.log")" = "$want" ] \
    && [[ "$out" = *"screen sharing"*"NOW: scroll"*"Hands off"*"timing"*"latency: Passed: 4, Failed: 0"* ]] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_latency_does_not_open_the_desktop_after_a_failed_build() {
  sandbox build
  out="$(BUILD_RC=101 run latency)"; rc=$?
  [ $rc -eq 1 ] && grep -q 'latency: `cargo build .*` failed' <<<"$out" && ! grep -q '^test ' "$D/cargo.log" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_latency_does_not_type_after_a_missing_capture_test() {
  sandbox missing; result ok 0 0 0 >"$D/capture.out"
  out="$(run latency)"; rc=$?
  [ $rc -eq 1 ] && grep -q 'live_capture_delivers_frames.*ran no tests' <<<"$out" && ! grep -q 'alacritty' "$D/cargo.log" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}

for t in $(declare -F | awk '{print $3}' | grep '^t_'); do "$t"; done
echo "Passed: $PASS, Failed: $FAIL"
[ $FAIL -eq 0 ] || { printf '  %s\n' "${FAILED[@]}"; exit 1; }
