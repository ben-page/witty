#!/usr/bin/env bash
# Tests for scripts/check.sh, run as a copy in a throwaway tree with a stub run-all.sh and a stand-in `cargo` that
# logs one line per call. Run: bash scripts/tests/check.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`)
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0; FAILED=()
SYS_PATH="/usr/local/bin:/usr/bin:/bin"

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }
# Points D at a throwaway tree holding copies of check.sh and install.sh, a stub scripts/tests/run-all.sh (the real
# one would recurse into this suite), two library crate directories (crates/witty-a, crates/witty-b) and a stand-in
# cargo in $D/bin. $D/cargo.log has one line per cargo call. A stub scripts/protocol-notices.py logs there too and exits
# with $NOTICES_RC (default 0).
# CARGO_FAILS=<word> makes the stand-in cargo fail on a call whose arguments contain <word>. CARGO_TREE_OUT=<text> is
# what a `cargo tree` call prints (nothing by default).
sandbox() {
  D="$TMP/$1"; mkdir -p "$D/bin" "$D/tree/scripts/tests" "$D/tree/crates/witty-a" "$D/tree/crates/witty-b"
  cp "$HERE/scripts/check.sh" "$HERE/scripts/install.sh" "$D/tree/scripts/"
  printf '#!/bin/sh\necho "run-all" >>"%s/cargo.log"\n' "$D" >"$D/tree/scripts/tests/run-all.sh"
  printf 'import os, sys\nprint("protocol-notices", file=open("%s/cargo.log", "a"))\nsys.exit(int(os.environ.get("NOTICES_RC", 0)))\n' "$D" \
    >"$D/tree/scripts/protocol-notices.py"
  cat >"$D/bin/cargo" <<STUB
#!/bin/sh
echo "\$*" >>"$D/cargo.log"
case "\$*" in *"\${CARGO_FAILS:-#none#}"*) exit 101 ;; esac
case "\$1" in tree) printf '%s\n' "\${CARGO_TREE_OUT:-}" ;; doc) echo "\$RUSTDOCFLAGS" >"$D/docflags" ;; esac
exit 0
STUB
  chmod +x "$D/bin/cargo"
}
run() { PATH="$D/bin:$SYS_PATH" bash "$D/tree/scripts/check.sh" 2>&1; }

t_every_cargo_call_is_locked() {
  sandbox a; out="$(run)"; rc=$?
  cargo_calls="$(grep -v -e '^run-all$' -e '^protocol-notices$' -e '^fmt' "$D/cargo.log")"
  unlocked="$(grep -v -e '--locked' <<<"$cargo_calls")"
  [ $rc -eq 0 ] && [ -n "$cargo_calls" ] && [ -z "$unlocked" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc unlocked=$unlocked out=$out"
}
t_a_stale_protocol_notice_fails_the_gate() {
  sandbox q; out="$(run)"; rc=$?
  local stale=0; NOTICES_RC=1 run >/dev/null || stale=$?
  [ $rc -eq 0 ] && [ $stale -eq 1 ] && [ "$(grep -c '^protocol-notices$' "$D/cargo.log")" = 2 ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc stale=$stale log=$(cat "$D/cargo.log") out=$out"
}
t_each_app_is_checked_alone() {
  sandbox b; out="$(run)"; rc=$?
  host="$(grep -v -e '--target' "$D/cargo.log")"
  per_app="$(grep -c -e '^clippy .*-p witty-' <<<"$host")"
  multi="$(grep -c -e '^clippy .*-p .* -p ' <<<"$host")"
  one_each=1
  for pkg in witty-client-app witty-server-app witty-tray-app witty-keeper-app; do
    [ "$(grep -c -e "^clippy --locked -p $pkg -- -D warnings$" "$D/cargo.log")" -eq 1 ] || one_each=0
  done
  [ $rc -eq 0 ] && [ "$per_app" -eq 4 ] && [ "$multi" -eq 0 ] && [ $one_each -eq 1 ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc per_app=$per_app multi=$multi log=$(cat "$D/cargo.log") out=$out"
}
t_another_app_is_checked_without_editing_check_sh() {
  sandbox c
  sed -i 's|^  echo "keeper witty-keeper-app"$|&\n  echo "extra witty-extra-app"|' "$D/tree/scripts/install.sh"
  out="$(run)"; rc=$?
  [ $rc -eq 0 ] && grep -q -e '^clippy --locked -p witty-extra-app -- -D warnings$' "$D/cargo.log" \
    && cmp -s "$HERE/scripts/check.sh" "$D/tree/scripts/check.sh" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_a_failing_step_stops_the_gate() {
  sandbox d; out="$(CARGO_FAILS="-p witty-server-app" run)"; rc=$?
  [ $rc -ne 0 ] && grep -q -e '-p witty-server-app' "$D/cargo.log" \
    && ! grep -q -e '-p witty-tray-app' "$D/cargo.log" && ! grep -q -e '^test' "$D/cargo.log" \
    && ! grep -q -e 'deny' "$D/cargo.log" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_a_failing_first_step_runs_nothing_after() {
  sandbox e; out="$(CARGO_FAILS=fmt run)"; rc=$?
  [ $rc -ne 0 ] && [ "$(wc -l <"$D/cargo.log")" -eq 1 ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_an_app_that_links_a_pty_library_fails() {
  sandbox f; out="$(CARGO_TREE_OUT=$'witty-client-app v0.1.0\n└── portable-pty v0.9.0' run)"; rc=$?
  [ $rc -ne 0 ] && grep -q -e '^tree --locked -p witty-client-app' "$D/cargo.log" && ! grep -q -e '^test' "$D/cargo.log" \
    && ! grep -q -e 'deny' "$D/cargo.log" && grep -q 'portable-pty' <<<"$out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_the_tray_app_may_not_link_a_pty_library_either() {
  sandbox g; out="$(CARGO_TREE_OUT=portable-pty run)"; rc=$?
  [ $rc -ne 0 ] && grep -q -e '^tree --locked -p witty-tray-app' "$D/cargo.log" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_the_keeper_app_may_not_link_a_pty_library_either() {
  sandbox k; out="$(CARGO_TREE_OUT=portable-pty run)"; rc=$?
  [ $rc -ne 0 ] && grep -q -e '^tree --locked -p witty-keeper-app' "$D/cargo.log" \
    && ! grep -q -e '^tree --locked -p witty-server-app' "$D/cargo.log" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_apps_whose_tree_names_other_crates_pass() {
  sandbox h; out="$(CARGO_TREE_OUT=$'witty-client-app v0.1.0\n└── rustix v1.0.0' run)"; rc=$?
  [ $rc -eq 0 ] && grep -q -e '^tree --locked -p witty-client-app' "$D/cargo.log" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}

t_a_windows_build_break_fails_the_gate() {
  sandbox i; out="$(CARGO_FAILS=windows-gnu run)"; rc=$?
  line="$(grep -e '^clippy --locked --target x86_64-pc-windows-gnu ' "$D/cargo.log")"
  [ $rc -ne 0 ] && grep -q -e '-p witty-platform ' <<<"$line" && grep -q -e '-p witty-dbus' <<<"$line" \
    && grep -q -e '--features witty-platform/window-session -- -D warnings$' <<<"$line" \
    && ! grep -q -e 'apple-darwin' "$D/cargo.log" \
    && ! grep -q -e '^test' "$D/cargo.log" && ! grep -q -e 'deny' "$D/cargo.log" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_a_macos_build_break_fails_the_gate() {
  sandbox j; out="$(CARGO_FAILS=apple-darwin run)"; rc=$?
  line="$(grep -e '^clippy --locked --target aarch64-apple-darwin ' "$D/cargo.log")"
  every=1
  for pkg in witty-platform witty-core witty-protocol witty-vt witty-term witty-dbus witty-latency-probe witty-config witty-persist \
    witty-preview witty-render witty-tray; do
    grep -q -e "-p $pkg " <<<"$line" || every=0
  done
  [ $rc -ne 0 ] && [ $every -eq 1 ] \
    && grep -q -e '--features witty-platform/window-session -- -D warnings$' <<<"$line" \
    && ! grep -q -e '^test' "$D/cargo.log" && ! grep -q -e 'deny' "$D/cargo.log" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_the_docs_build_with_warnings_denied_before_the_tests() {
  sandbox l; out="$(run)"; rc=$?
  line="$(grep -e '^doc .*--workspace' "$D/cargo.log")"
  [ $rc -eq 0 ] && [ "$(wc -l <<<"$line")" -eq 1 ] && grep -q -e '--locked' <<<"$line" \
    && grep -q -e '--workspace' <<<"$line" && grep -q -e '--no-deps' <<<"$line" \
    && ! grep -q -e '--document-private-items' <<<"$line" && [ "$(cat "$D/docflags")" = "-D warnings" ] \
    && [ "$(grep -n -e '^doc .*--workspace' "$D/cargo.log" | cut -d: -f1)" -lt "$(grep -n -e '^test' "$D/cargo.log" | cut -d: -f1)" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_each_library_crate_is_documented_alone() {
  sandbox o; out="$(run)"; rc=$?
  ws="$(grep -n -e '^doc --locked --workspace' "$D/cargo.log" | cut -d: -f1)"
  a="$(grep -n -x -e 'doc --locked -p witty-a --no-deps' "$D/cargo.log" | cut -d: -f1)"
  b="$(grep -n -x -e 'doc --locked -p witty-b --no-deps' "$D/cargo.log" | cut -d: -f1)"
  t="$(grep -n -e '^test' "$D/cargo.log" | cut -d: -f1)"
  [ $rc -eq 0 ] && [ -n "$a" ] && [ -n "$b" ] && [ "$ws" -lt "$a" ] && [ "$b" -lt "$t" ] \
    && [ "$(cat "$D/docflags")" = "-D warnings" ] \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_a_crate_alone_doc_error_fails_the_gate() {
  sandbox p; out="$(CARGO_FAILS="-p witty-a --no-deps" run)"; rc=$?
  [ $rc -ne 0 ] && grep -q -e '^doc --locked -p witty-a' "$D/cargo.log" && ! grep -q -e '^test' "$D/cargo.log" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}
t_a_doc_error_fails_the_gate() {
  sandbox m; out="$(CARGO_FAILS=doc run)"; rc=$?
  [ $rc -ne 0 ] && grep -q -e '^doc ' "$D/cargo.log" && ! grep -q -e '^test' "$D/cargo.log" \
    && ! grep -q -e 'deny' "$D/cargo.log" && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc log=$(cat "$D/cargo.log") out=$out"
}

t_the_gate_runs_every_step_in_order() {
  sandbox n; out="$(run)"; rc=$?
  {
    echo "fmt --check"
    echo "run-all"
    echo "clippy --locked --workspace --all-targets -- -D warnings"
    # shellcheck disable=SC1091
    ( source "$D/tree/scripts/install.sh"
      while read -r _ pkg; do echo "clippy --locked -p $pkg -- -D warnings"; done < <(apps)
      while read -r name pkg; do [ "$name" = server ] || echo "tree --locked -p $pkg -e normal"; done < <(apps) )
    echo "clippy --locked --target x86_64-pc-windows-gnu -p witty-platform -p witty-core -p witty-protocol -p witty-vt -p witty-term -p witty-dbus -p witty-latency-probe --features witty-platform/window-session -- -D warnings"
    echo "clippy --locked --target aarch64-apple-darwin -p witty-platform -p witty-core -p witty-protocol -p witty-vt -p witty-term -p witty-dbus -p witty-latency-probe -p witty-config -p witty-persist -p witty-preview -p witty-render -p witty-tray --features witty-platform/window-session -- -D warnings"
    echo "doc --locked --workspace --no-deps"
    echo "doc --locked -p witty-a --no-deps"
    echo "doc --locked -p witty-b --no-deps"
    echo "test --locked --workspace"
    echo "deny --locked check"
    echo "protocol-notices"
  } >"$D/expected.log"
  [ $rc -eq 0 ] && diff "$D/expected.log" "$D/cargo.log" >"$D/diff.out" \
    && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "rc=$rc diff=$(cat "$D/diff.out" 2>/dev/null) out=$out"
}

for t in $(declare -F | awk '{print $3}' | grep '^t_'); do "$t"; done
echo "Passed: $PASS, Failed: $FAIL"
[ $FAIL -eq 0 ] || { printf '  %s\n' "${FAILED[@]}"; exit 1; }
