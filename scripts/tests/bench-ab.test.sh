#!/usr/bin/env bash
# Tests for scripts/bench-ab.sh against throwaway repos in a temp directory, with stub build and headless commands.
# Run: bash scripts/tests/bench-ab.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
#
# Safety: bench-ab.sh finds "its" repository from the current directory, so every call runs inside a throwaway repo,
# the whole run starts inside the temp directory, and any path that is empty or outside it aborts the run before a
# git command can touch another repository.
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

# Stubs live outside the repos. The build leaves a "binary" that prints the commit it was built from; it logs each
# run to $BUILD_LOG as "build <CARGO_TARGET_DIR> <commit> <compiler-visible path>" (the directory it runs in, after
# any --remap-path-prefix in RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS) and exits 7 for the base build (the commit
# $STUB_BASE) when FAIL_BASE=1. With BREAK_SRC=1 the base build deletes the build worktree's .git file.
STUBS="$TMP/stubs"; mkdir -p "$STUBS"
cat > "$STUBS/visible-path.sh" <<'STUB'
vis="$PWD"; flags="${CARGO_ENCODED_RUSTFLAGS:-}"; flags="${flags//$'\x1f'/ } ${RUSTFLAGS:-}"
for f in $flags; do
  case "$f" in --remap-path-prefix=*=*)
    m="${f#--remap-path-prefix=}"; from="${m%=*}"; to="${m##*=}"
    case "$vis" in "$from" | "$from"/*) vis="$to${vis#"$from"}" ;; esac ;;
  esac
done
echo "build ${CARGO_TARGET_DIR:-default} $(git rev-parse HEAD) $vis" >> "$BUILD_LOG"
STUB
# With LINGER=<file>, a stub leaves a child running past its own exit (as a compiler cache's server does), its stdio
# closed and its pid appended to <file>.
cat > "$STUBS/linger.sh" <<'STUB'
[ -n "${LINGER:-}" ] && { sleep 60 </dev/null >/dev/null 2>&1 & echo $! >> "$LINGER"; }
STUB
cat > "$STUBS/build.sh" <<'STUB'
#!/usr/bin/env bash
source "$(dirname "$0")/visible-path.sh"
source "$(dirname "$0")/linger.sh"
[ "${FAIL_BASE:-0}" = 1 ] && [ "$(git rev-parse HEAD)" = "$STUB_BASE" ] && exit 7
[ "${BREAK_SRC:-0}" = 1 ] && [ "$(git rev-parse HEAD)" = "$STUB_BASE" ] && rm -f .git
out="${CARGO_TARGET_DIR:-target}/release"; mkdir -p "$out"
printf '#!/usr/bin/env bash\necho %s\n' "$(git rev-parse HEAD)" > "$out/jetty-drainbench"
chmod +x "$out/jetty-drainbench"
STUB
cat > "$STUBS/headless.sh" <<'STUB'
#!/usr/bin/env bash
source "$(dirname "$0")/linger.sh"
{ echo "A=$A"; echo "B=$B"; echo "ROUNDS=$ROUNDS"; echo "A-prints=$("$A")"; echo "B-prints=$("$B")"; } > "$HEADLESS_LOG"
STUB

# A fresh repo: two commits on main (M1, M2), a branch plan/x with one commit checked out in a worktree W.
setup() {
  R="$TMP/$1/jetty"; inside "$R"; mkdir -p "$R"
  git -C "$R" init -q -b main
  git -C "$R" config user.email t@example.invalid; git -C "$R" config user.name Test
  cp -r "$HERE/scripts" "$R/"; rm -rf "$R/scripts/tests"
  echo 'target/' > "$R/.gitignore"
  git -C "$R" add .gitignore scripts; git -C "$R" commit -q --no-verify -m one; M1="$(git -C "$R" rev-parse HEAD)"
  echo two > "$R/README.md"; git -C "$R" add README.md; git -C "$R" commit -q --no-verify -m two
  M2="$(git -C "$R" rev-parse HEAD)"
  W="$TMP/$1/jetty-x"; inside "$W"; git -C "$R" worktree add -q -b plan/x "$W" main
  echo x > "$W/x.txt"; git -C "$W" add x.txt; git -C "$W" commit -q --no-verify -m x
  HEAD_SHA="$(git -C "$W" rev-parse HEAD)"
  BUILD_LOG="$TMP/$1/build.log"; HEADLESS_LOG="$TMP/$1/headless.log"; : > "$BUILD_LOG"; STUB_BASE="$M2"
  export BUILD_LOG HEADLESS_LOG STUB_BASE
}
# Run bench-ab in W with the stubs; extra args are passed to it. Sets OUT_TXT and rc.
ab() {
  inside "$W"
  OUT_TXT="$(cd "$W" && BENCH_AB_BUILD="bash $STUBS/build.sh" BENCH_AB_HEADLESS="bash $STUBS/headless.sh" \
    bash scripts/bench-ab.sh "$@" 2>/dev/null)"; rc=$?
}
wtlist() { git -C "$R" worktree list --porcelain; }

t_ab_builds_base_and_head() {
  setup a; ab
  [ $rc -eq 0 ] && [ "$(head -1 <<<"$OUT_TXT")" = "bench-ab: A=$M2 B=$HEAD_SHA" ] \
    && grep -qx "A-prints=$M2" "$HEADLESS_LOG" && grep -qx "B-prints=$HEAD_SHA" "$HEADLESS_LOG" \
    && grep -qx "ROUNDS=5" "$HEADLESS_LOG" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT log=$(cat "$HEADLESS_LOG" 2>&1)"
}
t_ab_takes_an_explicit_base() {
  setup b; ab "$M1"
  [ $rc -eq 0 ] && grep -qx "A-prints=$M1" "$HEADLESS_LOG" && grep -qx "B-prints=$HEAD_SHA" "$HEADLESS_LOG" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT log=$(cat "$HEADLESS_LOG" 2>&1)"
}
t_ab_cleans_up_after_success() {
  setup c; before="$(wtlist)"; ab; after="$(wtlist)"
  [ $rc -eq 0 ] && [ "$before" = "$after" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc before=$before after=$after"
}
t_ab_cleans_up_after_failed_build() {
  setup d; before="$(wtlist)"; FAIL_BASE=1 ab; after="$(wtlist)"
  [ $rc -eq 7 ] && [ "$before" = "$after" ] && [ ! -e "$HEADLESS_LOG" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc before=$before after=$after"
}
t_ab_refuses_dirty_tree() {
  setup e; echo junk > "$W/untracked.txt"; ab
  [ $rc -eq 2 ] && [ ! -s "$BUILD_LOG" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc builds=$(cat "$BUILD_LOG")"
}
t_ab_refuses_unknown_base() {
  setup f; ab nosuchref
  [ $rc -eq 2 ] && [ ! -s "$BUILD_LOG" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc builds=$(cat "$BUILD_LOG")"
}
# The compiler sees one source path for both sides (an absolute path is baked into the executables, so two paths
# would give an A/A two code layouts), and that path is not the caller's worktree.
t_ab_builds_both_sides_from_one_path() {
  setup p; ab
  a="$(awk -v s="$M2" '$3 == s {print $4}' "$BUILD_LOG")"; b="$(awk -v s="$HEAD_SHA" '$3 == s {print $4}' "$BUILD_LOG")"
  [ $rc -eq 0 ] && [ "$(wc -l < "$BUILD_LOG")" -eq 2 ] && [ -n "$a" ] && [ "$a" = "$b" ] && [ "$b" != "$W" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc builds=$(cat "$BUILD_LOG")"
}
# A build worktree left by a killed run is replaced, and gone afterwards with the run's own.
t_ab_replaces_a_stale_build_worktree() {
  setup s; before="$(wtlist)"; mkdir -p "$W/target/ab"; git -C "$R" worktree add -q --detach "$W/target/ab/src" "$M1"
  ab; after="$(wtlist)"
  [ $rc -eq 0 ] && [ "$before" = "$after" ] && grep -qx "B-prints=$HEAD_SHA" "$HEADLESS_LOG" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc before=$before after=$after"
}
# A build worktree still registered after its directory was deleted (`rm -rf target`) is pruned, not fatal.
t_ab_survives_a_deleted_build_worktree() {
  setup sd; before="$(wtlist)"; mkdir -p "$W/target/ab"; git -C "$R" worktree add -q --detach "$W/target/ab/src" "$M1"
  rm -rf "$W/target/ab/src"; ab; after="$(wtlist)"
  [ $rc -eq 0 ] && [ "$before" = "$after" ] && grep -qx "B-prints=$HEAD_SHA" "$HEADLESS_LOG" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc before=$before after=$after"
}
# Another session's worktree whose directory is missing while a run cleans up keeps its registration: the run
# forgets only its own build worktree (no repository-wide `git worktree prune`).
t_ab_keeps_another_missing_worktree_registered() {
  setup om; other="$TMP/om/jetty-other"; inside "$other"; git -C "$R" worktree add -q --detach "$other" "$M1"
  rm -rf "$other"; before="$(wtlist)"; ab; after="$(wtlist)"
  [ $rc -eq 0 ] && grep -qx "worktree $other" <<<"$after" && [ "$before" = "$after" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc before=$before after=$after"
}
# The same when the run's own build worktree is also left registered but missing (`rm -rf target`): the run forgets
# that one and keeps the other.
t_ab_keeps_another_missing_worktree_beside_its_own() {
  setup om2; other="$TMP/om2/jetty-other"; inside "$other"; git -C "$R" worktree add -q --detach "$other" "$M1"
  rm -rf "$other"; before="$(wtlist)"
  mkdir -p "$W/target/ab"; git -C "$R" worktree add -q --detach "$W/target/ab/src" "$M1"; rm -rf "$W/target/ab/src"
  ab; after="$(wtlist)"
  [ $rc -eq 0 ] && grep -qx "worktree $other" <<<"$after" && [ "$before" = "$after" ] \
    && grep -qx "B-prints=$HEAD_SHA" "$HEADLESS_LOG" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc before=$before after=$after"
}
# A build worktree that is no longer a worktree (its .git gone) exits 2 before a git command can reach the caller's
# worktree above it: the caller's branch and ignored files are untouched.
t_ab_never_runs_git_outside_the_build_worktree() {
  setup br; mkdir -p "$W/target"; echo keep > "$W/target/keep"
  BREAK_SRC=1 ab
  [ $rc -eq 2 ] && [ -f "$W/target/keep" ] && [ "$(git -C "$W" symbolic-ref -q --short HEAD)" = plan/x ] \
    && [ "$(git -C "$W" rev-parse HEAD)" = "$HEAD_SHA" ] && [ "$(wc -l < "$BUILD_LOG")" -eq 1 ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc keep=$(ls "$W/target" 2>&1) head=$(git -C "$W" status -sb | head -1)"
}
# A second run in the same worktree while one holds its lock exits 2 before any build.
t_ab_refuses_a_concurrent_run() {
  setup l; mkdir -p "$W/target/ab"; exec 8>"$W/target/ab/lock"; flock 8; ab; exec 8>&-
  [ $rc -eq 2 ] && [ ! -s "$BUILD_LOG" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc builds=$(cat "$BUILD_LOG")"
}
# A child a build or the measurement leaves running does not keep the lock: once the run exits, the next one in this
# worktree may start while the children linger.
t_ab_releases_the_lock_past_lingering_children() {
  setup lk; pids="$TMP/lk/pids"; : > "$pids"; LINGER="$pids" ab; first=$rc
  alive=0; while read -r p; do kill -0 "$p" 2>/dev/null && alive=$((alive+1)); done < "$pids"
  free=1; flock -n "$W/target/ab/lock" true || free=0
  ab; second=$rc
  while read -r p; do kill "$p" 2>/dev/null; done < "$pids"
  [ $first -eq 0 ] && [ "$alive" -eq 3 ] && [ $free = 1 ] && [ $second -eq 0 ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "first=$first alive=$alive free=$free second=$second"
}
# An A/A run says its two executables are identical; an A/B run with different executables says they differ and
# still measures.
t_ab_reports_identical_executables() {
  setup q; ab HEAD; aa_rc=$rc; aa_out=$OUT_TXT; ab; ab_rc=$rc
  [ $aa_rc -eq 0 ] && grep -qx 'bench-ab: A and B executables are identical' <<<"$aa_out" \
    && [ $ab_rc -eq 0 ] && grep -qx 'bench-ab: A and B executables differ' <<<"$OUT_TXT" \
    && grep -qx "B-prints=$HEAD_SHA" "$HEADLESS_LOG" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "aa=$aa_rc ab=$ab_rc aa_out=$aa_out out=$OUT_TXT"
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

# Bench mode (BENCH=<package>/<target>). The stub build prints cargo's `--message-format=json` stream naming a stub
# bench executable for target `t` (beside a library artifact and another bench, which must be ignored); with
# NO_BENCH_BASE=1 the base build (the commit $STUB_BASE) succeeds but leaves none, and with NO_BENCH_HEAD=1 any other
# build does. Builds log to $BUILD_LOG as the drain stub's do. The stub executable
# lists `grp/one` and `grp/two`; a run logs "<built-from sha> <id> <CRITERION_HOME> <args>" to $BENCH_LOG and writes
# criterion's benchmark.json and estimates.json, whose median is 1000 ns on the base side and 2000 ns (HEAD_NS) on the
# head side, plus 10 ns for each earlier run of that side and id.
cat > "$STUBS/bench-build.sh" <<'STUB'
#!/usr/bin/env bash
source "$(dirname "$0")/visible-path.sh"
source "$(dirname "$0")/linger.sh"
if [ "$(git rev-parse HEAD)" = "$STUB_BASE" ]; then base=1000; side=BASE; else base="${HEAD_NS:-2000}"; side=HEAD; fi
echo '{"reason":"compiler-artifact","target":{"kind":["lib"],"name":"pkg"},"executable":null}'
nobench="NO_BENCH_$side"
[ "${!nobench:-0}" = 1 ] && { echo '{"reason":"build-finished","success":true}'; exit 0; }
out="${CARGO_TARGET_DIR:-target}/release/deps"; mkdir -p "$out"
cat > "$out/t-0123" <<EXE
#!/usr/bin/env bash
source "$(dirname "$0")/linger.sh"
if [ "\$1" = --list ]; then printf 'grp/one: benchmark\ngrp/two: benchmark\n'; exit 0; fi
id="\${@: -1}"; n=\$(grep -c "^$(git rev-parse HEAD) \$id " "\$BENCH_LOG")
echo "$(git rev-parse HEAD) \$id \$CRITERION_HOME \$*" >> "\$BENCH_LOG"
d="\$CRITERION_HOME/\${id//\//_}/new"; mkdir -p "\$d"
printf '{"full_id":"%s"}' "\$id" > "\$d/benchmark.json"
printf '{"median":{"point_estimate":%s.0}}' "\$(($base + 10 * n))" > "\$d/estimates.json"
EXE
chmod +x "$out/t-0123"
echo '{"reason":"compiler-artifact","target":{"kind":["bench"],"name":"other"},"executable":"/nonexistent/other"}'
printf '{"reason":"compiler-artifact","manifest_path":"%s/Cargo.toml","target":{"kind":["bench"],"name":"t"},"executable":"%s"}\n' \
  "$PWD" "$(cd "$out" && pwd)/t-0123"
echo '{"reason":"build-finished","success":true}'
STUB
# Run bench-ab in bench mode in W with the stub build; extra args are env assignments, AB_BASE its BASE argument. Sets
# OUT_TXT, ERR_TXT and rc.
abench() {
  inside "$W"; BENCH_LOG="$TMP/bench.log"; : > "$BENCH_LOG"; export BENCH_LOG
  OUT_TXT="$(cd "$W" && env BENCH_AB_BUILD="bash $STUBS/bench-build.sh" BENCH=pkg/t "$@" \
    bash scripts/bench-ab.sh ${AB_BASE:+"$AB_BASE"} 2>"$TMP/bench.err")"; rc=$?; ERR_TXT="$(cat "$TMP/bench.err")"
}
# The bench log as "<a|b>:<id>" per run (a: built from M2, b: built from HEAD_SHA).
bench_order() { awk -v a="$M2" -v b="$HEAD_SHA" '{ print ($1 == a ? "a" : $1 == b ? "b" : "?") ":" $2 }' "$BENCH_LOG" | tr '\n' ' '; }

# Rounds alternate the order per round, each id in turn; each run gets its own criterion directory and runs one id
# exactly, in criterion's benchmark mode.
t_ab_bench_mode_alternates_the_sides() {
  setup bm1; abench CASES="grp/one grp/two" ROUNDS=2
  order="$(bench_order)"; homes="$(awk '{print $3}' "$BENCH_LOG" | sort -u | wc -l)"
  args="$(awk '{ $1 = $2 = $3 = ""; print }' "$BENCH_LOG" | sort -u | tr '\n' '|')"
  [ $rc -eq 0 ] && [ "$order" = "a:grp/one b:grp/one a:grp/two b:grp/two b:grp/one a:grp/one b:grp/two a:grp/two " ] \
    && [ "$homes" -eq 8 ] && [ "$args" = "   --bench --noplot --exact grp/one|   --bench --noplot --exact grp/two|" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc order=$order homes=$homes args=$args err=$ERR_TXT"
}
# Adversarial: the base build succeeds but leaves no bench executable. Exit 2 naming the target, before the head build
# or any run, and the temporary worktree is gone.
t_ab_bench_mode_refuses_a_bench_missing_at_base() {
  setup bm2; before="$(wtlist)"; abench NO_BENCH_BASE=1; after="$(wtlist)"
  [ $rc -eq 2 ] && grep -q 'pkg/t' <<<"$ERR_TXT" && [ "$(wc -l < "$BUILD_LOG")" -eq 1 ] && [ ! -s "$BENCH_LOG" ] \
    && [ "$before" = "$after" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT builds=$(cat "$BUILD_LOG") runs=$(cat "$BENCH_LOG")"
}
# The same at the head build: exit 2 naming the target, before any run, and the temporary worktree is gone.
t_ab_bench_mode_refuses_a_bench_missing_at_head() {
  setup bm5; before="$(wtlist)"; abench NO_BENCH_HEAD=1; after="$(wtlist)"
  [ $rc -eq 2 ] && grep -q 'at B .*pkg/t\|pkg/t.* at B\|B left no bench executable for pkg/t' <<<"$ERR_TXT" \
    && [ "$(wc -l < "$BUILD_LOG")" -eq 2 ] && [ ! -s "$BENCH_LOG" ] && [ "$before" = "$after" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc err=$ERR_TXT builds=$(cat "$BUILD_LOG") runs=$(cat "$BENCH_LOG")"
}
# Bench mode builds both sides from one compiler-visible path too, and an A/A run says its executables are identical.
t_ab_bench_mode_builds_both_sides_from_one_path() {
  setup bm6; abench CASES=grp/one ROUNDS=1
  a="$(awk -v s="$M2" '$3 == s {print $4}' "$BUILD_LOG")"; b="$(awk -v s="$HEAD_SHA" '$3 == s {print $4}' "$BUILD_LOG")"
  ab_ok=0; [ $rc -eq 0 ] && [ -n "$a" ] && [ "$a" = "$b" ] && [ "$b" != "$W" ] && ab_ok=1
  ab_builds="$(cat "$BUILD_LOG")"; : > "$BUILD_LOG"
  AB_BASE=HEAD abench CASES=grp/one ROUNDS=1
  [ $ab_ok = 1 ] && [ $rc -eq 0 ] && grep -qx 'bench-ab: A and B executables are identical' <<<"$OUT_TXT" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc builds=$ab_builds out=$OUT_TXT err=$ERR_TXT"
}
# The first line, the environment report, a line naming the bench, then bench-headless.sh's result line per id (every
# listed id when CASES is unset), in µs with 3 decimals.
t_ab_bench_mode_prints_the_drain_line_format() {
  setup bm3; abench ROUNDS=2
  one="$(printf '%-30s A=%9s µs (min %s, max %s, n=2)  B=%9s µs (min %s, max %s, n=2)  B/A=%5s' \
    grp/one 1.005 1.000 1.010 2.005 2.000 2.010 2.00)  no verdict (ROUNDS < 5)"
  two="${one/grp\/one/grp/two}"
  [ $rc -eq 0 ] && [ "$(head -1 <<<"$OUT_TXT")" = "bench-ab: A=$M2 B=$HEAD_SHA" ] \
    && grep -q '^governor: ' <<<"$OUT_TXT" && grep -q '^load average: ' <<<"$OUT_TXT" \
    && grep -qx 'bench: pkg/t; rounds=2 ids: grp/one grp/two' <<<"$OUT_TXT" \
    && grep -qx '== results (median µs; B/A < 1.00 means B is faster)' <<<"$OUT_TXT" \
    && [ "$(tail -2 <<<"$OUT_TXT")" = "$one"$'\n'"$two" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$OUT_TXT err=$ERR_TXT"
}
# Bench mode applies the same verdict: with 5 rounds, a 5% gain whose ranges separate (950-990 ns against 1000-1040)
# reads "faster", overlapping ranges (980-1020) "no measurable change", and a loss "slower".
t_ab_bench_mode_prints_the_verdict() {
  setup bm8; abench CASES=grp/one ROUNDS=5 HEAD_NS=950; f_rc=$rc; f=$(tail -1 <<<"$OUT_TXT")
  abench CASES=grp/one ROUNDS=5 HEAD_NS=980; n_rc=$rc; n=$(tail -1 <<<"$OUT_TXT")
  abench CASES=grp/one ROUNDS=5; s_rc=$rc; sl=$(tail -1 <<<"$OUT_TXT")
  [ $f_rc -eq 0 ] && [[ "$f" == *"B/A= 0.95  faster" ]] && [ $n_rc -eq 0 ] && [[ "$n" == *"B/A= 0.98  no measurable change" ]] \
    && [ $s_rc -eq 0 ] && [[ "$sl" == *"B/A= 1.98  slower" ]] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "faster=$f none=$n slower=$sl err=$ERR_TXT"
}
# In bench mode too, children the builds, the listings and the runs leave running do not keep the lock.
t_ab_bench_mode_releases_the_lock_past_lingering_children() {
  setup bm7; pids="$TMP/bm7/pids"; : > "$pids"; LINGER="$pids" abench CASES=grp/one ROUNDS=1; first=$rc
  alive=0; while read -r p; do kill -0 "$p" 2>/dev/null && alive=$((alive+1)); done < "$pids"
  free=1; flock -n "$W/target/ab/lock" true || free=0
  while read -r p; do kill "$p" 2>/dev/null; done < "$pids"
  [ $first -eq 0 ] && [ "$alive" -eq 6 ] && [ $free = 1 ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "first=$first alive=$alive free=$free err=$ERR_TXT"
}
# A malformed BENCH and a CASES id the target does not list exit 2: the first before any build, the second before
# any run.
t_ab_bench_mode_refuses_a_bad_bench_or_case() {
  setup bm4; abench BENCH=pkg; bad_rc=$rc; bad_builds="$(wc -l < "$BUILD_LOG")"
  abench BENCH=pkg/t/x; deep_rc=$rc
  abench CASES="grp/one grp/nope"; case_rc=$rc; case_err=$ERR_TXT
  [ $bad_rc -eq 2 ] && [ "$bad_builds" -eq 0 ] && [ $deep_rc -eq 2 ] \
    && [ $case_rc -eq 2 ] && grep -q 'grp/nope' <<<"$case_err" && [ ! -s "$BENCH_LOG" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "bad=$bad_rc/$bad_builds deep=$deep_rc case=$case_rc err=$case_err"
}

for t in $(declare -F | awk '$3 ~ /^t_/ {print $3}'); do "$t"; done
echo "Passed: $PASS, Failed: $FAIL"
[ "$FAIL" -eq 0 ] || { echo "failed: ${FAILED[*]}"; exit 1; }
