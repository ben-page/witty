#!/usr/bin/env bash
# Runs every *.test.sh in this directory (or in <dir>) and prints each suite's counts, then `Passed: N, Failed: M`.
# Usage: bash scripts/tests/run-all.sh [dir]
# Every suite starts at once, in the background, with stdin from /dev/null and its output in its own file; the results
# print in name order once all have ended. A suite counts only through its last line of the exact form
# `Passed: N, Failed: M`. The run fails when a suite exits non-zero, prints no such line, or the run executes zero tests.
# A failing suite's output is printed in full.
# Each suite runs under `timeout -k 10 $WITTY_SUITE_TIMEOUT` (a positive integer of seconds, default 300; read here and
# never passed to a suite). A suite that exceeds it prints `<name>: timed out after <limit>s` and counts as one failure.
# INT, TERM or HUP stops every running suite (TERM to its `timeout`, which passes it to the suite's process group) and
# exits 130.
# Suites run at the same time, so a suite shares no state with another: no fixed path, port or the live socket; each
# works in a temp dir of its own. A process a suite leaves behind is ended with its process group once it is reaped.
set -uo pipefail
limit="${WITTY_SUITE_TIMEOUT-300}"
[[ "$limit" =~ ^[1-9][0-9]*$ ]] || { echo "run-all: WITTY_SUITE_TIMEOUT must be a positive integer of seconds, got '$limit'" >&2; exit 2; }
dir="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}"

# Each suite starts from an allow list, so no GIT_* variable (a hook's GIT_DIR) and no knob (WITTY_GATE,
# RELEASE_GATE_BUILD, CASES, ALLOW_NOISY, ...) reaches it, including knobs added later. A suite that needs more adds
# the name here.
allowed=(PATH HOME TMPDIR USER LOGNAME TERM LANG LANGUAGE)
scrubbed=()
for name in "${allowed[@]}" $(compgen -e | grep -E '^LC_' || true); do
  [ -n "${!name+x}" ] && scrubbed+=("$name=${!name}")
done

shopt -s nullglob
suites=("$dir"/*.test.sh)
[ ${#suites[@]} -gt 0 ] || { echo "run-all: no suites in $dir"; exit 1; }

tmp="$(mktemp -d)" || { echo "run-all: mktemp failed" >&2; exit 1; }
trap 'rm -rf "$tmp"' EXIT
# pids holds only suites not yet reaped (a reaped pid can be reused), so it is sparse once the waits begin.
pids=(); starting=1
# A trapped signal interrupts `wait` below; this runs instead of the rest of the script.
stop_suites() {
  trap '' INT TERM HUP
  local pid last=()
  # While starting, `$!` too: a signal can land between a suite's `&` and the line that records its pid.
  [ "$starting" -eq 1 ] && [ -n "${!:-}" ] && last=("$!")
  for pid in "${pids[@]}" "${last[@]}"; do kill -TERM "$pid" 2>/dev/null; done
  for pid in "${pids[@]}" "${last[@]}"; do wait "$pid" 2>/dev/null; done
  exit 130
}
trap stop_suites INT TERM HUP

# A simple command, so `$!` is the `timeout` itself (env execs it), never a subshell that a TERM would orphan.
for i in "${!suites[@]}"; do
  env -i "${scrubbed[@]}" timeout -k 10 "$limit" bash "${suites[$i]}" >"$tmp/$i.out" 2>&1 </dev/null &
  pids[i]=$!
done
starting=0
rcs=()
for i in "${!suites[@]}"; do
  wait "${pids[$i]}"; rcs[i]=$?
  # The pid is `timeout`'s, which leads the suite's process group (setpgid); the group outlives it while a process the
  # suite left behind is in it.
  kill -TERM -- -"${pids[$i]}" 2>/dev/null
  unset 'pids[i]'
done

total_pass=0; total_fail=0; broken=0
for i in "${!suites[@]}"; do
  name="$(basename "${suites[$i]}")"; out="$(<"$tmp/$i.out")"; rc="${rcs[$i]}"
  if [ "$rc" -eq 124 ] || [ "$rc" -eq 137 ]; then
    echo "$name: timed out after ${limit}s"; printf '%s\n' "$out" | sed 's/^/    /'; broken=1
    total_fail=$((total_fail + 1)); continue
  fi
  line="$(grep -E '^Passed: [0-9]+, Failed: [0-9]+$' <<<"$out" | tail -n 1)"
  if [ -z "$line" ]; then
    echo "$name: no total line (exit $rc)"; printf '%s\n' "$out" | sed 's/^/    /'; broken=1
    total_fail=$((total_fail + 1)); continue
  fi
  p="${line#Passed: }"; p="${p%%,*}"; f="${line##*Failed: }"
  echo "$name: $line"
  [ "$p" -gt 0 ] || { echo "$name: zero tests ran"; broken=1; [ "$f" -gt 0 ] || f=1; }
  if [ "$rc" -ne 0 ]; then
    echo "$name: exit $rc"; printf '%s\n' "$out" | sed 's/^/    /'; broken=1
    [ "$f" -eq 0 ] && f=1
  fi
  total_pass=$((total_pass + p)); total_fail=$((total_fail + f))
done

echo "Passed: $total_pass, Failed: $total_fail"
[ "$broken" -eq 0 ] && [ "$total_fail" -eq 0 ]
