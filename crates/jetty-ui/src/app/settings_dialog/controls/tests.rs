//! The segmented choice and the flag boxes in the control column's right to
//! left layout: the keyboard visits them left to right, and a focused
//! segment shows an edge without moving anything.

use egui::epaint::RectShape;
use egui::{Align, Color32, Event, Key, Layout, Rect, Shape, Stroke, StrokeKind, Ui, vec2};
use jetty_config::{SettingValue, Settings};

use super::{flags_value, segmented};
use crate::chrome::{ChromeColors, EDGE_W, chrome_colors};
use crate::test_events::press;
use crate::test_frame::{Drawn, HeadlessUi};

/// Three choices, `(value, display name)`.
const CHOICES: [(&str, &str); 3] = [("a", "Alpha"), ("b", "Beta"), ("c", "Gamma")];

/// The dialog's colours over the default scheme.
fn chrome() -> ChromeColors {
    chrome_colors(&Settings::default().colors)
}

/// Draws `add` in a right-to-left control column, as `page::row` does.
fn column(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), 40.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add);
}

/// Draws a control in a frame; what it picked.
type Draw<T> = Box<dyn FnMut(&mut Ui) -> Option<T>>;

/// A context showing one control for a few frames; `frame` runs one more
/// with `events` and returns what it drew and what the control picked.
struct Control<T> {
    ui: HeadlessUi,
    draw: Draw<T>,
    /// The control column's right edge in the last frame.
    right: f32,
}

impl<T> Control<T> {
    fn new(draw: impl FnMut(&mut Ui) -> Option<T> + 'static) -> Self {
        let mut c = Self {
            ui: HeadlessUi::new(vec2(600.0, 200.0)),
            draw: Box::new(draw),
            right: 0.0,
        };
        for _ in 0..3 {
            c.frame(Vec::new());
        }
        c
    }

    fn frame(&mut self, events: Vec<Event>) -> (Drawn, Option<T>) {
        let mut picked = None;
        let draw = &mut self.draw;
        let mut right = 0.0;
        let drawn = self.ui.frame(events, |ui| {
            right = ui.max_rect().right();
            column(ui, |ui| picked = draw(ui));
        });
        self.right = right;
        (drawn, picked)
    }

    /// Tab, then Space: what the focused item picks.
    fn tab_and_space(&mut self) -> Option<T> {
        self.frame(vec![press(Key::Tab)]);
        self.frame(vec![press(Key::Space)]).1
    }
}

/// A segmented control over [`CHOICES`] with `now` selected.
fn segments(now: &'static str) -> Control<&'static str> {
    let chrome = chrome();
    Control::new(move |ui| segmented(ui, &CHOICES, now, None, &chrome))
}

#[test]
fn segments_take_the_focus_left_to_right() {
    let mut c = segments("c");
    assert_eq!(
        c.tab_and_space(),
        Some("a"),
        "the first Tab: the first choice"
    );
    assert_eq!(c.tab_and_space(), Some("b"), "the second Tab: the second");
}

#[test]
fn flags_take_the_focus_left_to_right() {
    let chrome = chrome();
    let mut c = Control::new(move |ui| flags_value(ui, &CHOICES, &[], &chrome));
    let on = |v: &str| Some(SettingValue::List(vec![v.to_owned()]));
    assert_eq!(c.tab_and_space(), on("a"), "the first Tab: the first flag");
    // Space ticked it in the control's caller only: the second flag alone.
    assert_eq!(c.tab_and_space(), on("b"), "the second Tab: the second");
}

/// The rects drawn with a stroke `EDGE_W` wide in `color`.
fn edges(out: &Drawn, color: Color32) -> Vec<RectShape> {
    out.shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            Shape::Rect(r) if r.stroke == Stroke::new(EDGE_W, color) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

/// Each segment's label rect, left to right.
fn labels(out: &Drawn) -> Vec<Rect> {
    CHOICES.iter().map(|(_, n)| out.text_rect(n)).collect()
}

#[test]
fn a_focused_segment_has_an_edge() {
    let c = chrome();
    // Alpha is selected.
    let mut s = segments("a");
    let (rest, _) = s.frame(Vec::new());
    assert!(edges(&rest, c.accent_text).is_empty(), "none unfocused");
    assert!(edges(&rest, c.accent).is_empty(), "none unfocused");
    // The selected segment focused: an `accent_text` edge inside it.
    s.frame(vec![press(Key::Tab)]);
    let (selected, _) = s.frame(Vec::new());
    let edge = edges(&selected, c.accent_text);
    assert_eq!(edge.len(), 1, "one edge");
    assert!(edge[0].rect.contains_rect(selected.text_rect("Alpha")));
    assert_eq!(edge[0].stroke_kind, StrokeKind::Inside);
    assert_eq!(labels(&selected), labels(&rest), "nothing moved");
    // An unselected one focused: an `accent` edge.
    s.frame(vec![press(Key::Tab)]);
    let (other, _) = s.frame(Vec::new());
    let edge = edges(&other, c.accent);
    assert_eq!(edge.len(), 1, "one edge");
    assert!(edge[0].rect.contains_rect(other.text_rect("Beta")));
    assert_eq!(edge[0].stroke_kind, StrokeKind::Inside);
    assert!(
        edges(&other, c.accent_text).is_empty(),
        "the selected one's edge went"
    );
    assert_eq!(labels(&other), labels(&rest), "nothing moved");
}

#[test]
fn the_segments_end_at_the_column_s_right_edge() {
    let mut s = segments("a");
    let (out, _) = s.frame(Vec::new());
    let trough = out
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            Shape::Rect(r) if r.fill == chrome().field => Some(r.rect),
            _ => None,
        })
        .expect("the trough");
    assert!(
        (trough.right() - s.right).abs() < 1.0,
        "{trough:?} {}",
        s.right
    );
    let [a, b, g] = labels(&out)[..] else {
        panic!("three labels")
    };
    assert!(
        a.right() < b.left() && b.right() < g.left(),
        "read left to right"
    );
    assert!(trough.contains_rect(a) && trough.contains_rect(g));
    // The trough hugs its segments: as much room left of the first label
    // as right of the last.
    let (left, right) = (a.left() - trough.left(), trough.right() - g.right());
    assert!((left - right).abs() < 1.0, "{left} {right}");
}
