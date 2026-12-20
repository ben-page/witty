//! Drawing the palette: [`show`] draws it as a modal and takes its keys and
//! mouse.

use egui::{Align2, Color32, FontId, Id, Key, Modal, Modifiers, Sense, TextEdit, Vec2};
use witty_config::Chord;

use super::{Palette, PaletteEntry, PaletteOutcome};
use crate::chrome::{ChromeColors, text_field};
use crate::command::WindowFacts;
use crate::shortcuts::chord_matches;

/// Rows one page key moves.
pub(super) const PAGE: isize = 12;
const WIDTH: f32 = 560.0;
const ROW_HEIGHT: f32 = 24.0;

/// The shortcut text's colour: weak on a plain row, `highlight_text` on the
/// highlighted row (weak text has too little contrast there).
pub(super) fn shortcut_color(colors: &ChromeColors, highlighted: bool) -> Color32 {
    if highlighted {
        colors.highlight_text
    } else {
        colors.dim
    }
}

/// The palette's modal (an egui `Area`, in egui's memory).
pub(crate) fn modal_id() -> Id {
    Id::unique("witty-palette")
}

/// What the keys of this frame asked for.
struct Keys {
    close: bool,
    enter: bool,
}

/// Takes the palette's keys before the text field sees them, moving the
/// selection over rows `enabled` accepts. The toggle chord counts only as a
/// fresh press (not a key-repeat while held) after the palette's first frame.
fn take_keys(
    ctx: &egui::Context,
    p: &mut Palette,
    toggle_chord: Option<&Chord>,
    fresh: bool,
    enabled: impl Fn(&PaletteEntry) -> bool + Copy,
) -> Keys {
    let mut keys = Keys {
        close: false,
        enter: false,
    };
    ctx.input_mut(|i| {
        if let Some(chord) = toggle_chord.filter(|_| !fresh) {
            keys.close |= i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key, physical_key, pressed: true, repeat: false, modifiers }
                    if chord_matches(chord, *key, *physical_key, *modifiers))
            });
        }
        keys.close |= i.consume_key(Modifiers::NONE, Key::Escape);
        keys.enter = i.consume_key(Modifiers::NONE, Key::Enter);
        for (key, delta) in [
            (Key::ArrowUp, -1),
            (Key::ArrowDown, 1),
            (Key::PageUp, -PAGE),
            (Key::PageDown, PAGE),
        ] {
            while i.consume_key(Modifiers::NONE, key) {
                p.move_selection(delta, enabled);
            }
        }
    });
    keys
}

/// What the mouse did over the rows.
#[derive(Default)]
struct RowMouse {
    hover: Option<usize>,
    click: Option<usize>,
}

/// Draws the visible rows. A row `enabled` refuses is drawn weak and takes
/// neither hover nor click. Any row whose name was cut shows it whole, from
/// `facts`, while the mouse rests on it.
fn draw_rows(
    ui: &mut egui::Ui,
    p: &Palette,
    facts: &WindowFacts<'_>,
    width: f32,
    colors: &ChromeColors,
    enabled: impl Fn(&PaletteEntry) -> bool,
) -> RowMouse {
    let mut mouse = RowMouse::default();
    let moved = ui.input(|i| i.pointer.delta() != Vec2::ZERO);
    for (pos, entry) in p.visible() {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::click());
        let on = enabled(entry);
        let selected = p.selected == Some(pos);
        if selected {
            ui.painter().rect_filled(rect, 3.0, colors.highlight);
        }
        let font = FontId::proportional(14.0);
        // A row that cannot run is faded as the menus fade a disabled entry.
        let mut painter = ui.painter().clone();
        if !on {
            painter.multiply_opacity(ui.visuals().disabled_alpha());
        }
        painter.text(
            rect.left_center() + Vec2::new(6.0, 0.0),
            Align2::LEFT_CENTER,
            &entry.label,
            font.clone(),
            if selected {
                colors.highlight_text
            } else {
                colors.strong
            },
        );
        if let Some(shortcut) = &entry.shortcut {
            painter.text(
                rect.right_center() - Vec2::new(6.0, 0.0),
                Align2::RIGHT_CENTER,
                shortcut,
                font,
                shortcut_color(colors, selected),
            );
        }
        if let Some(uncut) = entry.uncut {
            uncut.tooltip(&resp, facts);
        }
        if on && resp.hovered() && moved {
            mouse.hover = Some(pos);
        }
        if on && resp.clicked() {
            mouse.click = Some(pos);
        }
    }
    mouse
}

/// Draws the palette as a modal and handles its keys and mouse.
///
/// A row whose target resolves to nothing against `facts` (the window as it
/// is this frame) is drawn disabled: it matches and keeps its place, but the
/// selection skips it and a click on it does nothing.
pub fn show(
    ctx: &egui::Context,
    p: &mut Palette,
    facts: &WindowFacts<'_>,
    toggle_chord: Option<&Chord>,
    colors: &ChromeColors,
) -> PaletteOutcome {
    let enabled = |e: &PaletteEntry| e.target.resolve(facts).is_some();
    p.settle(enabled);
    let fresh = std::mem::replace(&mut p.fresh, false);
    let keys = take_keys(ctx, p, toggle_chord, fresh, enabled);
    if keys.close {
        return PaletteOutcome::Close;
    }
    if keys.enter {
        return p.chosen().map_or(PaletteOutcome::Open, |e| {
            PaletteOutcome::Run(e.target.clone())
        });
    }

    let frame = crate::chrome::dialog_frame(ctx);
    let width =
        (WIDTH.min(ctx.content_rect().width() * 0.9) - frame.total_margin().sum().x).max(1.);
    let mut query = std::mem::take(&mut p.query);
    let mut changed = false;
    let mut mouse = RowMouse::default();
    let res = Modal::new(modal_id()).frame(frame).show(ctx, |ui| {
        ui.set_width(width);
        let edit = text_field(
            ui,
            colors,
            TextEdit::singleline(&mut query)
                .desired_width(f32::INFINITY)
                .hint_text("Type a command"),
        );
        if !edit.has_focus() {
            edit.request_focus();
        }
        changed = edit.changed();
        ui.add_space(8.0);
        mouse = draw_rows(ui, p, facts, width, colors, enabled);
    });
    if changed {
        p.set_query(&query, enabled);
    } else {
        p.query = query;
    }
    if let Some(pos) = mouse.hover {
        p.selected = Some(pos);
    }
    if let Some(&i) = mouse.click.and_then(|pos| p.matches.get(pos)) {
        return PaletteOutcome::Run(p.entries[i].target.clone());
    }
    if res.backdrop_response.clicked() {
        return PaletteOutcome::Close;
    }
    PaletteOutcome::Open
}
