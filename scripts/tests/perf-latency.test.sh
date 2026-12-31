#!/usr/bin/env bash
# Tests for scripts/perf-latency.sh: what it passes the probe. It runs in a throwaway repo with a stub `cargo` first on
# PATH and a stub target/release/latency-probe that logs its arguments, so nothing builds, no window opens and no
# screencast dialog can appear.
# Run: bash scripts/tests/perf-latency.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
# `ok` and `bad` always succeed (SC2015), and the stub expands its own variables (SC2016).
# shellcheck disable=SC2015,SC2016
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
cd "$TMP" || exit 99
PASS=0; FAIL=0; FAILED=()

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }

# The throwaway repo: the real scripts, an empty pinned `alacritty`, a stub cargo and a stub probe.
REPO="$TMP/repo"; TOOLS="$TMP/tools"; BIN="$TMP/bin"
mkdir -p "$REPO/target/release" "$TOOLS/tools/bin" "$BIN" "$TMP/tmp"
git -C "$REPO" init -q -b main
cp -R "$HERE/scripts" "$REPO/"; rm -rf "$REPO/scripts/tests"
: >"$TOOLS/tools/bin/alacritty"
printf '#!/bin/sh\n:\n' >"$BIN/cargo"
printf '#!/bin/sh\nfor a in "$@"; do printf "%%s\\n" "$a"; done >>"$PROBE_ARGS"\n' >"$REPO/target/release/latency-probe"
chmod +x "$BIN/cargo" "$REPO/target/release/latency-probe"

# Runs perf-latency.sh with `$@` as extra environment, the probe's arguments one per line in $PROBE_ARGS.
PROBE_ARGS="$TMP/probe.args"
perf_latency() {
  : >"$PROBE_ARGS"
  ( cd "$REPO" && env -i PATH="$BIN:/usr/bin:/bin" HOME="$TMP" TMPDIR="$TMP/tmp" BENCH_TOOLS="$TOOLS" \
      GIT_CEILING_DIRECTORIES="$TMP" PROBE_ARGS="$PROBE_ARGS" "$@" \
      timeout 60 bash scripts/perf-latency.sh >"$TMP/out" 2>"$TMP/err" </dev/null ); rc=$? # 60 s: a liveness bound
}

t_refresh_hz_is_passed_only_when_set() {
  local msg="" args
  perf_latency LATENCY_TARGET='cmd:foot -e cat' REFRESH_HZ=120
  args="$(cat "$PROBE_ARGS")"
  { [ $rc -eq 0 ] && grep -qxF -- '--refresh-hz' <<<"$args" && grep -qxF 120 <<<"$args"; } \
    || msg+=" [set: rc=$rc args=$(tr '\n' ' ' <<<"$args") err=$(head -c 300 "$TMP/err")]"
  perf_latency LATENCY_TARGET='cmd:foot -e cat'
  args="$(cat "$PROBE_ARGS")"
  { [ $rc -eq 0 ] && [ -n "$args" ] && ! grep -qF -- '--refresh-hz' <<<"$args"; } \
    || msg+=" [unset: rc=$rc args=$(tr '\n' ' ' <<<"$args") err=$(head -c 300 "$TMP/err")]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# The probe gets the whole `cmd:` spec as one argument, spaces and all, between `alacritty` and `--gate`.
t_a_command_target_reaches_the_probe_as_one_word() {
  perf_latency LATENCY_TARGET='cmd:foot -e cat'
  local line
  line="$(sed -n 2p "$PROBE_ARGS")"
  { [ $rc -eq 0 ] && [ "$(sed -n 1p "$PROBE_ARGS")" = compare ] && [ "$line" = alacritty ] \
    && [ "$(sed -n 3p "$PROBE_ARGS")" = 'cmd:foot -e cat' ] && [ "$(sed -n 4p "$PROBE_ARGS")" = --gate ]; } \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc args=$(tr '\n' '|' <"$PROBE_ARGS") err=$(head -c 300 "$TMP/err")"
}

for t in $(declare -F | awk '$3 ~ /^t_/ {print $3}'); do "$t"; done
echo "Passed: $PASS, Failed: $FAIL"
[ "$FAIL" -eq 0 ] || { echo "failed: ${FAILED[*]}"; exit 1; }
