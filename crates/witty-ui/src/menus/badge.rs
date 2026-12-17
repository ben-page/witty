//! The badge of a menu letter (see `hints`): its keycap, drawn as its own
//! shapes in a slot before a title's or an entry's text, so the text never
//! moves when the badge changes.
//!
//! The widget that shows a badge paints it, through a shared closure. Each
//! keycap has one for each way it is drawn (lit, faint), made once for a font
//! and a set of colours and kept ([`BadgePaints`]), so a badge allocates
//! nothing per frame. They hold no galley: the letter is kept text.

use std::sync::Arc;

use egui::{
    Align2, Atom, AtomExt, AtomKind, AtomPaintArgs, Atoms, Color32, CornerRadius, FontId,
    IntoAtoms, Rect, Stroke, StrokeKind, Ui, Vec2,
};

use super::hints::{Badge, HintFacts, entry_badge};
use super::tree::Entry;
use crate::chrome::ChromeColors;
use crate::kept_text;

/// Every letter or digit a badge shows; the widest sets the slot's width.
const KEYCAPS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
/// The letter's size beside the text's (the mockup: 10.5 px beside 13 px).
const BADGE_SCALE: f32 = 0.8;
/// Space inside the keycap, beside and above and below the letter.
const BADGE_PAD: Vec2 = egui::vec2(2.0, 1.0);
/// Room after the keycap, added to the button's own gap between its parts.
const BADGE_GAP: f32 = 2.0;
/// The keycap's corner radius.
const BADGE_RADIUS: u8 = 3;

/// Each of [`KEYCAPS`], as the text it is drawn with.
fn keycaps() -> impl Iterator<Item = &'static str> {
    KEYCAPS.split_inclusive(|_| true)
}

/// The badge slot: its size and the letter's font. The slot is as wide as
/// the widest letter's keycap, so every badge takes the same room.
#[derive(Clone)]
struct BadgeSlot {
    /// The keycap's box.
    size: Vec2,
    /// The letter's font.
    font: FontId,
}

impl BadgeSlot {
    /// The slot beside a text in the font `text`.
    fn beside(ui: &Ui, text: &FontId) -> Self {
        let font = FontId::new(text.size * BADGE_SCALE, text.family.clone());
        let measure = |cap: &str| kept_text::text(ui.ctx(), cap, &font).size();
        let glyph = keycaps().map(measure).fold(Vec2::ZERO, Vec2::max);
        let height = glyph.y + 2.0 * BADGE_PAD.y;
        Self {
            size: egui::vec2((glyph.x + 2.0 * BADGE_PAD.x).max(height), height),
            font,
        }
    }
}

/// Paints one keycap where its widget puts it.
type BadgePaint = Arc<dyn Fn(&Ui, AtomPaintArgs) + Send + Sync>;

/// Every keycap's closures, and what they were made for.
struct BadgePaints {
    /// The font of the texts the badges stand beside.
    text: FontId,
    /// The pixel density the slot was measured at.
    ppp: f32,
    /// The chrome's colours.
    colors: ChromeColors,
    /// The badge slot.
    slot: BadgeSlot,
    /// For each of [`KEYCAPS`], in its order: lit, then faint.
    caps: Vec<[BadgePaint; 2]>,
}

impl BadgePaints {
    /// The paints for `ui`'s button text and `colors`: the context's while
    /// the font, the pixel density and the colours are equal, else made anew
    /// and kept there.
    fn of(ui: &Ui, colors: &ChromeColors) -> Arc<Self> {
        let text = egui::TextStyle::Button.resolve(ui.style());
        let ppp = ui.ctx().pixels_per_point();
        let id = egui::Id::unique("witty-badge-paints");
        if let Some(kept) = ui.data(|d| d.get_temp::<Arc<Self>>(id))
            && kept.text == text
            && kept.ppp.to_bits() == ppp.to_bits()
            && kept.colors == *colors
        {
            return kept;
        }
        let slot = BadgeSlot::beside(ui, &text);
        let paint = |cap: &'static str, lit: bool| -> BadgePaint {
            let (slot, colors) = (slot.clone(), *colors);
            Arc::new(move |ui, args| paint_keycap(ui, &slot, &colors, cap, lit, args))
        };
        let made = Arc::new(Self {
            caps: keycaps()
                .map(|cap| [paint(cap, true), paint(cap, false)])
                .collect(),
            text,
            ppp,
            colors: *colors,
            slot,
        });
        ui.data_mut(|d| d.insert_temp(id, Arc::clone(&made)));
        made
    }

    /// The closure for `letter`'s keycap; none for a letter not in
    /// [`KEYCAPS`].
    fn get(&self, letter: char, lit: bool) -> Option<&BadgePaint> {
        let cap = letter.to_ascii_uppercase();
        let [on, off] = self.caps.get(KEYCAPS.chars().position(|c| c == cap)?)?;
        Some(if lit { on } else { off })
    }
}

/// What a frame's badges are drawn with: the kept paints, and the facts that
/// decide each badge.
pub(super) struct BadgeLook {
    paints: Arc<BadgePaints>,
    facts: HintFacts,
}

impl BadgeLook {
    /// The badges beside `ui`'s button text, in `colors`.
    pub(super) fn of(ui: &Ui, colors: &ChromeColors, facts: HintFacts) -> Self {
        Self {
            paints: BadgePaints::of(ui, colors),
            facts,
        }
    }

    /// The badge `badge` of `letter`, if it takes any room. With no letter,
    /// or one that is not in [`KEYCAPS`], a badge that shows keeps its room
    /// empty, so the label after it lines up with its neighbours'.
    fn atom(&self, badge: Badge, letter: Option<char>) -> Option<Atom<'static>> {
        let lit = match badge {
            Badge::None => return None,
            Badge::Space => None,
            Badge::Lit => Some(true),
            Badge::Faint => Some(false),
        };
        let paint = lit.and_then(|lit| self.paints.get(letter?, lit));
        let kind = match paint {
            Some(paint) => AtomKind::Paint(paint.clone()),
            None => AtomKind::Empty,
        };
        let size = self.paints.slot.size;
        Some(Atom::from(kind).atom_size(egui::vec2(size.x + BADGE_GAP, size.y)))
    }

    /// `label` after the badge `badge` of `letter`.
    pub(super) fn labelled<'a>(
        &self,
        badge: Badge,
        letter: Option<char>,
        label: impl IntoAtoms<'a>,
    ) -> Atoms<'a> {
        let mut atoms = label.into_atoms();
        if let Some(badge) = self.atom(badge, letter) {
            atoms.push_left(badge);
        }
        atoms
    }

    /// An entry's badge and label in a menu opened `by_keyboard` or with the
    /// mouse ([`entry_badge`]).
    pub(super) fn entry<'a>(&self, e: &'a Entry, by_keyboard: bool) -> Atoms<'a> {
        let badge = entry_badge(self.facts, by_keyboard, e.enabled());
        self.labelled(badge, e.letter, e.label.as_str())
    }
}

/// Paints the keycap of `cap` at the left of `args`' rect. Lit: the `hint_lit`
/// fill, a `hint_lit_edge` border and a `strong` letter. Faint: no fill, a
/// `hint_edge` outline and a `dim` letter, `text` while its widget is hovered
/// or open (its own text then turns from `text` to `strong`, and `dim` is not
/// guarded on those fills), `highlight_text` on a highlighted row, whose own
/// text it is.
fn paint_keycap(
    ui: &Ui,
    slot: &BadgeSlot,
    c: &ChromeColors,
    cap: &str,
    lit: bool,
    args: AtomPaintArgs,
) {
    let widget_text = args.fallback_text_color;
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
    let at = args.rect.left_center() - egui::vec2(0.0, slot.size.y / 2.0);
    let keycap = Rect::from_min_size(at, slot.size);
    let painter = ui.painter();
    painter.rect(
        keycap,
        CornerRadius::same(BADGE_RADIUS),
        fill,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    let centre = Align2::CENTER_CENTER;
    kept_text::paint(painter, keycap.center(), centre, cap, &slot.font, ink);
}

#[cfg(test)]
mod tests {
    use egui::{Button, Pos2, Shape, pos2, vec2};
    use witty_config::MenuHints;
    use witty_platform::conformance::allocations;

    use super::*;
    use crate::test_frame::{HeadlessUi, settled_costs};

    const FACTS: HintFacts = HintFacts {
        witty_mode: true,
        hints: MenuHints::Always,
        held: false,
    };

    fn colors(scheme: &str) -> ChromeColors {
        crate::chrome::chrome_colors(&witty_config::scheme(scheme).expect("built in"))
    }

    fn window() -> HeadlessUi {
        HeadlessUi::new(vec2(400.0, 300.0))
    }

    /// Makes the badge `badge` of `t` in `look` and paints it at `at`, on a
    /// widget at rest.
    fn paint(ui: &Ui, look: &BadgeLook, badge: Badge, at: Pos2) {
        let atom = look.atom(badge, Some('t')).expect("it takes room");
        let AtomKind::Paint(paint) = atom.kind else {
            panic!("{badge:?} draws nothing");
        };
        paint(
            ui,
            AtomPaintArgs {
                rect: Rect::from_min_size(at, atom.size.expect("it has a size")),
                fallback_text_color: look.paints.colors.text,
            },
        );
    }

    #[test]
    fn painting_a_badge_allocates_nothing() {
        let (mut h, colors) = (window(), colors("crisp-dark"));
        let costs = settled_costs(|| {
            let mut costs = [0; 3];
            h.frame(Vec::new(), |ui| {
                let (look, kept) = allocations(|| BadgeLook::of(ui, &colors, FACTS));
                let [lit, faint] = [Badge::Lit, Badge::Faint]
                    .map(|badge| allocations(|| paint(ui, &look, badge, pos2(50.0, 50.0))).1);
                costs = [kept, lit, faint];
            });
            costs
        });
        assert_eq!(costs, [0; 3], "the look, a lit badge, a faint one");
    }

    #[test]
    fn a_drawn_badge_costs_what_its_empty_room_costs() {
        let (mut h, colors) = (window(), colors("crisp-dark"));
        let [empty, faint, lit] = settled_costs(|| {
            let mut costs = [0; 3];
            h.frame(Vec::new(), |ui| {
                let look = BadgeLook::of(ui, &colors, FACTS);
                costs = [Badge::Space, Badge::Faint, Badge::Lit].map(|badge| {
                    let title = || Button::new(look.labelled(badge, Some('t'), "Tab"));
                    allocations(|| ui.add(title())).1
                });
            });
            costs
        });
        assert_eq!((faint, lit), (empty, empty), "faint and lit, empty room");
    }

    /// What a badge was drawn as: the keycap's rect, its fill and its edge,
    /// the letter's ink and its size.
    type Look = (Rect, Color32, Color32, Color32, Vec2);

    /// One frame of a lit and a faint badge in `colors`: how they look.
    fn looks(h: &mut HeadlessUi, colors: &ChromeColors) -> Vec<Look> {
        let drawn = h.frame(Vec::new(), |ui| {
            let look = BadgeLook::of(ui, colors, FACTS);
            paint(ui, &look, Badge::Lit, pos2(50.0, 50.0));
            paint(ui, &look, Badge::Faint, pos2(50.0, 100.0));
        });
        let shapes: Vec<_> = drawn.shapes.iter().map(|cs| &cs.shape).collect();
        let badge = |pair: &[&Shape]| match pair {
            [Shape::Rect(r), Shape::Text(t)] => Some((
                r.rect,
                r.fill,
                r.stroke.color,
                t.fallback_color,
                t.galley.size(),
            )),
            _ => None,
        };
        shapes.windows(2).filter_map(badge).collect()
    }

    #[test]
    fn new_colours_or_a_new_zoom_redraw_the_badges() {
        let (dark, light) = (colors("crisp-dark"), colors("crisp-light"));
        // A window that starts with these colours at this scale.
        let started = |colors: &ChromeColors, zoom: f32| {
            let mut h = window();
            h.ctx.set_zoom_factor(zoom);
            // A zoom applies from the next frame.
            h.frame(Vec::new(), |_| {});
            looks(&mut h, colors)
        };
        let want = [(dark, 1.0), (light, 1.0), (light, 1.3)].map(|(c, z)| started(&c, z));
        assert_eq!(want[0].len(), 2, "a lit and a faint badge");
        assert_ne!(want[0], want[1], "the colours differ");
        assert_ne!(want[1], want[2], "the sizes differ");

        let mut h = window();
        h.frame(Vec::new(), |_| {});
        assert_eq!(looks(&mut h, &dark), want[0]);
        assert_eq!(looks(&mut h, &light), want[1], "new colours");
        h.ctx.set_zoom_factor(1.3);
        h.frame(Vec::new(), |_| {});
        assert_eq!(looks(&mut h, &light), want[2], "a new zoom");
    }
}
