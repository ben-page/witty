//! Mouse and keyboard navigation through the real viewer in a headless window.

use super::*;
use crate::app::{
    ClientApp,
    test_support::{shapes, text, window},
};
use crate::test_events::{click_at, tap};
use egui::{Event, FullOutput, Key, Rect};
use witty_core::git::DiffOptions;

struct Pane {
    app: ClientApp,
    viewer: Viewer,
    patch: Patch,
    screen: Rect,
    time: f64,
    reads: Vec<DiffOptions>,
}

impl Pane {
    fn new(text: &str, truncated: bool) -> Self {
        Self {
            app: ClientApp::for_test(),
            viewer: Viewer::default(),
            patch: Patch::new(text.to_owned(), truncated),
            screen: window(760.0, 390.0),
            time: 0.0,
            reads: Vec::new(),
        }
    }

    fn show(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 0.1;
        self.app.pass_in(self.screen, self.time, events, |app, ui| {
            if self.viewer.draw(ui, &self.patch, "pane", &app.chrome) {
                self.reads.push(self.viewer.options());
            }
        })
    }

    fn click(&mut self, label: &str) -> FullOutput {
        let pos = text(&self.show(vec![]), label).1.center();
        self.show(vec![Event::PointerMoved(pos)]);
        self.show(click_at(pos));
        self.show(vec![])
    }
}

#[test]
fn split_keeps_context_aligned_and_maps_both_sides_to_the_editor() {
    let mut pane = Pane::new("@@ -3,3 +8,2 @@\n-old\n-orphan\n+new\n end\n", false);
    let out = pane.click("Split");
    let old = text(&out, "    3   -old").1;
    let new = text(&out, "    8   +new").1;
    assert!((old.top() - new.top()).abs() < 1.0);
    assert!(new.left() > pane.screen.center().x - 1.0);
    assert!(text(&out, "    4   -orphan").1.top() > old.top());
    let left = text(&out, "    5    end").1;
    let right = text(&out, "    9    end").1;
    assert!((left.top() - right.top()).abs() < 1.0);
    pane.click("    3   -old");
    assert_eq!(pane.viewer.line(), Some(8));
    pane.click("    9    end");
    assert_eq!(pane.viewer.line(), Some(9));
    pane.click("Unified");
    assert_eq!(pane.reads, []);
}

#[test]
fn enter_and_buttons_navigate_and_wrap_matches_well_outside_the_view() {
    let mut pane = Pane::new(
        &format!(
            "@@ -0,0 +1,302 @@\n+one needle\n{}+two needle\n",
            "+other\n".repeat(300)
        ),
        false,
    );
    pane.click("Find");
    let first = pane.show(vec![Event::Text("needle".into())]);
    text(&first, "          1   +one needle");
    pane.show(tap(Key::Enter));
    let second = pane.show(vec![]);
    text(&second, "        302   +two needle");
    text(&second, "2 / 2");
    text(&pane.click("Next"), "          1   +one needle");
    text(&pane.click("Prev"), "        302   +two needle");
    assert_eq!(pane.viewer.line(), Some(302));
    assert_eq!(pane.reads, []);
}

#[test]
fn context_whitespace_and_expansion_request_one_read_each_and_reset_per_target() {
    let mut pane = Pane::new("@@ -1 +1 @@\n-a\n+b\n", true);
    assert_eq!(pane.viewer.options(), DiffOptions::default());
    pane.click("Split");
    pane.click("Show more");
    pane.click("Options");
    pane.click("Ignore whitespace");
    pane.click("Options");
    pane.click("12 lines");
    assert_eq!(pane.reads.len(), 3);
    assert!(pane.reads[0].expanded);
    assert!(pane.reads[1].ignore_space);
    assert_eq!(pane.reads[2].context, 12);
    pane.viewer.reset_target();
    assert_eq!(pane.viewer.line(), None);
    assert!(!pane.viewer.options().expanded);
    assert!(pane.viewer.options().ignore_space);
    assert!(pane.viewer.split);
}

#[test]
fn copy_line_omits_gutter_and_patch_marker_and_preserves_tabs() {
    let mut pane = Pane::new("@@ -0,0 +1 @@\n+\tfirst\r\n", false);
    pane.click("          1   +    first  CRLF");
    let out = pane.show(vec![Event::Copy]);
    assert!(
        out.platform_output
            .commands
            .iter()
            .any(|c| matches!(c,egui::OutputCommand::CopyText(t) if t == "\tfirst"))
    );
}

#[test]
fn compact_controls_fit_and_a_huge_line_never_becomes_one_huge_layout() {
    let mut pane = Pane::new(
        &format!("@@ -0,0 +1,2 @@\n+{}tail\n+next\n", "x".repeat(80_000)),
        false,
    );
    pane.screen = window(290.0, 360.0);
    let out = pane.click("Split");
    for label in ["Unified", "Split", "Find", "Options"] {
        assert!(pane.screen.contains_rect(text(&out, label).1));
    }
    for s in shapes(&out) {
        if let egui::Shape::Text(t) = s {
            assert!(t.galley.text().len() < 1_024);
        }
    }
    pane.click("Find");
    pane.show(vec![Event::Text("tail".into())]);
    let end = pane.show(vec![]);
    assert!(
        shapes(&end)
            .iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text().ends_with("tail")))
    );
}

#[test]
fn a_drag_stays_on_one_side_and_copy_preserves_mixed_line_endings() {
    let mut pane = Pane::new(
        "@@ -1,3 +1,3 @@\n-first\n-second\n-third\n+one\r\n+two\n+three\n",
        false,
    );
    let out = pane.click("Split");
    let start = text(&out, "    1   +one  CRLF").1.center();
    let end = text(&out, "    3   -third").1.center();
    pane.show(vec![Event::PointerMoved(start)]);
    pane.show(vec![crate::test_events::primary(start, true)]);
    pane.show(vec![Event::PointerMoved(end)]);
    pane.show(vec![crate::test_events::primary(end, false)]);
    let copy = pane.show(vec![Event::Copy]);
    assert!(
        copy.platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == "one\r\ntwo\nthree"))
    );
    assert_eq!(pane.viewer.line(), Some(3));
}

#[test]
fn keyboard_moves_one_side_of_a_split_past_empty_cells() {
    let mut pane = Pane::new("@@ -1,3 +1,2 @@\n-old\n-orphan\n+new\n end\n", false);
    pane.click("Split");
    pane.click("    1   +new");
    pane.show(tap(Key::ArrowDown));
    assert_eq!(pane.viewer.line(), Some(2));
    let copy = pane.show(vec![Event::Copy]);
    assert!(
        copy.platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == "end"))
    );
    pane.show(tap(Key::ArrowUp));
    assert_eq!(pane.viewer.line(), Some(1));
}

#[test]
fn narrow_split_reclaims_unused_gutter_columns() {
    let mut pane = Pane::new("@@ -3 +8 @@\n-old\n+new\n", false);
    pane.screen = window(300.0, 300.0);
    let out = pane.click("Split");
    let left = text(&out, " 3 -old").1;
    let right = text(&out, " 8 +new").1;
    assert!(left.right() <= pane.screen.center().x);
    assert!(right.right() <= pane.screen.right());
}

#[test]
fn switching_layout_keeps_the_visible_context_at_the_same_height() {
    let mut pane = Pane::new(
        &format!(
            "@@ -0,0 +1,401 @@\n{}+needle\n{}",
            "+row\n".repeat(200),
            "+other\n".repeat(200)
        ),
        false,
    );
    pane.click("Find");
    pane.show(vec![Event::Text("needle".into())]);
    let baseline = text(&pane.show(vec![]), "        201   +needle").1.top();
    let split = text(&pane.click("Split"), "  201   +needle").1.top();
    assert!((baseline - split).abs() < 20.0, "{baseline} → {split}");
    let unified = text(&pane.click("Unified"), "        201   +needle")
        .1
        .top();
    assert!((baseline - unified).abs() < 20.0, "{baseline} → {unified}");
}
