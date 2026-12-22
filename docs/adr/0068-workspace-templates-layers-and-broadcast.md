# 0068. Remember pane positions and review new launches and recipients

- Status: Accepted
- Date: 2026-12-21
- Deciders: owner

## Context

A [split tab](../user/workspaces.md#zoom-and-swap-panes) can host several live agents. Changing
which pane is visible must preserve the running programs, their working directories and the
geometry a user can return to. Opening a new instance of a layout has different requirements
from recovering after a crash. Sending input to multiple agents also needs a precise boundary
when a program requests attention or a pane moves between windows.

## Decision

Keep the split tree as the authoritative list of terminals in each tab. Swapping exchanges
two leaf IDs. A stack occupies its first member's slot. Its members keep their individual
positions so Dock can restore them. A floating pane also keeps its slot. Raising it changes
its order within its pinned or unpinned group. The workspace scratch terminal remains
independent. Zoom belongs to the window and ends on a change of tab, layout or focus.

Layout storage version 6 records layer metadata by leaf index. The ordinary layout codec is
used for recovery and server handoff. Missing metadata means tiled. Restoration resolves
indices against the terminals created for that tab and drops departed or invalid members.

Save a named template with the workspace catalog under its cross-process write lock.
A flat list of splits and panes describes the tabs in reading order. It carries profile
names, folders, activity panel choices and layer information. There is no reference to
another template and no command, transcript, environment or session ID. Opening resolves
the profiles from current settings and requires review. Validate the complete shape and
folder policy before creating a fresh workspace. Recheck settings and workspace identity
on confirmation. New terminals receive new IDs. A failed start follows ordinary terminal
failure handling without replaying another launch.

A broadcast event carries the focused pane, the active tab and every member in reading
order, including exclusions and unchecked panes. The server checks the owning window,
focus, membership and eligibility before encoding the event for each selected terminal.
The client uses the strictest applicable paste check. Neither a pending clipboard paste
nor a handoff can replay an ended broadcast.

## Alternatives considered

- Removing a stacked or floating pane from the tree loses its place when the original
  neighbor closes. Keeping the slot makes docking deterministic.
- Copying a recovery snapshot as a template would copy session identities and pending
  commands. Resolving profile names at review time also permits safe profile edits.
- Sending one ordinary input message per pane would let a membership change arrive between
  two recipients. A single reviewed event lets the router check every recipient first.

## Consequences

A window must distinguish visible panes from tab membership when laying out terminals,
marking status seen and delivering input. Tests cover malformed and old layouts,
ownership changes, checked recipients, missing profiles, handoff and mixed paste modes.
