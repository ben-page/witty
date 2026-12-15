# Links Window Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** none unsettled. Two decisions change what a user sees: a refused file's pill now says so, and its
Ctrl+click does nothing (#262); an opener that fails within 10 s of starting shows a notice (#256). The plan takes
both from the issues' own wording, with their costs in the table. One ADR text changes: ADR-0053's thread list gains
`jetty-open`, as a revision. No new dependency and no protocol change.

**Goal:** Opens never wait behind a file check (#257). An opener that starts and then fails says so (#256). The pill
says up front when the desktop won't take a file (#262). A same-text repaint keeps the hover (#264). Plus the window
side of the links test gaps (#260) and code follow-ups (#261).

**Architecture:**
- jetty-ui link worker: a third lane, `jetty-open`, runs `Job::Open`. `jetty-links` keeps file checks, the login-shell
  query and the screenshot save. A hover's file check also computes the desktop verdict when the window asks for it.
  Late opener failures come back as a second `Reply::Opened`.
- jetty-platform `open`: each `Desktop` open takes an `OnOpenerFailure` callback. The reaper thread starts first and
  spawns the child itself, so no zombie is possible. `XdgDesktop::new` takes the XDG dirs from the composition root.
  The module splits into `open.rs` (port and shared types), `open/xdg.rs` and `open/reaper.rs`: #435's Windows and
  macOS desktops go in as siblings.
- jetty-ui hover: `LinkState::update` asks `TermView::cells_unchanged` before dropping a hover, a waiting file or a
  pending request.

**Tech Stack:** Rust (workspace toolchain), egui, `crossbeam-channel`. No new dependency.

**Spec:** the issues, paraphrased:
- #256: `spawn_reaped` (`crates/jetty-platform/src/open.rs:225`) discards `child.wait()`. Wanted: an opener that starts
  and then fails shows "Couldn't open {target}: …", sent back on the link worker's reply channel. The window never
  waits for the opener.
- #257: one `jetty-links` thread runs file checks and opens in arrival order (`jobs.rs:219-224`, `Job::lane`), so an
  open waits behind a check stuck on a hung mount. URLs hover without the worker, so a Ctrl+click on a URL can queue
  behind one. Wanted: a fix with a test that uses a `FileReader` that blocks; no benchmark.
- #262: with no editor, a text file's pill says "Open · <path>", but the click may refuse it
  (`worker_core.rs:146-175`). Wanted: the pill says so up front, as it does for other refused targets.
- #264: `LinkState::update` (`crates/jetty-ui/src/links.rs:266-278`) drops the hover on any changed row it covers.
  So `watch` and full-screen repaints disarm a still pointer. Wanted: drop only when the cells under its ranges
  change.
- #260 and #261: see the split below.

**#260 / #261 split with links-core.** This plan takes:
- #260 jetty-ui: a waiting file link that wraps or is partly off screen; a bare `image/` type from `xdg-mime`.
- #260 jetty-platform, `open.rs` items only: a non-ASCII URL in the scheme check; the `spawn_detached` half of the
  empty-program pair (an explicit refusal plus its test).
- #261: `links_tests.rs` and `link_worker.rs` over the mark; `spawn_reaped`'s zombie; the XDG dirs passed in; the
  default-app cache that never refreshes; the line over 120 columns at `open.rs:46`.

links-core takes:
- #260: every jetty-vt, jetty-term, jetty-server and jetty-preview bullet; the `plan_open`/editors half of the
  empty-program pair.
- #261: the `osc.rs` and `grid/link.rs` splits; `TERM_PROGRAM_VERSION`; the one host check; `Style`
  `#[non_exhaustive]`; `open_regular`'s `debug_assert` (`unix/files.rs`); the jetty-config blank line; `editors.rs`
  doc lines.

**Already done (close or trim at landing):**
- #261 `router/queries.rs` link lookup: 137 lines (`wc -l crates/jetty-server/src/router/queries.rs`).
- #261 `jetty-ui/src/links.rs` (303), `app/pointer.rs` (367) and `app/links.rs` (330) are under the mark
  (`wc -l`).
- #261: no line of the link worker's module doc runs over 120 columns (`awk 'length>120'` over
  `app/link_worker*.rs app/link_worker/*.rs` prints nothing).

**Binding:** `docs/engineering/standards.md` §1.2, §2, §3; ADR-0036, ADR-0053.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #257 how opens stop waiting | Checks and opens share `jetty-links`. | A third lane, `jetty-open`, for `Job::Open`. It has its own `WorkerCore` and never asks the login shell. It reuses the lane, executor and panic machinery `jetty-launch` already has, and leaks no thread. | A deadline on each check: a `stat` stuck in the kernel can't be cancelled. Every timed-out check would leave a thread behind, and the plan would need a cap on them. Limit of this choice: an open whose own file sits on a mount that hung after its hover holds later opens. |
| #256 which failures are reported | None. | A non-zero exit or a signal within `OPENER_FAILURE_WINDOW` = 10 s of the spawn. Later failures are logged at `debug`. In generic mode `xdg-open` waits for the app, and a viewer closed a minute later with a non-zero code is no failed open. | Reporting every exit: stray notices long after the app showed. Stderr capture: the handler inherits stderr and keeps the pipe open, so the reaper would wait on the app. |
| #256 copy | — | `xdg-open` codes (its man page): 1 "xdg-open refused its arguments (exit status 1)"; 2 "xdg-open found nothing there (exit status 2)"; 3 "the desktop lacks a tool xdg-open needs (exit status 3)"; 4 "the desktop could not open it (exit status 4)"; other n "xdg-open failed (exit status n)"; a signal "xdg-open was stopped by signal n". A detached editor: "{program} exited with status n" / "{program} was stopped by signal n", `program` being argv[0]'s file name. All after "Couldn't open {target}: ". | Bare exit codes: unreadable. |
| #256 how the failure travels | — | `Desktop` methods take `OnOpenerFailure = Box<dyn FnOnce(String) + Send>`, called at most once and dropped uncalled otherwise. The worker's callback sends a second `Reply::Opened { result: Err(Failed(text)) }` and wakes the window. The notice code then needs no change; User Guides gets its own notice. | A new reply variant: a second notice path for the same words. A handle the window polls: per-frame state. |
| #262 when the pill's verdict is computed | Only at click. | On hover, for media always, and for a text file when `Job::Facts.desktop_check` is set. The window sets it when `plan_open` with no desktop text app plans the desktop. The verdict is cached with the facts for `FACTS_TTL`. | Always: an `xdg-mime` spawn on every text hover for users who set `$EDITOR`. |
| #262 Ctrl+click on a link the pill marks refused | Sends the open; the worker refuses with a notice. | Does nothing, as for refused schemes and hosts. The pill already said why. The click-time check stays and still refuses a file that changed after the hover. | Click still sends: a notice that repeats the pill. |
| #262 media too | Media refusal also only at click. | Same as text: the pill says "Jetty won't hand {path} to the desktop". | A pill that promises a media open the click refuses: the same bug. |
| #264 what "changed" means | Any changed row under the hover. | A changed row under the hover, waiting file or pending request drops it only when its row start moved, or when a cell it covers holds different text (base char plus zero-width chars, the real cells under a preedit). Style changes (`watch -d`) keep it. A pending request compares the pointer's whole row. Scroll, resize and viewport offset still drop. | Whole-row compare for the hover: a link beside a ticking counter would still drop. Re-asking the server on every repaint: one `LinkAt` per frame under the pointer. Limit: an OSC 8 target swapped under identical text keeps the old target until the pointer moves. The pill names what opens, and the worker re-checks a file. |
| #261 default-app refresh | Cached for the window's life. | `APPS_TTL` = 30 s per MIME type. | No TTL: a changed default app needs a new window. A per-hover query: an `xdg-mime` spawn each time. |
| #261 XDG dirs | `default_app` reads `XDG_DATA_HOME`/`XDG_DATA_DIRS` itself (`open.rs:114-116`). | `XdgDesktop::new(data_home, data_dirs, home)` keeps the computed `applications` dirs. `apps/client/src/main.rs:176` passes `std::env::var_os(..)` and `jetty_platform::home_dir()`, as it already does for `VISUAL`/`EDITOR`. | Leave it: env reads stay hidden in a platform crate, untestable without touching the process env. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh links-window`, then `cd ~/Solutions/jetty-links-window` or use
  absolute paths. Never the EnterWorktree tool. Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). A full gate
  takes up to an hour here. Between commits inside a task, the touched crates' `cargo test -p <crate>`, clippy, fmt
  and doc are enough. The full gate runs at each task's end and in `land.sh`.
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`jetty-ui`, `jetty-platform`, `jetty-client-app`, `docs(adr)`), staged by
  path, each carrying `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in tests: the waits are `recv_timeout` on a channel
  and the existing `HeldJobs`. Nothing blocks the render loop. The reaper's spawn handshake blocks only the
  `jetty-open` thread, and only for the spawn.
- Shared files, edited additively:
  - `crates/jetty-platform/src/lib.rs`: the `open` re-export line gains `OnOpenerFailure`.
  - `apps/client/src/main.rs:176`: one expression.
  - `crates/jetty-ui/benches/frame.rs`: `NoDesktop`'s signatures.
  - `crates/jetty-ui/src/app/test_support/fakes.rs`: `FakeDesktop` only.
  - `crates/jetty-ui/src/app/windows/tests.rs`: `a_launch_is_answered_while_a_file_job_waits` only.
  - `crates/jetty-ui/src/term_view.rs`: one `mod` line; `term_view/tests.rs`: two helpers made `pub(super)`.
  - `crates/jetty-ui/src/app/session.rs`: `drop_redrawn_link` only.
  - `docs/user/links.md`: the "If the opener fails" line and the "A text file refused this way" paragraph only.
  - `docs/adr/0053-…md`: the `FileReader` item and one Revisions entry.
- links-core shares two of these files. In `app/links.rs` it changes `editor_setting` and its call in `text_plan`
  (#254, `editor_in_tab`), and it adds one test to `links_tests.rs`. Whichever lands second rebases.
  `wants_desktop_check` (Task 4) calls `editor_setting`, never builds an `EditorSetting` itself, so it follows
  theirs. Their test goes into the matching `links_tests/` child.
- **Untouched:** `git diff main...HEAD -- crates/jetty-core crates/jetty-config crates/jetty-platform/src/editors.rs
  crates/jetty-platform/src/editors crates/jetty-platform/src/unix crates/jetty-platform/src/x11 crates/jetty-vt
  crates/jetty-pty crates/jetty-term crates/jetty-preview crates/jetty-server crates/jetty-protocol
  crates/jetty-ui/src/app/settings_dialog crates/jetty-ui/src/app/pointer.rs crates/jetty-ui/src/app/activity
  crates/jetty-ui/src/app/connection.rs docs/user/settings.md` prints nothing at every task.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it into this file as "## Ledger of rulings".

## Review Focus

1. **A late failure after the window moved on**: the notice still names the target, and a window that closed drops
   it silently, because the send to a dropped receiver fails and is ignored. Task 3:
   `a_late_failure_after_the_worker_is_gone_is_dropped`.
2. **A pill marked refused whose file became fine**: the click does nothing until the cache (2 s) lapses and the
   pointer re-enters. A pill marked fine whose file became a script: the click-time check still refuses. Task 4:
   `a_file_that_became_a_script_after_the_hover_is_refused_on_click`.
3. **The login shell's editor adopted after the first hover**: that hover's verdict was computed, but the plan now
   names an editor. The pill must name the editor, not the refusal. Task 4: `an_editor_wins_over_a_refused_verdict`.
4. **A preedit over the link's row** during a same-text repaint: the real cells are compared, never the preedit.
   Task 5: `under_a_preedit_the_real_cells_are_compared`.
5. **Lanes after a panic**: `jetty-open` stops alone. Opens then fail with "not running", while hovers and launches go
   on. Task 2 extends `a_thread_that_stops_leaves_the_other_running` to three lanes.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts in the ledger.
- [ ] `git log --oneline f40bc55b..main -- crates/jetty-ui/src/app/link_worker* crates/jetty-ui/src/app/links*
      crates/jetty-ui/src/links* crates/jetty-ui/src/term_view* crates/jetty-platform/src/open.rs docs/user/links.md
      docs/adr/0053*`. Read each diff. If links-core landed first, re-check the split above against what it did.
- [ ] Re-locate every cited line: `grep -n` for `fn spawn_reaped`, `var_os("XDG_DATA`, `fn lane`, `fn update`
      (links.rs), `fn drop_redrawn_link`, `fn open_link`, `fn hover_pill_text`, `fn range_survives`,
      `fn check_for_desktop`, `fn default_app` (worker_core.rs), `held_apart(`, `impl Desktop for`. Record them.
- [ ] Record line counts: `wc -l` of `app/links_tests.rs`, `app/link_worker.rs`, `app/link_worker/tests.rs`,
      `crates/jetty-platform/src/open.rs`, `term_view/tests.rs`.

## Task 1: Split the files this plan grows (pure moves; jetty-platform, jetty-ui; #261)

- **Files:**
  - `crates/jetty-platform/src/open.rs` keeps the module doc, `Desktop`, `ShellEditor`, `DesktopApp`,
    `check_web_url` and `is_plain_mime`.
  - `open/xdg.rs` takes `XdgDesktop`, `bounded_stdout`, `filetype_answer`, `editor_vars`, `is_desktop_id`,
    `applications_dirs` and `desktop_entry_name`; `open/reaper.rs` takes `spawn_reaped`. `open.rs` re-exports
    `XdgDesktop`. Tests go beside what they test (`open/tests.rs`, `open/xdg/tests.rs`). Fix the 125-column doc line
    of `login_shell_editor`.
  - `crates/jetty-ui/src/app/link_worker.rs`: move the `#[cfg(test)]` executors and constructors (`InlineExecutor`,
    `Held`, `HeldJobs`, `inline`, `inline_asking_login_shell`, `inline_with`, `held`, `held_apart`) to
    `link_worker/test_exec.rs`, behind `#[cfg(test)] mod test_exec;`.
  - `link_worker/tests.rs` keeps its helpers and the facts and open tests. Move the relaunch, launch, screenshot and
    thread tests to `tests/threads.rs`, and the panic tests to `tests/panics.rs`.
  - `app/links_tests.rs` keeps the helpers. Move the hover and redraw tests to `links_tests/hover.rs`, the pill tests
    to `links_tests/pill.rs`, the Ctrl+click tests to `links_tests/opens.rs`, and `desktop_click` onwards to
    `links_tests/desktop.rs`. `app.rs` is unchanged.
- **Requirement:** names and assertions unchanged; only `mod`, `use` and visibility lines change. Every file under
  ~400 lines. Equal test counts before and after: `cargo test -p jetty-platform --lib open`,
  `cargo test -p jetty-ui --lib app::link_worker`, `cargo test -p jetty-ui --lib app::links_tests`.
- [ ] Move, count, run the untouched check, `scripts/check.sh`. Two commits:
      `refactor(jetty-platform): the opener splits into its port, the xdg desktop and the reaper` (`Refs #261 #435`);
      `refactor(jetty-ui): the link worker's test executors and the links tests load from their own files`
      (`Refs #261`).

## Task 2: Opens run on their own lane; default apps refresh (jetty-ui; #257, #261)

- **Files:** `link_worker.rs`, `link_worker/jobs.rs`, `worker_core.rs`, `test_exec.rs`, `tests.rs`,
  `tests/threads.rs`, `app/windows/tests.rs`, `docs/adr/0053-no-file-or-process-io-on-the-ui-thread.md`.
- **Interfaces:**
  - `Lane::Open`; `Job::Open` → `Lane::Open`, everything else as today.
  - `LinkWorker::new(links, launch, open: Start)`; `spawn` starts `jetty-links`, `jetty-launch` and `jetty-open`.
    `jetty-open`'s core is `WorkerCore::new(files, desktop, false)`.
  - `held_apart` returns `(Self, HeldJobs, HeldJobs, HeldJobs)`: links, launch, open.
  - `worker_core.rs`: `pub(super) const APPS_TTL: Duration = Duration::from_secs(30)`. `apps` entries carry their
    `Instant`, and `default_app(&mut self, mime, now)` asks again once the entry is `APPS_TTL` old.
- **Tests:**
  - `tests/threads.rs`: `an_open_is_not_held_behind_a_stuck_file_check`.
    - A `GatedFiles` reader (in the test file) wraps `FakeFiles`. Its `facts("/hung/x")` waits on a gate
      (`recv_timeout(30 s)`).
    - `LinkWorker::spawn(.., false, ..)`; send `facts_job("/hung/x")`, then `open_url_job("https://a.example/")`.
      `recv_timeout(10 s)` gives `Opened` `Ok`.
    - Adversarial:
      - an `Open::Path` of `/a.txt` (text, in the table) is answered too, while the check still hangs;
      - with `ask_login_shell: true` and `GatedDesktop`'s login shell held, a URL open is still answered;
      - two opens are answered in the order sent;
      - after the gate opens, the hung check's `Reply::Facts` arrives.
    - Break: route `Job::Open` back to `Lane::Links`; the first `recv_timeout` returns `None`.
  - `tests.rs`: `a_default_app_is_asked_again_after_apps_ttl`, using the state of
    `the_text_app_is_asked_once_and_media_apps_once_per_type`. Facts at `now` and at `now + APPS_TTL - 1 ms` make one
    `DefaultApp("text/plain")` call; at `now + APPS_TTL` they make a second. Break: ignore the age.
  - Update the lane tests to three lanes, comments included: `a_launch_is_not_held_behind_the_links_thread`, and
    `a_thread_that_stops_leaves_the_other_running`, which now also covers `jetty-open` stopping alone.
  - `app/windows/tests.rs` `a_launch_is_answered_while_a_file_job_waits`: destructure four. The job that holds
    `links` becomes `Job::Facts` (a file on a hung mount, as its comment says), and the last assert says the file
    check still waits.
- [ ] Update the module docs of `link_worker.rs` and `Lane`. Revise ADR-0053 per
      `docs/rules/process/docs-and-rules.md`. The `FileReader` item now says: hover checks on `jetty-links`; opens,
      their re-check and their `Desktop` calls on `jetty-open`. Add `; revised <date> (#257)` and a Revisions entry
      quoting the replaced text.
- [ ] Red, implement, breaks, `scripts/check.sh`. Commits:
      - `fix(jetty-ui): a link open no longer waits behind a file check` (`Refs #257`);
      - `fix(jetty-ui): the desktop's default apps are asked again after 30 s` (`Refs #261`).

## Task 3: An opener that fails after starting shows a notice (jetty-platform, jetty-ui, apps/client; #256, #261, #260)

- **Files:** `crates/jetty-platform/src/open.rs`, `open/xdg.rs`, `open/reaper.rs` and their tests, `lib.rs`;
  `apps/client/src/main.rs`; `crates/jetty-ui/benches/frame.rs`, `test_support/fakes.rs`, `link_worker.rs`,
  `worker_core.rs`, `test_exec.rs`, `link_worker/tests*.rs`, `links_tests/opens.rs`; `docs/user/links.md`.
- **Interfaces:**
  - `pub type OnOpenerFailure = Box<dyn FnOnce(String) + Send>`.
  - `Desktop::open_url(&self, url, failed: OnOpenerFailure)`, and likewise `open_path` and `spawn_detached`.
  - The doc states the contract #435 relies on: an implementation calls `failed` at most once, from any thread, only
    when the program started and then reported a failure within 10 s. Otherwise it drops it. A failure known at
    once (ShellExecute's return) is the `Err`, and `failed` is dropped.
  - `reaper.rs`: `spawn_reaped(command: Command, thread: &str, describe: impl Fn(ExitStatus) -> Option<String> + Send
    + 'static, window: Duration, failed: OnOpenerFailure) -> io::Result<()>`. It spawns the named thread first. The
    thread spawns the child, hands the spawn result back on a `sync_channel(1)` that the caller `recv`s, then waits.
    It calls `failed(describe(status)?)` only if the exit came within `window` (`OPENER_FAILURE_WINDOW` = 10 s). A
    thread that ends before answering is `io::Error::other("the opener's thread stopped")`. No child exists when the
    thread fails to start: the zombie is gone by construction.
  - `xdg.rs`: `xdg_open_failure(ExitStatus) -> Option<String>`; `reaper.rs`:
    `program_failure(program: &str, ExitStatus) -> Option<String>`. The copy is the table's.
  - `XdgDesktop { applications: Vec<PathBuf> }` with `XdgDesktop::new(data_home: Option<OsString>, data_dirs:
    Option<OsString>, home: Option<PathBuf>) -> Self`. `default_app` searches `self.applications`, and `Copy`
    goes.
  - `spawn_detached` refuses an empty program word (`InvalidInput`, "no program to run") before any spawn.
  - jetty-ui: `WorkerCore` gains `late: Option<LateReplies>`, where `LateReplies { replies: Sender<Reply>, wake:
    Arc<dyn Fn() + Send + Sync> }`. `spawn_thread`, `InlineExecutor` and `HeldJobs` set it; the test ones use a
    no-op wake. `open` builds each callback from the job's `Open` and `Origin`.
  - `FakeDesktop` keeps each callback in `openers: Arc<Mutex<Vec<OnOpenerFailure>>>`, plus
    `fail_opener(&self, error: &str) -> bool`, which calls the oldest.
- **Tests:**
  - `reaper` tests (real processes):
    - `a_failing_opener_is_reported`: `sh -c 'exit 4'` with `xdg_open_failure` → the callback's channel gives "the
      desktop could not open it (exit status 4)" within `recv_timeout(10 s)`;
    - `a_succeeding_opener_is_never_reported`: `true` → `Err(Disconnected)` (callback dropped uncalled);
    - `a_failure_after_the_window_is_not_reported`: window `Duration::ZERO`, `exit 4` → `Disconnected`;
    - `a_program_that_cannot_start_is_an_error_at_once`: `/nonexistent/jetty-x` → `Err` from the call, then
      `Disconnected`.
    - Break: the thread ignores the status; the first test times out.
  - `xdg` and `reaper` tests: `failure_text_names_each_xdg_open_code`. Use `ExitStatusExt::from_raw`:
    `0` → `None`; codes 1-4, 7 and signal 9 give the table's words; `program_failure("code", ..)` for code 1 and
    signal 15.
  - `open` tests:
    - `a_non_ascii_url_is_checked_without_panic` (#260): `"htt\u{e9}s://x"`, `"ｈttps://x"` and `"https:"` followed
      by a multi-byte char refused; `"https://例え.jp/"` accepted;
    - `spawn_detached_refuses_an_empty_program` (#260): `[""]` and `["", "/a.txt"]` → `InvalidInput`;
    - `applications_dirs_follow_the_xdg_defaults` moves to `XdgDesktop::new(..)` and asserts its `applications`.
  - `link_worker/tests/threads.rs`: `a_late_opener_failure_is_answered_and_wakes_the_window`.
    - `spawn` with a `FakeDesktop` and a wake counter; open a URL → `Opened` `Ok`; `fail_opener("x")` →
      `recv_timeout` gives `Opened { result: Err(Failed("x")) }`, and the wake count rose.
    - Adversarial: `a_late_failure_after_the_worker_is_gone_is_dropped`: drop the worker, then `fail_opener` → no
      panic.
  - `links_tests/opens.rs`: `an_opener_that_fails_after_starting_shows_a_notice`.
    - Ctrl+click a URL (the `a_failed_open_shows_a_notice` state), no notice; `fail_opener("the desktop could not
      open it (exit status 4)")`; `flush_worker` → the notice "Couldn't open https://a.example/x: the desktop could
      not open it (exit status 4)".
    - Adversarial:
      - for `Origin::UserGuides` the guides notice;
      - a text file opened in a tab makes no `Desktop` call, so `fail_opener` returns `false`.
    - Break: `open` passes a no-op callback.
- [ ] Update `docs/user/links.md`'s line "If the opener fails to start…". It becomes: "If the opener fails to start,
      or reports a failure within 10 seconds, a notice says "Couldn't open …" with the reason."
- [ ] Red, implement, breaks, `scripts/check.sh`. Commits:
      - `fix(jetty-platform): an opener that fails after starting is reported, and never left a zombie`
        (`Refs #256 #261`);
      - `refactor(jetty-platform): the composition root passes the XDG data dirs` (`Refs #261`), with
        `apps/client`'s line in the same commit, scoped `jetty-platform`;
      - `fix(jetty-ui): a link whose opener fails after starting shows a notice` (`Refs #256`).

## Task 4: The pill says when the desktop won't take a file (jetty-ui; #262, #260)

- **Files:** `crates/jetty-ui/src/links.rs`, `links/pill_text.rs`, `app/links.rs`, `app/link_pill.rs`,
  `link_worker/jobs.rs`, `worker_core.rs`, `link_worker/tests.rs`, `links_tests/desktop.rs`, `links_tests/pill.rs`;
  `docs/user/links.md`.
- **Interfaces:**
  - `crate::links::DesktopCheck { #[default] NotAsked, Opens, Refused }`: `Copy`, `Eq`.
  - `Hover.desktop: DesktopCheck`; `set_hover` takes it.
  - `Job::Facts.desktop_check: bool`; `Reply::Facts.desktop: DesktopCheck`.
  - The worker computes the verdict for media always, and for text when `desktop_check` is set. It runs the same
    `desktop_refusal`/`media_desktop_refusal` inputs as the click. The type's default app comes through the TTL
    cache, since the click re-checks fresh. The verdict is cached with the facts (`FACTS_TTL`).
  - `ClientApp::wants_desktop_check(&self, path: &str) -> bool`: `plan_open` with the window's setting and env and
    `desktop_text_app: None` matches `OpenPlan::Desktop`. `apply_link` sets the flag from it.
  - `Opener::NotForDesktop { text: bool }`. `pill_text` then shows exactly `not_for_desktop_notice(path, text, home)`
    with nothing bold.
  - `hover_pill_text` picks it for a text file whose plan is `Desktop` and for a media file, when `desktop ==
    Refused`. An editor plan always wins. `open_link` sends nothing in the same cases.
- **Tests:**
  - `link_worker/tests.rs`:
    - `a_text_files_desktop_check_comes_with_its_facts`: plain head, `text/plain` typed, same app → `Opens`;
      head `#!/bin/sh` → `Refused`; typed `text/x-python` with another default app → `Refused`; no type → `Refused`.
    - `no_desktop_check_is_made_unless_asked`: `desktop_check: false` → `NotAsked`, and no `FileType` call recorded.
    - `a_media_file_is_always_checked`: png typed `image/png` → `Opens`; typed `image/` (#260's length guard) →
      `Refused`; `image/svg+xml` → `Refused`.
    - `the_desktop_check_is_cached_with_the_facts`: two facts within `FACTS_TTL` → one `FileType` call; past it,
      two.
  - `links_tests/desktop.rs` (state: `desktop_click`'s setup, no editor):
    - `a_script_pill_says_the_desktop_wont_take_it`: `/home/u/run.sh` with head `#!/bin/sh` → the armed pill reads
      "Jetty won't hand ~/run.sh to the desktop; set [links] editor to open it"; Ctrl+click → no `Path` call, no
      notice.
    - `an_editor_wins_over_a_refused_verdict`: hover with no editor (`Refused`), then `editor_env.editor =
      Some("vim")` → the pill names Vim, and Ctrl+click launches it in a tab.
    - `with_an_editor_no_desktop_check_runs`: `$EDITOR` set before the hover → no `FileType` call.
    - `a_file_that_became_a_script_after_the_hover_is_refused_on_click`: hover plain (`Opens`), then
      `set_head(.., b"#!/bin/sh")`; Ctrl+click → today's "Jetty won't hand …" notice and no `Path` call.
    - `a_media_pill_says_the_desktop_wont_take_it`: png typed `application/x-java-archive` → "Jetty won't hand
      ~/x.png to the desktop"; click sends nothing.
    - The existing `the_desktop_never_gets_a_script_or_a_desktop_file` and
      `a_media_file_the_desktop_could_run_is_not_handed_to_it` keep their case tables. Each case now asserts the
      pill's refusal and that the click sends nothing.
  - `links_tests/pill.rs`: `pill_text_for_each_target` gains the two `NotForDesktop` rows.
  - Break: the worker answers `NotAsked` always; the script pill reads "Open · ~/run.sh".
- [ ] Update `docs/user/links.md`'s paragraph "A text file refused this way shows…". It becomes: "The pill says so
      before you click: "Jetty won't hand … to the desktop; set [links] editor to open it", and Ctrl+click does
      nothing." Keep the rest of the paragraph.
- [ ] Red, implement, break, `scripts/check.sh`. Commit
      `fix(jetty-ui): the link pill says when the desktop won't take a file` (`Refs #262 #260`).

## Task 5: A same-text repaint keeps the hover (jetty-ui; #264, #260)

- **Files:** `crates/jetty-ui/src/term_view.rs` (`mod cells;`), create `term_view/cells.rs` and
  `term_view/cells/tests.rs`; `links.rs`; `app/links.rs` (`apply_link`); `app/session.rs` (`drop_redrawn_link`);
  `links_tests.rs` (helpers), `links_tests/hover.rs`.
- **Interfaces:**
  - `TermView::cells_unchanged(&mut self, cells: &[SelRange], u: &TermUpdate) -> bool`, in `cells.rs`, a child
    module, so it reads `scratch` and `overlay`. It is `false` when `u`'s size or `viewport_offset` differ. For each
    changed row that a range covers (`SelRange::cols_on_row`), it is `false` when the row's start in `u.row_starts`
    (when `Some`) differs from `self.row_starts`, or when any covered cell's text differs. The cells compared are
    the overlay's saved ones under a preedit. Otherwise `true`. Share a private row-compare helper with
    `range_survives` only if its tests stay green unchanged.
  - `LinkState::update(&mut self, u, unchanged: impl FnMut(&[SelRange]) -> bool) -> bool`. It asks `unchanged` for
    each of these that is in `u.term`, whether or not a changed row touches it, because size and offset are checked
    there:
    - the hover survives when `unchanged(&hover.cells)`;
    - a waiting file survives when `unchanged(&waiting.cells)` (`Waiting` stores `cells`);
    - the pointer and its pending request survive when `unchanged` holds for the pointer's whole row.

    Whatever fails is dropped as `drop_hover` does. It returns whether a hover or a waiting file was dropped.
  - `answer` takes `cells_of: impl FnOnce(&LinkView) -> Vec<SelRange>`; empty → `Ignore`.
  - `drop_redrawn_link` passes `|cells| view.cells_unchanged(cells, u)` through `mirror.term_mut`. The module doc's
    rule list says what drops.
- **Tests:**
  - `cells/tests.rs`, state from `term_view/tests.rs`'s `view_with` and `next` (made `pub(super)`, nothing else
    there changes):
    - `same_text_is_unchanged`;
    - `a_change_inside_the_cells_is_a_change`;
    - `a_change_outside_the_cells_is_not`;
    - `a_moved_row_start_is_a_change`;
    - `a_new_size_or_offset_is_a_change`;
    - `under_a_preedit_the_real_cells_are_compared` (`set_preedit` over the row, same text → unchanged).
  - `links_tests.rs`: the `update` helper takes `&[(u16, &str)]` row texts; add `write_rows(app, &[(u16, &str)])`.
    The existing tests write text that differs from the mirror's, so they keep their meaning:
    `a_redrawn_row_drops_the_hover`, `an_update_under_the_pointer_cancels_a_pending_request` and
    `a_redrawn_row_while_the_worker_checks_drops_the_file`.
  - `links_tests/hover.rs`. State: row 2 written "see https://a.example/x now", hovering columns 4..=22, armed.
    - `a_same_text_repaint_keeps_the_hover`: row 2 re-sent unchanged → hover kept, still armed, `generation`
      unchanged, no request.
    - `a_change_beside_the_link_keeps_it`: only columns 30+ change → kept.
    - `a_change_in_the_links_cells_drops_it`: one char at column 10 → dropped; nothing asked until the pointer moves.
    - `a_same_text_row_that_moved_drops_it`: `row_starts` shifted one line, same text → dropped.
    - `a_same_text_repaint_keeps_a_pending_request`: the pointer's row re-sent unchanged before the answer → the
      answer hovers.
    - `a_same_text_repaint_keeps_a_waiting_file` (`checking_a_file`'s state).
    - #260: `a_waiting_file_that_wraps_is_dropped_by_a_change_on_its_second_row`: range `p(70, 2)..=p(9, 3)`,
      change row 3 column 5.
    - #260: `a_waiting_file_partly_off_screen_is_dropped_by_a_change_on_its_visible_part`: range
      `p(70, 23)..=p(9, 24)` on the 24-row grid, change row 23 column 75. Adversarial: a range wholly below the grid
      is `Ignore`d.
  - Break: `cells_unchanged` returns `false`; the same-text tests fail as today's code does.
- [ ] Red, implement, break, `scripts/check.sh`. Commits:
      - `fix(jetty-ui): a link hover survives a repaint that leaves its text alone` (`Refs #264`);
      - `test(jetty-ui): a waiting file link that wraps or runs off screen is dropped by its own cells` (`Refs #260`).

## Task 6: Close the plan

- [ ] **Follow-ups.** Do the closely related ones this work turns up: items in #256, #257, #260 (UI half), #261 (UI
      half), #262 and #264, work in the files changed above, and review findings in that code. Each must need no
      owner ruling and take about half a day or less. Land them with this work or as a second landing.
      Defer only what needs an owner ruling, a hand check, an upstream post or a new design, what touches links-core's
      files or another wave-2 plan's, or what is larger. File each deferred item as an issue with a recommendation.
      Candidates to weigh:
      - a bound on hover checks for a hung mount (hovers still stall);
      - `SaveScreenshot` moving off `jetty-links`.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Then
      `git log --oneline <old-base>..main -- crates/jetty-ui crates/jetty-platform/src/open* apps/client docs/user/links.md docs/adr/0053*`.
      Re-read each change against this plan, especially links-core's and window-connection's. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count and the untouched check in the ledger. Write
      "## Ledger of rulings" here: base sha, Task 0's counts, each ruling. Commit
      `docs(plans): the links window plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close N --comment "Landed in <sha>: <one line>"` for #256, #257, #262 and #264.
      Comment on #260 and #261 naming the bullets that landed and the ones left to links-core (close if links-core
      already landed the rest). Comment on #409: the hand check now covers the refused pill, the late opener notice
      and a hover under `watch`. Comment on #435 naming the seams: `OnOpenerFailure`'s contract, `open/xdg.rs` as
      the sibling pattern, and `XdgDesktop::new` as Linux-only construction.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`:
      - walk each section;
      - what shipped goes to module docs, ADR-0053 and `docs/user/links.md`;
      - every future claim becomes an issue;
      - `git grep -n 2026-12-14-links-window`;
      - delete the file, naming its last sha in the commit; land with `scripts/land.sh`.
- [ ] **Clean up:** remove the worktree and the `plan/links-window` branch.

## Ledger of rulings

Base: d861e86b (main at worktree creation); rebased onto 332015a2 after window-connection landed. Gates (`check.sh`,
exit 0 each): baseline at d861e86b, script tests Passed: 299, Failed: 0, cargo tests Passed: 6586, Failed: 0 (40
ignored); after Task 5 and the rebase, 525def40: 299/0 and 6653/0; after the final fix wave, 26f899b6: 299/0 and
6658/0. Task 0 line counts: links_tests.rs 1557, link_worker.rs 498, link_worker/tests.rs 1297, open.rs 587,
term_view/tests.rs 735. The untouched check printed nothing at every task (measured from 332015a2 after the rebase,
since `d861e86b...HEAD` then spans main's own commits).

Each ruling: what was decided — why — cost if wrong.
- `links_tests/editor_in_tab.rs` (links-core's) stays its own child — it is that plan's matching child — a file move.
- Task 1: `link_worker/tests/threads.rs` split further into `relaunch`, `launch`, `screenshot`, `threads` — one file
  would be ~570 lines — file moves. Later `panic_message.rs`, `open_lane.rs` and `links_tests/late_opener.rs` split
  out the same way.
- Task 3: "within the window" is `elapsed < window` (strict) — `Duration::ZERO` then never reports, as the test
  needs — an exit at exactly 10 s goes unreported.
- Task 3: commit 1 carries jetty-ui's signature-only `Desktop` changes so every commit builds — a scope reading.
- Task 3: `apps/client/src/main.rs` gains a 7-line `xdg_desktop()` helper beside the one-expression call — clippy's
  `too_many_lines` on `main` — a textual conflict at the file's end.
- Task 3: `OPENER_FAILURE_WINDOW` stays private; the public doc says "10 s" — rustdoc refuses a public link to a
  private item — make it `pub` if #435's desktops need it outside `open`.
- Task 3: `XdgDesktop` lost `Default` as well as `Copy` — a default with no `applications` dirs finds no app names —
  add it back.
- Task 3: `FakeDesktop` keeps an opener callback only when the open returns `Ok` — the contract drops it on `Err`.
- Task 4: hover and click run one refusal function (`WorkerCore::refusal`, the type's app cached at hover, fresh at
  click), and the pill and the click decide "refused" by one predicate (`refused_for_desktop`) — they must agree — a
  small refactor.
- Task 4: a facts entry cached without a verdict computes one when a later job asks — `NotAsked` there would let a
  script's pill read "Open" — one more `xdg-mime` call per changed hover.
- Task 4: a text file whose head can't be read at hover gets `NotAsked`, not `Refused` — the pill would otherwise blame
  the desktop for an I/O error; the click's re-check names the real reason — a one-line change.
- Task 4: the NotForDesktop pill rows are their own test — clippy's `too_many_lines` on `pill_text_for_each_target`.
- Task 5: the pointer's whole row is compared only when there is no hover and no waiting file; any failure drops all,
  as `drop_hover` does — the literal reading contradicts `a_change_beside_the_link_keeps_it` or leaves a waiting file
  that can never hover; it rests on hover, pending request and waiting file never coexisting, now a `debug_assert!` —
  three lines.
- Rebase: `upgrade/tests.rs` conflicted with main's split of it; took main's side and re-applied the one-line third
  `Start` in `upgrade/tests/banner_run.rs`.
- Close: `SaveScreenshot` runs on `jetty-open`, not `jetty-launch` — opens and saves are both one-shot user actions
  with file I/O; launches stay process spawns — a save to a hung destination holds opens.
- Close: `jetty_platform::launch::spawn_reaped` (window launches) starts its thread first, like the opener's reaper —
  #261's zombie item's twin, touched by no other plan — a launch refused when the process is out of threads, where it
  used to open unreaped. Tested through a private `spawn_reaped_on` seam; the spawn bench's reap wait was fixed to
  match.
- Close: the hover row-start gap is fixed (every covered row's start is compared when an update carries starts) —
  a few lines in a file this plan created — a hover dropped on an update that moves rows without redrawing them.
- Close, left as is: the reaper tests' 10 s wait equals the window; no test forces the opener reaper's thread to fail
  to start; `PillCache` is not keyed on the editor env (unreachable); no wide-char case in the cells tests; an
  inconsistent grid drops the link on every update (only tests break a grid).
- Close, filed: #656 (a file hover on a hung mount stalls later hovers; needs an owner decision on the approach) and
  #657 (text hovers ask `xdg-mime` even when the desktop's text app is a known editor).
