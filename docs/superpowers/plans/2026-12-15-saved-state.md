# Saved State Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flag (one, with a default taken):** after an upgrade back, the layouts an older build saved win **whole**, as the
ruling on #658 expects. The older build never read the newer file, so it started without those workspaces. A
five-minute visit to an older build therefore costs the arrangement from before the visit. This plan does not delete it:
the newer build moves its old file to `layouts.superseded.json`, which nothing reads again (a person can copy it back).
The alternative is to restore both files' workspaces. It loses nothing after a stop and a cold start, but after two
Upgrade…s every terminal appears twice: live in "Recovered", and as a fresh shell in its old place. Terminal ids cannot
tell the two cases apart, because an older build that starts cold issues the same ids again. Unless the owner says
otherwise before Task 4, build the default.

**Goal:** A reopen or restore whose start fails keeps its session in Recently Closed, whole (#647). An older build that
meets a newer layout file saves beside it, and the newer build picks those layouts up later (#658). An upgrade's
restore warns about a workspace over the cap, as a plain start does (#635).

**Architecture:**
- jetty-core: a terminal remembers where it came from (a Recently Closed record, or a saved terminal) until its start is
  known. A failed start puts that back.
- jetty-server: the router says when a start is known and when it failed. Nothing new is persisted.
- jetty-persist: `VersionedJsonFile` gains an opt-in "save beside" mode, used by `layouts.json` only. Every file in that
  mode carries a generation number, so which file is later never depends on a clock.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency. No wire change.

**Spec:** the issues.
- #647 (owner ruling): "a reopen or restore whose start fails puts its original record back, whole. The model tracks
  which record a terminal came from until its start is known; one test each for reopen and restore."
- #658 (owner ruling): "save beside it under a version-suffixed name. A build reads the newest file it understands; the
  plan states which file wins after an upgrade back, the most recently written one being the likely answer."
- #635: `warn_over_the_cap` (`crates/jetty-server/src/router/restore.rs:33`) is not called on the upgrade path
  (`restore_taken`, `crates/jetty-server/src/router/takeover/new.rs`).

**Binding:** `docs/engineering/standards.md` §1.1, §1.3, §1.4, §2, §3; ADR-0034, ADR-0037, ADR-0055.

## Already done (close or trim at landing)

None. All three are live at 9d1090dc: `drop_unstarted` records nothing (`crates/jetty-core/src/lifecycle/end.rs:29`),
`VersionedJsonFile::save` refuses a newer file (`crates/jetty-persist/src/versioned.rs`, `fn save`), and the only caller
of `warn_over_the_cap` is `restore_layouts`. Two facts differ from the issues' text:
- The layout format is at version **4** today, so "version 2" in #658 reads as "version 5 or later".
- A missing *program* does not fail the spawn. A launched command runs through a login shell (`wrap_in_shell`), so the
  spawn succeeds and the shell exits 127. Only a missing folder (`PtyError::NotAFolder`), a missing shell or an OS error
  fails it. The decision "what a failed start is" covers both.

**The same refusal elsewhere.** `recently-closed.json`, `client-state.json` and `agent-consent.json` share
`VersionedJsonFile` and refuse a newer file in the same way. All three are still at version 1, so no newer file can
exist yet. This plan leaves them alone: the ruling is about layouts, and each needs its own rule for what an older
build's file means (a history to merge, answers to combine, a single state). The fix only helps builds that already have
it, so it must land **before** each format's first bump. The closing task files that issue. The tray's files
(`crates/jetty-tray/src/shown/file.rs`, `hints.rs`) carry no version and refuse nothing.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #647: where the record lives | Taken from the list, then dropped | On the terminal: `TerminalInfo::origin`. It goes when the terminal goes, so no removal site can forget it. | A map in the model needs cleaning at every place a terminal is removed (4 today). Leaving it in the list, marked, lets a second window reopen it meanwhile. |
| #647: what a restore puts back | Nothing | A new record made from the saved terminal: folder, title, profile, agent with its session, and the command the restored terminal would have held (still held, else running, else the launch command if it has no profile). Closed at the time of the failed start. | Copying `terminal_exited`'s record drops the command, which the ruling says to keep. With a profile, the launch command would make Reopen ask about a program the profile starts anyway. |
| #647: place in the list | – | A reopened record goes back before the first record with a **smaller id**. Ids only grow, so the list is in descending id order and this is its old place, whatever was closed meanwhile. A restored one is the newest: it was never in the list. | An index goes stale when something closes in between. Putting it first reorders the user's history for nothing. |
| #647: at the cap (50) | – | As if it had never been taken: insert, then drop the oldest. If others closed meanwhile and it is the oldest, it is the one that goes, as it would have been. A restore that fails for more than 50 terminals keeps the newest 50. | Going past the cap breaks the list's bound. Always protecting the returned record evicts a newer one. |
| #647: what a failed start is | Only a spawn error | (1) The spawn fails, or is refused during an upgrade. (2) A launched command exits with a failure within `Intervals::quick_exit` (2 s): the rule that already tells the user "exited … right after starting" (`terminal_ended`, `router/launch.rs`). One rule, so the notice and the list agree. A shell that started is known at once, whatever it does next. | Only (1): reopening a profile whose program was uninstalled still loses the title, command and agent session. A timer for shells would undo a quick `exit`. |
| #647: what is on disk when | List saved after the spawn | Unchanged order, now relied on. The take is in memory only, so a crash before the spawn's result leaves the record on disk. A failed spawn puts it back before the queued save runs. A good spawn registers the program with the keeper first, then saves the list, then the layouts. | Saving at the take loses the session in a crash. Holding the list until the layouts are written needs a new order in the persist thread, for a gap of one write: a `SIGKILL` there sends the program to "Recovered". It is lost only without a keeper. |
| #647: the failed leaf and the layouts | Stays in `layouts.json` until some message arrives | A failed start saves the layouts in the same turn (`changed_now`). | A server that crashes soon after each start would record the same session again every time and push out the user's history. |
| #658: naming | – | `layouts.json` stays the one name every build reads. An older build writes `layouts.v<N>.json`, `N` its own layout version, and only while `layouts.json` is newer than `N`. | Version-named files always: builds from before this change would find nothing. |
| #658: which file wins | – | The most recently **written**, told by a `generation` in each file (one past the highest on disk), not by time. A clock set back, a restored backup or a copied file changes times, not generations. | Modification times: a clock set back by an hour makes the stale file win, and the next save makes that permanent. |
| #658: a newer file that holds more than the older build knows | Never touched | Never touched by the older build. The newer build moves it to `layouts.superseded.json` before writing over it. One is kept: the latest. | See the owner flag. Overwriting it destroys what only the newer build could read. |
| #658: no version bump for `generation` | Every new field bumps the version | It is part of the envelope, like `version`. A bump would make every build without this fix stop saving, which is the bug itself. Losing it is harmless: a missing one is 0, and such a build writes `layouts.json` only when it can read it, when no file is beside it. | – |
| #658: when the extra file goes | – | After the build that read it has written its own file and synced the folder. So a crash leaves either the old pair or the new file and a stale one with a lower generation. | Deleting at load loses it if the server dies before its first save. |
| #658: telling the user | Log, once | Log only, at `warn`, once per load, naming both files. The layouts are kept now, so there is nothing for the user to do. | A notice on every start of an older build. |

**What each build does after this lands (#658).** The layout version is written L, and this build's is 4.

| Build | `layouts.json` newer than it reads | Afterwards |
|---|---|---|
| This one, or any later one | Reads the latest `layouts.v<N>.json` with N ≤ L, else restores nothing. Saves to `layouts.v<L>.json`. | The newer build reads that file when it is the later one. |
| Any build before this one | As today: restores nothing, and keeps none of its layout changes. This cannot be fixed from here. | `layouts.json` is unchanged, so the newer build restores it. The old build never sees the files beside it. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh saved-state`, then `cd ~/Solutions/jetty-saved-state` (branch
  `plan/saved-state`) or use absolute paths. Never the EnterWorktree tool. Never commit on `main`.
- **handover-exit lands first.** It moves the late-orphan tests to `lifecycle/restore/tests/late.rs` and
  `router/restore/late_tests.rs`, and edits `lifecycle/restore.rs` and `router/restore.rs`. If it has not landed, stop
  and say so.
- TDD. Show each new test failing once against the break its step names, then revert the break.
- The gate is `scripts/check.sh`, with counts reported ("Passed: N, Failed: 0"). It can take an hour on this shared
  machine: between commits, the touched crates' tests, clippy, fmt and doc are enough. The full gate runs at each task's
  end and in `land.sh`.
- Conventional Commits scoped by crate, staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in tests. The router never touches the disk: all file
  work stays on the `jetty-persist` thread, or at start as today.
- `jetty-core` stays pure. The layout format's `VERSION` stays 4.
- A new test goes in a new file where the existing one is over ~400 lines. Both `layouts/tests.rs` (460) and
  `lifecycle.rs` (its tests are inline) are.
- **In flight beside this:** one session of the engine and UI lane (vt-rulings, activity-copy, links-hover or
  chrome-colours). Shared files could be `crates/jetty-core/src/lib.rs` and `docs/user/workspaces.md`. Keep those edits
  additive and rebase before landing. crash-notice runs after this plan in the same lane.
- Keep a ledger of rulings (deviation, reason, cost if wrong). Write it here at the end as "## Ledger of rulings".

## Review Focus

1. **A network folder not mounted at login.** Every terminal saved there fails to start. Each must be in Recently Closed
   with its command and agent session, and a second start must not add them again. Pinned in Task 3.
2. **Reopening an entry that fails, several times.** The list must be identical each time: same id, same place, same
   length. Pinned in Task 2.
3. **The clock is set back between two builds' saves.** The later save must still win. Pinned in Task 4.
4. **A crash between any two file steps of the first save after an upgrade back.** No state may restore nothing, or the
   older of the two. Pinned in Task 4 for each state on disk. A real power cut is NOT MEASURED: the folder sync before
   the delete is the argument.
5. **A damaged file beside a good one.** One bad file must not cost the other. Pinned in Task 4.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Confirm that handover-exit landed:
      `git log --oneline main | grep -i 'late orphan\|handed over'`, and `lifecycle/restore/tests/late.rs` exists. Run
      `scripts/check.sh`; stop if it is not green. Record its counts in the ledger.
- [ ] `git log --oneline 9d1090dc..main -- crates/jetty-core/src crates/jetty-persist crates/jetty-server/src/router
      crates/jetty-server/src/persist.rs docs/adr/0034* docs/user/workspaces.md`. Read each diff and adjust the tasks
      with a ruling.
- [ ] Re-locate what this plan cites, and record it:
      - `git grep -n 'drop_unstarted\|recently.take\|recently.push' -- crates/jetty-core/src crates/jetty-server/src`.
        A new caller of `drop_unstarted` joins Task 3.
      - `grep -n 'fn terminal_ended\|quick_exit' crates/jetty-server/src/router/launch.rs`
      - `grep -n 'fn spawn_shell\|next_fallback' -r crates/jetty-server/src/router/terminals.rs`
      - `git grep -n 'VersionedJsonFile::new\|impl JsonFormat' -- crates` (four formats today)
      - `grep -n 'const VERSION' crates/jetty-persist/src/layouts.rs`. If it is no longer 4, read every "4" and "5" here
        accordingly.

## Task 1: An upgrade's restore warns about a workspace over the cap (#635)

- **Files:** `crates/jetty-server/src/router/restore.rs` (`warn_over_the_cap` becomes `pub(in crate::router)`),
  `router/takeover/new.rs` (`restore_taken`), new `router/takeover/new/cap_tests.rs`; new
  `router/test_support/logs.rs`.
- **Requirement:** `restore_taken` calls `warn_over_the_cap(&layout)` before `model.restore`. No saved layout: nothing
  to warn about. The function's doc says both restores call it.
- **Pure move first:** `capture_logs` exists twice, in the tests of `persist.rs` and `router/launch.rs`. Put one copy in
  `test_support/logs.rs` (`pub(crate)`) and use it from both.
- **Tests (`cap_tests.rs`, a child of `new.rs`, so it can call the private `restore_taken`).** State:
  `RouterHarness::new(config())` with no takeover running, and a layout built as `workspace` and `chain` in
  `router/restore/cap_tests.rs` build theirs (make those two `pub(in crate::router)`).
  - `an_upgrade_warns_of_a_workspace_over_the_cap`: one workspace of `MAX_WORKSPACE_TERMINALS + 1` one-terminal tabs and
    a second of one tab, `taken` empty → exactly one `WARN` line; it names the first workspace and the count 1025.
  - Adversarial: exactly `MAX_WORKSPACE_TERMINALS` → no warning. 1024 tabs and a scratch terminal → a warning.
    `restore_taken(None, &[])` → no warning.
  - Break: remove the call.
- [ ] Move with equal counts. Commit `refactor(jetty-server): the tests' log capture has one definition` (`Refs #635`).
- [ ] Red, implement, break, full gate. Commit
      `fix(jetty-server): an upgrade's restore warns of a workspace over the cap` (`Refs #635`).

## Task 2: A terminal that never started puts its session back (jetty-core, #647)

- **Files:**
  - Pure move first: `drop_unstarted` and its five tests from `lifecycle/end.rs` to a new `lifecycle/start.rs`.
  - Modify `model.rs`, `session.rs`, `saved.rs`, `lifecycle.rs` (`reopen_closed`, `insert_info`),
    `lifecycle/restore.rs` (`restore_terminal`'s fresh-shell branch), `lifecycle/invariants/random.rs`.
  - Tests: new `lifecycle/start/tests.rs`; `session.rs`; `saved.rs`.
- **Interfaces (Produces):**
  - `pub(crate) enum Origin { Closed(SessionRecord), Saved(SavedTerminal) }` in `model.rs`;
    `TerminalInfo { pub(crate) origin: Option<Box<Origin>>, .. }`, `None` from `insert_info`.
  - `RecentlyClosed::put_back(&mut self, r: SessionRecord)`: inserts before the first item whose id is smaller, last if
    there is none, then cuts to the cap.
  - `SavedTerminal::closed_record(self, id: SessionId, now: UnixSeconds) -> SessionRecord` (`pub(crate)`). An empty
    title becomes `DEFAULT_TITLE`. `agent` is set only with a session. `last_command` as in the decisions table, from
    `still_held`, `running` and `shell_line(&command)`, each only if `usable`.
  - `pub fn start_known(&mut self, t: TerminalId)`: forgets `t`'s origin. Unknown `t`: nothing.
  - `pub fn drop_unstarted(..)`: same signature. With an origin, the session goes back (`Closed`: `put_back`; `Saved`:
    `push` with a new id), and `PersistRecentlyClosed` is among the effects once. Without one, as today.
  - `pub fn failed_at_start(&mut self, t: TerminalId, now_unix: UnixSeconds) -> Vec<Effect>`: the program started and
    failed at once. With an origin, as `drop_unstarted`; without one, exactly `terminal_exited`.
- **Requirement:**
  - `reopen_closed` sets `Closed`, so `reopen_closed_in_repo` and `reopen_closed_detached` do too. A refusal
    (`WorkspaceFull`) still takes nothing.
  - A restore sets `Saved` on fresh shells only. A terminal taken over, or ended during the restart (#439), has none.
  - Closing the terminal, an ordinary exit and Quit record it as today and ignore the origin.
  - `Model`'s and `reopen_closed`'s docs say what happens to the record, and when.
- **Tests (`start/tests.rs`).** State: `Model::new` with records 9, 5 and 2, newest first. Build them as
  `invariants::random::loaded` does; record 5 also has a title, a profile, a last command and an agent session. Use
  `lifecycle::test_support` for the rest.
  - `a_failed_reopen_puts_its_record_back_whole_and_in_place`: for each of the three reopen calls, with `rerun` true:
    reopen 5, then `drop_unstarted` → `recently_closed()` equals the list at the start, the number of terminals is as
    before, and `PersistRecentlyClosed` is there once. Do it three times in a row. The detached call leaves no
    workspace behind. Break: `drop_unstarted` ignores the origin.
  - `a_record_goes_back_to_its_place_though_another_session_closed`: reopen 5, close another terminal, then fail → the
    new record, 9, 5, 2. Break: `put_back` inserts first.
  - `a_record_put_back_at_the_cap_evicts_the_oldest`: 50 records. Reopen a middle one and fail → the same 50. Reopen
    one, close another terminal, fail → 50, without the oldest. Reopen the **oldest**, close another, fail → it is the
    one gone.
  - `a_failed_restore_records_the_saved_terminal_whole`: one tab whose leaf has a folder, title, profile, agent with
    session, and `running: "make"`, plus a second tab that starts → one record with all of it, closed at the given time,
    and the second tab stays. Adversarial leaves:
    - `held` wins over `running`;
    - `command: ["htop"]` with no profile → `htop`; with a profile → no command;
    - `held` with an escape character → skipped;
    - an agent without a session → no agent;
    - a failed scratch terminal → recorded, its workspace stays.
  - `failed_terminals_of_a_restore_are_listed_most_recently_used_first`: two workspaces, all failing in spawn order →
    the last workspace's session is first, and no workspace is left.
  - `once_the_start_is_known_nothing_is_put_back`: reopen, `start_known`, then `drop_unstarted` → no record.
  - `a_program_that_failed_at_start_puts_the_original_back_once`: reopen 5 with a command launch, `failed_at_start` →
    the original list, not a second, reduced record. For a terminal that was not reopened, a clone of the model given
    `terminal_exited` has the same effects and the same list.
  - `closing_a_reopened_terminal_records_it_as_any_close`: reopen, set a title, `close_terminal` → a new record with the
    new title.
  - `session.rs`: `put_back` into an empty list, and with an id smaller than all.
  - `random.rs`: add `start_known` and `failed_at_start` to `OPS`. The random test also checks that session ids are
    distinct and strictly descending and that the list is within the cap. Its model loads records 1 to 3 oldest first
    (`invariants/tests.rs:103`); turn them round, since the list is newest first.
- [ ] Move with equal counts. Commit `refactor(jetty-core): a terminal's start has its own module` (`Refs #647`).
- [ ] Red, implement, breaks, full gate. Commit
      `fix(jetty-core): a terminal that never started puts its session back in Recently closed` (`Refs #647`).

## Task 3: The router says when a start is known and when it failed (jetty-server, #647)

- **Files:** `crates/jetty-server/src/router.rs` (`apply`'s `SpawnTerminal` arms), `router/launch.rs`
  (`terminal_ended`), `router/terminals.rs` (`terminal_exited_at`, `spawn_shell`), new
  `router/failed_start_tests.rs`; ADR-0034, ADR-0055, `docs/user/workspaces.md:84-85`.
- **Requirement:**
  - Spawn `Ok`: `start_known(id)` when `launch.command` is empty. A launched command's start is known only at its exit,
    by the quick-exit rule, so its origin stays until then.
  - Spawn `Err`: after `drop_unstarted`, `self.layouts.changed_now(self.now.at)`. The arm for a start refused during an
    upgrade does the same; the saver is frozen then and ignores it.
  - `terminal_ended` returns whether the program failed right after starting: the condition that sends the notice, not a
    copy of it. `terminal_exited_at` then calls `failed_at_start` instead of `terminal_exited`.
  - `spawn_shell` returns `PtyError::NotAFolder` at once, without trying the fallback shells. Today each missing folder
    uses up the whole fallback list (`next_fallback` pops), so a restore with one leaves none for a shell that really is
    missing.
- **Tests (`failed_start_tests.rs`).** A spawner in the file wraps `ScriptedSpawner` and answers `NotAFolder` for a spec
  whose `cwd` is `/gone`. `RouterHarness::new` replaces the spawner, so use `router_of` with `memory_link`, as
  `unstarted_tests.rs` does. Two fake stores send each save on a channel, as `SendingLayouts` in
  `router/restore/tests.rs` does; the session one starts with three records, the middle one in `/gone` with a command, a
  profile and an agent session.
  - `a_reopen_into_a_missing_folder_keeps_the_record`: reopen the middle one → the window gets the "Could not start a
    terminal" notice, then a `ClosedSessions` with the three entries in order; **every** list the store receives
    (`recv_timeout(LIVENESS)`, then drain after `finish`) has all three. Break: Task 2's. A second break: save the list
    before the spawn.
  - `a_reopen_refused_during_an_upgrade_keeps_the_record`: the same after `takeover.set_paused()`.
  - `a_restore_into_a_missing_folder_records_each_session_once`: a layout of two workspaces: `/gone` twice and `/w`
    once. `restore_layouts()` → two records with their commands, and one terminal runs. Run one turn → the layouts saved
    name only `/w`. A second router started from what both stores last received records nothing more. Break: drop
    `changed_now`.
  - `a_missing_folder_uses_up_no_fallback_shell`: one fallback shell configured. Open a tab in `/gone`, then one where
    the spawner refuses the main shell → the second starts with the fallback. Break: the loop as today.
  - With `RouterHarness` (the state of `rerun/harness_tests.rs`, the record with a profile, the launch with a command).
    Reopen, then end the script at a chosen `now`:
    - `a_reopened_program_that_fails_at_once_keeps_its_record`: exit 127 at 100 ms → the quick-exit notice, and the
      original record, whole, once.
    - Adversarial: exit 0 at 100 ms → a new record, as any exit. Exit 127 at `quick_exit` exactly → the same.
    - A reopened **shell** that exits 1 at 100 ms → a new record.
    - Break: `terminal_ended` always returns `false`.
- **Docs:**
  - ADR-0034: "Restore" says a saved terminal starts in "the server's folder if that is gone". The code does not:
    `start_folder` refuses (`crates/jetty-pty/src/io.rs:148`). Replace it: such a terminal does not start, and its
    session goes into Recently Closed, whole. "When it is saved" gains the failed start. Status
    `; revised <date> (#647)` and a `## Revisions` entry with the replaced text.
  - ADR-0055 (the held-commands items): a start refused during an upgrade is dropped "without a session", except that one
    reopened from Recently Closed puts its record back.
  - `docs/user/workspaces.md`: replace the sentence that ends "(issue #647)": an entry that cannot start stays in
    Recently Closed. The restore section gains one sentence: a terminal whose folder is missing goes there too.
- [ ] Red, implement, breaks, full gate. Commits:
      `fix(jetty-server): a reopen or restore that cannot start keeps its session`,
      `fix(jetty-server): a missing folder uses up no fallback shell`,
      `docs(adr): a saved terminal that cannot start goes to Recently closed` (each `Refs #647`).

**Cut point:** Tasks 1 to 3 can land alone.

## Task 4: An older build saves its layouts beside a newer file (jetty-persist, #658)

- **Files:** `crates/jetty-persist/src/versioned.rs`, new `versioned/beside.rs` and `versioned/beside/tests.rs`;
  `layouts.rs`, new `layouts/beside_tests.rs`; `crates/jetty-core/src/ports.rs` (`LayoutStore`'s contract);
  `crates/jetty-server/tests/restore.rs`; ADR-0034, ADR-0055 (one line), `docs/user/workspaces.md`,
  `docs/engineering/standards.md` ("Store files").
- **Interfaces:**
  - `JsonFormat::SAVES_BESIDE: bool = false`; `LayoutFormat` sets `true`. `VersionedJsonFile::load` and `save` keep
    their signatures. With `false`, behaviour and bytes are unchanged.
  - Names, for `layouts.json`: `layouts.v<N>.json` (`N` in decimal, no leading zero) and `layouts.superseded.json`.
  - Envelope: `{"version":4,"generation":<u64>,"workspaces":[…]}`. `generation` is read by `Probe`, from newer files
    too, so it is fixed for every future version. Missing or not a whole number: 0. `encode`, `decode` and the
    `LayoutCodec` do not carry it: an upgrade's bytes are unchanged.
- **Requirement, `load`.** "Beside" means each `layouts.v<N>.json` with N ≤ `VERSION`. It is never changed or removed
  here, except that a corrupt one is moved aside.

  | `layouts.json` | Readable files beside it | Result |
  |---|---|---|
  | Readable | None, or none with a higher generation | `layouts.json` |
  | Readable | One with a higher generation | The highest |
  | Newer | Some / none | The highest / nothing (`None`). One `warn` names the file, its version and where this build saves. |
  | Corrupt | Some / none | Moved aside and a `warn`, the highest / moved aside and `Err(Corrupt)`, as today |
  | Missing | Some / none | The highest / nothing |
  | Cannot be read (I/O) | Any | `Err(Io)`, as today |

  A file beside it that is corrupt is moved aside with a `warn`. One that cannot be read is skipped with a `warn`. On
  equal generations, `layouts.json` wins, then the higher N. Stale temp files are removed for every name.
- **Requirement, `save`,** in this order:
  1. Probe `layouts.json` and every `layouts.v<M>.json`, any M. The new generation is one past the highest (saturating).
     An I/O error on `layouts.json` fails the save, as today.
  2. The target is `layouts.json`, or `layouts.v<VERSION>.json` when `layouts.json` is newer. A target whose own content
     is newer is refused (`Newer`): no newer layout is ever written over.
  3. If a file with N ≤ `VERSION` other than the target has a higher generation than the target, rename the target to
     `layouts.superseded.json` and log it at `info`. A failed rename fails the save.
  4. `replace_file`: private, temp file, `fsync`, rename, as today. `sync_dir` is true only when step 5 has something to
     remove, so the new name is durable before an old one goes.
  5. Remove the other files with N ≤ `VERSION` that step 1 could read. A failure is logged at `debug`; the file is stale
     by its generation. Files with M > `VERSION` are left alone.

  An upgrade's step 3 (`LayoutIn::Disk`) now gets an empty layout where a newer file used to be an error. Every terminal
  still goes to "Recovered", and `Ready.kept_layout` is still false while any was handed over. Check this in
  `restore_taken`, and that the step 3 tests of `tests/upgrade_new.rs` stay green.

  `load` comes before the first `save` (the store contract; `Router::new` does this). `beside.rs`'s module doc holds the
  naming, the generation rule, why it is not a clock, why it needs no version bump, and the two tables here.
- **Tests (`beside/tests.rs`).** State: the two-version `Names` format of `versioned/tests.rs` as the older build, and a
  version 3 format over the same path whose items also have a colour, both with `SAVES_BESIDE`. `listing` from there.
  - `an_older_build_saves_beside_a_newer_file_and_reads_it_back`: 3 saves; 2 loads `None` with one warning; 2 saves
    twice and loads its own. The newer file's bytes are unchanged, and the listing is exactly the two files. Break:
    `SAVES_BESIDE` false.
  - `after_an_upgrade_back_the_later_file_wins_and_the_newer_one_is_set_aside`: then 3 loads 2's items (migrated) and
    saves → `names.json` at version 3, `names.superseded.json` holds the old bytes with the colour, nothing beside it.
    Then 3 saves again: the set-aside file is unchanged. Then 2 runs again and finds nothing to read.
  - `the_later_file_wins_whatever_the_clock_says`: both orders, with `File::set_modified` making the later file a day
    older and the earlier one a day in the future. Break: compare modification times.
  - `every_state_a_crash_can_leave_loads_the_later_content`: build each state by hand: the target set aside and not yet
    rewritten; rewritten with the old file still beside it; rewritten with two old files beside it. `load` gives the
    later content each time, and the next `save` leaves nothing beside the main file.
  - `a_damaged_file_costs_only_itself`: the main one corrupt with a good one beside it → the good one, and one
    `.corrupt-`; the reverse → the main one.
  - `three_builds_share_a_folder`: version 4 writes, 3 and then 2 save beside it → 4 reads 2's. And after 3 runs last,
    2's file is gone and 4 reads 3's.
  - Names that are not ours are never read or removed: `names.v03.json`, `names.v.json`, `names.v2.json.corrupt-1`,
    `names.vx.json`, a folder called `names.v1.json`.
  - A version 2 file with no `generation` loads, and the next save writes 1.
  - A format without `SAVES_BESIDE` writes no `generation`, and refuses as before.
- **Tests (`layouts/beside_tests.rs`):**
  - Replace `a_newer_file_restores_nothing_and_is_never_overwritten` (`layouts/tests.rs:196`): the version 5 file stays
    byte for byte, and the layouts saved are in `layouts.v4.json` and load back.
  - `the_layout_store_meets_the_contract_beside_a_newer_file`: `layout_store_conformance` with `Retention::Keeps`, each
    store's folder holding a version 5 `layouts.json`.
  - `the_other_stores_still_refuse_a_newer_file`: the existing `assert_newer_file_is_left_alone` tests stay green. Name
    them in the ledger.
- **Test (`crates/jetty-server/tests/restore.rs`):** `an_older_build_keeps_its_layouts_beside_a_newer_file`. State: a
  folder with a version 5 `layouts.json`; a scripted server attaches a window, opens a second tab and stops by the
  restart path this file already uses; a second server in the folder restores both tabs, and `layouts.json` is
  unchanged.
- **Docs:**
  - `LayoutStore`: a newer file is never changed by a build that cannot read it. `load` gives the latest layouts this
    build reads, and `save` writes beside it. `Newer` stays a possible error.
  - ADR-0034 "The format": the rule, the names, the generation, the set-aside file, and what builds before this one do.
    Status and `## Revisions`.
  - ADR-0055: "`layouts.json` is at version 4" gains "(an older build saves beside a newer one: ADR-0034)".
  - Standards, "Store files": never writes over a newer file; it refuses, or saves beside it where the format says so.
    `versioned.rs`'s "Changing a format" says that a format must save beside **before** its first bump to protect a
    downgrade.
  - `docs/user/workspaces.md`: the last bullet of "After a crash…": an older Jetty keeps its own layouts in
    `layouts.v4.json`; the newer one opens whichever was saved last and keeps its own earlier file as
    `layouts.superseded.json`.
- [ ] Red, implement, breaks, full gate. Commits:
      `feat(jetty-persist): a store can save beside a file from a newer version`,
      `fix(jetty-persist): an older build keeps its layouts beside a newer file`,
      `docs(adr): which layout file a build reads and writes` (each `Refs #658`).

## Task 5: Close the plan

- [ ] **Follow-ups.** Before landing, do what the work and its reviews turned up in the files this plan changed, if it
      needs no owner decision and takes about half a day or less. File and recommend the rest. Known now:
      - File: "Recently Closed, the client state and the agent answers still stop saving after a downgrade". Recommend
        doing it before any of the three goes past version 1, since only builds that have it are helped. One rule each:
        Recently Closed merges both lists (with new ids, since an older build issues the same ones again), an answer
        given later replaces an earlier one, and the latest client state wins.
      - Do, if small: `apply`'s `AdoptTerminal` error arm records a reduced session (`terminal_exited`) for a program
        that could not be taken over. The keeper was told to close it, so `Origin::Saved` can give it the whole one.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Run Task 0's `git log` from the old base and re-read each
      change against this plan. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count recorded.
- [ ] Write "## Ledger of rulings" here: the base sha, Task 0's counts and answers, each ruling. Commit
      `docs(plans): the saved state plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close N --comment "Landed in <sha>: <one line>"` for #647 (say that a program failing within
      2 s counts as a failed start), #658 (say that builds before the sha still refuse, name `layouts.superseded.json`
      and link the issue for the other three stores) and #635.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`, section by section:
      - where a session goes when its start fails, and what is on disk when: `lifecycle/start.rs`'s module doc and
        ADR-0034;
      - the file rules, the tables and the alternative in the owner flag: `beside.rs`'s module doc and ADR-0034.

      `git grep -n 2026-12-15-saved-state`, de-link, delete the file, name the sha that holds it, and land.
- [ ] **Clean up:** remove the worktree and the `plan/saved-state` branch. Report the ledger, the counts and the issues
      filed.

## Ledger of rulings

Base 2d902680 (handover-exit landed). Task 0's gate was red on one flaky test, unrelated (#675, fixed on its own branch,
b2f75b37). Gates after that, as "Passed / Failed": 6949 / 0 (Task 1), 6981 / 0 (Tasks 1 to 3), 7025 / 0 (all, before the
final review's fixes). `assert_newer_file_is_left_alone`'s tests of the other three stores stayed green.

1. Task 1 had no move commit: `capture_logs` was already one function (5968c138). Cost if wrong: none.
2. The full gates ran in a detached worktree at each task's commit; Tasks 2 and 3 shared one, since they may not land
   apart. Cost: a red found one step later.
3. A save sets aside only a file whose version it could read; a torn one is written over. Cost: a damaged file is not
   kept, as before.
4. #675 landed first, on its own branch. Cost: one more landing.
5. A scratch terminal that its workspace's failed last tab ends before it started goes back as saved. Cost: a richer
   record than a live exit gives.
6. **Owner (2026-12-15): a reopened or restored terminal whose folder is missing does not start.** This plan said such a
   start failed already; in fact the server retried it in the home folder (ADR-0030). New tabs, splits and profiles
   still do. Cost, accepted: a login without a network drive takes those tabs out of their workspaces.
7. A folder that exists but cannot be entered still uses up the fallback shells. Cost: a rare extra fallback.
8. Only a session put back saves the layouts early after a quick exit. Cost: none known.
9. A store file the start could not read is kept as `<name>.unread-<secs>` by the next save, never removed or written
   over; the plan's "skipped" lost the latest layouts. Where permissions refuse a link and a copy, it is renamed. Cost:
   one leftover file; if that save's write fails as well, only that name remains.
10. A server that loaded no workspaces writes no empty layout, so an unused older build does not win. An *upgrade* from
    one still hands on its empty layout. Cost: that arrangement is copied back by hand from `layouts.superseded.json`.
11. After a read fault at the start of an upgrade's new server, no superseded copy is made. Cost: what only the newer
    format held; it needs a version 5 first.
12. A terminal that cannot be taken over after a crash keeps its session whole; one in "Recovered" has none to keep.
13. The first window after a restore is told how many terminals could not start. Cost: one notice to remove.
14. Task 4 had no red run before its code; 24 named breaks were shown failing instead.

Filed: #676 (fixed here), #677 (the other three stores), #678 (Recently Closed cannot be saved but the layouts can),
#679 (an attach notice can hide another).
