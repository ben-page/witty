#!/usr/bin/env bash
# One-time rename of the product Jetty to Witty, run from a repo root on a clean tree.
# Renames every tracked path (case map jetty/Jetty/JETTY -> witty/Witty/WITTY, as substrings, per path), then applies
# the same map inside every tracked text file not matched by keep=( ... ). Binary and untracked files are never touched.
# Renames are staged (so git sees them as renames), as are the text edits. Idempotent: a second run changes nothing.
# Prints `renamed: <P> paths, <F> files`; exits 1 with a message on a dirty tree.
set -euo pipefail

# Files whose text stays as it is (globs; matched against the path before and after the rename).
keep=(
  'docs/adr/0010-project-name-jetty.md'
  'docs/superpowers/specs/2026-12-15-preview-1-design.md'
  'docs/superpowers/plans/2026-12-16-*.md'
  'scripts/rename-to-witty.sh'
  'scripts/tests/rename-to-witty.test.sh'
)

map() { local s="${1//jetty/witty}"; s="${s//Jetty/Witty}"; printf '%s' "${s//JETTY/WITTY}"; }
kept() {
  local g
  for g in "${keep[@]}"; do
    # shellcheck disable=SC2053
    [[ "$1" == $g ]] && return 0
    [[ "$1" == $(map "$g") ]] && return 0
  done
  return 1
}

if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "rename-to-witty: the tree has uncommitted changes; commit or stash them first" >&2
  exit 1
fi

# Paths: move the files, then restage old and new paths in two batched git calls.
olds=(); news=()
while IFS= read -r -d '' p; do
  n="$(map "$p")"
  [ "$n" = "$p" ] && continue
  if [ -e "$n" ] || [ -L "$n" ]; then
    echo "rename-to-witty: $n already exists; cannot rename $p" >&2
    exit 1
  fi
  olds+=("$p"); news+=("$n")
done < <(git ls-files -z)

for i in "${!olds[@]}"; do
  mkdir -p -- "$(dirname -- "${news[$i]}")"
  mv -- "${olds[$i]}" "${news[$i]}"
done
if [ ${#olds[@]} -gt 0 ]; then
  printf '%s\0' "${olds[@]}" | git rm -q --cached --pathspec-from-file=- --pathspec-file-nul
  printf '%s\0' "${news[@]}" | git add -f --pathspec-from-file=- --pathspec-file-nul
  # Directories the moves emptied.
  for p in "${olds[@]}"; do
    d="$(dirname -- "$p")"
    while [ "$d" != "." ] && rmdir -- "$d" 2>/dev/null; do d="$(dirname -- "$d")"; done
  done
fi

# Text: tracked, non-binary files that hold a name to replace.
edits=()
while IFS= read -r -d '' f; do
  kept "$f" || edits+=("$f")
done < <(git grep -I -l -z -F -e jetty -e Jetty -e JETTY || true)

if [ ${#edits[@]} -gt 0 ]; then
  printf '%s\0' "${edits[@]}" | xargs -0 sed -i 's/jetty/witty/g; s/Jetty/Witty/g; s/JETTY/WITTY/g'
  printf '%s\0' "${edits[@]}" | git add -f --pathspec-from-file=- --pathspec-file-nul
fi

echo "renamed: ${#olds[@]} paths, ${#edits[@]} files"
