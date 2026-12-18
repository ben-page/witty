//! Real Git sequencer, isolated history and no global user config.
use super::{apply, basis, environment, git, prepare, repo, snapshot};
use std::{fs, path::PathBuf};
use witty_core::git::{
    integration,
    rewrite::{Action, Plan, Request, Step},
    stage,
    write::{self, Prepared, Problem, Success},
};
use witty_git::Git;

struct Fixture {
    root: tempfile::TempDir,
    dir: PathBuf,
}

fn request(action: Request) -> write::Request {
    write::Request::Rewrite(Box::new(action))
}

impl Fixture {
    fn new() -> Self {
        let (root, _) = repo();
        let dir = root.path().join("repo");
        fs::write(
            root.path().join(".gitconfig"),
            "[user]\nname=Test\nemail=test@example.invalid\n",
        )
        .unwrap();
        git(&dir, &["switch", "-c", "topic"]);
        Self { root, dir }
    }

    fn git(&self, args: &[&str]) -> String {
        git(&self.dir, args)
    }

    fn commit(&self, name: &str, text: &str) -> String {
        fs::write(self.dir.join(name), format!("{text}\n")).unwrap();
        self.git(&["add", "--", name]);
        self.git(&["commit", "-m", text]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn inspect(&self, first: &str) -> Plan {
        let reader = Git::new(environment(self.root.path()));
        let (id, board) = snapshot(&reader, &self.dir);
        let action = request(Request::Inspect(first.into()));
        let Prepared::Details(write::Details::Rewrite(details)) =
            prepare(&reader, &id, &basis(&board), &action).unwrap()
        else {
            panic!()
        };
        Plan {
            first: first.into(),
            head: board.head.unwrap(),
            onto: None,
            steps: details
                .commits
                .into_iter()
                .map(|c| Step {
                    oid: c.oid,
                    action: Action::Pick,
                    message: String::new(),
                })
                .collect(),
        }
    }

    fn execute(&self, action: &write::Request) -> Result<Success, Problem> {
        let reader = Git::new(environment(self.root.path()));
        let (id, board) = snapshot(&reader, &self.dir);
        let base = basis(&board);
        let Prepared::Confirm(plan) = prepare(&reader, &id, &base, action)? else {
            panic!()
        };
        if let write::Request::Rewrite(_) = action {
            assert!(plan.destructive);
            assert!(
                plan.description
                    .contains(&format!("refs/witty/recovery/{}", board.head.unwrap()))
            );
        }
        apply(&reader, &id, &base, action, &plan)
    }

    fn transition(&self, action: integration::Action) {
        self.execute(&write::Request::Integration(Box::new(
            integration::Request::Transition(action),
        )))
        .unwrap();
    }
}

#[test]
fn replay_uses_reviewed_messages_as_data_and_keeps_original_tip() {
    let f = Fixture::new();
    f.commit("a", "base");
    let first = f.commit("b", "B");
    f.commit("c", "C");
    f.commit("d", "D");
    f.commit("e", "E");
    let old = f.commit("f", "F");
    let mut plan = f.inspect(&first);
    plan.steps.swap(0, 1);
    plan.steps[0].action = Action::Reword;
    plan.steps[0].message = "C'\n\nexec touch injected\n$(touch injected)".into();
    plan.steps[2].action = Action::Squash;
    plan.steps[2].message = "combined\n\nB + D".into();
    plan.steps[3].action = Action::Fixup;
    plan.steps[4].action = Action::Drop;
    f.execute(&request(Request::Start(plan))).unwrap();
    assert_eq!(f.git(&["log", "--format=%s"]), "combined\nC'\nbase");
    assert_eq!(f.git(&["log", "-1", "--format=%b"]), "B + D");
    assert_eq!(
        f.git(&["log", "-1", "--format=%b", "HEAD^"]),
        "exec touch injected\n$(touch injected)"
    );
    assert_eq!(f.git(&["ls-files"]), "a\nb\nc\nd\ne");
    assert!(!f.dir.join("injected").exists());
    assert_eq!(
        f.git(&["rev-parse", &format!("refs/witty/recovery/{old}")]),
        old
    );
}

#[test]
fn plans_cannot_hide_insert_or_repeat_commits_or_change_the_head() {
    let f = Fixture::new();
    let base = f.commit("a", "base");
    let first = f.commit("b", "first");
    let head = f.commit("c", "second");
    let original = f.inspect(&first);
    for change in 0..8 {
        let mut plan = original.clone();
        match change {
            0 => {
                plan.steps.pop();
            }
            1 => plan.steps[0].oid.clone_from(&head),
            2 => plan.steps[0].oid.clone_from(&base),
            3 => plan.steps[0].action = Action::Fixup,
            4 => plan.steps[1].action = Action::Reword,
            5 => plan.onto = Some(head.clone()),
            6 => plan.head.clone_from(&first),
            _ => plan.steps.iter_mut().for_each(|s| s.action = Action::Drop),
        }
        assert!(f.execute(&request(Request::Start(plan))).is_err());
        assert_eq!(f.git(&["rev-parse", "HEAD"]), head);
        assert!(f.git(&["for-each-ref", "refs/witty"]).is_empty());
    }
    f.git(&["branch", "-m", "main"]);
    assert!(
        f.execute(&request(Request::Start(original)))
            .unwrap_err()
            .message
            .contains("protected")
    );
}

fn amend(message: &str) -> write::Request {
    write::Request::Stage(Box::new(stage::Request::Commit(Box::new(stage::Commit {
        message: message.into(),
        amend: true,
        sign_off: false,
        sign: false,
        identity: None,
    }))))
}

#[test]
fn paused_edit_and_replacement_message_survive_a_new_client() {
    let f = Fixture::new();
    let first = f.commit("a", "base");
    f.commit("b", "next");
    let mut plan = f.inspect(&first);
    plan.steps[0].action = Action::Edit;
    plan.steps[1].action = Action::Reword;
    plan.steps[1].message = "next edited".into();
    f.execute(&request(Request::Start(plan))).unwrap();
    assert!(f.dir.join(".git/rebase-merge/amend").is_file());
    f.execute(&amend("base edited")).unwrap();
    f.transition(integration::Action::Continue);
    assert_eq!(f.git(&["log", "--format=%s"]), "next edited\nbase edited");
    assert_eq!(f.git(&["branch", "--show-current"]), "topic");
}

#[test]
fn resolve_or_abort_a_reordered_conflict() {
    for abort in [false, true] {
        let f = Fixture::new();
        f.commit("x", "base");
        let first = f.commit("x", "step 1");
        let old = f.commit("x", "step 2");
        let tree = f.git(&["rev-parse", "HEAD^{tree}"]);
        let mut plan = f.inspect(&first);
        plan.steps.swap(0, 1);
        plan.steps[1].action = Action::Drop;
        let failed = f.execute(&request(Request::Start(plan))).unwrap_err();
        assert!(failed.message.contains("conflicts"), "{}", failed.message);
        if abort {
            f.transition(integration::Action::Abort);
            assert_eq!(f.git(&["rev-parse", "HEAD"]), old);
        } else {
            fs::write(f.dir.join("x"), "resolved\n").unwrap();
            f.git(&["add", "x"]);
            assert!(f.execute(&amend("unexpected amend")).is_err());
            f.transition(integration::Action::Continue);
            assert_eq!(f.git(&["show", "HEAD:x"]), "resolved");
            let recover = witty_core::git::recovery::Request::Recover {
                at: old,
                name: "before-rebase".into(),
            };
            f.execute(&write::Request::Recovery(Box::new(recover)))
                .unwrap();
            assert_eq!(f.git(&["rev-parse", "before-rebase^{tree}"]), tree);
            assert_ne!(f.git(&["rev-parse", "HEAD^{tree}"]), tree);
        }
        assert_eq!(f.git(&["branch", "--show-current"]), "topic");
    }
}

#[test]
fn recreates_two_parent_merges_and_rejects_incompatible_reorder() {
    let f = Fixture::new();
    let base = f.commit("base", "base");
    let first = f.commit("a", "shared");
    f.git(&["switch", "-c", "side"]);
    f.commit("b", "side");
    f.git(&["switch", "topic"]);
    f.commit("c", "topic");
    f.git(&["merge", "--no-ff", "-m", "merge side", "side"]);
    let mut plan = f.inspect(&first);
    plan.steps.swap(1, 2);
    assert!(
        f.execute(&request(Request::Start(plan.clone())))
            .unwrap_err()
            .message
            .contains("preserve merges")
    );
    assert!(f.git(&["for-each-ref", "refs/witty"]).is_empty());
    plan.steps.swap(1, 2);
    plan.steps[0].action = Action::Reword;
    plan.steps[0].message = "new shared".into();
    f.execute(&request(Request::Start(plan))).unwrap();
    assert_eq!(f.git(&["log", "-1", "--format=%s", "HEAD^1"]), "topic");
    assert_eq!(f.git(&["log", "-1", "--format=%s", "HEAD^2"]), "side");
    assert_eq!(
        f.git(&["log", "-1", "--format=%s", "HEAD^2^"]),
        "new shared"
    );
    assert_eq!(f.git(&["rev-parse", "HEAD^1^^"]), base);
}

#[test]
fn new_base_is_an_exact_commit_and_ignored_files_are_protected() {
    let f = Fixture::new();
    f.commit("a", "base");
    f.git(&["switch", "-c", "other"]);
    let target = f.commit("b", "other");
    f.git(&["switch", "topic"]);
    let first = f.commit("c", "first");
    let mut plan = f.inspect(&first);
    plan.onto = Some(target.clone());
    let action = request(Request::Start(plan));
    fs::write(f.dir.join(".git/info/exclude"), "b\n").unwrap();
    fs::write(f.dir.join("b"), "private").unwrap();
    assert!(f.execute(&action).unwrap_err().message.contains("ignored"));
    assert_eq!(fs::read_to_string(f.dir.join("b")).unwrap(), "private");
    fs::remove_file(f.dir.join("b")).unwrap();
    f.execute(&action).unwrap();
    assert_eq!(f.git(&["rev-parse", "HEAD^"]), target);
    assert_eq!(f.git(&["ls-files"]), "a\nb\nc");
}

#[test]
fn rejected_when_the_destination_already_contains_selected_commits() {
    let f = Fixture::new();
    f.commit("a", "base");
    let first = f.commit("b", "first");
    f.git(&["switch", "-c", "side"]);
    let target = f.commit("x", "side");
    f.git(&["switch", "topic"]);
    f.commit("c", "topic");
    let mut plan = f.inspect(&first);
    plan.onto = Some(target);
    let error = f.execute(&request(Request::Start(plan))).unwrap_err();
    assert!(error.message.contains("already includes"));
    assert!(f.git(&["for-each-ref", "refs/witty"]).is_empty());
}

#[test]
fn protects_an_ignored_path_only_present_in_the_middle_of_a_replay() {
    let f = Fixture::new();
    f.commit("a", "base");
    let first = f.commit("b", "first");
    f.commit("x", "temporary");
    f.git(&["rm", "--", "x"]);
    f.git(&["commit", "-m", "remove"]);
    let plan = f.inspect(&first);
    fs::write(f.dir.join(".git/info/exclude"), "x\n").unwrap();
    fs::write(f.dir.join("x"), "private").unwrap();
    assert!(
        f.execute(&request(Request::Start(plan)))
            .unwrap_err()
            .message
            .contains("ignored")
    );
    assert_eq!(fs::read_to_string(f.dir.join("x")).unwrap(), "private");
}

#[test]
fn an_octopus_merge_is_explained_before_the_branch_is_touched() {
    let f = Fixture::new();
    f.commit("a", "base");
    let first = f.commit("b", "shared");
    for name in ["one", "two"] {
        f.git(&["switch", "-c", name]);
        f.commit(name, name);
        f.git(&["switch", "topic"]);
    }
    f.commit("c", "topic");
    f.git(&["merge", "one", "two", "-m", "combine"]);
    let error = f.execute(&request(Request::Inspect(first))).unwrap_err();
    assert!(error.message.contains("octopus"));
    assert!(!f.dir.join(".git/rebase-merge").exists());
    assert!(f.git(&["for-each-ref", "refs/witty"]).is_empty());
}

#[test]
fn a_common_root_can_be_reworded_without_flattening_merges() {
    let f = Fixture::new();
    let first = f.commit("a", "shared root");
    f.git(&["switch", "-c", "side"]);
    f.commit("b", "side");
    f.git(&["switch", "topic"]);
    f.commit("c", "topic");
    f.git(&["merge", "--no-ff", "-m", "merge side", "side"]);
    let mut plan = f.inspect(&first);
    plan.steps[0].action = Action::Reword;
    plan.steps[0].message = "replacement root".into();
    f.execute(&request(Request::Start(plan))).unwrap();
    assert_eq!(
        f.git(&["log", "-1", "--format=%s", "HEAD^2^"]),
        "replacement root"
    );
    assert_eq!(
        f.git(&["rev-parse", "HEAD^1^"]),
        f.git(&["rev-parse", "HEAD^2^"])
    );
}

#[test]
fn a_new_working_change_after_review_blocks_start_before_creating_refs() {
    let f = Fixture::new();
    f.commit("a", "base");
    let first = f.commit("b", "first");
    let mut plan = f.inspect(&first);
    plan.steps[0].action = Action::Reword;
    plan.steps[0].message = "replacement".into();
    let action = request(Request::Start(plan));
    let reader = Git::new(environment(f.root.path()));
    let (id, board) = snapshot(&reader, &f.dir);
    let base = basis(&board);
    let Prepared::Confirm(preview) = prepare(&reader, &id, &base, &action).unwrap() else {
        panic!()
    };
    fs::write(f.dir.join("b"), "unsaved").unwrap();
    assert!(apply(&reader, &id, &base, &action, &preview).is_err());
    assert_eq!(f.git(&["rev-parse", "HEAD"]), first);
    assert!(f.git(&["for-each-ref", "refs/witty"]).is_empty());
    assert_eq!(fs::read_to_string(f.dir.join("b")).unwrap(), "unsaved");
}
