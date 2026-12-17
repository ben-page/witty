#!/usr/bin/env bash
# Tests for scripts/rename-to-witty.sh, run as a copy inside a throwaway git repo.
# Run: bash scripts/tests/rename-to-witty.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`)
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0; FAILED=()

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }
# Points D at a fresh git repo with the script copied in (and committed), cwd inside it. Identity comes from env.
repo() {
  D="$TMP/$1"; mkdir -p "$D/scripts"; cd "$D" || exit 1
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
  export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
  git init -q -b main .
  cp "$HERE/scripts/rename-to-witty.sh" scripts/ 2>/dev/null || printf 'exit 99\n' >scripts/rename-to-witty.sh
}
put() { mkdir -p "$(dirname "$1")"; printf '%s\n' "$2" >"$1"; }
commit() { git add -- "$@" && git commit -q -m init; }
run() { bash scripts/rename-to-witty.sh 2>&1; }

t_renames_nested_paths() {
  repo a; put crates/jetty-core/src/jetty.rs 'fn x() {}'; put assets/icons/hicolor/16x16/apps/jetty.png 'png'
  put "dir with space/jetty one.txt" 'x'
  commit crates assets "dir with space" scripts; out="$(run)"; rc=$?
  st="$(git status --porcelain)"
  [ $rc -eq 0 ] && [ -f crates/witty-core/src/witty.rs ] && [ -f assets/icons/hicolor/16x16/apps/witty.png ] \
    && [ -f "dir with space/witty one.txt" ] && [ ! -e crates/jetty-core ] \
    && grep -q '^R' <<<"$st" && ! grep -q '^ *D' <<<"$st" && ! grep -q '^??' <<<"$st" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out st=$st"
}
t_replaces_every_case_as_substring() {
  repo b; put f.txt "jetty_core JettyMode JETTY_LOG jetty-server Jetty's github.com/ben-page/jetty"
  commit f.txt scripts; out="$(run)"; rc=$?
  [ $rc -eq 0 ] && [ "$(cat f.txt)" = "witty_core WittyMode WITTY_LOG witty-server Witty's github.com/ben-page/witty" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out got=$(cat f.txt)"
}
t_reference_follows_renamed_path() {
  repo c; put docs/a.md 'see [x](jetty-vt/x.md)'; put docs/jetty-vt/x.md 'x'
  commit docs scripts; out="$(run)"; rc=$?
  [ $rc -eq 0 ] && [ "$(cat docs/a.md)" = 'see [x](witty-vt/x.md)' ] && [ -f docs/witty-vt/x.md ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_excluded_files_keep_their_text() {
  repo d; put docs/adr/0010-project-name-jetty.md 'Jetty jetty'; put docs/superpowers/plans/2026-12-16-site.md 'Jetty'
  put docs/superpowers/specs/2026-12-15-preview-1-design.md 'Jetty'; put other.md 'Jetty'
  commit docs other.md scripts; out="$(run)"; rc=$?
  [ $rc -eq 0 ] && [ "$(cat docs/adr/0010-project-name-witty.md)" = 'Jetty jetty' ] && [ ! -e docs/adr/0010-project-name-jetty.md ] \
    && [ "$(cat docs/superpowers/plans/2026-12-16-site.md)" = 'Jetty' ] \
    && [ "$(cat docs/superpowers/specs/2026-12-15-preview-1-design.md)" = 'Jetty' ] && [ "$(cat other.md)" = 'Witty' ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_binary_file_untouched() {
  repo e; printf 'jetty\0' >bin.dat; commit bin.dat scripts; out="$(run)"; rc=$?
  [ $rc -eq 0 ] && [ "$(od -An -c bin.dat | tr -d ' ')" = 'jetty\0' ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_second_run_changes_nothing() {
  repo f; put crates/jetty-core/a.rs 'Jetty'; commit crates scripts; run >/dev/null
  git add -- crates && git commit -q -m renamed -a; out="$(run)"; rc=$?
  [ $rc -eq 0 ] && [ "$out" = 'renamed: 0 paths, 0 files' ] && [ -z "$(git status --porcelain)" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out st=$(git status --porcelain)"
}
t_refuses_dirty_tree() {
  repo g; put f.txt 'jetty'; put jetty.txt 'x'; commit f.txt jetty.txt scripts; echo 'more jetty' >>f.txt
  out="$(run)"; rc=$?
  [ $rc -eq 1 ] && [ -f jetty.txt ] && [ "$(cat f.txt)" = "$(printf 'jetty\nmore jetty')" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}
t_untracked_files_untouched() {
  repo h; put f.txt 'jetty'; commit f.txt scripts; put notes-jetty.txt 'jetty'; out="$(run)"; rc=$?
  [ $rc -eq 0 ] && [ "$(cat notes-jetty.txt)" = 'jetty' ] && [ "$(cat f.txt)" = 'witty' ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc out=$out"
}

for t in $(declare -F | awk '{print $3}' | grep '^t_'); do "$t"; done
cd "$HERE" || true
echo "Passed: $PASS, Failed: $FAIL"
[ $FAIL -eq 0 ] || { printf '  %s\n' "${FAILED[@]}"; exit 1; }
