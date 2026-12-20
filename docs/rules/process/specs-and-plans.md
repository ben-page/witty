# Specs and plans

Read when: writing, executing, amending or retiring a spec or plan.

## Writing

- **Write specs in `docs/superpowers/specs/YYYY-MM-DD-<topic>-design.md` and plans in
  `docs/superpowers/plans/YYYY-MM-DD-<name>.md`, in a worktree, and land them with `scripts/land.sh`.**
- **Treat a decision in a plan as the author's and a claim about the code or a library as a finding to verify before
  acting.** Why: the plan was written before the code existed, and is read after it moved.
- **Where a plan depends on a fact that could change, write the step that finds it out, not the fact.** ("Task 1
  checks which API shape the crate exposes" survives a version bump; "the crate exposes X" doesn't.)
- **Run a pre-flight scan of the plan's claims against the repo and the pinned crate versions before Task 1.**
- **Hand an implementer the requirement plus adversarial test cases, never a pattern to copy.** Why: a transcribed
  pattern carries its author's blind spots into the code and its tests.
- **Name the state each new test needs and the existing test that already builds it; never prescribe tests by shape.**
- **Group tasks by compile unit: two tasks that can't each leave a building tree are one task.**
- **Give each deferred item in a spec its issue number, not "record this as deferred".** Why: items with a named
  destination get filed; the others are lost when the spec retires.
- **Number ADRs at merge time: take the next free number in `docs/adr/` when the branch lands.** Why: plans written
  in parallel all see the same "next" number.

## Handing off plans

- **Land approved planning docs and hand off each plan for a fresh session in its own worktree.** Give the
  owner a ready-to-use prompt with the plan and spec paths, worktree name, prerequisites, checks, rulings to
  record and instructions to land and clean up. Point implementers and reviewers to the engineering standards.
- **When coordinating parallel work, run at most two independent sessions at once unless the owner agrees
  otherwise.** This includes plan writers. Choose work that rarely touches the same files. Run serially if
  resource limits or contention make checks unreliable.
- **Encode every landing condition in unattended workflows.** Check the plan and roadmap as well as the
  dependency list. Retry transient network failures after a delay. If a prerequisite failed or was skipped,
  block the dependent landing and report the branch's status.

## Executing

- **Execute a plan in its own worktree; keep a ledger of rulings (deviations from the plan, with the reason and the
  cost if wrong) and report them when the plan ends.**
- **Finish small, closely related follow-ups with the plan.** Include findings from its named issues, changed
  modules and reviews when each takes about half a day or less and fits the agreed scope. [Track](tracker.md)
  and recommend larger items and anything that needs a decision, new design, manual check, upstream post or
  files another session is changing. Keep required landing checks in force.
- **Rebase before a plan's closing task, not inside it, and look for another plan that touched the same files.** Why:
  parallel plans collide in the files every plan edits last (`CLAUDE.md`, the standards, the results).

## Retiring

- **When a plan's work lands, retire the plan in the same session, and its spec once every plan of it has landed:
  what shipped becomes rules, every claim about the future becomes an issue, and the file is deleted; nothing else
  carries over, and nothing is archived.** Why: the context is already loaded, a retirement drops the future half by
  default, and git keeps the file. Homes for what shipped: the standards, `docs/engineering/`, a new ADR,
  `docs/user/`, the product spec, a crate's module doc.
- **Retire only your own: a plan you executed and landed, or one the owner asks you to retire.**
- **Walk the document section by section; never summarize from memory.** Why: the failure is judging a section
  "already covered" without opening the destination. The categories, in the order they get lost:
  1. **Conditional or gated items** ("before X, do Y", "if this ever changes", "when Windows lands"): one issue each,
     with the condition and the checklist. A control inert until its condition flips is still an item.
  2. **Designed but unbuilt** interfaces and flows: an issue only when the work still has merit on its own; otherwise
     it goes with the document. A stub or an enum variant shipping is not the design surviving.
  3. **Settled decisions the implementation reversed or narrowed:** record what shipped, from the plan's rulings and
     the later plans' deviations, not what the plan intended.
  4. **Non-goals and scope boundaries:** an owner's "never" goes into the product spec or an ADR as a Rejected line;
     a "not now" or a "not in v1" list is one issue per item that still has merit.
  5. **Deferred work proper:** unbuilt features, follow-ups, owner checks still pending, gates not run.
- **Before the retiring commit lands, bring the owner every boundary the author set without a ruling, once, each with
  what Witty does, what xterm and modern terminals do, where each choice fails, and the recommended solution and its
  cost.** Why: an unbuilt design is not an argument, and xterm is a reference, not a ruling.
- **Put a claim's limit in the same sentence as the claim, never only in an issue.** Why: the sentence survives and
  the caveat doesn't, and an open question becomes false assurance.
- **Send an effort's agent memory to the same homes at retiring time, then delete the memory.**
- **De-link before deleting: `git grep -n <filename>` over the whole tree, and turn each live hit into the rule it
  relied on or plain text naming `git show <sha>:<path>`.** Bound: accepted ADR bodies (outside a revision), specs and the spike results
  are records and stay as written, with the plan paths they name (`git log --diff-filter=D --oneline -- <path>`
  recovers the file).
- **Never cite a plan-local id (`D12`, `R22`, `Task 9`, "plan 04") in code or a live doc; write the rule, or the ADR
  number.** Why: plans reuse ids with different meanings, and the plan is deleted.
- **Close a retirement by reading each destination back: grep it for a distinctive run of the text you placed, and
  `gh issue view` each issue you filed.** Why: a diff shows the lines written, not the ones that were due.
- **Name each retired file and the sha that holds its last version in the retiring commit message.** Why: recovery is
  then one `git show`.
