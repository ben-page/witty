//! The remote dialog keeps Git defaults explicit and carries full object IDs into History.

use super::*;
use crate::{
    app::test_support::{text, window},
    test_events,
    test_frame::{HeadlessUi, assert_reopens_at_its_top},
};
use witty_protocol::{
    GitRefKind, GitReference, GitSnapshot, WirePath, WireText,
    review::Oid,
    write::remote::{Change, Mode, Peer, Strategy, Url},
};

fn board() -> GitSnapshot {
    let reference = |kind, name: &str| GitReference {
        kind,
        name: Name::cut(name),
        oid: (kind != GitRefKind::Remote).then(|| Oid::cut("a".repeat(40))),
    };
    GitSnapshot {
        root: WirePath::new("/repo").unwrap(),
        head: Some(Oid::cut("a".repeat(40))),
        branch: Name::cut("main"),
        upstream: Some((Name::cut("team/api/release"), 3, 2)),
        references: [
            reference(GitRefKind::Remote, "backup"),
            reference(GitRefKind::Remote, "team/api"),
            reference(GitRefKind::Branch, "main"),
            reference(GitRefKind::Branch, "topic"),
            reference(GitRefKind::Tag, "v1"),
            reference(GitRefKind::RemoteBranch, "team/api/release"),
            reference(GitRefKind::RemoteBranch, "team/api/topic"),
        ]
        .into(),
        ..GitSnapshot::default()
    }
}

struct Dialog {
    ui: egui::Context,
    state: State,
    data: GitSnapshot,
    width: f32,
}

impl Dialog {
    fn open(page: Page) -> Self {
        let data = board();
        let mut state = State::default();
        state.open(page, 7, &data);
        state.details(
            3,
            &Details {
                remotes: [Peer {
                    name: Name::cut("team/api"),
                    url: Url::cut("/repo/remote"),
                    push: None,
                }]
                .into(),
                incoming: [Change {
                    oid: Oid::cut("b".repeat(40)),
                    subject: WireText::cut("Incoming change"),
                }]
                .into(),
                ..Details::default()
            },
        );
        Self {
            ui: egui::Context::default(),
            state,
            data,
            width: 430.,
        }
    }

    fn draw(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Option<Intent>) {
        let c = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        let input = egui::RawInput {
            screen_rect: Some(window(self.width, 740.0)),
            events,
            ..egui::RawInput::default()
        };
        let mut result = None;
        let mut output = self.ui.run_ui(input, |ui| {
            let cx = Context {
                tab: TabId(5),
                data: &self.data,
                c: &c,
                generation: 7,
                selected: None,
                commit: None,
                patch: None,
                home: Some("/tmp"),
            };
            result = if self.state.page.is_some_and(Page::new_repository) {
                self.state.picker(ui, cx.tab, cx.c, cx.home)
            } else {
                self.state.draw(ui, &cx)
            };
        });
        output.textures_delta.clear();
        (output, result)
    }

    fn click(&mut self, label: &str) -> Option<Intent> {
        self.draw(Vec::new());
        let pos = text(&self.draw(Vec::new()).0, label).1.center();
        self.draw(vec![egui::Event::PointerMoved(pos)]);
        self.draw(vec![test_events::primary(pos, true)]);
        self.draw(vec![test_events::primary(pos, false)]).1
    }
}

#[test]
fn safe_pull_and_pruning_fetch_defaults() {
    let mut pull = Dialog::open(Page::Pull);
    let Some(Intent::Remote(Request::Pull {
        name,
        branch,
        strategy: Strategy::FastForward,
    })) = pull.click("Review pull")
    else {
        panic!()
    };
    assert_eq!(name.as_str(), "team/api");
    assert_eq!(branch.as_str(), "release");
    let mut fetch = Dialog::open(Page::Fetch);
    assert!(matches!(
        fetch.click("Review fetch"),
        Some(Intent::Remote(Request::Fetch { prune: true, .. }))
    ));
    fetch.click("Automatically fetch");
    assert!(
        matches!(fetch.click("Save preferences"),Some(Intent::Remote(Request::Preferences(p))) if !p.global.enabled)
    );
}

#[test]
fn publication_does_not_implicitly_rewrite_delete_or_track() {
    let mut w = Dialog::open(Page::Push);
    let Some(Intent::Remote(req)) = w.click("Review push") else {
        panic!()
    };
    assert!(matches!(
        &req,
        Request::Push {
            source, destination, mode: Mode::Publish, track: false, tag: false, ..
        } if source.as_str() == "main" && destination.as_str() == "release"
    ));
    w.state.finished(&req, false);
    assert!(w.state.active());
    w.click("Advanced");
    w.click("Delete remote ref");
    assert_eq!(w.state.transport.destination, "");
    w.state.transport.destination = "deprecated".into();
    let Some(Intent::Remote(Request::Push {
        source,
        destination,
        mode: Mode::Delete,
        track: false,
        ..
    })) = w.click("Review deletion")
    else {
        panic!()
    };
    assert!(source.is_empty());
    assert_eq!(destination.as_str(), "deprecated");
}

#[test]
fn remote_targets_are_partitioned_by_the_longest_configured_prefix() {
    let mut data = board();
    data.references[0].name = Name::cut("team");
    let refs = names::Index::new(&data);
    assert_eq!(refs.targets("team"), &[] as &[Name]);
    assert_eq!(
        refs.targets("team/api"),
        &[Name::cut("release"), Name::cut("topic")]
    );
}

#[test]
fn a_change_row_opens_the_disclosed_full_id() {
    let mut w = Dialog::open(Page::Changes);
    assert!(matches!(
        w.click("bbbbbbbbbb  Incoming change"),
        Some(Intent::Review(Review::Inspect(id))) if id.as_str() == "b".repeat(40)
    ));
    assert!(!w.state.active());
}

#[test]
fn creation_requires_an_unambiguous_new_path_and_an_address_free_of_passwords() {
    let mut draft = setup::New {
        path: "/tmp/fresh".into(),
        source: "https://user:password@example.test/private".into(),
        branch: String::new(),
    };
    assert!(draft.request(true, None).is_none());
    draft.source = "git@example.test:project/repo".into();
    assert!(matches!(
        draft.request(true, None),
        Some(Request::New {
            source: Some(_),
            ..
        })
    ));
    assert!(matches!(
        draft.request(false, None),
        Some(Request::New { source: None, .. })
    ));
    draft.path = "/tmp/../shared".into();
    assert!(draft.request(false, None).is_none());
    draft.path = format!("/{}", "a".repeat(4096));
    assert!(draft.request(false, None).is_none());
}

#[test]
fn clone_picker_keeps_failed_input_and_never_silently_initializes() {
    let mut w = Dialog::open(Page::Clone);
    w.state.clone_draft.source = "~/fixture".into();
    w.state.clone_draft.path = "~/output".into();
    w.state.clone_draft.branch = "next".into();
    let Some(Intent::Remote(request)) = w.click("Review clone") else {
        panic!()
    };
    assert!(matches!(
        &request,
        Request::New { source: Some(url), branch, path }
            if url.as_str() == "/tmp/fixture" && path.as_str() == "/tmp/output" && branch.as_str() == "next"
    ));
    w.state.finished(&request, false);
    assert!(w.state.dirty());
    assert_eq!(w.state.clone_draft.source, "~/fixture");
    w.state.finished(&request, true);
    assert!(!w.state.active());
}

#[test]
fn tag_force_and_remote_removal_are_distinct_explicit_requests() {
    let mut w = Dialog::open(Page::Push);
    w.click("Tag");
    w.click("Local source · Choose…");
    w.click("v1");
    w.click("Advanced");
    w.click("Force with lease");
    let Some(Intent::Remote(Request::Push {
        tag: true,
        track: false,
        mode: Mode::Lease,
        source,
        destination,
        ..
    })) = w.click("Review force with lease")
    else {
        panic!()
    };
    assert_eq!(source.as_str(), "v1");
    assert_eq!(destination, source);
    let mut settings = Dialog::open(Page::Peers);
    assert!(matches!(
        settings.click("Remove remote…"),
        Some(Intent::Remote(Request::Remove { name })) if name.as_str() == "team/api"
    ));
}

#[test]
fn multiple_remotes_without_an_upstream_require_a_deliberate_choice() {
    let data = GitSnapshot {
        upstream: None,
        ..board()
    };
    let refs = names::Index::new(&data);
    assert!(refs.preferred().is_none());
}

#[test]
fn a_new_source_clears_a_previous_lease_and_upstream_choice() {
    let mut w = Dialog::open(Page::Push);
    w.click("Advanced");
    w.click("Force with lease");
    w.click("Set as upstream after pushing");
    w.click("Local source · main");
    w.click("topic");
    text(
        &w.draw(Vec::new()).0,
        "Target changed. Review force push again if needed.",
    );
    let Some(Intent::Remote(Request::Push {
        mode: Mode::Publish,
        track: false,
        source,
        destination,
        ..
    })) = w.click("Review push")
    else {
        panic!()
    };
    assert_eq!(source.as_str(), "topic");
    assert_eq!(source, destination);
}

#[test]
fn a_different_destination_clears_the_previous_force_choice() {
    let mut w = Dialog::open(Page::Push);
    w.click("Advanced");
    w.click("Force with lease");
    w.click("Set as upstream after pushing");
    w.click("Choose tracked branch");
    w.click("topic");
    text(
        &w.draw(Vec::new()).0,
        "Target changed. Review force push again if needed.",
    );
    let Some(Intent::Remote(Request::Push {
        mode: Mode::Publish,
        track: false,
        destination,
        ..
    })) = w.click("Review push")
    else {
        panic!()
    };
    assert_eq!(destination.as_str(), "topic");
}

#[test]
fn a_repository_can_override_the_fetch_default() {
    let mut w = Dialog::open(Page::Fetch);
    w.click("Override for this repository");
    w.click("Automatically fetch");
    assert!(
        matches!(w.click("Save preferences"),Some(Intent::Remote(Request::Preferences(p))) if p.custom && !p.local.enabled && p.global.enabled)
    );
}

#[test]
fn clone_draft_survives_navigation_and_cannot_be_submitted_as_an_init() {
    let mut w = Dialog::open(Page::Clone);
    w.state.clone_draft.path = "/tmp/clone-here".into();
    w.state.clone_draft.source = "/tmp/source".into();
    w.state.reset();
    assert!(w.state.dirty());
    w.state.page = Some(Page::Init);
    assert!(w.click("Review initialization").is_none());
    w.state.page = Some(Page::Clone);
    let Some(Intent::Remote(request)) = w.click("Review clone") else {
        panic!()
    };
    w.state.finished(&request, true);
    assert!(!w.state.dirty());
}

#[test]
fn remote_address_drafts_stay_with_the_selected_peer_after_a_failed_edit() {
    let mut w = Dialog::open(Page::Peers);
    w.click("Replacement remote address");
    w.draw(vec![egui::Event::Paste("~/new-remote".into())]);
    let Some(Intent::Remote(first)) = w.click("Review URL change") else {
        panic!()
    };
    assert!(matches!(&first, Request::Edit { url, .. } if url.as_str() == "/tmp/new-remote"));
    w.state.finished(&first, false);
    w.state.finished(
        &Request::Fetch {
            name: Name::cut("backup"),
            prune: false,
        },
        true,
    );
    assert!(w.state.active() && w.state.dirty());
    w.click("Remote · team/api");
    w.click("backup");
    assert!(w.click("Review URL change").is_none());
    w.state.reset();
    w.state.open(Page::Peers, 7, &w.data);
    let Some(Intent::Remote(retry)) = w.click("Review URL change") else {
        panic!()
    };
    assert_eq!(first, retry);
    w.state.finished(&retry, true);
    assert!(!w.state.dirty());
}

#[test]
fn source_and_destination_stack_only_on_narrow_windows() {
    for page in [Page::Push, Page::Pull] {
        let mut dialog = Dialog::open(page);
        for width in [430., 940.] {
            dialog.width = width;
            dialog.draw(Vec::new());
            let output = dialog.draw(Vec::new()).0;
            let from = text(&output, "From").1;
            let to = text(&output, "To").1;
            if width < 500. {
                assert!(to.top() > from.bottom());
            } else {
                assert!((to.top() - from.top()).abs() < 1. && to.left() > from.right());
            }
        }
    }
}

#[test]
fn a_long_list_of_names_reopens_at_its_top() {
    let c = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
    let names: Vec<_> = (0..60).map(|i| Name::cut(format!("name {i}"))).collect();
    let mut picker = names::Picker::default();
    let mut h = HeadlessUi::new(egui::vec2(430., 400.));
    let opener = ("Remote", egui::PointerButton::Primary);
    assert_reopens_at_its_top(&mut h, opener, "name 0", |ui| {
        picker.select(ui, &c, "Remote", "", &names);
    });
}

#[test]
fn a_list_of_names_grows_back_when_its_filter_is_cleared() {
    let c = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
    let names: Vec<_> = (0..60).map(|i| Name::cut(format!("name {i}"))).collect();
    let mut picker = names::Picker::default();
    let mut h = HeadlessUi::new(egui::vec2(430., 400.));
    let mut settle = |events: Vec<egui::Event>| {
        let mut draw = |ui: &mut egui::Ui| {
            picker.select(ui, &c, "Remote", "", &names);
        };
        for event in events {
            h.frame(vec![event], &mut draw);
        }
        (0..10)
            .map(|_| h.frame(Vec::new(), &mut draw))
            .last()
            .unwrap()
    };
    let rows = |drawn: &crate::test_frame::Drawn| {
        (0..60)
            .filter(|i| drawn.has_text(&format!("name {i}")))
            .count()
    };
    let button = settle(Vec::new()).text_rect("Remote").center();
    let opened = settle(test_events::click_at(button));
    let all = rows(&opened);
    assert!(all > 5, "{all}");
    let field = opened.text_rect("Filter names").center();
    settle(test_events::click_at(field));
    assert_eq!(rows(&settle(vec![test_events::text("59")])), 1);
    let back = [egui::Key::Backspace; 2].map(test_events::press);
    assert_eq!(rows(&settle(back.to_vec())), all);
}
