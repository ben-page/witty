//! A highlighted row of menu mode reads: its label and its shortcut, check mark
//! or submenu arrow, and a disabled entry's faint badge.

use super::*;
use crate::chrome::{MIN_CONTRAST, apply_style, chrome_colors, contrast32};

/// The menu bar in menu mode with `path` open and `highlight` in its deepest
/// level, in `colors`, drawn until its drop-downs have faded in.
fn drawn_in(
    colors: &ChromeColors,
    cx: &WindowFacts<'_>,
    path: &[usize],
    highlight: usize,
) -> Drawn {
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    apply_style(&h.ctx, colors);
    let mode = MenuBarMode::Open(path.to_vec());
    let mut drawn = Drawn::default();
    for _ in 0..12 {
        drawn = h.frame(vec![], |ui| {
            egui::Panel::top("jetty-menu")
                .frame(crate::chrome::menu_frame(colors))
                .show_separator_line(false)
                .show(ui, |ui| {
                    let _ = menu_bar(
                        ui,
                        cx,
                        &mode,
                        Some(highlight),
                        colors,
                        NO_OVERVIEW,
                        HINTS_ON,
                    );
                });
        });
    }
    drawn
}

/// The fill of `label`'s row, and the texts drawn on it (its badge's letter,
/// itself and what is at its right), each with its own colour.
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
                let color = if own == Color32::PLACEHOLDER {
                    t.fallback_color
                } else {
                    own
                };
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
    let (go, _) = tab_entry(&cx, "Go to Tab");
    let (position, _) = tab_entry(&cx, "Tab Position");
    let tabs = tab_sub(&cx, "Go to Tab");
    let places = tab_sub(&cx, "Tab Position");
    let top_place = places
        .iter()
        .position(|e| matches!(e.kind, EntryKind::Radio { selected: true, .. }))
        .expect("a chosen tab position");
    for name in ["crisp-dark", "solarized-light"] {
        let colors = chrome_colors(&jetty_config::scheme(name).expect("a built-in scheme"));
        // Each case: the open path, the highlight, its row's label and what is
        // at the row's right.
        for (path, highlight, label, right) in [
            (vec![TAB_MENU], go, "Go to Tab", "›"),
            (
                vec![TAB_MENU, go],
                0,
                tabs[0].label.as_str(),
                "✔ Ctrl+Alt+1",
            ),
            (vec![TAB_MENU, go], 1, tabs[1].label.as_str(), "Ctrl+Alt+2"),
            (
                vec![TAB_MENU, position],
                top_place,
                places[top_place].label.as_str(),
                "✔",
            ),
        ] {
            let drawn = drawn_in(&colors, &cx, &path, highlight);
            let (fill, texts) = row(&drawn, label);
            assert_eq!(fill, colors.highlight, "{name}: {label:?}");
            for text in [label, right] {
                let (_, color) = texts
                    .iter()
                    .find(|(t, _)| t == text)
                    .unwrap_or_else(|| panic!("{name}: {text:?} on the row: {texts:?}"));
                let r = contrast32(*color, fill);
                assert!(
                    r >= MIN_CONTRAST,
                    "{name}: {label:?}'s {text:?} reads {r:.2}"
                );
            }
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
        let drawn = drawn_in(&colors, &cx, &[TAB_MENU], left);
        // egui fades the whole disabled row; its text's own colour is not.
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
