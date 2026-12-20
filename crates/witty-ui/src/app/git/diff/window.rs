//! Headless Git pane tests with the window's own egui input and palette.

use super::*;
use crate::app::{
    ClientApp,
    test_support::{shapes, text, window},
};

const CHANGE: &str = "diff --git a/app.rs b/app.rs\n--- a/app.rs\n+++ b/app.rs\n@@ -7,2 +8,2 @@ function\n-fn old() { 41 }\n+fn new() { 42 }\n done\n";

fn frame(patch: &Patch) -> egui::FullOutput {
    ClientApp::for_test().pass_in(window(680.0, 360.0), 1.0, vec![], |app, ui| {
        Viewer::default().draw(ui, patch, "patch", &app.chrome);
    })
}

#[test]
fn viewer_offers_view_choices_and_find_before_the_first_row() {
    let out = frame(&Patch::new(CHANGE.into(), false));
    let top = text(&out, "diff --git a/app.rs b/app.rs").1.top();
    for label in ["Unified", "Split", "Find", "Options"] {
        assert!(text(&out, label).1.bottom() <= top);
    }
}

#[test]
fn truncated_patch_offers_an_explicit_larger_read() {
    let out = frame(&Patch::new(CHANGE.into(), true));
    text(&out, "Show more");
}

#[test]
fn changed_words_and_syntax_are_distinct_from_the_row() {
    let out = frame(&Patch::new(CHANGE.into(), false));
    let line = text(&out, "          8   +fn new() { 42 }").0;
    let highlights: Vec<_> = line
        .job
        .sections
        .iter()
        .filter(|s| s.format.background != egui::Color32::TRANSPARENT)
        .map(|s| &line.job.text[s.byte_range.start.0..s.byte_range.end.0])
        .collect();
    assert!(highlights.contains(&"new"), "{highlights:?}");
    assert!(highlights.contains(&"2"), "{highlights:?}");
    let color = |word: &str| {
        line.job
            .sections
            .iter()
            .find(|s| line.job.text[s.byte_range.start.0..s.byte_range.end.0].contains(word))
            .map(|s| s.format.color)
    };
    assert_ne!(color("fn"), color("()"));
}

#[test]
fn raw_escape_controls_and_bidi_overrides_never_reach_painted_text() {
    let out = frame(&Patch::new(
        "diff --git a/name b/name\nBinary files \x1b[31ma/\u{202e}name and b/name differ\n".into(),
        false,
    ));
    for shape in shapes(&out) {
        if let egui::Shape::Text(t) = shape {
            assert!(!t.galley.text().contains(['\x1b', '\u{202e}']));
        }
    }
}

#[test]
fn mixed_line_endings_and_symlink_modes_are_visible() {
    let out = frame(&Patch::new("diff --git a/link b/link\nnew file mode 120000\n@@ -0,0 +1,2 @@\n+first\r\n+last\n\\ No newline at end of file\n".into(), false));
    for needle in ["Symbolic link", "CRLF", "No newline at end of file"] {
        assert!(
            shapes(&out)
                .iter()
                .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text().contains(needle))),
            "missing {needle}"
        );
    }
}

#[test]
fn the_selected_mode_keeps_the_accent_text_on_dark_and_light_schemes() {
    for theme in ["crisp-dark", "crisp-light"] {
        let colors = crate::chrome::chrome_colors(&witty_config::scheme(theme).expect("built-in"));
        let mut host = crate::test_frame::HeadlessUi::new(egui::vec2(560.0, 380.0));
        crate::chrome::apply_style(&host.ctx, &colors);
        let patch = Patch::new(CHANGE.into(), false);
        let mut viewer = Viewer::default();
        let out = host.frame(vec![], |ui| {
            ui.visuals_mut().override_text_color = Some(colors.text);
            viewer.draw(ui, &patch, "themed", &colors);
        });
        assert_eq!(out.text_color("Unified"), colors.accent_text, "{theme}");
    }
}

#[test]
fn deleted_words_use_the_same_readable_red_as_the_marker() {
    let colors =
        crate::chrome::chrome_colors(&witty_config::scheme("crisp-dark").expect("built-in"));
    let patch = Patch::new(CHANGE.to_owned(), false);
    let out = ClientApp::for_test().pass_in(window(640.0, 360.0), 1.0, vec![], |_, ui| {
        Viewer::default().draw(ui, &patch, "removed", &colors);
    });
    let line = text(&out, "    7         -fn old() { 41 }").0;
    let edit = line
        .job
        .sections
        .iter()
        .find(|s| line.job.text[s.byte_range.start.0..s.byte_range.end.0].contains("old"))
        .expect("deleted word");
    assert_eq!(edit.format.color, colors.status_text.failed);
    assert!(
        crate::chrome::contrast32(edit.format.color, edit.format.background)
            >= crate::chrome::MIN_CONTRAST
    );
}

#[test]
fn additions_and_deletions_have_distinct_row_and_word_tints() {
    let patch = Patch::new(CHANGE.to_owned(), false);
    for &theme in witty_config::SCHEME_NAMES {
        let colors = crate::chrome::chrome_colors(&witty_config::scheme(theme).unwrap());
        let out = ClientApp::for_test().pass_in(window(640.0, 360.0), 1.0, vec![], |_, ui| {
            Viewer::default().draw(ui, &patch, "tints", &colors);
        });
        for (label, added) in [
            ("    7         -fn old() { 41 }", false),
            ("          8   +fn new() { 42 }", true),
        ] {
            let (line, rect) = text(&out, label);
            let fill = shapes(&out)
                .into_iter()
                .find_map(|shape| match shape {
                    egui::Shape::Rect(r)
                        if r.rect.contains(rect.center())
                            && r.rect.width() > 500.0
                            && r.rect.height() < 30.0 =>
                    {
                        Some(r.fill)
                    }
                    _ => None,
                })
                .expect("full row background");
            let tint = |color: egui::Color32| {
                let green = i16::from(color.g()) - i16::from(color.r());
                if added { green } else { -green }
            };
            assert!(tint(fill) >= 25, "{theme} {label} {fill:?}");
            for section in &line.job.sections {
                let format = &section.format;
                let bg = if format.background == egui::Color32::TRANSPARENT {
                    fill
                } else {
                    assert!(tint(format.background) > tint(fill), "{theme} {label}");
                    format.background
                };
                assert!(
                    crate::chrome::contrast32(format.color, bg) >= crate::chrome::MIN_CONTRAST,
                    "{theme} {label} {:?} on {bg:?}",
                    format.color
                );
            }
        }
    }
}
