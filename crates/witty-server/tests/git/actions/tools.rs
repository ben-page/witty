//! Run local tools through the same server review path as ordinary Git edits.
use super::*;
use witty_protocol::write::{
    local::{self, Document, Text},
    recovery,
};

fn local(r: local::Request) -> Action {
    Action::Prepare(Request::Local(Box::new(r)))
}

#[test]
fn reviewed_root_file_cannot_overwrite_a_new_edit() {
    let mut w = Checkout::new();
    w.action(2, 1, local(local::Request::Read(Document::Ignore)));
    let (_, Event::Details(Details::Local(d))) = w.reply(2) else {
        panic!()
    };
    assert!(matches!(
        *d,
        local::Details::Document(Document::Ignore, None)
    ));
    w.action(
        3,
        1,
        local(local::Request::Save {
            doc: Document::Ignore,
            before: None,
            after: Text::cut("*.tmp\n"),
        }),
    );
    let op = w.review(3);
    let path = w.dir.join(".gitignore");
    fs::write(&path, "concurrent").expect("edit");
    w.action(3, 1, Action::Confirm(op));
    assert!(!w.result(3).success);
    assert_eq!(fs::read_to_string(path).expect("read"), "concurrent");
}

#[test]
fn export_a_published_recovery_candidate_after_confirmation() {
    let mut w = Checkout::new();
    w.action(
        2,
        1,
        Action::Prepare(Request::Recovery(Box::new(recovery::Request::Log))),
    );
    let (_, Event::Details(Details::Recovery(d))) = w.reply(2) else {
        panic!()
    };
    let recovery::Details::Log(entries) = *d else {
        panic!()
    };
    let at = entries.first().expect("reflog").oid.clone();
    let p = w.dir.parent().expect("parent").join("archive.zip");
    let export = || {
        local(local::Request::Archive {
            commit: at.clone(),
            path: WirePath::new(p.to_str().expect("path")).expect("archive"),
        })
    };
    w.action(3, 1, export());
    let op = w.review(3);
    assert!(!p.exists());
    w.action(3, 1, Action::Confirm(op));
    let outcome = w.result(3);
    assert!(outcome.success, "{}", outcome.message);
    assert!(fs::read(&p).expect("archive").starts_with(b"PK"));
}
