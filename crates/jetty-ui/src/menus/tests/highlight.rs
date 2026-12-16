//! A highlighted row of menu mode and a pressed one read: the label and the
//! shortcut, check mark or submenu arrow; and a highlighted disabled entry's
//! faint badge.

use super::*;
use crate::chrome::{MIN_CONTRAST, apply_style, chrome_colors, contrast32};
use crate::test_events::primary;

/// The menu bar in menu mode with `path` open and `highlight` in its deepest
/// level, in `colors`, drawn until its drop-downs have faded in; then with the
/// pointer pressed on the row `press`, if given.
fn drawn_in(
    colors: &ChromeColors,
    cx: &WindowFacts<'_>,
    path: &[usize],
    highlight: Option<usize>,
    press: Option<&str>,
) -> Drawn {
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    apply_style(&h.ctx, colors);
    let mode = MenuBarMode::Open(path.to_vec());
    let mut frame = |events| {
        h.frame(events, |ui| {
            egui::Panel::top("jetty-menu")
                .frame(crate::chrome::menu_frame(colors))
                .show_separator_line(false)
                .show(ui, |ui| {
                    let _ = menu_bar(ui, cx, &mode, highlight, colors, NO_OVERVIEW, HINTS_ON);
                });
        })
    };
    let mut drawn = Drawn::default();
    for _ in 0..12 {
        drawn = frame(vec![]);
    }
    if let Some(label) = press {
        let at = drawn.text_rect(label).center();
        frame(vec![egui::Event::PointerMoved(at)]);
        drawn = frame(vec![primary(at, true)]);
    }
    drawn
}

/// A menu row with text at its right.
struct Case {
    /// The open path its menu is at.
    path: Vec<usize>,
    /// Its place in that menu.
    index: usize,
    label: String,
    /// What is at its right.
    right: &'static str,
}

/// A row of the Tab menu and its submenus with each kind of text at its right:
/// a submenu's arrow, a shortcut with and without a check mark, and a check mark
/// alone.
fn cases(cx: &WindowFacts<'_>) -> Vec<Case> {
    let (go, _) = tab_entry(cx, "Go to Tab");
    let (position, _) = tab_entry(cx, "Tab Position");
    let chosen = tab_sub(cx, "Tab Position")
        .iter()
        .position(|e| matches!(e.kind, EntryKind::Radio { selected: true, .. }))
        .expect("a chosen tab position");
    [
        (vec![TAB_MENU], go, "›"),
        (vec![TAB_MENU, go], 0, "✔ Ctrl+Alt+1"),
        (vec![TAB_MENU, go], 1, "Ctrl+Alt+2"),
        (vec![TAB_MENU, position], chosen, "✔"),
    ]
    .map(|(path, index, right)| Case {
        label: path_entries(&path, cx)[index].label.clone(),
        path,
        index,
        right,
    })
    .into()
}

/// Asserts that `case`'s row is drawn on `fill`, and that its label and what is
/// at its right read there.
#[track_caller]
fn assert_row_reads(drawn: &Drawn, case: &Case, fill: Color32, scheme: &str) {
    let label = case.label.as_str();
    let (under, texts) = row(drawn, label);
    assert_eq!(under, fill, "{scheme}: {label:?}");
    for text in [label, case.right] {
        let (_, color) = texts
            .iter()
            .find(|(t, _)| t == text)
            .unwrap_or_else(|| panic!("{scheme}: {text:?} on the row: {texts:?}"));
        let r = contrast32(*color, under);
        assert!(
            r >= MIN_CONTRAST,
            "{scheme}: {label:?}'s {text:?} reads {r:.2}"
        );
    }
}

/// The fill of `label`'s row, and the texts drawn on it (its badge's letter,
/// itself and what is at its right), each with its own colour: what it had
/// before egui faded it, if its row is disabled.
fn row(drawn: &Drawn, label: &str) -> (Color32, Vec<(String, Color32)>) {
    let at = drawn.text_rect(label).center();
    let (fill, row) = drawn
        .shapes
        .iter()
        .rev()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Rect(r) if r.fill.a() > 0 && r.rect.contains(at) => Some((r.fill, r.rect)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label:?} is on a fill"));
    assert!(row.height() < 50.0, "{label:?} is on a row's fill: {row:?}");
    let texts = drawn
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if row.contains(t.visual_bounding_rect().center()) => {
                let own = t.galley.job.sections[0].format.color;
                let drawn = if own == Color32::PLACEHOLDER {
                    t.fallback_color
                } else {
                    own
                };
                // A fade scales an opaque colour by its opacity, alpha too.
                let [r, g, b, _] = drawn.to_srgba_unmultiplied();
                let color = Color32::from_rgb(r, g, b);
                Some((t.galley.text().to_owned(), color))
            }
            _ => None,
        })
        .collect();
    (fill, texts)
}

#[test]
fn a_highlighted_menu_row_reads() {
    let f = fixture();
    let cx = full(&f);
    for name in ["crisp-dark", "solarized-light"] {
        let colors = chrome_colors(&jetty_config::scheme(name).expect("a built-in scheme"));
        for case in cases(&cx) {
            let drawn = drawn_in(&colors, &cx, &case.path, Some(case.index), None);
            assert_row_reads(&drawn, &case, colors.highlight, name);
        }
    }
}

#[test]
fn a_pressed_menu_row_reads() {
    let f = fixture();
    let cx = full(&f);
    for name in ["crisp-dark", "gruvbox-dark"] {
        let colors = chrome_colors(&jetty_config::scheme(name).expect("a built-in scheme"));
        for case in cases(&cx) {
            let drawn = drawn_in(&colors, &cx, &case.path, None, Some(&case.label));
            assert_row_reads(&drawn, &case, colors.menu_hover, name);
        }
    }
}

#[test]
fn a_highlighted_menu_rows_faint_badge_reads() {
    let f = fixture();
    let cx = full(&f);
    // The first tab of two cannot move left: in menu mode its letter is faint.
    let (left, entry) = tab_entry(&cx, "Move Tab Left");
    assert!(!enabled(&entry));
    let letter = entry.letter.expect("a letter").to_ascii_uppercase();
    for name in ["crisp-dark", "solarized-light"] {
        let colors = chrome_colors(&jetty_config::scheme(name).expect("a built-in scheme"));
        let drawn = drawn_in(&colors, &cx, &[TAB_MENU], Some(left), None);
        // egui fades the whole disabled row; `row` gives its texts' own colours.
        let (fill, texts) = row(&drawn, "Move Tab Left");
        assert!(!fill.is_opaque(), "{name}: a faded highlight: {fill:?}");
        let (_, color) = texts
            .iter()
            .find(|(t, _)| *t == letter.to_string())
            .unwrap_or_else(|| panic!("{name}: the badge's letter: {texts:?}"));
        let r = contrast32(*color, colors.highlight);
        assert!(r >= MIN_CONTRAST, "{name}: the badge's letter reads {r:.2}");
    }
}
