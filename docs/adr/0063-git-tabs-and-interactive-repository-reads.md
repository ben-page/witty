# 0063. Git tabs and interactive repository reads

- Status: Accepted
- Date: 2026-12-18
- Deciders: Codex session, following the workspace Git plan

## Context

Reviewing an agent's checkout needs a stable worktree even if the agent changes folders or exits.
Linked worktrees share refs and objects while each has its own HEAD, index and edits. Witty already
finds the Git context of a terminal. Reading a diff has a different trust and performance cost from
discovering its branch. A checkout can be large, a mount can stall and Git may invoke configured
programs while inspecting working files.

## Decision

### A workspace owns one ordered list

Each live tab has one ID, optional custom title and one of two contents. A terminal tab owns a
nonempty layout and a focused leaf. A Git tab owns a candidate folder or a picker, an optional
return terminal and a page. The workspace owns selection and movement. The window owns the search,
selection, pane sizes and current results. A change of focus can leave no terminal keyboard target.
Scratch keeps its own input rules.

Up to 128 Git tabs fit alongside the 1,024 terminal limit per workspace. A Git tab consumes no
terminal, session, saved command, PTY, keeper entry or screen. Counting a Git tab as one Overview
entry bounds a view even when every workspace contains only Git tabs. An Overview tab with no
terminal entries represents a Git tab. A partially emitted terminal tab always has at least one
terminal. A detached Git-only layout can be saved and the idle server can exit.

Wire version 36 carries both contents and adds the interactive read messages. Handshake compatibility
rules stay in force. Saved layouts advance to version 5. Existing tree and focused-index fields
still decode as terminal contents. A Git entry saves its folder and page. Its source terminal is
a live hint. Neither the saved layout nor an upgrade grants access to a repository.

Wire version 37 adds in-place worktree navigation, repository lists and selection of a reference
by row. These additions leave the layout format unchanged.

### Approval applies to one attached view

The server resolves a terminal hint only within the requesting workspace. An OSC 7 remote folder
cannot choose a local worktree. The user sees the candidate absolute path and approves that path
in the active tab. Git continues to enforce its ownership checks. The reader resolves the root,
the worktree-specific Git directory and the common directory. It records their canonical paths
and filesystem identities along with the worktree's `.git` entry. A later read checks that pin
before Git runs, checks Git's resolution and verifies the directories again before returning.
A changed identity requires approval again. These checks detect replacement between reads.
They cannot make a sequence of Git commands atomic against a concurrent rename.

The router checks the window's attachment, workspace, active tab and request ID. A snapshot's
request ID is the generation of its rows. A preview selects a row and comparison from that
generation. The [Git operation markers](https://git-scm.com/docs/gitrevisions) for a paused
merge, rebase, cherry-pick or revert are read in the worktree-specific Git directory.
Paths remain exact bytes and object IDs remain full-length on the server. The client
gets escaped labels. That distinction matters for names containing newlines, invalid UTF-8 or
pathspec syntax. A private Git reply goes only to the requesting window. Moving or closing the tab
or losing the connection drops approval. Switching away inside a workspace drops the active rows
and cancels the pending read, retaining the pin for a return.

A sidebar switch keeps the tab ID and chosen page. It replaces the folder, cancels any pending
read and discards the old rows, patch and branch label. Only the most recent eight approved
path spellings in this attached tab can reuse a pin. A worktree must be in the active board's
list and still present. Before approving the new path, the user can also return to the last
approved one. A separate tab starts without pins, even when it points to the same checkout.

Reference names and remote names are labels. The server keeps the resolved commit ID by row
so a preview cannot change targets when a branch moves. Submodule folders are candidates
from the indexed `.gitmodules` blob, with config includes disabled. No remote URL is sent,
and listing a folder never approves it.

### Process and scheduling boundaries

`witty-core::git` defines the reader port and value types. `witty-git` implements the port with
the installed Git executable. The server app composes them. This supplements
[ADR 0060](0060-server-threads-and-who-takes-the-terminal-lock.md) with two interactive read workers.
They have no terminal handles or locks. Automatic terminal context discovery keeps its own host,
permissions and queue. The router neither runs Git nor waits for a child.

One pending read per window and eight slots overall cover queued work, worker execution and
completed replies waiting in the router. Each query has a ten-second budget across its subprocesses.
Cancellation, the output limit and deadlines stop the child process group and reap the direct child.
The router applies its own twelve-second deadline if a filesystem call stalls. If a window switches
away and back before receiving the intervening workspace update, it can miss a cancellation. After
fifteen seconds the window retires the pending request, ignores any late reply and offers a retry.
An unanswered approval grants no access.

On shutdown, including the upgrade path that deliberately skips router destructors, the server
cancels pending jobs and gives the workers up to 500 ms to finish reaping their children. That
deadline cannot release a worker blocked in the kernel. Excess requests receive a retryable error.

Commands use fixed argument lists, literal pathspecs and bounded output. Background reads disable
optional locks, pagers, hooks, external diffs, text conversion, lazy object fetching and Git prompts.
They do not bypass `safe.directory`. Git configuration can still run programs such as clean filters.
Approval remains necessary. Diagnostics omit command output, file contents and credentials.

## Alternatives considered

- A window-local panel would lose the tab on detach, movement and upgrade. A dummy terminal would
  distort session counts and route input to a process the user never started.
- Extending the terminal context probe to read history and patches would let a slow review block
  unrelated branch labels and run configured Git behavior without explicit approval.
- Embedding another Git implementation would need independent configuration and worktree semantics.
  Reconsider a specific read if measurements show that processes cannot meet responsiveness goals.
- Recursive watchers can exceed per-user limits on large worktrees. The first checkpoint refreshes
  on demand, on focus and periodically while visible. This costs repeated local reads and can show
  a change several seconds late. Revisit event coalescing with measurements of large checkouts.

## Consequences

The first checkpoint is local and read-only. Snapshot rows and patch bodies have separate limits.
A reader sees a sample of a changing repository. A write must revalidate its base independently.
Future operations that change shared refs need coordination by common directory, durable outcomes
and explicit handling of interruption and prompts. The read worker pool grants no write authority.
