use std::fs;
use std::path::Path;
use std::time::Duration;

use witty_core::AgentEvent;
use witty_core::AgentOutput;

use crate::scripted::*;
use crate::support::*;

pub(crate) fn titled(ev: &AgentEvent, want: &str) -> bool {
    matches!(ev, AgentEvent::Title { title, .. } if title == want)
}

pub(crate) fn read_of(p: &Path) -> AgentOutput {
    AgentOutput::Read {
        path: p.to_string_lossy().into_owned(),
        max_bytes: 1024 * 1024,
    }
}

pub(crate) fn find_in(root: &Path, file_name: &str) -> AgentOutput {
    AgentOutput::Find {
        root: root.to_string_lossy().into_owned(),
        file_name: file_name.to_owned(),
    }
}

pub(crate) fn watch_of(p: &Path) -> AgentOutput {
    AgentOutput::Watch {
        path: p.to_string_lossy().into_owned(),
    }
}

#[test]
fn a_read_outside_the_roots_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    let inside = root.join("in.txt");
    let outside = dir.path().join("out.txt");
    fs::write(&inside, "a").unwrap();
    fs::write(&outside, "secret").unwrap();
    let escaping = root.join("../out.txt");
    let sibling = dir.path().join("root-evil");
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("x"), "x").unwrap();
    let scripted = Scripted::new("s1").rooted(&[&root]).asking(vec![
        read_of(&outside),
        read_of(&escaping),
        read_of(&sibling.join("x")),
        read_of(Path::new("relative.txt")),
        read_of(&inside),
    ]);
    let h = scripted_host(vec![scripted]);
    h.claude_in(1);
    let last = format!("read {}", inside.to_string_lossy());
    let seen = h.collect_until("the last answer", |e| titled(e, &last));
    let titles: Vec<&str> = seen
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Title { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    let path = |p: &Path| p.to_string_lossy().into_owned();
    assert_eq!(
        titles,
        [
            format!("missing {}", path(&outside)),
            format!("missing {}", path(&escaping)),
            format!("missing {}", path(&sibling.join("x"))),
            "missing relative.txt".to_owned(),
            format!("read {}", path(&inside)),
        ]
    );
}

#[test]
fn a_relative_root_is_dropped_and_the_others_still_apply() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f.txt");
    fs::write(&file, "a").unwrap();
    let scripted = Scripted::new("s1")
        .rooted(&[Path::new("relative"), dir.path()])
        .asking(vec![read_of(Path::new("relative/x.txt")), read_of(&file)]);
    let h = scripted_host(vec![scripted]);
    h.claude_in(1);
    let last = format!("read {}", file.to_string_lossy());
    let seen = h.collect_until("the last answer", |e| titled(e, &last));
    let titles: Vec<&str> = seen
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Title { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(titles, ["missing relative/x.txt", last.as_str()]);
}

#[test]
fn an_adapter_with_no_roots_reads_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f.txt");
    fs::write(&file, "a").unwrap();
    let scripted = Scripted::new("s1").asking(vec![read_of(&file)]);
    let h = scripted_host(vec![scripted]);
    h.claude_in(1);
    h.expect("missing", |e| {
        titled(e, &format!("missing {}", file.to_string_lossy()))
    });
}

#[test]
fn a_panic_in_file_roots_leaves_the_adapter_with_none() {
    // Only the Call enum names panics; a root-less adapter is the same state the guard falls
    // back to, so this asserts the observable outcome of a failed lookup elsewhere.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f.txt");
    fs::write(&file, "a").unwrap();
    let scripted = Scripted::new("s1")
        .rooted(&[dir.path()])
        .panics_on(Call::FileRoots, 1)
        .asking(vec![read_of(&file)]);
    let h = scripted_host(vec![scripted]);
    h.claude_in(1);
    h.expect("missing", |e| {
        titled(e, &format!("missing {}", file.to_string_lossy()))
    });
}

#[test]
fn a_watch_outside_the_roots_never_delivers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    let inside = root.join("in.log");
    let outside = dir.path().join("out.log");
    fs::write(&inside, "a").unwrap();
    fs::write(&outside, "secret").unwrap();
    let scripted = Scripted::new("s1")
        .rooted(&[&root])
        .asking(vec![watch_of(&outside), watch_of(&inside)]);
    let h = scripted_host(vec![scripted]);
    h.claude_in(1);
    h.expect("the inside watch", |e| {
        titled(e, &format!("appended {}", inside.to_string_lossy()))
    });
    append(&outside, "more");
    let seen = h.collect_for(Duration::from_millis(300));
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, AgentEvent::Title { title, .. }
            if title.contains("out.log"))),
        "{seen:?}"
    );
}

/// `<root>/link/../x` names `<root>/x` lexically but the kernel opens the folder above `link`'s
/// target: the host must open what it checked.
#[test]
fn a_dotdot_after_a_symlink_does_not_escape_the_roots() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let elsewhere = dir.path().join("elsewhere");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("link")).unwrap();
    // The kernel resolves `root/link/..` to `dir`, so this is the file it would read.
    fs::write(dir.path().join("x"), "secret").unwrap();
    let tricky = root.join("link/../x");
    let inside = root.join("in.txt");
    fs::write(&inside, "a").unwrap();
    let scripted = Scripted::new("s1").rooted(&[&root]).asking(vec![
        read_of(&tricky),
        watch_of(&tricky),
        read_of(&inside),
    ]);
    let h = scripted_host(vec![scripted]);
    h.claude_in(1);
    let last = format!("read {}", inside.to_string_lossy());
    let seen = h.collect_until("the last answer", |e| titled(e, &last));
    let tricky = tricky.to_string_lossy().into_owned();
    assert!(
        seen.iter().any(|e| titled(e, &format!("missing {tricky}"))),
        "{seen:?}"
    );
    let more = h.collect_for(Duration::from_millis(200));
    assert!(
        !seen.iter().chain(&more).any(|e| matches!(e,
            AgentEvent::Title { title, .. } if title.starts_with("read ") && title.contains("link")
                || title.starts_with("appended"))),
        "{seen:?} {more:?}"
    );
}

/// A Find answers only inside the roots: an outside folder, a `..` out of the root and a sibling
/// sharing the root's prefix find nothing though each holds the file, as do a relative root and
/// a file name that is not one component.
#[test]
fn a_find_outside_the_roots_finds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let out = dir.path().join("out");
    let sibling = dir.path().join("root-evil");
    for folder in [&root, &out, &sibling] {
        fs::create_dir_all(folder.join("p")).unwrap();
        fs::write(folder.join("p/f.jsonl"), "x").unwrap();
    }
    fs::create_dir(root.join("q")).unwrap();
    fs::write(root.join("q/other.jsonl"), "x").unwrap();
    let scripted = Scripted::new("s1").rooted(&[&root]).asking(vec![
        find_in(&out, "f.jsonl"),
        find_in(&root.join("../out"), "f.jsonl"),
        find_in(&sibling, "f.jsonl"),
        find_in(Path::new("relative"), "f.jsonl"),
        find_in(&root, "a/b"),
        find_in(&root, ".."),
        find_in(&root, "f.jsonl"),
    ]);
    let h = scripted_host(vec![scripted]);
    h.claude_in(1);
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let last = format!(
        "found {} f.jsonl {}",
        path(&root),
        path(&root.join("p/f.jsonl"))
    );
    let seen = h.collect_until("the last answer", |e| titled(e, &last));
    let titles: Vec<&str> = seen
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Title { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        titles,
        [
            format!("found {} f.jsonl ", path(&out)),
            format!("found {} f.jsonl ", path(&root.join("../out"))),
            format!("found {} f.jsonl ", path(&sibling)),
            "found relative f.jsonl ".to_owned(),
            format!("found {} a/b ", path(&root)),
            format!("found {} .. ", path(&root)),
            last,
        ]
    );
}

#[test]
fn a_nested_find_outside_the_roots_finds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("root");
    let outside = base.join("root-evil");
    for folder in [&root, &outside] {
        fs::create_dir_all(folder.join("day")).unwrap();
        fs::write(folder.join("day/rollout-X"), "x").unwrap();
    }
    let escape = root.join("../root-evil");
    let normalised = root.join("missing/..");
    let find = |folder: &Path| AgentOutput::FindNested {
        root: folder.to_str().unwrap().to_owned(),
        depth: 1,
        suffix: "-X".into(),
    };
    let scripted = Scripted::new("s1").rooted(&[&root]).asking(vec![
        find(&outside),
        find(&escape),
        find(Path::new("relative")),
        find(&normalised),
    ]);
    let h = scripted_host(vec![scripted]);
    h.claude_in(1);
    let last = format!(
        "nested {} 1 -X {}/day/rollout-X",
        normalised.display(),
        root.display()
    );
    let seen = h.collect_until("the last answer", |e| titled(e, &last));
    let titles: Vec<&str> = seen
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Title { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        titles,
        [
            format!("nested {} 1 -X ", outside.display()),
            format!("nested {} 1 -X ", escape.display()),
            "nested relative 1 -X ".to_owned(),
            last,
        ]
    );
}
