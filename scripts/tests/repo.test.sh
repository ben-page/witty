#!/usr/bin/env bash
# Checks over the scripts' own source (not throwaway repos): patterns that must not appear under scripts/.
# Run: bash scripts/tests/repo.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
cd "$TMP" || exit 99
PASS=0; FAIL=0; FAILED=()

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }

# early_exit_readers FILE: prints `FILE:LINE: text` for every pipe into a reader that can exit before its writer is done
# (`grep -q`, bundled flags such as `-qvE` included, or `head`) in a file that turns pipefail on. A pipeline continued
# over lines (trailing `|` or `\`, or a next line that starts with `|`) is read as one line, reported at its first line.
early_exit_readers() {
  local f=$1
  grep -qE '^[[:space:]]*set[[:space:]]+-[A-Za-z]*o[[:space:]]+pipefail' "$f" || return 0
  awk -v file="$f" '
    function flush() {
      if (buf ~ /\|[[:space:]]*(head([[:space:]]|$)|grep[^|]*[[:space:]]-[A-Za-z]*q|grep[[:space:]]+--quiet)/) print file ":" start ": " buf
      buf = ""
    }
    /^[[:space:]]*#/ { next }
    {
      if (buf != "" && (buf ~ /(\||\\)[[:space:]]*$/ || $0 ~ /^[[:space:]]*\|/)) { sub(/\\[[:space:]]*$/, "", buf); buf = buf " " $0; next }
      flush(); buf = $0; start = NR
    }
    END { flush() }' "$f"
}

# Sites that pipe into an early-exit reader on purpose: "file|text of the line|reason".
ALLOW=(
  'scripts/release-gate.sh|sort -g | head -1|sort prints a few lines (one per benchmark), far below a 64 KB pipe buffer, so head never closes the pipe on a live writer'
  'scripts/release-gate.sh|head -1 | grep . ||sed prints at most one line per input line of a small file and grep does not exit early, so nothing is written to a closed pipe'
)

t_no_early_exit_reader_on_a_pipe_under_pipefail() {
  local f hits="" line entry file text reason allowed
  for f in "$HERE"/scripts/*.sh "$HERE"/packaging/*.sh "$HERE"/scripts/hooks/*; do
    [ -f "$f" ] || continue
    while IFS= read -r line; do
      allowed=0
      for entry in "${ALLOW[@]}"; do
        # the text may itself hold `|`: it is everything between the first and the last `|`
        text="${entry#*|}"; text="${text%|*}"; file="${entry%%|*}"; reason="${entry##*|}"
        [ -n "$reason" ] && [[ "$line" == "$file":* ]] && [[ "$line" == *"$text"* ]] && allowed=1
      done
      [ $allowed -eq 1 ] || hits+="${line#"$HERE"/}"$'\n'
    done < <(early_exit_readers "$f" | sed "s|^$HERE/||")
  done
  [ -z "$hits" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "pipe into an early-exit reader under pipefail: $(echo; echo "$hits")"
}

# The scanner itself: it must see bundled flags and continued pipelines, and must not see readers without a pipe.
t_early_exit_scanner_sees_bundled_flags_and_continued_pipelines() {
  local f="$TMP/fixture.sh" want got
  cat > "$f" <<'FIX'
set -euo pipefail
git diff | grep -qvE 'x'
cat a |
  head -n1
cat b \
  | grep -E -q y
cat c
  | head -1
grep -q x <<<"$y"
cat d | grep -c z
# cat e | head
FIX
  got="$(early_exit_readers "$f" | cut -d: -f2 | tr '\n' ' ')"
  want="2 3 5 7 " # bundled -qvE; trailing pipe; backslash; next line starting with a pipe
  [ "$got" = "$want" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "got lines '$got', want '$want'"
  printf 'cat a | head -1\n' > "$f"
  [ -z "$(early_exit_readers "$f")" ] && ok "t_early_exit_scanner_skips_files_without_pipefail" \
    || bad "t_early_exit_scanner_skips_files_without_pipefail" "flagged a file with no pipefail"
}

# compiled_docs_from_sources: prints the repo-relative path of every docs-or-.md file a Rust source compiles in with
# include_str!/include_bytes!/include!. Each invocation is joined to one line first (it may span several); a plain
# literal resolves against the source file's directory, concat!(env!("CARGO_MANIFEST_DIR"), "...") against the crate dir.
compiled_docs_from_sources() {
  local f dir crate inv rel lit
  while IFS= read -r f; do
    dir="$(dirname "$f")"; crate="$dir"
    while [ "$crate" != "." ] && [ "$crate" != "/" ] && [ ! -f "$HERE/$crate/Cargo.toml" ]; do crate="$(dirname "$crate")"; done
    while IFS= read -r inv; do
      if grep -q 'CARGO_MANIFEST_DIR' <<<"$inv"; then
        lit="$(grep -oE '"[^"]*"' <<<"$inv" | grep -v CARGO_MANIFEST_DIR | tr -d '"' | tr -d '\n')"; rel="$crate/$lit"
      else
        lit="$(grep -oE '"[^"]*"' <<<"$inv" | head -n1 | tr -d '"')"; rel="$dir/$lit"
      fi
      rel="$(realpath -m --relative-to="$HERE" "$HERE/$rel")"
      case "$rel" in docs/*|*.md) echo "$rel" ;; esac
    done < <(tr '\n' ' ' < "$HERE/$f" | grep -oE 'include(_str|_bytes)?!\([^)]*(\([^)]*\)[^)]*)*\)')
  done < <(git -C "$HERE" ls-files '*.rs')
}

t_compiled_docs_list_matches_the_sources() {
  local name=${FUNCNAME[0]} listed found d missing="" absent=""
  listed="$(eval "$(sed -n '/^COMPILED_DOCS=(/,/^)/p' "$HERE/scripts/land.sh")"; printf '%s\n' "${COMPILED_DOCS[@]:-}")"
  found="$(compiled_docs_from_sources | sort -u)"
  for d in "$HERE/docs/user/settings.md" "$HERE/docs/engineering/vt-inventory.md"; do
    grep -qxF "${d#"$HERE"/}" <<<"$found" || missing+=" scanner-missed:${d#"$HERE"/}"
  done
  while IFS= read -r d; do
    [ -n "$d" ] && ! grep -qxF "$d" <<<"$listed" && missing+=" unlisted:$d"
  done <<<"$found"
  while IFS= read -r d; do
    [ -n "$d" ] && [ ! -f "$HERE/$d" ] && absent+=" $d"
  done <<<"$listed"
  [ -n "$listed" ] && [ -z "$missing" ] && [ -z "$absent" ] && ok "$name" || bad "$name" "listed=[$(echo $listed)] problems:$missing nonexistent:$absent"
}

# Every workspace member (the root `members` globs minus `exclude`) must take its version from the workspace.
t_every_member_inherits_the_version() {
  local name=${FUNCNAME[0]} out
  out="$(python3 -I - "$HERE" <<'PY'
import sys, glob, os, tomllib
root = sys.argv[1]
ws = tomllib.load(open(os.path.join(root, "Cargo.toml"), "rb"))["workspace"]
excluded = {os.path.normpath(os.path.join(root, e)) for e in ws.get("exclude", [])}
members = sorted({os.path.normpath(d) for g in ws["members"] for d in glob.glob(os.path.join(root, g))
                  if os.path.isfile(os.path.join(d, "Cargo.toml"))} - excluded)
bad = []
for d in members:
    pkg = tomllib.load(open(os.path.join(d, "Cargo.toml"), "rb"))["package"]
    if pkg.get("version") != {"workspace": True}:
        bad.append(os.path.relpath(d, root) + "=" + repr(pkg.get("version")))
if "version" not in tomllib.load(open(os.path.join(root, "Cargo.toml"), "rb"))["workspace"].get("package", {}):
    bad.append("workspace.package.version missing")
if not members:
    bad.append("no members found")
print(" ".join(bad))
PY
)" || { bad "$name" "python failed"; return; }
  [ -z "$out" ] && ok "$name" || bad "$name" "not inheriting: $out"
}

# witty-platform's lint tables equal the workspace's, except `unsafe_code` (`deny` there, `forbid` in the workspace).
# Parsed, so comments, spacing and key order do not matter.
t_platform_lints_match_the_workspace() {
  local name=${FUNCNAME[0]} out
  out="$(python3 -I - "$HERE" <<'PY'
import sys, os, tomllib
root = sys.argv[1]
ws = tomllib.load(open(os.path.join(root, "Cargo.toml"), "rb"))["workspace"]["lints"]
pl = tomllib.load(open(os.path.join(root, "crates/witty-platform/Cargo.toml"), "rb"))["lints"]
problems = []
if ws.get("rust", {}).get("unsafe_code") != "forbid":
    problems.append("workspace unsafe_code is not forbid")
if pl.get("rust", {}).get("unsafe_code") != "deny":
    problems.append("platform unsafe_code is not deny")
ws.get("rust", {}).pop("unsafe_code", None)
pl.get("rust", {}).pop("unsafe_code", None)
if ws != pl:
    for tool in sorted(set(ws) | set(pl)):
        a, b = ws.get(tool, {}), pl.get(tool, {})
        for k in sorted(set(a) | set(b)):
            if a.get(k) != b.get(k):
                problems.append(f"{tool}.{k}: workspace={a.get(k)!r} platform={b.get(k)!r}")
print("; ".join(problems))
PY
)" || { bad "$name" "python failed"; return; }
  [ -z "$out" ] && ok "$name" || bad "$name" "$out"
}

# tools/vt-reference is outside the workspace (ADR-0059), so it copies the workspace's lint tables; they stay equal.
t_vt_reference_lints_match_the_workspace() {
  local name=${FUNCNAME[0]} out
  out="$(python3 -I - "$HERE" <<'PY'
import sys, os, tomllib
root = sys.argv[1]
ws = tomllib.load(open(os.path.join(root, "Cargo.toml"), "rb"))["workspace"]["lints"]
vr = tomllib.load(open(os.path.join(root, "tools/vt-reference/Cargo.toml"), "rb")).get("lints", {})
problems = []
for tool in sorted(set(ws) | set(vr)):
    a, b = ws.get(tool, {}), vr.get(tool, {})
    for k in sorted(set(a) | set(b)):
        if a.get(k) != b.get(k):
            problems.append(f"{tool}.{k}: workspace={a.get(k)!r} vt-reference={b.get(k)!r}")
if not ws:
    problems.append("no workspace lints found")
print("; ".join(problems))
PY
)" || { bad "$name" "python failed"; return; }
  [ -z "$out" ] && ok "$name" || bad "$name" "$out"
}

# Every variable the gate scripts read through a ${NAME<op>...} expansion (op: :- - :? ? := = :+ +; NAME upper case) is
# classified in release-gate.sh's lists (the one home): a seam, a knob, required, or internal with a reason. A new one
# fails here until it is placed. Not seen: a bare $NAME or ${NAME} (a caller's variable cannot be told from a local
# by regex), ${!name} indirection, lower-case names, and a read in a script outside the five listed.
t_every_variable_the_gates_read_is_classified() {
  local name=${FUNCNAME[0]} s="$HERE/scripts" lists read missing="" v dup="" names
  lists="$(sed -n '/^# classification:begin/,/^# classification:end/p' "$s/release-gate.sh")"
  [ -n "$lists" ] || { bad "$name" "no classification block in release-gate.sh"; return; }
  eval "$lists"
  local -a known=("${SEAMS[@]}" "${KNOBS[@]}" "${REQUIRED[@]}")
  for v in "${INTERNAL[@]}"; do
    [[ "$v" == *"|"?* ]] || missing+=" $v(no reason)"
    known+=("${v%%|*}")
  done
  names="$(printf '%s\n' "${known[@]}")" # captured and read from a here-string: no pipe into `grep -q` under pipefail
  dup="$(printf '%s\n' "${known[@]}" | sort | uniq -d | tr '\n' ' ')"
  read="$(cat "$s/release-gate.sh" "$s/bench-common.sh" "$s/bench-idle-mem.sh" "$s/bench-slice.sh" "$s/perf-latency.sh" \
    | grep -oE '\$\{[A-Z][A-Z0-9_]*(:-|-|:\?|\?|:=|=|:\+|\+)' | sed -E 's/^\$\{([A-Z0-9_]+).*/\1/' | sort -u)"
  for v in $read; do
    grep -qx "$v" <<<"$names" || missing+=" $v"
  done
  [ -z "$missing" ] && [ -z "$dup" ] && ok "$name" || bad "$name" "unclassified or without a reason:$missing; classified twice: $dup"
}

# Every variable the binaries read directly is in release-gate.sh's BINARY_ENV (recorded in env.txt when set) or
# BINARY_ENV_UNRECORDED (with a reason), and in only one; a name also in INTERNAL (the gate scripts read it too) has
# the same reason there. The scanner reads apps/*/src and crates/*/src, skipping tests.rs and tests/. It takes
# `env::var("NAME")` and `env::var_os("NAME")`, and the same with a bare constant whose `const IDENT: &str = "NAME"` is
# in the same file, or else is `pub` in another scanned file (two with different values stay unresolved). It skips a
# lower-case bare argument (a closure's parameter) and an escaped `\"` (the call is inside a string). It fails, naming the site, on an upper-case constant it cannot resolve, on any other argument (a path
# such as `super::X` or `Self::X`, a reference `&X`, a raw string, an expression), and on a `use std::env::var` (or
# `var_os`, or a glob) import, whose bare `var(...)` calls it would not see. Not seen, so listed by hand: names read
# through a closure (apps/client's `client_env`, witty-agents' `from_vars`, witty-server's shells.rs through
# witty-pty's integration), the whole environment passed on (`vars_os`), and reads inside libraries.
t_every_variable_the_binaries_read_is_listed() {
  local name=${FUNCNAME[0]} lists finds listed kind v where missing="" noreason="" dup="" differ="" e
  lists="$(sed -n '/^# classification:begin/,/^# classification:end/p' "$HERE/scripts/release-gate.sh")"
  [ -n "$lists" ] || { bad "$name" "no classification block in release-gate.sh"; return; }
  eval "$lists"
  local -a all=("${BINARY_ENV[@]}")
  local -A internal=()
  for e in "${INTERNAL[@]}"; do internal["${e%%|*}"]="${e#*|}"; done
  for v in "${BINARY_ENV_UNRECORDED[@]}"; do
    [[ "$v" == *"|"?* ]] || noreason+=" $v"
    all+=("${v%%|*}")
    [ -z "${internal["${v%%|*}"]+x}" ] || [ "${internal["${v%%|*}"]}" = "${v#*|}" ] || differ+=" ${v%%|*}"
  done
  listed="$(printf '%s\n' "${all[@]}")"
  dup="$(sort <<<"$listed" | uniq -d | tr '\n' ' ')"
  finds="$(python3 -I - "$HERE" <<'PY'
import os, re, sys
root = sys.argv[1]
const = re.compile(r'const\s+([A-Z][A-Z0-9_]*)\s*:\s*&(?:\'static\s+)?str\s*=\s*"([^"]*)"')
call = re.compile(r'\benv::var(?:_os)?\(')
literal = re.compile(r'\s*"([^"\\]*)"')
bare = re.compile(r'\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)')
escaped = re.compile(r'\s*\\"')
imports = re.compile(r'(?m)^[ \t]*(?:pub(?:\([^)]*\))?[ \t]+)?use[ \t]+std::env::(?:\*|var(?:_os)?\b|\{[^}]*(?:\bvar(?:_os)?\b|\*)[^}]*\})')
public = re.compile(r'(?m)^[ \t]*pub(?:\([^)]*\))?[ \t]+' + const.pattern)
def line(text, pos):
    return str(text.count("\n", 0, pos) + 1)
sources = []
for top in ("apps", "crates"):
    for member in sorted(os.listdir(os.path.join(root, top))):
        for d, dirs, files in os.walk(os.path.join(root, top, member, "src")):
            dirs[:] = sorted(x for x in dirs if x != "tests")
            for f in sorted(files):
                if not f.endswith(".rs") or f == "tests.rs":
                    continue
                path = os.path.join(d, f)
                sources.append((os.path.relpath(path, root), open(path, encoding="utf-8").read()))
shared = {}
for _, text in sources:
    for ident, value in public.findall(text):
        shared.setdefault(ident, set()).add(value)
for rel, text in sources:
    consts = {i: next(iter(v)) for i, v in shared.items() if len(v) == 1}
    consts.update(const.findall(text))
    for m in imports.finditer(text):
        print("import", "use_std::env", rel + ":" + line(text, m.start()))
    for m in call.finditer(text):
        where = rel + ":" + line(text, m.start())
        rest = text[m.end():]
        if (lit := literal.match(rest)):
            print("read", lit.group(1), where)
        elif escaped.match(rest):
            continue
        elif (b := bare.match(rest)):
            ident = b.group(1)
            if ident in consts:
                print("read", consts[ident], where)
            elif re.fullmatch(r"[A-Z][A-Z0-9_]*", ident):
                print("unresolved", ident, where)
        else:
            arg = rest.split("\n", 1)[0].split(")", 1)[0]
            print("unscanned", re.sub(r"\s+", "", arg)[:30] or "(line-end)", where)
PY
)" || { bad "$name" "python failed"; return; }
  [ -n "$finds" ] || { bad "$name" "the scanner found no read"; return; }
  while read -r kind v where; do
    case "$kind" in
      read) grep -qxF "$v" <<<"$listed" || missing+=" $v($where)" ;;
      unresolved) missing+=" unresolved constant $v($where)" ;;
      unscanned) missing+=" an argument the scanner cannot read: $v($where)" ;;
      *) missing+=" an import of std::env::var, var_os or a glob($where)" ;;
    esac
  done <<<"$finds"
  [ -z "$missing" ] && [ -z "$noreason" ] && [ -z "$dup" ] && [ -z "$differ" ] && ok "$name" \
    || bad "$name" "not listed:$missing; without a reason:$noreason; listed twice: $dup; reason differs from INTERNAL's:$differ"
}

for t in $(declare -F | awk '{print $3}' | grep '^t_'); do $t; done
echo "Passed: $PASS, Failed: $FAIL"
[ $FAIL -eq 0 ] || { printf 'failed: %s\n' "${FAILED[@]}"; exit 1; }
