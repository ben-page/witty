# Wave 5 · Cleanup implementation plan

**Scope** — 30 issues on the [initiative](../specs/2026-12-17-waves-4-6-design.md) snapshot.
Read its execution and review rules before starting a batch. This plan groups work by dependency.
Review each batch separately. Split independent changes into their own worktrees.

Begin after Wave 4's exit review. Confirm that the behavior being protected is settled before
moving it. Start port contracts alongside unrelated test work. Finish the router split after server
work stabilizes. Leave widespread mechanical changes until the affected files stop moving.

## Preflight

- [ ] Check the preceding handoff, current main and open issues including comments. Reconcile renamed
      paths and already completed parts. Pre-rename issue text follows the [tracker rule](../../rules/process/tracker.md).
- [ ] Confirm the active batch and any owner decisions. Record the baseline, files, existing tests,
      adversarial cases and exclusions in the batch ledger. Use the initiative's worktree and review procedure.

## After stabilization

### Port contracts and keeper tests

[#445](https://github.com/ben-page/witty/issues/445), [#430](https://github.com/ben-page/witty/issues/430),
[#432](https://github.com/ben-page/witty/issues/432), [#433](https://github.com/ben-page/witty/issues/433),
[#502](https://github.com/ben-page/witty/issues/502), [#638](https://github.com/ben-page/witty/issues/638)

- [ ] Make adoption choices explicit, then exercise real and fake implementations against shared contracts.
      Remove overlap with #659. Check remaining keeper cases and adapter behavior before tidying code.

Start with `every_terminal_started_is_registered` in `witty-server/tests/keeper.rs` and
`witty-pty/tests/adopt.rs`. Check registration, refusal, exit and loss of the keeper using real and
scripted implementations. Prove that a missing adoption decision is caught. Agree on the contract scope
for #502 first. Drive a real Find or Watch in `witty-agents/tests/conformance.rs`. Keep behavioral changes
separate from #433's moves.

### Remaining platform and router work

[#306](https://github.com/ben-page/witty/issues/306), [#494](https://github.com/ben-page/witty/issues/494),
[#581](https://github.com/ben-page/witty/issues/581)

- [ ] Recheck only the PTY and FIFO items in #306. Escalate any reproduced hang to stabilization. Verify app
      boundaries, then split router dispatch and effects after recovery, startup and port changes settle.

Reconcile #306 with its comments. Cover environment wiring, scripted answers, interrupted reads,
exit logging and the home fallback. Check the private FIFO case without hanging the test process.
For #494 trace one application operation through its ports before moving ownership. For #581 compare
dispatch and effects in `witty-server/src/router.rs` against lifecycle, failed-start and takeover tests.
Keep the normal and abnormal ordering of effects. Schedule after the port work and Wave 4 server fixes.

### Test coverage and organization

[#268](https://github.com/ben-page/witty/issues/268), [#402](https://github.com/ben-page/witty/issues/402),
[#623](https://github.com/ben-page/witty/issues/623), [#596](https://github.com/ben-page/witty/issues/596),
[#597](https://github.com/ben-page/witty/issues/597), [#598](https://github.com/ben-page/witty/issues/598),
[#633](https://github.com/ben-page/witty/issues/633), [#637](https://github.com/ben-page/witty/issues/637),
[#167](https://github.com/ben-page/witty/issues/167), [#39](https://github.com/ben-page/witty/issues/39)

- [ ] Audit ignored tests, supply missing cases and share fixtures before splitting large files. Keep hand
      checks explicit. Extract unresolved behavior decisions from mixed issues.

Use `cargo test --locked --workspace -- --list` and the ignored list to find uncovered checks.
Compare test names and counts across moves, accounting for changed module paths. Recheck #402 with
`wc -l crates/witty-vt/src/grid/{history,reflow}/tests.rs crates/witty-render/src/pipeline/frame/tests.rs`.
At the planning base the two VT files were already 294 and 43 lines. The renderer file was still 692.
Inspect child modules before splitting again. For tab tests exercise empty first rows and a wrapped bottom
bar. Count resize messages on an activity toggle and exercise each reconnect fallback. Reconcile the
remaining owner questions on #39 and #167 before changing behavior.

### VT conformance

[#117](https://github.com/ben-page/witty/issues/117), [#255](https://github.com/ben-page/witty/issues/255),
[#358](https://github.com/ben-page/witty/issues/358), [#632](https://github.com/ben-page/witty/issues/632),
[#672](https://github.com/ben-page/witty/issues/672)

- [ ] Recheck differential leads against the current engine. Agree on seed-count changes before widening mode
      coverage. Escalate any confirmed correctness failure.

Use `tools/vt-diff/tests/conformance.rs` and `tools/vt-reference/tests/conformance.rs`. Replay any
difference with a minimal input and describe what the oracle can observe. Run `scripts/check-vt-reference.sh`
as well as the normal gate. Confirm fuzz seed changes with the owner before changing the mode distribution.
Prove the production call graph before restricting a helper to tests.

### Documentation and mechanical edits

[#446](https://github.com/ben-page/witty/issues/446), [#488](https://github.com/ben-page/witty/issues/488),
[#487](https://github.com/ben-page/witty/issues/487), [#489](https://github.com/ben-page/witty/issues/489),
[#498](https://github.com/ben-page/witty/issues/498), [#605](https://github.com/ben-page/witty/issues/605)

- [ ] Apply current retirement rules to #489. Review remaining ADR history decisions before editing. Remove
      obsolete plan IDs and redundant attributes after structural changes. Preserve historical quotes.

Check #489 against the current retirement rules. For #498 and #605 compare each accepted ADR to its
first accepted version, preserve verbatim replacement records and bring outstanding choices to the owner.
Locate test references before editing names. Check for script filters that depend on them. Confirm the
workspace lint applies to every affected target before removing an attribute. Separate moves and renames
from decisions or changes in behavior.

## Exit review

Compare the before and after test lists, ignored reasons and normal gate results. Confirm that
contract checks run against the implementations they cover. Reconcile partial issues and unresolved
owner decisions. Return newly demonstrated defects to stabilization. Select a clean baseline for Wave 6
only after reviewing any changes to performance fixtures or tooling.

- [ ] Check all primary assignments against the tracker and review the ledger with the owner.
- [ ] Follow the initiative's closeout procedure for the completed wave. Leave later plans intact.
