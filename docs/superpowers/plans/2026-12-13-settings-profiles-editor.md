# Settings Profiles Editor Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Settings > Profiles edits `[[profiles]]`: a list with add, duplicate, delete and reorder, and a page per
profile for every key, each field checked as the loader checks it. The Profiles foot note pointing to `config.toml`
goes, and no key in `docs/user/settings.md` is file-only any more.

**Architecture:**
- **`jetty-config` answers with the loader's own rules.** `profile_problems(&Settings)` reads the loader's
  `Settings::problems` for the `profiles` key: the list's own rules and the whole-file pairs placed at it (a shortcut
  that clashes with an action or a menu chord). `parse_profile_cwd` becomes the one `cwd` rule (the `Deserialize`
  impl calls it). `KNOWN_AGENTS` lists the agents the dialog offers; a test in `apps/server` pins it to the adapters
  the server registers.
- **One edit writes the list, and `jetty-config` picks how.** `SettingValue::Profiles(Vec<ProfileWrite>)` under the
  key `profiles` carries each profile as the dialog last read it (`was`) and as it is now. `edit_text` looks at the
  file: when its tables are the `was` profiles, by name and in order, it changes only the changed keys of the changed
  tables, in place. Otherwise (an add, delete, duplicate or reorder, or a file with no `[[profiles]]`) it rewrites the
  tables where the first one was. Only the writer sees the file's text, so only it can make that choice.
- **`jetty-ui` keeps one draft.** `Draft` gains a `ProfilesDraft`: rows with stable ids, each with `was` and `now`.
  It owns every `[[profiles]]` value, including the Automatic that a Shortcuts-page Replace sets (moved here from
  plan 4's `ShortcutDraft`, so one field has one owner). `Draft`'s profile methods are the only way to change it, and
  they keep `default_profile` following a rename or a delete.
- **Typed text stays out of the draft until it is valid.** `ProfileFields` holds plan 3's `FieldText` per profile
  field, plus environment rows. A text reaches the draft only when the candidate settings with it have no
  `profile_problems`. While any field has a problem, Save is disabled.
- **Two hand-drawn views:** the list (the Profiles page) and a profile's own page, `‹ Profiles  <name>`. The
  Shortcut field is plan 4's `chord_button` with its Replace question.
- **Not changed:** the loader's rules, the wire, `jetty-core`, how a profile launches, and the window's profile menus
  (they follow the saved file, as today).

**Tech Stack:** Rust 2024 (the pinned toolchain); egui/eframe as pinned in `Cargo.lock`; `toml_edit` (pinned
0.25.x; Task 1 confirms). No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-13-tabs-menus-and-full-settings-design.md`, item 5's "Profiles editor"
section, its Anti-goals, and the "Shortcuts page" rule that a page is read-only while `[[profiles]]` (or `[keys]`, for
the shortcut) has an error. The spec is approved, and its "My call" items are settled. **Binding:**
`docs/engineering/standards.md` §1.1, §1.3, §2, §3, §4 (the settings catalogue); ADR-0006 (vocabulary).

**Runs after** plan 3 (`2026-12-13-settings-small-editors.md`, retired; `git show 0f62dbed:<its path>`:
`split_command`/`join_command`, `SettingValue::List`, `FieldText`, `ListOp`, `list_rows`, `text_field`,
`field_message`, `RowCtx`) **and** plan 4
(`2026-12-13-settings-shortcuts-page.md`, retired; `git show d69e644f:<its path>`, its ledger of rulings at the end:
`check_chord`, `ShortcutOwner`, `ChordCheck`, `ChordRecorder`, `chord_button`, `question_line`, `ShortcutDraft`,
`Draft::candidate`, `SettingEdit::in_profile`, `SettingsFileError`/`has_error_in`, `Category::search_terms`). Plan 4
landed these under their planned names, and added: `page::pane` returns `PaneOutcome { changed, open_config }`;
`SettingsDialog::{ask, open_question, take_question}` hold the one open question, which closes when `Draft::revision`
moves; `ChordRecorder::end_frame` ends a recording whose row was not drawn; `prompt::line_with_buttons`;
`jetty_config::PROFILE_SHORTCUT_KEY`; `crate::menus::placed_commands`; `LockedBy`; `ChordCheck::Refused` carries the
reason without the loader's `<what>: ` prefix. This is the spec's fifth and last plan. Every name
below from those plans is their planned name, and every path and line is as of `7a06b293`. Each is a claim for Task 1
to check against what landed.

## Owner decisions taken by this plan

| Decision | Today / spec | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| How a Save writes `[[profiles]]` | Spec: an edited profile's keys change in place; an add, delete or reorder rewrites the tables. Plan 4 adds `in_profile` (one key of a table found by name). | **One `profiles` edit** with `was`/`now` per profile. `jetty-config` checks the file's table names against the `was` names: the same, in order, means in place; anything else means a rewrite. | The dialog sends `in_profile` edits per key: it would have to know whether the file has `[[profiles]]` at all (built-ins), which only the writer knows. |
| Where a rewrite goes | — | The new tables replace the old ones **where the first one was**. The comment lines above the first `[[profiles]]` header stay. An inline `profiles = [...]` stays an inline array. A file with no profiles gets the tables at its end. Comments inside the tables are lost (spec). | Append at the end: a hand-ordered file gets reshuffled. |
| What a rewritten table holds | — | Keys in the docs' order: `name`, `icon`, `command`, `cwd`, `env` (an inline table), `shortcut`, `agent`, `split`. A key at its default is left out (`cwd` Current, empty `env`, `None` values). | Write every key: noise that hides what the user chose. |
| `env` edited in place | — | Each added, changed or removed variable is set or removed in the profile's own `env`, in its form (inline `env = {…}` or a `[profiles.env]` sub-table). | Replace the whole `env` value: a sub-table's comments go for a one-variable change. |
| Who owns a profile's shortcut in the draft | Plan 4: `ShortcutDraft::make_automatic` makes `in_profile` edits. | **`ProfilesDraft` owns it.** A Shortcuts-page Replace calls `Draft::set_profile`. If `SettingEdit::in_profile` then has no caller, it and `SettingEdit::profile` are removed (Task 4). | Two drafts holding one field: a reload, Cancel or Save can disagree about it. |
| How a field is checked | Spec: "checked as the loader checks it". | The candidate settings with the new value go through `profile_problems`. Text that gets no problem reaches the draft; otherwise the first message shows under the field. The loader reports a duplicate name at the later profile, so the candidate's problems count whichever profile they land on. | Check the edited profile alone: renaming profile 1 to profile 2's name would pass. |
| The agents offered | Spec: None, Claude Code, plus an unknown id from the file, shown as is. | `jetty_config::KNOWN_AGENTS: &[(&str, &str)] = &[("claude-code", "Claude Code")]`, because `jetty-ui` cannot depend on `jetty-agents`. A test in `apps/server` checks that each entry is a registered adapter's id and display name, and that each registered adapter but `generic` is listed. An unlisted id (`generic` included) stays in the drop-down as an entry, shown as is, while the dialog is open. | List from the server at runtime: a wire message for one drop-down. |
| An agent while "The same profile" is picked | Spec: "The same profile" is disabled with an agent. | The reverse holds too. While the split is "The same profile", the agent entries other than None are disabled, with the hover text `A split starts this profile again, which can't run an agent`. | Switch the split silently: one field changes another unseen. |
| "A folder" picked with no path | — | It sets `cwd` to `"~"`, and the path field shows `~`. The path field is always drawn. It is disabled under "This terminal's folder". | An empty path: a state the loader refuses, so Save would be blocked. Hiding the field: the rows below move. |
| New and copied profiles | — | "+ Add profile" appends `New profile` (or `New profile 2`, and so on, while the name is taken) and opens its page. Duplicate inserts `<name> copy` (or `<name> copy 2`, …; cut to 64 characters) below the original, with no own shortcut, because two profiles cannot share one. | Copy the shortcut: the copy is refused at once. |
| Delete | — | No question: Cancel's "Discard changes?" undoes it. The last profile's × is disabled, with the hover text `A list needs at least one profile`. | Ask each time: a second prompt beside the dialog's own. |
| A reload while the dialog is open | Spec: "for profiles the unit is one profile, matched by name". | A row from the file follows the file's profile of its `was` name, unless the user edited it; then the edit stays and its `was` becomes the file's version. A row the file no longer has goes if unedited, and stays as an added profile if edited. If the user did not add, delete or move rows, the order follows the file, and new profiles from the file take their places. Otherwise the user's order stays, and the new profiles go at the end. Profiles the user deleted stay deleted. Then, while `profile_problems` finds a problem in the candidate, the edit of the profile it names (else of the first edited profile) is dropped. The list then says `config.toml changed "<name>"; your changes to it were undone.` | Keep the clash: Save would fail on a clash the dialog let through (an anti-goal). |
| Dots | Plan 4: a dot marks a row that differs from the file. | A list row is dotted when the base has a different profile in its place (new, edited or moved). A field on a profile's page is dotted when it differs from `was`. A new profile's fields have no dots. | Dot only edited rows: a reorder shows no change, and Cancel still asks. |
| Profiles do not preview | Catalogue entries choose with `previews`. | A profile edit applies at Save, as a shortcut edit does. The menus and the Ctrl+Shift+N shortcuts change once, when the file is saved. | Preview: the window's shortcuts change under the user while they type. |
| Message space | Plan 3: two `SMALL_PT` lines reserved under a field. | Reserved under Name, Icon, Command, Starts in and Environment. Under Shortcut, the reserved space is the height of plan 4's `question_line`, so a question, a refusal or nothing all take the same space. | Reserve only while a message shows: the fields below move on a key press. |
| Escape on a profile's page | Escape is Cancel in the dialog. | It stays Cancel. `‹ Profiles` (a click) goes back. A sidebar pick or a search also leaves the profile's page. | Escape goes back: one key with two meanings, by page. |
| Environment rows | The file holds a map. | Rows keep the order the user gave them, and the map is built from them. Two rows with one name get the message `env name "<name>" is set twice` (the file cannot hold a duplicate key). | Sort rows by name as the user types: a row jumps away on a key press. |
| Finding the page | Plan 4: `Category::search_terms`. | Profiles' terms: `profile`, `launch`. | No terms: "profile" finds only the Default profile row. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh settings-profiles-editor` (creates
  `~/Solutions/jetty-settings-profiles-editor` on `plan/settings-profiles-editor`). Never commit on `main`. Never base
  work on an unlanded branch.
- TDD: show every new test failing once before you trust it. The gate is `scripts/check.sh`. Report counts
  ("Passed: N, Failed: 0"), never "tests pass". Every task ends green under the crates it touches. If the keeper tests
  fail on a missing `target/debug/jetty-keeper.d`, run `cargo build -p jetty-keeper-app` once and re-run.
- Conventional Commits scoped by crate (`feat(jetty-config): …`, `feat(jetty-ui): …`, `test(jetty-server-app): …`;
  Task 1 finds the server app's package name). Stage by path; never `git add -A`.
- Keep a ledger of rulings (each deviation, its reason and its cost if wrong). Write it into this file as
  `## Ledger of rulings` in Task 9, and report it.
- `jetty-config` stays free of egui. No `unwrap`/`expect` outside tests except documented invariants, and no
  `unreachable!` for the new `SettingValue` variant. `thiserror` in libraries. A check runs when a field's text
  changes, never every frame. Nothing is added to the frame path while no dialog is open.
- `cargo test -p jetty-ui layering` passes after every task: each new module is named in its parent's `//!` list, and
  no `ClientApp` field gains a second writer file. A file past ~400 non-test lines is split where its types separate,
  or its module doc says why (standards §1.3).
- **Nothing moves on a key press.** Disabled controls are drawn, not hidden. Message areas are reserved (see the
  decisions table). UI taste: roomy rows, bordered controls, quiet fills, no lines between areas, and the dialog
  banner's error colours.
- Copy (exact):
  - List: `Your shell`; `Automatic (Ctrl+Shift+N)` with the chord as `chord_text` shows it; `Automatic (none free)`;
    `+ Add profile`; row buttons ↑, ↓ (hover `Move up`, `Move down`), `Duplicate` and × (hover `Delete`); the
    last-profile hover from the decisions table.
  - A profile's page: the heading `‹ Profiles` (a link), then the name at `TITLE_PT`. Rows and hints:
    `Name`; `Icon`, "Up to 4 characters, shown in menus"; `Command`, "Program and arguments; blank runs your
    shell", placeholder `Your shell`; `Starts in`, choices `This terminal's folder` / `A folder`, path placeholder
    `~, ~/… or an absolute path`; `Environment`, "Set for this profile's terminals", `+ Add variable`, × per row
    (placeholders `NAME`, `value`); `Shortcut`, "Backspace sets Automatic"; `Agent`, choices `None`, then each
    `KNOWN_AGENTS` name, then an unlisted id as is; `A split starts`, "Automatic: the same profile when it runs your
    shell, else the default profile", choices `Automatic` / `The same profile` / `The default profile`, with the
    disabled hover `A split never starts a second agent`.
  - Read-only: plan 4's `[[profiles]] has an error in config.toml. Fix it there; this page is read-only until then.`
    with `Open config.toml` beside it. The Shortcut field while `[keys]` has an error: `Not editable while [keys] has
    an error`.
  - Save's hover while a profile field is invalid: `Profile "<name>" has an error: fix it to save`. `<name>` is the
    draft's name.
- Vocabulary (ADR-0006): window, workspace, tab, terminal, session; "profile", "shortcut" and "chord" as the docs use
  them.

## Review Focus

1. **Hand-written `[[profiles]]` text.** Comments, an inline `profiles = [{…}]`, a `[profiles.env]` sub-table, and
   `[[profiles]]` tables with another table between them. An in-place Save keeps every other byte. A rewrite stays
   where the tables were and keeps the comment above the first header. *Task 3.*
2. **Rename and other edits in one Save.** That includes a rename of the default profile. The write finds the table by its old name, `default_profile` follows, and the file
   loads clean. *Tasks 3 and 4: `a_rename_and_other_keys_are_one_save`, `renaming_the_default_profile_renames_default_profile`.*
3. **No `[[profiles]]` in the file.** Unchanged built-ins write nothing. The first edit writes both built-ins, and the
   file then loads to the draft's list. *Task 3: `a_file_without_profiles_gets_the_whole_list`; Task 6:
   `built_ins_show_and_one_edit_writes_them_all`.*
4. **The file changes under an open profile's page.** The profile is renamed, removed, or given a shortcut that the
   draft's edit now clashes with. The edit stays or is undone with a note, the page closes if its row went, and Save
   cannot fail on a clash. *Task 4: the rebase tests; Task 6: `a_reload_that_removes_the_open_profile_returns_to_the_list`.*
5. **A key press that would break a list rule.** A duplicate name, a fifth icon character, a relative folder, an
   empty or repeated variable name. The draft does not change, the loader's message shows, the rows below do not
   move, and Save is disabled. *Task 7: `a_duplicate_name_is_refused_and_moves_nothing` and the field tests.*

---

## Task 1: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`, and stop if it is not green. Record the counts, plus
      `cargo test -p jetty-config -- --list 2>/dev/null | grep -c ': test$'` and the same for `jetty-ui`, in the
      ledger.
- [ ] **Stop unless plans 3 and 4 have both landed.** For each plan file, `git log --oneline main -- <path>` must show
      it added and then either retired (`git log --diff-filter=D --oneline main -- <path>`) or carrying a
      `## Ledger of rulings`. If either has not landed, tell the owner and stop.
- [ ] Read both plans (`git show <sha>^:<path>` if retired) and their ledgers. Then read the landed code each name
      below points to, and record the name as landed, or what is there instead. Each difference is a ruling, and the
      task it touches adapts:
      - plan 3: `SettingValue::List` and how `apply` refuses a top-level array of tables (the test
        `a_root_table_or_array_of_tables_is_not_removed_or_replaced`); `split_command`, `join_command`; `FieldText`
        (`new`, `text`, `problem`, `follow`, `edit`); `ListOp` and whether it gained `Duplicate`; `list_rows`,
        `text_field`, `field_message`, `MESSAGE_LINES`; `RowCtx` and its `profiles` field; how Save is gated on
        `FieldTexts::first_problem`;
      - plan 4: `check_chord`, `ShortcutOwner::Profile(usize)`, `ChordCheck`; `SettingEdit::profile`/`in_profile` and
        every caller (`git grep -n 'in_profile\|make_automatic' crates`); `ShortcutDraft` and how its profile part is
        stored and rebased; `Draft::candidate`, `note`, `NoteRow`; `ChordRecorder`, `chord_button`, `question_line`,
        `read_press`, `RecordPress`; `SettingsFileError`, `has_error_in`; `Category::search_terms` and the found-by-term
        link; how `page::pane` reports an edit and Open config.toml; where the Shortcuts page builds its Profiles group's
        `Automatic (…)` text; the read-only line's copy.
- [ ] Verify this plan's claims about today's code, recording each as true or what is there instead:
      `git grep -n 'fn problems' crates/jetty-config/src/schema/settings/sections.rs` (`Settings::problems` is private,
      and gives `(&'static str, Problem)` with `"profiles"` for the list's rules and the `Shortcuts`/`MenusProfiles`
      pairs); `git grep -n 'pub(super) at' crates/jetty-config/src/schema/settings/problem.rs`;
      `git grep -n 'impl<.de> Deserialize<.de> for ProfileCwd' -A14 crates/jetty-config/src/schema/profiles.rs` (the
      cwd rule); `git grep -n 'fn profiles_page\|Profiles are edited in config.toml' crates/jetty-ui/src/app/settings_dialog`;
      `git grep -n 'settings.get().profiles' crates/jetty-ui/src/app/settings_dialog.rs` (the profiles the dialog is
      given today); `git grep -n 'fn without_save' -A12 crates/jetty-ui/src/settings_state/save.rs`;
      `git grep -n 'fn registered\b\|fn registered()' -A6 apps/server/src/hook/tests.rs` (the adapters' state) and
      `grep -n '^name' apps/server/Cargo.toml`; `git grep -n 'CLAUDE_CODE_ID\|"Claude Code"' crates/jetty-agents/src/claude/mod.rs`.
- [ ] Find how the pinned `toml_edit` orders tables in the output: `grep -A1 'name = "toml_edit"' Cargo.lock`, then
      `grep -n 'fn set_position\|fn position' ~/.cargo/registry/src/*/toml_edit-<that version>/src/table.rs`. Record the
      signature: Task 3's rewrite places the tables with it.
- [ ] Look for overlap: `git log --oneline 7a06b293..main -- crates/jetty-config/src/schema crates/jetty-ui/src/settings_dialog crates/jetty-ui/src/app/settings_dialog docs/user/settings.md docs/user/keyboard.md docs/engineering/standards.md`.
- [ ] Commit nothing. The ledger holds the findings until Task 9.

## Task 2: The profile checks the dialog asks (`jetty-config`, `apps/server` test)

**Files:**
- Create: `crates/jetty-config/src/schema/settings/profile_check.rs` (`profile_problems`; tests in the module).
- Modify: `crates/jetty-config/src/schema/settings/sections.rs` (`Settings::problems` becomes `pub(super)`),
  `crates/jetty-config/src/schema/settings.rs` (module list, `//!` and exports),
  `crates/jetty-config/src/schema/profiles.rs` (`parse_profile_cwd`, which `ProfileCwd`'s `Deserialize` calls;
  `KNOWN_AGENTS`), `crates/jetty-config/src/schema.rs`, `crates/jetty-config/src/lib.rs`,
  `apps/server/src/hook/tests.rs`.

**Interfaces:**
- Produces (all `pub`, re-exported at the crate root):
  - `#[non_exhaustive] #[derive(Clone, Debug, PartialEq, Eq)] pub struct ProfileProblem { pub index: Option<usize>, pub message: String }`:
    one loader message about `profiles`, and the profile it is placed at (`None` for the list itself).
  - `fn profile_problems(s: &Settings) -> Vec<ProfileProblem>`: every message `Settings::problems` gives under the key
    `profiles`, in its order, with the index from the problem's first path segment. It does no I/O and copies no rule.
  - `fn parse_profile_cwd(text: &str) -> Result<ProfileCwd, String>`: `"current"` is `Current`; `"~"`, `"~/…"` or an
    absolute path is `Fixed`; anything else is `Err` with today's message (`invalid cwd …`). The `Deserialize` impl
    maps its `Err` to `serde::de::Error::custom`.
  - `const KNOWN_AGENTS: &[(&str, &str)] = &[("claude-code", "Claude Code")]`: the agents the dialog offers, as
    (id, display name).

- [ ] **Step 1: Write the failing tests.** The oracle is the loader. The state is built by `parse`/`load_strict`, as in
      `profile_validation_rejects` and `profile_validation_enforces_the_launch_caps` (`settings/tests.rs`):
  - `profile_problems_agree_with_the_loader`: for each text of those two tests' tables that parses to settings (all but
    the `cwd`, `split = "both"` and `bogus` rows, which fail in deserialization, and the `default_profile` row,
    keyed `default_profile`), build the `Settings` the text means in
    Rust (`Settings::default()` with `profiles` set), and check that `profile_problems` gives a first message equal to
    the loader's for that text, with the `config.toml:L:C: ` prefix stripped. For a valid list (the built-ins, and
    the at-every-limit profile) it gives `[]`.
  - `problems_are_placed_at_their_profile`: with profiles `A`, `B`, `A`, the duplicate is at `Some(2)`. With `A`
    holding `shortcut = "ctrl+shift+t"`, the clash with `new_tab` is at `Some(0)`. With
    `[menus] chord_modifiers = ["alt"]` and `B` holding `shortcut = "alt+t"`, the message is at `Some(1)` and
    contains `menu`. An empty list gives `[ProfileProblem { index: None, .. }]` with "at least one".
  - `parse_profile_cwd_is_the_loader_s_rule`: `"current"` gives `Current`. `"~"`, `"~/notes"` and `"/srv"` give
    `Fixed`. `"relative/dir"`, `""` and `"~user"` are `Err` containing `invalid cwd`. The first `Err`'s text is
    contained in the loader's error for `cwd = "relative/dir"`.
  - `apps/server/src/hook/tests.rs` `known_agents_are_registered_adapters`: with `registered()`, each `KNOWN_AGENTS`
    pair is some adapter's `(id().to_string(), display_name())`, and each registered adapter's id other than
    `generic` is in `KNOWN_AGENTS`.
- [ ] **Step 2:** Run `cargo test -p jetty-config profile_` and `cargo test -p <server app> known_agents`. Expected:
      they fail to compile on the missing names.
- [ ] **Step 3:** Implement the four items. `profile_check.rs`'s `//!` says it is the dialog's view of the loader's
      `profiles` rules, and that it copies none of them.
- [ ] **Step 4:** Run `cargo test -p jetty-config` and the server app's tests. Expected: all pass. Record the counts.
- [ ] **Step 5:** Commit `feat(jetty-config): the profile checks and agents the settings dialog asks for`.

## Task 3: Writing the profile list (`jetty-config`)

**Files:**
- Create: `crates/jetty-config/src/schema/profiles/write.rs` (`ProfileWrite`, the in-place and rewrite paths;
  `profiles.rs` declares it; tests in `profiles/write/tests.rs` if they outweigh it).
- Modify: `crates/jetty-config/src/schema/edit.rs` (`SettingValue::Profiles`, `apply`'s route for the `profiles` key,
  the test plan 3 changed), `crates/jetty-config/src/lib.rs`.

**Interfaces:**
- Consumes: plan 4's table lookup by name inside `apply` (reuse it; do not write a second one).
- Produces:
  - `#[non_exhaustive] #[derive(Clone, Debug, PartialEq, Eq)] pub struct ProfileWrite { pub was: Option<Profile>, pub now: Profile }`
    with `pub fn new(was: Option<Profile>, now: Profile) -> Self`.
  - `SettingValue::Profiles(Vec<ProfileWrite>)`. The edit is `SettingEdit` with key `"profiles"`. Its top-level key is
    `profiles` for `edit_text`'s error rule. A `profiles` edit with `value: None`, or with any other value, is still
    `ConfigError::Edit`.
  - **Requirement.** In place when the file's `profiles` (an array of tables or an inline array of inline tables)
    has exactly as many tables as writes, and table *i*'s `name` string equals write *i*'s `was` name for every *i*.
    Then, for each write whose `now` differs from `was`, each differing key is set or removed in that table, keeping
    its decor. Each changed `env` variable is set or removed inside the profile's `env`, in its form. A `name` change
    is a key like the others. Otherwise, the list is rewritten as the decisions table says. A `now` the loader would
    refuse is refused by `edit_text`'s existing after-edit check, as for every key.

- [ ] **Step 1: Write the failing tests.** The state is built with `edit.rs`'s test helpers `done`, `refused` and
      `loaded`, and plan 4's two-commented-profiles fixture from `a_profile_edit_changes_only_that_profile`. Call it
      `TWO` below: a comment line, `[[profiles]]` Shell with `# shell` after its name, `[[profiles]]` Notes with
      `command`, `shortcut = "ctrl+shift+k" # k`, and an `[profiles.env]` sub-table holding `A = "1" # a`, then a
      `[font]` table.
  - `unchanged_writes_change_nothing`: writes with `was == now` for each of `TWO`'s profiles give `TWO` byte for byte.
  - `an_edited_profile_changes_in_place`: Notes' `icon` set to `"N"` and its `shortcut` made `None` changes exactly
    two lines: `icon = "N"` is added to Notes' table and the `shortcut` line goes. Every other byte is the same,
    `# shell` and `# a` included.
  - `env_changes_keep_the_env_s_form`: on `TWO`, adding `B = "2"` and removing `A` edits the `[profiles.env]`
    sub-table. On a profile with `env = { A = "1" } # e`, the inline table becomes `{ B = "2" }` and keeps `# e`.
  - `a_rename_and_other_keys_are_one_save`: Notes renamed `Work`, with its `command` changed in the same write, gives
    one table `name = "Work"` with the new command. `loaded` reads `["Shell", "Work"]`.
  - `a_reorder_rewrites_the_tables_in_place`: `TWO` with the order swapped gives `Notes` then `Shell`, both before
    `[font]`. The comment line above the first header stays. `# shell` and `# a` are gone. `loaded` gives the
    writes' `now` list.
  - `add_and_delete_rewrite`: a third write with `was: None` appends a third table, and dropping Shell's write leaves
    Notes alone. Both stay before `[font]`, and both load to the `now` list.
  - `a_file_without_profiles_gets_the_whole_list`: on `"[font]\nsize_px = 15.0\n"`, the built-ins as writes (each
    `was` is itself) give the text unchanged. With Shell moved below Claude Code here, `[font]` stays first and
    both tables follow, loading to that order.
  - `an_inline_profiles_array_stays_inline`: on `"profiles = [{ name = \"A\" }]\n"`, an edit in place and a rewrite
    (add `B`) each leave one `profiles = [ … ]` line that loads to the `now` list.
  - `every_key_round_trips_a_rewrite`: a profile with every key set (`command` `["ssh", "my box", ""]`, `cwd` `"~"`,
    `env` `{"A B" = "x\"y", "a.b" = "1"}`, `icon` `">_"`, `shortcut` `"ctrl+alt+p"`, `agent` `"claude-code"`, `split`
    `default`), plus a bare `{ name = "日本" }`, rewritten and `loaded`, equal the writes' `now`. The bare one's
    table holds only `name`.
  - `a_refused_list_is_refused`: two writes both named `A` give `Err` with `duplicate profile name`. A `profiles` edit
    with `Some(Str(…))` or `None` gives `ConfigError::Edit`.
  - Plan 3's `a_root_table_or_array_of_tables_is_not_removed_or_replaced` keeps refusing every value but
    `Profiles` for `profiles`. Record the change in the ledger.
- [ ] **Step 2:** Run `cargo test -p jetty-config schema::profiles schema::edit`. Expected: it fails to compile
      (`ProfileWrite`, `Profiles`). Once those exist, the rewrite and env tests fail.
- [ ] **Step 3:** Implement. `apply` sends a `profiles` edit to `write.rs` before any scalar path. The rewrite sets
      each new table's position from the first old table's, with the API Task 1 found, and copies that table's leading
      decor to the first new one. One private function gives a key's TOML value for a profile, and both paths use it.
- [ ] **Step 4:** Run `cargo test -p jetty-config`, then `cargo build --workspace --all-targets`. Expected: all pass.
      Record the counts.
- [ ] **Step 5:** Commit `feat(jetty-config): write the profile list, in place or as new tables`.

## Task 4: The profile draft (`jetty-ui`, pure)

**Files:**
- Create: `crates/jetty-ui/src/settings_dialog/profiles.rs` (`ProfilesDraft`, `RowId`, `shortcut_texts`).
- Modify: `crates/jetty-ui/src/settings_dialog.rs` (module list and `//!`), `crates/jetty-ui/src/settings_dialog/draft.rs`
  (the profile methods, `candidate`, `is_dirty`, `edits`, `rebase`), plan 4's `settings_dialog/shortcuts.rs` (its
  profile Automatic part goes), plan 4's Shortcuts page glue (Replace and Clear call `Draft::set_profile`),
  `crates/jetty-ui/src/settings_state/save.rs` (`without_save`), and `crates/jetty-config` (only to remove
  `in_profile` if no caller remains).

**Interfaces:**
- Consumes: `profile_problems`, `ProfileWrite`, `SettingValue::Profiles`, `ListOp`, plan 4's `Draft::candidate`.
- Produces (`pub(crate)` unless said):
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] struct RowId(u32)`.
  - `ProfilesDraft`, with `fn new(base: &[Profile]) -> Self`, `fn list(&self) -> &[Profile]` (a slice: no allocation),
    `fn id_at(&self, i: usize) -> Option<RowId>`, `fn index_of(&self, id: RowId) -> Option<usize>`,
    `fn was(&self, id: RowId) -> Option<&Profile>`, `fn is_marked(&self, i: usize) -> bool` (the dot rule),
    `fn is_dirty(&self) -> bool` (the list differs from the base), `fn edit(&self) -> Option<SettingEdit>` (`None`
    while not dirty), and `fn notes(&self) -> &[String]`. Its mutators are `pub(super)`, so only `Draft` calls them.
  - `Draft` gains `fn profiles(&self) -> &ProfilesDraft`; `fn set_profile(&mut self, id: RowId, p: Profile) -> bool`;
    `fn add_profile(&mut self) -> RowId`; `fn duplicate_profile(&mut self, id: RowId) -> Option<RowId>`; and
    `fn move_profile(&mut self, op: ListOp) -> bool` (`Remove` of the last profile is refused).
    - A rename of the profile that the draft's `default_profile` names sets `default_profile` to the new name. A
      `Remove` of it sets `default_profile` to `""`, which removes the key.
    - `candidate()` uses `profiles.list()`. `is_dirty` includes the profiles. `edits()` puts the profiles edit last.
    - `rebase` follows the decisions table's reload rule, then its clash pass, writing each note.
  - `fn shortcut_texts(s: &Settings) -> Vec<String>`: for each profile, its own chord as `chord_text` shows it,
    `Automatic (<chord>)`, or `Automatic (none free)`, from `profile_bindings`. Plan 4's Profiles group uses it too.
  - `SettingsState::without_save` puts back `base.profiles` when the Save held a `profiles` edit and no read applied.

- [ ] **Step 1: Write the failing tests.** The state is `Profile` values built in Rust (`Profile::default()` plus
      fields, as `unregistered_agents_ignores_profiles_without_one` does). `BASE` is `[Shell, Notes, Box]`: Shell has no
      command; Notes has `command = ["nvim", "notes.md"]` and `shortcut = "ctrl+shift+k"`; Box has
      `command = ["ssh", "my box"]`. Settings come from `with(...)` in `draft.rs`'s tests.
  - `profiles.rs` `a_new_draft_is_clean_and_writes_nothing`: `edit()` is `None`.
  - `editing_then_reverting_is_clean`: rename Notes and back, move Box up and back down: `!is_dirty()`.
  - `edit_carries_was_and_now`: after Notes' icon is edited and Box is removed, `edit()` holds `Profiles` with two writes:
    Shell `(Some(Shell), Shell)` and Notes `(Some(Notes), Notes')`.
  - `add_and_duplicate_names`: `add` twice gives `New profile` and `New profile 2`. Duplicating Notes gives
    `Notes copy` below Notes, with the command and no shortcut. Duplicating Notes again gives `Notes copy 2`. A
    64-character name's copy is 64 characters and unique.
  - `the_last_profile_cannot_be_removed`.
  - `dots_mark_new_edited_and_moved_rows`: after `Down` on Shell, rows 0 and 1 are marked and row 2 is not.
  - `draft.rs` `renaming_the_default_profile_renames_default_profile`: with the base's `default_profile` `Notes`,
    renaming it `Work` makes `value(default_profile) == Str("Work")`. Removing it makes it `Str("")`, and `edits()`
    holds a `default_profile` removal. With no `default_profile`, a rename of the first profile adds no edit.
  - `a_replace_on_the_shortcuts_page_is_a_profile_edit`: plan 4's `replace_makes_a_profile_automatic` and
    `make_automatic_is_a_profile_edit` now assert Notes' `shortcut == None` in `profiles().list()`, and one
    `profiles` edit. Record the rewritten tests in the ledger.
  - `rebase_follows_unedited_profiles_and_keeps_edited_ones`: the draft edits Notes' icon. The new base changes Box's
    command, renames Shell to `Sh`, and adds `Extra` at the end. The result is `[Sh, Notes(edited), Box(new command),
    Extra]`, and only Notes' row is marked.
  - `rebase_keeps_the_user_s_order_after_a_move`: the draft has `Down` on Shell. The new base adds `Extra`. The order
    is `[Notes, Shell, Box, Extra]`.
  - `rebase_keeps_an_edited_profile_the_file_removed`: the draft edits Box. The new base has no Box. Box stays, as an
    added row (`was == None`). An unedited Box would go.
  - `rebase_drops_an_edit_that_now_clashes`: the draft gives Box `ctrl+shift+j`. The new base gives Notes
    `ctrl+shift+j`. Box's edit is dropped, and `notes() == ["config.toml changed \"Box\"; your changes to it were undone."]`.
    The same holds for a rename the new base's names now duplicate.
  - `shortcut_texts_follow_place_and_actions`: `BASE` gives `["Automatic (Ctrl+Shift+1)", "Ctrl+Shift+K",
    "Automatic (Ctrl+Shift+3)"]`. With `[keys] find = "ctrl+shift+1"`, the first is `Automatic (none free)`. A tenth
    profile is `Automatic (none free)`.
  - `settings_state/tests.rs` `a_failed_profiles_save_with_no_read_after_it_puts_back_the_profiles`: built as
    `a_failed_save_with_no_read_after_it_puts_back_only_its_keys` builds its state, with a held Save of a `profiles` edit.
- [ ] **Step 2:** Run `cargo test -p jetty-ui settings_dialog:: settings_state`. Expected: compile failures, then the
      new tests fail.
- [ ] **Step 3:** Implement. Move plan 4's profile Automatic into `ProfilesDraft`. Then
      `git grep -n 'in_profile' crates apps`: if only `jetty-config`'s own tests use it, remove `in_profile`, the
      `profile` field and those tests, and record the ruling.
- [ ] **Step 4:** Run `cargo test -p jetty-ui`, `cargo test -p jetty-config` and `cargo test -p jetty-ui layering`.
      Expected: all pass. Record the counts.
- [ ] **Step 5:** Commit `feat(jetty-ui): the settings draft holds the profile list`.

## Task 5: A profile's typed fields (`jetty-ui`, pure)

**Files:** Create `crates/jetty-ui/src/settings_dialog/profile_fields.rs`. Modify `crates/jetty-ui/src/settings_dialog.rs`.

**Interfaces:**
- Consumes: plan 3's `FieldText`, `split_command`, `join_command`; Task 2's `profile_problems`, `parse_profile_cwd`;
  Task 4's `RowId`.
- Produces (`pub(crate)`):
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] enum ProfileText { Name, Icon, Command, Folder }`.
  - `fn profile_text(which: ProfileText, p: &Profile) -> String`: Command joins the words, and `None` gives `""`. Icon
    `None` gives `""`. Folder gives the `Fixed` path, or `""` for `Current`.
  - `fn apply_text(which: ProfileText, text: &str, s: &Settings, i: usize) -> Result<Profile, String>`: profile `i`
    of `s` with `text` applied, accepted only when `s` with it has no `profile_problems`; else the first message. A
    blank Icon is `None`. A blank Command is `None`. Folder goes through `parse_profile_cwd`, and a `Current` result
    is refused as `invalid cwd` (the path field only holds paths).
  - `EnvRows`, made from a map, with `fn add(&mut self)`, `fn remove(&mut self, n: usize)`, `fn edit(&mut self, n: usize,
    name: bool, text: String, s: &Settings, i: usize) -> Option<BTreeMap<String, String>>` (the new map when every
    row is valid and the candidate has no problem), `fn problem(&self) -> Option<&str>`, `fn bad_rows(&self) -> &[usize]`,
    and `fn follow(&mut self, env: &BTreeMap<String, String>)` (rebuilt from the map only while no row has a problem).
  - `ProfileFields` (`Default`), with `fn text(&mut self, id: RowId, which: ProfileText, p: &Profile) -> &mut FieldText`
    (creates the field, or follows `p`), `fn env(&mut self, id: RowId, p: &Profile) -> &mut EnvRows`,
    `fn retain(&mut self, keep: impl Fn(RowId) -> bool)`, and `fn first_problem(&self) -> Option<RowId>`.

- [ ] **Step 1: Write the failing tests** in the module. The state is `Settings::default()` with `profiles` set to
      `BASE` (Task 4):
  - `texts_show_the_profile`: command `["ssh","my box"]` shows `ssh 'my box'`; `Fixed("~/notes")` shows `~/notes`.
  - `a_duplicate_name_gives_the_loader_message`: Shell (index 0) to `Notes` is `Err` containing
    `duplicate profile name "Notes"`. `Notes` to `Notes` is `Ok`.
  - `icon_and_name_limits`: icon `abcde` is `Err` containing `longer than 4 characters`. `日本語字` is `Ok`. A
    65-character name is `Err` containing `1 to 64`.
  - `blank_icon_and_command_are_none`; `an_empty_program_is_refused` (`''` gives `command must name a program`).
  - `folder_takes_paths_only`: `relative` and `current` are `Err` containing `invalid cwd`. `~`, `~/x` and `/srv` are `Ok`.
  - `env_rows`: `add` makes an empty-name row: `problem()` contains `env name ""`, and `bad_rows() == [1]` over
    `{A = "1"}`. Naming it `A` gives `env name "A" is set twice`. Naming it `B` with value `2` gives
    `Some({A: 1, B: 2})`. `remove(0)` gives `Some({B: 2})`. A NUL in a value is refused.
  - `env_rows_keep_their_order`: rows `Z`, then `A`, stay in that order while edited.
  - `a_text_with_a_problem_survives_a_reload` and `a_valid_text_follows_a_reload`, as plan 3's `FieldText` tests do,
    through `ProfileFields::text`.
- [ ] **Step 2:** Run `cargo test -p jetty-ui settings_dialog::profile_fields`. Expected: it fails to compile.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test -p jetty-ui settings_dialog::` and `cargo test -p jetty-ui layering`. Expected: all
      pass.
- [ ] **Step 5:** Commit `feat(jetty-ui): a profile's typed fields in the settings dialog`.

## Task 6: The Profiles list and its navigation (`jetty-config`, `jetty-ui`)

**Files:**
- Create: `crates/jetty-ui/src/app/settings_dialog/profiles_page.rs` (the list and the page frame of a profile; Task 7
  adds the fields), `crates/jetty-ui/src/app/settings_dialog/tests/profiles.rs`.
- Modify: `crates/jetty-ui/src/app/settings_dialog.rs` (`SettingsDialog` gains `profile_page: Option<RowId>` and
  `profile_fields: ProfileFields`; a category pick or a search clears `profile_page`; `on_settings_loaded` drops
  fields and `profile_page` for rows gone), `app/settings_dialog/page.rs` (the old `profiles_page` and the Profiles
  `page_note` go), `app/settings_dialog/draw.rs` (the profiles the dialog gets are `d.draft.profiles().list()`, so
  the Terminal page's Default profile drop-down lists the draft's names),
  `crates/jetty-config/src/schema/catalogue.rs` (Profiles' `search_terms`), the old test
  `profiles_page_lists_profiles_read_only` (removed: the new file covers it), `docs/user/settings.md`,
  `docs/engineering/standards.md` §4.

**Interfaces:**
- Consumes: Task 4 (`Draft` profile methods, `shortcut_texts`, `notes`, `is_marked`), plan 3's `join_command`, plan 4's
  `has_error_in` and the read-only line.
- Produces: `pub(super) fn profiles_page(ui: &mut Ui, d: &mut SettingsDialog, read_only: bool, chrome: &ChromeColors) -> PageOut`,
  where `PageOut` is whatever plan 4's `pane` returns (an edit, Open config.toml). It draws the list, or the page of
  `d.profile_page`.
- **Requirement.** Each list row shows, on one line each and cut with "…": the dot, the icon, the name, the command
  (`join_command`) or `Your shell`, the shortcut text, then ↑ ↓ `Duplicate` ×. Rows come in the draft's order. Clicking
  the name or command opens the profile's page. `+ Add profile` is under the list. The draft's notes are above the
  list. While `has_error_in(errors, "profiles")`, the read-only line and `Open config.toml` are above the list, and
  every control is disabled (the rows still open their pages, read-only).

- [ ] **Step 1: Write the failing tests** in `tests/profiles.rs`. The state comes from `dialog_with(settings, |d|
      d.category = Category::Profiles)`, with `BASE` as profiles, plus `show_dialog`, `text`, `click` and
      `pane_texts`. Saves use `saving_app`, `click_button`, `closes` and `read_back`. Errors come from a reload as in
      `a_reload_with_errors_applies_the_rest_and_keeps_the_banner`, keyed `profiles`. The live connection is built as
      `open_config_sends_a_new_tab_launch` builds it. Plan 3's `button_on_row` finds a row's button.
  - `the_list_shows_each_profile_in_order`: `Shell`, `Notes` and `Box` are drawn top to bottom, with `Your shell`,
    `nvim notes.md`, `ssh 'my box'`, `Automatic (Ctrl+Shift+1)`, `Ctrl+Shift+K`, `Automatic (Ctrl+Shift+3)` and
    `+ Add profile`. `Profiles are edited in config.toml.` is never drawn.
  - `moving_a_profile_moves_its_automatic_shortcut`: ↓ on Shell gives the order Notes, Shell, Box, with Shell's text
    `Automatic (Ctrl+Shift+2)` and dots on the first two rows. Nothing previews: `app.settings.get().profiles` is
    unchanged.
  - `delete_and_duplicate`: × on Box removes it. `Duplicate` on Notes draws `Notes copy` below Notes. With one
    profile, × does nothing and the draft stays clean.
  - `deleting_the_default_profile_clears_the_default_profile_row`: with `default_profile = "Notes"`, × on Notes, then the
    Terminal page shows the Default profile row as `First profile`, with its dot.
  - `add_opens_the_new_profile_s_page`: `+ Add profile` draws `‹ Profiles` and `New profile`. Clicking `‹ Profiles`
    shows the list, with `New profile` last. The Terminal page's Default profile drop-down offers `New profile`.
  - `a_sidebar_pick_leaves_the_profile_s_page`.
  - `a_profiles_error_makes_the_list_read_only`: the line is drawn. Clicks on ×, ↓, `Duplicate` and `+ Add profile`
    leave the draft clean. `Open config.toml` sends the same `Launch` as the footer's.
  - `a_reload_that_removes_the_open_profile_returns_to_the_list`: open Box's page, then reload a file without Box. The
    list is drawn. With Box edited first, its page stays open.
  - `a_reload_clash_shows_its_note`: Task 4's clash case through `on_settings_loaded`. The note is drawn above the list.
  - `the_search_finds_the_profiles_page`: `profile` and `launch` show the `Profiles` heading and `Open the Profiles
    page`; `profile` also finds Default profile. Clicking the link shows the list.
  - `built_ins_show_and_one_edit_writes_them_all`: `saving_app` with `"[font]\nsize_px = 15.0\n"`. The list shows
    `Shell` and `Claude Code here`. ↓ on Shell, then Save, then `closes`. The file starts `"[font]\nsize_px = 15.0\n"`,
    and `read_back` gives the profiles `[Claude Code here, Shell]`.
- [ ] **Step 2:** Run `cargo test -p jetty-ui settings_dialog::tests::profiles`. Expected: the new tests fail.
- [ ] **Step 3:** Implement per the Requirement. Use plan 3's `list_rows` if its cell callback can hold the row's
      contents. Otherwise draw the rows here with the same look, and record the ruling.
- [ ] **Step 4:** Docs.
  - In `docs/user/settings.md` "The Settings dialog", add a paragraph on the Profiles page: the list and its order
    (the menus' order), Add, Duplicate, Delete (never the last), and ↑ ↓ moving the automatic Ctrl+Shift+N shortcuts.
    Say that the built-ins show while the file has no `[[profiles]]`, and that the first edit writes the whole list.
    Say that renaming or deleting the default profile updates `default_profile`, that the page is read-only while
    `[[profiles]]` has an error, and that a reload keeps a profile you edited (matched by name) while the rest follow
    the file.
  - Change the file-only sentence so that `[[profiles]]` leaves it. If nothing is left, it becomes "The dialog edits
    every setting in this file."
  - Under `## [[profiles]]`, add "Settings > Profiles edits it."
  - In standards §4, the catalogue bullet: `[[profiles]]` is edited on the hand-drawn Profiles page and saved through
    one `SettingValue::Profiles` edit, which `jetty-config` writes in place or as new tables. Its checks are
    `profile_problems`, the loader's own rules.
- [ ] **Step 5:** Run `cargo test -p jetty-config`, `cargo test -p jetty-ui` and `cargo test -p jetty-ui layering`.
      Expected: all pass. Record the counts.
- [ ] **Step 6:** Commit `feat(jetty-ui): the Settings dialog's Profiles page lists and orders profiles`.

## Task 7: A profile's page: its fields (`jetty-ui`)

**Files:**
- Modify: `app/settings_dialog/profiles_page.rs` (or a new `app/settings_dialog/profile_page.rs` if the file passes
  ~400 lines); `app/settings_dialog/draw.rs` and `save.rs` (Save is gated on `profile_fields.first_problem()` as on
  plan 3's fields, and `save_settings` refuses too); `app/settings_dialog/controls.rs` (plan 3's `segmented` becomes
  `pub(super)` if it is not already); `crates/jetty-ui/src/chrome.rs` (the glyph test); `tests/profiles.rs`;
  `docs/user/settings.md`.

**Interfaces:**
- Consumes: Task 5 (`ProfileFields`, `apply_text`, `EnvRows`), Task 4 (`Draft::set_profile`), plan 3 (`text_field`,
  `field_message`, `drop_down`, `segmented`), Task 2 (`KNOWN_AGENTS`).
- **Requirement.** Below the heading, in this order, each a row as the catalogue's rows are (dot, label, hint,
  control):
  - Name, Icon, Command: `text_field`s through `apply_text`.
  - Starts in: `segmented` with a path `text_field` under it.
  - Environment: one row per variable (a name field, a value field, ×), then `+ Add variable`, then one message area
    for the block. A bad row's fields get the error border.
  - Shortcut: left to Task 8. This task reserves its space and draws its current text, disabled.
  - Agent: a `drop_down`.
  - A split starts: `segmented`, with "The same profile" disabled while an agent is set.
  - Each valid change is one `Draft::set_profile`. While read-only (Task 6), every control is disabled.

- [ ] **Step 1: Write the failing tests** (state as Task 6, on Notes' page: `icon = "N"`, `cwd = "~/notes"`,
      `env = { EDITOR = "nvim", "A B" = "x y" }`; typing as plan 3's `typing_a_shell_command_edits_the_draft_as_words`):
  - `the_page_shows_every_field`: `‹ Profiles`, `Notes`, `N`, `nvim notes.md`, `A folder` selected with `~/notes`, both
    variables in that order, `Ctrl+Shift+K`, `None` and `Automatic` are drawn.
  - `typing_a_name_renames_the_profile_and_the_heading`: typing `Work` makes the list name `Work` and the heading
    `Work`. With `default_profile = "Notes"`, the draft's `default_profile` is `Work`.
  - `a_duplicate_name_is_refused_and_moves_nothing`: on Shell's page, record the `Icon` label's rect, then type
    `Notes`. The message containing `duplicate profile name "Notes"` is drawn, the rect is unchanged, and the draft
    is clean. Save does nothing, and its hover is `Profile "Shell" has an error: fix it to save`. Clearing the field
    and typing `Sh` brings the message area back to empty, with the rect still unchanged.
  - `the_field_checks_reach_the_page`: icon `abcde`, command `''` and folder `relative` each draw their message
    (Task 5's words) and leave the draft clean. Command `ssh 'my box'` gives `["ssh","my box"]`.
  - `starts_in_switches_and_keeps_the_path_row`: `This terminal's folder` gives `Current`, with the path field drawn
    disabled at the same rect. `A folder` gives `Fixed("~")`.
  - `environment_rows_on_the_page`: `+ Add variable`, then `FOO` and `1`, gives `EDITOR`, `A B` and `FOO` in that
    order, and the draft env has three. × on `A B` removes it. While the new row is unnamed, Save is disabled.
  - `agent_and_split_exclude_each_other`: picking Claude Code makes a click on `The same profile` do nothing. With
    `split = "duplicate"` and no agent, the drop-down's `Claude Code` entry is disabled.
  - `an_unknown_agent_is_shown_and_kept`: `agent = "my-agent"` draws `my-agent`, and the draft is clean. Picking
    `None`, then `my-agent` again, leaves it clean.
  - `save_edits_a_profile_in_place`: `saving_app` with Task 3's `TWO` text. Change Notes' icon and command, Save,
    then `closes`. The file differs from `TWO` only in those two lines.
  - `chrome_glyphs_render_with_jetty_fonts` (`chrome.rs`) adds `"‹ Profiles"`, `"↑"`, `"↓"` and `"+ Add variable"`. If
    it passes at once, record that it is a guard. If it fails, pick glyphs the font has, and record the ruling.
- [ ] **Step 2:** Run `cargo test -p jetty-ui settings_dialog::tests::profiles`. Expected: the new tests fail.
- [ ] **Step 3:** Implement per the Requirement and the decisions table.
- [ ] **Step 4:** Docs. In `docs/user/settings.md`, cover a profile's page: each field, "blank runs your shell",
      Starts in, environment rows, Agent (an id Jetty doesn't list is shown as is), and A split starts ("The same
      profile" is not offered with an agent). Each field shows the file's own error message, and Save waits. Then the
      Save rule: an edited profile changes only its changed lines; adding, deleting, duplicating or moving a profile
      rewrites the `[[profiles]]` tables where they were, and comments inside them are lost (the comment above the
      first one stays).
- [ ] **Step 5:** Run `cargo test -p jetty-ui` and `layering`, and check `wc -l` on the files this task touched.
      Expected: all pass. Record the counts.
- [ ] **Step 6:** Commit `feat(jetty-ui): edit a profile's fields in the Settings dialog`.

## Task 8: A profile's Shortcut field (`jetty-ui`)

**Files:** Modify `app/settings_dialog/profiles_page.rs` (or `profile_page.rs`), `tests/profiles.rs`,
`docs/user/settings.md`, `docs/user/keyboard.md`.

**Interfaces:**
- Consumes: plan 4's `chord_button`, `ChordRecorder`, `question_line`, `check_chord`, `ShortcutOwner::Profile(i)`,
  `ShortcutDraft::set`; Task 4's `Draft::set_profile` and `shortcut_texts`.
- **Requirement.** The field is `chord_button` with owner `Profile(i)`. It shows the profile's text from
  `shortcut_texts`. A press reads as on the Shortcuts page:
  - `Free` sets the shortcut (spelled with `chord_spelling`).
  - `Taken` asks `<Chord> already does <name>. Use it here instead?` (Replace or Cancel). Replace sets it here, and
    the other owner becomes None (an action) or Automatic (a profile), in one draft change.
  - `Refused` shows the loader's message and keeps recording.
  - Backspace (`Clear`) sets Automatic. Escape cancels the recording only.
  - All of these draw in the reserved space under the row.
  - While `has_error_in` finds `keys` or `profiles`, nothing records, and the hint line reads `Not editable while [keys]
    has an error` (for `keys`).

- [ ] **Step 1: Write the failing tests** (state as Task 7; presses through `crate::test_events::press_with`, as plan
      4's `tests/shortcuts.rs` does):
  - `recording_a_free_chord_sets_the_shortcut`: Ctrl+Alt+N gives `shortcut == Some("ctrl+alt+n")`, and the list draws
    `Ctrl+Alt+N`.
  - `backspace_sets_automatic`: on Notes, Backspace gives `None`, and the field draws `Automatic (Ctrl+Shift+2)`.
  - `an_action_s_chord_asks_and_replace_frees_it`: Ctrl+Shift+T gives the question
    `Ctrl+Shift+T already does New Tab. Use it here instead?`. Replace gives Notes the chord and New Tab `None`. In
    a `saving_app`, after Save and `closes`, the file loads clean with `new_tab = "none"` and Notes'
    `shortcut = "ctrl+shift+t"`. Cancel leaves the draft clean.
  - `another_profile_s_chord_makes_it_automatic`: Box takes `Ctrl+Shift+K`. After Replace, Notes is Automatic and Box
    holds it.
  - `a_menu_chord_is_refused_and_keeps_recording`: Alt+T draws the loader's menu-chord message, no Replace button,
    and `Press a key…`.
  - `recording_moves_nothing`: the `Agent` label's rect is the same through recording, a refusal, the question and
    Cancel.
  - `the_shortcut_is_read_only_while_keys_has_an_error`: a reload error keyed `keys`. A click on the chord draws no
    `Press a key…`, and the hint is drawn. Typing in Name still edits.
- [ ] **Step 2:** Run `cargo test -p jetty-ui settings_dialog::tests::profiles`. Expected: the new tests fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Docs. In `docs/user/settings.md`, cover the Shortcut field: recording, Backspace for Automatic, the
      question, and "Automatic (none free)". In `docs/user/keyboard.md`, add to the profile-shortcut paragraph near
      "Ctrl+Shift+1 ... Ctrl+Shift+9": "or on its page in Settings > Profiles".
- [ ] **Step 5:** Run `cargo test -p jetty-ui` and `layering`. Expected: all pass. Record the counts.
- [ ] **Step 6:** Commit `feat(jetty-ui): record a profile's shortcut in Settings`.

## Task 9: Close: rebase, gate, land, retire the plan and the spec

- [ ] Look for plans that touched the same files (`git log --oneline HEAD..main -- crates/jetty-config/src/schema crates/jetty-ui/src/settings_dialog crates/jetty-ui/src/app/settings_dialog docs/user docs/engineering/standards.md`).
      Then run `git tag backup/settings-profiles-editor-pre-rebase HEAD` and
      `git -c rerere.enabled=false rebase main`. Re-read each file both sides changed. Rebuild.
- [ ] Run `scripts/check.sh`. Record "Passed: N, Failed: 0" for the script tests and for cargo, and the `jetty-config`
      and `jetty-ui` counts beside Task 1's.
- [ ] Run the done-when checks and record their output:
      `git grep -n 'Profiles are edited in config.toml\|fn page_note' crates/jetty-ui` (no Profiles note);
      `git grep -n 'stay in the file\|edited in the file only' docs/user` (no file-only key is left);
      `git grep -n 'in_profile' crates` (gone, or kept per the Task 4 ruling).
- [ ] File an issue for each item the ledger deferred. Preview the text with the owner first, with a plain sentence
      title.
- [ ] Write `## Ledger of rulings` into this file and commit it (`docs(plans): the profiles editor's ledger of rulings`).
- [ ] Land: `scripts/land.sh` from the worktree. Record the sha from `land: LANDED <sha> on main`. Check it with
      `git merge-base --is-ancestor <sha> main`.
- [ ] Retire this plan in the same session (`docs/rules/process/specs-and-plans.md`, "Retiring"), walking it section
      by section:
  - What shipped is in its homes: `docs/user/settings.md`, `docs/user/keyboard.md`, standards §4, and the module
    docs of `profile_check.rs`, `profiles/write.rs`, `settings_dialog/profiles.rs` and `profile_fields.rs`. Grep each
    for a distinctive run of text.
  - Each ruling that narrowed a decision goes into the matching user doc or module doc.
  - Bring the owner, once, the boundaries this plan set without a ruling (the decisions table), each with what Jetty
    does, where it fails, and the recommendation.
  - De-link: `git grep -n 2026-12-13-settings-profiles-editor`. Delete the file. Commit
    `docs(plans): retire the settings profiles editor plan`, naming the file and the sha that holds its last version.
- [ ] **Retire the spec only once all five of its plans have landed.** Check each of
      `2026-12-13-workspace-end-switches.md`, `2026-12-13-tab-bar-and-menu-bar.md`,
      `2026-12-13-settings-small-editors.md`, `2026-12-13-settings-shortcuts-page.md` and this plan with
      `git log --diff-filter=D --oneline main -- docs/superpowers/plans/<file>` (retired means landed, since a plan
      retires only after it lands). If one has not landed, leave the spec, and say so in the report. Otherwise, walk
      `docs/superpowers/specs/2026-12-13-tabs-menus-and-full-settings-design.md` section by section, opening each
      destination:
  - **Goals and The design (items 1 to 7):** what shipped is in `docs/user/`, the standards and the module docs. For
    each item, grep its home. Where a later plan's ledger narrowed a decision, record what shipped.
  - **Non-goals:** "more than one chord per action" and "editing colour schemes beyond picking one". Ask the owner
    whether each is a "never" (a Rejected line in the product spec) or a "not now" (one issue each). "Changing what
    End Workspace, Quit, or a window in plain window mode do" is a scope boundary: it goes with the document.
  - **Anti-goals:** each becomes a rule in standards §4 (the dialog never holds a clash, and a Save never fails on
    one it let through; untouched `config.toml` text is kept) or is already the UI rule ("nothing moves on a key
    press"). Grep for it before adding.
  - **Approaches:** item 7's chosen design (the core reports, the router decides) goes into the module docs that plan
    1 wrote, or into an ADR if plan 1 did not record it. Check with `git grep -n 'retire_if_empty' docs crates/jetty-core/src/lifecycle.rs`.
  - **Left to the builder** and the "My call" items: what shipped, from each plan's ledger, in the user docs.
  - Deferred or gated items: one issue each, with its condition.
  - Look for agent memory notes about this effort (for example, the note that config-only feedback waits for a
    settings menu). Bring them to the owner, since the dialog now edits every key.
  - De-link: `git grep -n 2026-12-13-tabs-menus-and-full-settings-design`. Turn each live hit into the rule it relied
    on. Records stay as written. Delete the spec. Commit `docs(specs): retire the tabs, menus and full settings spec`,
    naming the file and the sha that holds its last version. Read each destination back, and `gh issue view` each
    issue filed.
- [ ] Land the retirement commits with `scripts/land.sh` (docs only), and record the sha.
- [ ] Remove the worktree and the branch: `git -C ~/Solutions/jetty worktree remove ~/Solutions/jetty-settings-profiles-editor`,
      then `git -C ~/Solutions/jetty branch -d plan/settings-profiles-editor` (no `--force`). Re-read `git status` in
      the primary clone.

## Ledger of rulings

Executed 2026-12-13/14 in `plan/settings-profiles-editor`, subagent-driven, one review per task, a final whole-branch
review, one fix wave and one follow-up round. Plans 1–4 had landed (plan 4 retired mid-run, 3b5657b9). Each line: the
ruling, why, and what it costs if wrong.

**Pre-flight (Task 1).** Baseline gate at `d69e644f`: cargo Passed 5876, Failed 0; script tests Passed 236, Failed 0.
`--list`: jetty-config 239, jetty-ui 1859. Every plan-3/plan-4 name landed, except as ruled below. toml_edit 0.25.21:
`Table::set_position(Option<isize>)`; array-of-tables elements are `Table`s. Server package: `jetty-server-app`.

- P1: the writer's "file's list" is the file's `profiles` table names, or the built-ins' names when the file has none.
  Same `was` names in order and no change: the text is unchanged; same names with changes: in place (or the whole
  list for the built-ins); anything else: a rewrite. The Task 3 requirement and its built-ins test disagreed (a
  reorder's writes each have `was == now`). Cost: one branch in `write.rs`.
- P2: a Replace that takes another owner's chord is one `Draft` call (`set_profile_freeing`, `set_shortcut_freeing`),
  one revision step. Cost: none.
- P3: rebased onto `main` after Task 5, not only at the close: main had changed `Draft::rebase` (`LockedBy`) and
  `on_settings_loaded`, which Tasks 6–8 build on. Cost: one extra rebase.
- P4 → P5 → P8: a file error in `[keys]`, `[[profiles]]` or `[menus]` locks the Profiles page (list and every field),
  the Shortcuts page, and the Menu shortcut keys and Default profile rows; the reload undoes every unsaved profile
  edit and a `default_profile` edit, with notes. The writer re-parses a broken table as its defaults and checks
  `[[profiles]]` against `[keys]` and `[menus]`, so any profile edit could fail to save. Cost: no profile edits while
  any of the three tables is broken, and a typo there undoes unsaved profile edits.
- P6: a lock also drops a `default_profile` edit; the Default profile row is read-only while locked. Cost: no default
  change while a table is broken.
- P7: no separate `Not editable while [keys] has an error` hint on the Shortcut field: the page's read-only line names
  the table. Cost: none.
- P9: beyond the single fix wave, one follow-up round settled `default_profile` (the file's value if the draft's list
  has it, else no key, with a note) before judging reload clashes and after each undo. A dangling default hid
  menu-chord clashes (`Settings::problems` reports only the first whole-file pair), so Save could still fail. Cost:
  one round.
- R1: `ListOp` is `Up | Down | Remove` (no Duplicate) and `list_rows`' cell has no index or click, so the profile rows
  are drawn on the page in `list_rows`' look, with its `list_button`. Cost: a second row drawer.
- R2: `FieldTexts::first_problem` returns a catalogue `Entry`; Save waits on it or on
  `ProfileFields::first_problem(list order)`, through one `SettingsDialog::field_problem`. Cost: none.
- R3, R5, R6, R8 (landed-code shapes): `ShortcutDraft.automatic` moved into `ProfilesDraft`; `RowCtx.profiles`
  removed (the Default profile drop-down reads the draft's list); `profiles_page` returns `PaneOutcome`; `put_back`
  restores the whole profile list after a failed Save. Cost: none.
- Task 3: in-place matches tables by place (P1 guarantees names); an empty write list is refused (an empty array of
  tables writes no text, so the file would load the built-ins); emptying `env` removes the `env` key, a hand-written
  `[profiles.env]` header included; a new list in a file with none goes after the file's last table.
  `a_root_table_or_array_of_tables_is_not_removed_or_replaced` now accepts `Profiles` for both forms of `profiles`.
  Cost: an empty `[profiles.env]` and its comment go with the last variable.
- Task 4: `SettingEdit::in_profile`, its `profile` field, `PROFILE_SHORTCUT_KEY` and `set_profile_shortcut` were
  removed (no caller once `ProfilesDraft` owned profile shortcuts); `SettingEdit::profiles(writes)` was added. An
  edited profile the file removes now stays, as an added profile. Plan 4's `make_automatic_is_a_profile_edit` became
  `a_replace_on_the_shortcuts_page_is_a_profile_edit`, in `settings_dialog/shortcuts/tests.rs`. A reload clash on a
  profile the file added undoes the edited row whose undo clears it, not the first edited row. Cost: none.
- Task 5: `ProfileFields::edit` is the one typing call (it keeps typed text as typed: `ssh `); `EnvRows::remove`
  takes the settings and returns the checked map; `first_problem` takes the list order. Cost: none.
- Task 6: `profiles_page` takes `Option<LockedBy>`; the lock rule moved from `MenuKeys` to `RowCtx::locks`;
  `controls.rs`' number controls moved to `numbers.rs`, `LockedBy` to `locked.rs`, the draft's rebase to
  `draft/rebase.rs`. Profiles' search terms: `profile`, `launch`. Cost: none.
- Task 7: the plan's fixture order `EDITOR, A B` cannot occur (`env` is a map; a file's variables show sorted, the
  user's own rows keep their order). A split starts' three choices (~320pt) sit under its label, the control column
  being 300pt. Each row keeps every unlisted agent id it has shown while the dialog is open. Cost: a layout the owner
  may want changed.
- Task 8: the Shortcut row's space is the tallest question it can ask, laid out over every action and every other
  profile (cached by names, place, width and font). A refusal is cut to two lines, the rest on hover. Cost: ~80
  layouts per frame while the window is being resized with a profile page open.
- Notes: a reload replaces the profile notes when the read or the lock differs from the last; a field edit keeps them
  (clearing them on a key press would move the fields); a profile's page shows its own. A reload that would empty the
  list gives the file's list back, with a note per undone change. Cost: a note stays until the next different reload
  or a list action.

**Closing.** Rebased onto `main` once mid-run (P3) and by `scripts/land.sh` at the end. Gate at `68fdb831`
(`scripts/check.sh`): cargo Passed 6049, Failed 0; script tests Passed 236, Failed 0; deny ok. `--list`-equivalent
counts: jetty-config 251 (from 239), jetty-ui 1956 (from 1859). Done-when greps: no Profiles note in `jetty-ui`
(one test asserts it is not drawn); no file-only key in `docs/user`; `in_profile` gone. Deferred, filed: #585
(`parse_profile_cwd`'s error type), #586 (repeated code), #587 (the env row border), #588 (per-frame work), #589 (a
stale field message), #590 (a locked reload closes a profile's page).

**Left to the owner** (boundaries set without a ruling of theirs):
- A split starts' choices under the label (Task 7).
- "+ Add variable" shows the empty-name message at once and Save waits until the row is named or removed.
- A deliberate "First profile" pick is dropped by a reload that gives the file's list back.
- Rulings P5, P8 and P9 (a broken `[keys]` or `[menus]` locks the Profiles page; one round past the single fix wave).
