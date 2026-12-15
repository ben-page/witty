//! The settings dialog's rows as they show their values: the emoji font's
//! empty choice names the font it stands for.

use egui::{FullOutput, Rect, Shape};
use jetty_render::FontFamilies;

use super::*;
use crate::app::test_support::text;

/// The default emoji font, which an empty `emoji_font` stands for.
const NOTO_EMOJI: &str = "Noto Color Emoji";

/// Whether the row labelled `label` shows its changed dot in `out`.
fn has_dot(out: &FullOutput, label: &str) -> bool {
    let (_, l) = text(out, label);
    shapes(out).into_iter().any(|s| match s {
        Shape::Circle(c) => {
            c.center.x < l.left()
                && c.center.x > l.left() - 16.0
                && c.center.y > l.top()
                && c.center.y < l.bottom()
        }
        _ => false,
    })
}

/// The texts `t` drawn in `out` at or below `top`.
fn drawn_below(out: &FullOutput, t: &str, top: f32) -> Vec<Rect> {
    texts(out)
        .into_iter()
        .filter(|(s, r)| s == t && r.top() >= top)
        .map(|(_, r)| r)
        .collect()
}

/// The first row of the open drop-down under `button`: the text drawn
/// nearest below it, overlapping it across.
fn first_row(out: &FullOutput, button: Rect) -> (String, Rect) {
    texts(out)
        .into_iter()
        .filter(|(_, r)| r.top() >= button.bottom() && r.left() < button.right())
        .filter(|(_, r)| r.right() > button.left())
        .min_by(|a, b| a.1.top().total_cmp(&b.1.top()))
        .expect("the drop-down has rows")
}

#[test]
fn the_emoji_row_names_its_default_and_shows_no_dot() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    the_dialog(&mut app).fonts = FontFamilies {
        monospace: vec!["DejaVu Sans Mono".into()],
        all: vec!["DejaVu Sans".into(), NOTO_EMOJI.into(), "Twemoji".into()],
    };
    let out = app.show_dialog(big(), 4, Vec::new());
    let button = control(&out, "Emoji font");
    let shown = text(&out, NOTO_EMOJI).1;
    assert!(
        button.contains_rect(shown),
        "the drop-down shows the default"
    );
    click(&mut app, big(), button.center());
    let out = app.show_dialog(big(), 1, Vec::new());
    let other = drawn_below(&out, "System default", button.bottom());
    assert!(
        other.is_empty(),
        "the empty choice is not \"System default\""
    );
    let rows = drawn_below(&out, NOTO_EMOJI, button.bottom());
    assert_eq!(rows.len(), 1, "the list has the name once: {rows:?}");
    let (first, at) = first_row(&out, button);
    assert_eq!(first, NOTO_EMOJI, "the empty choice names the default");
    click(&mut app, big(), at.center());
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(!the_dialog(&mut app).draft.is_dirty(), "no change");
    assert!(!has_dot(&out, "Emoji font"), "no dot");
    // A Save of another edit writes no `emoji_font`.
    let on = Settings::default().font.ligatures;
    set(&mut app, "font.ligatures", SettingValue::Bool(!on));
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let written = std::fs::read_to_string(&path).expect("written");
    assert!(!written.contains("emoji_font"), "{written}");
}
