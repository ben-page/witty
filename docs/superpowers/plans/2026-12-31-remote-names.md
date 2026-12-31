# Names for ssh and database terminals — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A tab says which ssh host or database it is on, the Overview groups by it, and an idle remote or database
prompt shows no status.

**Architecture:** Pure providers in `witty-core` turn the front program's name and arguments into a `ProgramFact`: a
`Place` to show and whether it is an interactive prompt. The router reads the front program on its half-second poll,
keeps the place on the terminal, and tells the status engine about the prompt. Windows get the place in `TerminalView`.

**Tech Stack:** Rust (pinned toolchain), `/proc` on Linux. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-31-remote-names-design.md` (#806).

**Start after** agent messaging (#136, branch `plan/agent-messaging`) has landed: it changes the Overview, the protocol
and the same user guides. Also start after the tab tooltip work (branch `plan/tab-tooltips`) and the failed-command
marks (#115, branch `plan/failed-commands`), if they are still open: the first changes the tooltip, the second the
protocol.

## Global Constraints

- The host comes first, always: `build-box · htop`. The separator is ` · ` (U+00B7 with a space on each side).
- The host is the one typed. The user name and port are left out. A name the user gave the tab is shown as it is.
- Databases: `staging · psql`, or `staging@db-1 · psql` when the command names a host. The heading is `staging (psql)`.
- A password in a connection URL or an option is never kept, shown or logged.
- Working at a prompt: after `long_running_secs` (10) of output with no pause over 2 seconds. It ends when the user
  types, or as Gone quiet after `quiet_after_secs` (30) of silence.
- Leaving a prompt gives no Done or Failed, except ssh exit code 255 after 10 seconds or more, which gives Failed.
- One-shot commands, tunnels and input that isn't the terminal keep today's rule.
- Nothing is installed on the remote host. The place is never saved. No new setting.
- `witty-core` stays pure. The router reads at most one process per look and never scans `/proc`.
- Tests never open a network connection or run a real `ssh`.

## Calls made in this plan

The owner can overrule any of these.

- **A tab's tooltip** shows `Connected to` with the place, instead of the local directory, repository and branch.
- **When a database command names only a host,** the name is the host: `db-1 · psql`.
- **`sqlite3`** shows the file's name without its folder. A database in memory has no name.
- **When ssh ends, a title the remote side set is dropped,** so the tab shows the local folder until the shell sets its
  own title. Today the remote title can stay.
- **Moving a terminal to its repo's workspace** stays on offer in the Overview, because workspaces go by local folder.

## Review Focus

- `mysql -psecret`, `psql "host=db-1 password=secret"` and `psql postgres://u:secret@db-1/staging`: the password must
  not appear in a title, a heading or a log line. (Task 5; the log in Task 1)
- A build prints steadily for a minute and then one last line: Working must still end as Gone quiet. (Task 2)
- An ssh profile whose login shell takes several seconds to start: the tab must still get its name. (Task 3)
- `ssh me@build-box.example.com` where the remote title says `me@build-box: ~`: the host is shown once. (Task 1)
- Ctrl+Z out of ssh, then `fg`: the name goes and comes back. (Task 3)

## File map

| File | Holds |
|---|---|
| `crates/witty-core/src/program.rs` | `ForegroundCommand`, `ProgramProvider`, `ProgramFact`, `Place` and the naming rule |
| `crates/witty-core/src/program/ssh.rs` | `SshProvider`: `ssh` and `mosh-client` |
| `crates/witty-core/src/program/database.rs` | `DatabaseProvider`: the six database programs |
| `crates/witty-core/src/status.rs` | The prompt rule |
| `crates/witty-server/src/router/program.rs` | When to look at the front program, and what follows |
| `crates/witty-ui/src/overview/model/workspace.rs` | Grouping by place or worktree |

## Landing

Land after Task 4 (ssh) and after Task 6 (databases), with the full gate each time.

---

### Task 1: Recognise ssh and name it

**Files:**
- Create: `crates/witty-core/src/program.rs`, `crates/witty-core/src/program/ssh.rs`
- Modify: `crates/witty-core/src/lib.rs` (module and exports)
- Test: unit tests in both new files

**Interfaces:**
- Produces:

```rust
/// The front program. Its `Debug` prints the name and the argument count, never an argument.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ForegroundCommand { pub name: String, pub argv: Vec<String>, pub stdin_is_terminal: bool }
impl ForegroundCommand {
    /// The arguments after the first one whose file name is `program`, so an interpreter's are skipped.
    pub fn args_of(&self, program: &str) -> &[String];
}

pub trait ProgramProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn recognise(&self, command: &ForegroundCommand) -> Option<ProgramFact>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramFact { pub place: Option<Place>, pub prompt: Option<Prompt> }

/// An interactive prompt. `failure_exit` is the one exit code that still means Failed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prompt { pub failure_exit: Option<i32> }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Ssh { host: String },
    Database { program: String, host: Option<String>, database: Option<String> },
}
impl Place {
    pub fn command(&self) -> &str;                        // "ssh" (also for mosh), or the database program
    pub fn label(&self) -> String;                        // "build-box", "staging", "staging@db-1", "db-1"
    pub fn heading(&self) -> String;                      // "build-box", "staging (psql)"
    pub fn title(&self, theirs: Option<&str>) -> String;  // the label, then the program's own title
}

pub struct SshProvider;   // id "ssh"
```

- [ ] **Step 1: Failing argument tests** in `ssh.rs`, as one table of command line, host and prompt. `P` is
  `Some(Prompt { failure_exit: Some(255) })`:

| Command line | Host | Prompt |
|---|---|---|
| `ssh build-box` | `build-box` | P |
| `ssh -p 22 deploy@build-box`, `ssh -p22 build-box`, `ssh -Ap 22 build-box`, `ssh build-box -p 22` | `build-box` | P |
| `ssh -l me -i key -J jump build-box`, `ssh -o Port=22 -- build-box` | `build-box` | P |
| `ssh ssh://me@build-box:2222`, `ssh ssh://[::1]:22` | `build-box`, `::1` | P |
| `ssh a@b@build-box` | `build-box` | P |
| `ssh build-box make -j8`, `ssh -T build-box`, `ssh -N -L 1:h:2 build-box`, `ssh -f build-box`, `ssh -W h:1 build-box` | `build-box` | none |
| `ssh -t build-box tmux attach`, `ssh build-box -tt htop` | `build-box` | P |
| `/bin/sh /tmp/bin/ssh build-box` with name `ssh` | `build-box` | P |
| `ssh`, `ssh -V`, `ssh -Q cipher`, `ssh -G build-box`, `ssh -O exit build-box` | no fact | no fact |

  Also: `stdin_is_terminal: false` gives the host and no prompt. A host holding a control character gives no place.
  `ssh-keygen` and `scp` give no fact. Every name the provider answers for is one that `runs_elsewhere` accepts. Options
  that take a value: `B b c D E e F I i J L l m O o P p Q R S W w`.
- [ ] **Step 2: Failing naming tests** in `program.rs`:

```rust
let p = Place::Ssh { host: "build-box".into() };
assert_eq!(p.title(None), "build-box");
assert_eq!(p.title(Some("")), "build-box");
assert_eq!(p.title(Some("htop")), "build-box · htop");
assert_eq!(p.title(Some("deploy@build-box: ~/app")), "build-box · ~/app");
assert_eq!(p.title(Some("build-box:~")), "build-box · ~");
assert_eq!(p.title(Some("build-box")), "build-box");
assert_eq!(p.title(Some("build-boxes: 3")), "build-box · build-boxes: 3");
assert_eq!(p.title(Some("me@ip-10-0-1-5: ~")), "build-box · me@ip-10-0-1-5: ~");
let long = Place::Ssh { host: "build-box.example.com".into() };
assert_eq!(long.title(Some("me@build-box: ~")), "build-box.example.com · ~");
let ip = Place::Ssh { host: "10.0.1.5".into() };
assert_eq!(ip.title(Some("10: ten")), "10.0.1.5 · 10: ten");
let db = Place::Database { program: "psql".into(), host: Some("db-1".into()), database: Some("staging".into()) };
assert_eq!((db.title(None), db.heading()), ("staging@db-1 · psql".into(), "staging@db-1 (psql)".into()));
```

  Also `debug_output_of_a_command_holds_no_argument`, with `mysql -psecret`.
- [ ] **Step 3: Run** `cargo test -p witty-core program`. Expected: it does not compile, then the new tests fail.
- [ ] **Step 4: Implement.** `mosh-client`: read the current mosh wrapper script to see whether the client's arguments
  name the host, and record what you found. If they do, parse it. If not, give the prompt without a place.
- [ ] **Step 5: Run** `cargo test -p witty-core program`. Expected: 0 failed, and more than 0 passed. **Commit:**
  `feat(witty-core): recognise ssh and name its host (#806)`.

### Task 2: A prompt is not work

**Files:**
- Modify: `crates/witty-core/src/status.rs`
- Test: `crates/witty-core/src/status/tests.rs`

**Interfaces:**
- Consumes: `Prompt` from Task 1.
- Produces: `StatusInput::Prompt(Option<Prompt>)`. The router sends it when the front program's fact changes, and `None`
  when the program is not a prompt.

- [ ] **Step 1: Failing tests,** with the default thresholds and the helpers already in that file. The command starts at
  0 s, then `ForegroundShell(false)` and `Prompt(Some(..))` at 1 s:
  - `an_idle_prompt_shows_nothing`: at 60 s the status is Idle and `next_deadline()` is `None`.
  - `steady_output_at_a_prompt_is_working`: output every second from 5 s. Idle at 14 s, Working at 15 s.
  - `output_with_pauses_over_two_seconds_never_counts`: output every 3 s for 60 s stays Idle.
  - `one_last_line_after_a_build_still_goes_quiet`: output each second from 5 to 20 s, then once at 25 s. Working at
    54 s, Gone quiet at 55 s, and `next_deadline()` at 26 s is 55 s.
  - `typing_ends_working_at_a_prompt`: `UserInput` while Working gives Idle.
  - `leaving_a_prompt_shows_no_result`: exit 0, 1 and 130 after 60 s give Idle, also when it was Working.
  - `a_lost_connection_shows_failed`: exit 255 after 60 s gives Failed; after 5 s gives Idle. The same when
    `ForegroundShell(true)` and `Prompt(None)` arrive before `Finished`.
  - `a_program_after_a_prompt_counts_from_its_own_start` (`ssh box && make`): `Prompt(None)` with a program still in
    front at 60 s gives Working at 70 s, and exit 0 then gives Done.
  - `a_prompt_seen_late_takes_back_working`: Working at 11 s by the old rule, `Prompt(Some(..))` at 12 s gives Idle.
  - `reports_and_bells_still_count_at_a_prompt`: a Blocked report and a bell each give Needs you.
- [ ] **Step 2: Run** `cargo test -p witty-core status`. Expected: the new tests fail.
- [ ] **Step 3: Implement.** The running command must remember its prompt, because the shell's return can arrive before
  the end mark. While Working by output, silence is counted from the last output, whatever the length of the last burst.
- [ ] **Step 4: Run** `cargo test -p witty-core`. Expected: 0 failed. **Commit:**
  `feat(witty-core): count an interactive prompt as work only while it prints (#806)`.

### Task 3: The server names the terminal

**Files:**
- Create: `crates/witty-server/src/router/program.rs`, `crates/witty-server/tests/remote_names.rs`
- Modify: `crates/witty-term/src/ports/spawn.rs`, `crates/witty-pty/src/io.rs`,
  `crates/witty-pty/src/testing/terminal.rs`, `crates/witty-core/src/{model,lifecycle}.rs`,
  `crates/witty-server/src/{config,view}.rs`, `crates/witty-server/src/router/{status,launch}.rs`,
  `crates/witty-protocol/src/{lib,convert}.rs`, `crates/witty-protocol/src/messages/views.rs`, `apps/server/src/lib.rs`
- Test: `crates/witty-pty/tests/pty.rs`, `crates/witty-server/tests/remote_names.rs`

**Interfaces:**
- Consumes: Tasks 1 and 2.
- Produces:

```rust
// witty-term, on TerminalIo. The default is None. Every wrapper that forwards foreground_pid forwards this too.
fn foreground_command(&self) -> Option<ForegroundCommand>;
// witty-pty's ScriptedTerminal
pub fn set_foreground_command(&self, command: Option<ForegroundCommand>);
// witty-core
impl Model {
    pub fn set_place(&mut self, t: TerminalId, place: Option<Place>) -> bool;  // whether it changed
}
// TerminalInfo gains `place: Option<Place>` and `title_from_place: bool`
// witty-server's ServerConfig, empty in `new`
pub programs: Vec<Box<dyn ProgramProvider>>,
// witty-protocol
pub struct PlaceView { pub label: WireName, pub heading: WireName }
impl TerminalView { pub fn local_context(&self) -> Option<&ContextView>; }  // None while `place` is set
// TerminalView gains `place: Option<PlaceView>`
```

- [ ] **Step 1: Failing PTY test** `the_front_command_is_read_with_its_arguments` in `pty.rs`: a real PTY runs a
  stand-in script named `ssh` with the argument `build-box`. The name is `ssh`, `args_of("ssh")` is `["build-box"]`, and
  `stdin_is_terminal` is true; with `</dev/null` it is false. After the child exits it is `None`.
- [ ] **Step 2: Failing server tests,** scripted, built as `tests/elsewhere.rs` builds its server, with
  `cfg.programs = vec![Box::new(SshProvider)]`:
  - `an_ssh_tab_is_named_after_its_host`: the tab and the Overview title are `build-box`, and `place.heading` is
    `build-box`. The local context is still in the view, and `local_context()` is `None`.
  - `the_remote_title_follows_the_host`: OSC 2 `me@build-box: ~/app` gives `build-box · ~/app`; an OSC 7501 title gives
    `build-box · <title>`.
  - `a_title_the_local_shell_set_is_ignored`: OSC 2 `ssh build-box` before ssh is seen gives `build-box`. The same text
    sent again afterwards counts as the remote side's.
  - `a_title_starting_with_the_ssh_command_is_the_shells`: sent after ssh is seen, `ssh build-box` still gives
    `build-box`.
  - `a_custom_name_wins`.
  - `leaving_ssh_drops_the_remote_title`: by the shell's end mark at once, and by the poll in a shell without marks. A
    title the shell sets after its mark is kept.
  - `a_suspended_ssh_loses_its_name_until_it_is_back`.
  - `a_second_look_finds_ssh_when_the_first_saw_the_shell`: one poll reads `fish`, the next `ssh`, with the same pid.
  - `a_launched_ssh_is_named_after_a_slow_login_shell`: a launched command reads `bash` for 5 seconds, then `ssh`.
  - `an_idle_ssh_prompt_is_not_working`, with short thresholds.
  - `a_place_is_not_saved`: the stored layout is byte for byte the same with and without a place.
- [ ] **Step 3: Run** `cargo test -p witty-pty --test pty` and `cargo test -p witty-server --test remote_names`.
  Expected: they do not compile, then fail.
- [ ] **Step 4: Implement the reading.** Take the name and arguments from `witty_platform::proc_identity`, which already
  caps them. `witty-core`'s `elsewhere.rs` stays: it decides whether paths are links, for more programs than have names,
  and the reader thread asks it without allocating. In `poll_status`, when the foreground pid or shell flag changes, and
  on later polls until a fact is found: for 1 second, or 30 seconds for a launched command
  (`StatusBoard::runs_command`). A terminal at its shell prompt costs no read. A `Prompt` or `Finished` command event
  clears the place before the events after it are applied. Never log an argument.
- [ ] **Step 5: Implement the naming** in `view::terminal_title`: with a place, `Place::title` gets the first of the
  agent's title, the OSC 7501 title, and the program's title if `title_from_place`. `Model::set_title` sets that flag
  while a place is set, unless the title starts with `Place::command` and a space. `Model::set_place(None)`
  resets such a title to `DEFAULT_TITLE`. Send a view when the place changes.
- [ ] **Step 6: The protocol.** Take the next free `PROTO_VERSION` and add its line to the list. A place with an empty
  label is sent as `None`. `apps/server` registers `SshProvider`.
- [ ] **Step 7: Run** `cargo test -p witty-core -p witty-term -p witty-pty -p witty-protocol -p witty-server`. Expected:
  0 failed. **Commit:** `feat(witty-server): name ssh terminals after their host (#806)`.

### Task 4: The windows, the guide and the first landing

**Files:**
- Modify: `crates/witty-ui/src/context.rs`, `crates/witty-ui/src/tabs/tooltip.rs`,
  `crates/witty-ui/src/overview/{model.rs,row_types.rs,model/workspace.rs}`
- Modify: `docs/user/{agents,workspaces,notifications-and-tray}.md`
- Create: `apps/server/tests/remote_names.rs`
- Test: `crates/witty-ui/src/overview/tests.rs`, `crates/witty-ui/src/context.rs`

**Interfaces:**
- Consumes: `TerminalView::{place, local_context}` from Task 3.

- [ ] **Step 1: Failing Overview tests,** built like `snapshot_grouped_by_worktree`:
  - `snapshot_grouped_by_place`: one workspace with a terminal in a worktree, two on `build-box`, one on
    `staging (psql)` and a plain shell. Headings are in order of first appearance and the plain shell comes last.
  - `one_place_alone_has_no_heading`, for one host, and for one worktree.
  - `a_host_in_a_repo_folder_leaves_the_header_alone`: the workspace header's repo line counts only local terminals.
  - `a_remote_row_shows_no_folder_or_branch`, in both groupings; searching for the local branch doesn't find it, and
    searching for the host does.
  - `a_place_heading_offers_no_git`: its `Row::Group` has `git: None`.
- [ ] **Step 2: Failing tab tests,** against the tooltip as it is on `main` by then: `tab_decos` gives a default
  `TabDeco` for a terminal with a place. The tooltip has `Connected to` with the heading, and no Directory, Repository,
  Worktree or Branch.
- [ ] **Step 3: Run** `cargo test -p witty-ui`. Expected: the new tests fail.
- [ ] **Step 4: Implement.** Group by one key that is either a place's heading or a worktree. Leave the Git tab's
  terminal list and `overview::actions::repo_of` as they are.
- [ ] **Step 5: End to end** in `apps/server/tests/remote_names.rs`: a real server and shell, started as `upgrade.rs`
  starts its window, with a folder on `PATH` holding a stand-in `ssh` script that prints a title and waits for a line.
  Type `ssh build-box`: the tab becomes `build-box · <title>`. Type a line: it ends, and the tab shows the folder.
- [ ] **Step 6: User guide.** `agents.md`: the tab title's order, and Working at a remote or database prompt.
  `workspaces.md`: no branch or marker on such a tab. `notifications-and-tray.md`: the headings. Say that the name is
  where the command first connected, and that a second ssh doesn't change it.
- [ ] **Step 7: Look at it** as `docs/rules/process/gui-checks.md` says, with the stand-in `ssh`: a tab too narrow for
  its title, the tooltip, and both Overview groupings, in a light and a dark scheme.
- [ ] **Step 8: Run** `scripts/check.sh`, then **commit** `feat(witty-ui): group the Overview by ssh host (#806)` and
  run `scripts/land.sh`. Expected: `land: LANDED <sha> on main`.

### Task 5: Recognise databases

**Files:**
- Create: `crates/witty-core/src/program/database.rs`
- Modify: `crates/witty-core/src/{program,lib}.rs`, `apps/server/src/lib.rs`
- Test: unit tests in `database.rs`, one case in `crates/witty-server/tests/remote_names.rs`

**Interfaces:**
- Consumes: Task 1's types.
- Produces: `pub struct DatabaseProvider;` with id `"database"`. Its prompt is `Prompt { failure_exit: None }`.

- [ ] **Step 1: Check each program's arguments** against its current manual: options with a value, options that make it
  a one-shot, and every way to give a password. Record the versions. `sqlcmd` has two programs with that name,
  Microsoft's ODBC one and the Go one: cover both.
- [ ] **Step 2: Failing tests,** as one table of command line, label and prompt:

| Command line | Label | Prompt |
|---|---|---|
| `psql staging`, `psql -d staging`, `psql -dstaging`, `psql --dbname=staging`, `psql staging bob` | `staging` | yes |
| `psql -h db-1 staging`, `psql -U bob -h db-1 -p 5432 -d staging`, `pgcli -h db-1 staging` | `staging@db-1` | yes |
| `psql postgres://u:secret@db-1:5432/staging?sslmode=require`, `psql postgresql://db-1/staging` | `staging@db-1` | yes |
| `psql "host=db-1 dbname=staging password='se cret'"` | `staging@db-1` | yes |
| `psql -h /run/postgresql staging` (a socket folder is not a host) | `staging` | yes |
| `psql -h db-1` | `db-1` | yes |
| `psql`, `psql -U bob` | no place | yes |
| `psql -c 'select 1' staging`, `psql -f x.sql staging`, `psql -l` | as named | none |
| `mysql -h db-1 -psecret staging`, `mariadb --host=db-1 --password=secret -D staging` | `staging@db-1` | yes |
| `mysql -p staging` (the password is asked for) | `staging` | yes |
| `mysql -e 'select 1' staging` | `staging` | none |
| `sqlcmd -S db-1 -d staging -U sa -P secret`, `sqlcmd -S tcp:db-1,1433 -d staging`, `sqlcmd -S 'db-1\X' -d staging` | `staging@db-1` | yes |
| `sqlcmd -S db-1 -Q 'select 1'`, `sqlcmd -S db-1 -i x.sql` | `db-1` | none |
| `sqlite3 data/app.db`, `sqlite3 -readonly data/app.db` | `app.db` | yes |
| `sqlite3`, `sqlite3 :memory:` | no place | yes |
| `sqlite3 app.db 'select 1'` | `app.db` | none |

  Then `no_password_reaches_a_place`: for every row that holds `secret` or `se cret`, the `Debug` output of the fact
  doesn't contain it. Add a row for each further password form Step 1 found, and one malformed URL
  (`postgres://u:secret@`), which gives no place.
- [ ] **Step 3: Run** `cargo test -p witty-core database`. Expected: it does not compile, then the tests fail.
- [ ] **Step 4: Implement and register it** in `apps/server`. A connection text that doesn't parse gives no place; it is
  never shown as it stands.
- [ ] **Step 5: Run** `cargo test -p witty-core -p witty-server -p witty-server-app`. Expected: 0 failed. **Commit:**
  `feat(witty-core): recognise database prompts and name them (#806)`.

### Task 6: Close

**Files:**
- Create: `docs/adr/<next free number>-program-providers.md`
- Modify: `docs/user/agents.md`, `docs/superpowers/specs/2026-12-04-agent-terminal-design.md`
- Delete: this plan and its spec

- [ ] **Step 1: User guide.** The six programs, what is shown when nothing is named, and that `\c` doesn't change the
  name.
- [ ] **Step 2: ADR.** Programs get their own provider trait beside `ContextProvider`, and why; a prompt counts as work
  only while it prints; the place is where the command first connected; the rejected approaches from the spec.
- [ ] **Step 3: Check real clients** that are installed, against a local database file or no server at all, never a
  remote one: `sqlite3 x.db` gets its name and shows no Working after 15 seconds. Record the rest as NOT MEASURED.
- [ ] **Step 4: Retire** the plan and spec as `specs-and-plans.md` says. File an issue for each limit that still has
  merit, such as names for containers. Mark #806 as built in the product design's §11.
- [ ] **Step 5: Run** `scripts/check.sh`, then `scripts/land.sh`. Expected: `land: LANDED <sha> on main`. Close #806
  with the sha, then remove the worktree and branch.
