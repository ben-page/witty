//! Editor regression tests with no subprocesses or real workspace.
use super::*;
use crate::app::test_support::{text, window};
use witty_protocol::{
    GitSnapshot, TabId, WireVec,
    write::rewrite::{Commit, Message},
};

fn fixture(subjects: &[&str]) -> Details {
    let commits = subjects
        .iter()
        .enumerate()
        .map(|(i, subject)| Commit {
            oid: Oid::cut(format!("{:040x}", i + 1)),
            parents: WireVec::default(),
            message: Message::cut(*subject),
        })
        .collect();
    Details {
        base: None,
        commits: WireVec::try_new(commits).unwrap(),
    }
}

#[test]
fn autosquash_follows_unique_targets_and_keeps_unmatched_rows() {
    let data = fixture(&[
        "base",
        "other",
        "fixup! base",
        "squash! base",
        "amend! other\n\nreplacement",
        "fixup! absent",
    ]);
    let mut draft = Draft::new(&data);
    assert_eq!(draft.autosquash(), 3);
    let Request::Start { steps, .. } = draft.request().unwrap() else {
        panic!()
    };
    let row = |i: usize| (&steps[i].oid, steps[i].action);
    assert_eq!(row(1), (&data.commits[2].oid, Action::Fixup));
    assert_eq!(row(2), (&data.commits[3].oid, Action::Squash));
    assert_eq!(steps[2].message.as_str(), "base\n\nsquash! base");
    assert_eq!(row(4), (&data.commits[4].oid, Action::Squash));
    assert_eq!(steps[4].message.as_str(), "replacement");
    assert_eq!(row(5), (&data.commits[5].oid, Action::Pick));
    assert_eq!(
        Draft::new(&fixture(&["one", "one", "fixup! one"])).autosquash(),
        0
    );
}

#[test]
fn invalid_sequences_and_oversize_replacements_do_not_request_review() {
    let mut draft = Draft::new(&fixture(&["one", "two"]));
    draft.rows[0].action = Action::Drop;
    draft.rows[1].action = Action::Squash;
    assert!(draft.request().is_err());
    draft.rows[1].action = Action::Reword;
    draft.rows[1].reword = "a".repeat(MESSAGE_BYTES + 1);
    assert!(draft.request().is_err());
}

#[test]
fn narrow_window_shows_the_order_and_retains_failed_edits() {
    let data = fixture(&["first", "second"]);
    let board = GitSnapshot {
        head: Some(data.commits[1].oid.clone()),
        ..GitSnapshot::default()
    };
    let mut editor = State {
        open: true,
        first: Some(data.commits[0].oid.clone()),
        ..State::default()
    };
    editor.details(4, &data);
    let draft = editor.draft.as_mut().unwrap();
    draft.rows[0].action = Action::Reword;
    draft.rows[0].reword = "new first".into();
    let request = draft.request().unwrap();
    editor.finished(&request, false);
    let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
    let context = Context {
        tab: TabId(1),
        generation: 0,
        data: &board,
        c: &colors,
        selected: None,
        commit: None,
        patch: None,
        home: None,
        background: None,
    };
    let ui = egui::Context::default();
    let mut render = || {
        ui.run_ui(
            egui::RawInput {
                screen_rect: Some(window(395., 690.)),
                ..egui::RawInput::default()
            },
            |ui| {
                editor.draw(ui, &context);
            },
        )
    };
    render().textures_delta.clear();
    let mut shown = render();
    shown.textures_delta.clear();
    assert!(text(&shown, "Review rebase").1.right() < 395.);
    assert!(text(&shown, "new first").1.top() < text(&shown, "second").1.top());
    editor.reset();
    assert!(!editor.active() && editor.dirty());
    editor.finished(&request, true);
    assert!(!editor.dirty());
}

#[test]
fn rechecking_the_same_range_keeps_edits_and_rejects_a_changed_range() {
    let data = fixture(&["first", "second"]);
    let mut editor = State {
        open: true,
        first: Some(data.commits[0].oid.clone()),
        ..State::default()
    };
    editor.details(12, &data);
    editor.draft.as_mut().unwrap().rows[1].action = Action::Drop;
    editor.recheck = Some(4);
    editor.details(13, &fixture(&["first", "different"]));
    assert_eq!(editor.generation, 0);
    assert!(editor.dirty());
    editor.recheck = Some(5);
    editor.details(14, &data);
    assert_eq!(editor.generation, 5);
    assert_eq!(editor.draft.as_ref().unwrap().rows[1].action, Action::Drop);
}

#[test]
fn drop_marks_only_requested_commits_in_the_reviewable_plan() {
    let data = fixture(&["base", "drop one", "keep", "drop two"]);
    let mut editor = State {
        open: true,
        first: Some(data.commits[0].oid.clone()),
        quick: Some((
            Action::Drop,
            vec![data.commits[1].oid.clone(), data.commits[3].oid.clone()],
        )),
        ..State::default()
    };
    editor.details(1, &data);
    let Request::Start { steps, .. } = editor.draft.as_ref().unwrap().request().unwrap() else {
        panic!()
    };
    assert_eq!(
        steps.iter().map(|s| s.action).collect::<Vec<_>>(),
        [Action::Pick, Action::Drop, Action::Pick, Action::Drop]
    );
}

#[test]
fn quick_actions_preselect_only_the_clicked_row_and_require_its_parent_for_folding() {
    for action in [Action::Edit, Action::Reword, Action::Squash, Action::Fixup] {
        let mut data = fixture(&["parent", "target", "tip"]);
        data.commits[1].parents = [data.commits[0].oid.clone()].into();
        let mut editor = State {
            open: true,
            first: Some(data.commits[0].oid.clone()),
            quick: Some((action, vec![data.commits[1].oid.clone()])),
            ..State::default()
        };
        editor.details(1, &data);
        let Request::Start { steps, .. } = editor.draft.as_ref().unwrap().request().unwrap() else {
            panic!()
        };
        assert_eq!(
            steps.iter().map(|s| s.action).collect::<Vec<_>>(),
            [Action::Pick, action, Action::Pick]
        );
        editor.quick = Some((Action::Squash, vec![data.commits[2].oid.clone()]));
        editor.details(2, &data);
        assert!(!editor.dirty());
        assert!(editor.quick_issue.is_some());
    }
}
