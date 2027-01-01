# 0046. The tray item and the notifications, as desktops serve them

- Status: Accepted
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0021 built the tray item (StatusNotifierItem with a dbusmenu) and the desktop notifications on Witty's own D-Bus
client. Faults found in them were fixed on 2026-12-10 and recorded as amendments on ADR-0021's status line: submenu
and separator ids were reassigned on every change, so one id changed kind (#232); the item reported `NeedsAttention`
but served no attention icon (#234); the helper did not follow a restarted notification server (#233), nor track a
notification answered across a server change (#305); review follow-ups set the exit's budget and how an `ay` is
counted (#236); and Plasma 6.8.4 showed no needs-you count (#356).

## Decision
No sentence of ADR-0021 as accepted states otherwise; this ADR is the record of these rules in place of the status
line's amendments.

- **Every tray menu item has a stable id that the caller supplies**, submenus and separators included; `witty-dbus`
  generates none, and one id never changes kind. Fixed actions, the two fixed submenus and the three separators have
  reserved ids; a terminal's Reveal id derives from its `TerminalId` and a workspace's submenu id from its
  `WorkspaceId`, in ranges that cannot meet. A workspace with Git tabs only is an action, so that entry's id comes
  from a range of its own. A terminal or workspace whose id does not fit is left to the Overview.
  Why: a dbusmenu `Event` carries no layout revision, so a sequential id could make a stale click run another action,
  and hosts keep the properties of an item they already hold.
- **A changed entry and a changed layout are announced apart.** `ItemsPropertiesUpdated` names each entry that stays and
  changed, with all its properties; `LayoutUpdated` goes out only when entries came, went or moved, for each changed
  submenu and then for the root. Why: GNOME's AppIndicator extension reads an entry's text again only at the first
  signal, Plasma only the level the second one names, and Ironbar's client library takes the level of the last one for
  the whole menu.
- **The tray icon is full-colour pixmaps with the needs-you count painted into them**: no icon theme name, no overlay.
  The attention icon is the same pixmaps; the specification's other properties are served empty. Why: Plasma 6.8.4
  draws a named icon in preference to the pixmaps and never draws `OverlayIconPixmap`, and a host that shows the
  attention icon under `NeedsAttention` should show Witty's.
- **A shown notification belongs to the server that answered it.** When the notification service's name gets a new
  owner, the old owner's ids no longer map clicks, and the new owner is assumed to render markup until it answers. A
  show is tracked only when the unique name that answered owns the service's name as the helper knows it; an answer
  from a server whose takeover has not reached the helper yet waits for it, and one from a replaced server is never
  tracked. Every close goes to the unique name of the server that gave the id, never to the well-known name; the
  notifications of servers no longer current are closed there when notifications are switched off or the helper exits.
- **At exit the helper closes what it showed within one 2 s budget** that its last messages to the server share. After
  a lost bus it closes nothing and sends no `Detach`, so the server restarts it (ADR-0045).
- **In `witty-dbus` an `ay` decodes to one byte-array value** and counts as one value against `MAX_VALUES`.

## Alternatives considered
- **Sequential menu ids, as `witty-dbus` generated them.** A stale click could run a different action, Hide
  Permanently among them, which writes the config.
- **An icon theme name with an overlay for the count.** Plasma draws neither the pixmaps nor the overlay. Cost of the
  choice made: the icon does not follow the panel's icon theme colours, which the owner accepted.
- **Closing a replaced server's ids at the well-known name.** A close could reach another server's notification of the
  same number.

## Consequences
- Code: `ids` (`crates/witty-tray/src/menu.rs`); the item's properties (`crates/witty-dbus/src/sni/objects.rs`);
  `badge_rgba` and `composite_over` (`crates/witty-tray/src/badge.rs`); the notification servers' bookkeeping
  (`crates/witty-tray/src/service/servers.rs`, `crates/witty-tray/src/service/follow.rs`); `EXIT_BUDGET`
  (`apps/tray/src/exit.rs`); the `ay` arm of the decoder (`crates/witty-dbus/src/wire/decode.rs`).
- Tests: what a new menu announces (`crates/witty-dbus/src/dbusmenu/tests/changes.rs`);
  `ids_are_stable_across_rebuilds`, `no_id_changes_kind_when_the_menu_changes` and
  `terminals_beyond_the_id_range_are_left_to_the_overview` (`menu.rs`); `the_attention_icon_is_the_normal_icon`
  (`crates/witty-dbus/src/sni/tests.rs`); `the_count_is_painted_into_every_icon_where_the_badge_is_opaque`
  (`crates/witty-tray/src/dbus.rs`); `a_new_server_that_numbers_from_1_again_reveals_only_its_own`,
  `a_notification_the_replaced_server_answered_across_a_change_is_not_tracked`,
  `ending_closes_what_is_on_screen_before_returning`, `a_lost_bus_makes_no_close_calls` and
  `a_hung_show_does_not_hold_the_exit_past_its_deadline` (`crates/witty-tray/src/service/tests/exit.rs`);
  `a_show_the_new_server_answered_before_its_takeover_was_reported_is_tracked`,
  `a_retired_workers_late_answer_is_closed_at_the_server_that_gave_it` and
  `a_show_waiting_at_exit_is_closed_at_its_server_within_the_budget` (`crates/witty-tray/src/service/tests/servers.rs`);
  `ay_is_one_bytes_value` (`crates/witty-dbus/tests/vectors.rs`).
- Real tray hosts and notification servers are NOT MEASURED by any test: the tests run fakes and a private
  `dbus-daemon`; Plasma 6.8.4's behaviour above was seen by hand (#356).

## Revisions

- 2027-01-01 (#865): added, in Decision, "A changed entry and a changed layout are announced apart". Why: every change
  was announced as a new layout, so on GNOME an entry kept the text it had when the menu was first opened.
- 2027-01-01: added, in Decision, in "Every tray menu item has a stable id", the sentence "A workspace with Git tabs
  only is an action, so that entry's id comes from a range of its own." Why: it had the id of the workspace's submenu,
  so the id changed kind with the workspace's first or last terminal, and Plasma went on drawing what it was first.
