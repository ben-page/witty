# Landing a branch

Read when: landing a branch on `main`, or a landing that came back. Worktrees and rebasing:
[branches and worktrees](branches-and-worktrees.md).

## What reaches `main`

- **Finish a branch with `scripts/land.sh` from its worktree, without asking.** It:
  1. refuses a detached HEAD, `main` itself, and a dirty tree (exit 2);
  2. checks `$JETTY_LAND_WAIT` (a non-negative integer, default 3600; 0 tries once) and `$JETTY_GATE_TIMEOUT` (a
     positive integer of seconds), then takes the landing lock (`<git common dir>/jetty-land.lock`), waiting up to
     `$JETTY_LAND_WAIT` seconds if another session is landing, then exits 2; neither the gate nor the git commands
     `land.sh` runs inherit the lock;
  3. refuses a primary clone that isn't on `main` or isn't clean (exit 5);
  4. refuses a branch containing a merge commit (exit 2);
  5. tags `pre-land-backup/<branch>` (deleted after a successful landing, kept on any failure) and rebases onto
     `main` with rerere off (a conflict aborts the rebase and exits 3);
  6. refuses an empty branch, and any commit not authored and committed as `744035+ben-page@users.noreply.github.com` (exit 2);
  7. runs the gate, `scripts/check.sh` (or `$JETTY_GATE`), unless every changed path (a rename counts as a delete and
     an add) is under `docs/` or ends in `.md` and none is listed in `COMPILED_DOCS` in `land.sh` (docs a test
     compiles in); a branch that needs a gate and has none is refused (exit 2); a red gate exits 4; a gate that runs
     past `$JETTY_GATE_TIMEOUT` seconds (default about three cold gates) is stopped and exits 4, and so is a gate
     whose `land.sh` gets INT, TERM or HUP;
  8. refuses if the gate moved `HEAD` or left changes (exit 6), or if the primary clone left a clean `main` (exit 5);
  9. fast-forwards `main` in the primary clone to the commit the gate ran on and prints `land: LANDED <sha> on main`
     (a refused fast-forward exits 5).

  Exit codes: 0 landed, 2 precondition (no gate and lock timeout included), 3 rebase conflict, 4 gate red or stopped,
  5 primary clone not ready, 6 the worktree changed during the gate.
  Enforced by: `scripts/tests/land.test.sh`; `scripts/check.sh` runs every script suite (`scripts/tests/run-all.sh`).
- **Call a branch landed only with the sha from `land: LANDED`, and check it with
  `git merge-base --is-ancestor <sha> main`.** Only then remove the worktree.
- **A red gate or a conflict leaves `main` untouched: fix it on the branch and run `scripts/land.sh` again.** Nothing
  retries on its own. A failure that comes and goes is a flaky test: file it as an issue before landing again.
- **A performance plan runs `scripts/release-gate.sh` (owner-run) or the gates its plan names in its closing task, before `scripts/land.sh`, and
  records the summary in the plan.** Feature plans run `scripts/check.sh` only (standards §6); the windowed gates also
  run before each release ([releasing](releasing.md)).
- **Spell out judgment calls in the final commit message or the plan: the alternatives, and what evidence would have
  made the call wrong.**

## Pushing

- **Landing never pushes; pushing `main` to GitHub is the owner's.** Enforced by: the `pre-push` hook refuses any
  commit with a non-public email ([public repo](public-repo.md)).
