# Links and Hover Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flag (one, not blocking):** #629's ruling narrows the `$` rule to `${`, on the premise that nothing but
`${VAR}` expands between a template and its exec. That is true of GNU `env` 9.12 and false of uutils `env` (Ubuntu's
since 25.10): releases 0.0.27 to 0.8.0 also expand a bare `$NAME` in `env -S` (`variable_parser.rs`,
`parse_unbraced_variable_name`; gone on its `main`; read in the source, not run). There, `env -S '$SHELL -c' {file}`
would run the clicked path as shell code. So this plan narrows to `${`, and keeps the bare `$` only in a template that
also names `env`. The ruling's false positive, `nvim -c 'cd $HOME' -c e {file}`, still goes.

**Goal:** An editor template can no longer put a file name inside a command string, and a refused one says why (#629).
A file on a hung mount no longer stalls a window's later hovers (#656). A hover runs no `xdg-mime query filetype` whose
answer the window would not use (#657).

**Architecture:**
- jetty-core: the template rules move to `command_line/template.rs` and answer with a typed `TemplateProblem`, which
  jetty-config puts in its error, so the startup notice and the settings dialog both show the reason.
- jetty-platform: the context host's `Prober` and `ProbeGuard` move to `jetty_platform::probe`, beside the `MountTable`
  port they use. They gain a *walking* call, which names each canonical path before it touches it, so a call stuck
  behind a symlink still takes the right mount.
- jetty-preview: `FileReader` gains `canonical`, which resolves symlinks one step at a time and reports each step.
- jetty-ui: `jetty-links` runs each hover's file calls through a prober with a pool of four threads. It waits at most
  the deadline, then goes on. An answer that comes later still shows if the pointer is waiting for it.
- jetty-ui: the worker, not the window, decides whether a text file's desktop verdict is needed.

**Tech Stack:** Rust 1.100, edition 2024. `crossbeam-channel` (already a workspace dependency) becomes a direct
dependency of jetty-platform. No new third-party crate, no protocol change.

**Spec:** the issues and their "Owner ruling (2026-12-15)" comments.
- #629: "Refuse a template in which one word holds `{file}` together with other text that makes it part of a larger
  command string, so `{file}` must stand as its own argument or as `{file}:{line}:{col}`. Also narrow the `$` rule in
  `is_shell` to `${` … The program list (options 2 and 3) is not built."
- #656: "a small bounded pool for hover checks, so one stuck mount holds at most one thread, and the stuck path's mount
  is refused while the check stays stuck, as jetty-context's probe guard does. Share that guard rather than copy it, if
  it fits."
- #657: the hover pays for an `xdg-mime query filetype` run whose verdict is never used when the desktop's text app is
  an editor Jetty knows. The issue suggests a hint from the window, and measuring first.

**Already done (close or trim at landing):** none. All three were checked live at 9d1090dc.

**Binding:** `docs/engineering/standards.md` §1.1, §1.3, §1.4, §2, §3; ADR-0028, 0036, 0038, 0053 (revised here), 0056.

## Facts the tasks rest on

- **Template rule today:** `editor_template_is_valid` and `runs_shell_command` (`jetty-core/src/command_line.rs:72, 177`)
  return `bool`. Callers: `jetty-config/src/schema/links.rs:31` and `jetty-platform/src/editors.rs:286`. Nothing outside
  the file calls `runs_shell_command` except the re-export at `jetty-core/src/lib.rs:45`.
- **Where a reason shows:** `LinksSettings::editor_problem` feeds both the loader (`settings/sections.rs:699`, then the
  window's settings notice) and the settings dialog's field (`Entry::check`, `settings_dialog/field_text.rs:243`).
- **Layering:** jetty-ui cannot depend on jetty-context (standards §1.1). Both depend on jetty-platform, which owns
  `MountTable`. jetty-core may hold no threads.
- **Prober hooks:** jetty-context's tests use the prober's `#[cfg(test)]` hooks (`stall_under`, `settle`, `stuck`,
  `set_timeout`, `advance_clock`, …) from `host/` and `git/` tests. Across crates they need a feature.
- **Order in a facts job:** `WorkerCore::run` (`link_worker/worker_core.rs:109`) names the text app (`app_for`) and the
  login shell's editor *before* `desktop_check`, so the worker already knows what #657 says the window does not.
- **Cost of #657, measured here** (KDE, 5 runs): `xdg-mime query filetype` 11 to 16 ms, per text file per 2 s.
- **`bounded_stdout`** (`jetty-platform/src/open/xdg.rs:217`) calls `child.wait()` after the kill. An `xdg-mime` in
  uninterruptible sleep on a dead mount makes that wait unbounded, so it stalls the hover thread too.

## The template rule, exactly

Let `W = split(template)`. The template is refused for the first of these that holds, in this order:

1. `split` gives `None` → `Unterminated`.
2. `W` is empty or `W[0]` is empty → `NoProgram`.
3. `W[0]` contains `{file}`, `{line}` or `{col}` → `PlaceholderProgram`.
4. The shell rule as today, with the narrowed `$` (below) → `RunsShell { word }`, naming the shell word found; or
   `TooNested` when flattening passes its depth or byte limit.
5. No word of `W[1..]` contains `{file}` → `NoFile`.
6. Some word of `W[1..]` that contains `{file}` is not a **file argument** → `FileInsideWord { word }`.

A **file argument** is a whole word of this form, with nothing before or after it:

```
[ ("-" | "--") name "=" ] [ "file://" ] "{file}" [ ":{line}" [ ":{col}" ] ]      name = [A-Za-z0-9][A-Za-z0-9_-]*
```

| Word | Verdict | Why |
|---|---|---|
| `{file}`, `{file}:{line}`, `{file}:{line}:{col}` | argument | The ruling's forms. `{line}` and `{col}` are always digits. |
| `+{line}` beside `{file}` | argument | Two words. A word with no `{file}` is never looked at by rule 6. |
| `--file={file}`, `--goto={file}:{line}:{col}` | argument | The option's whole value is the file: the same as `--file {file}`. |
| `file://{file}`, `--file-uri=file://{file}` | argument | One address naming the file; nothing in front of it can be a command. |
| `-c{file}`, `+e{file}` | embedded | `vim +e{file}` is the command `:e` with its argument. A letter before the path can be code. |
| `/mnt/host{file}`, `host:{file}`, `x://open?file={file}` | embedded | Fixed prefix: the program, not Jetty, decides where the prefix ends. A script can add it. |
| `{file}.bak`, `{file}#L{line}`, `{file}({line})`, `{file}{file}` | embedded | Any other suffix. Fails closed. |
| `nvim {file}`, `e {file}`, `open("{file}")` | embedded | The issue's cases. |

The narrowed `$` in `is_shell`: a word's file name counts as a possible shell when it contains `${`; or when it contains
`$` and some flattened word's file name is `env` or `uu-env`.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Embedded or not | Only shells refused | The whitelist above. It fails closed and needs no list of metacharacters: every program has its own. | "Refuse whitespace and quotes" lets `vim +e{file}` through, where `\|!cmd` in a name runs a command. |
| `$NAME` | Any word starting with `$` | See the flag. | `${` alone reopens the hole under uutils `env`. The old rule keeps the false positive. |
| `watch nvim {file}`, `ssh host nvim {file}`, `python -c {file}`, `env {file}` | Load | Still load: the ruling builds no program list. `docs/user/settings.md` says so. | – |
| `nvim -c 'setf sh' -c 'norm G' {file}`, `sh -c 'nvim "$1"' _ {file}` | Refused | Still refused (fail closed), but the message names the word and suggests a script. | Letting them load needs each program's option grammar. |
| How the user sees why | One text for every cause | `TemplateProblem`'s `Display`, after `links.editor "…" is refused: `. | – |
| A config that loaded yesterday | Loads | May be refused, with the notice. A refused `editor` costs the `[links]` table, as today. | A warning only would leave the hole open. |
| Where the shared guard lives | jetty-context, private | `jetty_platform::probe`: `Prober`, `ProbeGuard`, `ProbeError`, `PathKind`. Moved, not copied. jetty-context keeps re-exporting `ProbeGuard`, so `apps/server` does not change. | Only the guard: jetty-ui then copies the worker, deadline and mount read. A new crate: nothing a neighbour cannot absorb. |
| What "pool" means | One thread | The prober with a cap of `HOVER_THREADS = 4`: one kept thread, replaced when it is stuck. A new check starts when the last one answered or passed 1 s. | Checks side by side: a pointer crossing four links on a dead mount inside the first second would take all four threads, against the ruling. The cost of mine: the first stall on a mount delays other hovers once, by at most 2 s (the check, then the mount table read). |
| Pool size | – | 4: room for two or three dead mounts and a stuck mount table read. | 16, the server's cap: too many stuck threads in every window. |
| Which mount a hover is stuck on | – | The walk names it: the last canonical path announced before the call hung. | The path as printed: `~/nfs -> /mnt/nfs` would refuse all of `/home`. Canonicalizing first: that call hangs too, on an unnamed mount. |
| A late answer | Shown if still wanted | Same. It is cached and shown if its file is still the newest one asked about; else only cached. Going back to a file whose check is still running joins that check. | Dropping it: a file on a disk that is spinning up never becomes a link. |
| A refused hover | – | Answered at once with no facts, so no underline. Not cached. | No answer: the window would wait on nothing. |
| Every thread stuck | All hovers wait | Every file hover is refused at once, with one `warn`, until a call returns. URLs, opens and launches go on. | – |
| Cool-down after a late return | – | The guard's own rule: that path is refused for 5 s, doubling to 300 s; an answer in time ends it. | A second rule in the same guard. |
| A file check that panics | Stops `jetty-links` | The prober catches it: logged, answered with no facts, and the thread goes on. It touched no worker state. | Re-raising it turns all file links off for one bad file. |
| #657: who decides | Window, without the app | The worker, which has just named the app and the login shell's editor. Right on the first hover, and never stale. | The issue's hint: the first hover still asks, and a changed default app makes one wrong guess. |
| Opens (`jetty-open`) | Direct file calls | Unchanged. The ruling is about hovers. | – |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh links-hover`, then `cd ~/Solutions/jetty-links-hover` or use
  absolute paths. Never the EnterWorktree tool (it stops for a permission prompt). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). A full gate can
  take an hour here: between a task's commits, the touched crates' tests, clippy, fmt and doc are enough. The full gate
  runs at each task's end and in `land.sh`.
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate, staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests (documented invariants excepted). No sleeps as synchronisation in tests: gates and
  channel receives with a timeout. Nothing blocks the render loop: the window only sends jobs and drains replies.
- A file near 400 lines is split by responsibility before this plan adds to it (Tasks 1 and 5 name the splits).
- **In flight beside this:** a server-lane session (handover-exit, saved-state, crash-notice or context-cwd). Only
  context-cwd (#651) shares code: jetty-context and the guard. If it has landed, Task 3 moves its version of the files.
  If it is running, land Task 3's move early and tell it. ADR edits are additive. Rebase before landing.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it at the end as "## Ledger of rulings".

## Review Focus

1. **A working config is refused after an update.** The user must see which word and why, at startup and in the dialog.
   Pinned by `a_refused_template_says_why` (jetty-config).
2. **A dead mount reached through a symlink in the home folder.** Other files in `~` must stay links. Pinned by
   `a_walk_stuck_behind_a_symlink_takes_the_links_target_mount`.
3. **A slow disk, not a dead one** (a USB disk spinning up, sshfs far away). The underline comes late, not never. Pinned
   by `a_late_answer_shows_when_the_pointer_still_waits`.
4. **A walk that gets moving again after its deadline** and crosses onto another mount. Its stuck entry must follow it,
   or a healthy mount stays refused. Pinned by `an_abandoned_walk_that_moves_on_takes_its_new_mount`.
5. **Links under `/proc`.** `/proc/<pid>/root` reads as `/` but leads elsewhere. The walk must not follow it by its text.
   Pinned by `a_link_under_proc_is_not_read`.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts.
- [ ] `git log --oneline 9d1090dc..main -- crates/jetty-context crates/jetty-platform crates/jetty-preview
      crates/jetty-core/src/command_line.rs crates/jetty-config/src/schema/links.rs crates/jetty-ui/src/app/link_worker*
      crates/jetty-ui/src/app/links* docs/adr docs/user`. Adjust tasks with a ruling for each relevant change.
- [ ] Re-locate what this plan cites: `grep -rn 'runs_shell_command\|editor_template_is_valid' crates apps`,
      `grep -rn 'crate::probe' crates/jetty-context/src`, `grep -rn 'LinkWorker::spawn(\|impl FileReader' crates`,
      `grep -n 'fn bounded_stdout' -A 65 crates/jetty-platform/src/open/xdg.rs`.
- [ ] Re-check the flag: `env -S '$SHELL -c "echo hi"'` on this machine (GNU 9.12 refuses it), and uutils' newest
      release: `curl -sfL https://raw.githubusercontent.com/uutils/coreutils/<tag>/src/uu/env/src/variable_parser.rs |
      grep -c parse_unbraced`. Even if fixed there, installed versions keep the rule needed.

## Task 1: A template holds `{file}` only as an argument, and says why not (#629)

**Files:**
- Create: `crates/jetty-core/src/command_line/template.rs`, `crates/jetty-core/src/command_line/template/tests.rs`
- Modify: `crates/jetty-core/src/command_line.rs`, `crates/jetty-core/src/lib.rs`,
  `crates/jetty-config/src/schema/links.rs`, `crates/jetty-platform/src/editors.rs` (docs),
  `crates/jetty-platform/src/editors/tests/template.rs`, `docs/user/settings.md`, `docs/adr/0036-*.md`

**Interfaces (produces):**
- `pub fn check_editor_template(s: &str) -> Result<(), TemplateProblem>`; `editor_template_is_valid` stays, as its `is_ok`.
- `pub enum TemplateProblem { Unterminated, NoProgram, PlaceholderProgram, RunsShell { word: String }, TooNested, NoFile,
  FileInsideWord { word: String } }` (`thiserror`, `Debug, Clone, PartialEq, Eq`). `runs_shell_command` is no longer
  public. Its texts:

  | Variant | Text |
  |---|---|
  | `Unterminated` | `it has an unclosed quote, or a backslash at the end` |
  | `NoProgram` | `it names no program` |
  | `PlaceholderProgram` | `its program, the first word, can't hold {file}, {line} or {col}` |
  | `RunsShell` | `"<word>" followed by an option with a "c" looks like a shell running a command string, which would read the file's name as code; put the command in a script and give the script {file}` |
  | `TooNested` | `its quoting is nested too deeply to check` |
  | `NoFile` | `it has no {file}` |
  | `FileInsideWord` | `{file} must be an argument of its own ({file}, {file}:{line}:{col} or --option={file}), not part of "<word>", which a program could read as code` |

- [ ] **Step 1: Pure move** of everything in `command_line.rs` after `split`, with its three template tests. The other
      tests stay. Commit `refactor(jetty-core): the editor template rules have their own file`.
- [ ] **Step 2: Failing tests** in `template/tests.rs`. The existing tables stay and must still pass, but for the changes
      below.
  - `a_file_inside_a_larger_word_is_refused`: each gives `FileInsideWord` naming the word. `python -c 'open("{file}")'`,
    `perl -e 'do "{file}"'`, `node -e 'require("{file}")'`, `ruby -e 'load "{file}"'`, `nu -e 'open {file}'`,
    `su -c 'nvim {file}' me`, `script -qc 'nvim {file}' /dev/null`, `tmux new-window 'nvim {file}'`,
    `nvim -c 'e {file}'`, `emacs --eval '(find-file "{file}")'`, `emacs '--eval=(find-file "{file}")'`,
    `env -S 'nvim {file}'`, `env -S 'nvim\_{file}'`, `vim +e{file}`, `vim -ce{file}`, `x /mnt/h{file}`, `x {file}.bak`,
    `x '{file}({line})'`, `x {file}{file}`, `x {file}:{col}`, `x ' {file}'`, `x --={file}`, `x '--a b={file}'`,
    `x 'sh://{file}'`, and `x {file} 'e {file}'` (a good word does not excuse a bad one).
  - `a_file_argument_loads`: `x {file}:{line}`, `x --file={file}`, `x -f={file}`, `x --goto={file}:{line}:{col}`,
    `x file://{file}`, `x --file-uri=file://{file}`, `vim '+call cursor({line},{col})' {file}`, `vim {file} {file}`,
    `watch nvim {file}`, `ssh host nvim {file}`, `tmux new-window nvim +{line} {file}`, and every `form` in the shipped
    editor table (that loop goes in `editors/tests/template.rs`, next to `every_table_form_names_the_file`, as
    `every_table_form_is_a_valid_template`: the program and its form joined by spaces).
  - `a_bare_dollar_counts_only_beside_env`: loads: `nvim -c 'cd $HOME' -c e {file}`. Refused as `RunsShell`:
    `env -S '${SHELL} -c' {file}`, `env -S '$SHELL -c' {file}`, `/usr/bin/env -S '$SHELL -c' {file}`,
    `env -S 'A=1 ba$X -c' {file}`, `sudo env -S '$SHELL -c' {file}`, `nvim -c 'cd ${HOME}' -c e {file}`. These hold
    `{file}` as a word of its own, so only the shell rule can refuse them.
  - `the_first_problem_is_the_one_named`: one template per variant, and the order: `sh -c 'nvim {file}'` is `RunsShell`,
    not `FileInsideWord`; `nvim -c 'setf sh' -c 'norm G' {file}` is `RunsShell { word: "sh" }`.
- [ ] **Step 3: Implement.** `is_shell` takes whether the flattened words name `env`. Named breaks to show red: rule 6
      as "contains whitespace" (`vim +e{file}` loads); `$` narrowed to `${` alone (`env -S '$SHELL -c' {file}` loads).
- [ ] **Step 4: The reason reaches the user.** `editor_problem` becomes
      `links.editor <value:?> is refused: <problem>`. Test `a_refused_template_says_why` in `schema/links.rs` with its
      `loaded` helper: for `nvim -c 'e {file}'` the error holds `links.editor`, the word `e {file}` and
      `an argument of its own`; and the same text comes from `entry("links.editor").check(…)`. Check that the settings
      dialog wraps the longest message: extend the dialog test that shows a field's problem
      (`grep -rn 'problem' crates/jetty-ui/src/app/settings_dialog/tests*`), or record NOT MEASURED in the ledger.
- [ ] **Step 5: Docs.** `docs/user/settings.md` §`[links]`: the file-argument forms, the refused ones with a script as
      the way out, the shell rule, and the limit: "Jetty can't tell when a program runs or evaluates an argument of its
      own (`watch`, `ssh`, `python -c {file}`), so don't give it `{file}`." Load every template the section shows as
      working in `a_file_argument_loads`. `plan_open`'s doc and ADR-0036's template sentences, with a `## Revisions`
      entry quoting the replaced text (`docs/rules/process/docs-and-rules.md`) that records the uutils finding.
- [ ] Gate. Commits: `fix(jetty-core): an editor template may hold {file} only as an argument of its own`,
      `fix(jetty-config): a refused links.editor says why` (`Refs #629`).

## Task 2: The worker checks for the desktop only when the desktop would get the file (#657)

**Files:** Modify `crates/jetty-ui/src/app/link_worker/worker_core.rs`, `link_worker/jobs.rs` (docs),
`app/links.rs` (docs), `link_worker/tests/desktop_check.rs`, and any `links_tests` the change breaks; `docs/adr/0053-*.md`.

**Requirement:** for a text file with `desktop_check` set, `WorkerCore` runs the check only when
`plan_open(EditorSetting::Auto, &EditorEnv { visual, editor, desktop_text_app }, path, None, None)` is `Desktop`, with
the login shell's editor and the app it has just named. Otherwise the verdict is `NotAsked`. `desktop_check` now means
"the window's own setting and variables name no editor". The window's `wants_desktop_check` is unchanged in code. Media
files are unchanged. A verdict already cached is not used when the plan is an editor.

- [ ] **Failing tests** in `tests/desktop_check.rs`, with its `checking`, `verdict`, `typed`, `default_app`,
      `file_type_calls` helpers:
  - `a_known_text_app_needs_no_desktop_check`: default app `kate()`: `NotAsked`, 0 `FileType` calls, on the *first*
    hover.
  - `a_login_shell_editor_needs_no_desktop_check`: a core that asks the login shell, which answers `EDITOR=vim`, with an
    unknown text app: 0 calls. With a blank `VISUAL` and no `EDITOR`: 1 call.
  - `a_text_app_changed_to_an_unknown_one_is_checked`: Kate, then after `APPS_TTL` an unknown app: the check runs.
- [ ] The existing tests there that use `kate()` as the text app and expect a verdict now need an app the table does not
      know. Change the app, not the assertions. `grep -rn 'kate' crates/jetty-ui/src/app` finds the rest.
- [ ] Implement. Break to show red: pass `desktop_text_app: None`. Re-time `xdg-mime query filetype` five times with
      bash's `time` and put the saving in the commit body. ADR-0053's `FileReader` item gains one clause, with a revision.
- [ ] Gate. Commit `perf(jetty-ui): a text hover asks xdg-mime for a type only when the desktop would open the file`
      (`Refs #657`).

## Task 3: The prober and its guard move to jetty-platform (#656)

**Files:**
- Move: `crates/jetty-context/src/probe.rs`, `probe/guard.rs`, `probe/tests.rs`, `probe/guard/tests.rs`,
  `probe/guard/mount_tests.rs`, `probe/test_support.rs` → the same names under `crates/jetty-platform/src/` (`git mv`)
- Modify: `crates/jetty-platform/Cargo.toml` (`crossbeam-channel`; feature `testing`), `src/lib.rs`
  (`pub mod probe;`, the crate doc); `crates/jetty-context/Cargo.toml` (dev-dependency on jetty-platform with `testing`),
  `src/lib.rs` (`pub use jetty_platform::probe::ProbeGuard;`), and every `use crate::probe` in `git.rs`, `git/`,
  `host.rs`, `host/`; `docs/adr/0028-*.md`, `docs/adr/0038-*.md`

**Requirement:** a move with no behaviour change. What the context host uses becomes `pub` with rustdoc. The hooks and
`test_support` sit behind `#[cfg(any(test, feature = "testing"))]`. They are then linted as library code, so `expect`
there needs the `#[allow(clippy::expect_used)]` that `jetty-dbus/src/testing.rs` uses. Two texts stop naming the context
host: the thread name becomes a prober setting (`Prober::named(self, &'static str)`, at most 15 bytes; the context host
passes `jetty-ctx-probe`), and the full guard's `warn` reads "filesystem calls are stuck; more are refused until one
returns".

- [ ] Record `cargo test -p jetty-context` and `cargo test -p jetty-platform` counts. Move. The sum must be the same,
      and each moved test must still run: `cargo test -p jetty-platform --lib probe` against
      `grep -rc '#\[test\]' crates/jetty-platform/src/probe*`.
- [ ] `cargo tree -p jetty-keeper -e normal | grep crossbeam` (already there), and the gate's Windows and macOS clippy
      lines, which build jetty-platform.
- [ ] ADR-0028 (where the guard lives, and that the windows' hovers use it too) and ADR-0038 (the module, and why it is
      portable), each with a revision entry. Gate. Commit
      `refactor(jetty-platform): the filesystem prober and its guard move here from jetty-context` (`Refs #656`).

**For #651:** `run_canonical`, `PathKind` and the guard's rules are unchanged, so context-cwd can probe
`/proc/<pid>/cwd`'s canonical folder with `run_canonical` as they stand.

## Task 4: A walking call, a cap per guard, and `FileReader::canonical` (#656)

**Files:** Modify `crates/jetty-platform/src/probe.rs`, `probe/guard.rs`; create `probe/walk_tests.rs`. Modify
`crates/jetty-preview/src/lib.rs`, `src/local.rs`; create `crates/jetty-preview/src/local/canonical.rs` with its tests.

**Interfaces (produces):**
- `ProbeGuard::with_max_stuck(self, max: usize) -> Self`: the default stays `MAX_STUCK_PROBES` (16). Set at build, before
  the guard is cloned.
- `pub struct Walk`, and `impl Walk { pub fn step(&self, canonical: &str) -> Result<(), ProbeError> }`.
- `Prober::run_walk<T: Send + 'static>(&mut self, path: &str, f: impl FnOnce(&Walk) -> Result<T, ProbeError> + Send +
  'static) -> Result<T, ProbeError>`.
- `FileReader::canonical(&self, path: &Path, step: &mut dyn FnMut(&Path) -> bool) -> Result<Option<PathBuf>,
  PreviewError>`: `None` when the path is not there or `step` said stop. The default body announces `path` and returns
  it, for a reader with no symlinks (the fakes, the bench).

**The walking call's contract** (its tests cannot all pin the races, so follow it exactly):
- `run_walk` is admitted on `path` as `run` is.
- `step` is called *before* the path is touched. Under the guard's lock it (a) refuses, with the same errors as `admit`
  but no cap, when *another* stuck call holds that path or its mount, or the path is cooling; (b) else records it as
  where this call stands.
- On a timeout the guard's entry takes the recorded step as a canonical path and the mount table is read, as for
  `run_canonical`. With no step recorded it takes `path`, as `AsGiven`. Taking the step and marking the call abandoned
  happen under one lock, so no step falls between them.
- A `step` by a call already abandoned moves its entry: the new path, and its mount from the last table. A call never
  refuses itself.
- An answer in time ends the cool-down of `path` and of the last step.

**`LocalFiles::canonical`:** one component at a time from `/`. Announce the canonical prefix plus the component, then
`lstat`. A symlink's target is resolved in its place (absolute: from `/`). `.` is skipped and `..` pops the *resolved*
prefix. More than 40 links is an error. A link under `/proc` is not read: the rest of the path is appended as written
and announced once.

- [ ] **Failing tests**, `probe/walk_tests.rs`, with `test_support`'s `guard_over`, `TIMEOUT`, `WAIT`, `settle_to`. A
      stall is a gate the closure waits on after a `step`:
  - `a_walk_stuck_behind_a_symlink_takes_the_links_target_mount`: mounts `/`, `/home`, `/mnt/nfs`; path
    `/home/u/nfs/a`; steps `/home`, `/home/u`, `/home/u/nfs`, `/mnt/nfs`, stuck. Then `/home/u/b` runs, `/mnt/nfs/z` is
    `MountBlocked("/mnt/nfs")`, and a second walk through `/home/u/nfs` is refused *at its step* onto `/mnt/nfs`.
  - `two_walks_on_one_dead_mount_hold_one_thread`: `stuck() == 1` after ten distinct paths through the symlink.
  - `an_abandoned_walk_that_moves_on_takes_its_new_mount`: stuck on `/mnt/a`, released, steps onto `/mnt/b` and sticks
    there: `/mnt/a/x` runs, `/mnt/b/x` is refused.
  - `a_walk_with_no_step_refuses_only_its_path`, `a_walk_stepping_on_its_own_stuck_path_is_not_refused`.
  - `a_guard_capped_at_two_refuses_the_third` (mounts distinct; the table read takes a thread only while it is stuck).
- [ ] **Failing tests**, `local/canonical.rs`, on a `tempfile` folder (canonicalize its root first):
      `each_step_is_announced_before_it_is_touched` (a `step` that says stop at a component that does not exist gives
      `None`, not an error), `a_symlink_is_resolved_in_its_place`, `dot_dot_leaves_the_links_target` (`link/../x` is the
      target's sibling, not the link's), `a_loop_is_an_error`, `a_missing_component_is_none`,
      `a_component_under_a_file_is_none`, `a_link_under_proc_is_not_read` (`/proc/self/root/etc`: the last announced path
      still starts with `/proc/`), and `it_agrees_with_std_canonicalize` over every shape above but `/proc`.
- [ ] Implement. Breaks to show red: record the step after the touch; leave the entry's mount as first read.
- [ ] Gate. Commits `feat(jetty-platform): a probe can name each path it touches, so a stuck one takes its real mount`
      and `feat(jetty-preview): a file reader resolves symlinks one announced step at a time` (`Refs #656`).

## Task 5: Hover checks run through the pool (#656)

**Files:**
- Create: `crates/jetty-ui/src/app/link_worker/facts_cache.rs`, `link_worker/checks.rs`, `link_worker/tests/hung.rs`
- Modify: `link_worker.rs`, `link_worker/worker_core.rs`, `link_worker/test_exec.rs`, `link_worker/tests/threads.rs`,
  `link_worker/tests/panics.rs`, the `LinkWorker::spawn` callers Task 0 listed, `app/options.rs`, `app/new.rs`,
  `app/headless.rs`, `crates/jetty-ui/benches/frame.rs`, `apps/client/src/main.rs`,
  `crates/jetty-platform/src/open/xdg.rs`, `docs/adr/0036-*.md`, `docs/adr/0053-*.md`, `docs/user/links.md`

**Interfaces:**
- `AppOptions::mounts` and `HeadlessPorts::mounts`: `Arc<dyn MountTable>`. `apps/client` gives
  `jetty_platform::mount_table()`; the bench and tests give `NoMountTable`.
- `LinkWorker::spawn(files, desktop, mounts, ask_login_shell, wake)`. It builds the one guard of the process:
  `ProbeGuard::new(mounts).with_max_stuck(HOVER_THREADS)`. A `#[cfg(test)]` constructor takes a ready `HoverChecks`, so a
  test can set the deadline.
- `checks.rs`: `pub(super) const HOVER_THREADS: usize = 4`; `pub(super) struct HoverChecks` (the prober, named
  `jetty-link-chk`, at `PROBE_TIMEOUT`; the files; the late channel); `fn check(&mut self, path: &str) -> Checked`;
  `fn head(&mut self, canonical: &Path) -> Result<Option<FileHead>, …>`; `enum Checked { Now(Option<Found>),
  Refused, Late(u64) }`; `struct Found { facts: FileFacts, canonical: PathBuf }`.
- `WorkerCore::answer(&mut self, job: Job, now: Instant) -> Option<Reply>`, which `run_caught` calls. `run` stays for the
  tests, as `answer` that must answer.

**Behaviour:**
- A check is one walking call: `canonical` with each step announced, then `facts` on the canonical path. A core without
  checks (`jetty-open`, `jetty-launch`, the inline test workers) calls the reader directly, as today.
- Each check has a number, and its closure always sends `(number, path, found)` on the late channel. The core uses a
  late message only if that number is in its overdue list, so an answer landing exactly at the deadline is neither lost
  nor used twice.
- `Late`: no reply; the job becomes the *wanted* one. The next `Facts` job replaces it. A job for a path with an overdue
  check becomes the wanted one for that check, and asks nothing new.
- `work` selects over the jobs and the late channel (`never()` for a core without checks). A late answer is cached at its
  arrival time. If its path is the wanted one's, the rest of the job runs (app, editor, desktop verdict) and the reply
  goes out with the wake.
- The hover's `head` read for the desktop verdict goes through the prober on the cached canonical path. No answer in time
  is `NotAsked`, as an unreadable head is today.

- [ ] **Step 1: Pure move** of `CachedFile`, `FACTS_TTL`, `FACTS_CAP`, `FACTS_PRUNE_AT` and the cache half of `facts_of`
      into `FactsCache` (`get`, `insert`, `remove`, `desktop`, `set_desktop`). `worker_core.rs` is at 385 lines. Commit
      `refactor(jetty-ui): the link worker's facts cache has its own file`.
- [ ] **Step 2: Failing tests** in `tests/hung.rs`. The reader: `GatedFiles` (`tests/open_lane.rs`) generalised to a gate
      per path and a symlink table for `canonical`. The mounts: a fixed table per test
      (`/`, `/home`, `/hung`; one mount per stuck path in the every-thread test). Deadline 250 ms.
  - `a_hover_after_a_stuck_one_is_answered`: `/hung/x` stuck, then `/a.txt` is answered while the gate is still shut.
  - `a_second_file_on_the_stuck_mount_is_refused_at_once`: the reply has no facts, and the reader was never called for
    it. The same through a symlink from `/home`.
  - `a_late_answer_shows_when_the_pointer_still_waits`: nothing answered by the deadline; open the gate; one reply, with
    the facts and the wake.
  - `a_late_answer_for_an_older_hover_is_only_cached`: `/hung/x`, then `/a.txt`, then the gate opens: no second reply. A
    new job for `/hung/x` is then answered with no reader call.
  - `going_back_to_a_stuck_file_waits_for_its_check`: `/hung/x`, `/a.txt`, `/hung/x`, gate: one reply for the newest
    request id, one reader call.
  - `with_every_thread_stuck_file_hovers_are_refused_and_opens_run`: `HOVER_THREADS` paths stuck on distinct mounts; the
    next hover has no facts; `open_url_job` still opens.
  - `a_file_check_that_panics_is_answered_and_the_lane_runs_on`. In `tests/threads.rs`, the links lane's stop then needs
    another cause: a desktop whose `default_app` panics. `panics.rs`'s inline case stays: that core has no checks.
- [ ] **Step 3: Implement.** Breaks to show red: answer a late check whatever is wanted; treat a refusal as `Late`.
      `an_open_is_not_held_behind_a_stuck_file_check` must pass unchanged but for the new argument.
- [ ] **Step 4: The killed `xdg-mime` is reaped off the thread.** In `bounded_stdout`, after the kill, `wait` moves to a
      short-lived thread (`jetty-reap`) through a small helper, so the caller returns at once. Test the helper with a
      wait that blocks on a channel: it returns while the channel is empty. The existing timeout tests in
      `open/xdg/tests.rs` still pass, and the killed child still leaves no zombie. Commit
      `fix(jetty-platform): a killed helper that cannot die no longer holds its caller`.
- [ ] **Step 5: Docs.** The module doc of `link_worker.rs` (the pool, what is refused, what late means). ADR-0036's worker
      bullet and ADR-0053's `FileReader` item, with revisions quoting the replaced text. `docs/user/links.md`: "A file on
      a disk or network mount that takes over a second becomes a link when it answers, if you still point at it.
      Meanwhile other files on that mount are not links; everything else is."
- [ ] **Step 6: A real check, sandboxed** (private `XDG_*` dirs, never the owner's socket). Suspend a FUSE or sshfs mount
      (`kill -STOP` its process), hover a file on it, then a local file: the local one underlines. `ls
      /proc/<client pid>/task | wc -l` grows by one, not by one per hover. Resume it. If no FUSE tool is installed, write
      NOT MEASURED in the ledger and offer it to the owner as a hand check.
- [ ] Gate. Commit `fix(jetty-ui): a file hover on a hung mount no longer stalls the window's later hovers`
      (`Refs #656`).

## Task 6: Close the plan

- [ ] **Follow-ups.** Before landing, do those the work turned up that are closely related (these issues, the files
      changed here, what the reviews found in them), need no owner decision and take half a day or less. Defer only what
      needs an owner ruling, a hand check, an upstream post or a new design, what another wave-3 session covers, or what
      is larger. File each deferred item as an issue and recommend it. Known candidate, larger: `jetty-open`'s re-check
      on a hung mount still holds the opens behind it. #651 belongs to context-cwd, #263 to ssh-paths: leave them.
- [ ] **Rebase** onto `main`. `git log --oneline <old-base>..main -- crates/jetty-context crates/jetty-platform
      crates/jetty-preview crates/jetty-core crates/jetty-config crates/jetty-ui/src/app docs/adr docs/user`: re-read
      anything that touched these files. Rebuild.
- [ ] **Gate:** `scripts/check.sh`, with counts.
- [ ] Write "## Ledger of rulings" into this file and commit it (`docs(plans): the links-hover plan's ledger`).
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:**
  - `gh issue close 629 --comment "Landed in <sha>: {file} must be an argument of its own; a refused template says why. …"`,
    stating the bare-`$` rule beside `env` and the uutils reason.
  - `gh issue close 656 --comment "Landed in <sha>: hover checks run on a pool of 4; a stuck mount holds one thread and is refused meanwhile."`
  - `gh issue close 657 --comment "Landed in <sha>: the worker skips the type query when an editor opens the file."`
  - Comment on #651: the guard is now `jetty_platform::probe`, unchanged in its rules.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`: check each decision has its home (the module docs,
      ADR-0028, 0036, 0038 and 0053, the user docs), `git grep -n 2026-12-15-links-hover`, delete the file, name the sha
      of its last version in the commit, and land that.
- [ ] **Clean up:** remove the worktree and the `plan/links-hover` branch. Report the ledger, the counts and the issues
      filed.

## Ledger of rulings

Every deviation from the plan or decision it left open, in order, each with what it costs if wrong.

1. **A hover check that panics or is refused after its deadline still reports on the late channel**, or its file would
   never be asked about again. Cost: one guard in the closure.
2. **`canonical` gives `None` for a regular file followed by `/`, `/.`, `/..` or a name**, as the kernel does. Cost:
   small.
3. **The docs say uutils `env` expands a bare `$NAME` through 0.9.0**, not 0.8.0: the function is in the 0.9.0 source and
   gone in 0.10.0 (read, not run). Cost: one sentence.
4. **A `${…}` also counts as a shell when its default value ends the path (`${X:/bin/sh}`)**; the whole `${…}` is read
   before the word is split. `${HOME}/bin/nvim` still loads. Cost: one condition.
5. **The worker and the window can't disagree about the desktop check** (a review asked): the login shell is asked only
   when the window has neither variable, and a loaded template never plans the desktop. Cost: the pill warns only at the
   click.
6. **Task 3 was not landed early**: context-cwd waited for this session. Cost: a rebase of six moved files.
7. **A walk stuck on the mount point itself refuses paths under it by the path rule (`Blocked`)**, not `MountBlocked`.
   Cost: none, both refuse.
8. **`canonical` also announces its result when that was not the last path announced** (`link/..`). Cost: one call.
9. **A stuck walk takes a mount only from a table read after its own timeout**, against "its mount from the last table":
   an older table could refuse a healthy `/` (reproduced). Cost: one deadline and one thread per path, within the cap.
10. **The mount table read stays under the cap**, so the call that fills the guard learns no mount. Cost: one more stuck
    thread on that mount after another returns.
11. **A hover refused because its path is cooling is answered from the file's last facts**, kept up to five minutes after
    a late answer. Without it a file on a mount slower than 1 s stopped being a link. Cost: a deleted file there looks
    like a link until clicked.
12. **A late text file gets no desktop verdict**; the click checks. Cost: its pill doesn't warn.
13. **While a path cools, a kept "won't open" is answered as not asked**, so the click decides. Cost: as 12.
14. **The shell rule also splits words that hold quotes or backslashes, reads `\c` as a separator and counts `+c`**: real
    GNU `env`, bash and zsh ran those. Cost: an odd template is refused, with the word named.
15. **`nvim -c 'set nu' +copen {file}` is refused** (`nu` is a shell): the kept false positive, documented with
    `set number` as the way out. Cost: that template.
16. **A shell option that comes from an expansion is not seen** (`env -S 'bash ${O}' {file}` with `O=-c`): documented, and
    filed for an owner ruling, since closing it refuses `env -S '${EDITOR} ${ARGS}' {file}`. Cost: that hole, in the
    user's own configuration.

**Measured.** Baseline gate at 50792b2f: Passed: 6875, Failed: 0, Ignored: 41. Gate at 66a9fd5b: Passed: 7026, Failed: 0,
Ignored: 41. Real check on a private X server, with a FUSE mount frozen by SIGSTOP: local files underline while it is
stuck, other files on it don't, the client holds one more thread (79 to 80, the same after 12 more hovers), and the
pointed-at file underlines within 0.7 s of the resume.

**NOT MEASURED.** uutils `env` (not installed); how the longest refusal text draws in the settings dialog; jetty-ui and
the client on Windows and macOS.
