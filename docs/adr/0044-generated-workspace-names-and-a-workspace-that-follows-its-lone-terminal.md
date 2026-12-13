# 0044. Generated workspace names, and a workspace that follows its lone terminal between repos

- Status: Accepted
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
New workspaces were named `workspace-1`, `workspace-2`, …; the owner asked for readable names in the UI feedback round
(2026-12-09). ADR-0028 had a workspace adopt its lone terminal's repo only while it had none: a workspace that adopted
`a` kept `a` and its name after its only terminal moved into `b`, and the terminal got no move offer either (a lone
terminal gets none), so nothing reconciled the two (#370). The owner reversed "at most once" on 2026-12-10. Both
shipped and were recorded as amendments on ADR-0028's status line.

## Decision
This supersedes ADR-0028's adoption sentence as accepted, "A workspace without a repo *adopts* its only terminal's
repo (takes it as its own and, unless the user renamed it, the repo's name, `-2`, `-3`, … when taken) when no other
workspace has that repo", and the `workspace-N` names new workspaces had.

- **A new workspace gets a generated adjective-noun name** (`brave-otter`), unique among the workspaces: a random pair,
  else the first free pair in list order, else a pair with a numeric suffix. The model draws from a seed the server
  passes in, so `jetty-core` stays pure.
- **A repo's workspace takes the repo's name** (`-2`, `-3`, … when taken), whether made for the repo or adopting it;
  a workspace the user renamed keeps its name.
- **Adoption follows a lone terminal.** With auto workspace per repo on, whenever a lone terminal's repo changes, its
  workspace adopts the new repo, replacing any repo it had, unless a workspace (itself included) already has that
  repo. A terminal outside every repo leaves the workspace's repo as it is.

## Alternatives considered
- **`workspace-N`.** Rejected by the owner in the UI feedback round.
- **Adopt once, as ADR-0028 had it.** Leaves a workspace named after a repo its only terminal has left (#370).
- **Drop the repo when the lone terminal leaves every repo.** Rejected: a brief `cd /tmp` would rename the workspace.

## Consequences
- Code: `NameGen::next_free` (`crates/jetty-core/src/lifecycle/names.rs`), seeded through `Model::with_name_seed` by
  the server's `name_seed` (time and process id, `crates/jetty-server/src/router.rs`); `Model::adopt_repo`
  (`crates/jetty-core/src/lifecycle/workspaces.rs`), called by `Router::maybe_adopt` on every repo change of a
  terminal (`crates/jetty-server/src/router/workspaces.rs`).
- Tests: `names_are_two_lowercase_words_joined_by_a_dash`, `names_avoid_taken_names` and
  `names_stay_unique_when_the_lists_are_exhausted` (`names.rs`); `new_workspaces_get_generated_unique_names`
  (`crates/jetty-core/src/lifecycle.rs`); `adopt_repo_follows_a_lone_terminal_into_another_repo`,
  `adopt_repo_keeps_the_repo_when_the_lone_terminal_leaves_every_repo`,
  `adopt_repo_does_not_follow_into_a_repo_with_a_workspace` and `adopt_repo_follows_but_keeps_a_renamed_name`
  (`workspaces.rs`); `lone_terminal_entering_another_repo_takes_its_workspace_along`
  (`crates/jetty-server/tests/auto_workspace.rs`).
- Names differ from one server start to the next. A restored workspace keeps its saved name, unless another
  workspace has it, when it gets a generated one (ADR-0034, `Model::restore`).
