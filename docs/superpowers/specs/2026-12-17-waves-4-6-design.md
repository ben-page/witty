# Witty stabilization, cleanup and performance

**Approved scope · 17 December 2026**. The rename finished on `main` at `4f197c92d`.
The refreshed [Witty tracker](https://github.com/ben-page/witty/issues) had 179 open issues.
Each has one primary assignment below or in a wave plan. This snapshot records scope and order.
Use the live issues and their comments for status. Planning approval leaves the decisions in each batch open.

| Stage | Issues | Exit |
|---|---:|---|
| Wave 4 · Stabilization | 34 | Review all 27 bugs and seven related issues, with a reliable gate |
| Wave 5 · Cleanup | 30 | Contract and regression checks cover the reorganized code |
| [Wave 6 · Performance](../plans/2026-12-17-wave-6-performance.md) | 36 | One overnight baseline, then changes justified by repeatable measurements |
| Separate work | 79 | 61 product items, 11 manual checks and 7 release or upstream items |

Read the retired Wave 4 plan with
`git show 73c4cae25:docs/superpowers/plans/2026-12-17-wave-4-stabilization.md`.

Read the retired Wave 5 plan with
`git show fd27ce03c:docs/superpowers/plans/2026-12-17-wave-5-cleanup.md`.

## Running a batch

A wave sets the order. A batch groups related issues and may need several independent changes.
Start a batch only after the preceding wave's exit review. Read `CLAUDE.md`, the rules index, engineering
standards and applicable ADRs. Follow the tracker rule for pre-rename names. Use a new sibling worktree
from current local main for each independent change. For example, run `scripts/new-worktree.sh gate-reliability`
and use the absolute directory it prints. Never build on another session's unlanded branch.

1. Refresh the issue list with `gh issue list --repo ben-page/witty --state open --limit 1000`.
   For each item read `gh issue view N --repo ben-page/witty --json state,body,comments,labels`.
   Check the latest rulings and the code. Record the base, exact reproduction, existing coverage and
   outstanding parts. Give an obsolete report a disposition with evidence. Respect existing blockers.
2. Use at most two independent sessions at once. Serialize shared router, protocol, link or UI work.
   Coordinate with packaging and site if active. Reserve full gates and performance runs to avoid contention.
   Begin with a green `scripts/check.sh`. If it fails, reproduce at the base before attributing the cause.
3. For each change, name the relevant files and test fixtures after preflight. Resolve owner choices first.
   Keep each compile unit building. Demonstrate the regression or missing guarantee before fixing it.
   For new tests of existing behavior, introduce a deliberate fault, show the failure, then restore the code.
   Keep a ledger of decisions, alternatives, costs, checks, counts, ignored tests and unmeasured cases.
4. Include a related discovery when it takes about half a day or less and needs no new owner decision.
   Track other findings separately. Immediately review credible loss, stalls or wrong-target risks.
   Reassess the order of affected work without automatically extending every other batch.
5. Run the required gate before committing. Follow the worktree and landing rules. Rebase before final
   review, inspect overlapping changes, rebuild and rerun the gate. Review the whole diff against main.
   Get owner review before landing. Only the owner pushes.
6. After `scripts/land.sh` confirms the SHA, update the covered issues with evidence and remaining limits.
   Remove the merged worktree and branch. A batch finishing does not retire a whole wave. At the wave exit
   reconcile every assigned issue, move durable decisions into their proper homes, remove live links and
   retire its plan per the [retirement rules](../../rules/process/specs-and-plans.md). Retire this design
   after all three waves finish.

## Earlier decisions retained

Waves 1–3 are historical. The final handoffs include server leftovers at `a0c43a48c`, X11 at `e86f87854`
and SSH paths at `6c59ba98a`. The GNOME design landed at `53bd978e0`. Its implementation remains open.
The old cleanup list moves #526 forward. #479 and #588 are closed. Keep the PTY and platform remainder
of #306 and follow the new UI measurement issues #697 and #698. Keep #591 as separate design work.
One overnight campaign still covers the three deferred release-gate parts. Rebuild the old E1–E6
optimization order from its results. The old orchestration prompts and unfinished counts are superseded.

## Work outside these waves

Packaging and site have their own plans. Pair related manual checks with implementation work where possible.
A request for a product change stays separate even if a bug fix touches the same code. The policy in #711
can inform #710, and #314 can inform #41, without committing to either feature.

### Desktop and device checks

Pair with relevant fixes when a suitable machine is available. Record the environment and outcome. Never count
an unrun hand check as a pass.

#132 #409 #496 #514 #527 #533 #562 #613 #643 #664 #707

### Release and upstream dependencies

Keep packaging and site independent. #77 belongs to packaging. Review #519 at the first takeover protocol bump.
Recheck platform and upstream version conditions before enabling changes.

#33 #77 #277 #492 #519 #564 #642

### Product backlog

Keep separate from the bug initiative. Review independently before scheduling.

#19 #20 #21 #22 #35 #36 #37 #46 #56 #62 #63 #64 #65 #66 #67 #68 #69 #70 #71 #72 #73 #74 #82 #83 #96 #105 #115
#118 #133 #134 #135 #136 #137 #153 #155 #164 #170 #171 #284 #294 #314 #354 #366 #405 #425 #426 #435 #443 #532
#541 #563 #591 #594 #662 #683 #685 #690 #693 #705 #709 #711
