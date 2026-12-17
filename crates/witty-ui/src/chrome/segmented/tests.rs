//! The segmented control in the settings dialog's right-to-left control
//! column: the keyboard visits the segments left to right, and a focused one
//! shows an edge without moving anything.

use egui::epaint::RectShape;
use egui::{Color32, Event, Key, Rect, Shape, Stroke, StrokeKind};
use witty_config::Settings;

use super::segmented;
use crate::chrome::{ChromeColors, EDGE_W, chrome_colors};
use crate::test_events::{click_at, press};
use crate::test_frame::{Control, Drawn};

/// Three segments' names.
const NAMES: [&str; 3] = ["Alpha", "Beta", "Gamma"];

/// The chrome's colours over the default scheme.
fn chrome() -> ChromeColors {
    chrome_colors(&Settings::default().colors)
}

/// A segmented control over [`NAMES`] with the segment `now` selected; it
/// picks a segment's index.
fn segments(now: usize) -> Control<usize> {
    let chrome = chrome();
    Control::new(move |ui| segmented(ui, &NAMES, Some(now), None, &chrome).picked)
}

#[test]
fn segments_take_the_focus_left_to_right() {
    let mut c = segments(2);
    assert_eq!(
        c.tab_and_space(),
        Some(0),
        "the first Tab: the first choice"
    );
    assert_eq!(c.tab_and_space(), Some(1), "the second Tab: the second");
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
    NAMES.iter().map(|n| out.text_rect(n)).collect()
}

#[test]
fn a_focused_segment_has_an_edge() {
    let c = chrome();
    // Alpha is selected.
    let mut s = segments(0);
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
    let mut s = segments(0);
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

#[test]
fn the_selected_segment_says_where_it_is() {
    let chrome = chrome();
    let mut c = Control::new(move |ui| segmented(ui, &NAMES, Some(1), None, &chrome).current);
    let (out, current) = c.frame(Vec::new());
    let beta = out.text_rect("Beta").center();
    assert_eq!(current, out.filled_rect_at(chrome.accent, beta));
    assert!(current.is_some(), "the selected segment is filled");
    // With none selected there is none.
    let mut c = Control::new(move |ui| segmented(ui, &NAMES, None, None, &chrome).current);
    assert_eq!(c.frame(Vec::new()).1, None);
}

#[test]
fn a_disabled_segment_is_not_picked() {
    let chrome = chrome();
    let mut c = Control::new(move |ui| {
        segmented(ui, &NAMES, Some(0), Some((2, "Not now")), &chrome).picked
    });
    for (name, picked) in [("Beta", Some(1)), ("Gamma", None)] {
        let at = c.frame(Vec::new()).0.text_rect(name).center();
        c.frame(vec![Event::PointerMoved(at)]);
        assert_eq!(c.frame(click_at(at)).1, picked, "{name}");
    }
}
