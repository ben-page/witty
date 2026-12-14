//! The chrome's colours: [`ChromeColors`] built from a colour scheme's
//! perceptual roles (the sibling `roles`), the contrast guard that keeps text
//! readable on its fills, and the link colours. Pure functions of the scheme;
//! the egui styles built from them are in the parent.

use egui::{Color32, Visuals};
use jetty_config::{ColorScheme, Rgb};

use super::oklab::lightness;
use super::roles::{self, MIN_SURFACE_GAP, Role};
use crate::status::colours::NEEDS_YOU;

/// Minimum WCAG contrast ratio of chrome text against the chrome fills.
pub(crate) const MIN_CONTRAST: f32 = 4.5;

/// How far the scope pill's fill moves from the well toward its amber, in
/// percent, at most.
const SCOPE_TINT: u8 = 16;

/// The Overview scrim's least opacity (black, out of 255): about 50%.
const SCRIM_ALPHA: u8 = 128;

/// The chrome's colours, derived from a colour scheme by [`chrome_colors`].
/// Fills and edges are steps in perceived lightness from the surface they sit
/// on: raised surfaces lighter, recessed ones darker, edges toward the text;
/// the bar shade is lighter than the terminal on a dark scheme and darker on
/// a light one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChromeColors {
    /// The menu bar, raised from the terminal: the activity panel's fill
    /// and the ground of the Overview button's badge.
    pub menu_bar: Color32,
    /// The bar shade, one for all: the tab bar, the settings pane and the
    /// Overview sheet. Lighter than the terminal on a dark scheme, clearly
    /// darker on a light one.
    pub well: Color32,
    /// Text fields, drop-downs and the segmented control's trough: the
    /// terminal's background, kept apart from `well` (inset in the settings
    /// pane on a dark scheme) and `popup`.
    pub field: Color32,
    /// A field's 1-point border.
    pub field_edge: Color32,
    /// A hovered widget's fill: a step from `menu_bar` toward the text, kept
    /// apart from `well` too (a hovered Overview row off a card).
    pub hover: Color32,
    /// A pressed or active widget's fill: past `hover`.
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
    /// A hovered row in a menu: a step from `menu` toward the text.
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
    /// An unselected tab at rest: a pill raised from `well` (on 17 dark
    /// mid greys, #414141 to #4e4e4e and #575757 to #595959, it sits under
    /// `well` instead, still the surface gap apart, #593); on a light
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
    /// The Overview's scrim over the window behind its sheet: black, about
    /// half opaque, more where a surface it dims would come within
    /// `MIN_SURFACE_GAP` of the sheet (`well`); see [`scrim_alpha`].
    pub scrim: Color32,
    /// A chrome scroll bar's track.
    pub scroll_track: Color32,
    /// A chrome scroll bar's thumb.
    pub scroll_thumb: Color32,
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
    /// `menu` and `field`: draw it on unfilled chrome, in pop-ups, in menus
    /// and as a field's placeholder, never on a `hover` or `active` fill (use
    /// `text` there, or `card_dim` in an Overview card).
    pub dim: Color32,
    /// De-emphasised text inside an Overview card, from the same source as
    /// `dim`; readable on `card`, `card_header`, `card_hover` and `selection`
    /// (a card's rows at rest, selected and hovered, and a selected header).
    /// `text` sits at the contrast floor on `selection`, so this reads level
    /// with `text` there.
    pub card_dim: Color32,
    /// The chrome is dark: white contrasts more with the terminal's
    /// background than black does. Text is guarded toward white on a dark
    /// chrome, toward black on a light one, edges step lighter on a dark
    /// chrome and darker on a light one, and egui's dark or light visuals are
    /// the base.
    pub dark: bool,
}

/// Per channel `round(a + (b - a) * t)`: `a` moved the fraction `t` toward `b`.
#[must_use]
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let ch = |x: u8, y: u8| {
        let v = f32::from(x) + (f32::from(y) - f32::from(x)) * t;
        // Clamped to a byte, so the cast cannot truncate.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let b = v.round().clamp(0.0, 255.0) as u8;
        b
    };
    Rgb(ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

pub(super) fn linear(v: u8) -> f32 {
    let s = f32::from(v) / 255.0;
    if s <= 0.03928 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance.
fn luminance(c: Rgb) -> f32 {
    0.2126 * linear(c.0) + 0.7152 * linear(c.1) + 0.0722 * linear(c.2)
}

/// WCAG contrast ratio, 1.0 to 21.0.
pub(crate) fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `color`, moved toward white (`dark` chrome) or black (light chrome) in
/// half-percent steps until its contrast against every fill is at least
/// `min`; unchanged when it already is.
///
/// A scheme's own colours do not always read on its chrome: solarized-dark's
/// bright black is its background, so the dim text would vanish. The guard
/// keeps the scheme's hue and moves as little as it can.
fn ensure_contrast(color: Rgb, fills: &[Rgb], min: f32, dark: bool) -> Rgb {
    toward_extreme(color, dark, |c| {
        fills.iter().all(|&f| contrast(c, f) >= min)
    })
}

/// `color`, moved toward white (`dark` chrome) or black (light chrome) in
/// half-percent steps until it reads at least as strongly as `than` on every
/// fill; unchanged when it already does.
pub(super) fn outread(color: Rgb, than: Rgb, fills: &[Rgb], dark: bool) -> Rgb {
    toward_extreme(color, dark, |c| {
        fills.iter().all(|&f| contrast(c, f) >= contrast(than, f))
    })
}

/// `color` if `ok` holds for it, else the first half-percent step from it
/// toward white (`dark` chrome) or black (light chrome) for which `ok` holds;
/// the extreme itself when none does. Half-percent steps land close to the
/// floor: two colours guarded on the same fill (`text`, `card_dim`) then read
/// level instead of one a whole step stronger.
fn toward_extreme(color: Rgb, dark: bool, ok: impl Fn(Rgb) -> bool) -> Rgb {
    if ok(color) {
        return color;
    }
    let target = if dark {
        Rgb(255, 255, 255)
    } else {
        Rgb(0, 0, 0)
    };
    (1u8..=200)
        .map(|k| mix(color, target, f32::from(k) / 200.0))
        .find(|&c| ok(c))
        .unwrap_or(target)
}

/// De-emphasised text on `fills`: the scheme's bright black, guarded to
/// [`MIN_CONTRAST`], when it reads weaker than `text` on `bar`. Where it reads
/// stronger (solarized-light's bright black is its darkest colour), `text`
/// moved toward `bg` in 1% steps as far as [`MIN_CONTRAST`] on every fill
/// allows: the faintest readable colour on that line, so the step down from
/// `text` is as large as the floor permits.
fn dim_text(bright_black: Rgb, text: Rgb, (bar, bg): (Rgb, Rgb), fills: &[Rgb], dark: bool) -> Rgb {
    if contrast(bright_black, bar) <= contrast(text, bar) {
        return ensure_contrast(bright_black, fills, MIN_CONTRAST, dark);
    }
    let ok = |c: Rgb| fills.iter().all(|&f| contrast(c, f) >= MIN_CONTRAST);
    (1u8..=100)
        .map(|k| mix(text, bg, f32::from(k) / 100.0))
        .take_while(|&c| ok(c))
        .last()
        .unwrap_or(text)
}

/// The scope pill's fill and text on `well`: the fill moved from `well`
/// toward `amber` by [`SCOPE_TINT`] percent, or less where white (`dark`
/// chrome) or black text would not read on it (on a mid grey well, a step
/// toward a bright amber would leave no room); the text `amber` guarded on
/// the fill by [`ensure_contrast`].
fn scope_colors(well: Rgb, amber: Rgb, dark: bool) -> (Rgb, Rgb) {
    let extreme = if dark {
        Rgb(255, 255, 255)
    } else {
        Rgb(0, 0, 0)
    };
    let fill = (0..=SCOPE_TINT)
        .rev()
        .map(|k| mix(well, amber, f32::from(k) / 100.0))
        .find(|&f| contrast(extreme, f) >= MIN_CONTRAST)
        .unwrap_or(well);
    (fill, ensure_contrast(amber, &[fill], MIN_CONTRAST, dark))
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

/// A scheme colour as egui's.
pub(crate) fn color32(c: Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

/// [`contrast`] of two egui colours (alpha ignored).
pub(crate) fn contrast32(a: Color32, b: Color32) -> f32 {
    contrast(Rgb(a.r(), a.g(), a.b()), Rgb(b.r(), b.g(), b.b()))
}

/// The hint badges' and pill's fills on `bar`: `(hint_lit, hint_lit_edge, pill_on)`.
/// The lit border steps from `bar` toward the accent egui's visuals give selected text, as
/// [`link_colors`] does; the lit and pill fills toward the saturated blue egui fills a selection
/// with, after a step toward the text so the fill reads lit, not dark: the pale accent would mostly lighten.
fn hint_fills(bar: Rgb, fg: Rgb, dark: bool) -> (Rgb, Rgb, Rgb) {
    let sel = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    }
    .selection;
    let rgb = |c: Color32| Rgb(c.r(), c.g(), c.b());
    let (accent, tint) = (rgb(sel.stroke.color), rgb(sel.bg_fill));
    (
        mix(mix(bar, fg, 0.10), tint, 0.14),
        mix(bar, accent, 0.62),
        mix(mix(bar, fg, 0.08), tint, 0.10),
    )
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
        let a = NEEDS_YOU;
        Rgb(a.r(), a.g(), a.b())
    } else {
        Rgb(0x9a, 0x67, 0x00)
    };
    let (scope_fill, scope_text) = scope_colors(well, amber, dark);
    ChromeColors {
        menu_bar: color32(menu_bar),
        well: color32(well),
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
        scrim: Color32::from_black_alpha(scrim_alpha(well, &[bg, well, menu_bar])),
        scroll_track: edge(Role::ScrollTrack),
        scroll_thumb: edge(Role::ScrollThumb),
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
            &[menu_bar, well, popup, menu, field],
            dark,
        )),
        card_dim: color32(dim_text(
            scheme.palette[8],
            text,
            (menu_bar, bg),
            &[card, card_header, card_hover, selection],
            dark,
        )),
        dark,
    }
}

/// The link colours the grid draws: `(hover, armed)`. A hovered link's underline takes the quiet
/// `dim` text colour; an armed link's text and underline take the accent egui's visuals give selected
/// text (light blue on a dark chrome, dark blue on a light one).
#[must_use]
pub fn link_colors(colors: &ChromeColors) -> (Rgb, Rgb) {
    let accent = if colors.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    }
    .selection
    .stroke
    .color;
    let rgb = |c: Color32| Rgb(c.r(), c.g(), c.b());
    (rgb(colors.dim), rgb(accent))
}

#[cfg(test)]
mod tests;
