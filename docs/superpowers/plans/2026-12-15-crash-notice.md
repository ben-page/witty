# Crash Protection Notice Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags (two, each with a default taken; answer before Task 3):**
1. **No Restart button.** The row says what a restart costs but has no button for it. The issues do not ask for one, and
   it would put "end every program" beside a warning about losing programs. A button ("Restart Jetty…", shown only when
   a restart helps) could reuse the window's existing `restart_server`. That costs about half a day, needs no wire
   change, and can land later. The closing task files it, with its confirmation text.
2. **A server started without a keeper tells the first window, not every window.** #441 says "every window". Read
   literally, someone without `jetty-keeper` gets a 6-second notice on every window they ever open. Later windows see the
   Overview row, as they do after a lost keeper. Telling each window instead is a change of one condition.

**Goal:** The server keeps one lasting state, "crash protection is off, and why". It tells the windows open when that
starts (or the first to open after it) and shows a row in the Overview while it lasts (#442). A server started without a
keeper is in that state from its start (#441). The server's tray helper can no longer be started without the thread that
waits for it (#667).

**Architecture:**
- **jetty-protocol:** `OverviewView` gains `crash_protection_off: Option<CrashProtectionOffView>`. The type has two
  reasons and owns the copy, so the server's notice and the window's row cannot drift apart.
- **jetty-server:** a small router module holds the state. It starts from `ServerConfig` or from the keeper link's
  loss. A notice that no window was open to read waits for the first one, and an attach joins all its notices into one
  message.
- **jetty-ui:** the Overview's first row is a notice of two lines, built from the view each time.
- **apps/server:** the starter passes `--no-keeper <why>`. One rule sets the state: a server that should have a keeper
  and has no link to one.
- **jetty-platform:** `launch::spawn_watched` is `spawn_reaped` with a callback for the child's end.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency and no new environment variable.

**Spec:** the issues.
- #442: "Reword it to say what it costs, e.g. 'Crash protection is off: running programs end if the Jetty server
  crashes. Restarting Jetty turns it back on but ends them.'" and "Show it as a lasting row in the Overview while the
  state lasts, so later windows see it too."
- #441: "a server started this way tells every window the same thing a server that lost its keeper does (the notice and
  its Overview row) … The starter passes a flag so the server knows. Test: a start without a keeper shows the notice in
  an attached window."
- #667: "start the thread first and let it spawn the child and hand the result back, as
  `jetty_platform::launch::spawn_reaped` does … the launcher needs its own version or a variant that calls back with the
  exit status."

**Binding:** `docs/engineering/standards.md` §1.1, §1.3, §2, §3; ADR-0029 (wire changes), ADR-0037, ADR-0050.

## Already done (close or trim at landing)

None. Checked live at 9d1090dc:
- The old text and its one-off broadcast: `crates/jetty-server/src/keeper.rs:14`, `router.rs:418`.
- The starter's line goes only to stderr: `apps/server/src/daemon.rs:170`.
- The launcher spawns first and returns `Ok` without its thread: `apps/server/src/tray_helper.rs:65-75`.

## The copy

| Reason | First line | Second line |
|---|---|---|
| `KeeperLost` | Crash protection is off: running programs end if the Jetty server crashes. | Restarting Jetty turns it back on but ends them. |
| `NoKeeper` | (the same) | Jetty started without jetty-keeper; server.log says why. |

The notice is both lines joined by a space. The row shows them as its two lines.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #442: the copy for a lost keeper | "Jetty can no longer keep your terminals through a crash; restart Jetty to restore it." | The issue's own sentence, which states the cost of both choices. | – |
| #441: the copy for a start without a keeper | One line on the starter's stderr | Same first line, another second line. A restart may not help here (`jetty-keeper` not installed, an older keeper still running), and advice that ends every program and fixes nothing is the worst outcome. It names where the cause is. | One text for both would be false for a missing `jetty-keeper`. |
| Where the copy lives | `jetty-server` | On the wire type in `jetty-protocol`: server and window both show it. | Two copies that drift, or text on the wire that a later button could not act on. |
| The wire form | – | `Option<CrashProtectionOffView>`, last field of `OverviewView`. `None` means protected, or nothing to say. | A bool loses the reason. A message of its own needs its own resend rules for windows that open later; the Overview already has them. |
| Who is told by a notice | Windows with a workspace open at that moment | Every window open then, empty windows included, never the tray. With none open, the first to attach. | Flag 2. |
| A notice on attach that another replaces | "Reattached …" is sent last, and the window shows only the newest notice | One message: the attach's own line, then what was held, joined by a newline. Without this, "Reattached brave-otter (2 more detached)" hides the crash notice in its commonest case, a first start with saved workspaces. | A queue of notices in the window: a larger change to every notice. |
| Where the row sits | – | First in the list, above the cut and desktop notices, in both groupings and under a search. Losing programs is the worst of them. | – |
| Can it be dismissed | – | No. It is one row, it is true while it shows, and it is the only sign a later window gets. It is not selectable, like the other notices. | A dismissal needs a stored per-window or per-server mark, and the state becomes invisible again. |
| A Restart button | – | No (flag 1). The user guide says how to restart and keep the layouts. | Flag 1. |
| Can the state end without a restart | – | Not in this plan, and nothing assumes it cannot. The row is built from the view each time, so setting the state to `None` removes it. That is all #443 needs here. | – |
| #441: the flag's form | `--keeper` or nothing | `--no-keeper <why>` right after `--foreground`, where `--keeper` goes, never both. The server logs `<why>` at `warn`, so `server.log` holds the cause the starter only printed. Hidden, like `--keeper`. | Reading "no `--keeper`" as "no keeper" would show the row in a hand-run `--foreground` server and on platforms with no keeper at all. |
| #441: an upgrade or a relaunch | – | The flag is never carried or stored. Only a server linked to a keeper can hand over, and the new server is started by the keeper with `--keeper`. Every other start runs the starter again, which decides afresh. | Carrying it would report a state that no longer holds. |
| A server with `--keeper` whose link fails | A `warn` line | The same state, `NoKeeper`: it is as unprotected, and that line is the cause in `server.log`. | A second silent case of #441. |
| #667 | – | A callback variant in `jetty_platform::launch`. `spawn_reaped` becomes its one-line user. | A third copy of the same handshake in `apps/server`. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh crash-notice`, then `cd ~/Solutions/jetty-crash-notice` (branch
  `plan/crash-notice`) or use absolute paths. Never the EnterWorktree tool. Never commit on `main`.
- TDD. Show each new test failing once against the break its step names, then revert the break.
- The gate is `scripts/check.sh`, with counts reported ("Passed: N, Failed: 0"). It can take an hour on this shared
  machine: between commits, the touched crates' tests, clippy, fmt and doc are enough; the full gate runs at each
  task's end and in `land.sh`.
- `apps/server` process tests run the `jetty-keeper` beside the server. Before running them alone:
  `cargo build -p jetty-keeper-app -p jetty-client-app`.
- Conventional Commits scoped by crate, staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in tests: use `wait_until`, `poll` and the `Sync`
  barrier. Nothing new blocks the router thread or a PTY read loop, and nothing allocates per frame.
- The wire changes once: take the next free `PROTO_VERSION` at execution time, with no compatibility code.
- No test signals or connects to the user's own keeper or server: use the sandboxes in `apps/server/tests/support`.
- The copy above is exact, including its punctuation.
- **In flight beside this:** one session of the engine and UI lane, perhaps chrome-colours.
  - It changes the Notice row's text colour (#570), the match arm `Row::Notice { .. } => p.plain(text,
    visuals.warn_fg_color)` in `overview/rows/paint.rs`. Leave that arm as it is. This plan changes only `RowPaint::plain`
    in that file, and draws the new second line in the row's own `dim`, which is guarded already.
  - Other files the two lanes may share: `crates/jetty-ui/src/overview/tests.rs`. Keep edits additive and rebase before
    landing.
  - overview-polish waits for this plan. Leave its issues (#181, #182, #536, #122) to it.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it here at the end as "## Ledger of rulings".

## Review Focus

1. **The first window also has workspaces to come back to.** It must read both lines, not only "Reattached …". Pinned in
   Task 2.
2. **The keeper goes while no window is open.** The next window is told once, and the one after it only sees the row.
   Pinned in Task 2.
3. **A hand-run `jetty-server --foreground`, and a platform with no keeper.** No notice and no row. Pinned in Task 4.
4. **A narrow Overview.** The row keeps its two lines and cuts each with "…", never overlapping the next row. Pinned in
   Task 3.
5. **The advice is true.** A restart after a lost keeper really turns protection back on. Pinned with real processes in
   Task 4.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts in the ledger.
- [ ] `git log --oneline 9d1090dc..main -- apps/server crates/jetty-server/src crates/jetty-protocol
      crates/jetty-platform/src/launch.rs crates/jetty-ui/src/overview docs/adr/0050* docs/user`. Read each diff and
      adjust the tasks with a ruling. handover-exit moves `daemon.rs`'s tests to `daemon/tests.rs` and edits
      `main.rs`'s exit arms and module doc.
- [ ] Re-locate what this plan cites, and record it:
      - `git grep -n 'KEEPER_LOST_NOTICE\|fn keeper_lost\|no longer keep your' -- crates apps docs`
      - `git grep -n 'give_held_hint\|fn window_attached\|fn attach_observer' -- crates/jetty-server/src`
      - `git grep -n 'child_args(\|fn parse_foreground\|keeper::link(' -- apps/server/src`
      - `git grep -n 'OverviewView {' -- crates apps tests tools` (the literals the new field breaks)
      - `git grep -n 'Row::Notice' -- crates/jetty-ui/src` and `git grep -n 'PROTO_VERSION: u32' -- crates`
- [ ] Ask for the owner's answer to both flags if it is not in the issues yet; build the defaults otherwise.

## Task 1: The tray helper is started by the thread that waits for it (#667)

- **Files:** `crates/jetty-platform/src/launch.rs`, `crates/jetty-platform/Cargo.toml` (the comment that names
  `spawn_reaped`'s warning, if it no longer fits), `apps/server/src/tray_helper.rs`.
- **Interfaces (Produces):** in `jetty_platform::launch`:
  `pub fn spawn_watched(cmd: Command, thread_name: &str, ended: impl FnOnce(io::Result<ExitStatus>) + Send + 'static) -> io::Result<()>`.
  - `ended` is called once, on the thread, with what waiting for the child gave. It is dropped uncalled when the
    function returns an error.
  - `spawn_reaped` calls it with a callback that logs a failed wait, as today. `spawn_reaped_on` gains the callback and
    stays the test seam.
- **Requirement:** `TrayLauncher::launch` is `spawn_watched(tray_command(..), "jetty-tray-wait", ..)`, its callback
  calling `exit.ended`. The "could not start the tray reaper thread" arm and its comment go. A thread that cannot start
  is a launch error with no child, which the server's next launch rule already retries
  (`a_launch_that_failed_is_retried_by_the_next_window`, `crates/jetty-server/tests/overview.rs`).
- **Tests** (`launch.rs`, beside `a_reaper_thread_that_cannot_start_is_an_error`, with `lists_its_tests()`):
  - `a_watched_spawn_reports_how_the_child_ended`: the callback's result arrives by `recv_timeout`, and is a success.
    With a program that exits non-zero (the test binary given an unknown option), it is `Ok` and not a success.
    Break: drop the callback.
  - `a_watch_that_cannot_start_reports_no_end`: `start` fails → `Err`, the callback's sender is gone with nothing sent.
    The same for a missing program, whose thread did run. Break: call `ended` on the error path.
- [ ] Red, implement, breaks, full gate. Commits
      `feat(jetty-platform): a spawn on its own thread can report how the child ended` and
      `fix(apps/server): the tray helper is not started without the thread that waits for it` (`Refs #667`).

## Task 2: The server keeps "crash protection is off" and tells its windows (#442)

- **Files:**
  - `crates/jetty-protocol/src/messages/views.rs`, `messages.rs`, `lib.rs` (export, version line, `PROTO_VERSION`);
    `tests/golden.rs`, `tests/samples/mod.rs`, `tests/external_construction.rs`.
  - Create `crates/jetty-server/src/router/crash_protection.rs` and `router/crash_protection/tests.rs`.
  - Modify `crates/jetty-server/src/config.rs`, `keeper.rs`, `lib.rs`, `overview_view.rs`, `router.rs`,
    `router/attach.rs`, `router/observers.rs`, `router/overview_actions.rs`, `router/connections/published.rs`;
    `tests/keeper.rs`.
- **Interfaces (Produces):**
  - `pub enum CrashProtectionOffView { KeeperLost, NoKeeper }` (`Copy`, `Eq`, serde), variants in that order, with
    `pub fn lines(self) -> [&'static str; 2]`: the copy.
  - `OverviewView::crash_protection_off: Option<CrashProtectionOffView>`, the last field.
  - `ServerConfig::crash_protection_off: Option<CrashProtectionOffView>`, `None` from `ServerConfig::new`.
  - `Router::crash_protection_ends(&mut self, why: CrashProtectionOffView)` in the new module, whose doc says what the
    state means, who is told, and that setting it back to `None` is all a server that regains a keeper needs.
- **Requirement:**
  - `crash_protection_ends`: if the state is already set, nothing. Otherwise set it, mark the Overview stale, and send
    the notice with `tell_windows`. With no window or empty window open, hold the notice instead.
  - `RouterMsg::KeeperLost` calls it with `KeeperLost`. `Router::new` sets the state from the config and holds its
    notice: no window can be open yet.
  - `overview_view` takes the state as an argument, as it takes `desktop`.
  - Held notices: `Published::held_hint` becomes a list of held lines, the desktop hint and this notice. The window that
    attaches next gets one `Notice`: the attach's own line if it has one, then the held lines, joined by `\n`. So
    `window_attached` takes that own line, and its two callers (`attach_as_asked`, `attach_empty_window`) no longer send
    it themselves. An overflowed window still leaves the held lines held, and the tray never takes them.
  - `KEEPER_LOST_NOTICE` and its export go. `KeeperEvents::lost`'s doc says what happens now.
- **Tests:**
  - Protocol: `an_empty_overview_is_pinned` and the full Overview pin gain one `00`, with one case each for
    `Some(KeeperLost)` (`01 00`) and `Some(NoKeeper)` (`01 01`). The Overview sample sets the field.
    `the_crash_protection_lines_are_the_agreed_copy` pins all four lines.
  - `router/crash_protection/tests.rs`, on `RouterHarness` (`router/test_support.rs`), reading `sent(w)`:
    - `a_lost_keeper_tells_every_open_window_once`: a window, an empty window (`AttachTo::Overview`) and a tray;
      `RouterMsg::KeeperLost` twice. The first two each get exactly one notice, the tray none. Break: `broadcast`.
    - `with_no_window_open_the_first_to_attach_is_told`: `KeeperLost`, then a tray, window 1 and window 2 attach. Only
      window 1 is told. Adversarial: an empty window attaching first is the one told. Break: no hold.
    - `a_server_configured_without_a_keeper_tells_its_first_window`: the config field set to `NoKeeper`.
    - `the_first_window_reads_its_own_notice_and_the_held_one`: two detached workspaces (the state
      `crates/jetty-server/tests/windows.rs:104` checks "Reattached …" in), a held desktop hint and
      the held crash notice. A `Default` attach gets one `Notice` whose lines are "Reattached …", the hint and the crash
      notice. The same through `attach_empty_window`. Break: send them apart.
  - `tests/keeper.rs`: `a_lost_keeper_tells_each_window_open_once` uses the new text. Both open windows and the later one
    then subscribe, and their Overview carries `Some(KeeperLost)`; before the loss it carried `None`. The later window
    still gets no notice. Break: forget `mark_stale` (subscribe before the loss to see it fail).
  - `desktop_hint_is_one_notice_and_is_held_without_a_window` (`tests/overview.rs`) stays green unchanged.
- [ ] Red, implement, breaks, full gate. Commits
      `feat(jetty-protocol): the Overview says when crash protection is off, and why` and
      `feat(jetty-server): crash protection being off is a lasting state, told to the windows open when it starts`
      (`Refs #442`). If the first alone does not build the workspace, fold them.

## Task 3: The Overview shows it as its first row (#442)

- **Files:** `crates/jetty-ui/src/overview/row_types.rs`, `model.rs`, `row_text.rs`, `rows/paint.rs` (`plain` only),
  `mod.rs` (the test module and its doc line), `tests.rs` (the `render` helper), `row_text_tests.rs` (one constructor),
  new `overview/crash_notice_tests.rs`, `app/overview_look_tests.rs`.
- **Interfaces:** `Row::Notice { text: String, detail: Option<String> }`. The desktop and cut notices have no detail.
- **Requirement:**
  - `notices(view)` puts the crash row first, its `text` and `detail` the two `lines()`.
  - A notice with a detail takes two lines (`ROW2_H`) at every width, whatever `[overview] rows` says. `texts` puts the
    detail in `RowText::sub`.
  - `plain` draws `sub`, when there is one, on the second line as `two_lines` does: a point smaller, in `self.dim`,
    elided at the right edge. Its match arm stays untouched (see "In flight beside this").
  - The row stays out of `selectable`, `key_of` and `row_actions`, as every notice is.
- **Tests:**
  - `crash_notice_tests.rs`, on the model of `cut_notice_tests.rs`:
    - `the_crash_notice_is_first_in_each_grouping_and_under_a_search`: with `truncated` and both desktop services
      missing as well, for both reasons. Break: push it last.
    - `a_protected_server_shows_no_crash_notice`: and a list built from `Some`, then given a view with `None`, loses the
      row at its next refresh, with the selection still on its terminal.
    - `the_crash_notice_takes_two_lines_at_every_width`: the row after it starts `ROW2_H` further down under each
      `Lines`, while a desktop notice still takes `ROW_H`. Break: leave `two_lines` as it is.
    - `the_crash_notice_is_never_selected`: Home, Arrow Up from the first selectable row and a click on it leave the
      selection where it was.
  - `overview_look_tests.rs`, from `styled(with_overview())` with the field set in its view:
    - `the_crash_notice_shows_both_lines`: both texts are drawn inside the row and neither galley is elided, for both
      reasons, at the tests' `AREA` (a 464-point list). First check that the test context has the chrome's Inter font
      (`crate::chrome::install_fonts`), and install it if not: the widths depend on it.
    - `a_narrow_list_cuts_the_crash_notice_inside_its_row`: in a window 400 points wide both lines are elided or fit,
      and nothing is drawn outside the row's rect.
    - Break for both: `plain` ignores `sub`.
  - One new `insta` snapshot beside `snapshot_missing_services_notice`.
- [ ] Red, implement, breaks, full gate. Commit
      `feat(jetty-ui): the Overview shows a lasting row while crash protection is off` (`Refs #442`).

## Task 4: A start without a keeper says so (#441)

- **Files:** `apps/server/src/log.rs`, `log/tests.rs`, `daemon.rs`, `daemon/keeper.rs` (one call), the daemon's tests
  (see Task 0), `main.rs`, `upgrade.rs`; `apps/server/tests/keeper.rs`; ADR-0050; `docs/user/workspaces.md`,
  `docs/user/notifications-and-tray.md`.
- **Interfaces:**
  - `log.rs`: `pub(crate) const NO_KEEPER_ARG: &str = "--no-keeper"`, and
    `pub(crate) enum KeeperArg<'a> { Unsaid, Started, Missing(&'a str) }`, which replaces `Foreground::keeper: bool` and
    `child_args`'s `keeper: bool`.
  - `KeeperArg::off(self, linked: bool) -> Option<CrashProtectionOffView>`: `NoKeeper` when the server should have a
    keeper (`Started` or `Missing`) and is not linked; else `None`.
- **Requirement:**
  - Grammar: `--foreground [--keeper [--take-over] | --no-keeper <why>] [--log <path>]`. `<why>` is one argument and may
    be anything, even text that starts with `--`.
  - On Linux, `start_in_background` hands its cause (`{cause:#}`, what it prints) to `start_plain`. Elsewhere
    `start_plain` passes `Unsaid`. The starter's stderr line stays.
  - `serve` logs `Missing`'s cause at `warn` once the log is open: "started without the keeper: terminals will not outlive
    a crash of this server".
  - `run_server` sets `cfg.crash_protection_off` by `off`, so the plain start, a failed link and `upgrade.rs`'s
    `serve_plain` without a link all follow one rule. Carry what it needs in `Base`.
- **Tests:**
  - `log/tests.rs`, `the_no_keeper_argument_carries_its_cause`: with and without `--log`. The cause `--log` is taken as
    the cause. Refused: no cause, `--keeper` with `--no-keeper` in either order, `--no-keeper x --take-over`. Hidden from
    `USAGE`. `off_is_only_for_a_server_that_should_have_a_keeper`: all three values, linked and not.
  - The daemon's tests: `the_daemonized_command_line_parses_as_a_foreground_run` runs over the three values.
  - `apps/server/tests/keeper.rs`, real processes. Lift the copied-executable start out of
    `a_missing_keeper_falls_back_to_a_plain_start` into a helper, with `config.toml` naming `/bin/sh` as `start_with`
    writes it:
    - `a_start_without_a_keeper_tells_its_first_window`: the first `Window` gets the `NoKeeper` notice. It and a second
      window subscribe, and both Overviews carry `Some(NoKeeper)`. The second gets no such notice before the answer to
      its `Sync`. `server.log` has the `warn` line, naming `jetty-keeper`. Break: pass `Unsaid`.
    - `a_restart_after_the_keeper_died_turns_protection_back_on`: `start`, a window subscribed (`None`), then the keeper
      killed. The window gets the `KeeperLost` notice and an Overview with `Some(KeeperLost)`. Stop the server, `start`
      again in the same sandbox: a new window's Overview carries `None`, and `Started::stop` passes. Break: `KeeperLost`
      leaves the state unset. If the restarted server is not protected, the copy is false: stop and bring the owner the
      finding.
    - In `the_server_is_the_keepers_child`, assert that the command line has no `--no-keeper`.
- **Docs:**
  - `main.rs`'s module doc: the flag, and what a server without a keeper tells its windows, in place of "one line on
    stderr says why" and "every window open then is told once".
  - ADR-0050: the bullets "A background start that no working keeper takes …" and "A server whose keeper goes runs on
    without one …", and Consequences (the constant, the tests). Add the flag's form and that an upgrade or a restart never
    carries it. Status `; revised <date> (#441, #442)` and a `## Revisions` entry quoting the replaced text.
  - `docs/user/workspaces.md`, "When the server crashes on Linux": replace the quoted old notice with the new one and the
    Overview row. Say how to restart: stop the server with `pkill -x jetty-server` (or log out), then open Jetty; the
    workspaces come back detached with a fresh shell in each folder. Say that Quit and End Everything clears them. Name
    `~/.local/state/jetty/server.log`.
  - `docs/user/notifications-and-tray.md`, "The Overview": one line on the row.
- [ ] Red, implement, breaks. Run `apps/server/tests/keeper.rs` 20 times in a row and report the count. Full gate.
      Commits `feat(apps/server): a server started without a keeper knows it, and why` and
      `docs: what Jetty says when crash protection is off` (`Refs #441`, `Refs #442`).

## Task 5: Close the plan

- [ ] **Follow-ups.** Before landing, do what the work and its reviews turned up in the files this plan changed, if it
      needs no owner decision and takes about half a day or less. File and recommend the rest. Known now:
      - Unless the owner answered flag 1 otherwise, file "The crash protection row offers Restart Jetty…". Content: only
        for `KeeperLost`; through `ClientApp::restart_server`; the row becomes selectable, so its text must read on the
        selection fill; every other window closes (`router/exit.rs`). Confirmation: "Restarting Jetty ends every running
        program, in detached workspaces too. The workspaces come back with a fresh shell in each terminal's folder.",
        button "Restart Jetty".
      - A desktop hint or another notice that arrives within 6 s still replaces the one shown: the window keeps only the
        newest. File it if a review finds a case that loses something the Overview does not show.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Run Task 0's `git log` from the old base, with
      `crates/jetty-ui/src/overview/rows/paint.rs` in view: if chrome-colours landed, the Notice arm is theirs and the
      second line must still use a guarded colour. Check that `PROTO_VERSION` is still the next free number. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count recorded.
- [ ] Write "## Ledger of rulings" here: the base sha, Task 0's counts and answers, each ruling. Commit
      `docs(plans): the crash notice plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:** close #442, #441 and #667 with `gh issue close N --comment "Landed in <sha>: <one line>"`. #441's says
      which windows are told. Comment on #443 that setting the router's state to `None` removes the row.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`, section by section: the state and its rules to
      `router/crash_protection.rs`'s module doc and ADR-0050, the reasons against a dismissal and a button to ADR-0050.
      `git grep -n 2026-12-15-crash-notice`, de-link, delete the file, name the sha that holds it, and land.
- [ ] **Clean up:** remove the worktree and the `plan/crash-notice` branch. Report the ledger, the counts and the issues
      filed.

## Ledger of rulings

Base: 3f428d8e. `PROTO_VERSION` 32 → 33. The owner approved both flags' defaults on 2026-12-15.

**Owner's decision during the work.** The first line lost "running": "Crash protection is off: programs end if the
Jetty server crashes." The approved line needed 466 points and the row has 420 at a 1200-point window, so it was cut in
the default window, which this plan also ruled out. The tables above keep the older line.

**Gates** (`scripts/check.sh`), by the shas before the rebase onto ff443616 (chrome-colours; one conflict, two sets of
added tests in `overview_look_tests.rs`, both kept):

| At | Result |
|---|---|
| 3f428d8e (Task 0) | Passed: 7115, Failed: 0, Ignored: 41; exit 1 at `cargo deny`, which could not reach github.com. Run again alone: ok. |
| 3ea6d9f2 (Task 2) | exit 0. Passed: 7126, Failed: 0, Ignored: 41 |
| 48b15c1b (Tasks 3, 4 and #679) | exit 0. Passed: 7153, Failed: 0, Ignored: 41 |

`apps/server/tests/keeper.rs`: 20 of 20 runs green, 9 passed each.

| Ruling | Why | Cost if wrong |
|---|---|---|
| The baseline counts as green. | Its one failing step was the network, and passed alone on the same tree. | None: `land.sh` runs it all again. |
| Task 2 builds on `Connections::give_attach_notice`. The crash notice is one more held slot, not a list. | The saved-state plan had landed the joining. A newer desktop hint must replace the held one. | One line's order. |
| The full gate ran after Tasks 2, 3–4 and at landing, not after each task. | Each task ran its crates' suites, clippy, docs and formatting. | A failure is found a task later. |
| A notice the only open window's queue refused is held for the next. | That window is being dropped, so nobody read it. | – |
| A server that regains a keeper (#443) sets the state to `None`, marks the Overview stale and drops a held notice. | "`None` is all" was not true of the code. | – |
| Any NUL is removed from the cause. | `Command` refuses an argument with one, and the start would fail for the sake of a message. | – |
| The guide gives only `pkill -x jetty-server`, not "or log out". | A server can outlive a login session. | – |
| The process tests set `JETTY_TRAY=0`. | They started a real tray helper on the developer's session bus. | – |
| #679 is done here for an opening window, by joining. | Both sides already joined notices this way; no design was needed. | One commit to revert. |
| A fallback shell's line and a failed start's line are held newest-only; a settings reload drops both, and a start that works drops the second. | Held without a bound they repeated, and outlived what they described. | Of several failures with no window left open, only the last is told; the log has them all. |
| With the first selectable row selected, the list scrolls to its top. | No key could bring the notices back into view. | A few lines in `ListState::scroll_to`. |
| "server.log says why" stays, though `JETTY_LOG=error` leaves the cause out. | Whoever lowers the level asked for fewer lines. | That user restarts with the default level. |

**Left to the owner:** the Restart button (flag 1), a notice's time or a queue of notices (#679), and where a reopened
Overview starts. Each is an issue.
