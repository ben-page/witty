# UI contrast pass: design

Date: 2026-12-13. Status: approved by the owner in a brainstorm with mockups (2026-12-13); not built.

## Intent

The chrome (menu bar, tab bar, tabs, buttons, workspace switcher, settings dialog, panels) reads flat. Controls
barely separate from the bars they sit on, the menu bar and tab bar are one shade, scrollbars are invisible until you
scroll, the tab close button is hard to find and hit, and the two dots on a tab have no explanation. The owner wants
more contrast everywhere, borders on controls, and colours derived from the colour scheme in a way that looks equally
strong on dark and light schemes and across hues.

The root cause of most of it: `chrome_colors` (`crates/jetty-ui/src/chrome/colors.rs`) derives every fill as the
terminal background mixed a fixed fraction toward the foreground in sRGB (`mix(bg, fg, 0.03)`, `0.08`, `0.22`…).
Equal sRGB fractions are not equal perceived steps: the same 8 % is a large step on a light scheme and almost nothing
on a dark one, and hue changes it again. Only text is guarded (WCAG 4.5); fills and edges are not.

## Goals

1. **Perceptual colour roles.** Every chrome fill and edge is computed in OKLCH as a signed lightness step from the
   surface it sits on, so steps look the same size on dark and light schemes and across hues.
2. **Menu bar raised, tab bar recessed.** The two bars stand apart by shade, never by a line.
3. **Borders on controls**: tabs (rest, hover, active), framed buttons, the workspace switcher, `+ New`, text fields,
   segmented controls, drop-downs, the selected settings category.
4. **Tabs**: status marker on the left, close button (×) always shown on every tab, repo marker on the right as a dot
   or a bottom underline, picked by a setting.
5. **A legend** for the tab markers: a tooltip on each marker, and a "Tab markers" card from Help and the tab menu.
6. **Visible scrollbars** in the settings dialog and the panels: shown whenever the content overflows, grabbable at
   rest, without scrolling first.
7. **Settings dialog**: the settings pane is a recessed well; the sidebar and footer sit on the dialog fill. Controls
   get borders, and the primary button, switches that are on and the selected segment take an accent colour.
8. **Workspace switcher**: a filled, bordered control at rest, not frameless.
9. **Panels**: the activity panel keeps today's raised look with a stronger shade; the Overview sheet becomes a
   recessed well with raised cards and a bordered live preview.

## Non-goals

- Terminal grid colours, the colour schemes themselves, and custom colours (the theme editor, #20).
- The terminal pane's own scrollbar (`crates/jetty-ui/src/scrollbar.rs`): it keeps its fade; this pass is about
  egui `ScrollArea`s in the chrome.
- Layout changes beyond those listed (no new panels, no moved menus).
- A new dependency: the OKLab conversion is a few dozen lines of arithmetic (Björn Ottosson's published matrices).

## Anti-goals (a failure even if it works)

- **Lines between areas.** Borders go around controls; the menu bar, tab bar, panes and dialog regions are still
  separated by shade alone (product spec §7.10). The repo underline is a marker on a tab, not a separator.
- **Anything moving on a state change.** The status slot is reserved on every tab whether a status shows or not; the
  × is always there, so hover changes colour only, never layout.
- **Text below WCAG 4.5** on any fill it is drawn on. The existing text guard stays.
- **Per-frame colour work.** Colours are computed once per scheme change, as `ChromeColors` is today.

## Constraints

- `jetty-ui` only (plus the one new setting in `jetty-config`); no I/O, no allocation on the frame path.
- Every bundled scheme must work: `crisp-dark`, `crisp-light`, `jetty-dark`, `solarized-dark`, `solarized-light`,
  `gruvbox-dark` (the list in `jetty_config` `schemes.rs` at build time), and synthetic extremes: pure black, pure
  white, a mid grey (#808080, #999999), and saturated red and blue backgrounds.
- The product spec §7.10 "No separator lines" text is amended at landing: borders around controls are now part of
  the look; the no-separator rule for areas stands. The owner's taste note that tabs are "quiet pills where only the
  active tab has a fill" is superseded: every tab is a bordered pill.

## Approaches considered

1. **Steps in perceived lightness (OKLCH) — picked by the owner.** Convert scheme colours to OKLCH; each role is a
   signed lightness step from its parent surface; fold at the ends of the range; keep a little of the background's
   hue and chroma; edges keep a minimum lightness gap from both neighbours. Handles light vs dark and hue. Cost: a
   rewrite of `chrome_colors` and its tests.
2. **Keep sRGB mixes, separate dark and light tables, fixed-fraction borders.** About a day cheaper; leaves the
   hue problem and still drifts on tinted and mid-tone schemes.
3. **Search each fill for a target WCAG contrast ratio.** Reuses the existing luminance code, but WCAG's flare term
   compresses dark differences, so dark schemes would still get steps that are too small: today's problem.

## Design

### Colour model

- **Elevation.** A raised surface is lighter than its parent and a recessed one darker, on dark and light schemes
  alike. Where a step has no room (raised on a near-white surface, recessed on near-black), it folds: it goes the
  other way by a smaller amount, and the surfaces it must stay apart from are pushed so every adjacent pair keeps a
  minimum lightness gap. Example from the approved light mockup: the terminal is white, so the "raised" menu bar folds
  to slightly darker (ΔL −0.03) while the recessed tab bar goes clearly darker (ΔL −0.08).
- **Edges** go toward the scheme's text side (lighter on dark, darker on light): they exist for contrast, not
  elevation. Each edge keeps a minimum ΔL from both the fill inside it and the surface outside it.
- **Hue.** Surfaces keep the background's hue with its chroma scaled down (so solarized stays blue-ish, gruvbox
  warm); a role never invents a hue. The accent (below) is the one exception.
- **Polarity scale.** Step sizes may differ between dark and light schemes (dark surfaces usually need slightly larger
  ΔL to read as equally separate); one scale per polarity, not per scheme.
- **Text** keeps today's guard: `ensure_contrast`, `outread`, `dim_text` and their orderings, re-pointed at the new
  fills. `lift_fills`' job (mid-grey schemes where neither extreme reads) is covered by the fold rule or kept; the
  builder decides, the tests below decide whether it worked.
- **Accent** (primary button, switch on, selected segment). Primary buttons are the settings dialog's Save and each
  dialog's main action when it is not destructive; a destructive confirm (Discard, Restart server, End workspace,
  the paste check's paste, and the like) stays neutral so the accent never invites a risky click (owner).
  `dialog_frame` gains a way to mark a main button; each call site chooses. The accent's colour: the scheme's blue
  (palette 4, or 12 if 4 does not reach the contrast), moved in OKLCH lightness until white or black text on it reaches 4.5 and it keeps a minimum ΔL from
  the surface it sits on. *(Session's call; the owner picked "accent" over neutral greys from a mockup that used a
  fixed blue.)* The lit hint badge and pill keep their current accent source unless the builder finds the new accent
  reads better; that is a free choice.

### Roles and calibration

The approved mockups give calibration points, as OKLab ΔL from the terminal background (dark mockup: Tomorrow
Night #1d1f21; light: #ffffff). They are targets to tune against, not constants to copy.

**One well depth.** Every recessed surface (tab bar, settings pane, Overview sheet) is one role with one depth. The
owner judged the first dark well (ΔL −0.047) too dark and picked a medium one (about −0.018) for the Overview; the
tab bar and settings pane follow it (owner). A very dark
well also merges with the dimmed window behind the Overview sheet, which the medium depth avoids.

| Role | Dark ΔL | Light ΔL |
|---|---|---|
| Menu bar (raised) | +0.057 | −0.030 (folded) |
| Tab bar (recessed well) | −0.018 | −0.084 |
| Tab at rest, on the tab bar | +0.020 | −0.048 (lighter than the well) |
| Tab at rest, edge | +0.112 | −0.164 |
| Active tab | +0.116 | 0.000 (lighter than the well) |
| Active tab, edge | +0.255 | −0.265 |
| × under the pointer (fill) | +0.224 | −0.124 |
| Dialog fill | +0.046 | −0.039 |
| Settings pane (recessed well) | −0.018 (about −0.06 from the dialog) | −0.087 |
| Overview sheet (recessed well) | −0.018 | −0.084 |
| Overview card | +0.035 | +0.000 (white on the grey well) |
| Overview card header | +0.050 | −0.020 |
| Field (text, drop-down, segmented) | 0.000 | 0.000 |
| Field edge | +0.165 | −0.186 |
| Framed button | +0.094 | 0.000 |
| Framed button, edge | +0.187 | −0.195 |
| Scrollbar track | +0.069 | −0.087 |
| Scrollbar thumb | +0.255 | −0.265 |

Mockups: `.superpowers/brainstorm/2840753-1797197539/content/` in the owner's checkout (not committed):
`tabs-settings-v2.html` (tabs, settings, accent), `panels-v1.html` (activity panel), `overview-preview-v1.html` and
`overview-depth-v1.html` (Overview, the medium depth); their colours are the source of these numbers.

### Surfaces

- **Menu bar**: raised. **Tab bar**: recessed. No line between them, the terminal, or the panes.
- **Drop-down menus and pop-ups**: keep today's relationships (menus a shade further from the text than the bar,
  deep shadow, faint edge), recomputed through the roles.
- **Settings dialog**: dialog fill for sidebar and footer; the right-hand pane is a recessed well with rounded
  corners, inset from the dialog edge; fields inside it are raised from the well. The selected category is a
  bordered pill.
- **Activity panel**: raised, as today, in the menu bar's (slightly stronger than today's) shade. It keeps its edge
  line on the terminal's side, its header with ×, the line under the header and its row marks; rows stay unfilled at
  rest, with today's hover and expanded fills and a fill on the selected row. It gets the visible scrollbar. The
  owner compared it with a recessed panel of bordered row pills and preferred today's look.
- **Overview sheet**: a recessed well (the one depth above); workspace cards and their headers raised on it; the live
  preview (the terminal's background on a rounded fill) gets a 1 px edge in the control edge colour, and the
  keyboard's accent outline as today when it has the keys. The window with no workspace (sheet filling the pane
  area, no scrim) uses the same fills.
- **Other users of today's single `bg`** (session's calls): egui's `panel_fill` is the raised bar role (the activity
  panel paints with it); the segmented control's trough is the field role; the drag slot's fade and the fill under
  wrap mode's pinned `+`/`▾` buttons are the tab bar's well; the Overview button's badge text is guarded against
  whatever it is drawn on.

### Tabs

- Left to right: status slot (reserved on every tab), title, branch, repo dot (dot mode only), × button.
- **×**: shown on every tab at all times; a hit target of about 22 × 22 points with a rounded hover fill; glyph in
  `text` at rest and `strong` under the pointer. Clicking it closes the tab, as the hover × does today. Tabs grow by
  the button's width; tab sizing in wrap and scroll modes otherwise unchanged.
- **Status marker**: today's shapes and colours (`status::marker`), moved to the left slot.
- **Repo marker**, from the tab's focused terminal's repo tint (`context::tab_decos`): a 6-point dot just before the ×,
  or a 3-point underline along the inside of the tab's bottom edge, inset from the corners. No repo, no marker.
- **New setting** `tabs.repo_marker`: `"dot"` (default, session's call) or `"underline"`, in the settings catalogue
  under Tabs and windows (session's call; the mockup showed it under Appearance). Previews live like the other look
  settings; documented in `docs/user/settings.md`.

### Legend

- **Tooltips per marker**: hovering the status marker shows the status and its message ("Needs you: waiting for
  permission"); hovering the repo marker shows the repo name and path. Elsewhere on the tab, today's tab tooltip.
  Accessibility labels keep naming the status (and now the repo).
- **"Tab markers" card**: a small card listing every status marker with its name, and "same colour = same git repo"
  with an example in the current marker style. Opened from Help › Tab markers and from the tab's right-click menu.
  Built from `status::marker` over every status, so it cannot drift from what tabs draw. It is a command (palette and
  menus), not a new key binding.

### Scrollbars

- Every chrome `ScrollArea` except the tab bar's (settings pane, activity panel and its output, Overview rows and
  row menu, the menu list's scroll, dialogs through `dialog_frame`, consent, reopen) shows its bar whenever content
  overflows: a quiet
  track and a thumb, both visible at rest, grabbable without scrolling first, a little wider under the pointer. No
  bar when nothing overflows. One shared style function, not per-site settings.
- Content keeps clear of the bar (the settings pane already reserves 12 points).
- **The tab bar's own scroll areas** (scroll mode's horizontal one, wrap mode's vertical one) keep today's floating
  bar that shows on hover: an always-visible bar would change the tab bar's size when a tab is added, against
  "nothing moves on a state change" (session's call, shown to the owner). This is the one exception to the shared
  style, and it is stated where the tab bar builds its areas.

### Workspace switcher and `+ New`

- Both are bordered controls with the framed button's fill at rest (today the switcher is frameless), hover and open
  states one step raised.

## Testing

- **Role properties**, over every bundled scheme and the synthetic extremes: each adjacent pair (menu bar/terminal,
  tab bar/terminal, tab/tab bar, active tab/tab bar, edge/fill, edge/outside, well/dialog, field/well, thumb/track,
  accent/its surface, activity panel/terminal, Overview card/sheet, preview/sheet, sheet/scrimmed window) keeps its minimum OKLab ΔL; raised is lighter than its parent where there is room; every text
  colour keeps 4.5 on every fill it is drawn on (extend today's guard lists); the accent's text reads at 4.5.
- **Calibration**: on the two mockup schemes the computed ΔL lands near the table (a tolerance the builder sets).
- **Behaviour**: × always painted on every tab and closes on click; status slot reserved with no status; repo marker
  follows the setting; tooltips name the marker under the pointer; the legend lists every `StatusView` that has a
  marker; a ScrollArea with overflow paints a thumb on a frame with no scroll input.
- **Look**: screenshots of the chrome for each bundled scheme for the owner (sandboxed, as for other GUI checks).

## Left to the builder

- The OKLCH step sizes, minimum gaps, chroma scale and fold rule, tuned against the table and the property tests.
- Whether `lift_fills` survives or the fold rule replaces it.
- Exact border widths (1 point expected), the scrollbar's widths at rest and under the pointer, the underline's
  inset.
- Where the legend card lives (a dialog through `dialog_frame` or a pop-up) as long as it is reachable from both
  places.
- How the new roles appear in `ChromeColors` (fields can be renamed; every use site is in `jetty-ui`).
