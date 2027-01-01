use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use witty_core::messaging::{
    AgentMessage, AgentProcess, Delivery, Pair, PairStop, Party, PartyId, SavedMailbox, Sender,
    Undelivered,
};
use witty_core::{AdapterId, AgentSessionId, MailboxStore, StoreError, TerminalId, UnixMillis};

const FILE: &str = "agent-messages.json";

/// Two agents, a message each way and a stopped pair: every field set in one record or the other.
fn sample() -> SavedMailbox {
    SavedMailbox {
        parties: vec![
            Party {
                id: PartyId::from(1),
                adapter: AdapterId::new("claude-code").unwrap(),
                agent_name: "Claude Code".to_owned(),
                name: "build the parser".to_owned(),
                tab_name: Some("parser".to_owned()),
                session: Some(AgentSessionId::new("0f3c-ab12").unwrap()),
                session_remembered: true,
                process: Some(AgentProcess {
                    pid: 41,
                    start_ticks: 9000,
                }),
                terminal: Some(TerminalId::from(3)),
                enabled: true,
            },
            Party {
                id: PartyId::from(2),
                adapter: AdapterId::new("codex").unwrap(),
                agent_name: "Codex".to_owned(),
                name: "review".to_owned(),
                tab_name: None,
                session: None,
                session_remembered: false,
                process: None,
                terminal: None,
                enabled: false,
            },
        ],
        messages: vec![
            AgentMessage {
                id: 1.into(),
                from: Sender::Agent(PartyId::from(1)),
                to: PartyId::from(2),
                text: "is the grammar done?".to_owned(),
                at: UnixMillis(1_798_000_000_000),
                reply_to: None,
                state: Delivery::Failed(Undelivered::Wake("no queue".to_owned())),
            },
            AgentMessage {
                id: 2.into(),
                from: Sender::Witty,
                to: PartyId::from(1),
                text: "not delivered".to_owned(),
                at: UnixMillis(1_798_000_000_001),
                reply_to: Some(1.into()),
                state: Delivery::Waiting,
            },
        ],
        pairs: vec![Pair {
            a: PartyId::from(1),
            b: PartyId::from(2),
            count: 6,
            stopped: Some(PairStop::Asked(PartyId::from(1))),
        }],
        last_party: 4,
        last_message: 9,
        handed_over_by: Some(AgentProcess {
            pid: 77,
            start_ticks: 8000,
        }),
    }
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Every file in `dir`, by name.
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn the_json_mailbox_store_meets_the_store_contract() {
    use witty_core::conformance::{Retention, mailbox_store_conformance};
    let mut dirs = Vec::new();
    mailbox_store_conformance(
        || {
            let dir = tempfile::tempdir().unwrap();
            let store = JsonMailboxStore::new(dir.path());
            dirs.push(dir);
            store
        },
        Retention::Keeps,
    );
}

#[test]
fn messages_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonMailboxStore::new(dir.path());
    assert_eq!(store.load().unwrap(), SavedMailbox::default(), "missing");

    store.save(&sample()).unwrap();

    assert_eq!(JsonMailboxStore::new(dir.path()).load().unwrap(), sample());
    let v: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path().join(FILE)).unwrap()).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"version": 3, "generation": 1,
            "parties": [
                {"id": 1, "adapter": "claude-code", "agent_name": "Claude Code",
                 "name": "build the parser", "tab_name": "parser", "session": "0f3c-ab12",
                 "session_remembered": true,
                 "process": {"pid": 41, "start_ticks": 9000}, "terminal": 3, "enabled": true},
                {"id": 2, "adapter": "codex", "agent_name": "Codex", "name": "review",
                 "tab_name": null, "session": null, "session_remembered": false, "process": null, "terminal": null,
                 "enabled": false},
            ],
            "messages": [
                {"id": 1, "from": {"agent": 1}, "to": 2, "text": "is the grammar done?",
                 "at": 1_798_000_000_000_u64, "reply_to": null,
                 "state": {"failed": {"wake": "no queue"}}},
                {"id": 2, "from": "witty", "to": 1, "text": "not delivered",
                 "at": 1_798_000_000_001_u64, "reply_to": 1, "state": "waiting"},
            ],
            "pairs": [{"a": 1, "b": 2, "count": 6, "stopped": {"asked": 1}}],
            "last_party": 4,
            "last_message": 9,
            "handed_over_by": {"pid": 77, "start_ticks": 8000},
        })
    );
}

/// As the older server of an upgrade leaves it. It did not say who only remembers a session.
#[test]
fn a_file_of_an_older_version_loads() {
    for version in [1, 2] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE);
        let store = JsonMailboxStore::new(dir.path());
        store.save(&sample()).unwrap();
        let mut older: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(older["version"], 3);
        older["version"] = version.into();
        for party in older["parties"].as_array_mut().unwrap() {
            let field = party.as_object_mut().unwrap().remove("session_remembered");
            assert!(field.is_some());
        }
        fs::write(&file, older.to_string()).unwrap();
        let mut expected = sample();
        expected.parties[0].session_remembered = false;
        let loaded = JsonMailboxStore::new(dir.path()).load().unwrap();
        assert_eq!(loaded, expected, "version {version}");
    }
}

/// Only an upgrade's last save says who made it: any other, and one of a build that knew nothing of it, does not.
#[test]
fn an_ordinary_save_removes_who_handed_over() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonMailboxStore::new(dir.path());
    store.save(&sample()).unwrap();
    assert!(store.load().unwrap().handed_over_by.is_some());
    let ordinary = SavedMailbox {
        handed_over_by: None,
        ..sample()
    };
    store.save(&ordinary).unwrap();
    let text = fs::read_to_string(dir.path().join(FILE)).unwrap();
    assert!(!text.contains("handed_over_by"), "{text}");
    assert_eq!(store.load().unwrap(), ordinary);
}

#[test]
fn the_file_is_readable_only_by_the_user() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("state");
    let store = JsonMailboxStore::new(&folder);
    let file = folder.join(FILE);

    store.save(&sample()).unwrap();
    assert_eq!(mode(&file), 0o600, "new file");

    // A save replaces the file, and does not take over looser bits.
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    store.save(&sample()).unwrap();
    assert_eq!(mode(&file), 0o600, "replaced file");

    // Moved aside, a damaged file of Witty's keeps its mode.
    fs::write(&file, "{ not json").unwrap();
    assert!(matches!(store.load(), Err(StoreError::Corrupt(_))));

    // Beside a newer version's file.
    fs::write(&file, r#"{"version": 4}"#).unwrap();
    store.load().unwrap();
    store.save(&sample()).unwrap();

    let names = files(&folder);
    assert_eq!(names.len(), 3, "{names:?}");
    for name in names.iter().filter(|n| *n != FILE) {
        assert_eq!(mode(&folder.join(name)), 0o600, "{name}");
    }
}

#[test]
fn a_corrupt_file_is_moved_aside() {
    for content in [
        "{ not json",
        r#"{"version": 0}"#,
        r#"{"version": 3, "parties": []}"#,
        r#"{"version": 3, "parties": [], "messages": [], "pairs": [{"a": 1, "b": 2,
            "count": -1, "stopped": null}], "last_party": 2, "last_message": 0}"#,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let store = JsonMailboxStore::new(dir.path());
        fs::write(dir.path().join(FILE), content).unwrap();

        assert!(
            matches!(store.load(), Err(StoreError::Corrupt(_))),
            "{content}"
        );

        let names = files(dir.path());
        assert_eq!(names.len(), 1, "{content}: {names:?}");
        assert!(
            names[0].starts_with("agent-messages.json.corrupt-"),
            "{names:?}"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join(&names[0])).unwrap(),
            content
        );
        assert_eq!(store.load().unwrap(), SavedMailbox::default(), "{content}");
    }
}

/// The one file beside [`FILE`] whose name goes on with `.<kind>-`.
fn aside(dir: &Path, kind: &str) -> std::path::PathBuf {
    let prefix = format!("{FILE}.{kind}-");
    let names = files(dir);
    let kept: Vec<_> = names.iter().filter(|n| n.starts_with(&prefix)).collect();
    assert_eq!(kept.len(), 1, "{names:?}");
    dir.join(kept[0])
}

/// Sets the mode of `path`; 0 makes a file unreadable, which root would not notice.
fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// The fault can be over by the first save, or not. A second fault later takes nothing from the first file kept.
#[test]
fn an_unreadable_file_is_kept_by_the_next_save() {
    for readable_again in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE);
        JsonMailboxStore::new(dir.path()).save(&sample()).unwrap();
        let old = fs::read_to_string(&file).unwrap();
        let fail_to_read = || {
            chmod(&file, 0);
            let store = JsonMailboxStore::new(dir.path());
            let loaded = store.load();
            assert!(
                matches!(loaded, Err(StoreError::Io { action: "read", .. })),
                "{loaded:?}"
            );
            if readable_again {
                chmod(&file, 0o600);
            }
            store
        };

        let (saved, log) =
            crate::test_logs::capture(|| fail_to_read().save(&SavedMailbox::default()));
        saved.unwrap();

        let kept = aside(dir.path(), "unread");
        assert!(log.contains(&kept.display().to_string()), "{log}");
        assert!(!log.contains("grammar"), "{log}");
        assert_eq!(mode(&kept), if readable_again { 0o600 } else { 0 });
        chmod(&kept, 0o600);
        assert_eq!(fs::read_to_string(&kept).unwrap(), old);
        assert_eq!(mode(&file), 0o600);

        fail_to_read().save(&SavedMailbox::default()).unwrap();
        assert_eq!(files(dir.path()).len(), 3, "{:?}", files(dir.path()));
        assert_eq!(fs::read_to_string(&kept).unwrap(), old);
    }
}

/// The folder allows no new name, so the file can't be moved: it stays until it can be, and nothing is saved meanwhile.
#[test]
fn a_file_that_cannot_be_moved_aside_is_not_written_over() {
    for damaged in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE);
        let old = r#"{"version": 3, "parties": []}"#;
        fs::write(&file, old).unwrap();
        if !damaged {
            chmod(&file, 0);
        }
        let store = JsonMailboxStore::new(dir.path());

        chmod(dir.path(), 0o500);
        let (loaded, saved) = (store.load(), store.save(&sample()));
        chmod(dir.path(), 0o700);

        assert!(loaded.is_err());
        assert!(
            matches!(
                &saved,
                Err(StoreError::Io {
                    action: "set aside",
                    ..
                })
            ),
            "{saved:?}"
        );
        assert_eq!(files(dir.path()), [FILE]);

        store.save(&sample()).unwrap();
        let kept = aside(dir.path(), "unread");
        chmod(&kept, 0o600);
        assert_eq!(fs::read_to_string(kept).unwrap(), old, "{damaged}");
        assert_eq!(JsonMailboxStore::new(dir.path()).load().unwrap(), sample());
    }
}

/// A server that waited in vain for its file to be read knows nothing of what is in it.
#[test]
fn a_file_that_was_read_too_late_is_kept_by_the_next_save() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonMailboxStore::new(dir.path());
    store.save(&sample()).unwrap();
    let old = fs::read_to_string(dir.path().join(FILE)).unwrap();
    store.load().unwrap();
    store.keep_unused();
    store.save(&SavedMailbox::default()).unwrap();
    store.save(&SavedMailbox::default()).unwrap();
    let kept = aside(dir.path(), "unread");
    assert_eq!(fs::read_to_string(kept).unwrap(), old);
    assert_eq!(files(dir.path()).len(), 2);
    assert_eq!(store.load().unwrap(), SavedMailbox::default());
}

/// Within one second too, which is all that the names tell apart.
#[test]
fn a_second_damaged_file_does_not_replace_the_first_kept() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonMailboxStore::new(dir.path());
    let contents: Vec<String> = (0..4).map(|n| format!("{{ damaged {n}")).collect();
    for content in &contents {
        fs::write(dir.path().join(FILE), content).unwrap();
        assert!(matches!(store.load(), Err(StoreError::Corrupt(_))));
    }
    let names = files(dir.path());
    let kept: Vec<String> = names
        .iter()
        .map(|n| fs::read_to_string(dir.path().join(n)).unwrap())
        .collect();
    assert_eq!(kept, contents, "{names:?}");
}

/// A whole file with `message` and `pair` in place of a good one's.
fn damaged(message: &str, pair: &str) -> String {
    format!(
        r#"{{"version": 3, "parties": [], "messages": [{message}], "pairs": [{pair}],
            "last_party": 2, "last_message": 1}}"#
    )
}

/// Files with [`SECRET`] where another type, or one of a few words, belongs.
fn files_with_a_misplaced_secret() -> Vec<String> {
    let message = |from: &str, at: &str, state: &str| {
        format!(
            r#"{{"id": 1, "from": {from}, "to": 2, "text": "hi", "at": {at}, "reply_to": null,
                "state": {state}}}"#
        )
    };
    let quoted = format!("\"{SECRET}\"");
    let q = quoted.as_str();
    vec![
        damaged(&message(r#""witty""#, q, r#""read""#), ""),
        damaged(&message(r#""witty""#, "1", q), ""),
        damaged(
            &message(r#""witty""#, "1", &format!(r#"{{"failed": {q}}}"#)),
            "",
        ),
        damaged(&message(q, "1", r#""read""#), ""),
        damaged(
            "",
            &format!(r#"{{"a": 1, "b": 2, "count": {q}, "stopped": null}}"#),
        ),
        damaged(
            "",
            &format!(r#"{{"a": 1, "b": 2, "count": 1, "stopped": {q}}}"#),
        ),
        format!(r#"{{"version": {q}}}"#),
        quoted,
    ]
}

const SECRET: &str = "SECRET-7f3a";

#[test]
fn an_error_about_a_damaged_file_quotes_nothing_of_it() {
    for content in files_with_a_misplaced_secret() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE), &content).unwrap();
        let store = JsonMailboxStore::new(dir.path());

        let (loaded, log) = crate::test_logs::capture(|| store.load());

        let error = loaded.expect_err(&content);
        assert!(
            matches!(error, StoreError::Corrupt(_)),
            "{content}: {error}"
        );
        for shown in [error.to_string(), format!("{error:?}"), log] {
            assert!(!shown.contains(SECRET), "{content}: {shown}");
        }
    }
}

/// The same for a damaged file that is only logged: the one an older build left beside a newer one.
#[test]
fn the_log_of_a_damaged_file_beside_a_newer_one_quotes_nothing_of_it() {
    for content in files_with_a_misplaced_secret() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE), r#"{"version": 4}"#).unwrap();
        fs::write(dir.path().join("agent-messages.v3.json"), &content).unwrap();
        let store = JsonMailboxStore::new(dir.path());

        let (loaded, log) = crate::test_logs::capture(|| store.load());

        assert_eq!(loaded.unwrap(), SavedMailbox::default(), "{content}");
        assert!(
            log.contains("skipped a corrupt store file"),
            "{content}: {log}"
        );
        assert!(!log.contains(SECRET), "{content}: {log}");
    }
}

#[test]
fn a_value_core_rejects_drops_only_what_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonMailboxStore::new(dir.path());
    store.save(&sample()).unwrap();
    let file = dir.path().join(FILE);
    let good = fs::read_to_string(&file).unwrap();
    let damaged = good
        .replace(r#""adapter": "codex""#, r#""adapter": "Secret Adapter""#)
        .replace("0f3c-ab12", "secret\\nsession");
    assert_ne!(damaged, good);
    fs::write(&file, &damaged).unwrap();

    let (loaded, log) = crate::test_logs::capture(|| store.load().unwrap());

    let mut expected = sample();
    expected.parties.pop();
    expected.parties[0].session = None;
    assert_eq!(loaded, expected);
    assert_eq!(fs::read_to_string(&file).unwrap(), damaged, "kept");
    assert_eq!(log.matches("WARN").count(), 2, "{log}");
    // Restoring drops the one message the dropped agent is in, which the log says.
    assert!(log.contains("messages=1"), "{log}");
    for private in [
        "Secret Adapter",
        "secret",
        "review",
        "build the parser",
        "grammar",
    ] {
        assert!(!log.contains(private), "{private}: {log}");
    }
}

#[test]
fn a_newer_file_is_left_alone_and_messages_are_saved_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let newer = r#"{"version": 4, "generation": 5}"#;
    fs::write(&file, newer).unwrap();
    let store = JsonMailboxStore::new(dir.path());

    assert_eq!(store.load().unwrap(), SavedMailbox::default());
    store.save(&sample()).unwrap();

    assert_eq!(fs::read_to_string(&file).unwrap(), newer);
    assert_eq!(JsonMailboxStore::new(dir.path()).load().unwrap(), sample());
}
