#!/usr/bin/env bash
# Tests for scripts/bench-headless.sh against a throwaway repo in a temp directory, with stub drainbench binaries.
# Run: bash scripts/tests/bench-headless.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
#
# Safety: the whole run starts inside the temp directory, and any path that is empty or outside it aborts the run.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
cd "$TMP" || exit 99
export GIT_CEILING_DIRECTORIES="$TMP"
PASS=0; FAIL=0; FAILED=()

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }
# Abort the whole run unless $1 is a non-empty path inside $TMP.
inside() { case "${1:-}" in "$TMP"/?*) ;; *) echo "ABORT: path '${1:-}' is empty or outside $TMP" >&2; exit 99 ;; esac; }

# A fresh repo $R holding a copy of scripts/ (without the tests), with one commit.
setup() {
  R="$TMP/$1/jetty"; inside "$R"; mkdir -p "$R"
  git -C "$R" init -q -b main
  git -C "$R" config user.email t@example.invalid; git -C "$R" config user.name Test
  cp -r "$HERE/scripts" "$R/"; rm -rf "$R/scripts/tests"
  git -C "$R" add scripts; git -C "$R" commit -q --no-verify -m one
}

# A fake BENCH_TOOLS ($SB: a data file, a vtebench placeholder) and two stub drainbench binaries ($TMP/$1/drain-a,
# drain-b) that log "<a|b> <their arguments>" to $ORDER (passed as ORDER_LOG), write the `.dat` a vtebench `--cmd` names,
# and print a drain time: DRAIN_MS_A or DRAIN_MS_B, default 10.0.
headless_stubs() {
  SB="$TMP/$1/bench-tools"; inside "$SB"; mkdir -p "$SB/vtebench/target/release" "$SB/vtebench/benchmarks"
  echo data > "$SB/spike-100mb.txt"; : > "$SB/vtebench/target/release/vtebench"
  ORDER="$TMP/$1/order.log"; : > "$ORDER"
  for x in a b; do
    cat > "$TMP/$1/drain-$x" <<STUB
#!/usr/bin/env bash
echo "$x \$*" >> "\$ORDER_LOG"
all="\$*"; d="\${all##*--dat }"; [ "\$d" != "\$all" ] && printf 'h\n10 11\n' > "\$d"
echo "drain median \${DRAIN_MS_${x^^}:-10.0} ms"
STUB
    chmod +x "$TMP/$1/drain-$x"
  done
}
# Runs the real bench-headless.sh in $R against headless_stubs $1; extra args are env assignments. Sets OUT_TXT and rc.
headless() {
  local d=$1; shift
  OUT_TXT="$(cd "$R" && env ORDER_LOG="$ORDER" BENCH_TOOLS="$SB" OUT="$TMP/$d/out" A="$TMP/$d/drain-a" B="$TMP/$d/drain-b" "$@" \
    bash scripts/bench-headless.sh 2>&1)"; rc=$?
}

# bench-headless.sh alternates the order per round (odd: A then B, even: B then A).
t_headless_alternates_order_per_round() {
  setup g; inside "$R"; headless_stubs g
  headless g CASES=cat ROUNDS=4
  order="$(awk '{print $1}' "$ORDER" | tr '\n' ' ')"
  [ $rc -eq 0 ] && [ "$order" = "a b b a a b b a " ] && grep -Eq '^cat +A= +10.0 ms .*B= +10.0 ms .*B/A= 1.00  no verdict \(ROUNDS < 5\)$' <<<"$OUT_TXT" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$order out=$OUT_TXT"
}

# The verdict is separated ranges of any size: a 2% gain whose ranges separate reads "faster", a loss "slower", equal
# samples "no measurable change", and fewer than 5 rounds give no verdict.
t_headless_verdict_is_separation_of_any_size() {
  setup hv; inside "$R"; headless_stubs hv
  headless hv CASES=cat ROUNDS=5 DRAIN_MS_A=10.0 DRAIN_MS_B=9.8; f_rc=$rc; f=$(grep '^cat ' <<<"$OUT_TXT")
  headless hv CASES=cat ROUNDS=5 DRAIN_MS_A=10.0 DRAIN_MS_B=10.2; s_rc=$rc; sl=$(grep '^cat ' <<<"$OUT_TXT")
  headless hv CASES=cat ROUNDS=5; n_rc=$rc; n=$(grep '^cat ' <<<"$OUT_TXT")
  headless hv CASES=cat ROUNDS=4 DRAIN_MS_A=10.0 DRAIN_MS_B=9.0; v_rc=$rc; v=$(grep '^cat ' <<<"$OUT_TXT")
  [ $f_rc -eq 0 ] && [[ "$f" == *"B/A= 0.98  faster" ]] && [ $s_rc -eq 0 ] && [[ "$sl" == *"B/A= 1.02  slower" ]] \
    && [ $n_rc -eq 0 ] && [[ "$n" == *"B/A= 1.00  no measurable change" ]] \
    && [ $v_rc -eq 0 ] && [[ "$v" == *"B/A= 0.90  no verdict (ROUNDS < 5)" ]] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "faster=$f slower=$sl none=$n rounds4=$v"
}

# SERVICES=1 passes --services to every drainbench run, cat and vtebench cases alike; SERVICES=0 or unset pass
# nothing; any other value is refused before a run.
t_headless_passes_services() {
  setup h; inside "$R"; headless_stubs h
  headless h CASES="cat scrolling" ROUNDS=2 SERVICES=1
  on_rc=$rc; on_runs="$(wc -l < "$ORDER")"; on_with="$(grep -c -e ' --services ' "$ORDER")"; on_out=$OUT_TXT
  : > "$ORDER"; headless h CASES="cat scrolling" ROUNDS=2 SERVICES=0
  off_rc=$rc; off_runs="$(wc -l < "$ORDER")"; off_with="$(grep -c -e '--services' "$ORDER")"
  : > "$ORDER"; headless h CASES="cat scrolling" ROUNDS=2
  unset_rc=$rc; unset_runs="$(wc -l < "$ORDER")"; unset_with="$(grep -c -e '--services' "$ORDER")"
  : > "$ORDER"; headless h CASES=cat ROUNDS=1 SERVICES=yes
  bad_rc=$rc; bad_runs="$(wc -l < "$ORDER")"
  [ $on_rc -eq 0 ] && [ "$on_runs" -eq 8 ] && [ "$on_with" -eq 8 ] && grep -q 'services=1' <<<"$on_out" \
    && [ $off_rc -eq 0 ] && [ "$off_runs" -eq 8 ] && [ "$off_with" -eq 0 ] \
    && [ $unset_rc -eq 0 ] && [ "$unset_runs" -eq 8 ] && [ "$unset_with" -eq 0 ] \
    && [ $bad_rc -ne 0 ] && [ "$bad_runs" -eq 0 ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "on=$on_rc/$on_runs/$on_with off=$off_rc/$off_runs/$off_with unset=$unset_rc/$unset_runs/$unset_with bad=$bad_rc/$bad_runs out=$on_out"
}

# PREVIEW=1 passes --preview to every drainbench run, cat and vtebench cases alike; PREVIEW=0 or unset pass
# nothing; any other value is refused before a run.
t_headless_passes_preview() {
  setup hp; inside "$R"; headless_stubs hp
  headless hp CASES="cat scrolling" ROUNDS=2 PREVIEW=1
  on_rc=$rc; on_runs="$(wc -l < "$ORDER")"; on_with="$(grep -c -e ' --preview ' "$ORDER")"; on_out=$OUT_TXT
  : > "$ORDER"; headless hp CASES="cat scrolling" ROUNDS=2 PREVIEW=0
  off_rc=$rc; off_runs="$(wc -l < "$ORDER")"; off_with="$(grep -c -e '--preview' "$ORDER")"
  : > "$ORDER"; headless hp CASES="cat scrolling" ROUNDS=2
  unset_rc=$rc; unset_runs="$(wc -l < "$ORDER")"; unset_with="$(grep -c -e '--preview' "$ORDER")"
  : > "$ORDER"; headless hp CASES=cat ROUNDS=1 PREVIEW=yes
  bad_rc=$rc; bad_runs="$(wc -l < "$ORDER")"
  [ $on_rc -eq 0 ] && [ "$on_runs" -eq 8 ] && [ "$on_with" -eq 8 ] && grep -q 'preview=1' <<<"$on_out" \
    && [ $off_rc -eq 0 ] && [ "$off_runs" -eq 8 ] && [ "$off_with" -eq 0 ] \
    && [ $unset_rc -eq 0 ] && [ "$unset_runs" -eq 8 ] && [ "$unset_with" -eq 0 ] \
    && [ $bad_rc -ne 0 ] && [ "$bad_runs" -eq 0 ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "on=$on_rc/$on_runs/$on_with off=$off_rc/$off_runs/$off_with unset=$unset_rc/$unset_runs/$unset_with bad=$bad_rc/$bad_runs out=$on_out"
}

for t in $(declare -F | awk '$3 ~ /^t_/ {print $3}'); do "$t"; done
echo "Passed: $PASS, Failed: $FAIL"
[ "$FAIL" -eq 0 ] || { echo "failed: ${FAILED[*]}"; exit 1; }
