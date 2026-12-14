# Tab bar feedback: design

Date: 2026-12-13. Status: looks picked by the owner from mockups (2026-12-13); not built.

## Intent

The owner used the contrast pass (ADR-0058, landed 2026-12-13) and wants the tab bar refined. On dark schemes the tab
bar, sunk below the terminal, reads too dark; on light schemes it barely separates from the tabs. Resting tabs' borders
are too strong, the workspace picker reads as a short tab, wrapped tab rows leave an empty column under the picker, the
`+` and `▾` buttons look poor, and tab tooltips often wrap into tall columns. This pass fixes those six things and
nothing else.

## Goals

1. **The bar shade.** The tab bar, the settings pane and the Overview sheet share one shade (owner: all three follow).
   On dark schemes it is *lighter* than the terminal; on light schemes it is clearly *darker* than the terminal and
   the tabs. Mockup values, as OKLab ΔL from the terminal background (crisp-dark `#1b1c1f`, crisp-light `#eeeeeb`):

   | Role | Dark | Light |
   |---|---|---|
   | Menu bar | +0.08 (`#303132`) | −0.03 (`#e4e4e2`, folded as today) |
   | Bar shade (tab bar, settings pane, Overview sheet) | +0.045 (`#262728`) | −0.10 (`#cdcdcc`) |
   | Resting tab, fill | +0.07 (`#2c2d2e`) | −0.04 (`#e1e1df`) |
   | Resting tab, edge | +0.09 (`#333435`) | −0.15 (`#bdbdbc`) |
   | Active tab, fill | 0.000: the terminal's own colour | 0.000: the terminal's own colour |
   | Active tab, edge | +0.15 (`#414143`) | −0.22 (`#a7a7a6`) |
   | Workspace picker, fill | +0.16 (`#434446`) | +0.04 (`#fbfbfa`) |
   | Workspace picker, edge | +0.25 (`#5c5d5e`) | −0.22 (`#a7a7a6`) |

   These are calibration targets for the two mockup schemes, as in ADR-0058's calibration test; other schemes follow
   from the role engine. The menu bar must move (owner picked option B, which raised it): at today's +0.057 it would
   sit within `MIN_SURFACE_GAP` of the lighter bar. Its move re-pins text colours guarded against it
   (`the_text_roles_are_pinned_on_four_schemes`); that cascade is accepted.
2. **Quieter resting-tab borders** (owner: B's bar with L3 tabs, the fill eased back): the resting edge sits close to
   its fill (about 0.02–0.03 ΔL on dark) while staying clearly apart from the bar. Hover and active edges are
   unchanged in kind (hover a step stronger than rest; active strongest).
3. **The active tab is the terminal's colour** (owner: option B), so it reads as the window into the pane below, with
   the strongest tab edge.
4. **The workspace picker** (owner: P1, "raised button"): the same height as a tab; the strongest neutral fill on the
   bar; corners squarer than a tab's (about 4 points against the tabs' radius); a workspace glyph before a semibold
   name, then `▾`. Hover and open states one step stronger. It stays in `single` and `switcher` window modes only, as
   today.
   *Session's call:* on light schemes its fill is lighter than the active tab where there is room; on a white or
   near-white terminal it stops at white, the active tab's colour, and is told apart by its stronger edge, squarer
   corners, glyph and semibold name. It must keep `MIN_SURFACE_GAP` from the bar and the resting tab on every scheme;
   from the active tab only where there is room.
5. **Wrapping** (owner): in wrap style, the picker sits at the start of the first row; every later row starts at the
   bar's left edge, under the picker. Rows fill as today; the `+`/`▾` control stays after the last tab.
   *Session's call:* the picker is part of row one, so when the rows pass the height cap and scroll, it scrolls away
   with row one (the Workspace menu and the palette still reach workspaces). A pinned picker would need rows to scroll
   under it, with a cover fill and drag-and-drop handling for the covered corner, for a case that needs more rows than
   a third of the window.
6. **The `+`/`▾` control** (owner: N1): one tab-height control dressed like a resting tab (fill, edge, radius), with a
   `+` half and a `▾` half separated by a short divider inside it (a line inside a control, not between areas). `+`
   opens a tab with the default profile; `▾` opens today's list. Hover lights the half under the pointer. *Session's
   call:* it is one widget used in both tab styles: wrap style's `+` half is the bare glyph (as mocked); scroll style's
   `+` half keeps its "+ New" label, which it has room for today. Wrap style's pinned buttons (today
   `pinned_new_buttons`) become this widget too.
7. **Tab tooltips keep their width.** A tab's tooltip shows the status (over the status marker), the repo name and path
   (over the repo marker), or the full title and status (elsewhere). Each of those three kinds gets its own egui popup
   id (for example the tab response's id combined with the kind), so a size measured for one kind never carries over
   to another. A tooltip wraps only past `spacing.tooltip_width`.

## Non-goals

- Colour schemes, the terminal grid, the menus' fill (`menu`), the activity panel's look.
- Other uses of the tab roles keep today's look (session's call): the Overview's selected header and selected rows off
  a card (today `tab_active`, full or half), the activity panel's "N commands" pill and the Tab markers legend's sample
  pill (today `tab`/`tab_hover`; the legend shows a resting tab, so it follows the new resting tab). The builder splits
  a selection role (today's `tab_active` value) and a pill role (today's `tab`/`tab_hover` values) off the tab roles,
  with their own table rows and tests, so retuning the tabs does not move them.
- New settings. Tab sizing in wrap and scroll modes is unchanged apart from the first row's picker inset.

## Anti-goals (a failure even if it works)

- A line between areas (product spec §7.10).
- Anything moving on a state change: hover changes colour only; the picker's width does not change when it opens.
- Text below WCAG 4.5 on any fill it is drawn on.
- Per-frame colour work or allocation.

## Constraints

- `jetty-ui` only. ADR-0058's engine stays: roles, signed steps from a parent, the fold rule, minimum gaps, text
  guards, property tests over the bundled schemes, the synthetic extremes and 256 greys.
- Every bundled scheme (`jetty_config::SCHEME_NAMES`) and the synthetic extremes (`#000000`, `#ffffff`, `#808080`,
  `#999999`, `#ff0000`, `#0000ff`) must hold every guarantee.
- At landing, amend product spec §7.10 (the bar shade replaces "one recessed depth"; tabs as described here) and add a
  Revisions entry to ADR-0058 quoting the replaced "One recessed depth" bullet.

## Approaches considered

One sensible way per item; no alternatives were weighed beyond the owner's mockup picks:

- **Shades:** retune the role table in place (the bar role's step becomes positive on dark and more negative on
  light; the active tab's fill is the terminal background). Alternative rejected: a separate tab-bar role apart from
  the settings pane and Overview sheet — the owner wants all three to match.
- **Quiet resting edges:** today one `MIN_EDGE_GAP` (0.06) binds every edge to its own fill, which forbids the quieter
  border. The resting tab edge gets its own, smaller minimum gap from its fill (about 0.02) while keeping
  `MIN_EDGE_GAP` from the bar. Alternative rejected: lowering `MIN_EDGE_GAP` for every edge — fields, buttons and cards
  would lose their borders' strength.
- **Picker and wrapping:** the picker becomes part of the tab rows' layout (the first row starts after the picker's
  width; later rows at the left edge), instead of a separate column beside the rows.
- **Tooltips:** a popup id per tooltip kind. Alternative rejected: forcing egui's sizing pass every time the kind
  changes — it relies on egui internals that change between versions.

## Consequences the builder must handle (session's calls)

- **The dialog fill rises on dark schemes.** With the pane at the bar shade (+0.045) and today's dialog fill
  (`popup`, egui's window fill) at +0.046, the pane would not separate from the settings dialog. `popup` moves up on
  dark schemes, about +0.08, so the pane reads as a recess in the dialog; on light schemes the pane is already well
  below it. *Session's call:* the lift is `popup` itself, so every dialog and tooltip lightens alike rather than the
  settings dialog alone; the menus' fill (`menu`) is not lifted, and the calibration row "dialog fill" moves to the new
  target.
- **Fields inside the settings pane** (fill `field`, the terminal's colour) now sit darker than the pane on dark
  schemes: an inset field. That is accepted; their edge keeps `MIN_EDGE_GAP` from the pane.
- **The Overview sheet over its scrim:** the per-scheme scrim (ADR-0058) is re-derived for the lighter sheet; the
  sheet keeps `MIN_SURFACE_GAP` from every scrimmed surface.
- **Overview cards** stay raised on the sheet and keep their gap from it.
- **The scroll track** on the bar shade keeps its gap.

## Testing

- **Calibration:** on Tomorrow Night (`#1d1f21`/`#c5c8c6`) and Tomorrow (`#ffffff`/`#4d4d4c`), the table's roles land
  within the existing tolerance of the values in Goal 1 shifted for those backgrounds (the builder converts the
  mockup ΔLs to targets); the existing calibration rows for roles this pass does not touch stay green.
- **Property tests:** bar shade vs terminal (lighter on dark where there is room, darker on light), resting tab vs bar,
  active tab vs bar, the resting edge's small gap from its fill and full gap from the bar, picker vs bar, picker edge,
  settings pane vs dialog fill, sheet vs scrimmed surfaces; text guards on every fill touched.
- **Behaviour:**
  - The picker's height equals a tab's.
  - In wrap style with the picker, row two's first tab starts at the bar's left edge (plus padding).
  - In wrap style without the picker (`window` mode), rows are unchanged.
  - The `+`/`▾` control: one shape; a click on the `+` half opens a tab, on the `▾` half opens the list.
  - Tooltips: hover the status marker of a tab with a long title, then move onto the title in the same tab; the
    tooltip's text rows are the same count as when the title is hovered first.
- **Look:** sandboxed screenshots for each bundled scheme (a private Xvfb display, never the owner's desktop, so no
  window takes focus there), in `single` mode with enough tabs to wrap, the Overview and Settings; the owner checks
  them before landing.

## Left to the builder

- Exact steps and gaps within the calibration tolerance, and the resting edge's minimum gap from its fill.
- The workspace glyph (a single symbol in the bundled fonts), the picker's corner radius, the `+`/`▾` divider's inset.
- How the first-row inset reaches the row splitter (`tab_rows_into` or its caller).
