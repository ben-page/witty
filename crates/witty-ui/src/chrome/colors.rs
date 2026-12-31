//! The chrome's colours: [`ChromeColors`] built from a colour scheme's
//! perceptual roles (the sibling `roles`), the contrast guard (the sibling
//! `contrast`) that keeps text readable on its fills, and the link colours.
//! The child `inks` holds the colours with a hue of their own: status words,
//! warnings, errors, links, the highlighted row, the scope pill and the hint
//! badges; the accent is in `roles`. Pure functions of the scheme; the egui
//! styles built from them are in the parent.

use egui::Color32;
use witty_config::{ColorScheme, Rgb};

use self::inks::{hint_fills, scope_colors};
use super::contrast::{
    MIN_CONTRAST, MIN_MARK_CONTRAST, color32, dim_text, ensure_contrast, mix, outread, rgb,
};
use super::oklab::lightness;
use super::roles::{self, MIN_SURFACE_GAP, Role};
use crate::status::{StatusInks, colours::NEEDS_YOU};

mod inks;

/// The Overview scrim's least opacity (black, out of 255): about 50%.
const SCRIM_ALPHA: u8 = 128;

/// The chrome's colours, derived from a colour scheme by [`chrome_colors`].
/// Fills and edges are steps in perceived lightness from the surface they sit
/// on: raised surfaces lighter, recessed ones darker, edges toward the text;
/// the bar shade is lighter than the terminal on a dark scheme and darker on
/// a light one, except on some mid tones (see `well`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChromeColors {
    /// The menu bar, raised from the terminal: the activity panel's fill
    /// and the ground of the Overview button's badge.
    pub menu_bar: Color32,
    /// The bar shade, one for all: the tab bar, the settings pane and the
    /// Overview sheet. Lighter than the terminal on a dark scheme, clearly
    /// darker on a light one; on a mid tone whose fills are shifted for their
    /// text, it may lie on the other side.
    pub well: Color32,
    /// Git sidebar, toolbar and file headers, between the file surface and the tab bar.
    pub git_panel: Color32,
    /// Text fields, drop-downs and the segmented control's trough: the
    /// terminal's background, kept apart from `well` (inset in the settings
    /// pane on a dark scheme) and `popup`.
    pub field: Color32,
    /// A field's 1-point border.
    pub field_edge: Color32,
    /// A hovered widget's fill: a step from `menu_bar` toward the text, kept
    /// apart from `well` too (a hovered Overview row off a card).
    pub hover: Color32,
    /// A pressed or active widget's fill: past `hover`. The menu bar's titles
    /// take it too; in a menu, only a row whose submenu is open does, and a
    /// pressed one takes `menu_hover`.
    pub active: Color32,
    /// Pop-ups and windows: raised from the terminal, clear of `well` (the
    /// settings pane reads as a recess in its dialog).
    pub popup: Color32,
    /// A hovered row in a drop-down menu: a step from `popup` toward the
    /// text, a little more than `hover`'s, so the row under the pointer shows.
    pub popup_hover: Color32,
    /// Drop-downs and context menus: a shade from the terminal away from the
    /// text, darker than the bar on a dark chrome.
    pub menu: Color32,
    /// A hovered or pressed row in a menu: a step from `menu` toward the text.
    pub menu_hover: Color32,
    /// A faint badge's 1 px outline (no text): an edge on the bar and in menus.
    pub hint_edge: Color32,
    /// A lit badge's fill: `menu_bar` a little toward the selection accent. Its letter is `strong`.
    pub hint_lit: Color32,
    /// A lit badge's 1 px border: `menu_bar` well toward the selection accent.
    pub hint_lit_edge: Color32,
    /// The pill's fill when on: a shade off `menu_bar` toward the accent. Its text is `text`;
    /// off, the pill has no fill, a `hint_edge` outline and `dim` text.
    pub pill_on: Color32,
    /// A framed button at rest (dialogs, toasts, the Overview's rows):
    /// raised from `popup`, so it shows on a dialog as well as on the bar.
    pub button: Color32,
    /// A hovered framed button: a step from `button` toward the text.
    pub button_hover: Color32,
    /// A framed button's 1-point border.
    pub button_edge: Color32,
    /// An unselected tab at rest: a pill raised from `well`; on a light
    /// scheme near white, lower, so the fills lighter than it keep their
    /// gaps under white. The Tab markers legend's sample tab follows it.
    pub tab: Color32,
    /// A hovered unselected tab: raised a step from `tab`.
    pub tab_hover: Color32,
    /// The selected tab: the brightest tab, a larger step past `tab_hover`
    /// (lighter on dark and light schemes alike), apart from `tab_hover`,
    /// `tab` and `well`; where its text has no room past `tab_hover` (the
    /// dark greys #545454 to #757575 and a saturated blue), it folds below
    /// them all (#594). On a light scheme it keeps room under white for
    /// `picker` and `picker_hover`: near white the tab fills step down from
    /// white, a gap apart, and it lies two steps under white.
    pub tab_active: Color32,
    /// An unselected tab's 1-point border at rest: quiet against `tab`, the
    /// full edge gap from `well`.
    pub tab_edge: Color32,
    /// A hovered unselected tab's 1-point border: a step past `tab_edge`.
    pub tab_hover_edge: Color32,
    /// The selected tab's 1-point border: the strongest tab edge.
    pub tab_active_edge: Color32,
    /// The workspace picker on the tab bar: the strongest neutral fill there,
    /// the least surface gap lighter than `tab_active` on dark and light
    /// schemes alike (a step under white near white); it folds below the
    /// bar with `tab_active`, on the few dark mid tones where that folds. Its
    /// name and arrow are `strong` (`text` is not guarded on it).
    pub picker: Color32,
    /// The workspace picker hovered or open: a step lighter than `picker`
    /// on both polarities (away from the text on a light scheme, white near
    /// white); clear of every tab fill and `well` on either side.
    pub picker_hover: Color32,
    /// The workspace picker's 1-point border, at rest, hovered and open.
    pub picker_edge: Color32,
    /// The Overview's selected header and selected row off a card (half of
    /// it with the list unfocused, a little of it over a hovered header):
    /// a step past `pill_hover` on the unpainted recess, so the bar shade
    /// does not move it.
    pub selection: Color32,
    /// The activity panel's "N commands" pill at rest: a step raised from
    /// the unpainted recess (as `selection` is), so the bar shade does not
    /// move it, apart from `menu_bar`, the panel it sits on. Its text is
    /// `tab_text`.
    pub pill: Color32,
    /// The "N commands" pill hovered: a step from `pill`.
    pub pill_hover: Color32,
    /// The tab's × button's fill under the pointer; its glyph, in `strong`,
    /// reads on it.
    pub close_hover: Color32,
    /// An Overview card's body: raised from `well`, the Overview sheet.
    pub card: Color32,
    /// An Overview card's header strip: a step from `card` toward the text
    /// (lighter on a dark chrome, darker on a light one).
    pub card_header: Color32,
    /// A hovered row inside an Overview card: a step from `card` toward the
    /// text, apart from `card` and from `card_header` (a selected row's
    /// fill), on either side of it.
    pub card_hover: Color32,
    /// An Overview card's 1-point border, over a selected header's
    /// `selection` too.
    pub card_edge: Color32,
    /// The Overview's live preview's 1-point border.
    pub preview_edge: Color32,
    /// A 1-point line between two areas: split panes, the activity panel's
    /// edge on the terminal's side, the scratch terminal's bottom edge without
    /// the keyboard, and every separator (egui's non-interactive stroke, so a
    /// group's outline too). An edge on the terminal, `menu_bar`, `menu` and
    /// `popup`.
    pub divider: Color32,
    /// The Overview's scrim over the window behind its sheet: black, about
    /// half opaque, more where a surface it dims would come within
    /// `MIN_SURFACE_GAP` of the sheet (`well`); see [`scrim_alpha`].
    pub scrim: Color32,
    /// A scroll bar's track; half opaque over the terminal.
    pub scroll_track: Color32,
    /// A scroll bar's thumb, the chrome's and the terminal's.
    pub scroll_thumb: Color32,
    /// The bar beside a failed command: the scheme's red, moved in lightness
    /// until it shows on the terminal.
    pub failed_mark: Color32,
    /// The primary button's fill, a switch that is on, the selected segment:
    /// the scheme's blue, moved in lightness until `accent_text` reads on it.
    pub accent: Color32,
    /// Text on `accent`: white or black, whichever reads better.
    pub accent_text: Color32,
    /// A settings row's scope pill ("new terminals", "after restart"): a
    /// faint amber over `well`.
    pub scope_fill: Color32,
    /// The scope pill's amber text; readable on `scope_fill`.
    pub scope_text: Color32,
    /// Title and branch text of an unselected tab, and the "N commands"
    /// pill's text; readable on `tab`, `tab_hover`, `pill` and `pill_hover`.
    pub tab_text: Color32,
    /// The selected tab's branch label and ×: `text`, moved toward the
    /// extreme only where `text` would not read on `tab_active`, so a
    /// brighter selected tab leaves the chrome's other text as it is.
    pub tab_active_text: Color32,
    /// Emphasised text; readable on `menu_bar`, `well`, `field`, `tab`,
    /// `tab_active`, `picker`, `picker_hover`, `selection`, `pill`,
    /// `pill_hover`, `popup`, `hover`, `active`, `popup_hover`, `button`,
    /// `button_hover`, `card`, `card_header`, `card_hover` and
    /// `close_hover`, and never
    /// weaker than `text` on `menu_bar`, `well`, `popup` and `menu`.
    pub strong: Color32,
    /// Ordinary chrome text; readable on `menu_bar`, `well`, `field`, `tab`,
    /// `tab_hover` (a tab's × at rest), `selection`, `pill`,
    /// `pill_hover`, `hover`, `popup`, `active`, `popup_hover`, `button`,
    /// `button_hover`, `card`, `card_header` and `card_hover`; not on
    /// `picker`.
    pub text: Color32,
    /// De-emphasised text: the scheme's bright black, or `text` toward the
    /// background where bright black reads stronger than `text`; never reads
    /// stronger than `text`. Guarded only against `menu_bar`, `well`, `popup`,
    /// `menu` and `field`, and it reads on `menu_hover` too: draw it on unfilled
    /// chrome, in pop-ups, in menus and as a field's placeholder, never on a
    /// `hover` or `active` fill (use `text` there, or `card_dim` in an Overview
    /// card). egui draws its weak text in it.
    pub dim: Color32,
    /// De-emphasised text inside an Overview card, from the same source as
    /// `dim`; readable on `card`, `card_header`, `card_hover` and `selection`
    /// (a card's rows at rest, selected and hovered, and a selected header).
    /// `text` sits at the contrast floor on `selection`, so this reads level
    /// with `text` there.
    pub card_dim: Color32,
    /// Each status's word and heading in the Overview, and a message's state
    /// in the activity panel: the marker's hue, readable on `well`, `hover`,
    /// `selection`, `card`, `card_header`, `card_hover` and `menu_bar`. The
    /// markers keep their own colours.
    pub status_text: StatusInks,
    /// A warning's text (a notice in the Overview): egui's orange; readable on
    /// `well`, `hover`, `selection` and `popup`.
    pub warn_text: Color32,
    /// An error's text, and the border of a field with a problem: red;
    /// readable on `well`, `popup` and `field`.
    pub error_text: Color32,
    /// A link in a dialog: egui's blue; readable on `well` and `popup`.
    pub link_text: Color32,
    /// The highlighted row's fill (the palette, menus, drop-downs) and
    /// selected text's: egui's selection blue, a surface gap from `popup`,
    /// `menu`, `field` and `menu_bar`. Not held to that gap on `well`, where it
    /// fills the settings pane's selected text and the chord button that is
    /// recording: crisp-light's is 0.0143 from it, and its hue tells it apart.
    /// Also a 1-point line while the keyboard is there: the outline of the
    /// Overview's live preview (on `well`) and the scratch terminal's bottom
    /// edge.
    pub highlight: Color32,
    /// Text on `highlight`; all but the selected text of a field with a
    /// problem, which is `error_text`.
    pub highlight_text: Color32,
    /// The chrome is dark: white contrasts more with the terminal's
    /// background than black does. Text is guarded toward white on a dark
    /// chrome, toward black on a light one, edges step lighter on a dark
    /// chrome and darker on a light one, and egui's dark or light visuals are
    /// the base.
    pub dark: bool,
}

/// `c` under black at opacity `alpha` (out of 255), as egui blends on its
/// non-sRGB framebuffer: each gamma-encoded channel scaled by what the black
/// leaves.
fn scrimmed(c: Rgb, alpha: u8) -> Rgb {
    let keep = f32::from(255 - alpha) / 255.0;
    // A byte scaled by at most 1, so the cast cannot truncate.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ch = |v: u8| (f32::from(v) * keep).round() as u8;
    Rgb(ch(c.0), ch(c.1), ch(c.2))
}

/// The scrim's opacity: [`SCRIM_ALPHA`], raised until every surface it dims
/// (`dimmed`: the terminal, the tab bar, the menu bar and activity panel)
/// keeps [`MIN_SURFACE_GAP`] from the `sheet` drawn over it, so the sheet
/// never merges with the window behind it; opaque where no opacity does.
/// Only a surface that the default scrim leaves just above the sheet needs
/// more: darker still, it moves away.
fn scrim_alpha(sheet: Rgb, dimmed: &[Rgb]) -> u8 {
    let l = lightness(sheet);
    (SCRIM_ALPHA..=255)
        .find(|&a| {
            dimmed
                .iter()
                .all(|&d| (l - lightness(scrimmed(d, a))).abs() >= MIN_SURFACE_GAP)
        })
        .unwrap_or(255)
}

/// The chrome's colours for `scheme`: the fills and edges from its
/// background's roles, the accent from its blue, text from its foreground and
/// bright black, kept readable by [`ensure_contrast`] and in order: `dim`
/// reads no stronger than `text`, and `strong` no weaker, on the bar, the
/// well, pop-ups and menus (see [`dim_text`] and [`outread`]).
#[must_use]
#[allow(clippy::too_many_lines)] // one role per line: the fill and guard lists name every colour
pub fn chrome_colors(scheme: &ColorScheme) -> ChromeColors {
    let (bg, fg) = (scheme.background, scheme.foreground);
    let r = roles::roles(bg);
    let dark = r.dark;
    let git_panel = r[Role::GitPanel];
    let [
        menu_bar,
        hover,
        active,
        popup,
        popup_hover,
        menu,
        menu_hover,
        well,
        field,
        tab,
        tab_hover,
        tab_active,
        picker,
        picker_hover,
        selection,
        pill,
        pill_hover,
        card,
        card_header,
        card_hover,
        button,
        button_hover,
        close_hover,
    ] = [
        Role::MenuBar,
        Role::Hover,
        Role::Active,
        Role::Popup,
        Role::PopupHover,
        Role::Menu,
        Role::MenuHover,
        Role::Well,
        Role::Field,
        Role::Tab,
        Role::TabHover,
        Role::TabActive,
        Role::Picker,
        Role::PickerHover,
        Role::Selection,
        Role::Pill,
        Role::PillHover,
        Role::Card,
        Role::CardHeader,
        Role::CardHover,
        Role::Button,
        Role::ButtonHover,
        Role::CloseHover,
    ]
    .map(|role| r[role]);
    let edge = |role: Role| color32(r[role]);
    // The accent sits on a dialog (the primary button), the well (switches)
    // and a field (the segmented control's selected segment).
    let (accent, accent_text) = roles::accent(
        [scheme.palette[4], scheme.palette[12]],
        &[popup, well, field],
    );
    let guard = |c: Rgb, fills: &[Rgb]| ensure_contrast(c, fills, MIN_CONTRAST, dark);
    let (hint_lit, hint_lit_edge, pill_on) = hint_fills(menu_bar, fg, dark);
    let strong = guard(
        fg,
        &[
            menu_bar,
            well,
            field,
            git_panel,
            tab,
            tab_active,
            picker,
            picker_hover,
            selection,
            pill,
            pill_hover,
            popup,
            hover,
            active,
            popup_hover,
            button,
            button_hover,
            card,
            card_header,
            card_hover,
            menu,
            menu_hover,
            hint_lit,
            close_hover,
        ],
    );
    let text = guard(
        mix(fg, bg, 0.25),
        &[
            menu_bar,
            well,
            field,
            git_panel,
            tab,
            tab_hover,
            selection,
            pill,
            pill_hover,
            hover,
            popup,
            active,
            popup_hover,
            button,
            button_hover,
            card,
            card_header,
            card_hover,
            menu,
            menu_hover,
            pill_on,
        ],
    );
    let unfilled = [menu_bar, well, popup, menu];
    // Needs you's amber on a dark chrome; a darker one on a light chrome.
    let amber = if dark {
        rgb(NEEDS_YOU)
    } else {
        Rgb(0x9a, 0x67, 0x00)
    };
    let (scope_fill, scope_text) = scope_colors(well, amber, dark);
    let (highlight, highlight_text) = inks::highlight(&[popup, menu, field, menu_bar], dark);
    let rows = [
        well,
        hover,
        selection,
        card,
        card_header,
        card_hover,
        git_panel,
        field,
        menu_bar,
    ];
    ChromeColors {
        menu_bar: color32(menu_bar),
        well: color32(well),
        git_panel: color32(git_panel),
        field: color32(field),
        field_edge: edge(Role::FieldEdge),
        menu: color32(menu),
        menu_hover: color32(menu_hover),
        hint_edge: edge(Role::HintEdge),
        hint_lit: color32(hint_lit),
        hint_lit_edge: color32(hint_lit_edge),
        pill_on: color32(pill_on),
        hover: color32(hover),
        active: color32(active),
        popup: color32(popup),
        popup_hover: color32(popup_hover),
        button: color32(button),
        button_hover: color32(button_hover),
        button_edge: edge(Role::ButtonEdge),
        tab: color32(tab),
        tab_hover: color32(tab_hover),
        tab_active: color32(tab_active),
        tab_edge: edge(Role::TabEdge),
        tab_hover_edge: edge(Role::TabHoverEdge),
        tab_active_edge: edge(Role::TabActiveEdge),
        picker: color32(picker),
        picker_hover: color32(picker_hover),
        picker_edge: edge(Role::PickerEdge),
        selection: color32(selection),
        pill: color32(pill),
        pill_hover: color32(pill_hover),
        close_hover: color32(close_hover),
        card: color32(card),
        card_header: color32(card_header),
        card_hover: color32(card_hover),
        card_edge: edge(Role::CardEdge),
        preview_edge: edge(Role::PreviewEdge),
        divider: edge(Role::Divider),
        scrim: Color32::from_black_alpha(scrim_alpha(well, &[bg, well, menu_bar])),
        scroll_track: edge(Role::ScrollTrack),
        scroll_thumb: edge(Role::ScrollThumb),
        failed_mark: color32(ensure_contrast(
            scheme.palette[1],
            &[bg],
            MIN_MARK_CONTRAST,
            dark,
        )),
        accent: color32(accent),
        accent_text: color32(accent_text),
        scope_fill: color32(scope_fill),
        scope_text: color32(scope_text),
        tab_text: color32(guard(
            mix(fg, bg, 0.10),
            &[tab, tab_hover, pill, pill_hover],
        )),
        tab_active_text: color32(guard(text, &[tab_active])),
        strong: color32(outread(strong, text, &unfilled, dark)),
        text: color32(text),
        // Also a field's placeholder (the Overview's search box).
        dim: color32(dim_text(
            scheme.palette[8],
            text,
            (menu_bar, bg),
            &[menu_bar, well, popup, menu, field, git_panel],
            dark,
        )),
        card_dim: color32(dim_text(
            scheme.palette[8],
            text,
            (menu_bar, bg),
            &[card, card_header, card_hover, selection],
            dark,
        )),
        status_text: inks::status_text(&rows, dark),
        warn_text: color32(inks::warn_text(
            &[well, hover, selection, popup, git_panel, field],
            dark,
        )),
        error_text: color32(inks::error_text(&[well, popup, field, git_panel], dark)),
        link_text: color32(inks::link_text(&[well, popup, git_panel, field], dark)),
        highlight: color32(highlight),
        highlight_text: color32(highlight_text),
        dark,
    }
}

/// The link colours the grid draws: `(hover, armed)`. A hovered link's underline takes the quiet
/// `dim` text colour; an armed link's text and underline take the accent egui's visuals give selected
/// text (light blue on a dark chrome, dark blue on a light one), moved where it would not read on
/// `terminal`, the scheme's background. That is not always `field`, which moves off it on a mid
/// tone. Worked out once per scheme change, when the window gives them to the renderer.
#[must_use]
pub fn link_colors(colors: &ChromeColors, terminal: Rgb) -> (Rgb, Rgb) {
    (rgb(colors.dim), inks::armed_link(terminal, colors.dark))
}

#[cfg(test)]
mod tests;
