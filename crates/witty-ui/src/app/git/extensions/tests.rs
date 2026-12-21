//! Headless interaction with the modal in a narrow tab.

use super::*;
use crate::{
    app::test_support::{text, window},
    test_events,
};
use witty_protocol::{GitReference, GitSnapshot, TabId, WirePath, WireText, review::Oid};

struct Panel {
    ui: egui::Context,
    state: State,
    generation: u64,
}

impl Panel {
    fn new(page: Page) -> Self {
        let mut panel = Self {
            ui: egui::Context::default(),
            state: State::default(),
            generation: 1,
        };
        panel.state.page = Some(page);

        panel.draw(Vec::new());
        panel
    }
    fn draw(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Option<Intent>) {
        let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        let input = egui::RawInput {
            screen_rect: Some(window(395., 690.)),
            events,
            ..Default::default()
        };
        let data = GitSnapshot {
            root: WirePath::new("/parent/module").unwrap(),
            submodules: [WirePath::new("/parent/module/a child").unwrap()].into(),
            head: Some(Oid::cut("a".repeat(40))),
            references: [
                GitReference {
                    kind: GitRefKind::Remote,
                    name: WireText::cut("origin"),
                    oid: None,
                },
                GitReference {
                    kind: GitRefKind::Tag,
                    name: WireText::cut("v1"),
                    oid: Some(Oid::cut("a".repeat(40))),
                },
            ]
            .into(),
            ..GitSnapshot::default()
        };
        let mut action = None;
        let mut out = self.ui.run_ui(input, |ui| {
            let cx = Context {
                tab: TabId(1),
                generation: self.generation,
                data: &data,
                c: &colors,
                selected: None,
                commit: None,
                patch: None,
                home: None,
                background: None,
            };
            if self.state.generation == 0 {
                self.state.open(self.state.page.unwrap(), &cx);
            }
            action = self.state.draw(ui, &cx);
        });
        out.textures_delta.clear();
        (out, action)
    }
    fn click(&mut self, label: &str) -> Option<Intent> {
        let pos = text(&self.draw(Vec::new()).0, label).1.center();
        self.draw(vec![egui::Event::PointerMoved(pos)]);
        self.draw(vec![test_events::primary(pos, true)]);
        self.draw(vec![test_events::primary(pos, false)]).1
    }
}

#[test]
fn module_lookup_returns_to_the_existing_parent_tab() {
    let mut p = Panel::new(Page::Modules);
    assert!(matches!(
        p.click("Update"),
        Some(Intent::Extensions(Request::Submodule(0, Module::Update)))
    ));
    assert!(matches!(
        p.click("Find parent"),
        Some(Intent::Extensions(Request::Parent))
    ));
    p.state
        .details(2, &Details::Parent(WirePath::new("/parent")));
    p.draw(Vec::new());
    assert!(
        matches!(p.click("Return to parent"),Some(Intent::Parent(path)) if path.as_str()=="/parent")
    );
    assert!(!p.state.active());
}

#[test]
fn tools_use_snapshot_rows_and_separate_file_paths_from_patterns() {
    let mut p = Panel::new(Page::Signature);
    assert!(matches!(
        p.click("Verify tag"),
        Some(Intent::Extensions(Request::Tag(1)))
    ));
    p.generation += 1;
    text(&p.draw(Vec::new()).0, "Snapshot changed");
    let mut p = Panel::new(Page::Lfs);
    p.state.file = "a file".to_owned();
    p.state.pattern = "*.mov".to_owned();
    assert!(
        matches!(p.click("Lock file"),Some(Intent::Extensions(Request::Lfs(remote,Lfs::Lock(path)))) if remote.as_str()=="origin" && path.as_str()=="a file")
    );
    assert!(
        matches!(p.click("Track pattern"),Some(Intent::Extensions(Request::Track(path))) if path.as_str()=="*.mov")
    );
    let mut p = Panel::new(Page::Flow);
    p.state.name = "topic".into();
    assert!(
        matches!(p.click("Start"),Some(Intent::Extensions(Request::Start(Flow::Feature,name))) if name.as_str()=="topic")
    );
}
