# Workspace End Switches Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When a workspace ends while a window in switcher or single window mode shows it, however it ends (`exit`
in its last terminal, its last tab or pane closed, End Workspace, its last tab dropped on another window), the window
stays open and shows the most recently detached workspace; it closes only when none is detached.

**Architecture:**
- **The core reports, the router decides.** `Model::retire_if_empty` (`crates/jetty-core/src/lifecycle.rs`), the one
  place a workspace is declared over, stops emitting `Effect::CloseWindow(w)` and emits
  `Effect::WorkspaceEnded { workspace, window }` for the window that showed it. `jetty-core` stays ignorant of window
  modes. `quit_all` and `end_for_restart` keep `CloseWindow`.
- **The router's handler is an attach, not a swap.** When the effect arrives the model already shows nothing in the
  window, so `Router::switch_workspace` cannot run (`Model::switch_window` needs a current workspace), and
  `Router::attach_empty_window` refuses it (it accepts only `Role::EmptyWindow`; this connection is still
  `Role::Window`, holding the ended workspace's `Shows`). The handler takes the model step an empty window takes
  (`Model::attach_window_to(w, d)`) and the connection step `switch_workspace` takes (the `Shows` now names `d`; a
  drop pending from the window is cancelled); the queued `WorkspaceChanged(d)` then sends the view through
  `Router::refresh`, which resets the connection's terminal sets. It does not call `window_attached`: that tells the
  tray helper a window attached and re-sends what this open window already has.
- **End Workspace goes through the same effect:** `Router::end_workspace` drops its switch-before-ending.
- **The client needs no protocol change.** The server already switches windows without their asking (End Workspace
  from another window's Overview, `Router::deliver` following a placed tab, the tray in single window mode), and
  `ClientApp::set_workspace` takes a view of any workspace (`Mirror::set_workspace` reports `workspace_changed`; the
  switcher, the title and the Overview follow). Task 4 pins the one case not yet tested: a view of another workspace
  arriving after every terminal the window showed has ended.

**Tech Stack:** Rust (edition 2024, pinned toolchain); `jetty-core`, `jetty-server` (`RouterHarness`, scripted
terminals), `jetty-protocol` (doc only), `jetty-ui` (one test, one doc comment). No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-13-tabs-menus-and-full-settings-design.md`, item 7 and its "Approaches"
(this is its suggested plan 1 of 5). Approved; its decisions are not reopened. **Binding:**
`docs/engineering/standards.md` §1.1 (core is pure), §3 (server tests on scripted terminals, no quiet-window waits),
§4; ADR-0006 (vocabulary); ADR-0014 and ADR-0031 (what Task 3 revises and keeps).

## Owner decisions taken by this plan

| Decision | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|
| The new effect's shape | `Effect::WorkspaceEnded { workspace: WorkspaceId, window: WindowId }`, emitted only when the workspace was shown. A detached workspace that ends emits neither it nor `CloseWindow`, as today. | `window: Option<WindowId>` on every retirement: the router matches a case that needs nothing. |
| The router's path (spec: "the builder checks which path fits") | The attach described under Architecture, in a new `Router::workspace_ended` in `router/end_workspace.rs`. | Reuse `attach_empty_window`: needs the connection's role faked to `EmptyWindow` first, and its `window_attached` re-sends lists and pokes the tray helper. |
| Which workspace | `Model::detached().last()`, the list's most recently detached (a restored "recovered" workspace sits where restore placed it). A workspace another window shows is never taken. | Pick by `detached_at`: a second notion of "most recent" beside the list the model keeps. |
| A notice on the switch | None, as End Workspace's switch has none today. Related: #183. | A notice per switch: copy the owner has not seen. |
| A window whose connection is gone or marked overflowed | It takes no workspace (`close_window`, a no-op for it); the detached list is unchanged. | Attaching to it leaves the workspace shown in no window but missing from the detached list (model invariant 1 holds, the user loses it until the connection is let go). |
| Compile units | Task 2 adds the effect with a router arm that closes the window (today's behaviour), so the tree builds and every server test still passes; Task 3 makes the router decide. | One task across both crates: a larger review with two kinds of change. |
| ADR | A new ADR records the boundary (core reports, router decides) and its Rejected alternatives, which the spec holds only until it retires; ADR-0014's drop sentence is revised in place (`docs/rules/process/docs-and-rules.md`). | No ADR: the next session that wants to "teach the core window modes" finds no Rejected line. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh workspace-end-switches`. Never commit on `main`; never base
  work on another session's unlanded branch.
- Standards §1: `jetty-core` stays pure and knows nothing of window modes.
- Other `CloseWindow` sources (`quit_all`, `end_for_restart`) stay as they are. Non-goal: changing what End Workspace,
  Quit, or a window in plain window mode do.
- TDD: every new test is seen failing once before it is trusted. A test that pins behaviour already present is seen
  failing by a temporary mutation, named in its step, then reverted.
- Server tests run on scripted terminals (`TestServer::scripted`, `RouterHarness`); a terminal's `exit` is
  `TerminalScript::exit(Some(0))`, not a real shell. Wait on state or a `Sync`, never on time.
- Conventional Commits scoped by crate; stage by path (never `git add -A`); commits as
  `Ben Page <744035+ben-page@users.noreply.github.com>` (check `git log -1 --format='%an <%ae>'` after the first).
  Every fixing commit says `Refs #<bug>`; Task 3's says `Fixes #<bug>` (the issue Task 1 files).
- Counts, never "tests pass": per crate, `cargo test --locked -p <crate> 2>&1 | awk '/^test result:/{p+=$4;f+=$6}
  END{print "Passed: "p", Failed: "f}'`.
- Keep a ledger of rulings (each deviation, its reason, the cost if wrong) and report it at the end; it feeds the
  retirement in Task 5.
- Vocabulary: window, workspace, tab, terminal, session (ADR-0006). User docs say "switcher mode" and "single window
  mode".

## Review Focus

1. **The window's stale terminal sets.** Between the model change and `refresh`, the connection still lists the ended
   (or moved) terminals. After the switch, input from the window to a terminal it no longer shows is dropped, and to
   the new workspace's terminal it arrives. *Task 3: the claimed-drop test types from both windows.*
2. **A connection that is gone or marked overflowed** takes no workspace; the detached list is unchanged. *Task 3:
   `a_marked_window_whose_workspace_ends_takes_no_workspace`.*
3. **A workspace another window shows is never taken**; with nothing detached the window closes and the other window
   keeps its own. *Task 3: `a_switching_window_closes_when_its_workspace_ends_with_nothing_detached`.*
4. **End Workspace from another window** switches the window that showed the workspace, not the requester. *Task 3:
   `every_way_a_workspace_ends_switches_the_window`, its "from window 4" case.*
5. **The workspace list after the switch:** the ended workspace is gone and the shown one is marked shown, in the
   switched window's own list. *Task 3: an assertion in the first harness test.*

---

## Task 1: Pre-flight

- [ ] Create the worktree. Stop unless the spec and this plan are on `main`:
      `git show main:docs/superpowers/plans/2026-12-13-workspace-end-switches.md | head -1` and the same for the spec.
- [ ] Run `scripts/check.sh 2>&1 | tee "${TMPDIR:-/tmp}/wes-check-base.log"`; stop if `${PIPESTATUS[0]}` is not 0.
      Record the workspace counts (the awk above over the log) and each of `jetty-core`, `jetty-server`, `jetty-ui`.
- [ ] Verify each claim this plan relies on; record each answer in the ledger and adapt the tasks to any that moved:
  - `git grep -n "retire_if_empty(" crates/jetty-core/src`: the definition in `lifecycle.rs`, and callers `end_one`
    (`lifecycle.rs`) and `move_tab_to_workspace` (`lifecycle/windows.rs`). Any other caller gets a case in Task 2's
    table test.
  - `git grep -n "CloseWindow" crates/jetty-core/src crates/jetty-server/src`: emitted by `retire_if_empty`,
    `quit_all`, `end_for_restart`; consumed only by `Router::apply` (`Effect::CloseWindow(w) => self.close_window(w)`).
  - `git grep -n "Effect::" -- crates apps tools ':!crates/jetty-core'`: the only exhaustive match on
    `jetty_core::Effect` is `Router::apply` (`crates/jetty-ui` has an Overview `Effect` of its own).
  - Every path that can empty a workspace calls `retire_if_empty`: `git grep -n "tabs.remove\|tabs = \|tabs.clear"
    crates/jetty-core/src`; `move_terminal_to_workspace` refuses a workspace's only terminal (`alone_in`) and
    `move_tab_to` its only tab.
  - `crates/jetty-server/src/router/end_workspace.rs` still switches a switching window before
    `Model::end_workspace`; `attach_empty_window` (`router/observers.rs`) still refuses any role but `EmptyWindow`;
    `set_client_workspace` (`router/workspaces.rs`) is still private.
  - `WindowModeView::switches` (`crates/jetty-protocol/src/messages/views.rs`) is what the router reads from
    `Connection::prefs.window_mode`. (The spec says `WindowMode::switches`, `jetty-config`'s twin.)
  - `RouterHarness` (`router/test_support.rs`) still offers `new`, `attach`, `from`, `tick`, `sent`, `terminal`, and
    its `r` field; `Router::apply` and `Connections::mark_overflowed` are reachable from a `router` child module;
    `Connections::shows` returns `None` for a connection marked overflowed (it goes through `Connections::get`).
  - ADR-0014's Decision still holds the sentence Task 3 quotes ("A source's only tab, dropped on another window, moves
    there and the source window closes …").
- [ ] File the bug unless one exists (`gh issue list --state all --search "workspace ends window closes"`):
      `gh issue create --label bug --title "A window in switcher or single window mode closes when its workspace ends,
      though another workspace is detached"`, body: the steps (single window mode; a second workspace detached; type
      `exit` in the window's last tab: the window closes; the same for closing the last tab or pane and for dropping
      the only tab on another window), what should happen (the window shows the workspace detached most recently, and
      closes only when none is), and that the fix is planned in `2026-12-13-workspace-end-switches.md` (no link).
      Record the number as `#<bug>`.

## Task 2: The core reports a workspace that ended in a window

**Files:**
- Modify: `crates/jetty-core/src/lifecycle.rs` (`Effect`, `retire_if_empty` and its doc, the tests that assert
  `CloseWindow` from a retiring path), `crates/jetty-core/src/lifecycle/windows.rs` (`move_tab_to_workspace` doc,
  its tests), `crates/jetty-core/src/lifecycle/end.rs` (doc, tests, the new table test),
  `crates/jetty-core/src/lifecycle/scratch.rs` and `crates/jetty-core/src/lifecycle/restore/tests.rs` (tests).
- Modify: `crates/jetty-server/src/router.rs` (one match arm in `apply`).

**Interfaces:**
- Produces: `Effect::WorkspaceEnded { workspace: WorkspaceId, window: WindowId }`, doc: workspace `workspace` ran out
  of tabs and was removed while window `window` showed it; the model now shows nothing in `window`; the adapter
  decides whether `window` shows another workspace or closes. `Effect::CloseWindow` doc: closes a window because
  everything ends (Quit and End Everything, a restart's end).
- Contract the router relies on (pinned below): after `WorkspaceEnded { window: w, .. }`,
  `Model::attach_window_to(w, d)` succeeds for any detached `d`.

- [ ] **Step 1: Write the failing tests** in `lifecycle/end.rs`'s tests.
  - `every_way_a_workspace_ends_reports_its_window_and_closes_none`, table-driven over: `terminal_exited(t)`,
    `close_terminal(t)` (the last pane), `close_tab(b, tab)`, `end_workspace(b)`, and
    `move_tab_to_workspace(b, tab, a, None, now)`, each with and without a scratch terminal in `b`
    (`toggle_scratch(b, None)`). State: `two_windows()` (`a` in `w(1)` with two tabs, `b` in `w(2)` with one), then
    `attach_window(w(3))` and `detach_window(w(3), now)` for a detached `d` (as
    `attach_refuses_a_window_that_already_shows_a_workspace` in `lifecycle/windows.rs` builds it). Assert per
    case: exactly one `Effect::WorkspaceEnded { workspace: b, window: w(2) }`; no `Effect::CloseWindow(_)`;
    `m.workspace(b).is_none()`; `m.detached() == [d]`; then `m.attach_window_to(w(2), d).is_some()` and
    `m.workspace(d).unwrap().shown_in == Some(w(2))`.
  - Convert every retiring-path assertion that `git grep -n "CloseWindow" crates/jetty-core/src` finds
    (`closing_last_terminal_closes_window_and_removes_workspace`, `moving_the_last_tab_retires_the_source`,
    `moving_the_last_tab_ends_the_sources_scratch_and_saves_its_record`, `end_workspace_ends_every_terminal_once`,
    `closing_last_tab_ends_the_scratch_too`) to expect `WorkspaceEnded` and no `CloseWindow`; rename a test whose
    name says the window closes (`closing_last_terminal_reports_the_workspace_ended_in_its_window`).
  - Where a test asserts no `CloseWindow` for a detached or surviving workspace
    (`closing_terminal_in_detached_workspace_does_not_close_a_window`, `end_detached_workspace_closes_no_window`,
    `end_workspace_leaves_other_workspaces_alone`, `scratch_exit_clears_it_and_next_toggle_starts_fresh`), also assert
    no `WorkspaceEnded`.
  - `quit_all_kills_every_terminal_and_records_sessions` and `end_for_restart_records_nothing_and_ends_everything`
    (`lifecycle/restore/tests.rs`) keep their `CloseWindow` assertions and gain: no `WorkspaceEnded`.
- [ ] **Step 2: Run** `cargo test --locked -p jetty-core lifecycle`. Expected: does not compile
      (`no variant named WorkspaceEnded`).
- [ ] **Step 3: Implement.** Add the variant; `retire_if_empty` pushes `WorkspaceEnded { workspace: ws, window: w }`
      where it pushed `CloseWindow(w)`. Rewrite the docs that say the window closes (`retire_if_empty`,
      `move_tab_to_workspace`'s "(its window closes)", `end_workspace`'s "(the router first switches …)") to say the
      workspace's end is reported for its window. In `Router::apply` add
      `Effect::WorkspaceEnded { window, .. } => self.close_window(window)`, today's behaviour.
- [ ] **Step 4: Run** `cargo test --locked -p jetty-core` and `cargo test --locked -p jetty-server`; both with
      `Failed: 0`, the server count equal to Task 1's (nothing a user sees changed).
- [ ] **Step 5: Commit** `refactor(jetty-core): a workspace that ends reports the window that showed it` (`Refs #<bug>`),
      staging the files above by path.

## Task 3: The router keeps a switching window open

**Files:**
- Modify: `crates/jetty-server/src/router/end_workspace.rs` (module doc, `end_workspace`, new `workspace_ended`,
  `#[cfg(test)] mod tests;`), `crates/jetty-server/src/router.rs` (the arm), `crates/jetty-server/src/router/workspaces.rs`
  (`set_client_workspace` becomes `pub(super)`).
- Create: `crates/jetty-server/src/router/end_workspace/tests.rs`.
- Test: `crates/jetty-server/src/router/windows/tests.rs`, `crates/jetty-server/tests/workspaces.rs`.
- Docs: `crates/jetty-protocol/src/messages/server.rs` (`WindowClosed`'s doc), `docs/user/workspaces.md`,
  `docs/adr/0014-one-client-process-per-window.md`, new
  `docs/adr/NNNN-a-workspace-that-ends-leaves-a-switching-window-showing-another.md` (number at merge time: the next
  free one in `docs/adr/` when the branch lands).

**Interfaces:**
- Consumes: `Effect::WorkspaceEnded` (Task 2); `Model::{detached, attach_window_to}`; `Router::{close_window,
  cancel_drop_from, set_client_workspace}`; `Connections::shows` (`None` for a gone or marked connection) and
  `Connection::prefs.window_mode.switches()`.
- Produces: `Router::workspace_ended(&mut self, window: WindowId, workspace: WorkspaceId) -> Vec<Effect>`: when
  `window`'s connection shows a workspace and its mode switches, and `Model::detached()` has a last entry `d` that
  `attach_window_to(window, d)` accepts, the connection's `Shows` names `d`, a drop pending from `window` is
  cancelled, an info line is logged (window, ended workspace, shown workspace), and the attach's effects are returned;
  otherwise `close_window(window)` and no effects. `apply` queues what it returns:
  `Effect::WorkspaceEnded { workspace, window } => queue.extend(self.workspace_ended(window, workspace))`.
- `Router::end_workspace` keeps its unknown-id return, its log line and `observe_cwds`, then applies
  `Model::end_workspace`; it no longer switches first.

- [ ] **Step 1: Write the failing tests.**
  `router/end_workspace/tests.rs` (module doc: what a window does when its workspace ends, at a fake `now`). Build
  the state as `windows/tests.rs::harness` does (`RouterHarness::new(config())`, `next_poll` pushed out, windows
  attached with `AttachTo::Default`, `sent` drained): windows 1 to 4 attach first (`A` with one tab, `D1`, `D2`, `K`;
  an `AttachTo::Default` after a detach would take the detached workspace), then windows 2 and 3 send
  `ClientMsg::Detach` in that order, so `detached() == [D1, D2]`; window 4 stays and shows `K`. Window
  1's mode is sent as `ClientMsg::SetPrefs(ClientPrefs { window_mode, auto_workspace_per_repo: false })`. A terminal
  exits with `h.terminal(t).exit(Some(0))` and `h.tick(..)` (as `paced_refresh/tests.rs` does).
  - `a_switching_window_whose_last_terminal_exits_shows_the_most_recently_detached_workspace` (the owner's case, for
    `Switcher` and `Single`): window 1's sent messages hold no `WindowClosed` and a `ServerMsg::Workspace(v)` with
    `v.id == D2.into()`; `model.workspace(D2).shown_in == Some(w(1))`; `model.detached() == [D1]`;
    `connections.workspace_of(w(1)) == Some(D2)`; `ClientMsg::Text` from window 1 to `D2`'s terminal is written to it;
    the last `ServerMsg::Workspaces` in window 1's sent messages has no `A` and marks `D2` shown.
  - `a_switching_window_closes_when_its_workspace_ends_with_nothing_detached` (`Switcher`, `Single`; windows 2 and 3
    not detached, so `K`, `D1`, `D2` are all shown): window 1 gets `WindowClosed`; each other workspace keeps its
    window.
  - `a_window_mode_window_closes_when_its_workspace_ends_though_one_is_detached`: once with `Window` sent, once with
    no prefs sent (the default); `WindowClosed`, `detached() == [D1, D2]`.
  - `every_way_a_workspace_ends_switches_the_window` (`Switcher`): `ClientMsg::CloseTab` of `A`'s only tab,
    `ClientMsg::CloseTerminal` of its only terminal, `ClientMsg::EndWorkspace { workspace: A }` from window 1, and the
    same from window 4; each leaves window 1 showing `D2` and window 4 showing `K`.
  - `a_marked_window_whose_workspace_ends_takes_no_workspace` (`Single`): `h.r.connections.mark_overflowed(w(1))`,
    then `let fx = h.r.model.close_terminal(t, h.r.now.unix)` and `h.r.apply(fx)` (a marked connection's own
    messages may not be handled, so the end is applied directly); `detached() == [D1, D2]`; after `h.tick(..)` (which
    lets window 1 go) still so, and `A` is gone.
  `router/windows/tests.rs` (state: `harness(2)`, then window 3 attached with `AttachTo::Default` and detached, its
  workspace `D`; window 2's mode sent):
  - `a_claimed_drop_of_a_switching_window_s_only_tab_shows_a_detached_workspace_there` (`Switcher`, `Single`): drop
    window 2's only tab, window 1 claims it before the deadline (`drop_tab`, `claim`). Window 2 gets no
    `WindowClosed`, shows `D`; window 1 holds the tab; `Text` from window 2 to the moved terminal is not written, from
    window 1 it is, and from window 2 to `D`'s terminal it is.
  - `a_claimed_drop_of_a_switching_window_s_only_tab_closes_it_with_nothing_detached` (`Switcher`, no window 3):
    window 2 gets `WindowClosed`.
  `tests/workspaces.rs` (end to end; state as `end_workspace_in_single_mode_keeps_the_window` builds it):
  - `exit_in_the_last_tab_in_single_mode_shows_the_detached_workspace`: `attach`, `detached_workspace`,
    `set_mode(&a, Single)`, `wait_entry(.., !shown)`, `script(&spawner, t).exit(Some(0))`;
    `a.wait_workspace(|w| w.id == d)`, `wait_gone(&mut a, own)`, `flush`; `!a.window_closed && !a.eof`.
- [ ] **Step 2: Run** `cargo test --locked -p jetty-server -- end_workspace windows workspaces`. Expected to fail on
      `WindowClosed`: the owner's case, the `CloseTab` and `CloseTerminal` cases of `every_way…`, the claimed-drop
      switch, and the end-to-end test. Expected to pass today, so each is seen failing once after Step 3 by a
      temporary mutation of `workspace_ended`, then reverted: both End Workspace cases of `every_way…` (End Workspace
      switches before ending today; mutation: return without switching), the window-mode test (mutation: ignore the
      mode), the marked-window test (mutation: ignore whether the connection shows a workspace), the nothing-detached
      test and the closing drop test (mutation: `Model::attach_window(window)`, which creates a workspace when none is
      detached).
- [ ] **Step 3: Implement** `workspace_ended` and the arm as specified; delete `end_workspace`'s switch and rewrite
      its doc (a window that showed the workspace does what `workspace_ended` decides).
- [ ] **Step 4: Run** `cargo test --locked -p jetty-server`: `Failed: 0`, the count Task 2 recorded plus the new
      tests. The existing `end_workspace_in_switcher_mode_keeps_the_window`,
      `end_workspace_in_switcher_mode_without_another_closes_the_window`, `end_workspace_in_single_mode_keeps_the_window`,
      `end_own_workspace_in_window_mode_closes_the_window` and `claimed_drop_of_the_only_tab_closes_the_source_window`
      pass unchanged.
- [ ] **Step 5: Docs.**
  - `WindowClosed`'s doc: sent when the window's workspace ended and it has none to show, or on Quit and End
    Everything.
  - `docs/user/workspaces.md`: in "Closing and opening windows", one bullet: when a window's workspace ends (its last
    tab or pane closes, its last terminal exits, you end it, or its only tab is dropped on another window), a window
    in window mode closes; in switcher and single window mode it shows the workspace detached most recently and stays
    open, closing only when none is detached. "A window's only tab" (Windows and the scratch terminal) and "The window
    that shows it" (Ending a workspace) point to that bullet instead of saying the window closes. No settings change,
    so no catalogue or `settings.md` edit.
  - New ADR (template `docs/adr/0000-template.md`, Status Accepted, today's date): Context: item 7 of the spec and
    `#<bug>`. Decision: the Architecture bullets above, and that every way a workspace ends goes through
    `retire_if_empty`. Alternatives considered, each Rejected with its reason: the core learns window modes
    (standards §1); switching before each command that may end a workspace (the pattern that missed `exit`).
    Consequences: a new path that empties a workspace gets the rule by calling `retire_if_empty`; a switching window
    changes workspace without asking, which the client already handles; `CloseWindow` now means "everything ends".
  - ADR-0014, revised in place per `docs/rules/process/docs-and-rules.md`: the drop sentence reads that the source
    window then does what the new ADR says (window mode: it closes; switcher and single: it shows the most recently
    detached workspace, closing only with none), its scratch terminal ending either way; status line gains
    `; revised <date> (#<bug>)`; a `## Revisions` entry quotes the replaced sentence verbatim from Decision, with one
    line on why.
- [ ] **Step 6: Commit** `fix(jetty-server): a switching window shows a detached workspace when its own ends`
      (`Fixes #<bug>`), staging the code, test and doc files above by path. Run `git show --stat` and check the list.

## Task 4: The client takes a switch after every shown terminal ended

**Files:**
- Test: `crates/jetty-ui/src/app/session_tests.rs`.
- Modify: `crates/jetty-ui/src/command/close.rs` (the `Ended` doc says "the server then ends the window and its
  scratch terminal"; it ends the workspace and its scratch terminal, and the window does what the workspace's end
  decides).

**Interfaces:** none new. Consumes `ClientApp::for_test`, `peer`, `drain_frame`, `viewport_commands`, `split`,
`term`, `update` (all in `session_tests.rs` or `app/test_support.rs`).

- [ ] **Step 1: Write the test** `a_view_of_another_workspace_after_every_shown_terminal_ended_shows_it_in_place`.
      State: workspace 1's split of terminals 1 and 2 with an update each, as
      `a_workspace_view_ends_what_pointed_at_a_gone_terminal` builds it (`open_both`), and a selection in terminal 1.
      Deliver a `WorkspaceView` with id 9 and one tab of terminal 3 (built from `split` or `term_view`, its ids
      changed), then run one frame (`app.frame(FrameIn::idle())`). Assert: `app.mirror.workspace()` has id 9;
      `app.mirror.term(term(1))` and `term(2)` are `None` and both are in `app.removed`; the selection is gone; the
      frame's `viewport_commands` hold no `egui::ViewportCommand::Close`; `app.conn_state() == Some(ConnState::Ready)`;
      `peer.sent()` holds no `ClientMsg::Detach`.
- [ ] **Step 2: See it fail once:** temporarily drop the `self.removed.extend(..)` in `ClientApp::set_workspace`
      (`app/session.rs`); `cargo test --locked -p jetty-ui a_view_of_another_workspace` fails on `removed`. Revert.
- [ ] **Step 3: Fix the `Ended` doc** in `command/close.rs`.
- [ ] **Step 4: Run** `cargo test --locked -p jetty-ui`: `Failed: 0`, Task 1's count plus one.
- [ ] **Step 5: Commit** `test(jetty-ui): a window takes a view of another workspace after its terminals ended`
      (`Refs #<bug>`).

## Task 5: Rebase

Before the closing task, not inside it (`docs/rules/process/specs-and-plans.md`).

- [ ] `old=$(git merge-base HEAD main)`, then `git rebase main`. List the files both sides changed
      (`git diff --name-only "$old"..main -- crates/jetty-core crates/jetty-server crates/jetty-ui docs/adr docs/user`)
      and re-read each; plans 2 to 5 of the same spec edit `docs/user/` and `crates/jetty-ui`, and any plan may have
      added an `Effect` match or a retiring path (re-run Task 1's `retire_if_empty(` and `Effect::` greps). Rebuild
      (`cargo build --locked --workspace --all-targets`) and run the three crates' tests with counts.

## Task 6: Close the plan

- [ ] Number the ADR: the next free number in `docs/adr/` on the rebased tree; rename the file, fix its title line and
      every reference (`git grep -n "NNNN"` over the branch's files). Commit `docs(adr): number the workspace-end ADR`.
- [ ] Run `scripts/check.sh 2>&1 | tee "${TMPDIR:-/tmp}/wes-check.log"`; `${PIPESTATUS[0]}` is 0; report
      "Passed: N, Failed: 0" for the workspace and per crate, beside Task 1's.
- [ ] Land: `scripts/land.sh` from the worktree; record its `land: LANDED <sha> on main` and check
      `git merge-base --is-ancestor <sha> main`. Close the bug by hand: `gh issue close <bug> --comment "Landed in
      <sha>."` (`main` is not pushed, so `Fixes` closes nothing yet). Remove the worktree and delete `plan/workspace-end-switches`.
- [ ] Retire this plan per `docs/rules/process/specs-and-plans.md` "Retiring", in a new worktree
      (`scripts/new-worktree.sh retire-workspace-end-switches`): walk this file section by section; what shipped is
      already in the new ADR, ADR-0014, `docs/user/workspaces.md` and the module docs (read each back with a grep of
      a distinctive phrase), and the ADR states what shipped, the ledger's rulings included; each open item becomes an
      issue. Before the retiring commit lands, bring the owner, once, each row of "Owner decisions taken by this plan"
      that the owner has not ruled on, with what Jetty does, where each choice fails, and the recommendation and its
      cost. `git grep -n 2026-12-13-workspace-end-switches` and de-link each live hit; delete the file. The commit
      message names the file and the sha holding its last version. Land it with `scripts/land.sh` (docs only, no
      gate), then remove that worktree and branch.
- [ ] **The spec stays.** `2026-12-13-tabs-menus-and-full-settings-design.md` retires only when all five of its plans
      have landed, in the session that lands the last one; this plan is the first. Report to the owner: the landed
      sha, the counts, the ledger, and the issues filed.
