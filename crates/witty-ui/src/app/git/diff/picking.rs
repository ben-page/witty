//! Keyboard, gutter checks, context menu, and request-boundary tests for working patches.

use super::super::write::{Context, Intent};
use super::*;
use crate::{
    app::{
        ClientApp,
        test_support::{text, window},
    },
    test_events,
};
use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2};
use witty_protocol::{
    GitFile, GitQuery, GitSnapshot, TabId, WireText,
    write::stage::{Action, Request, Selection as Pick},
};

struct Pane {
    app: ClientApp,
    patch: Patch,
    viewer: Viewer,
    data: GitSnapshot,
    review: Option<u64>,
    staged: bool,
    time: f64,
    request: Option<Request>,
}

impl Pane {
    fn new() -> Self {
        Self {
            app: ClientApp::for_test(),
            patch: Patch::new(
                "@@ -1,3 +1,3 @@\n-old\n+new\n keep\n-last\n+end\n".into(),
                false,
            ),
            viewer: Viewer::default(),
            data: GitSnapshot {
                files: [GitFile {
                    xy: *b"MM",
                    path: WireText::cut("mixed"),
                    original: None,
                    conflict: false,
                }]
                .into(),
                ..GitSnapshot::default()
            },
            review: Some(42),
            staged: false,
            time: 0.0,
            request: None,
        }
    }
    fn draw(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 0.1;
        self.app
            .pass_in(window(800.0, 430.0), self.time, events, |app, ui| {
                let cx = Context {
                    tab: TabId(3),
                    generation: 7,
                    data: &self.data,
                    c: &app.chrome,
                    selected: Some(GitQuery::File {
                        row: 0,
                        staged: self.staged,
                    }),
                    commit: None,
                    patch: self.review,
                    background: None,
                };
                if let Some(Intent::Stage(request)) = self.viewer.staging(ui, &self.patch, &cx) {
                    self.request = Some(request);
                }
                self.viewer.draw(ui, &self.patch, "work", &app.chrome);
            })
    }
    fn at(&mut self, target: &str) -> egui::Rect {
        text(&self.draw(vec![]), target).1
    }
    fn click_at(&mut self, pos: Pos2) {
        self.draw(vec![Event::PointerMoved(pos)]);
        self.draw(test_events::click_at(pos));
        self.draw(vec![]);
    }
    fn click(&mut self, target: &str) {
        let pos = self.at(target).center();
        self.click_at(pos);
    }
}

#[test]
fn space_selects_nonadjacent_patch_rows_and_editor_copy_still_works() {
    let mut pane = Pane::new();
    pane.click("          1   +new");
    pane.draw(test_events::tap(Key::Space));
    assert!(pane.viewer.picking());
    pane.click("          3   +end");
    pane.draw(test_events::tap(Key::Space));
    let out = pane.draw(vec![Event::Copy]);
    assert!(
        out.platform_output
            .commands
            .iter()
            .any(|c| matches!(c,egui::OutputCommand::CopyText(s) if s=="end"))
    );
    pane.click("Stage 2 lines");
    assert!(
        matches!(pane.request,Some(Request::Partial{action:Action::Stage,review:42,selection:Pick::Lines(v)}) if *v==[2,5])
    );
}

#[test]
fn split_gutters_toggle_either_side_without_reindexing_the_patch() {
    let mut pane = Pane::new();
    pane.staged = true;
    pane.click("Split");
    for name in ["    1   -old", "    1   +new"] {
        let rect = pane.at(name);
        pane.click_at(egui::pos2(rect.left() - 13.0, rect.center().y));
    }
    pane.click("Unstage 2 lines");
    assert!(
        matches!(pane.request,Some(Request::Partial{action:Action::Unstage,review:42,selection:Pick::Lines(v)}) if *v==[1,2])
    );
}

#[test]
fn a_new_review_or_target_invalidates_all_pending_marks() {
    let mut pane = Pane::new();
    pane.click("          1   +new");
    pane.draw(test_events::tap(Key::Space));
    assert!(pane.viewer.picking());
    pane.review = Some(99);
    pane.draw(vec![]);
    assert!(!pane.viewer.picking());
    pane.click("          3   +end");
    pane.draw(test_events::tap(Key::Space));
    pane.viewer.reset_target();
    assert!(!pane.viewer.picking());
    assert!(pane.request.is_none());
}

#[test]
fn hunk_menu_submits_only_the_reviewed_hunk() {
    let mut pane = Pane::new();
    let pos = pane.at("          1   +new").center();
    pane.draw(vec![Event::PointerMoved(pos)]);
    for down in [true, false] {
        pane.draw(vec![test_events::button(
            pos,
            PointerButton::Secondary,
            down,
            Modifiers::NONE,
        )]);
    }
    pane.draw(vec![]);
    pane.click("Discard this hunk…");
    assert!(matches!(
        pane.request,
        Some(Request::Partial {
            action: Action::Discard,
            review: 42,
            selection: Pick::Hunk(0)
        })
    ));
}

#[test]
fn hovered_hunk_uses_the_same_review_as_the_toolbar() {
    let mut pane = Pane::new();
    let pos = pane.at("          1   +new").center();
    pane.draw(vec![Event::PointerMoved(pos)]);
    pane.click("Stage");
    pane.draw(vec![]);
    assert!(matches!(
        pane.request,
        Some(Request::Partial {
            action: Action::Stage,
            review: 42,
            selection: Pick::Hunk(0)
        })
    ));
}
