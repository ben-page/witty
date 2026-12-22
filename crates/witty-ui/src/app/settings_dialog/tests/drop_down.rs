//! The names drop-down lays out only the rows in its popup's view. Each test
//! runs one input through two contexts: one draws the window's `names`, the
//! other the whole list with every row a widget (the drop-down as it was,
//! [`every_row`]). Every frame of the two must draw the same shapes and pick
//! the same value: the same rows in view, the same popup size and scroll
//! range, the same highlight, and the same choice by click or key.

use std::sync::Arc;

use egui::{
    Context, Event, FullOutput, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, RawInput,
    TouchPhase, vec2,
};
use witty_config::SettingValue;

use super::*;
use crate::app::test_support::{shapes, text, window};
use crate::chrome::{ChromeColors, apply_style, chrome_colors, install_fonts};
use crate::test_frame::{FOREIGN, HasForeign};

/// The ids' salt, as a setting's key is.
const KEY: &str = "font.emoji_family";
const EMPTY: &str = "System default";

/// The drop-down as it was before its rows were laid out by view: every row
/// a widget each frame.
fn every_row(
    ui: &mut egui::Ui,
    now: &str,
    list: &[String],
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    let shown = if now.is_empty() { EMPTY } else { now };
    let unknown = !now.is_empty() && !list.iter().any(|n| n == now);
    crate::app::settings_dialog::drop_down::drop_down(ui, KEY, shown, chrome, |ui| {
        let mut picked = None;
        if ui.selectable_label(now.is_empty(), EMPTY).clicked() {
            picked = Some(String::new());
        }
        if unknown && ui.selectable_label(true, now).clicked() {
            picked = Some(now.to_owned());
        }
        for n in list {
            if ui.selectable_label(n == now, n.as_str()).clicked() {
                picked = Some(n.clone());
            }
        }
        picked.map(SettingValue::Str)
    })
}

/// 300 families; every 37th has a name wider than the drop-down.
fn families() -> Vec<String> {
    (0..300)
        .map(|i| {
            if i % 37 == 5 {
                format!("Family {i:03} with a name far wider than the drop-down is")
            } else {
                format!("Family {i:03}")
            }
        })
        .collect()
}

/// The two contexts, with the chrome's fonts and style, fed the same input.
struct Twins {
    ctxs: [Context; 2],
    chrome: ChromeColors,
    list: Vec<String>,
    now: String,
    time: f64,
}

impl Twins {
    fn new(now: &str) -> Self {
        let chrome = chrome_colors(&Settings::default().colors);
        let ctxs = [Context::default(), Context::default()];
        for ctx in &ctxs {
            install_fonts(ctx);
            apply_style(ctx, &chrome);
        }
        Self {
            ctxs,
            chrome,
            list: families(),
            now: now.to_owned(),
            time: 0.0,
        }
    }

    /// One frame of each, a tenth of a second after the last, with `events`;
    /// panics unless the two drew the same shapes and picked the same value.
    /// Returns the window's output and its pick.
    fn frame(&mut self, events: &[Event]) -> (FullOutput, Option<SettingValue>) {
        self.time += 0.1;
        let mut outs = Vec::new();
        for (i, ctx) in self.ctxs.iter().enumerate() {
            let raw = RawInput {
                screen_rect: Some(window(600.0, 800.0)),
                time: Some(self.time),
                events: events.to_vec(),
                focused: true,
                ..RawInput::default()
            };
            let mut picked = None;
            let out = ctx.run_ui(raw, |ui| {
                picked = if i == 0 {
                    crate::app::settings_dialog::drop_down::names(
                        ui,
                        KEY,
                        &self.now,
                        EMPTY,
                        self.list.iter().map(String::as_str),
                        &self.chrome,
                    )
                } else {
                    every_row(ui, &self.now, &self.list, &self.chrome)
                };
            });
            let mut out = out;
            // No renderer takes the font atlas: its updates are dropped.
            out.textures_delta.clear();
            outs.push((out, picked));
        }
        let drawn = |out: &FullOutput| -> Vec<String> {
            shapes(out).iter().map(|s| format!("{s:?}")).collect()
        };
        let (reference, want) = outs.pop().expect("two sides");
        let (out, picked) = outs.pop().expect("two sides");
        let (got, wanted) = (drawn(&out), drawn(&reference));
        if got != wanted {
            let first = got.iter().zip(&wanted).position(|(a, b)| a != b);
            panic!(
                "at {:.1} s the shapes differ ({} drawn, {} wanted); first difference at {first:?}:\n{:?}\nwanted\n{:?}",
                self.time,
                got.len(),
                wanted.len(),
                first.and_then(|i| got.get(i)),
                first.and_then(|i| wanted.get(i)),
            );
        }
        assert_eq!(picked, want, "at {:.1} s", self.time);
        (out, picked)
    }

    /// Clicks at `pos`: the pointer moves there, presses, releases.
    fn click(&mut self, pos: Pos2) -> Option<SettingValue> {
        self.frame(&[Event::PointerMoved(pos)]);
        self.frame(&[crate::test_events::primary(pos, true)]);
        self.frame(&[crate::test_events::primary(pos, false)]).1
    }

    /// Opens the popup by a click on the drop-down's shown value.
    fn open(&mut self) -> FullOutput {
        let shown = if self.now.is_empty() {
            EMPTY.to_owned()
        } else {
            self.now.clone()
        };
        let (out, _) = self.frame(&[]);
        let (_, at) = text(&out, &shown);
        assert_eq!(self.click(at.center()), None);
        let (out, _) = self.frame(&[]);
        assert!(egui::Popup::is_any_open(&self.ctxs[0]), "the popup opened");
        out
    }

    /// Wheels the view by `dy` points (negative: down the list) with the
    /// pointer at `at`, then lets the scroll settle.
    fn wheel(&mut self, at: Pos2, dy: f32) -> FullOutput {
        self.frame(&[
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0.0, dy),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]);
        // The wheel's scroll is smoothed over frames: run until a frame
        // draws what the one before it drew.
        let mut last = self.frame(&[]).0;
        for _ in 0..200 {
            let out = self.frame(&[]).0;
            let same = shapes(&out).len() == shapes(&last).len()
                && shapes(&out)
                    .iter()
                    .zip(shapes(&last))
                    .all(|(a, b)| format!("{a:?}") == format!("{b:?}"));
            last = out;
            if same {
                return last;
            }
        }
        panic!("the scroll settles");
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) -> FullOutput {
        self.frame(&[crate::test_events::press_with(key, modifiers)])
            .0
    }
}

/// The rows drawn wholly inside the popup's view, top to bottom.
fn rows_in_view(out: &FullOutput) -> Vec<(String, egui::Rect)> {
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text().starts_with("Family ") => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                c.clip_rect
                    .contains_rect(r)
                    .then(|| (t.galley.text().to_owned(), r))
            }
            _ => None,
        })
        .collect()
}

/// How many times `name` is drawn in `out` (the drop-down's own value is
/// drawn once more than its row).
fn times_drawn(out: &FullOutput, name: &str) -> usize {
    shapes(out)
        .iter()
        .filter(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == name))
        .count()
}

/// Whether `name` is drawn in `out`.
fn drawn(out: &FullOutput, name: &str) -> bool {
    times_drawn(out, name) > 0
}

#[test]
fn the_popup_draws_and_scrolls_as_the_whole_list_does() {
    let mut t = Twins::new("Family 150");
    let out = t.open();
    let first = text(&out, "Family 000").1.center();
    assert_eq!(times_drawn(&out, "Family 150"), 1, "its row is out of view");
    // Down the list by small and large steps, to its end and back.
    for dy in [-7.0, -40.0, -300.0, -1234.5, -100_000.0] {
        t.wheel(first, dy);
    }
    let out = t.frame(&[]).0;
    assert!(drawn(&out, "Family 299"), "the end is in view");
    for dy in [300.0, 2000.0, 100_000.0] {
        t.wheel(first, dy);
    }
    // To the selected row: its highlight is drawn as before.
    let mut out = t.wheel(first, -200.0);
    for _ in 0..30 {
        if times_drawn(&out, "Family 150") == 2 {
            break;
        }
        out = t.wheel(first, -200.0);
    }
    assert_eq!(times_drawn(&out, "Family 150"), 2, "its row is in view");
}

#[test]
fn a_click_on_a_row_in_view_picks_it() {
    let mut t = Twins::new("");
    let out = t.open();
    let first = text(&out, "Family 000").1.center();
    // The top and the bottom row in view, each after the popup is opened
    // again (it keeps its scroll) and wheeled further down.
    for bottom in [false, true] {
        let out = t.wheel(first, -1000.0);
        assert!(!drawn(&out, "Family 000"), "scrolled");
        let rows = rows_in_view(&out);
        assert!(rows.len() > 3, "{rows:?}");
        let (name, at) = if bottom {
            &rows[rows.len() - 1]
        } else {
            &rows[0]
        };
        assert_eq!(t.click(at.center()), Some(SettingValue::Str(name.clone())));
        assert!(!egui::Popup::is_any_open(&t.ctxs[0]), "a pick closes it");
        t.open();
    }
}

#[test]
fn keys_move_along_rows_out_of_view_and_pick_the_focused_one() {
    // An unknown name: its own row comes after the empty one.
    let mut t = Twins::new("Gone Mono");
    let out = t.open();
    let first = text(&out, "Family 000").1.center();
    // Tab from the drop-down into the popup and past the rows in view.
    for _ in 0..30 {
        t.key(Key::Tab, Modifiers::NONE);
    }
    for _ in 0..5 {
        t.key(Key::Tab, Modifiers::SHIFT);
    }
    for _ in 0..4 {
        t.key(Key::ArrowDown, Modifiers::NONE);
    }
    t.key(Key::ArrowUp, Modifiers::NONE);
    // The view moves away from the focused row; keys still move it on.
    t.wheel(first, -2000.0);
    for _ in 0..3 {
        t.key(Key::ArrowDown, Modifiers::NONE);
    }
    t.key(Key::Tab, Modifiers::NONE);
    let (_, picked) = t.frame(&[crate::test_events::press(Key::Enter)]);
    let picked = picked.or_else(|| t.frame(&[]).1);
    assert!(
        matches!(&picked, Some(SettingValue::Str(n)) if n.starts_with("Family ")),
        "{picked:?}"
    );
}

#[test]
fn the_row_height_is_a_drawn_rows() {
    use crate::app::settings_dialog::drop_down::row_height;
    let chrome = chrome_colors(&Settings::default().colors);
    // The chrome's style, egui's own, two whose padding or least height
    // decides, and the chrome's at a scale that rounds the text's row.
    let styles: [fn(&mut egui::Style); 5] = [
        |_| {},
        |_| {},
        |s| s.spacing.button_padding = vec2(3.0, 9.5),
        |s| s.spacing.interact_size.y = 60.0,
        |_| {},
    ];
    for (i, edit) in styles.into_iter().enumerate() {
        let ctx = Context::default();
        install_fonts(&ctx);
        if i != 1 {
            apply_style(&ctx, &chrome);
        }
        if i == 4 {
            ctx.set_pixels_per_point(1.25);
        }
        ctx.all_styles_mut(edit);
        for _ in 0..2 {
            let raw = RawInput {
                screen_rect: Some(window(600.0, 800.0)),
                ..RawInput::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let want = ui.selectable_label(false, "Family 000").rect.height();
                assert_eq!(row_height(ui), want, "style {i}");
            });
            // No renderer takes the font atlas: its updates are dropped.
            out.textures_delta.clear();
        }
    }
}

/// The system's fonts can make another row the widest, in view or not: the popup grows to it as
/// the whole list's does.
#[test]
fn new_fonts_measure_the_rows_again() {
    let mut t = Twins::new("");
    // Out of view, and narrower than the widest row until a font has its characters.
    t.list[200] = format!("Family {}", FOREIGN.repeat(30));
    t.open();
    // The widest shape is the popup's frame.
    let width = |out: &FullOutput| {
        let rects = shapes(out).into_iter().filter_map(|s| match s {
            egui::Shape::Rect(r) => Some(r.rect.width()),
            _ => None,
        });
        rects.fold(0.0, f32::max)
    };
    let before = width(&t.frame(&[]).0);
    for ctx in &t.ctxs {
        ctx.add_font_provider(Arc::new(HasForeign { scale: 2.0 }));
    }
    for _ in 0..3 {
        t.frame(&[]);
    }
    let after = width(&t.frame(&[]).0);
    assert!(after > before + 50.0, "{before} then {after}");
}

#[test]
fn accessible_families_include_the_keyboard_target_when_scrolled_away() {
    let mut twins = Twins::new("Gone Mono");
    twins.ctxs[0].enable_accesskit();
    let open = twins.open();
    let first = text(&open, "Family 000").1.center();
    for _ in 0..8 {
        twins.key(Key::Tab, Modifiers::NONE);
    }
    let focused = |out: FullOutput| {
        let tree = out.platform_output.accesskit_update.unwrap();
        tree.nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .and_then(|(_, node)| node.label())
            .unwrap()
            .to_owned()
    };
    let name = focused(twins.frame(&[]).0);
    assert!(name.starts_with("Family "), "{name}");
    twins.wheel(first, -2_000.0);
    let scrolled = twins.frame(&[]).0;
    assert!(!drawn(&scrolled, &name));
    assert_eq!(focused(scrolled), name);
}
