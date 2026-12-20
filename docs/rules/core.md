# Core rules

Developers and assistants start here. Use the [task index](README.md) for the details.

## The repo

- Witty is an agent-aware terminal emulator in Rust: a background server that owns the terminals, and egui client
  windows. What we're building: `docs/superpowers/specs/2026-12-04-agent-terminal-design.md`.
- Code rules (architecture, Rust, testing, performance, security): `docs/engineering/standards.md`. Decisions and their
  reasons: `docs/adr/`. The current plan: `docs/superpowers/plans/`.
- **This repo is public** (`github.com/ben-page/witty`). Keep employer and private project material out of it.
  In the owner's checkout, verify the [public commit identity](process/public-repo.md) before committing.
  Omit agent co-author trailers and generated-by lines, including in instructions to other agents.

## Where text goes

- When a project decision or a working practice will matter to the next contributor, record it in its shared
  home in the same change. Check it against the code and current decisions first. Keep personal details, session
  transcripts and local machine settings out of the repo.
- How we work (worktrees, landing, tracking, writing rules): `docs/rules/process/`, one file per task.
- How code is built: `docs/engineering/standards.md`; a decision that is expensive to reverse: a new ADR.
- Work found, deferred or still open: a GitHub issue, never a TODO in markdown or code ([tracker](process/tracker.md)).
- Why a rule changed: the commit message. Old text: git.

## Code non-negotiables (long form: the standards)

- Dependencies point inward: `witty-core` is pure (no I/O, threads, OS, GUI or serde); `apps/*` (and `tools/*`
  mains, standards §1.2) are the only composition roots.
- New agents, context providers and platforms are trait impls, never scattered `match` arms or `#[cfg]` in core logic.
- `thiserror` in libraries, `anyhow` only in `apps/*`, `tools/*` and tests; no `unwrap`/`expect` outside tests except documented
  invariants.
- Nothing blocks a PTY read loop or the render loop; no per-cell or per-frame allocation on hot paths; PTY input is
  written on its own thread.
- Use TDD and run [`scripts/check.sh`](../../scripts/check.sh) before committing code. The
  [landing rules](process/landing.md) define which docs count as code. Keep performance measurements in
  dedicated performance plans (standards §6).
- Use the domain vocabulary (window, workspace, tab, terminal, session, context) in code, UI and docs (ADR-0006).
- Conventional Commits, scoped by crate (`feat(witty-core): …`).

## Worktrees and landing

- Give every change, including docs, its own worktree before the first edit.
  `scripts/new-worktree.sh <name>` creates `witty-<name>` beside the primary clone on branch `plan/<name>`
  from local `main`. Tell the owner the path it prints.
- **`main` takes no commits.** When your work is done and verified, land it yourself, without asking, with
  `scripts/land.sh` from its worktree: it lands one branch at a time,
  rebases onto `main`, runs the gate (not for docs-only changes), fast-forwards `main` and prints
  `land: LANDED <sha> on main`. Then remove your worktree and branch; never leave either for the owner.
- Rebase onto `main`, never merge `main` into a branch. Never base work on another session's unlanded branch.
- Leave other sessions' branches, worktrees and issues to them. A developer or a different assistant can
  still be using a clean tree.
- Keep branch builds off the live server and away from the user's settings. Follow
  [GUI checks](process/gui-checks.md) before launching one. Only the owner installs or runs the release gate.
- Long form: [branches and worktrees](process/branches-and-worktrees.md), [landing](process/landing.md).

## Git hygiene

- Stage by path; never `git add -A` or `git add .`: other sessions share this repo.
- Read `git show --stat` after committing, and re-read `git status` before stating the tree's state.
- Never write "landed" without the sha `scripts/land.sh` printed; otherwise write "on a branch, not landed".
- Diff a branch with `git diff main...<branch>` (three dots).
- Never use a bare `git stash` or write git config. Both are shared across worktrees.

## Before you claim it

- Name the counts: "Passed: 29, Failed: 0", never "tests pass" or an exit code alone (a filter matching nothing exits 0).
- Show every new check failing once before trusting it to pass.
- After any rebase, rebuild and re-run the gate: a clean rebase is not a compiling tree.
- Call a failure pre-existing only if it reproduces at `git merge-base main HEAD`.
- A subagent's or another session's report is a claim: resolve its sha and re-run its check.
- Pair every "absent" or "handled" claim with the command that would have found it; with none, write NOT MEASURED.

## Who decides

- Take routine, reversible steps within the agreed scope and report what you did. Ask the owner about genuine
  design choices, spec changes, new dependencies and decisions that are hard to reverse.
- For each open choice, explain current behaviour, relevant comparisons and where each option fails.
  Recommend the best solution and state its cost. Offer a cheaper option when the cost warrants it.
  Evaluate an unbuilt proposal on its merits before treating it as a requirement.
- Only the owner pushes to GitHub, rewrites history, or changes repository settings.

## Writing a rule

- State the rule, not its story; the story goes in the commit message.
- Replace or tighten existing text before adding. A file at its size limit splits by task.
- Keep `AGENTS.md`, `CLAUDE.md` and this file within 10 KB together. Each other file under `docs/rules/` has 25 KB.
- Long form: [docs and rules](process/docs-and-rules.md).
