# Workspace Moves and Close Questions Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags (two, each with a default taken; answer before the task named):**
1. **Ordinary background jobs do not count as running (Task 3).** `npm run dev &` still ends without a question; only a
   background *agent* asks. Prompt themes keep helpers in the background for a shell's whole life (powerlevel10k's
   `gitstatusd`, zsh-async workers), so counting every job would ask at a plain prompt. Telling jobs from helpers needs
   the shell's own job list, which is a new integration mark.
2. **Switcher mode gets the "Moved to …" message too (Task 6).** #183 names single window mode. A menu move to a
   workspace no window shows makes the tab vanish in switcher mode in the same way, through the same line of code.

**Goal:** Closing asks exactly when a program would be lost (#173). A tab that leaves a window says where it went, with a
button to go there, and nothing claims a move that did not happen (#183, #98). A window in window mode is never switched
by a launch or the tray (#185). The scratch terminal no longer blocks adoption (#91). Paths believed right get tests
(#188, #98).

**Architecture:**
- **jetty-core:** one definition of "the lone terminal of a workspace", and one of "what a close ends".
- **jetty-server:** the server decides a close in one router turn: it looks at the terminals now, then closes or answers
  that a program is running. One `Router` function says whether a terminal is running; every flag and question uses it.
- **jetty-agents:** the host, which already recognises agents, also says when one runs behind the shell. All its
  `/proc` and file reads stay on its own thread.
- **jetty-ui:** the window asks the server to close and shows the question it gets back. The toast becomes two slots,
  the repo offer and "Moved to …", so neither replaces the other or a notice.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency and no new environment variable. One protocol bump.

**Spec:** the issues.
- #173: the close confirmation misses a program started with `exec`, one started less than one busy poll ago, an agent
  in the background, and "for the window's own close, terminals outside the window's workspace". "Verify each with a test
  before fixing."
- #183: "A short notice such as 'Moved to <workspace name>' (with a way to go there)".
- #185: "a window-mode window should never be switched by these paths. Consider checking the target window's own mode."
- #91: "`adopt_repo` counts the scratch terminal …, but `alone_in` doesn't", so such a terminal gets neither adoption
  nor an offer.
- #188: five untested paths. #98: what its last comment leaves open: the toast edges, the notice copy, the router tests.
- Found while planning, in the same code: a workspace that follows its lone terminal into another clone counts its own
  name as taken, and the toast's button names the repository, not the workspace the terminal goes to.

**Binding:** `docs/engineering/standards.md` §1.1, §1.3, §1.4, §2, §3; ADR-0019, ADR-0028, ADR-0029, ADR-0031, ADR-0038,
ADR-0044 (revised here where a task says so).

## Already done (close or trim at landing)

- **#188, item 1** (a preview hold sends no `SizeReleased`): obsolete. A preview no longer resizes anything: ADR-0043
  removed the message in 7a436a9c. `git grep SizeReleased -- crates apps` finds nothing.
- **#188, item 4**, names `poll_link`. It is now the line `self.empty.connected(conn.attach())` in
  `ClientApp::poll_server` (`crates/jetty-ui/src/app/connection.rs`). Still untested: Task 7.
- **#98:** the context host items (234018d4), `push`/`push_once`, the panic hook, `router/placement.rs` and `wire_name`,
  per its comment. Kept here: both toast edges, the notice copy, four router tests. Dropped: nothing. Filed: nothing.
- **#173, item 4** (the window's own close): no miss found. Closing a window only detaches (`Command::CloseWindow`,
  `app/command.rs:58`; `frame.rs:55` asks only after an aborted upgrade, which ends this window's own workspace). Task 4
  pins it, and from then on a close that names any workspace's terminal is checked by the server.

## Facts the tasks rest on (checked at 9d1090dc)

- **Both adoption faults are real.** Run as tests on a copy: with a scratch terminal `adopt_repo` returned no effect; a
  workspace `jetty` whose terminal moved from `/r/jetty` to `/other/jetty` was renamed `jetty-2`.
- **The busy flag is a poll old.** `StatusBoard::shell_in_foreground` answers from the last 500 ms sample
  (`status/board.rs`), and the window from the last `ForegroundBusy`. It is also wrong the other way: a program that
  ended within the poll still asks.
- **`exec` keeps the pid,** so `pid == shell_pid` (`board.rs`, `shell_owns`). The shell's command mark (`OSC 133;C`) is
  printed before the `exec`, and no prompt mark follows. `StatusEngine` then holds a command with no end.
- **A taken-over profile program reads as a shell.** Only `spawn_command` calls `mark_command` (`router/launch.rs:200`).
  The `Effect::AdoptTerminal` arm (`router.rs:462`) does not, so after an upgrade an `ssh` profile closes unasked.
- **The host forgets an agent the moment the shell is in front:** `AgentCmd::Foreground { shell: true }` samples the
  shell, finds no agent and sends `AgentEvent::Ended` (`jetty-agents/src/host.rs`, `on_cmd` and `detect`).
- **A shell's jobs are its children:** `/proc/<pid>/task/<tid>/children` lists them in one small read
  (`CONFIG_PROC_CHILDREN`, present here; other kernels NOT CHECKED).
- **`RepoOffer` carries the repository's id,** and the window drops it (`app/session.rs:181`). With the window's
  workspace list (`WorkspaceSummary::repo`) it can name the target. No wire change is needed for that.

## What counts as running

| Terminal | Asks? |
|---|---|
| A shell at its prompt, with or without integration | Never |
| A program, a nested shell or `sudo -s` in front | Yes, as today |
| A launched command (a profile's), also after an upgrade or a crash | Yes |
| A program started by `exec` from a shell with integration (`exec vim`, `exec claude`) | Yes, from its first moment |
| `exec fish`, `exec $SHELL`, a shell started from another's startup files | Never: the process is a shell |
| A shell running its own loop or builtin (`while :; do :; done`, `read`) | No, as today: it cannot be told from `exec zsh` with no integration |
| `exec` with integration off, or before the server took the terminal over | No. No mark says a command began. Documented |
| An agent in the background: `claude &`, or stopped with Ctrl+Z | Yes, within one agent tick (2 s) |
| Any other background job | No (flag 1) |
| A program whose process has ended, its exit not handled yet | No |
| A command typed but not yet read by the shell | No: nothing can know. It is milliseconds |

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #173: who decides a close | The window, from flags up to 500 ms old | The server, in the turn that closes. The window sends "close this unless something runs" and the server closes it or answers. A plain close costs the messages it costs today, and nothing can start between the look and the close. | Asking first, then closing: a round trip on every close and a race. Polling faster: idle cost, and still a gap. |
| #173: how `exec` is seen | Not seen | Two facts together: a marked command has not ended, and the process's name is no shell's. The name is read only while both the shell's pid is in front and a command runs, so an idle terminal costs nothing. | The name alone asks at a prompt for a shell Jetty does not know (xonsh runs as `python3`). The mark alone asks after `exec zsh`. |
| #173: what a shell's name is | – | The program this terminal was started with, or one of `sh bash dash zsh fish ksh mksh tcsh csh ash nu pwsh elvish xonsh`. Read from `comm`, which is readable for setuid programs too. | `/etc/shells` lists paths, misses Nix shells and is a file read. |
| #173: background agents | Not seen | The agent host looks at the shell's children on its 2 s tick, and only when the list changed. | On the router at the close: recognising an agent reads its session file, which can hang on a network home. |
| #173: what the flag on the wire means | A program is in front | "Closing this would end a running program", for `ForegroundBusy`, `OverviewTerminal::busy`, the "(running)" lists and the refused tab drop. Names unchanged. A held command is not offered while an agent runs behind that prompt; it is afterwards. | Two flags per terminal, and lists that contradict the question. |
| #183: the form | Nothing, or a notice line with no button | The toast (bottom right, 8 s, a button and ×), as the repo offer. The notice line takes no clicks by design and keeps only its newest text. | A clickable notice line blocks clicks on the pane under it and changes every notice. |
| #183: the copy | "Moved to *name*, open in another window." | Table below. Button: **Go to Workspace**. | – |
| #183: what the button does | – | `RaiseWorkspace`, through `reveal_with_token`: one message that switches here in switcher and single mode, raises the other window, or opens one, as each case needs. | `SwitchWorkspace` would swap two windows' workspaces when another window shows the target. |
| Two toasts at once | One slot, the newer wins | One slot per kind, stacked, the older nearest the corner so its button does not move. A newer "Moved to" replaces an older one: it answers the latest thing the user did. | A queue: a stale message shown seconds later. |
| #98: the toast over a dialog | Drawn above it, disabled | Not drawn while a dialog is open, and its 8 s stand still meanwhile. So it overlaps nothing and is not lost. | Drawn under the dialog's dimming: it can run out unread. |
| #185: whose mode counts | Any window's | The most recently used window's own. It is switched only if it said "single". | – |
| #185: that window has not said its mode yet | – | A launch's handoff trusts the launch, which read "single" from the settings. A window that attached by a handoff counts as single until it says otherwise. The tray opens a window. | Counting "not said" as window mode: a double click on Jetty's icon opens two windows in single mode. |
| #185: a handoff whose target is in window mode | Switched in place | The launch attaches as it asked and shows its own window. | Only raising it: `jetty --new-workspace` would do nothing. |
| #91: the rule | Two rules | The scratch terminal never counts. It belongs to the workspace, cannot be moved, and is already left out of offers (ADR-0028) and of the window's own "only terminal" rule (`only_terminal`). | Counting it everywhere: pressing F12 once stops adoption for good, and an offer is made that is refused. |
| Same-named clones | `jetty` becomes `jetty-2` | A workspace's own name is free to itself. | – |
| The move offer's button | Names the repository | Names the workspace the terminal goes to. | – |

**The copy** (*name* cut by `short_name`):

| What happened | Text |
|---|---|
| Moved, to a workspace no window shows | Moved to *name*. |
| Moved, to one another window shows | Moved to *name*, open in another window. |
| A new or reopened tab was placed in one another window shows | Opened in *name*, in another window. |
| Offer: a workspace has the repository | Move to *that workspace's name* workspace |
| Offer: none has it, and the repository's name is free | Move to *repo* workspace (as today) |
| Offer: none has it, and another workspace has that name | Move to a new *repo* workspace |

The close questions keep today's text. `close_question`'s three texts and the Overview's `"{title}" is still running.
Close it?` are unchanged.

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh workspace-moves`, then `cd ~/Solutions/jetty-workspace-moves`
  (branch `plan/workspace-moves`) or use absolute paths. Never the EnterWorktree tool. Never commit on `main`.
- **context-cwd, crash-notice, saved-state and handover-exit land first.** If one has not, stop and say so.
- TDD. Show each new test failing once against the break its step names, then revert the break.
- The gate is `scripts/check.sh`, with counts reported ("Passed: N, Failed: 0"). It can take an hour on this shared
  machine: between commits, the touched crates' tests, clippy, fmt and doc are enough. The full gate runs at each task's
  end and in `land.sh`.
- Conventional Commits scoped by crate, staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in tests: use `RouterHarness::at`, `wait_until`,
  `sync` and the agent tests' channel waits.
- The router reads `/proc/<pid>/comm` only where Task 2 says, and no other file. Nothing new runs per frame.
- The wire changes once, whichever task comes first: the next free `PROTO_VERSION` at execution time, no compatibility
  code. The copy above is exact.
- New tests go in new files: `tests/windows.rs`, `tests/workspaces.rs`, `session_tests.rs` and the inline tests of
  `lifecycle/workspaces.rs` and `app/command.rs` are all past 400 lines.
- **In flight beside this:** one engine or UI session, perhaps overview-polish or names-text. Files the two may share:
  `overview/{actions,row_text,overlay,tests}.rs`, `app.rs`, `docs/user/workspaces.md`. Keep edits there additive and
  rebase before landing. router-lock and server-leftovers follow in this lane.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it here at the end as "## Ledger of rulings".

## Review Focus

1. **A plain shell that asks.** bash, zsh and fish at a prompt, after `exec $SHELL`, with integration off, and with a
   prompt helper in the background. Pinned in Tasks 2 and 3.
2. **A close that does nothing.** The server always closes or answers, and an answer that finds another dialog open says
   so. Pinned in Task 4.
3. **Two messages at once.** An offer, a "Moved to" and a server notice in one turn are all readable. Pinned in Task 6.
4. **Double-clicking Jetty's icon in single window mode** shows one window, though the first has not sent its settings
   yet. Pinned in Task 5.
5. **Over the list's cap** (`MAX_WORKSPACES`), a new workspace is not in the window's list. "Moved to" must still show
   and work. Pinned in Task 6.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Confirm the order: `test -f crates/jetty-server/src/router/folders.rs`,
      `test -f crates/jetty-server/src/router/crash_protection.rs`, `test -f crates/jetty-core/src/lifecycle/start.rs`.
      Run `scripts/check.sh`; stop if it is not green. Record its counts in the ledger.
- [ ] `git log --oneline 9d1090dc..main -- crates/jetty-server crates/jetty-core/src/lifecycle crates/jetty-agents
      crates/jetty-ui/src/toast.rs crates/jetty-ui/src/app crates/jetty-ui/src/overview crates/jetty-protocol docs/adr`.
      Read each diff and adjust the tasks with a ruling. Known: `observe_cwds` is now `follow_folder`, `RouterMsg::Context`
      carries a `ContextAnswer`, `window_attached` takes the attach's own line, and the recording context service is in
      `router/test_support/context.rs`.
- [ ] Re-locate what this plan cites, and record it:
      - `git grep -n 'shell_owns\|shell_in_foreground\|shell_owns_now\|sampled_shell_foreground\|foreground_is_shell' -- crates`
      - `git grep -n 'any_single_window\|last_focused_window\|\.prefs\b' -- crates/jetty-server/src`
      - `git grep -n 'self\.deliver(\|self\.open_window(' -- crates/jetty-server/src`
      - `git grep -n 'ClientMsg::CloseT\|toast_text\|action_label(' -- crates`
      - `git grep -n 'ProcessLookup for\|TerminalIo for' -- crates apps tools` and `git grep -n 'PROTO_VERSION: u32'`
      - that `insert_saved` (`lifecycle/restore.rs`) keeps a taken-over terminal's `launched`.
- [ ] Ask for the owner's answer to both flags if the issues do not have it; build the defaults otherwise.

## Task 1: One rule for a workspace's lone terminal (#91)

- **Files:** `crates/jetty-core/src/lifecycle/workspaces.rs`, `lifecycle.rs` (the caller in `set_context`), new
  `lifecycle/workspaces/adopt_tests.rs`; `crates/jetty-server/tests/auto_workspace.rs` (one test); ADR-0044;
  `docs/user/workspaces.md`.
- **Interfaces:** `pub(super) fn lone_terminal(wk: &Workspace) -> Option<TerminalId>`: the only terminal of the only tab;
  the scratch terminal does not count. `alone_in(wk, t)` is `lone_terminal(wk) == Some(t)`. `adopt_repo` uses it.
  `repo_workspace_name(&self, base, of: Option<WorkspaceId>)`: `of`'s own name does not count as taken. `adopt_repo`
  passes its workspace; the other callers pass `None`.
- **Tests.** Pure move first: the `adopt_repo_*` tests to `adopt_tests.rs`, names unchanged. Then, with their helpers
  (`two_windows`, `first_terminal`, `ctx`):
  - `a_scratch_terminal_does_not_stop_adoption`: scratch started, then `jetty`'s context: adopted. Also with the scratch
    terminal in another repo, whose context changes nothing. Adversarial: two tabs, or a split, still adopt nothing.
    Break: `wk.terminals()`.
  - `a_lone_terminal_is_adopted_or_offered_never_neither`: for {scratch, none} × {repo free, repo taken}: a change of repo
    gives an adoption, or no offer because the repo is taken; a terminal with a neighbour gets the offer.
  - `following_into_a_clone_of_the_same_name_keeps_the_name`: `jetty` stays `jetty`. A workspace `jetty-2`, with another
    `jetty` open, stays `jetty-2`. A renamed one is untouched. Break: pass `None`.
  - Server, `auto_workspace.rs`: `a_window_with_a_scratch_terminal_adopts_its_repo`, from `cd_from_outside_any_repo_…`.
- **Docs:** ADR-0044's adoption bullet gains both rules, with a `## Revisions` entry. `docs/user/workspaces.md`: delete
  the limit "The scratch terminal blocks adoption".
- [ ] Move, red, implement, breaks, full gate. Commit
      `fix(jetty-core): the scratch terminal does not stop a workspace adopting its repo` (`Refs #91`).

## Task 2: A program that replaced the shell is running (#173)

- **Files:** `crates/jetty-term/src/ports/spawn.rs`; `crates/jetty-pty/src/io.rs`, new `io/shell_name.rs`,
  `testing/terminal.rs`; `crates/jetty-core/src/status.rs`; `crates/jetty-server/src/router/status/board.rs`,
  `status.rs`, `router.rs` (the adopt arm), new `router/status/running_tests.rs`;
  `crates/jetty-server/tests/shell_integration.rs` (one test); ADR-0019.
- **Interfaces:**
  - `TerminalIo::shell_replaced(&self) -> bool { false }`: "whether the process this terminal started is now a program
    that is not a shell (`exec`). One small `/proc` read; does not block." jetty-pty: false once the process ended or its
    name is unreadable; else by `jetty_platform::process_name` and the rule in the decisions table. The name of the
    program started is cut to 15 bytes as the kernel cuts it. The scripted terminal: `TerminalScript::set_replaced(bool)`.
  - `StatusEngine::command_running(&self) -> bool`.
  - `StatusBoard::shell_owns(&self, t, pid: Option<u32>, h: &dyn TerminalIo) -> bool`: as today, and not when
    `command_running` and `h.shell_replaced()`, asked in that order.
  - `Router::running_now(&self, t) -> bool`: asks the terminal now. `foreground_pid()` of `None` is **not** running;
    otherwise it is `!shell_owns`. (Task 3 adds the agent.)
- **Requirement:** the poll passes the new answer on to the status engine and the agent host, so an `exec`'d agent is
  detected. The adopt arm calls `mark_command` when the model's `launched` is not empty.
- [ ] **Verify #173 first,** with today's messages, on the unchanged code; record each result in the ledger.
      (1) `an_execed_program_is_running` fails. (2) After a poll, `set_foreground(Some(other))`: the window's last
      `ForegroundBusy` is still `false`, which is all a close looks at. (3) In `tests/host/detection.rs`'s state, claude in
      front and then the shell: the host sends `Ended` and nothing else. (4) Task 4's `closing_the_window_ends_nothing`
      passes. If one differs, stop and re-read its task.
- **Tests:**
  - `running_tests.rs`, on `RouterHarness` with a script, marks fed as `status/tests.rs` feeds them:
    - `an_execed_program_is_running`: a `CommandStart` mark, `set_replaced(true)`, the pid unchanged: after one poll the
      window has `busy: true` and the Overview's flag is set. Break: today's rule.
    - `a_shell_at_its_prompt_is_never_running`: no marks and `set_replaced(true)`; a start mark and `set_replaced(false)`
      (`exec zsh`, or a loop); start, end and prompt marks and `set_replaced(true)`. All false. Breaks: drop each half of
      the rule in turn.
    - `a_taken_over_profile_program_is_running`: the state of the `takeover` tests with `command: ["ssh", "box"]` saved.
      A taken-over plain shell is not. Break: no `mark_command`.
    - `an_ended_program_is_not_running_now`: `set_foreground(None)` → `running_now` is false.
  - `io/shell_name.rs`: each listed name; `zsh` started as `/opt/odd/my-long-named-shell` still matches itself cut; `vim`,
    `claude`, `node`, `python3` and an empty name do not.
  - `shell_integration.rs`, real bash: `exec_is_seen_and_a_new_shell_is_not`: type `exec cat` → busy. In a new tab type
    `exec bash`, then a program that waits for a line → busy; give it the line → not busy again, though bash's first
    command never got its end mark. The same with zsh and fish, as the other shell cases there do.
- **Docs:** ADR-0019's R17 bullets: the rule, the read's condition, and adopted commands.
- [ ] Red, implement, breaks, full gate. Commit
      `fix(jetty-server): a program that replaced the shell counts as running` (`Refs #173`).

## Task 3: An agent behind the shell is running (#173)

- **Files:** `crates/jetty-core/src/ports.rs`, `agent/event.rs`; `crates/jetty-platform/src/unix/procfs.rs` (its tests
  in a new file if context-cwd made `procfs/`); `crates/jetty-agents/src/processes.rs`, `host.rs`, `host/terminal.rs`, new
  `host/background.rs`, `tests/host/support.rs`, new `tests/host/background.rs`;
  `crates/jetty-server/src/router/agents.rs`, `agents/state.rs`, `refresh.rs`, `overview_actions.rs`, `panics.rs`
  (the event's arm), new `router/agents/background_tests.rs`; ADR-0019, ADR-0038.
- **Interfaces:**
  - `ProcessLookup::children(&self, pid: u32) -> Vec<u32>`, default none; `ProcFs::children` reads
    `<root>/<pid>/task/*/children`, every thread's, at most `MAX_GROUP_MEMBERS`.
  - `AgentEvent::Background { terminal: TerminalId, running: bool }`.
  - `Agents::background(&self, t) -> bool`. `Router::running(&self, t)`: the last sample, or a background agent, for the
    flags. `running_now` also counts the agent.
- **Requirement, host:** with the shell in front, at once and then on every tick, read its children. Only a child not
  looked at yet is sampled, with the members of its group (`npx`), by the existing `sample` and `recognised`. An
  unrecognised one is looked at on three ticks, since an agent writes its session file late. The event is sent on a
  change only. It ends when the recognised process is gone or its start time differs. A program taking the foreground
  clears the state on both sides, and the shell's return looks again.
- **Requirement, router:** a change re-sends that terminal's flag to its window and marks the Overview stale. `forget`
  drops it. `poll_busy`, `overview_now` and `retires_busy_scratch` (which uses `foreground_is_shell` today, so it also
  misses launched commands) use `running` / `running_now`. `answer_held` keeps its own rule.
- **Tests:**
  - `tests/host/background.rs`, with `FakeProcs` extended by children:
    - `a_stopped_agent_is_in_the_background`: claude in front, then the shell with claude its child → `Ended`, then
      `Background { running: true }`; gone → `false`. Break: no look at the shell's return.
    - `an_agent_started_behind_the_prompt_is_found`, also under `npm`, and one recognised only on its second tick.
    - `a_prompt_helper_is_not_an_agent`: `gitstatusd` and a `sleep` → no event over five ticks, and each sampled at most
      three times (count the lookups). Break: sample every tick.
    - `a_reused_pid_is_not_the_agent`: the same pid with other start ticks → `false`.
  - `ProcFs::children`: a fixture with two threads, and a real `sh` with a background `sleep`.
  - `background_tests.rs`, injecting the event: `a_background_agent_is_running`: the flag, the Overview and `running_now`;
    then the shell's poll leaves it; a program in front and back clears it; a closed terminal forgets it.
- **Idle cost:** `cargo run --release -p jetty-drainbench -- --idle 30 --services --terminals 30`, three runs here and at
  the merge base. Expected: no visible difference (one folder read per terminal per 2 s). On a busy machine write NOT
  MEASURED.
- [ ] Red, implement, breaks, full gate. Commits `feat(jetty-agents): the host says when an agent runs behind the shell`
      and `fix(jetty-server): an agent in the background counts as running` (`Refs #173`).

## Task 4: The server decides whether a close asks (#173)

- **Files:** `crates/jetty-protocol/src/messages/{client,server,views}.rs`, `lib.rs`, caps and samples; new
  `crates/jetty-core/src/closing.rs`; new `crates/jetty-server/src/router/closing.rs` with `closing/tests.rs`,
  `overview_actions.rs` (`is_row_action`, the dispatch); `crates/jetty-ui/src/command/close.rs`, `app/command.rs`, new
  `app/close.rs` with `close/tests.rs`, `app/session.rs`, `overview/actions.rs`; `tools/jetty-drainbench/src/client.rs`;
  every match the compiler names; the tests Task 0 listed; `docs/user/workspaces.md`.
- **Interfaces:**
  - `pub enum CloseTarget { Terminal(TerminalId), Tabs(WireVec<TabId, MAX_WORKSPACE_TERMINALS>) }`.
  - `ClientMsg::CloseUnlessRunning(CloseTarget)`; `ServerMsg::CloseAsks { target: CloseTarget, own: bool, scratch: bool }`:
    what runs among the target's terminals, and in the scratch terminal the close would end. At least one is true.
    `CloseTab` and `CloseTerminal` stay: they close, and are what a confirmed question sends.
  - `jetty_core`: `pub struct ClosedBy { pub terminals: Vec<TerminalId>, pub scratch: Option<TerminalId> }`,
    `Workspace::closing_tabs(&self, tabs: &[TabId]) -> ClosedBy`, `Workspace::closing_terminal(&self, t) -> ClosedBy`.
    They take over `tabs_close_ends`, `pane_close_ends` and their tests from jetty-ui.
- **Requirement, server:** a row action: any workspace, from a window or an empty one. Ids it does not know are skipped;
  with none left, nothing. If `running_now` is false for everything that ends, it does what the plain messages do, in this
  turn. Else it answers the requester and closes nothing.
- **Requirement, window:** `close_tabs`, `close_terminal` and the Overview's Close Terminal send the new message, and the
  window keeps the last one's target with the question its command asks today. `CloseAsks` opens the confirmation with
  that question when the target is the same, else with "in this pane" or "in this tab" (a second close was sent before
  the first was answered). `close_question` picks between it and the two scratch texts from `own` and `scratch`. If a
  dialog is open: the notice "Not closed: another dialog is open." After an aborted upgrade nothing changes: those
  closes always ask, locally.
- **Tests.** Server, `closing/tests.rs`, on `RouterHarness`:
  - `a_program_started_since_the_last_poll_is_asked_about`: poll, `set_foreground(Some(other))`, then the message, with no
    tick between: `CloseAsks { own: true, scratch: false }` and the tab stays. Break: use the last sample.
  - `a_program_that_just_ended_is_not_asked_about`: the reverse.
  - `closing_the_last_tab_asks_for_the_scratch_terminal`, all four combinations; not when another tab stays.
  - `close_other_tabs_closes_all_or_none`: three tabs, the third busy → nothing closed.
  - `a_terminal_of_another_windows_workspace_is_checked`, from a window, an empty window, and for a tab that moved to
    another window after the window drew it.
  - `an_unknown_target_changes_nothing`; `the_tray_cannot_close`.
  Window, `close/tests.rs`, from `with_workspace` and `with_overview`: each text; two closes sent before an answer; the confirmation sends the plain
  messages; a dialog already open gives the notice. `closing_the_window_ends_nothing`: a busy terminal here and one
  elsewhere, the window's close button and Close Window: only `Detach` is sent, no dialog.
- **Docs:** replace the limit "What counts as running" in `docs/user/workspaces.md` by the table above, in words.
- [ ] Red, implement, breaks, full gate. Commits `feat(jetty-protocol): a close that asks when a program is running` and
      `fix(jetty-server,jetty-ui): the server decides whether a close asks` (`Refs #173`); fold them if the first does not
      build alone.

## Task 5: Only a window in single window mode is switched (#185)

- **Files:** `crates/jetty-server/src/router/connections.rs`, `connections/connection.rs`, `attach.rs`, `observers.rs`,
  `workspaces.rs` (`set_prefs`, `open_window`), `handoff.rs` (doc), new `router/single_window_tests.rs`; ADR-0031.
- **Interfaces:** `Connection::prefs` becomes what the window said, `None` until `SetPrefs`; readers get the default
  through one accessor. `Connections::single_window_target(&self, handoff: bool) -> Option<WindowId>`:
  `last_focused_window()` if its own mode is single, or, for a handoff, if it has said none. `any_single_window` goes.
- **Requirement:** `open_window` (the tray) uses `single_window_target(false)`, `attach` uses `(true)`. A `Handoff` with no
  target attaches as it asks, and that connection starts as having said `Single`, also when the attach was held first
  (an upgrade, `reattach`).
- **Tests (`single_window_tests.rs`, `RouterHarness`):**
  - `a_window_back_in_window_mode_is_not_switched`: windows 1 and 2 single, 2 used last, then 2 says window mode. A tray
    `Reveal` of a detached terminal → the tray gets `OpenWindow`, 2 keeps its workspace. The same for each
    `HandoffRequest`: the launch is attached, with no `HandedOff`. Break: `any_single_window`.
  - The reverse, 1 in window mode and 2 single and used last: 2 is switched.
  - `a_second_launch_before_the_first_window_says_its_mode_is_handed_off`: two handoffs, no `SetPrefs`. Break: count "not
    said" as window mode. A tray `Reveal` at that moment is shown in the first window too. Break: drop the starting mode.
  - The handoff and tray tests of `tests/windows.rs` and `tests/workspaces.rs` stay green unchanged.
- **Docs:** ADR-0031: "while any window is in single window mode" becomes the rule above, with a `## Revisions` entry.
- [ ] Red, implement, breaks, full gate. Commit
      `fix(jetty-server): a launch or the tray switches only a window in single window mode` (`Refs #185`).

## Task 6: A tab that leaves the window says where it went (#183, #98)

- **Files:** `crates/jetty-protocol/src/messages/{server,views}.rs`, caps and samples; `crates/jetty-server/src/router/`
  `workspaces.rs`, `windows.rs`, `overview_actions.rs`, new `router/placed_tests.rs`; `crates/jetty-ui/src/toast.rs`,
  `app/workspaces.rs` (the drawing moves to a new `app/toasts.rs` with `toasts/tests.rs`), `app/session.rs`,
  `app/settings_dialog.rs`, `overview/row_text.rs`, `overview/menu_state.rs`; the existing tests that assert the old
  notice, or none; ADR-0028, ADR-0031; `docs/user/workspaces.md`, `docs/user/notifications-and-tray.md`.
- **Interfaces:**
  - `ServerMsg::Placed { workspace: WorkspaceId, name: WireName, what: PlacedView, elsewhere: bool }`,
    `pub enum PlacedView { Moved, Opened }`. `elsewhere`: another window shows it.
  - `Router::deliver` takes `what: PlacedView`; `reveal`, `raise_workspace` and `reopen_detached` never lead to a message,
    since what they deliver is detached and followed.
  - `Toasts`: one slot for the offer, one for `Placed`; `visible(now)` gives both, oldest first. `cover(now)` /
    `uncover(now)` stop and restart their time.
  - `toast::offer_label(repo: &str, repo_name: &str, list: &[WorkspaceSummary]) -> String`: the copy table's last three
    rows. `toast_text` gives only the message.
- **Requirement, server:** `Placed` goes to the requester when what it moved or opened is not in its window and no window
  opens for it: `deliver`'s "another window" arm, its switcher and single arm when not followed, and `open_window`'s
  single arm (a tab moved or dropped out). The old notice goes. A full workspace sends only its refusal.
- **Requirement, window:**
  - Go to Workspace calls `reveal_with_token(Bring::Workspace(..))`, dismisses the toast and closes this window's Overview.
  - The `Placed` toast goes when this window shows that workspace, or when a list that had the workspace no longer does.
    A workspace missing from its first list does not count: the list is cut at `MAX_WORKSPACES`.
  - Turning auto workspace per repo off dismisses the offer, in `on_settings_loaded`; `Placed` stays.
  - While a dialog is open neither is drawn and their time stands still.
  - The offer's button and the Overview row menu's "Move to … workspace" both use `offer_label`, with the repository's id.
- **Tests.** Server, `placed_tests.rs`, each with the full list of messages the window got:
  - `a_move_out_of_sight_is_told`: for single and switcher × {Move Tab to Workspace: new, existing detached; Move Pane}, and
    for single × {Move Tab to New Window, a pane, an unclaimed drop, a drop with no other window}: one `Placed`, `Moved`,
    not elsewhere, with the new workspace's id and name. Break: today's empty arm.
  - `a_move_to_another_windows_workspace_is_told` in all three modes: `elsewhere`, and no `Notice`.
  - `a_new_tab_placed_in_another_windows_workspace_was_not_moved`: `Opened`, for a launch and a reopened session. From the
    state of `new_tab_in_another_repo_goes_to_that_repos_workspace`, its destination shown in a second window.
  - `nothing_is_said_when_it_is_in_view`: window mode (a window opens), a followed move, a refusal, a claimed drop.
  Window, `toasts/tests.rs` and `toast.rs`:
  - `an_offer_a_move_and_a_notice_are_all_shown`: the three messages in one drain: three texts drawn, no two rects
    overlap, at `AREA` and 400 points wide. Break: one slot.
  - `go_to_workspace_brings_it`: a click sends one `RaiseWorkspace`; on the server side the round trip in each mode
    (switches here; raises the other window; opens one) is one test in `placed_tests.rs`.
  - `a_dialog_hides_the_toasts_and_stops_their_time`: 7 s shown, a dialog for 60 s, then 1 s left.
    `the_repo_toast_takes_no_focus_while_a_dialog_is_open` stays green.
  - `turning_auto_off_takes_the_offer_away`; `a_move_is_told_though_the_list_was_cut`; `the_message_goes_once_its_workspace_is_here`.
  - `the_offer_names_the_workspace_it_goes_to`: the three rows, a renamed workspace, and a 256-character name cut.
- **Docs:** ADR-0028's D6 table, its Offers bullet and ADR-0031's "Every open goes to the window instead", each with a
  `## Revisions` entry quoting the old text. The user guide's two tables and "The move offer".
- [ ] Red, implement, breaks, full gate. Take screenshots of both toasts together for the owner, in a sandboxed window
      (`XDG_*` and the socket redirected). Commits
      `feat(jetty-server,jetty-ui): a tab that leaves the window says where it went` (`Refs #183`, `Refs #98`) and
      `fix(jetty-ui): the move offer names the workspace it goes to` (`Refs #98`).

## Task 7: Tests for paths believed right (#188, #98)

Each is expected to pass at once. Show it failing against the break named. If one fails before its break, the fix belongs
here, as its own `fix` commit.

- **Server** (new `router/workspaces/move_tests.rs`, and beside the tests named):
  - `raising_an_unknown_workspace_does_nothing`: from a window, an empty window and the tray, for an id never used and one
    just closed: nothing is sent or changed. Break: deliver without the lookup.
  - `moving_the_only_tab_changes_nothing`: to a new and an existing workspace, and a lone pane. Break: `alone_in` false.
  - `moving_to_a_workspace_that_closed_changes_nothing`: the tab stays, and no `Placed`.
  - `a_move_to_a_detached_workspace_in_window_mode_opens_it`: `OpenWindow` with that id, no `Placed`.
  - `the_router_wakes_for_a_waiting_placement`, beside `placement_falls_back_after_the_wait`: with `next_poll` an hour
    away, `next_wake` is the wait's end. Break: drop `next_placement` from `next_wake`.
  - `closing_a_terminal_forgets_its_context_before_it_exits`: with the recording context service, a `CloseTerminal` whose
    script never reports an exit is still forgotten once; a later exit adds none. Break: the `KillTerminal` forget.
- **Window:**
  - `handoff.rs`: `a_silent_server_means_a_window_after_the_wait`: `serve_once` with no replies and a wait of 50 ms →
    `Attached`, state `Ready`. Break: loop on at zero.
  - `app/connection/tests.rs`: `a_late_handed_off_closes_the_window`: an app on such a connection gets `HandedOff` → the
    frame's output has `ViewportCommand::Close` and no `Detach` is sent.
  - `app/empty_window/tests.rs`: `a_window_learns_at_connect_whether_it_is_empty`: `connects_to` with each attach:
    `Overview` → no workspace; `Default` → not empty. Break: remove the `empty.connected` call.
  - `menus/tests.rs`, with `MenuRig`: the drawn tab menu in single mode has no "New Window" entry and in switcher mode has
    it. `new_button.rs`: the same for the drawn list. Break: pass `WindowMode::Switcher` at each call in the app.
- [ ] Breaks, full gate. Commit `test(jetty-server,jetty-ui): paths the UI feedback round left untested` (`Refs #188`,
      `Refs #98`).

## Task 8: Close the plan

- [ ] **Follow-ups.** Before landing, do what the work and its reviews turned up in the files this plan changed, if it
      needs no owner decision and takes about half a day or less. Land it with this work or as a second landing. Defer
      only what needs a ruling, a hand check, an upstream post or a new design, what another wave-3 session covers, or
      what is larger. File each deferred item and recommend it. Known now:
      - File, unless flag 1 was answered otherwise: "Closing does not ask about background jobs", with the mark it needs.
      - If overview-polish filed "The toast and the row menu name the repo …", comment that both are done here. What is
        left is the tab's accessible label (`describe_tab`).
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Run Task 0's `git log` from the old base and re-read what
      touched these files. Check that `PROTO_VERSION` is still the next free number. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count recorded.
- [ ] Write "## Ledger of rulings" here: the base sha, Task 0's counts and answers, #173's four results, each
      ruling. Commit `docs(plans): the workspace moves plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close N --comment "Landed in <sha>: <one line>"` for #91, #173 (naming the cases that still do
      not ask), #183, #185, #188 (item 1 was obsolete since 7a436a9c) and #98.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`: "What counts as running" goes to
      `router/closing.rs`'s module doc and ADR-0019, the decisions to the ADR each task names. `git grep -n
      2026-12-15-workspace-moves`, de-link, delete the file, name the sha of its last version, and land that.
- [ ] **Clean up:** remove the worktree and the `plan/workspace-moves` branch. Report the ledger, the counts and the
      issues filed.

## Ledger of rulings

Base 7eb1dc1e; rebased onto 905edee4 (overview-polish) and 5d0dccb9 (names-text) between tasks, because Tasks 4 to 6 edit
files those rewrote. Gate at the base: Passed: 7249, Failed: 0, Ignored: 41. After each task: 7257, 7269, 7284, 7380, 7387,
7431, 7442; after the final fix wave: Passed: 7454, Failed: 0, Ignored: 41.

**#173 verified first, on the unchanged code.** (1) An `exec`ed program: the window's last busy flag is false; wanted true.
(2) A program started after a poll is unseen until the next. (3) claude in front, then the shell: the host sends `Ended` and
nothing else. (4) Closing a window with a busy terminal sends only `Detach`, with no dialog. All as the plan expected.

**Idle cost** (`jetty-drainbench --idle 30 --services --terminals 30`, release, three runs each, load 5 to 13): 35.2, 34.0 and
36.3 ms at 5d0dccb9; 37.0, 37.4 and 37.6 ms with this work. 0.12 % of a core against 0.12 to 0.13 %.

**Rulings** (each: what, why, cost if wrong):
1. The agent host also sends `Background { running: false }` when a program takes the foreground: an event in flight could leave
   the router at true for good. Cost: a redundant event.
2. The Overview shows a terminal as running only after its first poll, as before: an existing test relies on it. Cost: no flag
   for the first 500 ms.
3. An agent that ended but that its shell has not reaped (dash at an idle prompt) counts as running until the next prompt.
   bash, zsh and fish reap at once. Cost: one needless question in dash.
4. `exec` of a shell outside the list (yash, busybox's) counts as running for the terminal's life; documented. Cost: a
   question at that shell's prompt.
5. The protocol and the close decision are one commit: the first does not build alone.
6. An answer that a program is running, arriving under the upgrade's overlay, is kept and asked when the overlay goes: an
   abort replays a held close before the window hears of it. Cost: one list in the window.
7. The same close sent twice asks once, with no notice. The general question for several tabs is Close Other Tabs' text.
8. A launch that names a workspace a window already shows raises that window whatever its mode: nothing is switched, and
   attaching as asked would be refused. Cost: remove `handoff_target`'s first half.
9. The notice line moves above the toasts where they would overlap. Cost: one offset.
10. The upgrade's overlay covers the toasts too; a reconnect forgets both; `Placed` for a workspace already shown here is
    ignored, because a view can overtake the message.
11. Go to Workspace in a window that shows only the Overview does what that window's Open does: takes a detached workspace in,
    or raises the other window and closes.
12. The row menu shows a cut offer label whole on hover; the toast does not.
13. A closed terminal's exit no longer forgets its context a second time: a test of Task 7 found it.
14. After an aborted upgrade, a raise, a reveal or a move to a new window that would leave this window's terminals unseen is
    held back, and the "Moved to" toast goes. Older than this plan in part; same function, same failure.
15. Launches that waited for the relaunched windows are handed to a window at release, one included (a test pinned that one as
    a second window). At the wait's bound each still opens its own (ADR-0055). Cost: revert one commit.
16. Not done: telling of a tab whose repo was not found and whose window left the workspace meanwhile. It lands where it was
    asked for, and the message needs copy the owner has not seen.
17. Not done: reusing the toasts' laid-out text between frames. They are up for 8 s, and frame-allocs owns per-frame costs.
