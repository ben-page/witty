//! Real egui controls plus tab-local draft lifetime and board-bound selection tests.

use super::*;
use crate::{
    app::test_support::{text, window},
    test_events,
};
use egui::{Event, FullOutput};
use witty_protocol::{GitFile, GitSnapshot, TabId, WireText, review::Oid, write::stage::Action};

struct Window {
    ctx: egui::Context,
    data: GitSnapshot,
    state: State,
    generation: u64,
}

impl Window {
    fn new() -> Self {
        let data = GitSnapshot {
            head: Some(Oid::cut("a".repeat(40))),
            branch: WireText::cut("topic"),
            files: [
                GitFile {
                    path: WireText::cut("partial"),
                    xy: *b"MM",
                    conflict: false,
                    original: None,
                },
                GitFile {
                    path: WireText::cut("new"),
                    xy: *b"??",
                    conflict: false,
                    original: None,
                },
                GitFile {
                    path: WireText::cut("blocked"),
                    xy: *b"UU",
                    conflict: true,
                    original: None,
                },
            ]
            .into(),
            ..GitSnapshot::default()
        };
        Self {
            ctx: egui::Context::default(),
            data,
            state: State::default(),
            generation: 7,
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> (FullOutput, Option<Intent>) {
        let mut intent = None;
        let raw = egui::RawInput {
            screen_rect: Some(window(395., 720.)),
            events,
            ..egui::RawInput::default()
        };
        let c = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        let mut out = self.ctx.run_ui(raw, |ui| {
            let cx = Context {
                tab: TabId(2),
                data: &self.data,
                c: &c,
                generation: self.generation,
                selected: None,
                commit: None,
                patch: None,
                home: None,
                background: None,
            };
            let button = State::bulk(ui, &cx, false);
            if ui.button("Choose files…").clicked() {
                self.state.choose(&cx);
            }
            let modal = self.state.draw(ui, &cx);
            intent = button.or(modal);
        });
        out.textures_delta.clear();
        (out, intent)
    }

    fn click(&mut self, name: &str) -> Option<Intent> {
        self.frame(vec![]);
        let pos = text(&self.frame(vec![]).0, name).1.center();
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![test_events::primary(pos, true)]);
        self.frame(vec![test_events::primary(pos, false)]).1
    }

    fn compose(&mut self) {
        assert!(matches!(
            self.state.compose(),
            Some(Intent::Stage(Request::Compose { template: None }))
        ));
        self.state.details(
            12,
            &Details {
                author: WireText::cut("Example <example@local>"),
                committer: WireText::cut("Example <example@local>"),
                previous_author: Some(WireText::cut("Original <example@local>")),
                previous_message: Some(WireText::cut("Old summary\n\nOld details")),
                sign: true,
                ..Details::default()
            },
        );
        self.frame(vec![]);
        self.frame(vec![]);
    }
}

#[test]
fn cancel_or_hook_failure_retains_an_edited_draft_and_success_only_clears_what_was_sent() {
    let mut w = Window::new();
    w.compose();
    w.click("Summary");
    w.frame(vec![Event::Text("Message".into())]);
    assert!(w.state.dirty());
    let Some(Intent::Stage(req)) = w.click("Review commit") else {
        panic!()
    };
    assert!(matches!(&req,Request::Commit(d) if d.sign && d.message=="Message"));
    w.state.finished(&req, false);
    w.state.reset();
    assert!(!w.state.active() && w.state.dirty());
    w.compose();
    text(&w.frame(vec![]).0, "Message");
    w.click("Message");
    w.frame(vec![Event::Text(" edited".into())]);
    w.state.finished(&req, true);
    assert!(w.state.dirty());
    let Some(Intent::Stage(updated)) = w.click("Review commit") else {
        panic!()
    };
    w.state.finished(&updated, true);
    assert!(!w.state.dirty() && !w.state.active());
}

#[test]
fn amend_offers_head_message_and_signoff_while_protection_prevents_rewriting() {
    let mut w = Window::new();
    w.compose();
    w.click("Amend");
    assert!(w.state.draft.amending());
    w.click("Sign off");
    assert!(w.state.draft.amending());
    assert!(w.state.active());
    let Some(Intent::Stage(Request::Commit(d))) = w.click("Review amend") else {
        panic!()
    };
    assert!(d.amend && d.sign_off);
    assert_eq!(d.message, "Old summary\n\nOld details");
    w.state.reset();
    w.state.compose();
    w.state.details(
        13,
        &Details {
            protected: true,
            ..Details::default()
        },
    );
    w.frame(vec![]);
    text(
        &w.frame(vec![]).0,
        "This branch is protected. Change protection in its branch menu to amend.",
    );
}

#[test]
fn bulk_actions_bind_current_rows_and_never_mix_delete_with_restore() {
    let mut w = Window::new();
    w.frame(vec![]);
    let Some(Intent::Stage(Request::Files {
        action: Action::Stage,
        paths,
    })) = w.click("Stage all")
    else {
        panic!()
    };
    assert_eq!(paths.iter().map(|p| p.index).collect::<Vec<_>>(), [0, 1]);
    assert!(paths.iter().all(|key| key.request == 7));
    w.click("Choose files…");
    w.click("Discard edits");
    w.click("Select all");
    let Some(Intent::Stage(Request::Files {
        action: Action::Discard,
        paths,
    })) = w.click("Review selection")
    else {
        panic!()
    };
    assert_eq!(paths.iter().map(|p| p.index).collect::<Vec<_>>(), [0]);
}
