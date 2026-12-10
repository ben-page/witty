#!/usr/bin/env bash
# Headless A/B: builds `jetty-drainbench` at BASE and at HEAD, then runs scripts/bench-headless.sh with A=base and
# B=head. For agents: no window, so it is safe to run unattended. The windowed gates are the owner's (release-gate.sh).
# Usage: scripts/bench-ab.sh [BASE]     (from a worktree root; BASE defaults to `git merge-base main HEAD`)
#   Prints `bench-ab: A=<base sha> B=<head sha>` first, then bench-headless.sh's table (B/A < 1.00 means B is faster).
#   Rounds alternate the order (A then B, then B then A). "Slower" means the B/A median is above 1.10 and B's min is
#   above A's max; "faster" means it is below 0.90 and B's max is below A's min; anything else is "no measurable
#   change". A verdict needs a noise floor first: run `scripts/bench-ab.sh HEAD` (A and B identical) with the same
#   BENCH, CASES and ROUNDS and record the load average; if that A/A run itself reads "slower" or "faster", the machine
#   is too noisy for a verdict. The script prints the table; the verdict is the plan author's to record.
# Bench mode: BENCH="<package>/<bench target>" [CASES="<id> ..."] [ROUNDS=5] scripts/bench-ab.sh [BASE]
#   judges one criterion bench target by the same interleaved A/B and the same rule. It builds the target at BASE and
#   at HEAD (`cargo bench --no-run`; the executable is read from cargo's JSON messages), lists its ids
#   (`--list --format terse`; CASES, default every id A lists, must name listed ids), and per round runs each id once
#   on each side, A then B in odd rounds and B then A in even ones (`--bench --noplot --exact <id>`, each run in its
#   own CRITERION_HOME, from its package directory). A sample is one run's median time per iteration of one id, read
#   from criterion's estimates.json (median.point_estimate). After the first line it prints the environment report,
#   `bench: <BENCH>; rounds=<n> ids: <ids>`, a progress line per run, then per id bench-headless.sh's result line in
#   microseconds: `<id> A=<median> µs (min .., max .., n=..)  B=.. (..)  B/A=<x.xx>` (3 decimals: ids run in ns-µs).
# Env:   ROUNDS=5 (default) CASES MAX_SECS OUT   passed through to bench-headless.sh (bench mode: ROUNDS and CASES)
#        BENCH              <package>/<bench target>: bench mode (unset or empty: the drain workloads)
#        BENCH_AB_BUILD     replace the build command (default: cargo build --release -p jetty-drainbench); runs
#                           in the source tree and must leave target/release/jetty-drainbench (base: under
#                           $CARGO_TARGET_DIR instead). In bench mode it replaces the target check and
#                           `cargo bench --no-run --message-format=json-render-diagnostics -p <package> --bench
#                           <target>`, runs with CARGO_TARGET_DIR set, and must print cargo's JSON messages on stdout,
#                           a compiler-artifact for the target with kind "bench" naming its executable among them
#        BENCH_AB_HEADLESS  replace scripts/bench-headless.sh
# Exit:  0 done · 2 dirty tree or BASE is not a commit · otherwise the failing build's or bench-headless.sh's exit code
#        Bench mode: 2 also for a BENCH not of the form <package>/<target>, a package that does not declare the bench
#        target or a build that leaves no executable for it (at A or B, naming it), or a CASES id the target does not
#        list · 1 a bench run that fails or leaves no estimate · otherwise the failing build's or listing's exit code
# The base is built in a temporary detached worktree (CARGO_TARGET_DIR=<root>/target/ab), removed on every exit path.
set -euo pipefail

ROOT="$(git rev-parse --show-toplevel)"
BUILD="${BENCH_AB_BUILD:-cargo build --release -p jetty-drainbench}"
HEADLESS="${BENCH_AB_HEADLESS:-bash \"$ROOT/scripts/bench-headless.sh\"}"
BENCH="${BENCH:-}"
if [ -n "$BENCH" ] && ! [[ "$BENCH" =~ ^[^/[:space:]]+/[^/[:space:]]+$ ]]; then
  echo "bench-ab: BENCH must be <package>/<bench target>, not '$BENCH'" >&2; exit 2
fi

[ -z "$(git -C "$ROOT" status --porcelain)" ] || { echo "bench-ab: uncommitted changes would be measured as HEAD" >&2; exit 2; }
BASE_REF="${1:-}"
[ -n "$BASE_REF" ] || BASE_REF="$(git -C "$ROOT" merge-base main HEAD)" || { echo "bench-ab: no merge-base with main" >&2; exit 2; }
BASE_SHA="$(git -C "$ROOT" rev-parse --verify -q "$BASE_REF^{commit}")" || { echo "bench-ab: '$BASE_REF' is not a commit" >&2; exit 2; }
HEAD_SHA="$(git -C "$ROOT" rev-parse HEAD)"
echo "bench-ab: A=$BASE_SHA B=$HEAD_SHA"

TMPD="$(mktemp -d)"; WT=""
cleanup() {
  if [ -n "$WT" ] && ! git -C "$ROOT" worktree remove --force "$WT" >/dev/null 2>&1; then
    git -C "$ROOT" worktree prune >/dev/null 2>&1 || true
  fi
  rm -rf "$TMPD"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

WT="$TMPD/base"
git -C "$ROOT" worktree add -q --detach "$WT" "$BASE_SHA"

# Bench mode (BENCH set): one criterion bench target, A and B interleaved per round.
PKG="${BENCH%%/*}" TGT="${BENCH#*/}"
# bench_build SIDE: build the bench target in the current directory; cargo's JSON messages go to stdout. A package
# that does not declare the target exits 2 (cargo's own error would exit 101 without saying which side lacks it).
bench_build() {
  if [ -n "${BENCH_AB_BUILD:-}" ]; then bash -c "$BENCH_AB_BUILD"; return; fi
  local meta rc=0
  meta="$(cargo metadata --no-deps --format-version 1)" || return
  python3 -I -c '
import json, sys
pkg, tgt = sys.argv[1:]
m = json.load(sys.stdin)
sys.exit(0 if any(t["name"] == tgt and "bench" in t["kind"]
                  for p in m["packages"] if p["name"] == pkg for t in p["targets"]) else 3)
' "$PKG" "$TGT" <<<"$meta" || rc=$?
  if [ "$rc" = 3 ]; then echo "bench-ab: $PKG declares no bench target '$TGT' at $1 (BENCH=$BENCH)" >&2; exit 2; fi
  [ "$rc" = 0 ] || return "$rc"
  cargo bench --no-run --message-format=json-render-diagnostics -p "$PKG" --bench "$TGT"
}
# bench_exe JSON SIDE TREE: from a build's JSON messages, print the target's executable and the directory cargo runs
# it from (its package's), one per line. None: exit 2, naming the target.
bench_exe() {
  python3 -I - "$1" "$TGT" "$3" <<'PY' || { echo "bench-ab: the build at $2 left no bench executable for $BENCH" >&2; exit 2; }
import json, os, sys
path, tgt, tree = sys.argv[1:]
found = None
for line in open(path):
    try:
        m = json.loads(line)
    except ValueError:
        continue
    if not isinstance(m, dict) or m.get("reason") != "compiler-artifact":
        continue
    t = m.get("target") or {}
    if t.get("name") == tgt and "bench" in (t.get("kind") or []) and m.get("executable"):
        mp = m.get("manifest_path")
        found = (m["executable"], os.path.dirname(mp) if mp else tree)
if found is None or not os.access(found[0], os.X_OK):
    sys.exit(1)
print(found[0]); print(found[1])
PY
}
# list_ids EXE DIR SIDE: the ids the executable lists (criterion's terse list: `<id>: benchmark`).
list_ids() {
  local out rc=0
  out="$(cd "$2" && env -u CARGO_CRITERION_PORT "$1" --list --format terse)" || rc=$?
  [ "$rc" = 0 ] || { echo "bench-ab: listing the ids of $BENCH at $3 failed" >&2; exit "$rc"; }
  sed -n 's/: benchmark$//p' <<<"$out"
}
# run_bench TAG EXE DIR ID ROUND INDEX: one run of one id in its own CRITERION_HOME; appends [tag, id, median ns] to
# $SAMPLES from criterion's estimates.json. A failed run or a missing estimate prints the run's log and exits 1.
run_bench() {
  local tag=$1 exe=$2 dir=$3 id=$4 home="$TMPD/runs/$1-$5-$6"
  mkdir -p "$home"
  (cd "$dir" && env -u CARGO_CRITERION_PORT CRITERION_HOME="$home" "$exe" --bench --noplot --exact "$id") >"$home.log" 2>&1 \
    || { cat "$home.log" >&2; echo "bench-ab: the ${tag^^} run of '$id' failed (round $5)" >&2; exit 1; }
  python3 -I - "$home" "$id" "$tag" >>"$SAMPLES" <<'PY' || { cat "$home.log" >&2; echo "bench-ab: the ${tag^^} run of '$id' left no estimate (round $5)" >&2; exit 1; }
import json, os, sys
home, id_, tag = sys.argv[1:]
vals = []
for d, _, files in os.walk(home):
    if os.path.basename(d) == "new" and "benchmark.json" in files and "estimates.json" in files:
        with open(os.path.join(d, "benchmark.json")) as f:
            if json.load(f).get("full_id") != id_:
                continue
        with open(os.path.join(d, "estimates.json")) as f:
            vals.append(float(json.load(f)["median"]["point_estimate"]))
if len(vals) != 1:
    sys.exit(f"{len(vals)} estimates for {id_} in {home}")
print(json.dumps([tag, id_, vals[0]]))
PY
}
bench_mode() {
  local art a_exe a_dir b_exe b_dir a_ids b_ids id i round
  mkdir -p "$ROOT/target/ab"
  (cd "$WT" && export CARGO_TARGET_DIR="$ROOT/target/ab" && bench_build A) >"$TMPD/a.json"
  art="$(bench_exe "$TMPD/a.json" A "$WT")"
  a_dir="${art#*$'\n'}"; a_exe="$ROOT/target/ab/base-bench"
  cp "${art%%$'\n'*}" "$a_exe"
  (cd "$ROOT" && export CARGO_TARGET_DIR="$ROOT/target" && bench_build B) >"$TMPD/b.json"
  art="$(bench_exe "$TMPD/b.json" B "$ROOT")"
  b_exe="${art%%$'\n'*}"; b_dir="${art#*$'\n'}"
  a_ids="$(list_ids "$a_exe" "$a_dir" A)"; b_ids="$(list_ids "$b_exe" "$b_dir" B)"
  if [ -n "${CASES:-}" ]; then read -r -a IDS <<<"$CASES"; else mapfile -t IDS <<<"$a_ids"; fi
  [ -n "${IDS[*]}" ] || { echo "bench-ab: $BENCH lists no ids at A" >&2; exit 2; }
  for id in "${IDS[@]}"; do
    grep -qxF -e "$id" <<<"$a_ids" || { echo "bench-ab: $BENCH lists no id '$id' at A" >&2; exit 2; }
    grep -qxF -e "$id" <<<"$b_ids" || { echo "bench-ab: $BENCH lists no id '$id' at B" >&2; exit 2; }
  done
  ROUNDS="${ROUNDS:-5}"; SAMPLES="$TMPD/samples"; : >"$SAMPLES"
  echo "== environment"
  (BENCH_HEADLESS=1 BENCH_NO_OUT=1 && source "$ROOT/scripts/bench-common.sh" && env_report)
  echo "bench: $BENCH; rounds=$ROUNDS ids: ${IDS[*]}"
  for round in $(seq 1 "$ROUNDS"); do
    for i in "${!IDS[@]}"; do
      id="${IDS[$i]}"
      echo "round $round: $id"
      if [ $((round % 2)) = 1 ]; then
        run_bench a "$a_exe" "$a_dir" "$id" "$round" "$i"; run_bench b "$b_exe" "$b_dir" "$id" "$round" "$i"
      else
        run_bench b "$b_exe" "$b_dir" "$id" "$round" "$i"; run_bench a "$a_exe" "$a_dir" "$id" "$round" "$i"
      fi
    done
  done
  python3 -I - "$SAMPLES" "${IDS[@]}" <<'PY'
import json, statistics as st, sys
path, ids = sys.argv[1], sys.argv[2:]
s = {}
for line in open(path):
    tag, id_, ns = json.loads(line)
    s.setdefault((tag, id_), []).append(ns / 1000)
print("\n== results (median µs; B/A < 1.00 means B is faster)")
for c in ids:
    m = {t: st.median(s[(t, c)]) for t in ("a", "b")}
    def col(t):
        v = s[(t, c)]
        return f"{t.upper()}={m[t]:9.3f} µs (min {min(v):.3f}, max {max(v):.3f}, n={len(v)})"
    print(f"{c:30} {col('a')}  {col('b')}  B/A={m['b'] / m['a']:5.2f}")
PY
}
if [ -n "$BENCH" ]; then bench_mode; exit; fi

mkdir -p "$ROOT/target/ab"
(cd "$WT" && CARGO_TARGET_DIR="$ROOT/target/ab" bash -c "$BUILD") >&2
cp "$ROOT/target/ab/release/jetty-drainbench" "$ROOT/target/ab/base-drainbench"
(cd "$ROOT" && CARGO_TARGET_DIR="$ROOT/target" bash -c "$BUILD") >&2

A="$ROOT/target/ab/base-drainbench" B="$ROOT/target/release/jetty-drainbench" ROUNDS="${ROUNDS:-5}" bash -c "$HEADLESS"
