//! History is frozen to its original tips and resolves only literal searches and commit IDs.

use super::*;
use std::io::Write as _;
use std::process::Stdio;
use witty_core::git::{
    MAX_COMMITS,
    history::{Filter, MAX_RESULTS, Page, Request, Walk},
};

fn page(reader: &Git, dir: &Path, id: &Identity, request: Request) -> Page {
    let (_, Data::History(page)) =
        read(reader, dir, Some(id), Query::History(Box::new(request))).unwrap()
    else {
        panic!("expected a history page")
    };
    *page
}

fn moved(reader: &Git, dir: &Path, id: &Identity, walk: &Walk) -> bool {
    let (_, Data::Moved(moved)) = read(
        reader,
        dir,
        Some(id),
        Query::CheckWalk(Box::new(walk.clone())),
    )
    .unwrap() else {
        panic!("expected a revision check")
    };
    moved
}

fn request(s: &Snapshot) -> Request {
    Request {
        walk: s.walk.clone(),
        ..Request::default()
    }
}

// One batch produces a real DAG with a merge at the bottom of page one.
fn long_history(dir: &Path) {
    let mut importer = Command::new("git")
        .args(["fast-import", "--quiet"])
        .env_clear()
        .envs(environment(dir))
        .current_dir(dir)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stream = importer.stdin.take().unwrap();
    for n in 1..=131 {
        let branch = if n == 3 { "feature" } else { "main" };
        let name = if n == 3 { "Ada [Author]" } else { "Test" };
        let subject = match n {
            1 => "Base".to_owned(),
            2 => "Parallel".to_owned(),
            3 => "Topic\n\n[Literal] needle".to_owned(),
            4 => "Merge".to_owned(),
            _ => format!("Successor {n}"),
        };
        let date = 1_704_067_200 + n * 86_400;
        writeln!(stream,"commit refs/heads/{branch}\nmark :{n}\ncommitter {name} <test@example.com> {date} +0000\ndata {}\n{subject}",subject.len()).unwrap();
        if n == 3 {
            writeln!(stream, "from :1").unwrap();
        }
        if n == 4 {
            writeln!(stream, "merge :3").unwrap();
        }
        writeln!(stream).unwrap();
    }
    drop(stream);
    assert!(importer.wait().unwrap().success());
    git(dir, &["tag", "-a", "preview", "-m", "tip", "feature"]);
}

#[test]
fn a_merge_across_pages_keeps_its_order_lanes_and_labels_after_a_rewrite() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    long_history(&dir);
    let expected = git(&dir, &["rev-list", "--topo-order", "--all"]);
    let (id, s) = snapshot(&reader, &dir);
    assert_eq!(s.commits.len(), MAX_COMMITS);
    assert_eq!(s.commits[127].subject, "Merge");
    assert!(s.more_commits);
    assert!(!s.incomplete);
    assert!(!moved(&reader, &dir, &id, &s.walk));
    let first = page(&reader, &dir, &id, request(&s));
    assert_eq!(s.commits, first.commits);
    assert_eq!(s.walk.graph, first.walk.graph);
    assert!(!first.moved);
    let bottom = &s.walk.graph.lanes[127];
    assert_eq!(bottom.outgoing.len(), 2);
    git(&dir, &["update-ref", "refs/heads/main", "HEAD~128"]);
    git(&dir, &["update-ref", "refs/heads/feature", "main"]);
    git(&dir, &["update-ref", "refs/tags/preview", "main"]);
    assert!(moved(&reader, &dir, &id, &s.walk));
    let next = page(
        &reader,
        &dir,
        &id,
        Request {
            offset: 128,
            ..request(&s)
        },
    );
    assert!(next.moved);
    assert!(!next.more_commits);
    assert!(!next.incomplete);
    let actual: Vec<_> = s
        .commits
        .iter()
        .chain(&next.commits)
        .map(|c| c.oid.as_str())
        .collect();
    assert_eq!(actual, expected.lines().collect::<Vec<_>>());
    let feature = next.commits.iter().find(|c| c.subject == "Topic").unwrap();
    assert!(feature.refs.contains("preview") && feature.refs.contains("feature"));
    for &(_, to, color) in &bottom.outgoing {
        assert_eq!(next.walk.graph.lanes[0].incoming[usize::from(to)], color);
    }
    let replay = page(
        &reader,
        &dir,
        &id,
        Request {
            offset: 128,
            walk: next.walk.clone(),
            ..Request::default()
        },
    );
    assert_eq!(replay.walk.graph, next.walk.graph);
}

#[test]
fn search_reaches_older_messages_authors_dates_branch_tips_and_oid_prefixes() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    long_history(&dir);
    let (id, s) = snapshot(&reader, &dir);
    let feature = git(&dir, &["rev-parse", "feature"]);
    for filter in [
        Filter {
            author: "[author]".into(),
            ..Filter::default()
        },
        Filter {
            message: "[literal] needle".into(),
            ..Filter::default()
        },
        Filter {
            object: feature[..14].to_uppercase(),
            ..Filter::default()
        },
        Filter {
            since: "2024-01-04".into(),
            until: "2024-01-04".into(),
            ..Filter::default()
        },
    ] {
        let found = page(
            &reader,
            &dir,
            &id,
            Request {
                filter: Box::new(filter),
                ..request(&s)
            },
        );
        assert_eq!(found.commits.len(), 1, "{:?}", found.filter);
        assert_eq!(found.commits[0].oid, feature);
        assert!(found.walk.graph.lanes.is_empty());
        assert!(!found.incomplete);
    }
    let branch = page(
        &reader,
        &dir,
        &id,
        Request {
            at: Some(feature),
            ..request(&s)
        },
    );
    assert_eq!(
        branch
            .commits
            .iter()
            .map(|c| c.subject.as_str())
            .collect::<Vec<_>>(),
        ["Topic", "Base"]
    );
}

#[test]
fn file_history_follows_a_rename_through_a_merge_and_folder_history_stays_literal() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    fs::write(dir.join("before"), "line\n").unwrap();
    git(&dir, &["add", "before"]);
    git(&dir, &["commit", "-m", "Initial"]);
    git(&dir, &["checkout", "-b", "other"]);
    fs::create_dir(dir.join(":(glob)*")).unwrap();
    git(
        &dir,
        &["--literal-pathspecs", "mv", "before", ":(glob)*/after"],
    );
    git(&dir, &["commit", "-m", "Rename"]);
    git(&dir, &["checkout", "main"]);
    git(&dir, &["commit", "--allow-empty", "-m", "Parallel"]);
    git(&dir, &["merge", "--no-ff", "-m", "Merge", "other"]);
    let (id, s) = snapshot(&reader, &dir);
    let mut q = Request {
        at: s.head.clone(),
        ..request(&s)
    };
    q.filter.literal = ":(glob)*".into();
    let folder = page(&reader, &dir, &id, q.clone());
    assert_eq!(folder.commits.len(), 1);
    assert_eq!(folder.commits[0].subject, "Rename");
    q.filter.literal.clear();
    q.filter.path = Some(b":(glob)*/after".to_vec());
    q.filter.follow = true;
    let history = page(&reader, &dir, &id, q.clone());
    assert_eq!(
        history
            .commits
            .iter()
            .map(|c| c.subject.as_str())
            .collect::<Vec<_>>(),
        ["Rename", "Initial"]
    );
    q.offset = 1;
    let older = page(&reader, &dir, &id, q.clone());
    assert_eq!(older.commits, history.commits[1..]);
    q.offset = 0;
    q.filter.message = "Initial".into();
    let filtered = page(&reader, &dir, &id, q);
    assert_eq!(filtered.commits, older.commits);
}

#[test]
fn empty_bare_sha256_and_shallow_walks_handle_boundaries() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    let (id, empty) = snapshot(&reader, &dir);
    assert!(page(&reader, &dir, &id, request(&empty)).commits.is_empty());
    assert!(!moved(&reader, &dir, &id, &empty.walk));
    git(&dir, &["commit", "--allow-empty", "-m", "First"]);
    assert!(moved(&reader, &dir, &id, &empty.walk));
    git(&dir, &["commit", "--allow-empty", "-m", "Second"]);
    git(
        tmp.path(),
        &[
            "clone",
            "--bare",
            "--no-local",
            "--depth=1",
            "repo",
            "shallow",
        ],
    );
    let shallow = tmp.path().join("shallow");
    let (id, s) = snapshot(&reader, &shallow);
    assert!(s.walk.tips.shallow);
    assert_eq!(s.commits.len(), 1);
    assert!(s.commits[0].parents.is_empty());
    assert!(!s.more_commits);
    assert!(!moved(&reader, &shallow, &id, &s.walk));
    git(
        tmp.path(),
        &["init", "--object-format=sha256", "-b", "main", "sha256"],
    );
    let sha = tmp.path().join("sha256");
    git(&sha, &["commit", "--allow-empty", "-m", "Long ID"]);
    let (id, s) = snapshot(&reader, &sha);
    let p = page(&reader, &sha, &id, request(&s));
    assert_eq!(p.commits[0].oid.len(), 64);
    assert!(p.commits[0].refs.contains("HEAD"));
}

#[test]
fn invalid_search_scope_path_date_and_offset_are_rejected_even_on_an_empty_repository() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    let (id, s) = snapshot(&reader, &dir);
    for q in [
        Request {
            at: Some("--all".into()),
            ..request(&s)
        },
        Request {
            offset: MAX_RESULTS,
            ..request(&s)
        },
        Request {
            filter: Box::new(Filter {
                literal: "../outside".into(),
                ..Filter::default()
            }),
            ..request(&s)
        },
        Request {
            filter: Box::new(Filter {
                since: "yesterday".into(),
                ..Filter::default()
            }),
            ..request(&s)
        },
    ] {
        assert_eq!(
            read(&reader, &dir, Some(&id), Query::History(Box::new(q))),
            Err(Failure::Invalid)
        );
    }
}

#[test]
fn replacing_an_object_does_not_retarget_a_frozen_page() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    git(&dir, &["commit", "--allow-empty", "-m", "Original"]);
    git(&dir, &["commit", "--allow-empty", "-m", "Tip"]);
    let (id, s) = snapshot(&reader, &dir);
    let replacement = git(&dir, &["commit-tree", "HEAD^{tree}", "-m", "Another root"]);
    git(&dir, &["replace", "HEAD", &replacement]);
    let after = page(&reader, &dir, &id, request(&s));
    assert_eq!(after.commits, s.commits);
    assert_eq!(after.walk.graph, s.walk.graph);
}

#[test]
fn unique_id_search_does_not_publish_unreachable_commits_or_peel_other_objects() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    git(&dir, &["commit", "--allow-empty", "-m", "Visible"]);
    git(&dir, &["tag", "-a", "test-tag", "-m", "Annotated"]);
    let (id, s) = snapshot(&reader, &dir);
    let hidden = git(&dir, &["commit-tree", "HEAD^{tree}", "-m", "Hidden"]);
    let tag = git(&dir, &["rev-parse", "test-tag"]);
    let tree = git(&dir, &["rev-parse", "HEAD^{tree}"]);
    git(&dir, &["commit", "--allow-empty", "-m", "After approval"]);
    let later = git(&dir, &["rev-parse", "HEAD"]);
    for object in [hidden, tag, tree, later] {
        let mut q = request(&s);
        q.filter.object = object;
        assert_eq!(page(&reader, &dir, &id, q).commits, []);
    }
    let mut q = request(&s);
    q.filter.object = s.head.clone().unwrap();
    q.filter.message = "not present".into();
    assert_eq!(page(&reader, &dir, &id, q.clone()).commits, []);
    q.filter.message.clear();
    assert_eq!(page(&reader, &dir, &id, q.clone()).commits, s.commits);
    q.offset = 1;
    assert_eq!(page(&reader, &dir, &id, q).commits, []);
}
