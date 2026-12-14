#!/usr/bin/env bash
# Tests for scripts/inhibitor.sh: the screen-lock inhibitor start_inhibitor picks when none is given, and `none`. Each
# case sources the library in a subshell whose PATH is a folder of its own: links to the real tools the library runs,
# plus the stub inhibitors the case puts there. No real inhibitor runs.
# Run: bash scripts/tests/inhibitor.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0; FAILED=()
# The tools the library and the stubs run; nothing else is on a case's PATH.
TOOLS=(bash setsid mktemp sleep touch sh rm kill)

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }

# sandbox NAME: the case's folder T, with $T/bin holding a link to each of TOOLS (the suite aborts if one is missing).
sandbox() {
  T="$TMP/$1"; mkdir -p "$T/bin"; local t p
  for t in "${TOOLS[@]}"; do
    p="$(type -P "$t")" || { echo "ABORT: $t is not on PATH" >&2; exit 99; }
    ln -s "$p" "$T/bin/$t"
  done
}
# stub NAME: an inhibitor at $T/bin/NAME that writes its arguments, one per line, to $T/NAME.args, skips its options
# (the words that start with --) and execs the command after them, as kde-inhibit and systemd-inhibit do.
stub() {
  cat > "$T/bin/$1" <<STUB
#!/usr/bin/env bash
printf '%s\n' "\$@" > "$T/$1.args"
while [[ "\$1" == --* ]]; do shift; done
exec "\$@"
STUB
  chmod +x "$T/bin/$1"
}
# start CMD: in a subshell with PATH=$T/bin, sources the library, runs
# `start_inhibitor release-gate "release gate running" CMD` (its stderr in $T/err), notes the inhibitor, runs
# stop_inhibitor and notes whether the inhibitor's process group is gone. Sets src (start_inhibitor's exit status),
# pid (INHIBIT_PID, or `none`), held (`yes` when that pid was running and its command had marked the lock held),
# dir (INHIBIT_DIR, or `none`) and after (`gone`, or `running` when the pid or its group outlived stop_inhibitor).
# It then kills the inhibitor's group, so a case leaks nothing.
start() {
  local cmd="$1"
  (
    PATH="$T/bin"
    source "$HERE/scripts/inhibitor.sh"
    start_inhibitor release-gate "release gate running" "$cmd" 2>"$T/err"; s=$?
    p="$INHIBIT_PID"; [ -z "$p" ] || echo "$p" > "$T/pid"
    h=no; [ -n "$p" ] && kill -0 "$p" 2>/dev/null && [ -e "$INHIBIT_DIR/held" ] && h=yes
    d="${INHIBIT_DIR:-none}"
    stop_inhibitor
    a=gone; [ -z "$p" ] || { ! kill -0 "$p" 2>/dev/null && ! kill -0 -- "-$p" 2>/dev/null; } || a=running
    echo "$s ${p:-none} $h $d $a" > "$T/state"
  )
  src=""; pid=""; held=""; dir=""; after=""
  read -r src pid held dir after < "$T/state"
  [ ! -s "$T/pid" ] || kill -KILL -- "-$(cat "$T/pid")" 2>/dev/null
}

# With no kde-inhibit, systemd-inhibit holds the lock, named for the caller and the reason, until stop_inhibitor.
t_systemd_inhibit_is_the_fallback() {
  sandbox sd; stub systemd-inhibit; start ""
  [ "$src" = 0 ] && [ "$pid" != none ] && [ "$held" = yes ] && [ "$after" = gone ] && [ ! -s "$T/err" ] \
    && [ "$(head -4 "$T/systemd-inhibit.args")" = $'--what=idle:sleep\n--who=release-gate\n--why=release gate running\nsh' ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "src=$src pid=$pid held=$held after=$after args=$(cat "$T/systemd-inhibit.args" 2>&1) err=$(cat "$T/err")"
}
# With neither tool, it warns, naming both, and returns 0 with no inhibitor.
t_no_inhibitor_warns_and_returns() {
  sandbox no; start ""
  [ "$src" = 0 ] && [ "$pid" = none ] && [ "$dir" = none ] \
    && grep -q '^release-gate: .*kde-inhibit' "$T/err" && grep -q '^release-gate: .*systemd-inhibit' "$T/err" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "src=$src pid=$pid dir=$dir err=$(cat "$T/err")"
}
# `none` starts nothing, though both tools are there, and says nothing.
t_none_starts_nothing() {
  sandbox nn; stub kde-inhibit; stub systemd-inhibit; start none
  [ "$src" = 0 ] && [ "$pid" = none ] && [ "$dir" = none ] && [ ! -s "$T/err" ] \
    && [ ! -e "$T/kde-inhibit.args" ] && [ ! -e "$T/systemd-inhibit.args" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "src=$src pid=$pid dir=$dir err=$(cat "$T/err") args=$(ls "$T"/*.args 2>&1)"
}

for t in $(declare -F | awk '$3 ~ /^t_/ {print $3}'); do "$t"; done
echo "Passed: $PASS, Failed: $FAIL"
[ "$FAIL" -eq 0 ] || { echo "failed: ${FAILED[*]}"; exit 1; }
