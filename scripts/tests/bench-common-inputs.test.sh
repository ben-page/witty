#!/usr/bin/env bash
# Tests for scripts/bench-common.sh's inputs: the pins, vte_edits, witty_config and its quoting, and the scans of the windowed scripts (the Alacritty defaults and the command strings).
# Run: bash scripts/tests/bench-common-inputs.test.sh   (prints PASS/FAIL per test and `Passed: N, Failed: M`; exits non-zero on any failure)
# Safety: see bench-common.fixture.sh.
# shellcheck source=bench-common.fixture.sh
source "$(dirname "${BASH_SOURCE[0]}")/bench-common.fixture.sh"

t_vte_edits_allows_only_the_workspace_append() {
  local d="$TMP/vte" msg="" got
  inside "$d"; mkdir -p "$d/benchmarks/cat"
  git -C "$d" init -q -b main
  printf '[package]\nname = "vtebench"\n' >"$d/Cargo.toml"; echo '/target/' >"$d/.gitignore"; echo cat >"$d/benchmarks/cat/benchmark"
  git -C "$d" add Cargo.toml .gitignore benchmarks
  git -C "$d" -c user.name=Test -c user.email=t@example.invalid commit -q --no-verify -m one
  local orig; orig="$(cat "$d/Cargo.toml")"
  # want_none/want_line NAME [PATH]: vte_edits prints nothing / a line naming PATH for the checkout as left; it is then reset.
  edits() { (BENCH_HEADLESS=1 OUT="$TMP/out"; source "$HERE/scripts/bench-common.sh"; VTE_DIR="$d"; vte_edits); }
  reset() { git -C "$d" reset -q --hard; git -C "$d" clean -qfd; mkdir -p "$d/target"; }
  want_none() { got="$(edits)"; [ -z "$got" ] || msg+=" [$1 printed: $got]"; reset; }
  want_line() { got="$(edits)"; grep -q "$2" <<<"$got" || msg+=" [$1 printed '$got', not $2]"; reset; }
  want_none clean
  printf '\n[workspace]\n' >>"$d/Cargo.toml"; want_none append
  mkdir -p "$d/target/release"; echo x >"$d/target/release/vtebench"; want_none target
  printf '\n[workspace]\nextra = 1\n' >>"$d/Cargo.toml"; want_line append_plus_line Cargo.toml
  { sed '1d' "$d/Cargo.toml"; printf '\n[workspace]\n'; } >"$d/c.new"; mv "$d/c.new" "$d/Cargo.toml"; want_line deleted_line Cargo.toml
  echo more >>"$d/benchmarks/cat/benchmark"; want_line benchmark benchmarks/cat/benchmark
  echo x >"$d/benchmarks/x"; want_line untracked benchmarks/x
  echo '# c' >>"$d/Cargo.toml"; git -C "$d" add Cargo.toml; want_line staged Cargo.toml
  echo more >>"$d/benchmarks/cat/benchmark"
  got="$(BENCH_HEADLESS=1 OUT="$TMP/out"; source "$HERE/scripts/bench-common.sh"; VTE_DIR="$d"; PIN_VTEBENCH="$(git -C "$d" rev-parse HEAD)"; pin_status vtebench)"
  grep -q "^vtebench: $(git -C "$d" rev-parse HEAD) has local edits: .*benchmarks/cat/benchmark" <<<"$got" \
    || msg+=" [pin_status printed: $got]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}
t_vte_edits_reports_what_it_cannot_read() {
  local d="$TMP/vte2" msg="" got
  inside "$d"; mkdir -p "$d/plain" "$d/sp" "$d/nonl"
  # A directory that is no repository, and a missing one: the failure is a line, and the pin reports it.
  for dir in "$d/plain" "$d/missing"; do
    got="$(BENCH_HEADLESS=1 OUT="$TMP/out"; source "$HERE/scripts/bench-common.sh"; VTE_DIR="$dir"; vte_edits)"
    grep -q "git status failed in $dir" <<<"$got" || msg+=" [$dir vte_edits printed: $got]"
    got="$(BENCH_HEADLESS=1 OUT="$TMP/out"; source "$HERE/scripts/bench-common.sh"; VTE_DIR="$dir"; PIN_VTEBENCH=abc; vte_head() { echo abc; }; pin_status vtebench)"
    grep -q "^vtebench: abc has local edits: .*git status failed in $dir" <<<"$got" || msg+=" [$dir pin_status printed: $got]"
  done
  edits() { (BENCH_HEADLESS=1 OUT="$TMP/out"; source "$HERE/scripts/bench-common.sh"; VTE_DIR="$1"; vte_edits); }
  commit() { git -C "$1" add -A; git -C "$1" -c user.name=Test -c user.email=t@example.invalid commit -q --no-verify -m one; }
  # A path with a space and a rename are named; a committed Cargo.toml without a final newline takes the append.
  git -C "$d/sp" init -q -b main; echo a >"$d/sp/a b"; echo r >"$d/sp/old"; printf '[package]' >"$d/sp/Cargo.toml"; commit "$d/sp"
  echo more >>"$d/sp/a b"; got="$(edits "$d/sp")"; grep -q 'a b' <<<"$got" || msg+=" [space printed: $got]"
  git -C "$d/sp" checkout -q -- .; git -C "$d/sp" mv old new; got="$(edits "$d/sp")"
  grep -q 'old' <<<"$got" && grep -q 'new' <<<"$got" || msg+=" [rename printed: $got]"
  git -C "$d/sp" reset -q --hard
  printf '\n[workspace]\n' >>"$d/sp/Cargo.toml"; got="$(edits "$d/sp")"; [ -z "$got" ] || msg+=" [no final newline printed: $got]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# witty_config writes the shell list the server runs. For a checkout path holding a quote, a backslash or a command
# substitution, the TOML must parse and its third item, run by sh, must enter that folder and run nothing else.
t_witty_config_runs_in_an_awkward_folder() {
  local d="$TMP/jc" f got ran msg="" cmd err rc
  local folders=("it's" 'a"b' 'a\b' 'a b' '$(touch pwned)' '50%')
  mkdir -p "$d/jroot/cfg/witty" "$TMP/out"; inside "$d/jroot/cfg/witty"
  for f in "${folders[@]}"; do
    mkdir -p "$d/run/$f"; inside "$d/run/$f"
    cmd="$(cd "$d/run" && BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; JROOT=$2; witty_config "cd $(sh_quote "$3") && pwd"' _ \
      "$HERE/scripts/bench-common.sh" "$d/jroot" "$d/run/$f" 2>&1)" || { msg+=" [$f: witty_config: $(head -c 150 <<<"$cmd")]"; continue; }
    got="$(python3 -I -c '
import sys, tomllib
with open(sys.argv[1], "rb") as fh:
    v = tomllib.load(fh)["shell"]
assert v[:2] == ["sh", "-c"] and len(v) == 3, v
sys.stdout.write(v[2])' "$d/jroot/cfg/witty/config.toml" 2>&1)" || { msg+=" [$f: toml: $(head -c 150 <<<"$got")]"; continue; }
    ran="$(cd "$d" && sh -c "$got" 2>&1)"
    [ "$ran" = "$d/run/$f" ] || msg+=" [$f: ran: $(head -c 150 <<<"$ran")]"
  done
  mkdir -p "$d/run/a"$'\n'"b"
  err="$(BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; JROOT=$2; witty_config "cd $(sh_quote "$3") && pwd"' _ \
    "$HERE/scripts/bench-common.sh" "$d/jroot" "$d/run/a"$'\n'"b" 2>&1 >/dev/null)"; rc=$?
  [ $rc -eq 2 ] && [ -n "$err" ] || msg+=" [newline folder: rc=$rc err=$err]"
  if [ -e "$d/pwned" ] || [ -e "$d/run/pwned" ]; then msg+=" [pwned exists]"; fi
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# TOML rejects a raw control character in a basic string, and the server would then keep its defaults and run the login
# shell: witty_config refuses such a command (stderr, status 2) and leaves the config as it was.
t_witty_config_refuses_a_control_character() {
  local d="$TMP/jcc" msg="" rc err c
  mkdir -p "$d/jroot/cfg/witty" "$TMP/out"; inside "$d/jroot/cfg/witty"
  printf 'old\n' >"$d/jroot/cfg/witty/config.toml"
  for c in $'a\nb' $'a\rb' $'a\001b' $'a\177b'; do
    err="$(BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; JROOT=$2; witty_config "$3"' _ "$HERE/scripts/bench-common.sh" "$d/jroot" "$c" 2>&1 >/dev/null)"; rc=$?
    [ $rc -eq 2 ] && [ -n "$err" ] || msg+=" [$(printf %q "$c"): rc=$rc err=$err]"
  done
  [ "$(cat "$d/jroot/cfg/witty/config.toml")" = old ] || msg+=" [config was overwritten]"
  err="$(BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; JROOT=$2; witty_config "$3"' _ "$HERE/scripts/bench-common.sh" "$d/jroot" $'a\tb' 2>&1)" \
    || msg+=" [a tab was refused: $err]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# sh_words WORD...: the words as one sh command string; sh -c of it sees exactly those words.
t_sh_words_round_trips_awkward_words() {
  local d="$TMP/sw" got want msg="" cmd
  mkdir -p "$d"; inside "$d"
  local words=("it's" 'a"b' 'a\b' 'a b' '$(touch pwned)' '50%' '' '*')
  cmd="$(BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; shift; sh_words "$@"' _ "$HERE/scripts/bench-common.sh" "${words[@]}" 2>&1)"
  got="$(cd "$d" && sh -c "set -- $cmd; for a in \"\$@\"; do printf '<%s>' \"\$a\"; done")"
  want="$(printf '<%s>' "${words[@]}")"
  [ "$got" = "$want" ] || msg+=" [want $want got $got]"
  [ -e "$d/pwned" ] && msg+=" [pwned exists]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# The reference Alacritty is always started on its defaults: every start of "$ALACRITTY" (continuation lines joined)
# passes the shared array as its first words, and the array holds exactly those four words.
t_the_reference_alacritty_runs_on_its_defaults() {
  local starts f msg="" args n
  # One line per start: file:line:text. A start is any use of $ALACRITTY that is not a tool check, a version probe, the
  # probe's own --alacritty option (only that argument is removed from the line; the probe adds the options itself), the
  # definition or a comment.
  starts="$(for f in "$HERE"/scripts/*.sh; do
    awk -v f="$f" '
      { if (buf == "") start = NR; buf = buf $0
        if ($0 ~ /\\$/) { sub(/\\$/, " ", buf); next }
        print f ":" start ":" buf; buf = "" }' "$f"
  done | sed 's/--alacritty "\$ALACRITTY"//g' | grep -E '\$\{?ALACRITTY\}?' \
    | grep -vE '^[^:]*:[0-9]+:[[:space:]]*#|require_tools|tool_version|ALACRITTY=' || true)"
  while IFS= read -r n; do
    [ -n "$n" ] || continue
    grep -qE '\$\{?ALACRITTY\}?"? +"\$\{ALACRITTY_ARGS\[@\]\}"' <<<"$n" || msg+=" [without the args: $n]"
  done <<<"$starts"
  n="$(grep -c . <<<"$starts")"
  [ "$n" -eq 3 ] || msg+=" [want 3 starts (1 idle-mem, 2 slice), found $n]"
  args="$(BENCH_HEADLESS=1 OUT="$TMP/out" bash -c 'source "$1"; echo "${#ALACRITTY_ARGS[@]} ${ALACRITTY_ARGS[*]}"' _ "$HERE/scripts/bench-common.sh" 2>&1)"
  [ "$args" = "4 --config-file /dev/null -o general.live_config_reload=false" ] || msg+=" [array: $args]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}

# A path that goes into a shell string goes through sh_quote or sh_words. The windowed scripts open windows and cannot
# run here, so this reads them. It scans every line that builds or hands over a command string (a witty_config,
# hyperfine or `sh -c` line, and the assignments to work, a, IN_ROOT and JENV_STR), continuations joined. It removes
# each `$(sh_quote "…")` / `$(sh_words …)` segment whose arguments are quoted or literal, and fails closed: every
# `$VAR` left must be on the allowlist below. Limit: `$(sh_quote "$WITTY $WITTY_GRID")` (two words as one) passes.
t_command_strings_quote_every_path() {
  local f lines msg="" n=0 line rest prev v seen
  # Names that are not paths, each with its reason.
  local allow=' $ a work IN_ROOT JENV_STR WITTY_GRID MAX_SECS round '
  # $: a pid. a, work, IN_ROOT, JENV_STR: strings built from sh_quote/sh_words earlier (their own lines are scanned).
  # WITTY_GRID: two fixed words (--grid COLSxROWS). MAX_SECS: a number. round: a loop counter.
  lines="$(for f in bench-slice profile-windowed bench-idle-mem bench-common; do
    awk -v f="$f.sh" '
      { if (buf == "") start = NR; buf = buf $0
        if ($0 ~ /\\$/) { sub(/\\$/, " ", buf); next }
        print f ":" start ":" buf; buf = "" }' "$HERE/scripts/$f.sh"
  done | grep -E 'witty_config "|^[^:]*:[0-9]+:[[:space:]]*hf |sh -c "|sh -c \$\(sh_quote|spike_server_start|^[^:]*:[0-9]+:[[:space:]]*(work|a|IN_ROOT|JENV_STR)=' \
    | grep -vE '^[^:]*:[0-9]+:[[:space:]]*#' || true)"
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    n=$((n+1)); rest="${line#*:*:}"
    # run_bounded's own words are argv; only its sh -c text is a string.
    case "$rest" in *run_bounded*) rest="sh -c ${rest#*sh -c }" ;; esac
    while prev="$rest"; rest="$(sed -E 's/\$\(sh_(quote|words)( +("[^"()]*"|[^ "$()]+))+\)//g' <<<"$rest")"; [ "$rest" != "$prev" ]; do :; done
    for v in $(grep -oE '\$(\$|\{?[A-Za-z_][A-Za-z0-9_]*)' <<<"$rest" | sed -E 's/^\$\{?//'); do
      case "$allow" in *" $v "*) ;; *) msg+=" [bare \$$v: ${line:0:150}]" ;; esac
    done
  done <<<"$lines"
  [ "$n" -ge 14 ] || msg+=" [only $n command-string lines found; the scan is stale]"
  [ -z "$msg" ] && ok "${FUNCNAME[0]}" || bad "${FUNCNAME[0]}" "$msg"
}
for t in $(declare -F | awk '{print $3}' | grep '^t_'); do $t; done
echo "Passed: $PASS, Failed: $FAIL"
[ $FAIL -eq 0 ] || { printf 'failed: %s\n' "${FAILED[@]}"; exit 1; }
