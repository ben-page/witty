//! The badge of a menu letter (see `hints`): its keycap, drawn as its own
//! shapes in a slot before a title's or an entry's text, so the text never
//! moves when the badge changes.

use egui::{
    Align2, Atom, AtomExt, Atoms, Color32, CornerRadius, FontId, Rect, Stroke, StrokeKind, Ui, Vec2,
};

use super::hints::{Badge, HintFacts, entry_badge};
use super::tree::Entry;
use crate::chrome::ChromeColors;

/// The badge slot: its size, measured once per font size and pixel density
/// and kept in the context (as `OverviewSizes` keeps its measures), and the
/// letter's font. The slot is as wide as the widest letter's keycap, so
/// every badge takes the same room.
#[derive(Clone)]
pub(super) struct BadgeSlot {
    /// The keycap's box.
    size: Vec2,
    /// The letter's font.
    font: FontId,
}

/// Every letter or digit a badge shows, measured for the widest.
const KEYCAPS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
/// The letter's size beside the text's (the mockup: 10.5 px beside 13 px).
const BADGE_SCALE: f32 = 0.8;
/// Space inside the keycap, beside and above and below the letter.
const BADGE_PAD: Vec2 = egui::vec2(2.0, 1.0);
/// Room after the keycap, added to the button's own gap between its parts.
const BADGE_GAP: f32 = 2.0;
/// The keycap's corner radius.
const BADGE_RADIUS: u8 = 3;

impl BadgeSlot {
    pub(super) fn of(ui: &Ui) -> Self {
        let text = egui::TextStyle::Button.resolve(ui.style());
        let key = (text.size.to_bits(), ui.ctx().pixels_per_point().to_bits());
        let id = egui::Id::unique("jetty-badge-slot");
        if let Some((k, slot)) = ui.data(|d| d.get_temp::<((u32, u32), Self)>(id))
            && k == key
            && slot.font.family == text.family
        {
            return slot;
        }
        let font = FontId::new(text.size * BADGE_SCALE, text.family);
        let painter = ui.painter();
        let measure = |c: char| {
            painter
                .layout_no_wrap(c.to_string(), font.clone(), Color32::WHITE)
                .size()
        };
        let glyph = KEYCAPS.chars().map(measure).fold(Vec2::ZERO, Vec2::max);
        let height = glyph.y + 2.0 * BADGE_PAD.y;
        let slot = Self {
            size: egui::vec2((glyph.x + 2.0 * BADGE_PAD.x).max(height), height),
            font,
        };
        ui.data_mut(|d| d.insert_temp(id, (key, slot.clone())));
        slot
    }
}

/// What a badge is drawn with: the slot, the chrome's colours and the facts
/// that decide each badge.
#[derive(Clone)]
pub(super) struct BadgeLook {
    pub(super) slot: BadgeSlot,
    pub(super) colors: ChromeColors,
    pub(super) facts: HintFacts,
}

impl BadgeLook {
    /// `label` after the badge `badge` of `letter`. With no letter, a badge
    /// that shows keeps its room empty, so the label lines up with its
    /// neighbours'.
    pub(super) fn labelled<'a>(
        &self,
        badge: Badge,
        letter: Option<char>,
        label: &'a str,
    ) -> Atoms<'a> {
        let room = egui::vec2(self.slot.size.x + BADGE_GAP, self.slot.size.y);
        let mut atoms = Atoms::new(label);
        let lit = match (badge, letter) {
            (Badge::None, _) => return atoms,
            (Badge::Space, _) | (_, None) => {
                atoms.push_left(Atom::default().atom_size(room));
                return atoms;
            }
            (Badge::Lit, Some(_)) => true,
            (Badge::Faint, Some(_)) => false,
        };
        let cap = letter.map_or(' ', |l| l.to_ascii_uppercase());
        let look = self.clone();
        atoms.push_left(Atom::paint(room, move |ui, args| {
            look.paint(ui, args.rect, cap, lit, args.fallback_text_color);
        }));
        atoms
    }

    /// An entry's badge and label in a menu opened `by_keyboard` or with the
    /// mouse ([`entry_badge`]).
    pub(super) fn entry<'a>(&self, e: &'a Entry, by_keyboard: bool) -> Atoms<'a> {
        let badge = entry_badge(self.facts, by_keyboard, e.enabled());
        self.labelled(badge, e.letter, &e.label)
    }

    /// Paints the keycap of `cap` at the left of `rect`. Lit: the `hint_lit`
    /// fill, a `hint_lit_edge` border and a `strong` letter. Faint: no fill,
    /// a `hint_edge` outline and a `dim` letter, `text` while its widget is
    /// hovered or open (its own text then turns from `text` to `strong`, and
    /// `dim` is not guarded on those fills), `highlight_text` on a highlighted
    /// row, whose own text it is.
    fn paint(&self, ui: &Ui, rect: Rect, cap: char, lit: bool, widget_text: Color32) {
        let c = &self.colors;
        let (fill, edge, ink) = if lit {
            (c.hint_lit, c.hint_lit_edge, c.strong)
        } else if widget_text == c.highlight_text {
            // Where `text` or `strong` is the same colour it reads too.
            (Color32::TRANSPARENT, c.hint_edge, c.highlight_text)
        } else if widget_text == c.text {
            // Relies on `strong` differing from `text` on every scheme
            // (`chrome` tests `strong_and_text_tell_the_widget_states_apart`).
            (Color32::TRANSPARENT, c.hint_edge, c.dim)
        } else {
            (Color32::TRANSPARENT, c.hint_edge, c.text)
        };
        let size = self.slot.size;
        let keycap = Rect::from_min_size(rect.left_center() - egui::vec2(0.0, size.y / 2.0), size);
        let painter = ui.painter();
        painter.rect(
            keycap,
            CornerRadius::same(BADGE_RADIUS),
            fill,
            Stroke::new(1.0, edge),
            StrokeKind::Inside,
        );
        painter.text(
            keycap.center(),
            Align2::CENTER_CENTER,
            cap,
            self.slot.font.clone(),
            ink,
        );
    }
}
