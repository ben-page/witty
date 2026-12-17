//! Reopening a session whose folder is gone, on real shells: the spawn itself finds the folder missing.

#![allow(clippy::expect_used)]

mod common;

use common::{TestServer, attach, flush};
use witty_core::{SessionId, SessionRecord, SessionStore, UnixSeconds};
use witty_persist::JsonSessionStore;
use witty_protocol::ClientMsg;

#[test]
fn a_reopen_into_a_removed_folder_keeps_the_entry() {
    let removed = tempfile::tempdir().expect("a folder");
    let folder = removed.path().to_string_lossy().into_owned();
    removed.close().expect("remove the folder");
    let state = tempfile::tempdir().expect("state dir");
    JsonSessionStore::new(state.path())
        .save(&[SessionRecord {
            id: SessionId::from(1),
            cwd: Some(folder.clone()),
            title: "deploy".into(),
            closed_at_unix: UnixSeconds(1),
            last_command: Some("make deploy".into()),
            agent: None,
            profile: None,
        }])
        .expect("save the closed session");
    let server = TestServer::start_with_state(state.path());
    let (mut c, _) = attach(&server);
    c.wait_until("the closed session", |c| {
        c.closed.as_ref().is_some_and(|v| v.len() == 1)
    });
    let entry = c.closed.clone().expect("the list");

    c.send(&ClientMsg::ReopenClosed {
        session: entry[0].id,
        rerun: true,
        launch: None,
    });
    flush(&mut c);

    let expected = format!("{folder} is not a folder");
    assert!(
        c.notices.iter().any(|n| n.contains(&expected)),
        "{:?}",
        c.notices
    );
    assert_eq!(c.closed, Some(entry), "the entry is gone or changed");
    assert_eq!(c.workspace.as_ref().map(|w| w.tabs.len()), Some(1));
}
