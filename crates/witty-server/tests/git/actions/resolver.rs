//! A real externally started merge through the private socket. A window keeps
//! its conflict ticket after refresh, but a detached window leaves only the
//! saved file and the unresolved index for the next client.

use super::*;
use witty_protocol::{
    AttachTo, GitSnapshot,
    write::integration::{self, Body, Draft, Kind, Request as Resolver, Resolution},
};

const GAP: &str = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\nm\nn\no\np\n";

fn version(owner: &str) -> String {
    format!("{owner} left\n{GAP}{owner} right\n")
}

fn terminal_conflict() -> Checkout {
    let w = Checkout::new();
    let home = w.dir.parent().expect("fixture HOME");
    fs::write(
        home.join(".gitconfig"),
        "[user]\nname=Tester\nemail=tester@example.invalid\n",
    )
    .expect("fixture identity for merge continuation");
    let commit = |name: &str| {
        fs::write(w.dir.join("file"), version(name)).expect("change");
        git(&w.dir, &["commit", "-q", "-a", "-m", name]);
    };
    commit("starting");
    git(&w.dir, &["switch", "-q", "-c", "incoming"]);
    commit("incoming");
    git(&w.dir, &["switch", "-q", "main"]);
    commit("current");
    merge(home, &w.dir);
    assert_eq!(w.inspect(&["ls-files", "-u"]).lines().count(), 3);
    w
}

fn merge(home: &Path, worktree: &Path) {
    let merge = Command::new("git")
        .current_dir(worktree)
        .env_clear()
        .envs(env(home))
        .args(["merge", "--no-edit", "incoming"])
        .output()
        .expect("terminal merge");
    assert_eq!(merge.status.code(), Some(1));
}

fn board(w: &mut Checkout, request: u64, generation: u64) -> Box<GitSnapshot> {
    let query = if generation == 0 {
        GitQuery::Approve(WirePath::new(w.dir.to_str().expect("path")).expect("folder"))
    } else {
        GitQuery::Refresh
    };
    ask(&w.client, w.ws, w.tab, request, generation, query);
    let GitAnswer::Snapshot(board) = answer(&mut w.client, request) else {
        panic!("missing refreshed status")
    };
    board
}

fn prepare(request: Resolver) -> Action {
    Action::Prepare(Request::Integration(Box::new(request)))
}

fn read(w: &mut Checkout, request: u64, generation: u64, action: Resolver) -> String {
    w.action(request, generation, prepare(action));
    let (_, event) = w.reply(request);
    if let Event::Finished(outcome) = &event {
        panic!("conflict read {request} failed: {}", outcome.message);
    }
    let Event::Details(Details::Integration(details)) = event else {
        panic!("expected resolver")
    };
    assert_eq!(details.label.as_str(), "file");
    assert_eq!(details.ongoing.kind, Kind::Merge);
    assert!(details.stages.iter().all(Option::is_some));
    let Body::Text(text) = details.working else {
        panic!("expected complete text")
    };
    text.0.into_string()
}

fn open_file(w: &mut Checkout, request: u64, generation: u64) -> String {
    read(
        w,
        request,
        generation,
        Resolver::Open(PathKey::status(generation, 0, false)),
    )
}

fn save(ticket: u64, text: &str) -> Resolver {
    Resolver::Resolve {
        ticket,
        resolution: Resolution::Save(Draft(WireText::try_new(text).expect("fits"))),
    }
}

fn execute(w: &mut Checkout, request: u64, generation: u64, action: Resolver) {
    w.action(request, generation, prepare(action));
    let operation = w.review(request);
    w.action(request, generation, Action::Confirm(operation));
    let result = w.result(request);
    assert!(result.success && result.refresh, "{}", result.message);
}

#[test]
fn save_refresh_reload_mark_and_continue_keep_separate_reviews() {
    let mut w = terminal_conflict();
    let fresh = board(&mut w, 2, 1);
    assert!(fresh.files[0].conflict);
    assert!(
        !fresh
            .ongoing
            .expect("merge")
            .permits(integration::Action::Continue)
    );
    let before = w.inspect(&["ls-files", "-u"]);
    let conflicted = open_file(&mut w, 3, 2);
    assert_eq!(conflicted.matches("<<<<<<<").count(), 2);
    let selected = version("resolved");
    execute(&mut w, 4, 2, save(3, &selected));
    assert_eq!(w.inspect(&["ls-files", "-u"]), before);
    assert_eq!(
        fs::read_to_string(w.dir.join("file")).expect("result"),
        selected
    );
    assert!(board(&mut w, 5, 2).files[0].conflict);
    assert_eq!(read(&mut w, 6, 5, Resolver::Reload(3)), selected);
    execute(
        &mut w,
        7,
        5,
        Resolver::Resolve {
            ticket: 6,
            resolution: Resolution::Mark,
        },
    );
    assert_eq!(w.inspect(&["ls-files", "-u"]), "");
    assert_eq!(w.inspect(&["show", ":file"]), selected);
    let staged = board(&mut w, 8, 5);
    assert!(
        staged
            .ongoing
            .expect("merge ready")
            .permits(integration::Action::Continue)
    );
    execute(
        &mut w,
        9,
        8,
        Resolver::Transition(integration::Action::Continue),
    );
    assert!(board(&mut w, 10, 8).ongoing.is_none());
    assert_eq!(w.inspect(&["show", "HEAD:file"]), selected);
    assert_eq!(
        w.inspect(&["log", "-1", "--format=%P"])
            .split_whitespace()
            .count(),
        2
    );
}

#[test]
fn reattaching_discovers_the_remaining_block_without_borrowing_an_old_ticket() {
    let mut w = terminal_conflict();
    assert!(board(&mut w, 2, 1).files[0].conflict);
    let text = open_file(&mut w, 3, 2);
    let (_, second) = text.split_once(">>>>>>> incoming\n").expect("first marker");
    let partial = format!("resolved left\n{second}");
    assert_eq!(partial.matches("<<<<<<<").count(), 1);
    execute(&mut w, 4, 2, save(3, &partial));
    w.client.send(&ClientMsg::Detach);
    w.client.wait_eof();
    w.client = common::attach_with(&w.server, AttachTo::Workspace(w.ws));
    let view = w
        .client
        .wait_workspace(|ws| ws.id == w.ws && !ws.tabs.is_empty());
    assert_eq!(view.tabs[view.active_tab as usize].id, w.tab);
    let status = board(&mut w, 5, 0);
    let ongoing = status.ongoing.expect("reopened merge");
    assert_eq!(ongoing.kind, Kind::Merge);
    assert!(ongoing.unresolved && ongoing.permits(integration::Action::Abort));
    w.action(6, 5, prepare(Resolver::Reload(3)));
    assert!(!w.result(6).success);
    assert_eq!(open_file(&mut w, 7, 5), partial);
    let resolved = version("resolved");
    execute(&mut w, 8, 5, save(7, &resolved));
    assert_eq!(read(&mut w, 9, 5, Resolver::Reload(7)), resolved);
    execute(
        &mut w,
        10,
        5,
        Resolver::Resolve {
            ticket: 9,
            resolution: Resolution::Mark,
        },
    );
    assert_eq!(w.inspect(&["show", ":file"]), resolved);
    assert_eq!(w.inspect(&["ls-files", "-u"]), "");
}

#[test]
fn retaining_a_ticket_never_allows_overwriting_an_external_resolution() {
    let mut w = terminal_conflict();
    assert!(board(&mut w, 2, 1).files[0].conflict);
    open_file(&mut w, 3, 2);
    fs::write(w.dir.join("file"), "external result\n").expect("external edit");
    assert!(board(&mut w, 4, 2).files[0].conflict);
    w.action(5, 4, prepare(save(3, "stale\n")));
    assert!(!w.result(5).success);
    assert_eq!(read(&mut w, 6, 4, Resolver::Reload(3)), "external result\n");
    assert_eq!(
        fs::read_to_string(w.dir.join("file")).expect("result"),
        "external result\n"
    );
}

#[test]
fn linked_checkout_with_an_identical_conflict_path_gets_no_ticket() {
    use witty_protocol::TabContentView;
    let mut w = terminal_conflict();
    let home = w.dir.parent().expect("home");
    let docs = home.join("docs");
    git(&docs, &["commit", "-q", "-m", "docs"]);
    merge(home, &docs);
    let path = WirePath::new(docs.to_str().expect("docs")).expect("path");
    assert!(board(&mut w, 2, 1).files[0].conflict);
    open_file(&mut w, 3, 2);
    w.client.send(&ClientMsg::OpenGit {
        workspace: w.ws,
        target: GitOpen::Worktree {
            tab: w.tab,
            path: path.clone(),
        },
        another: false,
    });
    let view = w.client.wait_workspace(|ws|{
        matches!(&ws.tabs[ws.active_tab as usize].content,TabContentView::Git{folder:Some(root),..} if root==&path)
    });
    assert_eq!(view.tabs[view.active_tab as usize].id, w.tab);
    ask(&w.client, w.ws, w.tab, 4, 0, GitQuery::Refresh);
    let GitAnswer::Snapshot(fresh) = answer(&mut w.client, 4) else {
        panic!("linked checkout missing")
    };
    assert!(fresh.files[0].conflict);
    assert_eq!(fresh.root, path);
    w.action(5, 4, prepare(Resolver::Reload(3)));
    assert!(!w.result(5).success);
    assert!(open_file(&mut w, 6, 4).contains("docs change"));
}
