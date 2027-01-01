# 0070. Expose the focused terminal through AccessKit

- Status: Accepted; revised 2026-12-28 (#776), 2027-01-01 (#868, #869, #870, #874)
- Date: 2026-12-21
- Decider: owner

## Context

The window draws a terminal grid itself. A desktop accessibility client can inspect ordinary
egui controls but cannot infer the terminal text or caret from pixels. Sending the entire
scrollback, other panes or agent activity would disclose more than the user chose to read.

## Decision

Enable eframe’s AccessKit integration. On Linux, the platform adapter publishes the
accessible tree on AT-SPI. Use the keyboard target of the focused window for one read-only
terminal node. Derive its text and caret from the visible rows, join soft wraps and replace
concealed text with blanks. Keep Overview previews and other panes out of that node.
Keep egui’s existing visibility behavior for activity and font lists.

The AT-SPI adapter compares a terminal's whole text before and after each tree and reports one
removal and one insertion. Give a scroll in two trees: first without the rows that left, then
with the rows that came. Give text that is not new (history, a resize) through a tree without
text, which the adapter compares with nothing. Keep new lines for 0.1 seconds before the next
change, and up to 0.5 seconds while each screen replaces the whole of the last. Read the grid
only when a change is due. Leave out the blank rows below the last text and the caret.

Announce changes at the bottom of the terminal, skipping unchanged redraws, initial focus
and history navigation. On Linux, skip a change whose inserted text ends at the caret: the
reader says that text itself. Elsewhere on the screen, and after a paste, it may not, so
announce it. On other platforms announce every change. Limit announcements to 256 characters
every half second.

The Overview keeps egui's focus on the pane area, which takes its keys. Name the selected row
as that node's active descendant, so a reader's focus follows the selection.

Bound the accessible viewport to the last 1,024 visible rows and 131,072 cells. The shell
navigation actions let a user move to marked prompts without announcing the scroll as new
output.

## Consequences

Local accessibility tools can read visible text, which may include private data. Output that
changes twice between announcements may only be read in its final form. The accessible text
supports reviewing the visible result. The [user guide](../user/accessibility.md) describes the
limits. The Linux adapter adds 36 transitive packages, with three more for other targets.
The terminal protocol carries no additional copy of the screen for this purpose.

AccessKit Unix 0.24.2 uses zbus 5.19 while the latency tool uses zbus 6. This exception to
ADR-0021 covers the accessibility adapter in the client only. Keep the tray and server
independent of this adapter. Allow duplicate zbus and zbus_macros only at 5.19.3.
The zvariant, zbus_names and zvariant_derive crates moved into zbus 6. Allow only their
maintenance advisories RUSTSEC-2026-0370, RUSTSEC-2026-0371 and RUSTSEC-2026-0372.
Remove all five exceptions when the adapter upgrades and the dependency trees converge.

## Revisions

- 2026-12-28 (#776). In Consequences, the duplicate allowances follow the patched
  AccessKit dependency for [RUSTSEC-2026-0724](https://github.com/RustSec/advisory-db/pull/3841).
  The previous rule was

  > Allow duplicate zbus and zbus_macros only at 5.19.0.
- 2026-12-30 (#776). In Consequences, the duplicate allowances follow the patched
  AccessKit dependency for [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740) and
  [RUSTSEC-2026-0741](https://rustsec.org/advisories/RUSTSEC-2026-0741). The previous rule was

  > Allow duplicate zbus and zbus_macros only at 5.19.1.
- 2026-12-31 (#776). In Consequences, the duplicate allowances follow the patched
  AccessKit dependency for [RUSTSEC-2026-0752](https://rustsec.org/advisories/RUSTSEC-2026-0752).
  The previous rule was

  > Allow duplicate zbus and zbus_macros only at 5.19.2.
- 2027-01-01 (#868, #869, #870, #874). In Decision, a scroll reaches a reader as the rows that
  left and the rows that came, an announcement covers what the reader does not say itself, and
  the Overview's selected row has the reader's focus. The previous rule was

  > Announce changes at the bottom of the terminal, skipping unchanged redraws, initial focus
  > and history navigation. Limit announcements to 256 characters every half second.
