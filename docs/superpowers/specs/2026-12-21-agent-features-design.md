# Finish v2 and support agent workflows

The scope is [product spec sections 8 and 9](2026-12-04-agent-terminal-design.md#8-version-2--worktree-and-agent-conveniences),
the [engine inventory's v2 tier](../../engineering/vt-inventory.md) and the parts of §11 required to run
terminal agents. Build the approved media previews (#155) first, followed by inline graphics (#56).
This is feature work, separate from the performance campaign. The order below is a recommendation.
Confirm changes to defaults and new dependencies with the owner. Hook installation requires user consent.

## What a user should be able to do

1. Point at a screenshot path to inspect it, drop files into the right terminal, and see a diagram a program
   draws directly in its output. Each must work on its own. A path, an image on the system clipboard and an
   image transmitted by a terminal program are three different inputs.
2. Run several agents in separate worktrees. Find the one waiting for input, see progress without losing a
   permission prompt, inspect a failing command, and review changes in the right checkout.
3. Navigate and arrange panes without restarting sessions. Use the keyboard or a screen reader, keep a
   reusable layout and recover after a restart without silently rerunning commands.
4. Start and supervise another agent through an opted-in profile. A human retains control over permissions.
   Scripts can run commands, request actions and observe events through documented local interfaces.

## Work order

| Plan and suggested worktree | Coverage | Dependencies |
|---|---|---|
| [Media previews](../plans/2026-12-21-media-previews.md) · `media-previews` | #155, [approved design](2026-12-09-previews-design.md) | First, per the preview decision |
| [Inline images](../plans/2026-12-21-inline-images.md) · `inline-images` | #56, geometry, placement, transport, rendering | Independent of local file access |
| [Agent input and output](../plans/2026-12-21-agent-io.md) · `agent-io` | #62, #63, #65, #66, #67, #69, #105, #709, #743, #748 | Use prompt boundaries before accessible prompt navigation |
| [Terminal compatibility](../plans/2026-12-21-terminal-compatibility.md) · `terminal-compatibility` | v2 inventory, #68, #61 verification | Coordinate image and theme queries with the same reply policy |
| [Workspaces and panes](../plans/2026-12-21-workspaces-panes.md) · `workspaces-panes` | #19, #35, #64 | Decide layout semantics before persistence and broadcast |
| [Agent and CLI control](../plans/2026-12-21-agent-control.md) · `agent-control` | #136, CLI part of #19 | Resolve [draft](2026-12-08-agent-control-design.md) and proposed ADR-0022 before implementation |

Read in order. For a task that needs another plan's output, verify the prerequisite on main. Serialize
changes to the protocol, terminal model and shared UI. A pending design choice holds only its dependants.
Use the [planning and retirement rules](../../rules/process/specs-and-plans.md) as each plan finishes.

## Starting a fresh session

Use the first unfinished row above, or name a row whose prerequisites are ready. Give the session this prompt.

> Read `AGENTS.md`, `docs/engineering/standards.md` and
> `docs/superpowers/specs/2026-12-21-agent-features-design.md`. Execute the selected plan linked in Work
> order. Check its prerequisites against main and the tracker. Before editing run `scripts/new-worktree.sh`
> with the name beside that plan and work in the printed path. Follow the checks below and in the plan.
> Record rulings, alternatives and verification counts. Update the user and engineering docs, reconcile
> issues and retire the completed plan. Run `scripts/check.sh` for code and land with `scripts/land.sh`.
> Verify the SHA, remove your worktree and branch, and report any remaining decisions and manual checks.

## Scope checks

Use `gh issue list --milestone v2 --state all`, repeat for v3, and read the bodies and comments of
the named issues including #155. At `74958e4ff` the following are starting points to verify.

- #19 covers several independent features. Restore already has a held-command dialog. Git tabs already
  show changed files and offer reviewed worktree creation and removal. Promote Pane to Tab already
  detaches a split. Check [workspaces](../../user/workspaces.md), [keyboard](../../user/keyboard.md)
  and the tests named in the workspace plan before allocating work.
- #61 and file links underpin previews. #67 remains open despite implemented paste checks. Retain each
  behavior and reconcile outstanding acceptance criteria. A closed issue alone cannot prove coverage.
- #20 includes agent adapters. Start with [the supported agents](../../user/agents.md) and a generic
  OSC 7501 program. For each, record version or fixture, launch method, observed behavior, expected result
  and evidence. Include keyboard and multiline input, a screenshot attachment, status, progress, attention,
  title, activity source, restore, and a program displaying an image in the same terminal. Distinguish
  agent-native behavior from capabilities exercised only by a helper. Record unsupported and untested
  cases separately. Use hand-written samples, never real session data.
- Pull another v3 item into this effort only for a reproducible missing agent operation. Record the
  agent and version, smallest example, existing fallback, missing behavior, issue and acceptance test.
  Seek an owner ruling on scope changes. A dedicated adapter can address a verified gap without the
  plugin host. Command blocks (#115) need a separate case beyond navigating a command and copying output.
  The same test applies to triggers (#70), SSH integration (#71), appearance (#72), cursor trails (#73),
  tmux control (#74) and the remaining plugin, context and setup work (#20). Leave those choices open.

## Before and after each plan

- Read `AGENTS.md`, [engineering standards](../../engineering/standards.md), the applicable ADRs and
  [tracker rules](../../rules/process/tracker.md). Check main, issue comments, prerequisites, module names,
  pinned libraries and existing fixtures before editing. Use a fresh sibling worktree. Check any open
  blocker against actual code and its owner decision. Have the owner choose a mockup for new UI. Present
  unresolved choices with current behavior, alternatives, failure cases, cost and a recommendation.
- Work in independently compiling increments. For every behavior start with a failing test, record its
  failure and the passing rerun. Keep a ledger of decisions, remaining limits, test counts and manual
  checks. For engine changes follow [the corpus rules](../../engineering/witty-vt/principles.md).
  For wire changes follow ADR-0012 and ADR-0029, check caps and golden messages, and distinguish the
  separate upgrade contract (ADR-0055, #519 before any takeover version bump).
- Update the guide, engineering record and issue coverage. Use [isolated GUI checks](../../rules/process/gui-checks.md)
  for desktop evidence. Run `scripts/check.sh` for code. Review the diff against the requirements and
  tests, use `scripts/land.sh` and verify its SHA before cleanup. Retire completed plans and remove their
  live links. Keep shared issues open until every part is reconciled. At phase close repeat the agent
  scenarios across plans, including reattachment and upgrade, and retire this design.
