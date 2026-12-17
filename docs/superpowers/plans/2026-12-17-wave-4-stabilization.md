# Wave 4 · Stabilization implementation plan

**Scope** — 34 issues on the [initiative](../specs/2026-12-17-waves-4-6-design.md) snapshot.
Read its execution and review rules before starting a batch. This plan groups work by dependency.
Review each batch separately. Split independent changes into their own worktrees.

Account for 27 bugs and seven related issues. Ten bugs are in the first group, twelve in the next,
two need reproduction and three depend on platform or dependency checks. Start with reliable checks
alongside the downgrade design. Then prioritize blocked starts, crash recovery and ownership. Bring
forward cleanup only when a particular fix needs it. Investigations can run alongside unrelated batches.

At intake also check #306 for a blocking FIFO, #631 for excessive decode memory and #469 for stalled
agent processing. Their primary assignments remain in later waves unless the evidence warrants escalation.

## Preflight

- [ ] Check the preceding handoff, current main and open issues including comments. Reconcile renamed
      paths and already completed parts. Pre-rename issue text follows the [tracker rule](../../rules/process/tracker.md).
- [ ] Confirm the active batch and any owner decisions. Record the baseline, files, existing tests,
      adversarial cases and exclusions in the batch ledger. Use the initiative's worktree and review procedure.

## First

### Reliable checks

[#526](https://github.com/ben-page/witty/issues/526), [#630](https://github.com/ben-page/witty/issues/630),
[#704](https://github.com/ben-page/witty/issues/704)

- [ ] Make missing prerequisites explicit. Reproduce the D-Bus handshake race and allocation variance under
      load. Preserve the assertion that copying settings fails the test. Do not raise thresholds to hide
      flakes.

Use `git grep -n 'skipped:' -- crates/witty-pty crates/witty-platform` to relocate the three cases in #526.
Exercise absent HOME and environments where the permission assumptions fail. Ensure missing prerequisites
are visible to the runner. Start #630 with `a_flood_of_signals_never_costs_the_owner_change` and inspect the
fake bus before changing any timeout. For #704 compare `a_frame_does_not_copy_the_settings` alone and under
contention, then prove a deliberate settings copy is still caught.

### Downgrade and recovery

[#677](https://github.com/ben-page/witty/issues/677), [#678](https://github.com/ben-page/witty/issues/678)

- [ ] Decide how each store handles newer versions. Test downgrade, save and return to the newer binary before
      tackling #678. Inject failure of just the Recently Closed write and show the session remains
      recoverable.

Start with `close_tab_records_recently_closed_and_survives_restart` in `witty-server/tests/lifecycle.rs`
and the newer-format guards in persistence. Before changing formats, decide what to merge. Consider fresh
IDs for older Recently Closed entries, latest answer per consent question and latest complete client state.
Keep the original newer data intact. Reopen after a second restart and check for duplicates and lost sessions.
Decide the remaining partial-write risk in #678 after #677.

### Starting on an unavailable mount

[#701](https://github.com/ben-page/witty/issues/701), [#688](https://github.com/ben-page/witty/issues/688)

- [ ] Block a folder lookup in a controlled test. A second window must keep responding. Bound all start-time
      filesystem work, including launch itself. Preserve the rule that restore and reopen never silently use
      home. Record the real mount check separately.

Use `witty-server/tests/missing_folder.rs` for failed starts and
`a_stuck_folder_does_not_stop_other_terminals` for the blocked lookup. Compare a bounded probe with moving
launch off the router. A successful probe does not ensure launch will return. Test both stages, cancellation,
a delayed success and restored terminals. A live dead-mount check needs an appropriate test environment.

### Crash and upgrade ownership

[#670](https://github.com/ben-page/witty/issues/670), [#659](https://github.com/ben-page/witty/issues/659),
[#703](https://github.com/ben-page/witty/issues/703), [#695](https://github.com/ben-page/witty/issues/695)

- [ ] Design a bounded answer while exit is undecided. Exercise two simultaneous starters, a failed takeover
      thread, and tray and repository placement after abort. No live program should be stranded. Only item 2
      of #659 remains. Coordinate with #519 before any protocol change.

Use `apps/server/tests/orphans.rs`, `witty-server/tests/takeover/main.rs` and
`an_aborted_upgrade_leaves_the_old_server_working`. Hold the exit decision while another server asks for
orphans. Exercise both outcomes, a late answer and a second starter. Check that each live program has a
single owner. Agree on timeout bounds and where to refuse a move if the older build cannot open a window.

### Input and window ownership

[#691](https://github.com/ben-page/witty/issues/691), [#702](https://github.com/ben-page/witty/issues/702)

- [ ] Reproduce a preview change during key release and a terminal moving out and back between views. Permit
      the necessary release without broadening input rights. Check resize convergence without a resend loop.

Start with `witty-ui/src/app/preview_typing_tests.rs` and the server checks for shown terminals.
Switch previews between press and release. Verify an unrelated terminal cannot receive input.
For #702 detach and return before a view reaches the first window. Compare terminal size against the
window's last resize. Revisit the ADR-0060 limits on resize ordering and pending resizes at detach.

### Editor command handling

[#682](https://github.com/ben-page/witty/issues/682)

- [ ] Decide how to handle an expanded option in a shell template. Prefer rejecting ambiguous command strings.
      Show which existing configurations would change before enforcing it.

Locate the #629 checks with `git grep -n 'editor_template' -- crates`. Compare literal and expanded
options, wrappers, an ordinary editor and a script taking a path. Bring the compatibility examples in
#682 to the owner before rejecting settings that load today.

## Next

### Local and remote folder reporting

[#686](https://github.com/ben-page/witty/issues/686), [#710](https://github.com/ben-page/witty/issues/710),
[#714](https://github.com/ben-page/witty/issues/714), [#713](https://github.com/ben-page/witty/issues/713),
[#712](https://github.com/ben-page/witty/issues/712)

- [ ] Use a nested shell and a local shell without integration. Keep ambiguous paths disabled. Test shared OSC
      8 runs across host marks, unread bytes across upgrade and nonleader jobs. Coordinate with recovery
      before changing handoff. Keep process scans off the reader. #711 remains a separate policy choice.

Start with `witty-server/tests/elsewhere.rs` and `a_real_ssh_leaves_no_local_links`. For #686 and #710
combine nested shells, missing integration and delayed output. For #714 give sibling file runs the same
OSC 8 ID under different marks. Bound the mark lookup under the lock. For #713 pause a reader before
handoff and make the job exit with queued bytes. For #712 include group reuse and a later pipeline stage.
Decide what proves a return to local output before lifting either host or foreground checks.

### Local links and stalled opens

[#680](https://github.com/ben-page/witty/issues/680), [#681](https://github.com/ben-page/witty/issues/681),
[#706](https://github.com/ben-page/witty/issues/706)

- [ ] Keep later clicks and hovers responsive when a request stalls. A timed-out click must never open later.
      Then cover plain text and OSC 8 sandbox links to existing absolute local files with the same guards as
      file links. Keep remote, hosted and relative forms out. Serialize with the other link work.

Use `witty-core/src/links/resolve/tests.rs` and `witty-server/tests/elsewhere.rs` for #706. Include
a missing file and a remote row. For #680 and #681 block the file recheck, desktop lookup and executable
search independently. Release each after a second request finishes and verify no late open or stale pill.

### Shell history

[#55](https://github.com/ben-page/witty/issues/55)

- [ ] Exercise bash-preexec plus shared-history PROMPT_COMMAND. Compare recorded commands with what ran.
      Change the baseline only if the problem reproduces.

Locate the current fixture with `git grep -n PROMPT_COMMAND -- crates/witty-pty`. Use an isolated HOME
and history file. Compare baseline Bash with the extra hook and two writers. Distinguish an incorrect
record from documented duplicate suppression. Record any missing dependency.

### Menus, notices and close prompts

[#673](https://github.com/ben-page/witty/issues/673), [#679](https://github.com/ben-page/witty/issues/679),
[#694](https://github.com/ben-page/witty/issues/694)

- [ ] Propose that Escape only closes the menu. Preserve notices arriving together. Get the wording for
      closing another workspace right, including a busy Scratch Terminal. Check existing keyboard and
      selection behavior.

Use `witty-ui/src/app/close.rs`, `notice_expires` and the menu and activity selection tests. Cover keyboard
and pointer menus, a second Escape, two attach notices and one arriving later. Get owner agreement on notice
ordering and confirmation text for a busy scratch terminal alone and alongside another program.

### Names and notifications

[#689](https://github.com/ben-page/witty/issues/689), [#692](https://github.com/ben-page/witty/issues/692)

- [ ] Distinguish same-named clones with existing shortest unique path logic. Build accessible labels on
      changes. Confirm the invisible-character policy and preserve intended emoji and joiners.

Use `each_label_is_the_shortest_end_no_other_folder_has` for the two-clone case. Check tab changes and
removal of a clone. In `witty-tray/src/policy/text.rs` cover joiners surrounded by invisible characters,
variation selectors and emoji. Agree with the owner on the additional characters to remove.

## Investigate

### Selection identity

[#41](https://github.com/ben-page/witty/issues/41)

- [ ] Use the current VT engine and the latest comment. Reproduce soft wraps, scroll regions and reverse
      index. If stable line IDs are necessary, design with #314 before changing selection semantics.

Resolve a position before and after changing a soft wrap, scrolling a subregion and reverse indexing
at the top of each screen. Use the current `witty-vt/src/grid/history/tests` fixtures. Record which cases
still alias other text before proposing a representation change.

### Input methods

[#166](https://github.com/ben-page/witty/issues/166), [#500](https://github.com/ben-page/witty/issues/500)

- [ ] Try late composition events across focus changes in the pane and Overview. Require a real input-method
      check before choosing a timing guard. Carry macOS separately.

Start from `the_keyboard_moving_without_a_click_ends_the_composition` and the preview typing fixture.
Send delayed preedit and commit events, then a legitimate new composition. Protect both terminals from
misdelivery while preserving the first valid input after the switch.

## Conditional

### Platform checks

[#86](https://github.com/ben-page/witty/issues/86), [#336](https://github.com/ben-page/witty/issues/336),
[#574](https://github.com/ben-page/witty/issues/574)

- [ ] #86 already has a partial fix. Verify compositor fallback and wording. Check Option dead keys on macOS
      with #22. For GNOME use the approved helper-free design at `53bd978e0`. Keep the stock feature off. Record
      missing environments and unresolved dependency choices.

Read the latest #86 comment before testing an opaque surface. Preserve the two wording decisions.
For #336 check Option+e followed by e on macOS. For #574 follow the
[GNOME title design](../specs/2026-12-16-gnome-title-design.md), including the stalled helper checks.
The owner must review the dependency choice. Missing hardware or an unrun compositor check is an explicit
disposition, never a passing test.

## Exit review

Require a reliable full gate. For every bug record a landed fix and regression evidence, evidence
that the report is obsolete, or a disposition naming the remaining risk, decision or environment,
owner and next check. Do not carry a credible loss, system-wide hang or wrong-target problem into a
related refactor without explicit acceptance. Reassess new findings with the owner. An empty backlog
is unnecessary. Record which changes Wave 5 can safely begin.

- [ ] Check all primary assignments against the tracker and review the ledger with the owner.
- [ ] Follow the initiative's closeout procedure for the completed wave. Leave later plans intact.
