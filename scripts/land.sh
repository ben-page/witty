#!/usr/bin/env bash
# Land the current worktree's branch on main: one lander at a time, rebase onto main (never merge), run the gate
# (skipped when only docs changed; a docs file a test compiles counts as code), then fast-forward main in the primary
# clone. Prints `land: LANDED <sha> on main` or `land: NOT LANDED (<reason>)`. Never pushes.
# Usage: scripts/land.sh            (from the branch's worktree)
# Env:   WITTY_GATE   override the gate command (default: scripts/check.sh; a branch that needs a gate and has none
#                     is refused)
#        WITTY_LAND_WAIT  seconds to wait for another landing's lock (default 3600; 0 tries once); then exit 2
#        WITTY_GATE_TIMEOUT  seconds the gate may run (a positive integer, default 1500); then it is stopped, exit 4
# Exit:  0 landed · 2 precondition (including no gate) · 3 rebase conflict (rebase aborted; rebase by hand, then re-run)
#        · 4 gate red, past WITTY_GATE_TIMEOUT or stopped by a signal · 5 primary clone not ready for the fast-forward
#        · 6 the worktree changed while the gate ran
# Signals: INT, TERM or HUP while the gate runs stops the gate and exits 4 (NOT LANDED), not by the signal; a caller
#        that loops over land.sh checks the status or the message, since its own SIGINT does not end the loop.
set -uo pipefail
ALLOWED_EMAIL="744035+ben-page@users.noreply.github.com"
fail() { echo "land: NOT LANDED ($2)" >&2; exit "$1"; }

branch="$(git branch --show-current)"
[ -n "$branch" ] || fail 2 "detached HEAD"
[ "$branch" != "main" ] || fail 2 "run from a branch worktree, not from main"
[ -z "$(git status --porcelain)" ] || fail 2 "uncommitted changes in this worktree"
common="$(cd "$(git rev-parse --git-common-dir)" && pwd)"
primary="$(dirname "$common")"
top="$(git rev-parse --show-toplevel)"

wait="${WITTY_LAND_WAIT-3600}"
case "$wait" in ''|*[!0-9]*) fail 2 "WITTY_LAND_WAIT must be a non-negative integer (seconds), not '$wait'" ;; esac
bound="${WITTY_GATE_TIMEOUT-1500}"
[[ "$bound" =~ ^[1-9][0-9]*$ ]] || fail 2 "WITTY_GATE_TIMEOUT must be a positive integer (seconds), not '$bound'"
lock="$common/witty-land.lock"
exec 9>"$lock"
git() { command git "$@" 9>&-; }  # git children must not inherit the lock descriptor
if ! flock -n 9; then
  echo "land: waiting up to ${wait}s for another landing to finish..." >&2
  flock -w "$wait" 9 || fail 2 "another landing holds $lock; waited ${wait}s (WITTY_LAND_WAIT)"
fi

[ "$(git -C "$primary" branch --show-current)" = "main" ] || fail 5 "primary clone $primary is not on main"
[ -z "$(git -C "$primary" status --porcelain --untracked-files=no)" ] || fail 5 "primary clone has uncommitted changes"

# Checked before the rebase: a rebase silently flattens merge commits.
[ -z "$(git rev-list --merges main..HEAD)" ] || fail 2 "branch contains merge commits; rebase instead of merging"

git tag -f "pre-land-backup/$branch" HEAD >/dev/null
if ! git -c rerere.enabled=false -c rerere.autoupdate=false rebase -q main >/dev/null 2>&1; then
  git rebase --abort >/dev/null 2>&1
  fail 3 "rebase onto main conflicts; rebase by hand (rerere off), then re-run"
fi

base="$(git merge-base main HEAD)"
[ "$(git rev-list --count "$base"..HEAD)" -gt 0 ] || fail 2 "nothing to land: branch has no commits ahead of main"
bad="$(git log --format='%h %ae %ce' "$base"..HEAD | awk -v ok="$ALLOWED_EMAIL" '$2 != ok || $3 != ok')"
[ -z "$bad" ] || { echo "$bad" >&2; fail 2 "commits with a non-public email (must be $ALLOWED_EMAIL)"; }

# Docs a Rust source compiles in (include_str! and friends): a change to one can fail a test, so it is code here.
# scripts/tests/repo.test.sh fails until a newly compiled docs file is listed.
COMPILED_DOCS=(
  docs/user/agents.md
  docs/user/settings.md
  docs/engineering/vt-inventory.md
  docs/engineering/witty-vt/principles.md
  docs/engineering/witty-vt/queries.md
  docs/engineering/witty-vt/storage.md
)

# Docs only: every path (renames split into a delete and an add) is under docs/ or ends in .md, and is not compiled in.
# An empty list is docs only: there is nothing to gate. The list is captured, then read: `grep -q` on a pipe exits at
# the first match and kills a long `git diff`.
changed="$(git -c core.quotepath=off -c diff.relative=false diff --no-renames --name-only "$base"..HEAD)" || fail 2 "git diff failed"
needs_gate=0
while IFS= read -r path; do
  [ -n "$path" ] || continue
  case "$path" in docs/*|*.md) ;; *) needs_gate=1; break ;; esac
  for compiled in "${COMPILED_DOCS[@]}"; do [ "$path" = "$compiled" ] && needs_gate=1; done
done <<<"$changed"

# A trapped signal interrupts the `wait` on the gate; this runs instead of the rest of the script. Without it the gate
# would outlive land.sh: `timeout` gives it its own process group, which no signal to land.sh reaches.
gate_pid=""
stop_gate() {
  trap '' INT TERM HUP
  # `$!` too: a signal can land between the gate's `&` and the line that records its pid.
  local pid="${gate_pid:-${!:-}}"
  [ -z "$pid" ] || { kill -TERM "$pid" 2>/dev/null; wait "$pid" 2>/dev/null; }
  fail 4 "stopped by a signal while the gate ran"
}

head="$(git rev-parse HEAD)"
if [ "$needs_gate" -eq 1 ]; then
  gate="${WITTY_GATE:-}"
  if [ -z "$gate" ] && [ -x "$top/scripts/check.sh" ]; then gate="$top/scripts/check.sh"; fi
  [ -n "$gate" ] || fail 2 "no gate: WITTY_GATE is unset or empty and scripts/check.sh is missing or not executable"
  echo "land: gate: $gate" >&2
  # The gate's descriptor 9 is closed: a process it leaves behind must not hold the lock. `exec` makes `$!` the
  # `timeout` itself, never a subshell that a TERM would orphan. The trap covers the gate only.
  # Read before the start, so the measured run is never shorter than the gate's own.
  trap stop_gate INT TERM HUP; started=$SECONDS
  (cd "$top" && exec timeout -k 30 "$bound" bash -c "$gate" 9>&-) &
  gate_pid=$!
  wait "$gate_pid"; rc=$?
  trap - INT TERM HUP
  # 124 and 137 are also the gate's own statuses (an OOM kill is 137): only a gate that ran its whole bound timed out.
  if [ "$rc" -ne 0 ]; then
    { [ "$rc" -eq 124 ] || [ "$rc" -eq 137 ]; } && [ $((SECONDS - started)) -ge "$bound" ] \
      && fail 4 "gate timed out after ${bound}s (WITTY_GATE_TIMEOUT)"
    fail 4 "gate failed"
  fi
  # Land the commit the gate ran on: anything the gate changed is not what was tested.
  [ "$(git rev-parse HEAD)" = "$head" ] && [ "$(git branch --show-current)" = "$branch" ] \
    || fail 6 "the gate moved HEAD or the branch; commit nothing during the gate, then re-run"
  [ -z "$(git status --porcelain)" ] || fail 6 "the gate left changes in this worktree; commit or remove them, then re-run"
  [ "$(git -C "$primary" branch --show-current)" = "main" ] || fail 5 "primary clone $primary left main during the gate"
  [ -z "$(git -C "$primary" status --porcelain --untracked-files=no)" ] || fail 5 "primary clone changed during the gate"
else
  echo "land: docs only, no gate" >&2
fi

git -C "$primary" merge --ff-only -q "$head" >/dev/null 2>&1 || fail 5 "fast-forward of main refused (main moved or primary not clean)"
git tag -d "pre-land-backup/$branch" >/dev/null  # landed: the recovery point is no longer needed (kept on any failure)
echo "land: LANDED $head on main"
