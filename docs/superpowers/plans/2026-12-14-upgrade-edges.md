# Upgrade Edges Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** one product choice goes past the issues' text. A plain attach (`jetty` with no flags) that waited
during an upgrade is relaunched with no target flag instead of `--overview`, so it reattaches as a plain attach on the
new server. This is the only way to fix #580's second bullet: the reattach hold holds only plain attaches
(`router/reattach.rs:83`). If you veto it, that arm returns `--overview` and #580 is half fixed. No protocol, keeper or
dependency change.

**Goal:** A stop during an upgrade records no terminal that never ran (#577). A window that asked for a launch during
an upgrade is relaunched as that launch, with flags every later client already parses (#580). The silent-upgrade test
stops racing the clock (#583). ADR-0055 is updated to match.

**Architecture:**
- jetty-core: `Model::drop_unstarted` ends a terminal that never ran: it leaves the layout as an exit does, but
  nothing is recorded in Recently closed.
- jetty-server: `Router::apply` drops both a start refused during an upgrade and a start that failed. The old
  server's relaunch maps a waiting window's attach and launch to the client's existing flags.
- jetty-ui: the test reads the overlay's start from the app, not from its own clock.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency.

**Spec:** the issues, paraphrased.
- #577: a stop during a handoff applies the held exits while starts are refused
  (`router/takeover/abort.rs:92-114`, `Ending::Stop`). A launched command that failed at once is its workspace's only
  terminal. `keep_workspace_open` (`router/launch.rs:280-301`) asks for a shell. `apply` refuses it "as a spawn that
  failed" (`router.rs:419-428`) through `model.terminal_exited`, which records the never-run shell in Recently closed
  (`jetty-core/src/lifecycle.rs` `end_one`, then `record_closed`). Wanted: no entry for a shell that never started,
  and the workspace saved as a stop outside an upgrade would save it.
- #580: a window waiting in `takeover.waiting`, or in the reattach hold when this server is itself upgraded, is
  relaunched at `Ready` with `--overview` unless its attach names a workspace (`router/takeover/old.rs:253-299`,
  `named_workspace` `:357-371`). Fix: use flags both builds parse (`--new-workspace`, `--profile <name>`). A launch
  no flag can express (a command without a profile) keeps the Overview, and the ADR says so.
- #583: `a_silent_upgrade_leaves_the_overlay_after_its_bound` (`crates/jetty-ui/src/app/upgrade/tests.rs:1232-1256`)
  failed once under load with "not yet". It is not to be fixed with bigger sleeps.

**Already done (close or trim at landing):** nothing. One claim in #577 is wrong, and Task 3 pins the truth instead of
fixing it. The saved layout does keep the workspace. The held exit calls `layouts.ended_on_its_own()`
(`router/terminals.rs:629-631`), so `LayoutSaver::freeze` (`layout_saver.rs:93`) saves nothing at the stop. The file
keeps the layout the upgrade saved as it began (`takeover/old.rs:81-83`), with the failed command's leaf in it. That
is ADR-0034's logout rule ("If a terminal ended on its own since the last save…"). The workspace leaves only the
model, which is about to be cleared.

**#583's cause, from the code:** `ClientApp::upgrading` stamps the overlay with its own `Instant::now()`
(`app/upgrade/old_window.rs:41`). The test then reads `Instant::now()` again (`tests.rs:1235`) and checks at
`now + UPGRADING_WAIT - 1 ms`. More than 1 ms between the two reads means the bound has already passed. The code is
right: the overlay starts when the message is taken. The test measures from the wrong instant. The sibling
`a_relaunch_given_up_*` tests already read `relaunch_sent_at()` from the app (`tests.rs:1421`). A sweep at f40bc55b
found no other test with this race:
`grep -rn -A3 "deliver(\|\.frame(" crates/jetty-ui/src --include=*.rs | grep "Instant::now()"`.

**Binding:** `docs/engineering/standards.md` §2, §3; ADR-0034, ADR-0037, ADR-0055;
`docs/rules/process/docs-and-rules.md` (ADR revisions).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #577: what a stop during an upgrade saves | Saved layout: the upgrade's start (freeze skips). Recently closed: the failed command plus a phantom shell. | Keep the saved layout. It is the logout-safe one: a logout's shells end before `SIGTERM`, and their exits are held just the same. Restored, the leaf is a shell holding the failed command, asked before it runs. Drop only the phantom record. | Saving after the exits: a logout during an upgrade would save a layout without its shells. Keeping a never-started leaf in the model leaves a terminal with no program. |
| #577: which starts record nothing | Refused and failed starts both record a session. | `Model::drop_unstarted` for both arms of `apply`: a refused start during an upgrade, and a start whose spawn failed. Neither ran, so there is no session to reopen. | Refused only: a spawn failure (bad shell, a missing `cwd`) keeps listing a terminal that never ran. |
| #577: a guard in `keep_workspace_open` while starts are refused | None | None added. Once the arm drops cleanly, a guard changes no outcome a test can see. YAGNI. | – |
| #580: the waiting window's relaunch | `--attach-workspace <id>` or `--overview` | Map the attach plus its launch: `NewWorkspace` and `Handoff{NewWorkspace}` → `--new-workspace [--cwd-from T] [--profile P] [--name N]`. `Workspace` and `Handoff{Workspace}` → `--attach-workspace`. `Default` and `Handoff{Raise}` → no target flag. `Overview` → `--overview`. A launch with a command and no profile → `--overview`. | Owner veto of `Default` → plain: see the flag at the top. |
| #580: ids and texts the client refuses | `--attach-workspace 0` can be written (the wire allows id 0; `apps/client/src/args.rs:62-72` refuses it), and the relaunched window then exits. | Id 0 is never written: `Workspace(0)` → `--overview`, `cwd_from` 0 → left out. An empty profile and a blank name are left out. | A relaunch the new client refuses loses that window. |
| #583: fix the test or the code | – | Fix the test: it measures from `app.upgrade.upgrading_since()`. The code's stamp is correct. | Injecting a clock into `drain` only for this test: a wider change with no behaviour gain. |

Nothing is left for the owner beyond the flag at the top.

## Global Constraints

- Worktree: `scripts/new-worktree.sh upgrade-edges` creates `~/Solutions/jetty-upgrade-edges` on branch
  `plan/upgrade-edges`. `cd` there or use absolute paths. Never the EnterWorktree tool, and never commit on `main`.
- TDD. Show each new test failing once against the break its step names, then revert the break.
- Gate: `scripts/check.sh` must be green with counts ("Passed: N, Failed: 0") at each task's end, and `land.sh` runs it
  again. A full gate takes up to an hour on this shared machine. Between commits inside a task, the touched crates'
  tests plus `cargo fmt`, clippy and doc on them are enough.
- Conventional Commits scoped by crate (`jetty-ui`, `jetty-core`, `jetty-server`, `adr`, `plans`). Stage by path.
  Each commit carries `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation: the waits are `poll_until`, `wait_until` and
  `wait_result`. Nothing new blocks the router thread.
- Shared files, edits kept small or append-only:
  - `crates/jetty-core/src/lifecycle.rs`: `end_one` gains one flag. wire-boundary may edit `new_tab_with`/`split_with`
    in the same file for #368.
  - `crates/jetty-server/src/router.rs`: only the two `SpawnTerminal` arms and one `mod` line.
  - `crates/jetty-server/src/router/test_support.rs`: one helper, appended.
  - `crates/jetty-server/tests/upgrade.rs`: one `mod` line and one assertion with its doc.
- **Untouched:** this prints nothing at every task:
  `git diff main...HEAD -- apps crates/jetty-protocol crates/jetty-platform crates/jetty-server/src/client.rs
  crates/jetty-server/src/router/launch.rs crates/jetty-ui/src/conn crates/jetty-ui/src/app/connection.rs`.
  `git diff --stat main...HEAD -- crates/jetty-ui crates/jetty-core` names only `app/upgrade/tests.rs`,
  `lifecycle.rs`, `lifecycle/end.rs` and `lifecycle/invariants/random.rs`.
- Keep a ledger of rulings (deviation, reason, cost if wrong). Write it into this file under "## Ledger of rulings".

## Review Focus

1. **A relaunch line the new client refuses.** The window would exit instead of reopening. The client's
   `parse_args` refuses id 0, a flag with no value, and `--profile` or `--name` without `--new-workspace`. Task 4's
   adversarial cases pin the server side. `every_launch_target_round_trips_through_the_parser`
   (`apps/client/src/window_launch/tests.rs:75`) already pins flag-like names and empty strings on the client side.
2. **A logout during an upgrade.** Many held exits, then `SIGTERM`. The saved layout must stay the upgrade's start.
   Task 3's layout assertion pins it.
3. **A profile renamed between the builds.** The relaunched `--profile P` finds nothing, and the client falls back
   to the default profile with a `warn` (`crates/jetty-ui/src/app/bindings.rs:109-117`, pinned by
   `first_profile_selects_the_launch`). Accepted; no new test.
4. **Two upgrades within `REATTACH_WAIT`.** A plain window held by the second server's reattach is relaunched plain
   again and waits again. It is never turned into an Overview. Task 4's reattach case pins it.
5. **Single window mode.** A launch handed off during an upgrade (`Handoff{Raise}` or `Handoff{NewWorkspace}`) comes
   back as a second window, as `--overview` did before: a relaunched client never hands off
   (`apps/client/src/handoff.rs` `may_hand_off`). NOT MEASURED, and unchanged. The closing task files it.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh` and stop if it is not green. Record its counts in the ledger.
- [ ] Look for changes since this plan was written: `git log --oneline f40bc55b..main -- crates/jetty-server/src/router
      crates/jetty-server/tests/upgrade.rs crates/jetty-server/tests/upgrade crates/jetty-core/src/lifecycle.rs
      crates/jetty-core/src/lifecycle crates/jetty-ui/src/app/upgrade docs/adr/0055-the-upgrade-as-built.md`. Read
      each diff, and record a ruling for any that moves a claim below.
- [ ] Re-locate each cited line with `grep -n`:
      - `Effect::SpawnTerminal`, `fn end_one`, `fn record_closed`, `fn freeze`, `fn terminal_exited_at`;
      - `fn relaunch_windows`, `fn named_workspace`, `fn hold_for_reattach`, `fn hold_attach(`, `fn set_paused`;
      - `fn upgrading_since`, `a_silent_upgrade_leaves_the_overlay_after_its_bound`.
- [ ] Confirm that a stopped `TestServer`'s `wait_result` returns only after the persist thread wrote its last save.
      Check that `Persist::finish` joins its writer (`grep -n "fn finish" -A15 crates/jetty-server/src/persist.rs`).
      Task 3 reads the store after `wait_result`. If the writer is not joined, record a ruling and read with
      `poll_until`.

## Task 1: The silent-upgrade test measures from the overlay's start (jetty-ui, #583)

- **Files:** `crates/jetty-ui/src/app/upgrade/tests.rs` (one test changed; none added, so the 1670-line file is not
  split here).
- **Requirement:** `a_silent_upgrade_leaves_the_overlay_after_its_bound` takes
  `since = app.upgrade.upgrading_since().expect("the overlay is up")` right after `deliver`. Both
  `leave_silent_upgrade` calls are relative to `since`. The other assertions stay. Add a doc line saying why the
  test reads the app's start, not the clock.
- [ ] Show the race. Make `ClientApp::upgrading` (`app/upgrade/old_window.rs:41`) stamp
      `Instant::now().checked_sub(Duration::from_millis(5))` (falling back to `now`). This stands in for a loaded
      machine. The old test fails "not yet" every run. Change the test, and it passes against that same break. Revert.
- [ ] Break the new test: in `leave_silent_upgrade`, `waited < UPGRADING_WAIT` → `waited <= UPGRADING_WAIT`. It fails
      "the overlay went". Revert.
- [ ] Run `cargo test -p jetty-ui --lib upgrade` 20 times in a loop and record the counts. Then `scripts/check.sh`.
      Commit `test(jetty-ui): the silent-upgrade test measures from the overlay's start` (`Refs #583`).

## Task 2: A terminal that never started leaves no session (jetty-core, #577)

- **Files:** `crates/jetty-core/src/lifecycle/end.rs` (the fn, its tests, and the module doc gains "and dropping a
  terminal that never started"); `crates/jetty-core/src/lifecycle.rs` (`end_one` takes `record: bool`; every existing
  caller passes `true`); `lifecycle/invariants/random.rs` (one op).
- **Interfaces:** `pub fn drop_unstarted(&mut self, t: TerminalId, now_unix: UnixSeconds) -> Vec<Effect>`.
  - Same layout removal and retire as `terminal_exited`, through `end_one`.
  - `t` is never recorded, and there is no `KillTerminal` for it.
  - `PersistRecentlyClosed` appears only if a retired workspace's scratch terminal was recorded.
  - Unknown `t`: no effects.
  - Wrapped in `checked!`.
- **Tests (`end.rs`'s tests):** state from `two_windows()` and `first_terminal`.
  - `a_terminal_that_never_started_leaves_no_session`: `new_tab(ws)` gives the new id, then `drop_unstarted(id)`.
    Expect `recently_closed()` empty, the workspace back to one tab, the active tab back to the first,
    `WorkspaceChanged(ws)` in the effects, and no `PersistRecentlyClosed` or `KillTerminal`.
  - Adversarial:
    - the unstarted half of a `split` → the tab holds only the first terminal, which is focused;
    - an unknown id → no effects, and the model is unchanged (compare `saved_layout()`);
    - the workspace's only terminal → the workspace is retired with `WorkspaceEnded` for its window, still with no
      record;
    - the same, in a workspace with a scratch terminal → exactly one record, the scratch's, plus
      `PersistRecentlyClosed`.
  - `invariants/random.rs`: add `"drop_unstarted"` beside `"terminal_exited"` (`:113`, `:252`).
  - Break: `drop_unstarted` passes `record: true`. The first test fails.
- [ ] Red, implement, break, `cargo test -p jetty-core` with counts, then `scripts/check.sh`. Commit
      `feat(jetty-core): a terminal that never started is dropped without a session` (`Refs #577`).

## Task 3: A start refused or failed records nothing; a stop during an upgrade is pinned (jetty-server, #577)

- **Files:**
  - `crates/jetty-server/src/router.rs`: the two arms at `:419-447` call `self.model.drop_unstarted(id, ..)` in place
    of `terminal_exited`. Update the comment at `:419-421` and `apply`'s doc ("a failed spawn ends its terminal").
    Add `#[cfg(test)] mod unstarted_tests;`.
  - New `crates/jetty-server/src/router/unstarted_tests.rs`.
  - `router/takeover/abort.rs`: `end_handoff`'s doc says a refused shell is dropped without a session.
  - New `crates/jetty-server/tests/upgrade/stop.rs`; `tests/upgrade.rs` gains `mod stop;` beside `mod held;`.
  - `tests/upgrade/held.rs`: `launched` becomes `pub(super)`, nothing else.
  - `docs/user/workspaces.md`: after ":84" ("…put its session in Recently Closed."), one sentence: "A terminal whose
    program could not start is never listed."
- **Router tests (`unstarted_tests.rs`).** State from `no_terminal_starts_while_a_handoff_runs`
  (`router/takeover/tests.rs:89`): `router_of(cfg)` with a `ScriptedSpawner`, `link(1, Default)`, `attach`.
  - `a_start_refused_during_an_upgrade_leaves_no_session`: `r.takeover.set_paused()`, then
    `apply(model.new_tab(ws, None))`. Expect spawns still 1, tabs 1, `recently_closed()` empty, and the first
    terminal not killed.
  - Adversarial:
    - a refused `split` of the first terminal → the tab's terminals are `[first]`, no record;
    - after `abort_takeover`, a new tab starts (spawns 2), so the guard holds only during the handoff;
    - a failed start outside any upgrade: a spawner in the file that refuses every spawn after the first (it hands
      the first to a `ScriptedSpawner`), with `cfg.settings.fallback_shells` empty so the error reaches `apply`. A
      new tab → the notice "Could not start a terminal" is broadcast, the tab is gone, and there is no record.
  - Break: the refused arm calls `terminal_exited` again. The first test fails.
- **Integration (`tests/upgrade/stop.rs`):** `a_stop_during_a_handoff_records_no_shell_it_never_started`.
  - State from `a_program_that_exits_during_a_handoff_stays_listed_until_it_ends` (`tests/upgrade/held.rs:246`):
    - `Older::start_with(LIVENESS, |cfg| cfg.store = Box::new(store))`, where `(store, gate) = GatedStore::new()`
      and `gate.release()` is called first;
    - `launched(&older.server)` gives `(c, t)`, and `script(&older.spawner, t).exit_at_the_pause(Some(1))`;
    - `older.request()`, `upgrading(&mut c)`, `peer.take_state()`. After that, the exit has been handled.
  - Then `older.server.stop()`. `wait_result` is `Served::Stopped`. Expect:
    - `older.spawner.specs().len() == 1`;
    - the last list in `gate.saved()` has exactly one record, `t`'s (profile `Test`). On `main` it has two: the
      phantom shell (no profile) and `t`;
    - `JsonLayoutStore::new(older.state.path()).load()` holds a workspace with a leaf whose `id` is `t` and whose
      `command` is `failing-prog`. This pins the upgrade-start layout (see "Already done").
  - Breaks:
    - Task 2's break turns the record count red;
    - `LayoutSaver::freeze` ignoring `ended_since_save` turns the layout assertion red (the model's retired
      workspace is saved).
- [ ] ADR-0055, per `docs-and-rules.md`:
  - status `; revised <date> (#577)`;
  - "After an abort…", the stop sentence gains: "it records no session for a terminal it refused, and the layouts
    saved stay those saved as the upgrade began, since an exit came since (ADR-0034)";
  - the item before it, "`Router::apply` still refuses any start as a guard", gains "and drops it without a session";
  - Consequences' test list gains the two new test names;
  - a `## Revisions` entry quoting both replaced sentences.
- [ ] Red, implement, breaks, `cargo test -p jetty-server` with counts, untouched check, `scripts/check.sh`. Commits:
      `fix(jetty-server): a start refused or failed records no session` (`Refs #577`) and
      `docs(adr): ADR-0055 says a stop during an upgrade records no unstarted shell` (`Refs #577`).

## Task 4: A launch made during an upgrade is relaunched as that launch (jetty-server, #580)

- **Files:**
  - `crates/jetty-server/src/router/takeover/old.rs`: `waiting_args` replaces `named_workspace`;
    `relaunch_windows` and its doc change; `#[cfg(test)] mod tests;`.
  - New `router/takeover/old/tests.rs`.
  - `router/test_support.rs`: append `RouterHarness::relaunch_args(&mut self, w: u64) -> Option<Vec<String>>`, moved
    from `reattach/tests.rs:25-32`, which then uses it.
  - `router/reattach/tests.rs`; `tests/upgrade.rs:1006-1035` (the one assertion and its doc); ADR-0055.
- **Interfaces:**
  - `fn waiting_args(attach: &AttachTo, launch: Option<&LaunchSpec>) -> Vec<String>`: the relaunch arguments of a
    window that waited, with the layout kept. It is built only from `jetty_platform::launch::args` on a
    `LaunchTarget`, or empty for a plain attach.
  - `relaunch_windows` uses it for waiting links when `kept_layout`. The served windows' mapping and the survivor
    rule (`kept_layout` false) are unchanged.
- **Mapping:** take the launch's profile when its `profile` is not empty, else none.
  - A launch with a non-empty `command` and no profile cannot be expressed: `["--overview"]`, whatever the attach.
  - `NewWorkspace { cwd_from, name }`, and `Handoff { NewWorkspace { cwd_from } }` with `name: None`, become
    `LaunchTarget::NewWorkspace`:
    - `cwd_from` is kept only when it is non-zero;
    - `name` is kept only when it is not blank after `trim`.
  - `Workspace(id)` and `Handoff { Workspace(id) }` → `LaunchTarget::Workspace(id)`, but `["--overview"]` when the id
    is 0.
  - `Default` and `Handoff { Raise }` → `[]`.
  - `Overview` → `["--overview"]`. `Tray` is never asked: trays are cut before this runs.
- **Tests:**
  - `old/tests.rs`, `a_waiting_launch_is_relaunched_as_that_launch` (pure). Profile `P` is
    `LaunchSpec { profile: "Claude Code here", .. }`.
    - `NewWorkspace{None, None}` with no launch → `["--new-workspace"]`.
    - `NewWorkspace{Some(7), Some("release prep")}` + `P` →
      `["--new-workspace","--cwd-from","7","--profile","Claude Code here","--name","release prep"]`.
    - `Handoff{NewWorkspace{Some(7)}}` + `P` → `["--new-workspace","--cwd-from","7","--profile","Claude Code here"]`.
    - `Workspace(9)` and `Handoff{Workspace(9)}` → `["--attach-workspace","9"]`.
    - `Default` + `P`, and `Handoff{Raise}` → `[]`.
    - `Overview` → `["--overview"]`.
  - `a_relaunch_never_writes_what_the_client_refuses`, adversarial:
    - a launch with `command: ["htop"]` and an empty profile, on `NewWorkspace` and on `Default` → `["--overview"]`;
    - `cwd_from: Some(0)` → no `--cwd-from`;
    - `Workspace(0)` → `["--overview"]`;
    - name `"   "` and profile `""` → neither flag;
    - profile `"--overview"` and name `"-h"` → each written right after its flag (the client reads the next argument
      as the value).
  - `old/tests.rs`, `a_launch_waiting_on_a_handoff_is_relaunched_as_that_launch` (router). State: `RouterHarness`,
    `attach(1, Default)`, `h.r.takeover.set_paused()`, then `attach_launching(2, NewWorkspace{None, None}, P)`. No
    view is sent to 2, so it waits. Then `h.r.relaunch_windows(&exe, true)` → `relaunch_args(2)` ==
    `["--new-workspace","--profile","Claude Code here"]`.
  - `reattach/tests.rs`, `a_waiting_window_is_relaunched_when_this_server_hands_over`:
    - the kept-layout case becomes `Some(vec![])` (doc: "a plain attach relaunches plain, and waits again");
    - the not-kept case stays `--overview`;
    - add: a waiting plain attach launched with `command` and no profile → `--overview`.
  - `tests/upgrade.rs` `a_window_that_attached_during_the_upgrade_is_relaunched_too`: `default` gets `vec![]`.
  - Break: `waiting_args` returns `["--overview"]` for `NewWorkspace`. Both new tests fail.
- [ ] ADR-0055 (`; revised <date> (#577, #580)` on the status line, merged with Task 3's):
  - "A window that attached while the upgrade ran is relaunched too" states the mapping above, including the
    Overview fallback for a launch no flag can express.
  - "A cross-build contract", the relaunch item, lists `--new-workspace` with `--cwd-from`, `--profile` and `--name`,
    and a relaunch with no target flag. Every later client must keep parsing them.
  - Consequences' test list gains the new tests.
  - A `## Revisions` entry quotes the replaced text.
- [ ] Red, implement, break, `cargo test -p jetty-server` with counts, untouched check, `scripts/check.sh`. Commits:
      `fix(jetty-server): a window waiting during an upgrade is relaunched as its launch` (`Refs #580`) and
      `docs(adr): ADR-0055's relaunch names a waiting launch's flags` (`Refs #580`).

## Task 5: Close the plan

- [ ] **Follow-ups.** Do now the related items the work turns up in these files that need no owner ruling and take
      half a day or less. Land them with this work. File an issue for each item you defer, with a recommendation.
      Expected:
      - Review Focus 5 (single window mode's handoff during an upgrade comes back as a second window): file it. It
        needs a product ruling.
      - `crates/jetty-ui/src/app/upgrade/tests.rs` is 1670 lines: file a split issue unless one exists
        (`gh issue list --search "upgrade tests split"`).
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Then
      `git log --oneline <old-base>..main -- crates/jetty-server/src/router.rs crates/jetty-server/src/router/takeover
      crates/jetty-core/src/lifecycle.rs crates/jetty-ui/src/app/upgrade docs/adr/0055-the-upgrade-as-built.md`.
      Expect wire-boundary (`lifecycle.rs`) and keeper-edges. Re-read each change against this plan, then rebuild.
- [ ] **Gate:** `scripts/check.sh` green, with every count, and the untouched check.
- [ ] Write "## Ledger of rulings" below: base sha, Task 0's counts, each ruling. Commit
      `docs(plans): the upgrade edges plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`. It prints `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close N --comment "Landed in <sha>: <one line>"`:
      - #577: also state that the saved layout was already the upgrade's start, pinned by
        `a_stop_during_a_handoff_records_no_shell_it_never_started`;
      - #580: name the mapping and the Overview fallback;
      - #583.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`:
      - walk it section by section; what shipped lives in ADR-0055, the module docs and `docs/user/workspaces.md`;
      - `git grep -n 2026-12-14-upgrade-edges` and de-link each hit;
      - delete the file and commit `docs(plans): retire the upgrade edges plan`, naming the sha that holds its last
        version;
      - land it.
- [ ] **Clean up:** remove the worktree and the `plan/upgrade-edges` branch. Report the ledger, the counts, the
      issues filed, and Review Focus 5 as NOT MEASURED.

## Ledger of rulings

- **Base:** `main` at c8156daf (wire-boundary landed: 8f550e57..fd347ee2); rebased onto 766d4d62 (X11 hardening, none of
  this plan's files) before the final review.
- **Task 0:** `scripts/check.sh` at c8156daf green: cargo tests Passed: 6517, Failed: 0, Ignored: 40; cargo deny ok.
  Every cited function re-located; the claims held. `Persist::finish` joins its writer, and `run` joins the router
  thread whose exit calls it, so Task 3 reads the store after `wait_result`.
- **Ruling 1:** `drop_unstarted` calls `end_one` directly, not through `end_terminals`, which pushes
  `PersistRecentlyClosed` whenever the terminal existed. Persist comes only from a retired workspace's recorded scratch
  terminal. Cost if wrong: none observable (`ServerMayExit` is a no-op in the router).
- **Ruling 2:** #639 (the upgrade_new step-3 flake, filed 2026-12-15) taken as a closely related follow-up, diagnosed
  from the code first.
- **Ruling 3:** the per-task gate was the touched crates' tests, fmt, clippy and doc; the full `scripts/check.sh` ran at
  Task 0 and after the final fix wave (and in `land.sh`). Cost if wrong: a cross-crate break found at the end gate.
- **Ruling 4:** #639 is a test-harness race: the stand-in `bind` retried the listeners but took both locks once, and a
  forked, not-yet-`exec`ed child of another test holds an `flock` copy. Fixed in the test only (`while_held`, one
  deadline for the whole bind; the state lock dropped before the server lock). The production `bind`'s narrower form of
  the same hole is #646, as it touches `apps`.
- **Ruling 5:** the `AdoptTerminal` failure arm keeps `terminal_exited`: an adopted terminal ran.
- **Ruling 6:** Task 6 ran beside Task 4's read-only review (disjoint files).
- **Ruling 7 (final review, Important):** a Recently Closed reopen, or a restore, whose spawn fails now loses its record
  (`reopen_closed` takes it before the spawn; before, `terminal_exited` put back a reduced record). Kept the
  owner-approved drop on the failed-spawn arm; #647 recommends putting the original record back.
  Cost if wrong: until then, a reopen whose folder or program is gone loses its entry.
- **Ruling 8:** the final fix wave took the review's minors (private `end_one`, a held `LinkGuard`, an assert message,
  two rewraps, a shadowed `args`, two more relaunch pins, one bind deadline); the client parse test for the
  `--relaunched` lines is #648, since `apps` stayed untouched.
- **Ruling 9 (land gate):** `land.sh`'s gate failed `apps/server/tests/upgrade.rs`
  `a_step_3_upgrade_keeps_every_program_and_a_window_attaching_meanwhile_starts_no_server`, which still expected
  `--overview` for the plain window that attached during the upgrade; the plan's untouched list had missed it. Updated
  that test only (relaunched plain, waits for the first window's return, then opens its own workspace): the untouched
  list guards the client's code, not a test of the relaunch line. Cost if wrong: none; production `apps` code is
  unchanged. The first gate run also hit the known `release-gate.test.sh` signal flakes (#627, #592, #640).
- **Review Focus 5** (single window mode's handoff during an upgrade comes back as a second window): NOT MEASURED,
  #644. The 1672-line `jetty-ui` upgrade tests file: #645 (after window-connection lands, which edits it).
