# Upgrade Handoff Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** "Upgrade…" hands every running terminal, its screen and the workspaces from an older server to the new
build's server, relaunches the old windows as the new build, and falls back step by step instead of failing (#373).
Linux only; builds from before the keeper are out of scope.

**Architecture:**
- **Who talks to whom.** No build ever speaks another build's client protocol:
  - The new window → `jetty-server --take-over` (the starter) → the keeper: `StartServer` with `--take-over`.
  - The new server → the keeper: `TakeOver`. The keeper creates a `SOCK_SEQPACKET` socketpair and gives one end to
    the old server (`HandoffRequested`) and one to the new (`HandoffChannel`).
  - Old ↔ new server: the **handoff protocol** over that pair.
  - The old server → its own windows, in their own protocol: `Upgrading`, `Relaunch`, `UpgradeAborted`.
- **The handoff protocol** (`jetty-protocol::handoff`) has a frozen part every build keeps (`Hello`, `Welcome`,
  `Refused`, `Ready`, `Abort`, `Released`) and a versioned state part (`Layout`, `Screen`, `Listeners`,
  `StateDone`). A version mismatch skips the state part (fallback step 3) but still commits.
- **Sequence** (ADR-0037 "The handoff"):
  1. Old: pause every terminal's reader after its current batch, drop window input, freeze the layout saver, save
     the layout to disk once, send `Upgrading` to every window.
  2. Old → new: `Welcome`, the layout as bytes (`jetty-persist`'s format, chunked), each terminal's
     `TermState::state_as_vt()` (chunked), the listener and lock fds (`server.sock` listener, `hooks.sock` listener,
     `server.lock`, `state.lock`), `StateDone`.
  3. New: `TakeTerminals { from }` from the keeper (fds, pidfds, ids), build each terminal paused with its screen
     parsed from the VT bytes, restore the layout keeping every saved id, then `Ready { kept_layout }`.
  4. Old: send each window `Relaunch`, stop accepting without unlinking socket files, close everything else, send
     `Released`, exit 0 without saving state.
  5. New: on `Released`, resume every reader, start accepting on the received listeners.
  6. Abort (any failure before `Released` on the new side, or before `Ready` arrives on the old side): the new server
     exits; the old resumes readers and input, unfreezes the saver and sends `UpgradeAborted`.
- **Fallback steps** (decided by the new server): state part decoded with the layout → 1; layout bytes rejected
  (newer format, corrupt) → 2, all terminals in a detached "Recovered" workspace with their screens; handoff version
  mismatch → 3, layout from disk if readable else "Recovered", blank screens and `SIGWINCH`; terminals not
  obtainable from the keeper or any failure before `Ready` → 4, abort.

**Tech Stack:** Rust 1.100, edition 2024; existing crates; postcard; rustix (`memfd`/`fs` features already enabled
for the clipboard fd). No new dependency.

**Spec:** ADR-0037 (`docs/adr/0037-a-keeper-holds-terminals-and-upgrades-hand-them-over.md`, all of "The handoff",
"Fallback steps", "Nothing runs unseen") and issue #373. **Binding:** `docs/engineering/standards.md`; ADR-0014 (one
process per window), ADR-0015, ADR-0029 (wire rules), ADR-0031 (the existing *launch* handoff: a different thing
with the same word; this plan names its types `Takeover*`/`Upgrade*` to keep them apart), ADR-0034.

**Lands after:** the VT state writer (#371, `2026-12-10-vt-state-writer.md`), the keeper (#372, landed: `apps/keeper`,
`crates/jetty-protocol/src/keeper.rs`, `apps/server/src/keeper.rs`), and review plans 17 (ui app split) and 18 (ui
overview), which rewrite the client files this plan edits. Task 0 stops until all four are on `main`.

## Global Constraints

- No build speaks another build's client protocol; cross-build contracts are only the keeper protocol, the handoff
  protocol's frozen part, `jetty-persist`'s layout format and VT.
- The old server exits only after it sent `Released`; the new server reads PTYs only after it received `Released`.
  At no moment do two servers read one PTY.
- Every wait in the sequence has a bound: `TAKEOVER_STATE_WAIT` 10 s for the state part, `RELAUNCH_FLUSH` 2 s for
  windows, `PAUSE_WAIT` 2 s for a reader to park. A bound passing is an abort before `Ready`, and a plain exit after
  it (the new server owns everything by then).
- Wire changes follow the rules in force (`jetty-protocol`'s docs, ADR-0029): bump `PROTO_VERSION`, pin bytes and
  samples.
- Gate: `scripts/check.sh`; feature plan.

## Owner decisions taken by this plan

| # | Decision | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| 1 | How the two servers meet | **A socketpair from the keeper.** No listening path to squat or check; the keeper already knows both servers. | A fixed `handoff.sock`: a second endpoint with its own peer checks and stale-file rules. |
| 2 | Ids across the handoff | **Every saved id is kept** (workspace, tab, terminal), in every restore, not only a handoff: the layout gains workspace and tab ids (layout version bump) and the id generator starts after the largest. Windows then relaunch with `--attach-workspace <id>` alone; active tab and focus come from the layout. | Mapping old ids to new ones in the relaunch: a table the old server would need from the new. |
| 3 | What a window relaunch carries | **`--attach-workspace <id>`** (or `--overview` for an Overview-only window), an activation token, and the clipboard and primary-selection text the window owns through an inherited memfd (`--clipboard-fd N`, at most 1 MiB each, else not carried). | Env vars: `MAX_ARG_STRLEN` caps them at 128 KiB and they leak into children. |
| 4 | How a window relaunches | **`exec` of the new client** built with the existing `window_command` (token handling included). The window process is replaced; ADR-0014's one process per window holds. | Spawn then exit: two windows for a moment and a lost focus chain. |
| 5 | When "Upgrade…" is offered | **When the keeper lists the old server with a handoff version** (`ServerInfo`). Otherwise the banner keeps "Restart Now…" (ADR-0015), as for a server from before the keeper. | Offering it blindly: a click that can only fail. |
| 6 | A failed upgrade's choices (step 4) | **The new window shows "The new build couldn't take over" with "End Old Terminals…" (confirmation listing them) and "Keep Old Build" (closes this window).** The old windows show ADR-0037's warning banner and confirm every close with the list; New Window and Detach are off until the next successful upgrade. | — |
| 7 | Terminals of an older server in the new build's Overview | **A section "Held by an older build"**: command line from `/proc/<pid>/cmdline`, and an End action that asks the keeper to end it (SIGHUP through the pidfd, SIGKILL after 2 s, its copy closed). | — |
| 8 | Fault injection for the abort tests | **A cargo feature `takeover-faults` on `jetty-server-app`**, enabled only by its own tests' build, reading `JETTY_TAKEOVER_FAIL=<stage>`; `install.sh` builds without it. | Untested aborts: the path that protects the user's work runs first in production. |
| 9 | The newer client's first message to an older server | **The client waits for `Welcome` before sending `Attach`** when the server's version is unknown, so a refused client never attaches (today the older server attaches it, and `AttachTo::Default` can create a workspace and a shell that nobody sees). Task 0 reproduces this; if review plan 13 already fixed it, this task is dropped. | The upgrade carries a stray workspace into the new build each time. |

## Review Focus

1. **A program writing during the pause**: bytes written while no reader runs wait in the kernel's PTY buffer and
   must appear on the new screen after `Released`, not be lost or doubled. Pinned in Task 9.
2. **A window that is mid-paste or mid-drag when `Upgrading` arrives**: its input is dropped by the old server and
   the overlay blocks more; nothing half-typed reaches a shell. Pinned in Task 7 (`input_after_upgrading_is_not_sent`).
3. **The old server crashing mid-handoff**: the keeper must give its terminals to the waiting new server (step 3),
   not restart another server. Pinned in Task 4.
4. **A dialog open in an old window** (consent, held command, End Workspace, Settings with unsaved edits): cancelled
   without answering; the new server asks again where it needs to. Pinned in Task 7.
5. **Two upgrades at once** (two new windows both press Upgrade): the second gets "an upgrade is in progress" and
   retries after it. Pinned in Task 4.

## Ledger

The executor keeps rulings (deviations, with reason and cost if wrong) here and reports them when the plan ends.

---

### Task 0: Pre-flight

- [ ] **Step 1:** Stop unless `2026-12-10-vt-state-writer.md`, `2026-12-10-review-17-ui-app-split.md` and
  `2026-12-10-review-18-ui-overview.md` are gone from `main`'s `docs/superpowers/plans/` (the keeper, #372, has
  landed).
- [ ] **Step 2:** Re-locate, recording moves in the Ledger: `banner()`, `BannerAction`, `restart_server`,
  `spawn_restart`, `drop_dialog_on_reconnect`, `copy_targets`/`CopyTarget`, `window_command`, `parse_args`
  (`jetty-ui`, `apps/client`); `ServerMsg`, `ClientMsg`, `OverviewView`, `PROTO_VERSION`, `tests/samples`
  (`jetty-protocol`); `Listening::start`/`stop`, `HookListener` (and its drop removing the file), `LayoutSaver`,
  `restore_layouts`, `Router::run` (`jetty-server`, `jetty-agents`); `Feeder::run` (`jetty-pty`);
  `TermState` (`jetty-term`); `TerminalKeeper`, `ToKeeper`, `FromKeeper`, `Table` (the keeper's:
  `crates/jetty-server/src/keeper.rs`, `crates/jetty-protocol/src/keeper.rs`, `apps/keeper/src/table.rs`).
- [ ] **Step 3:** Reproduce decision 9: a client whose `PROTO_VERSION` is one above the server's connects with
  `AttachTo::Default` to a server with no workspace; count workspaces after it is refused. Record the result; if
  none is created, mark Task 1 dropped in the Ledger.
- [ ] **Step 4:** `scripts/check.sh`; counts.

### Task 1: A refused client never attaches (decision 9)

**Files:** `crates/jetty-protocol/src/handshake.rs` (`client_handshake`), its tests; `crates/jetty-ui/src/conn.rs`.

- [ ] **Step 1:** Failing test (protocol): `a_client_sends_attach_only_after_an_accepted_welcome`, with a scripted
  server that answers `Welcome` at a version the client refuses: no `Attach` frame was written.
- [ ] **Step 2:** It fails. **Step 3:** Implement. **Step 4:** Passes, with the server tests' handshake counts.
- [ ] **Step 5:** Commit `fix(jetty-protocol,jetty-ui): a refused client never attaches (Refs #373)`.

### Task 2: Layouts carry every id, and travel as bytes

**Files:** `crates/jetty-core/src/saved.rs`, `crates/jetty-core/src/lifecycle/restore.rs`,
`crates/jetty-persist/src/layouts.rs` (`VERSION` +1 and its migrate step), tests beside each.

**Interfaces (produced):** `SavedWorkspace::id: Option<WorkspaceId>`, `SavedTab::id: Option<TabId>`;
`Model::restore` keeps every present id and starts each generator after the largest; `pub fn encode_layout(&SavedLayout)
-> Vec<u8>` and `pub fn decode_layout(&[u8]) -> Result<SavedLayout, StoreError>` in `jetty-persist` (the file store
uses them; `decode_layout` migrates and refuses a newer version with `StoreError::Newer`).

- [ ] **Step 1:** Failing tests: `restore_keeps_saved_workspace_tab_and_terminal_ids`,
  `ids_generated_after_restore_never_collide`, `a_previous_version_layout_migrates_without_ids`,
  `decode_refuses_a_newer_version`, `encode_then_decode_is_identity`.
- [ ] **Step 2:** They fail. **Step 3:** Implement. **Step 4:** Pass; counts.
- [ ] **Step 5:** Commit `feat(jetty-core,jetty-persist): saved layouts keep every id and encode to bytes (Refs #373)`.

### Task 3: The handoff protocol and the keeper's new messages

**Files:** Create `crates/jetty-protocol/src/handoff.rs`, `crates/jetty-protocol/tests/handoff.rs`; modify
`crates/jetty-protocol/src/keeper.rs` and its tests.

**Interfaces (produced):**
- `pub const TAKEOVER_PROTO: u32 = 1;` `pub enum Takeover { Hello { proto }, Welcome { proto, build: String },
  Refused { proto }, Layout { chunk: Vec<u8>, last: bool }, Screen { terminal: TerminalId, chunk: Vec<u8>, last:
  bool }, Listeners, StateDone, Ready { kept_layout: bool }, Abort { reason: String }, Released }`. Frozen part:
  `Hello`, `Welcome`, `Refused`, `Ready`, `Abort`, `Released` (variant indices and fields pinned by hand-written
  bytes). `Listeners` carries 4 fds; `fd_count()` as in `keeper.rs`. Chunks at most `TAKEOVER_CHUNK` (60 KiB).
- Keeper, appended: `ToKeeper::{ ServerInfo { takeover_proto: u32, build: String }, TakeOver { client: Vec<u8> },
  TakeTerminals { from: u32 }, ListServers, End { server: u32, terminal: TerminalId }, TakeOverResult { ok:
  bool, text: String } }`; `FromKeeper::{ HandoffRequested { client: Vec<u8> }, HandoffChannel, Server { pid: u32, takeover_proto: u32, build: String }, ServersDone,
  TakeOverDone { ok: bool, text: String }, Busy }`. `HandoffRequested` and `HandoffChannel` carry 1 fd each;
  `TakeTerminals` is answered with the keeper's `Orphan` items (2 fds each) then `OrphansDone`; the held terminals come from the keeper's shipped
  `List`, answered by one `Held { terminals: Vec<HeldTerminal { terminal, server, pid }> }` (no fds); `ListServers` with `Server` items then `ServersDone`. `client` is the new
  client binary's path, which the old server puts in each `Relaunch`.

- [ ] **Step 1:** Failing tests: `the_frozen_takeover_messages_keep_their_bytes`, `every_takeover_message_round_trips`,
  `chunks_over_the_cap_are_refused`, `the_keeper_hello_is_still_frozen`, `new_keeper_messages_round_trip`,
  `fd_counts_are_pinned`.
- [ ] **Step 2:** They fail. **Step 3:** Implement. **Step 4:** Pass.
- [ ] **Step 5:** Commit `feat(jetty-protocol): the takeover protocol and the keeper's upgrade messages (Refs #373)`.

### Task 4: The keeper brokers an upgrade

**Files:** `apps/keeper/src/table.rs` (+ tests), `apps/keeper/src/main.rs`, `apps/keeper/tests/keeper.rs`.

**Interfaces:** `Table` gains `begin_takeover(new: u32) -> Result<u32 /* old */, Busy>`, `take_terminals(from, to)`,
`end_takeover(ok)`; `server_exited` returns `Decision::Wait` for the old server while a takeover is in progress and
gives its terminals to the waiting new server.

- [ ] **Step 1:** Failing tests: `takeover_pairs_the_new_server_with_the_current_one`,
  `a_second_takeover_is_busy` (Review Focus 5), `the_old_server_dying_mid_takeover_gives_its_terminals_to_the_new_one`
  (Review Focus 3), `take_terminals_moves_ownership_and_returns_the_fds`, `end_signals_then_kills_and_closes_the_copy`,
  `servers_lists_each_with_its_takeover_version`.
- [ ] **Step 2:** They fail. **Step 3:** Implement; the socketpair is created with `jetty-platform`'s seqpacket
  helpers. **Step 4:** Pass.
- [ ] **Step 5:** Commit `feat(apps/keeper): the keeper brokers an upgrade between two servers (Refs #373)`.

### Task 5: Pausing terminals and building a terminal from VT

**Files:** `crates/jetty-pty` (`TerminalIo::pause`/`resume`; `Feeder::run` gains a gate; `AdoptSpec::paused`),
`crates/jetty-term/src/term.rs`.

**Interfaces (produced):** `fn pause(&self) -> Result<(), PtyError>` (returns once the reader is parked after its
current batch, bound `PAUSE_WAIT`); `fn resume(&self)`; `AdoptSpec { …, paused: bool, screen: Option<Vec<u8>> }`;
`TermState::from_vt(config: Config, bytes: &[u8]) -> TermState`.

- [ ] **Step 1:** Failing tests: `a_paused_terminal_reads_nothing_until_resumed` (bytes written while paused appear
  after resume, once: Review Focus 1), `pause_waits_for_the_batch_in_flight`, `an_adopted_terminal_starts_with_its_screen`,
  `from_vt_recreates_the_state_as_vt_output`.
- [ ] **Step 2:** They fail. **Step 3:** Implement; the gate costs one atomic load per batch on the hot path, no
  lock. **Step 4:** Pass.
- [ ] **Step 5:** Commit `feat(jetty-pty,jetty-term): terminals pause and start from a screen (Refs #373)`.

### Task 6: The old server's side

**Files:** `crates/jetty-server/src/router/takeover.rs` (new), `router.rs` (`RouterMsg::Takeover`), the keeper
adapter in `apps/server/src/keeper.rs` (routes `HandoffRequested`), `crates/jetty-server/src/listener.rs`
(`Listening::release(self) -> OwnedFd` stops accepting without unlinking), `crates/jetty-agents/src/hook_listener.rs`
(`release(self) -> OwnedFd`, no unlink), `jetty-platform` lock types (`into_fd`).

**Interfaces:** `enum TakeoverState { Idle, Paused, AwaitingReady, Released }` on the router; protocol
`ServerMsg::Upgrading`, `ServerMsg::Relaunch { exe: WirePath, args: Vec<WireArg> }`, `ServerMsg::UpgradeAborted {
text: WireText<MAX_NOTICE> }` (bump `PROTO_VERSION`, samples, golden).

- [ ] **Step 1:** Failing tests (in-process server, the takeover peer scripted over a socketpair):
  `a_takeover_request_pauses_terminals_and_tells_windows`, `the_state_part_sends_the_layout_each_screen_and_four_fds`,
  `ready_relaunches_every_window_then_releases_and_exits_without_saving`, `abort_resumes_terminals_and_tells_windows`,
  `a_peer_that_goes_silent_is_an_abort_after_the_bound`, `released_listeners_keep_their_socket_files`.
- [ ] **Step 2:** They fail. **Step 3:** Implement. Relaunch args per decision 3; the executable is
  `HandoffRequested.client`. **Step 4:** Pass.
- [ ] **Step 5:** Commit `feat(jetty-server,jetty-agents,jetty-protocol): an older server hands itself over (Refs #373)`.

### Task 7: The new server's side and the fallback steps

**Files:** `crates/jetty-server/src/router/takeover.rs`, `apps/server/src/main.rs` (`--take-over`: `serve` takes the
received listeners and locks instead of taking its own), `apps/server/src/keeper.rs`.

- [ ] **Step 1:** Failing tests (scripted old peer): `step_1_restores_the_layout_with_screens_and_keeps_ids`,
  `step_2_a_rejected_layout_puts_every_terminal_in_recovered_with_screens`,
  `step_3_a_version_mismatch_restores_from_disk_with_blank_screens`,
  `step_4_terminals_unobtainable_aborts_before_ready`, `nothing_is_read_before_released`,
  `released_starts_accepting_on_the_received_listener`; with `takeover-faults`: an abort injected at each stage
  leaves the old peer told `Abort`.
- [ ] **Step 2:** They fail. **Step 3:** Implement; `Ready.kept_layout` is false at steps 2 and 3 when "Recovered"
  holds everything. **Step 4:** Pass.
- [ ] **Step 5:** Commit `feat(jetty-server,apps/server): the new server takes over, with its fallback steps (Refs #373)`.

### Task 8: The windows

**Files:** `crates/jetty-ui` (banner, session, dialogs, a new `app/upgrade.rs`), `apps/client/src/main.rs`
(`--clipboard-fd`, `exec`), `jetty-platform` (`text_memfd(text) -> io::Result<OwnedFd>` without `CLOEXEC`).

- [ ] **Step 1:** Failing tests (`ClientApp::for_test`):
  - `an_older_server_with_a_takeover_version_offers_upgrade` and `without_one_offers_restart_now` (decision 5).
  - `upgrading_shows_the_overlay_and_drops_every_dialog_unanswered` (Review Focus 4: consent, held, End Workspace,
    Settings each).
  - `input_after_upgrading_is_not_sent` (Review Focus 2).
  - `relaunch_builds_the_window_command_with_token_and_clipboard_fd`.
  - `upgrade_aborted_shows_the_warning_and_closes_confirm_with_the_list`,
    `new_window_and_detach_are_off_after_an_abort`.
  - `a_failed_upgrade_offers_end_old_terminals_and_keep_old_build` (decision 6).
  - `the_clipboard_fd_is_read_and_set_at_start`.
- [ ] **Step 2:** They fail. **Step 3:** Implement; the window remembers the text it last put on the clipboard and
  the primary selection (it does not today) so it can carry them. **Step 4:** Pass.
- [ ] **Step 5:** Commit `feat(jetty-ui,apps/client): Upgrade…, the overlay, the relaunch and the warnings (Refs #373)`.

### Task 9: The Overview's older terminals, and the end-to-end tests

**Files:** `crates/jetty-protocol` (`OverviewView` gains `older: Vec<OlderTerminalView { pid, command: WireText }>`
by the wire rules; `ClientMsg::EndOlderTerminal { pid }`), `crates/jetty-server/src/overview_view.rs`,
`crates/jetty-ui/src/overview/model.rs` (`Row::Older`, after the notices), `apps/server/tests/upgrade.rs`.

- [ ] **Step 1:** Failing unit tests: `older_terminals_list_after_the_notices`, `end_older_terminal_asks_the_keeper`.
- [ ] **Step 2:** End-to-end tests (two `jetty-server` processes of this build, sandboxed as
  `apps/server/tests/keeper.rs` does; a protocol client drives them):
  - `an_upgrade_keeps_a_busy_shell_and_its_screen`: a shell printing a counter; after the upgrade the counter keeps
    rising and the screen's earlier lines are there (Review Focus 1).
  - `an_upgrade_keeps_a_full_screen_programs_modes`: a program that enables the alternate screen, mouse reporting
    and bracketed paste (`printf '\033[?1049h\033[?1000h\033[?2004h'; cat`), then after the upgrade the new
    server's terminal reports all three modes and a typed line reaches `cat`.
  - `an_aborted_upgrade_leaves_the_old_server_working` (feature `takeover-faults`, each stage).
  - `a_relaunch_names_the_workspace_the_window_showed`.
- [ ] **Step 3:** Run each once with the step it pins disabled to see it fail; restore.
- [ ] **Step 4:** All pass; counts.
- [ ] **Step 5:** Commit `test(apps/server): upgrades end to end; feat: older terminals in the Overview (Refs #373)`.

### Task 10: Owner checks, docs, landing

- [ ] **Step 1:** Owner check on a real desktop (not in the gate): upgrade with two windows and an Overview window
  open; the windows come back focused where they were; the clipboard and primary selection survive (Wayland, then
  X11). Record results in the Ledger; a failure is a bug issue before landing.
- [ ] **Step 2:** `docs/user/workspaces.md`: Upgrade…, what comes back, the fallback messages, the older-build
  section of the Overview.
- [ ] **Step 3:** Rebase, rebuild, `scripts/check.sh`, counts; report the Ledger.
- [ ] **Step 4:** Land with `scripts/land.sh`; close #373 with the sha; retire this plan and, once all three plans
  have landed, nothing else (ADR-0037 is the record).
