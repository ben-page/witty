# 0053. No file or process I/O on the UI thread

- Status: Accepted; revised 2026-12-13 (#480, #538, #539, #495); revised 2026-12-15 (#257, #656, #657)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
Standards §1.1 said "The UI never touches PTYs, git or the filesystem". The client does touch files: it reads and
writes `config.toml` and keeps its client state on disk (#192). What the rule protects is the render loop: a frame
must never wait on the disk or on a process. `jetty-ui` also built its own effects: it started the config watcher and
a config-writing thread, and spawned `xdg-open` and new-window processes from the window (#214). The work for #214
moved the config file and `xdg-open` behind ports, #480 moved the start of a new window's process off the UI thread,
and #538 moved the `--screenshot` debug option's PNG write off it. The other way to honour the old sentence, moving
config and client state behind the server, would be a wire change for files only the client uses.

## Decision
No file or process I/O on the UI thread; config and client state are client-side files reached through injected
ports.

- **PTYs and git stay on the server.** The UI talks to the server through `protocol` only.
- **`jetty-ui` names no file or process call.** Its effects are ports; `apps/client` builds every adapter and hands
  it to the window in `AppOptions` (`apps/client/src/main.rs`):
  - `SettingsPort` (`crates/jetty-ui/src/settings_port.rs`): saves the window's settings edits and hands back every
    read of `config.toml`. A call queues and returns. Adapter: `SettingsFilePort`
    (`apps/client/src/settings_port.rs`), over `jetty_config::SettingsFile`, which owns the file's thread and watch.
  - `ClientStateStore` (`jetty-core`, `crates/jetty-core/src/ports.rs`): the client state. Adapter:
    `JsonClientStateStore` (`jetty-persist`). `apps/client` loads the state before the window opens; the window
    saves it on a short-lived thread (`save_client_state`, `crates/jetty-ui/src/app/client_state.rs`).
  - `FileReader` (`jetty-preview`): checks and sniffs a link's file. Adapter: `jetty_preview::LocalFiles`. Called only
    on the window's link worker (`crates/jetty-ui/src/app/link_worker.rs`): a hover's check and its read of a file's
    first bytes through a prober (`jetty_platform::probe`, at most four threads named `jetty-link-chk`, with a deadline
    and the mounts from `AppOptions::mounts`) for its `jetty-links` thread, which makes the hover's `Desktop` queries
    (the type's `default_app`, its `file_type` for the pill's desktop verdict, and the login shell's editor; `file_type`
    runs for a text file only when no editor, from the login shell or the text app, would open it); an open, its
    re-check of the file and its `Desktop` calls (opening files, addresses and the user guides; adapter
    `jetty_platform::XdgDesktop`) on its `jetty-open` thread, which reads files directly, so an open never waits behind
    a hover's file check and only an open's own file can hold the opens after it. Bound: a text file's desktop verdict
    takes the type's default app from a cache kept for `APPS_TTL` (30 s), so after the default app changes its pill can
    stay refused for up to 30 s; the click asks afresh for the type's app. Bound: the click's re-check runs on
    `jetty-open`'s own cache, so it does not refresh the hover's cached facts, which stand for up to `FACTS_TTL` (2 s);
    for a file that answered late, a hover goes by its last answer while the path cools down (up to `COOL_DOWN_MAX`,
    5 minutes).
  - `OpenWindow` (`crates/jetty-ui/src/app/options.rs`): starts a new client process for a window. Adapter:
    `open_window` (`apps/client/src/window_launch.rs`). It blocks (a stat and a fork/exec), so the window calls it on
    its link worker's `jetty-launch` thread (`Job::Launch`), and its outcome comes back as a reply on the worker's one
    channel. That thread runs only the jobs that start or become a process (launches and an upgrade's relaunch), in
    the order sent, so a launch never waits behind the login-shell query that `jetty-links` runs at start, a file
    check or an open. Jobs on the three threads are not ordered against each other: a relaunch can overtake an open
    or a screenshot save still waiting on `jetty-open`, and its `exec` ends the window before they run. On exit
    (`on_exit`, after the last frame), the window first tells the server it goes (`Detach`), then waits up to
    `LAUNCH_EXIT_WAIT` (2 s) for the launches already handed to the worker, then opens the ones still queued on the
    exiting thread, so they open oldest first: the worker's threads are detached, and the process's exit would end
    them before they ran those launches. No frame follows, so nothing waits on the exit. A quitting window (Quit and
    End Everything), and one whose server is gone or never answered, neither waits nor opens any (`flush_on_exit`):
    the server is ending, or its ids mean nothing to the next one.
  - `SaveScreenshot` (`crates/jetty-ui/src/app/options.rs`): writes the `--screenshot` debug option's PNG. Adapter:
    `screenshot_saver` (`apps/client/src/screenshot.rs`). egui runs its `ScreenshotCallback` on the UI thread (in
    wgpu's buffer-mapping callback, inside a later frame's `Queue::submit`), so the callback only hands the image
    over; the next frame sends it to the link worker's `jetty-open` thread (`Job::SaveScreenshot`), so it never waits
    behind a hover's file check, and the window closes on the reply. The adapter writes a temporary file beside FILE
    and renames it into place, so FILE is never a partial PNG: it is complete if the screenshot's own close ends the
    window, and absent (or an earlier run's file, untouched) if another close ends it first.
- **A test holds the crate side.** `layering` (`crates/jetty-ui/src/layering.rs`, test-only) scans the crate's
  non-test code and fails on any path into `std::fs`, `std::process`, `std::env::var*` or `jetty_config`'s file
  calls (`io`, `load`, `watch`, `write_settings`, `SettingsFile`, …), a renamed or glob import included.
- **The thread is the adapter's contract.** A port the window calls from the UI thread queues and returns; a port
  that blocks is called from a worker thread. The one exception is the exit: `on_exit` runs on the UI thread after
  the last frame, and there `OpenWindow` is called and the worker's launches are awaited, bounded.

## Alternatives considered
- **Config and client state behind the server.** The server would read and write files only the client uses, and
  every settings change and remembered value would cross the wire. Nothing on the server needs them.
- **Keep "never touches the filesystem".** It is false for every client that saves a setting, so sessions either
  break it or route files through the server for no gain.

## Consequences
- Standards §1.1 states this rule.
- A new effect in the window is a new port with its adapter built in `apps/client`; the `layering` test fails on a
  direct call.
- The `layering` test sees only `jetty-ui`'s own code. Which thread an adapter's work runs on is held by the port's
  contract and its callers, not by the scan.
- `SettingsPort`, `OpenWindow` and `SaveScreenshot` live in `jetty-ui`, their consumer; `FileReader` in
  `jetty-preview` and `Desktop` in `jetty-platform`, beside the types they name. Each follows ADR-0056's rule for
  where a port lives.

## Revisions
- 2026-12-13 (#480). Context, replaced: "The work for #214 moved the config file and `xdg-open` behind ports; when
  this ADR was accepted, the window still started a new window's process on the UI thread (#480)." Decision, the
  `OpenWindow` item, replaced: "`OpenWindow` (`crates/jetty-ui/src/app.rs`): starts a new client process for a window.
  Adapter: `open_window` (`apps/client/src/window_launch.rs`). It blocks (a stat and a fork/exec), so the window is to
  call it off the UI thread; today it does not (#480)." Consequences, replaced: "Open breaches, recorded when this was
  accepted: #480 (`open_launch` calls `OpenWindow` on the UI thread; the `--screenshot` saver's PNG write may run on
  it too, not yet measured)." Why: the window now starts a new window's process on its link worker, and the
  screenshot saver's thread was measured.
- 2026-12-13 (#538). Context, replaced: "The work for #214 moved the config file and `xdg-open` behind ports, and #480
  moved the start of a new window's process off the UI thread." Consequences, removed: "Open breach: the
  `--screenshot` debug option's saver (`screenshot_saver`, `apps/client/src/screenshot.rs`) writes its PNG on the UI
  thread. egui's `ScreenshotCallback` runs in wgpu's buffer-mapping callback, which wgpu fires inside a later frame's
  `Queue::submit` on eframe's event-loop thread (#538)." Consequences, replaced: "`SettingsPort`, `OpenWindow`,
  `FileReader` and `Desktop` are defined outside `jetty-core`, where standards §1.1 puts ports: an open §1.1 breach
  (#495)." Decision: the `SaveScreenshot` item added. Why: the screenshot callback now only hands the image over, and
  the link worker writes the PNG through the new `SaveScreenshot` port.
- 2026-12-13 (#539). Decision, the `FileReader` item, replaced: "Called only on the window's link worker thread
  (`crates/jetty-ui/src/app/link_worker.rs`), which also makes every `Desktop` call (opening files, addresses and
  the user guides; adapter `jetty_platform::XdgDesktop`)." Decision, the `OpenWindow` item, replaced: "It blocks (a
  stat and a fork/exec), so the window calls it on its link worker thread (`Job::Launch`), and its outcome comes back
  as a reply. On exit (`on_exit`, after the last frame), the window first tells the server it goes (`Detach`), then
  waits up to `LAUNCH_EXIT_WAIT` for the launches already handed to the worker, then opens the ones still queued on
  the exiting thread, so they open oldest first: the worker is a detached thread that the process's exit would end
  before it ran them. The bound is `jetty_platform::LOGIN_SHELL_TIMEOUT` plus 2 s, as the worker's start-up
  login-shell query runs ahead of every job." Why: launches and relaunches waited behind the worker's start-up
  login-shell query (up to 3 s) and its file checks; they now run on a second worker thread of their own, and the
  exit wait is a plain 2 s again.
- 2026-12-13 (#495). Consequences, replaced: "`SettingsPort`, `OpenWindow`, `SaveScreenshot`, `FileReader` and
  `Desktop` are defined outside `jetty-core`, where standards §1.1 puts ports: an open §1.1 breach (#495)." Why:
  ADR-0056 replaced §1.1's "ports are traits defined in core" with a rule these ports follow.
- 2026-12-15 (#257). Decision, the `FileReader` item, replaced: "Called only on the window's link worker's
  `jetty-links` thread (`crates/jetty-ui/src/app/link_worker.rs`), which also makes every `Desktop` call (opening
  files, addresses and the user guides; adapter `jetty_platform::XdgDesktop`)." Decision, the `OpenWindow` item,
  replaced: "It blocks (a stat and a fork/exec), so the window calls it on its link worker's second thread,
  `jetty-launch` (`Job::Launch`), and its outcome comes back as a reply on the worker's one channel. That thread runs
  only the jobs that start or become a process (launches and an upgrade's relaunch), in the order sent, so a launch
  never waits behind the login-shell query that `jetty-links` runs at start or behind a file check. Jobs on the two
  threads are not ordered against each other: a relaunch can overtake an open or a screenshot save still waiting on
  `jetty-links`, and its `exec` ends the window before they run." Decision, the `SaveScreenshot` item, replaced:
  "the next frame sends it to the link worker (`Job::SaveScreenshot`)". Why: an open waited behind a hover's file
  check stuck on a hung mount; opens now run on a third thread, `jetty-open`, with a cache of their own, and the
  screenshot save runs there too, for the same reason. The `FileReader` item names the hover's `Desktop` queries and
  the limits of the two caches.
- 2026-12-15 (#657). Decision, the `FileReader` item, replaced: "with the hover's `Desktop` queries (the type's
  `default_app`, its `file_type` for the pill's desktop verdict, and the login shell's editor); an open,". Why: the
  window asked for a text file's `file_type` without knowing the text app, so every hover of a file an editor would
  open paid for an `xdg-mime` run. The worker names the text app and the login shell's editor first, so it decides.
- 2026-12-15 (#656). Decision, the `FileReader` item, replaced: "a hover's check on its `jetty-links` thread, with the
  hover's `Desktop` queries (" and "on its `jetty-open` thread, so an open never waits behind a file check."; and its last
  bound: "which stand for up to `FACTS_TTL` (2 s)." Why: a file on a hung mount held `jetty-links`, and with it every
  later hover of the window. Its reads now have a deadline, on threads of their own, and a slow file stays a link while
  the prober refuses its path.
