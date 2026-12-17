#!/usr/bin/env bash
# Headless server-path workloads: `witty-drainbench` (an in-process server and a non-GUI client, no
# window) runs `cat` of the 100 MB file and each vtebench case, A and B interleaved per round: odd rounds run A then B,
# even rounds B then A (when B is set), so a warm-cache or clock effect does not always favour the same side.
# Prints per case the median, min, max and sample count for A (and B, B/A, < 1.00 meaning B is faster, and the verdict:
# `faster` when B's max is below A's min, `slower` when B's min is above A's max, `no measurable change` otherwise, and
# `no verdict (ROUNDS < 5)` with fewer rounds; scripts/bench-ab.sh's header states the rule and bench mode applies it too).
# `cat` is drainbench's own `drain` time; vtebench cases are the median of the `.dat` samples.
# Usage: A=<drainbench> [B=<drainbench>] scripts/bench-headless.sh
#   env: ROUNDS=5 MAX_SECS=3 CASES="cat scrolling ..." (default: cat and every vtebench case) OUT=dir
#        SERVICES=1 passes --services to every drainbench run (the server's context host, agent host and shell
#        integration, as witty-server composes them); 0 or unset: drainbench's lean default. A drainbench built before
#        drain mode took --services (#243) rejects it, so SERVICES=1 needs a base at or after that change. A drain
#        verdict runs lean: on one binary SERVICES=1 read no different from lean on any case (#243), so only a verdict
#        that lands near 1.10 on `cat` is rerun with SERVICES=1.
#        PREVIEW=1 passes --preview to every drainbench run (a second client previews the drained terminal for the
#        whole run, as an open Overview does); 0 or unset: no preview. A drainbench built before drain mode took
#        --preview (#250) rejects it, so PREVIEW=1 needs a base at or after that change.
set -euo pipefail
export BENCH_HEADLESS=1
source "$(dirname "${BASH_SOURCE[0]}")/bench-common.sh"

A="${A:?set A=<path to a witty-drainbench binary>}"
B="${B:-}"
ROUNDS="${ROUNDS:-5}"
MAX_SECS="${MAX_SECS:-3}"
SERVICES="${SERVICES:-0}"
case "$SERVICES" in
  1) SERVICES_ARGS=(--services) ;;
  0) SERVICES_ARGS=() ;;
  *) echo "SERVICES must be 0 or 1, not '$SERVICES'" >&2; exit 2 ;;
esac
PREVIEW="${PREVIEW:-0}"
case "$PREVIEW" in
  1) PREVIEW_ARGS=(--preview) ;;
  0) PREVIEW_ARGS=() ;;
  *) echo "PREVIEW must be 0 or 1, not '$PREVIEW'" >&2; exit 2 ;;
esac
require_tools "$VTE_BIN" "$DATA"
require "$A" ${B:+"$B"}
if [ -n "${CASES:-}" ]; then
  read -r -a CASE_LIST <<<"$CASES"
else
  CASE_LIST=(cat)
  while IFS= read -r c; do CASE_LIST+=("$c"); done < <(ls "$VTE_BENCHMARKS")
fi
rm -f "$OUT"/hl-*.dat "$OUT"/hl-*.log
echo "== environment"; env_report
echo "grid: ${COLS}x${ROWS}; rounds=$ROUNDS max-secs=$MAX_SECS services=$SERVICES preview=$PREVIEW cases: ${CASE_LIST[*]}"

# run_one TAG BIN CASE ROUND: one drainbench run; a failing run prints its log and stops.
run_one() {
  local tag=$1 bin=$2 case=$3 round=$4 log="$OUT/hl-$1-$3-$4.log"
  if [ "$case" = cat ]; then
    "$bin" --runs 1 --grid "${COLS}x${ROWS}" "${SERVICES_ARGS[@]}" "${PREVIEW_ARGS[@]}" "$DATA" >"$log" 2>&1 || { cat "$log" >&2; exit 1; }
    grep -q '^drain median' "$log" || { echo "no drain time in $log" >&2; exit 1; }
  else
    "$bin" --runs 1 --grid "${COLS}x${ROWS}" "${SERVICES_ARGS[@]}" "${PREVIEW_ARGS[@]}" --cmd \
      "$VTE_BIN --max-secs $MAX_SECS -b $VTE_BENCHMARKS/$case --dat $OUT/hl-$tag-$case-$round.dat" \
      >"$log" 2>&1 || { cat "$log" >&2; exit 1; }
    [ -s "$OUT/hl-$tag-$case-$round.dat" ] || { echo "missing result $OUT/hl-$tag-$case-$round.dat" >&2; exit 1; }
  fi
}

for round in $(seq 1 "$ROUNDS"); do
  for c in "${CASE_LIST[@]}"; do
    echo "round $round: $c"
    if [ -z "$B" ]; then
      run_one a "$A" "$c" "$round"
    elif [ $((round % 2)) = 1 ]; then
      run_one a "$A" "$c" "$round"; run_one b "$B" "$c" "$round"
    else
      run_one b "$B" "$c" "$round"; run_one a "$A" "$c" "$round"
    fi
  done
done

python3 -I - "$OUT" "$ROUNDS" "${CASE_LIST[@]}" <<'PY'
import re, statistics as st, sys, glob
out, rounds, cases = sys.argv[1], int(sys.argv[2]), sys.argv[3:]
def samples(tag, case):
    if case == "cat":
        return [float(m.group(1)) for f in glob.glob(f"{out}/hl-{tag}-cat-*.log")
                for m in re.finditer(r"^drain median ([0-9.]+) ms", open(f).read(), re.M)]
    vals = []
    for f in glob.glob(f"{out}/hl-{tag}-{case}-*.dat"):
        for line in open(f).read().split("\n")[1:]:
            vals += [float(v) for v in line.split() if v not in ("_", "")]
    return vals
tags = [t for t in ("a", "b") if samples(t, cases[0])]
def verdict(a, b):
    # The A/B rule (scripts/bench-ab.sh's header; bench mode there applies the same): separated ranges, any size.
    if rounds < 5:
        return "no verdict (ROUNDS < 5)"
    if max(b) < min(a):
        return "faster"
    if min(b) > max(a):
        return "slower"
    return "no measurable change"
print("\n== results (median ms; B/A < 1.00 means B is faster)")
for c in cases:
    s = {t: samples(t, c) for t in tags}
    m = {t: st.median(v) for t, v in s.items()}
    def col(t):
        return f"{t.upper()}={m[t]:9.1f} ms (min {min(s[t]):.1f}, max {max(s[t]):.1f}, n={len(s[t])})"
    line = f"{c:30} {col('a')}"
    if "b" in m:
        line += f"  {col('b')}  B/A={m['b'] / m['a']:5.2f}  {verdict(s['a'], s['b'])}"
    print(line)
PY
