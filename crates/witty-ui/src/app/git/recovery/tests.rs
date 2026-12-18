//! Real narrow dialogs dispatch only reviewed rows from the current generation.
use super::*;
use crate::{
    app::test_support::{text, window},
    test_events,
};
use witty_protocol::{GitSnapshot, TabId, WireText};

struct Window {
    state: State,
    data: GitSnapshot,
    generation: u64,
    ui: egui::Context,
}

impl Window {
    fn new(page: Page) -> Self {
        let data = GitSnapshot {
            head: Some(Oid::cut("a".repeat(40))),
            root: WirePath::new("/repo").unwrap(),
            ..GitSnapshot::default()
        };
        let mut w = Self {
            state: State::default(),
            data,
            generation: 1,
            ui: egui::Context::default(),
        };
        w.render(Some(page), Vec::new());
        w
    }
    fn render(
        &mut self,
        page: Option<Page>,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<Intent>) {
        let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        let cx = Context {
            tab: TabId(1),
            generation: self.generation,
            data: &self.data,
            c: &colors,
            selected: None,
            commit: None,
            patch: None,
            background: None,
        };
        let input = egui::RawInput {
            screen_rect: Some(window(395.0, 690.0)),
            events,
            ..egui::RawInput::default()
        };
        let mut intent = None;
        let mut out = self.ui.run_ui(input, |ui| {
            if let Some(p) = page {
                self.state.open(&cx, p);
            }
            intent = self.state.draw(ui, &cx);
        });
        out.textures_delta.clear();
        (out, intent)
    }
    fn click(&mut self, label: &str) -> Option<Intent> {
        self.render(None, Vec::new());
        let pos = text(&self.render(None, Vec::new()).0, label).1.center();
        self.render(None, vec![egui::Event::PointerMoved(pos)]);
        self.render(None, vec![test_events::primary(pos, true)]);
        self.render(None, vec![test_events::primary(pos, false)]).1
    }
}

#[test]
fn split_picks_only_checked_paths_and_keeps_failed_drafts() {
    let mut w = Window::new(Page::Split);
    w.state.details(
        1,
        &Details::Split {
            paths: [WireText::cut("one"), WireText::cut("two")].into(),
            subject: Message::cut("second"),
        },
    );
    w.state.first = "part one".into();
    w.click("two");
    let Some(Intent::Recovery(r)) = w.click("Review split") else {
        panic!()
    };
    assert!(matches!(&r,Request::Split{rows,..} if rows.as_ref()==[1]));
    w.state.finished(&r, false);
    assert!(w.state.dirty());
    w.state.finished(&r, true);
    assert!(!w.state.dirty());
    assert!(!w.state.active());
}

#[test]
fn completed_bisect_offers_reset_and_expired_rows_require_a_refresh() {
    let mut w = Window::new(Page::Bisect);
    w.state.details(
        1,
        &Details::Bisect {
            active: true,
            done: true,
            text: WireText::cut("first bad commit"),
        },
    );
    assert!(matches!(
        w.click("Reset bisect"),
        Some(Intent::Recovery(Request::Bisect(Mark::Reset)))
    ));
    w.generation += 1;
    text(&w.render(None, Vec::new()).0, "The snapshot changed");
}
