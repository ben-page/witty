//! Follow real publication handles through the router and a disposable repository.

use super::*;
use std::path::Path;
use witty_protocol::{
    GitSnapshot, WireText,
    review::{
        Comparison, Options, Patch, PathKey,
        explore::{Page, Request},
        history,
    },
};

struct Review {
    client: TestClient,
    ws: WorkspaceId,
    tab: TabId,
    generation: u64,
    request: u64,
    _server: TestServer,
}

impl Review {
    fn connect(root: &str) -> (Self, Box<GitSnapshot>) {
        let (server, _) = TestServer::scripted_with(|cfg| {
            cfg.git = Some(Arc::new(common::git_reader(cfg, env(Path::new(root)))));
        });
        let (mut client, _) = attach(&server);
        let ws = client.workspace.as_ref().expect("workspace").id;
        let (tab, data) = open(
            &mut client,
            ws,
            root,
            GitOpen::Folder(WirePath::new(root).expect("root")),
            1,
        );
        (
            Self {
                client,
                ws,
                tab,
                generation: 1,
                request: 1,
                _server: server,
            },
            data,
        )
    }
    fn read(&mut self, q: GitQuery) -> GitAnswer {
        self.request += 1;
        ask(
            &self.client,
            self.ws,
            self.tab,
            self.request,
            self.generation,
            q,
        );
        let reply = answer(&mut self.client, self.request);
        if matches!(reply, GitAnswer::Snapshot(_)) {
            self.generation = self.request;
        }
        reply
    }
    fn explore(&mut self, q: Request) -> Page {
        let response = self.read(GitQuery::Explore(Box::new(q)));
        let GitAnswer::Explore(page) = response else {
            panic!("explore failed {response:?}");
        };
        *page
    }
}

fn init(root: &Path) {
    git(root, &["init", "-q", "-b", "main"]);
    fs::write(root.join("notes"), "first\nsecond\nthird\nfourth\n").expect("file");
    git(root, &["add", "notes"]);
    git(root, &["commit", "-q", "-m", "Add notes"]);
}

#[test]
fn a_live_ref_change_never_retargets_the_frozen_walk_or_a_path() {
    let (_temp, root) = common::canonical_tempdir();
    let dir = Path::new(&root);
    init(dir);
    let (mut review, data) = Review::connect(&root);
    let head = data.head.expect("HEAD");
    assert_eq!(data.graph.lanes.len(), 1);
    assert!(matches!(
        review.read(GitQuery::CheckWalk),
        GitAnswer::Moved(false)
    ));
    let Page::Tree(tree) = review.explore(Request::tree(head.clone(), None)) else {
        panic!("tree");
    };
    let file = &tree.entries[0].path;
    assert_eq!(file.label.as_str(), "notes");
    assert!(
        matches!(review.read(GitQuery::Editor(file.key)),GitAnswer::Editor(p) if Path::new(p.as_str())==dir.join("notes"))
    );
    fs::write(dir.join("notes"), "replacement\n").expect("edit");
    git(dir, &["commit", "-qam", "Replace the notes"]);
    assert!(matches!(
        review.read(GitQuery::CheckWalk),
        GitAnswer::Moved(true)
    ));
    let GitAnswer::History(walk) = review.read(GitQuery::History(Box::default())) else {
        panic!("history");
    };
    assert!(walk.moved);
    assert_eq!(walk.commits.len(), 1);
    assert_eq!(walk.commits[0].oid, head);
    let Page::Content(content) = review.explore(Request::blame(head.clone(), file)) else {
        panic!("blame");
    };
    assert_eq!(content.lines[0].text.as_str(), "first");
    assert_eq!(content.lines[0].origin.as_ref().expect("origin").at, head);
    let next = match review.read(GitQuery::Refresh) {
        GitAnswer::Snapshot(next) => next,
        other => panic!("expected a refreshed snapshot, got {other:?}"),
    };
    assert_eq!(next.commits.len(), 2);
    assert_ne!(next.head, Some(head.clone()));
    assert!(matches!(
        review.read(GitQuery::Editor(file.key)),
        GitAnswer::Error { .. }
    ));
    assert!(matches!(
        review.read(GitQuery::Explore(Box::new(Request::blob(head, file)))),
        GitAnswer::Error { .. }
    ));
}

#[test]
fn rename_history_and_patches_use_published_bytes_not_the_display_label() {
    let (_temp, root) = common::canonical_tempdir();
    let dir = Path::new(&root);
    init(dir);
    let name = ":(glob)* notes";
    git(dir, &["mv", "notes", name]);
    git(dir, &["commit", "-qm", "Move notes"]);
    let (mut review, data) = Review::connect(&root);
    let head = data.head.expect("HEAD");
    let range = Comparison::commit(head.clone());
    let Page::Files(files) = review.explore(Request::files(range.clone())) else {
        panic!("changes");
    };
    let change = &files.changes[0];
    assert_eq!(change.status, b'R');
    let old = change.original.as_ref().expect("old path");
    assert_eq!(old.label.as_str(), "notes");
    let patch = Patch {
        range,
        path: Some(change.path.key),
        original: Some(old.key),
        options: Options {
            context: 7,
            ..Options::default()
        },
    };
    let GitAnswer::Preview { text, .. } = review.read(GitQuery::Compare(Box::new(patch))) else {
        panic!("diff");
    };
    assert!(
        text.contains("rename from notes") && text.contains("rename to :(glob)* notes"),
        "{text}"
    );
    let mut forged = change.path.clone();
    forged.label = WireText::cut("../../outside");
    let t = history::Request::trace(head, forged, true);
    let GitAnswer::History(walk) = review.read(GitQuery::History(Box::new(t))) else {
        panic!("file history");
    };
    assert_eq!(walk.commits.len(), 2);
    let shown = walk.request.filter.path.expect("republished");
    assert_eq!(shown.label.as_str(), name);
    assert_ne!(shown.key, change.path.key);
    assert!(
        matches!(review.read(GitQuery::Editor(shown.key)),GitAnswer::Editor(p) if Path::new(p.as_str())==dir.join(name))
    );
}

#[test]
fn unlisted_ids_and_fabricated_row_numbers_are_never_git_arguments() {
    let (_temp, root) = common::canonical_tempdir();
    init(Path::new(&root));
    let (mut review, _) = Review::connect(&root);
    for unknown in ["HEAD", "--output=oops", &"b".repeat(40)] {
        let req = Request::tree(WireText::cut(unknown), None);
        assert!(matches!(
            review.read(GitQuery::Explore(Box::new(req))),
            GitAnswer::Error { .. }
        ));
    }
    assert!(matches!(
        review.read(GitQuery::Editor(PathKey {
            request: 1,
            index: u32::MAX
        })),
        GitAnswer::Error { .. }
    ));
    assert!(!Path::new(&root).join("oops").exists());
    assert!(matches!(
        review.read(GitQuery::Commit(0)),
        GitAnswer::Preview { .. }
    ));
}
