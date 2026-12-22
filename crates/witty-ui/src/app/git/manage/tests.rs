//! Management keeps drafts between visits and never silently reuses a stale row.

use super::*;
use crate::{
    app::test_support::{text, window},
    test_events,
};
use witty_protocol::write::manage::Stash;
use witty_protocol::{GitFile, GitReference, GitWorktree, TabId, WirePath, WireText};

struct Window {
    ui: egui::Context,
    data: GitSnapshot,
    state: State,
    generation: u64,
}

impl Window {
    fn new() -> Self {
        let at = Oid::cut("a".repeat(40));
        let path = WirePath::new("/one/repo").unwrap();
        let data = GitSnapshot {
            root: path.clone(),
            head: Some(at.clone()),
            branch: WireText::cut("main"),
            references: [
                GitReference {
                    kind: GitRefKind::Branch,
                    name: WireText::cut("topic"),
                    oid: Some(at.clone()),
                },
                GitReference {
                    kind: GitRefKind::Stash,
                    name: WireText::cut("stash@{0} · saved"),
                    oid: Some(at),
                },
            ]
            .into(),
            worktrees: [
                GitWorktree {
                    path,
                    branch: WireText::cut("main"),
                    prunable: false,
                    locked: false,
                },
                GitWorktree {
                    path: WirePath::new("/two/repo").unwrap(),
                    branch: WireText::cut("topic"),
                    prunable: false,
                    locked: false,
                },
            ]
            .into(),
            files: [
                GitFile {
                    path: WireText::cut("tracked"),
                    original: None,
                    xy: *b".M",
                    conflict: false,
                },
                GitFile {
                    path: WireText::cut("-extra"),
                    original: None,
                    xy: *b"??",
                    conflict: false,
                },
            ]
            .into(),
            ..GitSnapshot::default()
        };
        Self {
            data,
            state: State::default(),
            ui: egui::Context::default(),
            generation: 7,
        }
    }

    fn draw(
        &mut self,
        open: Option<(Page, Option<u32>)>,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<Intent>) {
        let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        let input = egui::RawInput {
            screen_rect: Some(window(395.0, 690.0)),
            events,
            ..egui::RawInput::default()
        };
        let mut action = None;
        let mut out = self.ui.run_ui(input, |ui| {
            let cx = Context {
                tab: TabId(1),
                generation: self.generation,
                data: &self.data,
                c: &colors,
                selected: None,
                commit: None,
                patch: None,
                home: Some("/two"),
            };
            if let Some((page, row)) = open {
                self.state.open(&cx, page, row);
            }
            action = self.state.draw(ui, &cx, &[]);
        });
        out.textures_delta.clear();
        (out, action)
    }

    fn click(&mut self, label: &str) -> Option<Intent> {
        let pos = text(&self.draw(None, Vec::new()).0, label).1.center();
        self.draw(None, vec![egui::Event::PointerMoved(pos)]);
        self.draw(None, vec![test_events::primary(pos, true)]);
        self.draw(None, vec![test_events::primary(pos, false)]).1
    }

    fn show(&mut self, page: Page, row: u32) -> egui::FullOutput {
        self.draw(Some((page, Some(row))), Vec::new());
        self.draw(None, Vec::new()).0
    }
}

#[test]
fn stash_selection_drafts_and_untracked_consent_survive_failure() {
    let mut w = Window::new();
    w.show(Page::Save, 0);
    w.state.save.message = "retain".into();
    let Some(Intent::Manage(Request::Save {
        files, untracked, ..
    })) = w.click("Review stash")
    else {
        panic!()
    };
    assert_eq!(&*files, &[0]);
    assert!(!untracked);
    w.click("Include untracked files");
    let Some(Intent::Manage(req)) = w.click("Review stash") else {
        panic!()
    };
    assert!(matches!(&req,Request::Save{files,untracked:true,..} if **files==[0,1]));
    w.state.finished(&req, false);
    w.state.reset();
    assert!(w.state.dirty());
    assert_eq!(w.state.save.message, "retain");
    w.state.finished(&req, true);
    assert!(!w.state.dirty());
}

#[test]
fn branch_occupancy_shows_the_home_path_and_opens_the_absolute_path() {
    let mut w = Window::new();
    let out = w.show(Page::Branches, 0);
    text(&out, "~/repo");
    let Some(Intent::Open(path)) = w.click("Open checkout") else {
        panic!()
    };
    assert_eq!(path.as_str(), "/two/repo");
    assert!(!w.state.active());
}

#[test]
fn old_stash_details_cannot_start_a_write_in_a_new_generation() {
    let mut w = Window::new();
    w.show(Page::Stashes, 1);
    assert!(matches!(
        w.click("Inspect stash"),
        Some(Intent::Manage(Request::Stash {
            row: 1,
            action: Stash::Inspect(_)
        }))
    ));
    w.generation += 1;
    let out = w.draw(None, Vec::new()).0;
    text(
        &out,
        "The snapshot changed. Reopen this action to review the current rows.",
    );
    w.state.reset();
    assert!(!w.state.active());
}

#[test]
fn polished_branch_form_labels_the_base_and_keeps_actions_together() {
    let mut w = Window::new();
    w.show(Page::Create, 0);
    w.state.name = "topic2".into();
    let out = w.draw(None, Vec::new()).0;
    let y = |s| text(&out, s).1.center().y;
    assert!(y("Starting point") < y("Branch name"));
    assert!(y("Branch name") < y("Switch to this branch"));
    assert!((y("Cancel") - y("Review branch")).abs() < 2.);
    assert!(matches!(
        w.click("Review branch"),
        Some(Intent::Manage(Request::Branch { switch: false, .. }))
    ));
}

#[test]
fn checked_out_base_accepts_a_distinct_local_branch_and_reviews_the_commit() {
    let mut window = Window::new();
    let out = window.show(Page::Add, 0);
    text(&out, "Based on");
    text(&out, "New local branch");
    window.state.name = "feature/agent".into();
    window.state.path = "/work/feature".into();
    let Some(Intent::Manage(Request::Add { row, path, local })) = window.click("Review worktree")
    else {
        panic!("expected a new branch");
    };
    assert_eq!(row, 0);
    assert_eq!(path.as_str(), "/work/feature");
    assert_eq!(local.as_deref(), Some("feature/agent"));
}

#[test]
fn new_worktree_offers_profile_selection_but_defaults_to_creation_only() {
    let mut window = Window::new();
    let out = window.show(Page::Add, 0);
    text(&out, "After creation");
    text(&out, "Create only");
}
