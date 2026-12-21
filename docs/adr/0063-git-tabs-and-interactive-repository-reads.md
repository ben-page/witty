# 0063. Git tabs and interactive repository reads

- Status: Accepted; revised 2026-12-18 (#605); revised 2026-12-18 (Git workspace plan); revised 2026-12-18 (history and local tools); revised 2026-12-19 (brief tab switches); revised 2026-12-20 (#758)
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

Wire version 38 carries history pages, file exploration, comparisons, diff options and checked
editor targets. No history page, review position or editor command is sent in workspace updates
or saved in the layout.

### Approve a repository once on this computer

The server resolves a terminal hint only within the requesting workspace. An OSC 7 remote folder
cannot choose a local worktree. The user checks the absolute path before the first Git read.
Git enforces its ownership checks. After a successful approved snapshot the server records the
chosen spelling, canonical root, worktree Git directory, common directory and optional `.git`
entry. Filesystem identifiers and the creation time of the common directory where available
help detect replacement. Private versioned state in `git-trust.json` is independent of layouts.
A failed save cannot silently grant lasting access. The 16 recent paths are a display limit.

A new tab or a restored path asks the server to recall an approval on a worker. It checks the
saved checkout or verifies a sibling through the [Git repository layout](https://git-scm.com/docs/gitrepository-layout).
A linked worktree's Git file, admin directory under `worktrees`, `commondir` and backlink must
agree with the approved common directory. An unrecognized target returns to the picker before
Git executes there. A clone or submodule needs separate approval. Forget removes the grants for
the common directory. Existing views check the grant again when starting reads and writes.

Each read checks the pin before invoking Git, compares Git's resolution and verifies the
directories again before returning. A discovery ceiling at the real parent, or an explicit
[Git directory](https://git-scm.com/docs/git#Documentation/git.txt---git-dirltpathgt) for a
parent containing a colon, prevents fallback to an enclosing repository. These checks cannot
make a series of external commands atomic against a concurrent rename.

The router checks the window's attachment, workspace, active tab and request ID. A snapshot's
request ID is the generation of its rows. A preview selects a row and comparison from that
generation. The [Git operation markers](https://git-scm.com/docs/gitrevisions) for a paused
merge, rebase, cherry-pick or revert are read in the worktree-specific Git directory.
Paths remain exact bytes and object IDs remain full-length on the server. The client
gets escaped labels. That distinction matters for names containing newlines, invalid UTF-8 or
pathspec syntax. A private Git reply goes only to the requesting window. Switching away cancels
pending reads and makes the snapshot unavailable for commands. A move or disconnect also drops
that window's pins.

Wire version 44 adds a private GitExpired notice identifying the workspace, tab and generation.
For three minutes after switching tabs in one workspace, the server keeps one hidden snapshot
per window, including its listener and row mappings. The client keeps the corresponding view and
diff. A return restores the mappings before the next command. The server releases them on expiry,
eviction by another hidden snapshot or revocation and tells the window which generation to discard.
Closing the tab, changing its checkout or leaving the workspace releases its snapshot immediately.
Keeping the deadline on the server avoids a race between independent client and server timers.

A sidebar switch keeps the tab ID and page. It replaces the folder and discards the old patch
and branch label. Each attached tab can reuse up to eight recent verified pins. A worktree
selection must still match the server's list or a checked return path. Double-click and the
context menu can open an adjacent tab. Its read goes through the same identity checks.

Reference and remote names in the sidebar are labels. The server keeps the resolved commit ID by
row so a preview cannot change targets when a branch moves. Submodule folders come from the indexed
`.gitmodules` blob with includes disabled. Listing them grants no access. The sidebar carries no
remote address. The dedicated remote commands validate addresses before displaying or using them.

### A history page belongs to the snapshot that supplied its tips

History starts from full commit IDs captured with the sidebar, including HEAD. The reader
preserves their labels and carries the outgoing lanes across page boundaries. It can rebuild the
lanes from the same tips after a jump. Filtered lists can skip parents, so they omit graph edges.
Polling compares live refs with the captured tips. When a check or history page reports a change,
the active, focused tab requests a new snapshot at the next allowed check. The current graph stays
on its captured tips until the replacement arrives. Changes during the read schedule one follow-up
check. Interactive reads ignore replacement refs so a replacement
cannot silently change the object behind a previously displayed ID.

The router resolves commit IDs and path handles against the active board and a bounded set of
its replies. A path handle names a publishing request and slot, including the separate source
of a rename. A search can also take a typed literal relative path. That predicate gives no
permission to read an arbitrary working file. The server retains up to 24 recent page mappings
with a 16 MiB accounting budget. An expired selection fails. A refresh drops all old mappings.
The UI keeps up to 12 navigation entries with selectors and discards late replies. A background
thread per window prepares patches on demand. Only the newest waiting patch is retained.

Opening an editor is a separate explicit action on the checked-out file. The server requires
an existing regular file whose canonical path matches the worktree path. The window verifies
the active board and delegates text and desktop checks to the link worker. A terminal editor
starts in the selected worktree only while that board remains active.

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

### Check an active snapshot after filesystem changes

A read worker can start a `notify` listener for a verified checkout. At most eight listeners run
in one server. Each uses nonrecursive watches on up to 64 directories, including the worktree
root, its Git directory, shared refs and a bounded sample of subdirectories. The listener skips
read-only access events, has no terminal handles and sends one wake-up until a new repository
check rearms it. Releasing the snapshot releases the listener. The wire notice names the
workspace, tab and snapshot generation. It never carries a path or a command.

The window coalesces edits, limits automatic checks to at most once a second and holds them
while selecting lines or reviewing an action. The usual five-second resync while visible and
focused covers missed events, unwatched paths and hosts unable to start another listener.

### A confirmation belongs to one operation

Wire version 40 adds approval lookup and revocation, commands, private progress, review and
prompt events, and results. Command messages are independent of terminal input. A window keeps
unsent drafts by workspace, tab and target. Neither authentication answers nor drafts belong
in a layout, a workspace update or a diagnostic. Closing or moving checks for pending work.
The workspace list reports whether a workspace contains a Git tab. When another window requests
a move, it can warn about possible draft loss without learning if someone is editing or what
they wrote. The owner retains a parked workspace's drafts until a move or closure is confirmed.

The server assigns an operation ID. A request names the attached workspace, active tab, snapshot
generation and published selections. The server resolves these to its own exact paths and IDs.
A review contains the target and consequences. Its confirmation references the original request
and operation. It cannot supply another set of arguments. Both review and execution recheck the
checkout, HEAD and relevant inputs. Partial staging uses the original patch and checks selected
changes against the current content. A conflict save, inspection and index update are separate.
Moving or removing a worktree also checks Witty tabs, terminals and agents. Init and clone use
a checked, new destination and a separate reservation queue.

Up to eight operations can wait, run or hold a review. Only one can belong to a tab. Workers
serialize by common Git directory while preparing or applying an action. A review holds a slot
for up to five minutes without holding a worker or locking the repository. Each worker has a
five-minute budget, bounded pipes and a supervised process group. Git owns its locks and can
run configured hooks. There is still a race with a terminal program after the final check.
Witty refreshes after execution, including after failures. It never removes an index lock to retry.

Foreground actions can use a private, single-command askpass channel. A supported Git or OpenSSH
question goes to the initiating window with a one-use challenge. A lost window, unsupported
question or expired two-minute prompt fails closed. Git helpers and signing tools retain their
own configuration.

Wire version 54 replaces the per-tab subscription with server scheduling for approved
repositories. The first snapshot registers each supported remote by common directory identity
and name. The default is to fetch on open, then every five minutes. The private settings
store supports global defaults and a common-directory override. Attached tabs share timers,
even while viewing a terminal. The last departure or revocation stops automatic work.
Workers recheck identity, endpoint and policy, never prompt, and back off after errors.
Only the checked branch mapping can be pruned. Explicit refmaps and disabled tag following
keep local branches and tags out of this operation. No fetch integrates the changes.

Folder commands send a set of status handles. For deletion the server derives the selected
ancestor from the component count and raw paths. It moves the selected folder to Trash when
its entries match the reviewed files and their ancestors exactly. Otherwise it moves only
reviewed files and uses nonrecursive directory removal up to that ancestor.

Wire version 55 adds a separate reviewed Trash request for one untracked nested repository.
The server verifies the current row against the parent Git index and filesystem identity.
The whole directory moves together, including ignored files and its own history. A supervised
desktop Trash helper handles explicit file removals, accepting a conflict deletion and
removing a linked checkout. Git still manages worktree registrations and ref operations.

Push binds one source object and one destination to the advertised old tip using an
[explicit lease](https://git-scm.com/docs/git-push). Ordinary branch updates also check ancestry.
The adapter verifies the destination after a push and reports uncertainty when verification fails.

### History edits and repository tools

Wire version 41 adds bounded replay, recovery and tool selections to the same confirmation
path. The server validates every member of a rewrite against immutable commits and compiles
the sequence. Commit messages stay out of command syntax. Git owns paused rebases and bisects.
Before reset, split or interactive rebase, the adapter records the original tip at
`refs/witty/recovery/<oid>`. Recovery creates a new branch at a reviewed object ID. Neither
recovery refs nor the reflog are a backup of working files.

Wire version 42 adds exact file selections for stashing, patch export, ignore rules and
opening a containing folder. It also adds a pair of published commits as a patch source.
Git records the complete index in a stash even with path restrictions. If a selection
omits staged changes, the worker builds a temporary index from HEAD and the selected
index entries. It checks the live entries again before clearing their staged changes.
Patch export reuses the reviewed bytes and new-file protection of the recovery tools.

The server keeps identity profiles, issue URL templates and external action definitions
in a private, versioned `git-settings.json` keyed by the common directory and its filesystem
identity. A preference grants no access. Each invocation rechecks approval, the saved
definition, executable and selection, and starts a supervised process with separate arguments.
External comparisons receive temporary copies. Git helpers for submodules, LFS, verification
and branch workflows use typed commands. Submodules retain independent repository approvals.

Media decoding and ZIP generation run on workers. Compressed bytes, source dimensions,
decoded previews and archive output have independent bounds. Root ignore and attribute files
stay in their checkout. A reviewed save compares the old contents and guards replacement
with a filesystem stamp.

### Detach, interruption and recovery

A detached review cannot authorize an action. A confirmed command can finish in the server
after the window leaves. An interactive prompt cannot migrate to a second window. The server
keeps up to 32 recent outcomes for reattachment and holds off idle exit or handover while busy.
Cancelling a child does not roll back effects. After interruption the next view reads Git's
current state and offers the applicable recovery actions. No command is replayed automatically.

## Alternatives considered

- A window-local panel would lose the tab on detach, movement and upgrade. A dummy terminal would
  distort session counts and route input to a process the user never started.
- Extending the terminal context probe to read history and patches would let a slow review block
  unrelated branch labels and run configured Git behavior without explicit approval.
- Embedding another Git implementation would need independent configuration and worktree semantics.
  Reconsider a specific read if measurements show that processes cannot meet responsiveness goals.
- Recursive watchers can exceed per-user limits on large worktrees. Unlimited watches would need
  evidence of a benefit over bounded notifications plus focus and periodic resync.

## Consequences

Trust now survives closing every window, moving a tab and restarting the server. Users must be
able to revoke it, and a path with a replacement repository can require approval again. Linked
worktrees share that trust and coordination while keeping separate indexes, selections and drafts.

Snapshots and patches are bounded samples. A helper, hook or another process can change the
repository during review or execution. Witty reports failures and uncertain results, including
partial changes. A server crash can lose the operation report and a window exit loses unsent
drafts. Recording a permanent command journal would require a separate retention and privacy
decision. Git's own state remains the basis for recovery.

## Revisions

### 2026-12-20 · Refresh the active Git tab when refs move (#758)

In **A history page belongs to the snapshot that supplied its tips**, automatic refresh keeps
up with external commits without requiring a click for each change. It replaces the following.

> A change offers a fresh snapshot without
> retargeting the current graph.

### 2026-12-19 · Retain a hidden snapshot for three minutes

A trip to the terminal can outlast several refresh intervals. Retaining one hidden snapshot
per window bounds the number of listeners and cached diffs. The five-second check still
applies only while visible and focused. This replaces the earlier retention period.

> For five seconds after switching tabs in one workspace, the server keeps one hidden snapshot
> per window, including its listener and row mappings.

### 2026-12-19 · Brief tab switches

The snapshot lifetime above replaces the following rule. Hidden listeners coalesce edits
until the next check and refocusing a fresh view keeps the existing polling deadline.

> Switching away drops
> selectable rows and cancels the read. A move or disconnect also drops that window's pins.

> Dropping the active rows releases the listener.

- 2026-12-18 (recorded for #605). In Decision, "A workspace owns one ordered list" and
  "Approval applies to one attached view" gained the wire version 37 rules. Switching worktrees
  keeps the tab and discards the old rows to keep each checkout's approvals separate.
  Wire version 38 added history reads to the first section and added "A history page belongs to
  the snapshot that supplied its tips" so a moving branch cannot silently retarget a review.
  Neither addition replaced text.

### 2026-12-18 · Git workspace plan, daily workflows

The daily workflows require a checked write path, and users chose lasting approval for a repository
and its verified worktrees. This replaces the following parts of the decision and consequences.

> ### Approval applies to one attached view
>
> The server resolves a terminal hint only within the requesting workspace. An OSC 7 remote folder
> cannot choose a local worktree. The user sees the candidate absolute path and approves that path
> in the active tab. Git continues to enforce its ownership checks. The reader resolves the root,
> the worktree-specific Git directory and the common directory. It records their canonical paths
> and filesystem identities along with the worktree's `.git` entry. A later read checks that pin
> before Git runs, checks Git's resolution and verifies the directories again before returning.
> A changed identity requires approval again. These checks detect replacement between reads.
> They cannot make a sequence of Git commands atomic against a concurrent rename.
>
> The router checks the window's attachment, workspace, active tab and request ID. A snapshot's
> request ID is the generation of its rows. A preview selects a row and comparison from that
> generation. The [Git operation markers](https://git-scm.com/docs/gitrevisions) for a paused
> merge, rebase, cherry-pick or revert are read in the worktree-specific Git directory.
> Paths remain exact bytes and object IDs remain full-length on the server. The client
> gets escaped labels. That distinction matters for names containing newlines, invalid UTF-8 or
> pathspec syntax. A private Git reply goes only to the requesting window. Moving or closing the tab
> or losing the connection drops approval. Switching away inside a workspace drops the active rows
> and cancels the pending read, retaining the pin for a return.
>
> A sidebar switch keeps the tab ID and chosen page. It replaces the folder, cancels any pending
> read and discards the old rows, patch and branch label. Only the most recent eight approved
> path spellings in this attached tab can reuse a pin. A worktree must be in the active board's
> list and still present. Before approving the new path, the user can also return to the last
> approved one. A separate tab starts without pins, even when it points to the same checkout.
>
> Reference names and remote names are labels. The server keeps the resolved commit ID by row
> so a preview cannot change targets when a branch moves. Submodule folders are candidates
> from the indexed `.gitmodules` blob, with config includes disabled. No remote URL is sent,
> and listing a folder never approves it.

> ## Consequences
>
> The first checkpoint is local and read-only. Snapshot rows and patch bodies have separate limits.
> A reader sees a sample of a changing repository. A write must revalidate its base independently.
> Future operations that change shared refs need coordination by common directory, durable outcomes
> and explicit handling of interruption and prompts. The read worker pool grants no write authority.


In **Alternatives considered**, bounded notifications now complement polling.

> - Recursive watchers can exceed per-user limits on large worktrees. The first checkpoint refreshes
>   on demand, on focus and periodically while visible. This costs repeated local reads and can show
>   a change several seconds late. Revisit event coalescing with measurements of large checkouts.

### 2026-12-18 · Git workspace plan, history and local tools

Added **History edits and repository tools** to Decision. The new operations need a recoverable
tip, separate worktree and repository state, and explicit control of executable definitions.
The addition leaves the earlier decisions intact.
