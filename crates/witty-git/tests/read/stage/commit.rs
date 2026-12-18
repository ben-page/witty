use super::*;
use std::os::unix::fs::PermissionsExt as _;
use witty_core::git::{stage::Details, write::Details as Answer};

fn executable(path: &Path, script: &str) {
    fs::write(path, script).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn staged() -> Checkout {
    let c = Checkout::new();
    c.file("x", "first\n");
    c.call(&["add", "--", "x"]);
    c
}

fn info(c: &Checkout, template: Option<String>) -> Details {
    let (id, b) = c.base();
    let req = request(Request::Compose { template });
    let Prepared::Details(Answer::Stage(details)) = prepare(&c.reader, &id, &b, &req).unwrap()
    else {
        panic!()
    };
    *details
}

#[test]
fn amend_shows_full_replacement_and_retains_unstaged_bytes() {
    let c = staged();
    c.call(&["commit", "-m", "previous"]);
    c.call(&["switch", "-c", "feature"]);
    let before = c.call(&["rev-parse", "HEAD"]);
    c.file("x", "next\n");
    c.call(&["add", "--", "x"]);
    c.file("x", "unstaged\n");
    let (id, b) = c.base();
    let mut d = draft();
    d.amend = true;
    d.sign_off = true;
    let amend = request(Request::Commit(Box::new(d)));
    let plan = c.plan(&id, &b, &amend);
    assert!(plan.destructive && plan.description.contains(&before));
    assert!(plan.description.contains("+next") && !plan.description.contains("-first"));
    let outcome = apply(&c.reader, &id, &b, &amend, &plan).unwrap();
    assert_eq!(outcome.commit.unwrap(), c.call(&["rev-parse", "HEAD"]));
    assert_eq!(c.call(&["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(c.bytes("HEAD:x"), b"next\n");
    assert_eq!(fs::read(c.dir.join("x")).unwrap(), b"unstaged\n");
    let message = c.call(&["log", "-1", "--format=%an <%ae>%n%B"]);
    assert!(message.starts_with("Fixture <fixture@example.invalid>"));
    assert!(message.contains("Signed-off-by: Fixture <fixture@example.invalid>"));
}

#[test]
fn rejecting_hook_is_reported_and_does_not_commit_a_draft() {
    let c = staged();
    executable(
        &c.dir.join(".git/hooks/pre-commit"),
        "#!/bin/sh\nprintf 'changed by hook\\n' > x\nprintf 'fixture rejection\\n' >&2\nexit 1\n",
    );
    let (id, b) = c.base();
    let failure = c
        .execute(&id, &b, &request(Request::Commit(Box::new(draft()))))
        .unwrap_err();
    assert!(failure.message.contains("fixture rejection"), "{failure:?}");
    assert!(!failure.message.contains("Synthetic subject"));
    assert_eq!(fs::read(c.dir.join("x")).unwrap(), b"changed by hook\n");
    assert!(c.base().1.board.head.is_none());
    assert_eq!(c.bytes(":x"), b"first\n");
}

#[test]
fn added_index_path_after_review_cannot_sneak_into_a_commit() {
    let c = staged();
    let (id, b) = c.base();
    let req = request(Request::Commit(Box::new(draft())));
    let plan = c.plan(&id, &b, &req);
    c.file("extra", "after review\n");
    c.call(&["add", "--", "extra"]);
    assert!(apply(&c.reader, &id, &b, &req, &plan).is_err());
    assert!(prepare(&c.reader, &id, &b, &req).is_err());
    assert!(c.base().1.board.head.is_none());
}

#[test]
fn composer_loads_only_the_configured_template_and_uses_a_fixture_signer() {
    let c = staged();
    let signer = c.home.path().join("fixture-signer");
    executable(
        &signer,
        "#!/bin/sh\ncat >/dev/null\nprintf 'TEST SIGNATURE\\n'\nprintf '[GNUPG:] SIG_CREATED T 1 10 00 1699000000 0\\n' >&2\n",
    );
    let template = c.home.path().join("template");
    fs::write(&template, "Summary\n\nWhy\n").unwrap();
    fs::write(c.home.path().join(".gitconfig"),format!(
        "[user]\nname = Fixture\nemail = sign@example.invalid\n[commit]\ngpgsign = true\ntemplate = {}\n[gpg]\nprogram = {}\n",template.display(),signer.display()
    )).unwrap();
    let defaults = info(&c, None);
    assert_eq!(defaults.author, "Fixture <sign@example.invalid>");
    assert!(defaults.sign && defaults.loaded.is_none());
    let explicit = info(&c, defaults.template);
    assert_eq!(explicit.loaded.as_deref(), Some("Summary\n\nWhy\n"));
    let (id, b) = c.base();
    assert!(
        prepare(
            &c.reader,
            &id,
            &b,
            &request(Request::Compose {
                template: Some("/not/configured".into())
            })
        )
        .is_err()
    );
    let mut d = draft();
    d.sign = true;
    d.identity = None;
    c.execute(&id, &b, &request(Request::Commit(Box::new(d))))
        .unwrap();
    assert!(
        c.call(&["cat-file", "commit", "HEAD"])
            .contains("gpgsig TEST SIGNATURE")
    );
    let recent = info(&c, None);
    assert_eq!(recent.recent[0].trim_end(), "Synthetic subject\n\nBody");
}

#[test]
fn protected_branch_allows_committing_but_refuses_amend() {
    let c = staged();
    let (id, b) = c.base();
    c.execute(&id, &b, &request(Request::Commit(Box::new(draft()))))
        .unwrap();
    assert!(info(&c, None).protected);
    let (id, b) = c.base();
    let mut d = draft();
    d.amend = true;
    let err = prepare(&c.reader, &id, &b, &request(Request::Commit(Box::new(d)))).unwrap_err();
    assert!(err.message.to_lowercase().contains("protect"));
}
