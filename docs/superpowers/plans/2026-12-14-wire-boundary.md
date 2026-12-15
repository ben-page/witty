# Wire Boundary Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** none open. The owner ruled #368/#367 on 2026-12-13 (refuse with a notice; the Overview says it was
cut) and moved #369's decode amplification to the performance wave. The notice copy below is this plan's.
**No `PROTO_VERSION` bump:** no task changes a wire type (see the decisions table). If execution finds one must,
take the next free number then (`grep -n 'pub const PROTO_VERSION' crates/jetty-protocol/src/lib.rs`), add its
history line, and add no compatibility machinery (v1 is a private release candidate).

**Goal:** A window's queue budget weighs what it holds (#104, #341 item 3), Show included. A workspace never holds
more terminals than the wire carries, and a request past the cap is refused with a notice (#368). The Overview says
when it was cut (#367). A consent question left open by a lost window is asked again (#103). Plus #369's small
items and #341's edge case.

**Architecture:**
- jetty-protocol: `encoded_len(&ServerMsg)`, the postcard body size, via `postcard::serialized_size` (no new
  dependency).
- jetty-server `client.rs`: every counted message weighs its encoded size plus the size of a queue slot. A query
  weighs its own size. A `Show` is counted too.
- jetty-core: invariant 7, "a workspace holds at most `MAX_WORKSPACE_TERMINALS` terminals". Every op that adds a
  terminal to a workspace refuses past it with `Effect::WorkspaceFull(ws)` and changes nothing. Restore and
  recovery split at the cap.
- jetty-server router: `WorkspaceFull` becomes a notice. It also tracks consent questions asked of each window and
  holds them again when that window goes.
- jetty-ui: an Overview notice row when `truncated`. A refused first launch is said only when the attach can use it.

**Tech Stack:** Rust 1.100, edition 2024; postcard 1.2 (`serialized_size`, ungated). No new dependency.

**Spec:** the issues, paraphrased (lines at f40bc55b):
- #104: `queued_size` (`crates/jetty-server/src/client.rs:85-123`) weighs `Activity`, `ActivityOutput` (text up to
  1 MiB), `ConsentRequest` and every other non-text variant at `QUEUED_OVERHEAD` (64, `:81`) alone. Review note:
  `Outgoing::Show` is neither counted nor coalesced (`Outbox::show`, `:513-516`).
- #341 item 3: `query_size` (`client.rs:227-230`) weighs a boxed `Query` at 64 plus its text. Edge case:
  `Session::forget` (`session.rs:377-386`) drops a waiting query's state only for a panicked terminal. A query on a
  healthy terminal is stepped after the exit; if that step panics, `stop_reading` (`:528-542`) puts the id back in
  `panicked` for good.
- #368: `MAX_WORKSPACE_TERMINALS` (`crates/jetty-core/src/model.rs:125-127`): "Nothing in the model enforces it
  yet". `view.rs:35-40,66-75` cut tabs and terminals separately; `convert.rs:111-118` cuts a layout's nodes. Ruling:
  "A new tab or split past a workspace's cap is refused with a notice."
- #367: the server sets `OverviewView::truncated` (`overview_view.rs:91-95`); no jetty-ui code reads it
  (`grep -rn truncated crates/jetty-ui/src/overview` prints nothing). Wanted: one quiet line, "Showing the first
  1024 terminals".
- #369: (a) `AnswerHeld`/`LinkAt` panics blame nobody (`router/panics.rs:126-131`). (b) `CutWarning` is not re-armed
  when a cut ends unwatched (`overview_actions.rs:312-315` returns before `note_overview_cut`), and names
  `MAX_OVERVIEW_TERMINALS` whichever cap stopped the build. (c) `Room.tabs` never trips (`overview_view.rs:19-58`).
  (d) `position_at_line` is test-only. (e) Decode amplification. (f) The over-cap `Link` decode test covers only
  `Url` (`caps/tests.rs:590-615`). (g) A refused profile launch is noticed even when the attach makes no workspace
  (`app/new.rs:245`); `reconnect_launch` paths untested. (h) Silent drops: key text over 64 bytes, an over-cap
  search query.
- #103: the router sends `ConsentRequest` once (`router/agents.rs:212-217, 249-254`) and forgets it. The host marks
  the question asked and pending (`jetty-agents/src/host/consent.rs:121-122`). A window that closes answers Not now
  (`app/dialog_slot.rs:325-327`). A lost connection answers nothing, so the question is never asked again this run.
  Comment: held questions taken for a window dropped mid-loop are lost too.

**Already done (close or trim at landing):**
- #341 items 1-2: landed in 00e82fec (issue comment).
- #369 (h), the search half: not silent. A query over the cap shows `SearchStatus::BadQuery`
  (`crates/jetty-ui/src/search.rs:235-239`; `grep -n BadQuery crates/jetty-ui/src/search.rs`).
- #367, the tray half: the tray lists at most 30 terminals and marks "more" (`crates/jetty-tray/src/menu.rs:74`,
  `terminal_entries`). A cut Overview always holds exactly 1024 terminals (Task 6's proof), so the tray says "more"
  already.

**Left out, with a destination (filed in Task 8):** #369 (e): the performance wave, as the owner ruled. #369 (d):
`crates/jetty-term/src/query.rs` belongs to the vt-search-pin plan. #369 (g)'s `reconnect_launch` test:
`app/connection.rs` belongs to the window-connection plan.

**Binding:** `docs/engineering/standards.md` §1.5 (caps and budgets), §2, §3; ADR-0019 (consent), ADR-0029
(protocol versions).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| How a counted message is weighed | Text fields of 6 variants + 64 | `size_of::<Outgoing>()` + `encoded_len` (the bytes the session will write). Exhaustive by construction: a new variant is weighed without a new arm. Two size walks per message, never for `TermUpdate` (the session writes those directly). | Per-variant arms: each new variant is another silent 64 (how #104 happened). |
| `Show` | Uncounted | Counted: slot + `len × size_of::<Shown>()`. A refused `Show` marks the window overflowed. `Forget` stays uncounted (one per exit, 8 bytes) and the module doc says so. | Coalescing `Show`: it reorders the visible set against queries. |
| Where the workspace cap is enforced | Nowhere | Invariant 7 in jetty-core, checked after every mutating call in core's tests. Every growth op refuses with `WorkspaceFull`. The wire cut becomes unreachable: no cut-consistency code. | Only cutting views consistently: a workspace the window cannot show whole. Refusing only in the router: restore, recovery and moves stay unbounded. |
| An over-cap saved workspace, and orphans past the cap | Restored whole | Tabs in order while they fit, the scratch last if room remains. A skipped leaf's program, if adopted, goes to "Recovered"; a skipped fresh shell is not started (`warn` logged). Recovery fills one "Recovered" per cap. | Restoring whole: breaks invariant 7, and a view would have to cut. |
| Refusal notice: text and target | None | `Workspace “{name}” is full: it holds 1,024 terminals, the most a workspace can.` Sent to the window showing it, else to every window (`tell_windows`), as a failed start is told today. A refused move or placement neither switches nor raises. | Only the requester: `apply` does not know the requester, so every caller would carry it. |
| #367 line | Nothing | A `Row::Notice` (the desktop-services row, top of the list): `Showing the first 1,024 terminals.` A const assert pins the cap the text names. | A new row kind and painter for one line. |
| #369 (b) "names the wrong cap" | Two dead budgets | Proven unreachable: each listed workspace or tab holds ≥ 1 terminal, and `MAX_WORKSPACES >= MAX_OVERVIEW_TERMINALS` (asserted). So `Room` keeps the terminal budget alone. The warning re-arms when the Overview goes unwatched. | A wire field naming the cap: a protocol bump for a case that cannot occur. |
| #103: who re-asks | Nobody | The router. `Agents` keeps the questions asked per window until answered. When that window goes (`remove_connection`, `close_window`), each goes back to held, then to the terminal's holder at once if it has one. The answer clears every copy for its adapter. No jetty-agents change. | Host-side re-ask: a new `AgentCmd` in agent-port's crate, and the host does not know about windows. |
| #369 (h) key text | Silent `None` | `debug_assert!` in `KeyRouter::send_press`: `route_press` sends longer text as `Text`. | — |
| `PROTO_VERSION` | 30 | Unchanged (no wire type changes). | A bump with no wire change only refuses old clients. |

## Global Constraints

- Worktree: `scripts/new-worktree.sh wire-boundary`, then work in `~/Solutions/jetty-wire-boundary` (absolute paths;
  never the EnterWorktree tool). Never commit on `main`.
- TDD. Show every new test failing once against the break its step names, then revert the break.
- Gate: `scripts/check.sh` green at each task's end and in `land.sh`, counts reported ("Passed: N, Failed: 0").
  Between commits inside a task, the touched crates' `cargo test -p`, clippy, fmt and doc are enough.
- Conventional Commits scoped by crate, staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests; no sleep as synchronisation (use `Sync`, `recv_timeout(LIVENESS)`). Nothing
  new blocks the router, a session's write loop or the render loop.
- A test file over ~400 lines that a task adds to is split first (Task 1).
- Shared files, edited append-only or one arm/line: `crates/jetty-protocol/src/lib.rs` (a re-export),
  `crates/jetty-server/src/router.rs` (`apply`'s arm), `router/commands.rs` (the `Consent` arm),
  `router/test_support.rs`, `crates/jetty-ui/src/overview/mod.rs` (a `mod` line), `docs/user/workspaces.md`,
  `docs/user/agents.md`.
- Neighbour: the window-connection plan runs after this lands and owns `crates/jetty-ui/src/conn/*` and
  `app/connection.rs`. This plan touches neither. Its one nearby edit is `app/new.rs`, a single line.
- **Untouched:** `git diff main...HEAD -- apps crates/jetty-protocol/src/keeper.rs crates/jetty-agents
  crates/jetty-term crates/jetty-vt crates/jetty-context crates/jetty-config crates/jetty-platform tools
  crates/jetty-server/src/query.rs crates/jetty-server/src/router/takeover crates/jetty-server/src/router/launch.rs
  crates/jetty-server/src/router/reattach.rs crates/jetty-ui/src/conn crates/jetty-ui/src/app/connection.rs
  crates/jetty-ui/src/settings_dialog` prints nothing at every task.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it here as "## Ledger of rulings" at the end.

## Review Focus

1. **A legitimate slow window dropped sooner.** Real weights mean 64 queued 1 MiB `ActivityOutput`s fill 64 MiB.
   A window that reads at all drains far faster. Task 3's tests pin that the count returns to 0.
2. **Count and uncount must agree.** Every path that takes a counted item (`session.rs` both loops,
   `test_support.rs`, the queries' answers) uncounts with the same function. Task 3's zero-drift test covers each.
3. **A refusal that still moves something.** `reopen_closed` must check room before it takes the record, and a move
   before it takes the tab. Task 4's adversarial cases assert that the model is unchanged.
4. **A re-asked question shown twice.** A reconnecting window clears its queue and drops the dialog
   (`app/session.rs:42-50`), and a new window has a new id, so no window holds two copies. Task 5 asserts one
   `ConsentRequest` per window.
5. **The size walk's cost on the router thread** (one `serialized_size` per counted message, twice): NOT MEASURED;
   the performance wave's router profile covers it.

---

## Task 0: Pre-flight

- [ ] Create the worktree and run `scripts/check.sh`; stop if it is not green. Record its counts.
- [ ] `git log --oneline f40bc55b..main -- crates/jetty-server crates/jetty-core/src/lifecycle crates/jetty-core/src/model.rs crates/jetty-protocol crates/jetty-ui/src/overview crates/jetty-ui/src/app/new.rs crates/jetty-ui/src/input_router.rs`.
      Read each change against this plan; rule on any conflict.
- [ ] Re-locate every cited line with `grep -n`: `fn queued_size`, `QUEUED_OVERHEAD`, `fn query_size`,
      `pub(crate) fn show`, `fn consent_needed`, `fn terminals_entered`, `fn remove_connection`, `fn close_window`,
      `fn new_tab_with`, `fn split_with`, `fn toggle_scratch`, `fn reopen_closed`, `fn move_tab_to_workspace`,
      `fn move_tab_to`, `fn move_terminal_to_workspace`, `fn recover`, `fn recover_late`, `fn restore_workspace`,
      `struct Room`, `fn publish_overview`, `AnswerHeld`, `fn forget` (session), `fn note_refused_launch`,
      `fn send_press`, `fn notices`.
- [ ] Confirm `pub fn serialized_size` in `~/.cargo/registry/src/*/postcard-1.*/src/ser/mod.rs` and its
      `pub use` in `lib.rs` (`experimental`). Record `PROTO_VERSION` (30 at writing).
- [ ] `wc -l` of every file Task 1 splits. Record which are still over 400.

## Task 1: Split the test files this plan adds to (pure moves)

- **Files:** each move keeps names and assertions; only `mod`/`use` lines and `pub(super)` change.
  1. `crates/jetty-server/src/client.rs`: the in-file `mod tests` → `client/tests.rs`.
  2. `crates/jetty-server/tests/agents.rs` → `tests/agents/main.rs`. `FakeAgents`, `Harness`, `id`, `key`,
     `consent_needed`, `detach` and the other helpers go to `tests/agents/support.rs`. The three consent tests
     (`consent_request_held_until_terminal_shown`, `oversize_consent_request_is_dropped`,
     `an_over_long_consent_summary_is_cut_not_dropped`) go to `tests/agents/consent.rs`.
  3. `crates/jetty-server/src/router/panics.rs`: the classifier tests (`a_terminals_own_messages_*`,
     `a_command_blames_*`, `exits_new_tabs_*`, `a_command_that_adds_*`, `a_command_is_blamed_on_*`,
     `cross_window_commands_*`) → `router/panics/blame_tests.rs`.
  4. `crates/jetty-server/src/session/queries/tests.rs`:
     `a_query_waiting_on_a_panicked_terminal_is_not_read_after_its_exit` → `session/queries/tests/exit.rs`. The
     fixture goes `pub(super)`.
  5. `crates/jetty-protocol/src/caps/tests.rs`: `over_cap_link_fields_are_refused_while_decoding` →
     `caps/tests/links.rs`.
- [ ] Count before and after with the same filter per crate, e.g. `cargo test -p jetty-server --lib client::` and
      `cargo test -p jetty-server --test agents`. The counts must be equal. Run the untouched check and
      `scripts/check.sh`. Commit per crate:
      - `refactor(jetty-server): tests the wire-boundary work adds to load from their own files`;
      - `refactor(jetty-protocol): the link cap tests load from their own file`.

      Both carry `Refs #104 #103 #369`.

## Task 2: The encoded size; the Link cap test; the layout cut pinned (jetty-protocol)

- **Files:** `crates/jetty-protocol/src/framing.rs`, `framing/tests.rs`, `lib.rs` (re-export), `convert.rs`,
  `caps/limits.rs` and `messages/views.rs` (docs only), `caps/tests/links.rs`.
- **Interfaces:** `pub fn encoded_len(msg: &ServerMsg) -> Option<usize>`: the body length `write_msg` writes, not
  counting the 4-byte header. `None` when the message cannot be encoded.
- **Tests:**
  - `framing/tests.rs`, `encoded_len_is_the_body_write_msg_writes`: for each message below, `encoded_len(m)` equals
    the length of `write_msg`'s output minus 4:
    - a `Notice`;
    - an `ActivityOutput` of `MAX_ACTIVITY_OUTPUT` bytes;
    - a `ConsentRequest` with 16 KiB `path` and `addition`;
    - an `Activity` of `MAX_ACTIVITY_ENTRIES` entries;
    - a `Workspaces` list;
    - a `Synced`.

    Break: return the length with the header.
  - `links.rs`, `every_link_target_kind_is_capped_while_decoding`: `File.path`, `RefusedScheme` and `RefusedHost` at
    `MAX_LINK_BYTES` decode; one byte over is a cap refusal (`cap_refusal`). Build the bytes by hand, as the moved
    `Url` test does. Break: give `File.path` the cap `MAX_LINK_BYTES + 1`.
- [ ] `convert.rs`:
  - add `const _: () = assert!(MAX_LAYOUT_NODES >= 2 * MAX_WORKSPACE_TERMINALS - 1);`;
  - rewrite the comment at `From<&Layout>`: a tab holds at most a workspace's cap (core invariant 7), so the cut
    never happens.

  Fix the docs on `MAX_WORKSPACE_TERMINALS` (`limits.rs`) and `WorkspaceView::terminals` (`views.rs:41`) the same
  way.
- [ ] Red, implement, breaks, gate. Commit `feat(jetty-protocol): the encoded size of a server message` (`Refs #104 #369`).

## Task 3: The queue budget weighs what it holds (jetty-server, #104, #341 item 3)

- **Files:** `crates/jetty-server/src/client.rs`, `client/tests.rs`, `session.rs` (the two `Outgoing::Show` arms),
  `router/test_support.rs` (its drain), `router/terminals/output.rs` (`show`), `router/refresh.rs`
  (`show_streamed`), `router/refresh/tests.rs` (new).
- **Interfaces:**
  - `const QUEUED_OVERHEAD: usize = size_of::<Outgoing>()`.
  - `queued_size(msg) = QUEUED_OVERHEAD + encoded_len(msg).unwrap_or(0)`. Comment: an unencodable message is refused
    by the session's write.
  - `query_size(q) = QUEUED_OVERHEAD + size_of::<Query>() + q.held()`.
  - `Outbox::show(&self, list: Vec<Shown>) -> bool`: counted as `show_size(len) = QUEUED_OVERHEAD + len *
    size_of::<Shown>()`; false over budget or once the session ended.
  - `Latest::uncount_show(&self, len: usize)`. Test accessor: `#[cfg(test)] Latest::queued_bytes()`.
  - `Terminals::show` returns the bool. `Router::show_streamed` takes `&mut self` and marks the window overflowed
    on false.
  - Rewrite the module doc's budget paragraph. Counted: every message but the coalesced ones, a query, a `Sync`, a
    `Show`. Uncounted: `Forget`, `Close`, `Latest`.
- **Tests (`client/tests.rs`):**
  - `an_activity_output_weighs_its_text`. Budget `{ bytes: 2 * MAX_ACTIVITY_OUTPUT, msgs: 4096 }`; three
    `ActivityOutput`s of `MAX_ACTIVITY_OUTPUT` bytes; the third `msg` returns false. Break: `queued_size` ignores
    `encoded_len`.
  - `a_consent_request_and_an_activity_batch_weigh_their_text`: each weighs ≥ its `encoded_len` and >
    `QUEUED_OVERHEAD + 32 KiB` (two 16 KiB fields; 1000 16 KiB commands).
  - `a_query_weighs_at_least_itself`: `query_size(&q) >= size_of::<Query>()` for a `Text` query (`Query::new(t,
    None, Ask::Text { .. }, limit)`).
  - `a_show_is_counted_until_taken`. Budget `msgs: 1`: two `show`s are accepted, a third refused. After the
    session-side take (`uncount_show`), one is accepted again.
  - `the_count_returns_to_zero_when_all_is_taken`. Queue a notification, three counted messages, a query, a `Sync`
    and a `Show`. Take each as the session does (the `written` helper, `uncount_query`, `uncount_show`). Then
    `queued_bytes() == 0 && queued_msgs() == 0`. Break: uncount a `Show` by 0 bytes.
  - `router/refresh/tests.rs` (new; `#[cfg(test)] mod tests;` in `refresh.rs`):
    `a_window_whose_queue_refuses_a_show_is_dropped`. State:
    `RouterHarness` with `cfg.queue_budget = QueueBudget { bytes: usize::MAX, msgs: 2 }`, window 1 with two tabs.
    Do not drain it; `SelectTab` back and forth until `h.cuts(1) == 1`, within a bounded loop of 8. Break: ignore
    `show`'s bool.
- [ ] Red, implement, breaks, gate. Fix any existing budget test whose byte arithmetic assumed 64; record each in
      the ledger. Commit `fix(jetty-server): the queue budget weighs every message, query and Show by its size`
      (`Refs #104 #341`).

## Task 4: A workspace holds at most 1,024 terminals (jetty-core + jetty-server, #368)

One compile unit: the new `Effect` variant breaks `Router::apply`'s exhaustive match until its arm exists.

- **Files:**
  - core: `crates/jetty-core/src/model.rs` (cap doc); `lifecycle.rs` (`Effect::WorkspaceFull`, rustdoc invariant 7,
    `new_tab_with`, `split_with`, `reopen_closed`, `mod capacity;`); `lifecycle/capacity.rs` and
    `capacity/tests.rs` (new); `scratch.rs`; `windows.rs` (`move_tab_to_workspace`); `workspaces.rs`;
    `restore.rs`; `restore/tests/capacity.rs` (new, `mod` line in `restore/tests.rs`); `invariants.rs` and
    `invariants/tests.rs`.
  - server: `router.rs` (`apply` arm), `router/workspaces.rs` (`move_tab`, `move_terminal`, `place_tab`),
    `router/layout.rs` and `router/layout/tests.rs` (new), `view.rs` (docs), `view/decode_tests.rs`.
  - docs: `docs/user/workspaces.md`.
- **Interfaces:**
  - `Effect::WorkspaceFull(WorkspaceId)`: nothing was added; the workspace is at its cap.
  - `pub fn room(&self, ws: WorkspaceId) -> usize`: terminals `ws` may still take; 0 for an unknown workspace.
  - Refusals return exactly `vec![Effect::WorkspaceFull(ws)]` and change nothing:
    - `new_tab_with` (so `new_tab`, `new_tab_in_repo`), `split_with` (so `split`);
    - `toggle_scratch` when it would start a scratch terminal;
    - `reopen_closed` and `reopen_closed_in_repo`: checked before the record is taken;
    - `move_tab_to_workspace` when the tab's terminals exceed `room(to)`.
  - `move_tab_to` and `move_terminal_to_workspace` return `Some((to, vec![WorkspaceFull(to)]))`.
  - Restore and recovery: as in the decisions table. `recover_late` takes the first unrenamed "Recovered" with
    room, else a new one.
  - Router: the `apply` arm sends the decisions table's notice. Use `ServerMsg::notice`, the name via `WireName::cut`,
    and `const _: () = assert!(MAX_WORKSPACE_TERMINALS == 1024)` beside the text. `move_tab`, `move_terminal` and
    `place_tab` apply the effects but skip `deliver` when they hold `WorkspaceFull`.
- **Tests:**
  - `capacity/tests.rs`. Helper `full() -> (Model, WorkspaceId)`: `attach_window(w(1))`, then
    `new_tab` × (`MAX_WORKSPACE_TERMINALS` − 1), as `overview_view.rs`'s `at_the_cap` fills one.
    - `a_full_workspace_refuses_every_new_terminal`: `new_tab`, `new_tab_with` (a launch), `split` of its first
      terminal, `toggle_scratch` (none yet). Each returns exactly `[WorkspaceFull(ws)]`; the terminal and tab
      counts are unchanged.
    - Adversarial:
      - `close_terminal` one, then one `new_tab` succeeds and the next is refused;
      - a scratch made before the workspace filled still toggles (`WorkspaceChanged`);
      - `promote_pane` and `promote_scratch` still work when full;
      - `reopen_closed` into a full workspace keeps the record in `recently_closed()`;
      - a two-pane tab into a workspace with room 1 (`move_tab_to_workspace`, and `move_tab_to(Existing)`):
        refused, both workspaces unchanged, while a one-pane tab moves;
      - `move_terminal_to_workspace(Repo)` into a full repo workspace stays put;
      - `new_tab_in_repo` into a full repo workspace returns `(ws, [WorkspaceFull(ws)])`.
    - Break: drop the room check from `new_tab_with`. The test fails, and invariant 7 panics.
  - `restore/tests/capacity.rs`. State from `restore/tests.rs`'s saved-layout builders.
    - `a_saved_workspace_over_the_cap_keeps_the_tabs_that_fit`: a saved workspace of `MAX + 1` one-leaf tabs. Its
      last leaf's saved id is adopted. The restored workspace holds `MAX` terminals; the last id sits in a
      "Recovered" workspace; there are `MAX − 1` `SpawnTerminal`s, none for a skipped leaf.
    - `recovered_orphans_fill_one_workspace_per_cap`: `MAX + 1` adopted ids and an empty layout give two
      workspaces, of `MAX` and 1.
    - `a_late_orphan_skips_a_full_recovered`.
    - Break: no budget in `restore_workspace`. Invariant 7 panics.
  - `invariants/tests.rs`: `check_invariants_catches_each_rule` gains rule 7. Take `full()` plus a second
    workspace of two tabs, and move one of its tabs into the full one by hand (`wk(m, ..).tabs`), so that only rule
    7 breaks. Check rule 7 last in `check_invariants`.
  - `router/layout/tests.rs`:
    - `a_new_tab_in_a_full_workspace_is_refused_with_a_notice`. State: `RouterHarness`, attach window 1, then
      fill model-only with `h.r.model.new_tab(ws, None)` × (`MAX` − 1); effects are dropped, nothing spawns.
      `from(1, NewTab)`: `sent(1)` holds the notice text exactly, and `h.specs().len()` is unchanged. If a turn
      trips over the model-only terminals, record a ruling and fill through `h.r.apply` in batches.
    - `a_full_detached_workspace_tells_every_window`: `h.r.apply(vec![WorkspaceFull(detached)])` with windows 1 and
      2 attached; both get the notice.
    - `a_tab_moved_into_a_full_workspace_leaves_the_window_where_it_is`: `MoveTabToWorkspace` into a full one. The
      window still shows its own workspace and gets the notice.
    - Break: `apply` ignores `WorkspaceFull`.
  - `view/decode_tests.rs`, `a_full_workspace_view_decodes_whole`. A workspace at the cap with a 3-pane split and a
    scratch terminal (`model_of`'s pattern) goes through `read_back`. Every layout leaf has a `TerminalView`, and
    the scratch is among the terminals. Break: `take(MAX_WORKSPACE_TERMINALS - 1)` in `terminal_views`.
- [ ] `docs/user/workspaces.md`, Known limits: "A workspace holds at most 1,024 terminals. A new tab, split,
      scratch terminal, reopened session or moved tab past that is refused with a notice."
- [ ] Red, implement, breaks, gate. Commits:
      - `feat(jetty-core): a workspace holds at most 1,024 terminals` (`Refs #368`);
      - `feat(jetty-server): a terminal past a workspace's cap is refused with a notice` (`Refs #368`).

## Task 5: A consent question left open by a lost window is asked again (jetty-server, #103)

- **Files:** `router/agents.rs` (module doc, `consent_needed`, `terminals_entered`, `consent`), `agents/state.rs`
  (and its tests), `router/attach.rs` (`remove_connection`, `close_window`), `router/commands.rs` (pass `w`),
  `router/agents/tests.rs` (new; `#[cfg(test)] mod tests;` in `agents.rs`), `docs/user/agents.md`.
- **Interfaces (`Agents`):**
  - `asked: Vec<AskedConsent { window, terminal, adapter, view }>`.
  - `fn ask(&mut self, w: WindowId, t: TerminalId, adapter: AdapterId, view: ConsentView)`: drops any held or asked
    copy for `adapter` first, so there is at most one question per adapter.
  - `fn answered(&mut self, adapter: &AdapterId)`: drops every copy for it.
  - `fn window_gone(&mut self, w: WindowId) -> Vec<TerminalId>`: moves `w`'s asked entries to held.
  - `take_held(t)` returns `(AdapterId, ConsentView)` pairs.
  - `forget(t)` also drops `t`'s asked entries.
- **Interfaces (`Router`):**
  - `fn ask_consent(&mut self, w, t, adapter, view)`: records, then sends.
  - `consent(&mut self, w, adapter, choice)` calls `answered` on a valid id.
  - `remove_connection` and `close_window`, after the removal, call `fn consent_window_gone(&mut self, w)`. It
    re-holds the questions and asks each terminal's current `holder_of` at once.
- **Tests (`router/agents/tests.rs`).** State: `RouterHarness::new(config())`, attach window 1 to a new workspace
  with terminal `t`, then `h.msg(RouterMsg::Agent(ConsentNeeded{t, ..}), at(0))`. Window 1's `sent` holds one
  `ConsentRequest`.
  - `a_question_left_open_by_a_lost_window_is_asked_again`: `ClientGone(1)`, then attach window 2 to
    `Workspace(ws)`. Window 2 gets exactly one `ConsentRequest`, the same view.
  - Adversarial:
    - window 1 answers (`Consent { adapter: "claude-code", NotNow }`), then goes: window 2 gets none;
    - an answer naming an invalid adapter id leaves it asked: asked again;
    - `Detach` instead of `ClientGone`: asked again;
    - the tab moved to window 2 (`MoveTabToWorkspace`) while asked of window 1, then window 1 goes: window 2 is
      asked in that same turn;
    - `t` exits while asked: nothing is held;
    - a newer `ConsentNeeded` for the same adapter replaces the open one: only the newer is re-asked;
    - `a_window_dropped_mid_loop_loses_no_held_question`: hold with no window attached. `mark_overflowed(w1)`,
      `h.r.terminals_entered(w1, &[t])`, `h.r.drop_overflowed()`, attach window 2: it is asked.
  - Break: remove the `consent_window_gone` call from `remove_connection`.
  - `tests/agents/consent.rs`, end to end with `FakeAgents`: a `TestClient` dropped (no `Detach`) after its
    `ConsentRequest`; a second client attaching the workspace gets it. Its `Add` reaches the host as
    `AgentCmd::Consent`.
- [ ] `docs/user/agents.md` near "Closing the dialog…": "If the window is lost with the dialog open (a crash or a
      lost connection), the next window that shows that terminal asks again."
- [ ] Red, implement, break, gate. Commit `fix(jetty-server): a consent question a lost window left open is asked
      again` (`Refs #103`).

## Task 6: Panic blame, the Overview's budget and warning, a query after an exit (jetty-server, #369, #341)

- **Files:** `router/panics.rs`, `router/panics/blame_tests.rs`, `overview_view.rs`, `router/overview.rs`,
  `router/overview_actions.rs`, `session.rs` (`forget`), `session/queries/tests/exit.rs`.
- **Requirements:**
  - `AnswerHeld { term, .. }` and `LinkAt { term, .. }` move to `command_terminal`'s named arm. `command_window`
    gives `Some(w)`: both handlers check reach (`owned`; `guarded(w, ..)`). Fix the comment.
  - `Room` keeps `terminals` and `cut` only. A workspace or tab is admitted only while a terminal is left. Add
    `const _: () = assert!(MAX_WORKSPACES >= MAX_OVERVIEW_TERMINALS)` with the proof in a comment: every listed
    workspace and tab holds a terminal, so the terminal budget binds first. Update the fn doc.
  - `Overview::unwatched(&mut self)` re-arms the Overview's `CutWarning`. `publish_overview`'s no-subscriber return
    calls it.
  - `Session::forget(t)` drops the state of every query waiting on `t`, panicked or not. Doc: a query handed over
    before the exit is answered empty.
- **Tests:**
  - `blame_tests.rs`, `answer_held_and_link_at_blame_their_terminal`: `blamed(&FromClient(w, AnswerHeld{term, run:
    true}))` gives `term`, `event: false`, `window: Some(w)`; the same for `LinkAt`. Adversarial, extend
    `a_command_is_blamed_on_a_terminal_only_if_its_window_can_reach_it`: `AnswerHeld` for a terminal of another
    window's workspace is blamed on nobody, by the same reach rule. Break: restore the old arm.
  - `overview_view.rs` tests, `no_workspace_is_listed_without_a_terminal`: 1025 detached workspaces, one terminal
    each (`attach_window_to_new` + `detach_window`). Expect `truncated`, `MAX_OVERVIEW_TERMINALS` terminals, and
    every listed workspace with ≥ 1 tab. Break: admit a workspace without checking the budget.
  - `router/overview.rs` tests, `an_unwatched_overview_warns_again_when_cut_again`: `note_overview_cut(true)` is
    true; `unwatched()`; `note_overview_cut(true)` is true again. Break: `unwatched` does nothing.
  - `exit.rs`, `a_query_on_a_terminal_that_exited_is_never_stepped`. The moved test's fixture, with a healthy
    terminal: hand a query over, `forget(t)`, then step with a step that panics. Expect `panicked` empty, nothing
    reported to the router, the answer empty. Break: keep the `panicked.contains` condition.
- [ ] Red, implement, breaks, gate. Commits:
      - `fix(jetty-server): a held-command or link panic stops only its terminal` (`Refs #369`);
      - `refactor(jetty-server): the Overview is bounded by its terminal budget alone; its warning re-arms`
        (`Refs #369`);
      - `fix(jetty-server): a query on an exited terminal is never stepped` (`Refs #341`).

## Task 7: The Overview says it was cut; startup and key-text edges (jetty-ui, #367, #369)

- **Files:** `crates/jetty-ui/src/overview/model.rs` (`notices`), `overview/mod.rs` (a `mod` line),
  `overview/cut_notice_tests.rs` (new), `app/new.rs`, `input_router.rs`, `input_router/tests/text.rs`.
- **Requirements:**
  - `notices(view)` pushes `Row::Notice { text: CUT_NOTICE }` first when `view.truncated`. `CUT_NOTICE =
    "Showing the first 1,024 terminals."`, next to `const _: () = assert!(MAX_OVERVIEW_TERMINALS == 1024)`.
  - `fn launch_used(attach: &AttachTo) -> bool` in `app/new.rs`, matching every variant (no wildcard):
    - `Default` and `NewWorkspace` are true;
    - `Workspace`, `Overview` and `Tray` are false;
    - `Handoff { request, .. }` is `launch_used(&request.attach_to())`.

    `new` calls `note_refused_launch` only when it is true; compute it before `opts.attach` moves.
  - `KeyRouter::send_press`: `debug_assert!(text.len() <= MAX_KEY_TEXT, "route_press sends longer text as Text")`.
- **Tests:**
  - `cut_notice_tests.rs`: `rows(&v, ..)` of an `OverviewView` with one workspace and `truncated: true` gives
    `Row::Notice { text: CUT_NOTICE }` first. The same in `GroupBy::Status`, and with a query that matches
    nothing. `truncated: false` gives no such row. Break: `notices` ignores `truncated`.
  - `app/new.rs` tests, `a_launch_is_noticed_only_where_the_attach_can_use_it`: one case per variant, `Handoff`
    with each `HandoffRequest`. Break: always true.
  - `text.rs`: `#[cfg(debug_assertions)] #[should_panic(expected = "route_press")]` calling `send_press` with
    `"é".repeat(MAX_KEY_TEXT)`. The existing `a_press_is_paired_with_the_text_that_follows_it` (long-text case)
    still passes.
- [ ] Red, implement, breaks, gate. Commits:
      - `feat(jetty-ui): the Overview says when the server cut it at its cap` (`Refs #367`);
      - `fix(jetty-ui): a refused first launch is said only when the attach could use it` (`Refs #369`).

## Task 8: Close the plan

- [ ] **Follow-ups.** Do what Tasks 1-7 and their reviews turn up in the files this plan changed: no owner ruling,
      about half a day or less, nothing in another wave-2 plan's files. Land them here or as a second landing.
      File the rest as issues with a recommendation, and record their numbers in the ledger. Each of these is
      filed in any case:
      1. #369 (e) decode amplification, for the performance wave (owner's ruling). First check
         `gh issue list --search "amplification"` for an existing one.
      2. #369 (d): `position_at_line` is test-only, in `crates/jetty-term/src/query.rs` (the vt-search-pin
         plan's file). Recommend `#[doc(hidden)]`, or moving it behind the test helpers.
      3. #369 (g), the rest: the `reconnect_launch` restart paths have no test (`app/connection.rs`, the
         window-connection plan's file).
      4. A consent question held for a terminal that exits is never asked again this run. The host still counts
         it asked; the fix needs an `AgentCmd` in `crates/jetty-agents` (the agent-port plan's crate).
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Then run
      `git log --oneline <old-base>..main -- crates/jetty-server crates/jetty-core crates/jetty-protocol crates/jetty-ui/src/overview crates/jetty-ui/src/app/new.rs docs/user`.
      Re-read each change against this plan, especially window-connection (if it landed early), upgrade-edges
      (`router/`) and keeper-edges (`jetty-protocol`). Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count and the untouched check reported.
- [ ] Write "## Ledger of rulings" here: base sha, Task 0's counts, each ruling, the filed issue numbers. Commit
      `docs(plans): the wire-boundary plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close N --comment "Landed in <sha>: <one line>"`:
      - #104: weights by encoded size, `Show` counted;
      - #341: item 3 and the exit edge;
      - #368: invariant 7, refused with a notice;
      - #367: the notice row; the tray already says "more";
      - #103: re-asked;
      - #369: each item landed, plus the issues filed for (d), (e) and (g).
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`, walking it section by section:
      - what shipped lives in the module docs, `Model`'s invariants and the user docs;
      - every residual is in its issue;
      - `git grep -n 2026-12-14-wire-boundary` and de-link each hit;
      - delete the file, commit `docs(plans): retire the wire-boundary plan` naming the sha that holds it, and land
        it with `scripts/land.sh`.
- [ ] **Clean up:** remove the worktree and the `plan/wire-boundary` branch. Report the ledger and the counts, with
      Review Focus 5 marked NOT MEASURED.

## Ledger of rulings

- Base: 8bd794d2; rebased onto 9b41d819 (vt-search-pin) before landing, cleanly.
- Task 0: no change on the plan's paths since f40bc55b; every cited fn re-located. postcard 1.2.0's `serialized_size` is
  public only as `postcard::experimental::serialized_size` (ungated). `PROTO_VERSION` 30, unchanged. `scripts/check.sh`:
  Passed: 6350, Failed: 0, Ignored: 40.
- Task 1: the `session/queries` fixture stays private (a child module reaches it through `use super::*`), not
  `pub(super)`.
- Task 2: `encoded_len` uses `postcard::experimental::serialized_size` (cost if postcard moves it: one import). The
  re-export joins the existing `pub use framing::{..}` line.
- Task 3: `QUEUED_OVERHEAD = size_of::<Outgoing>()` is 136 bytes; `size_of::<Query>()` is 1568. No existing budget test
  assumed 64. The refresh test drains after attach and after `NewTab` (attach alone queues 3 counted items, over
  `msgs: 2`), then loops undrained. Review round 1 added tests pinning the uncount in both session loops.
- Task 4: the over-cap restore test expects `MAX` spawns, not `MAX − 1` (MAX fresh tabs fit; the adopted last leaf goes
  to "Recovered"). A saved tab that does not fit is skipped and later tabs that fit still restore. `reopen_closed`
  refuses only when the record exists. The over-cap `warn` lives in the server (`router/restore.rs`; core cannot log);
  the upgrade path does not call it (#635). Recovered workspaces are named "Recovered", "Recovered-2", … so recovery and
  `recover_late` fill one per cap (review round 1). The core commit carried a logging placeholder arm so each commit
  builds.
- Task 5: `hold` also drops an asked copy (one question per adapter across held and asked). `ask_consent` holds the
  question if its window is already gone. The state tests moved to `agents/state/tests.rs`.
- Task 6: the Overview test gives the first workspace a second tab: with 1,025 one-terminal workspaces the wire's
  `MAX_WORKSPACES` cut hides the break. The adversarial `AnswerHeld` case is shown failing against "terminal named,
  window `None`" (the old arm blames nobody, which also passes).
- Task 7: `overview/tests.rs`'s `idle` went `pub(super)`; `overview/mod.rs`'s `//!` names the new test module (the
  layering test requires it).
- Final review: no Critical or Important. Its fix wave (d900815b..81329524) took #626, the panic-path consent
  ordering, the session tests' split, the cap warning's depth filter, `Latest::count`, `recover_late`'s repo filter and
  four test or comment fixes. Dropped: a duplicated three-line test helper; `room()`'s per-call `Vec` (startup only; performance
  wave).
- Fix wave: the consent re-ask runs in `let_go` and `close_window`, not `remove_connection`, so the panic path, a
  server ending and a takeover hand-off ask no window before they close it (cost if wrong: a future path that keeps the
  server running after `remove_connection` would not re-hold that window's questions). `SavedTab::restorable()` gives
  core and the server's over-cap warning one depth rule.
- Filed: #631 (#369 (e), performance wave), #632 (#369 (d)), #633 (#369 (g) rest), #634 (a held question for an exited
  terminal), #635 (no over-cap warning on the upgrade path).
- Neighbour: window-connection's Task 6 lists "client.rs (both matches)"; `queued_size` no longer matches on
  `ServerMsg`, so there is one.
- Review Focus 1 and 5: NOT MEASURED.
