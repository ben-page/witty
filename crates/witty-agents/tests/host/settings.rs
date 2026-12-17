use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use witty_agents::{AgentCmd, CLAUDE_CODE_ID};
use witty_core::{AdapterId, AgentIntegration, ConsentChoiceCore};
use witty_core::{AgentEvent, ConsentState};

use crate::support::*;

#[test]
fn settings_write_backs_up_and_is_idempotent() {
    let fx = fixture();
    let store = MemStore::default();
    let original = b"{\n  \"theme\": \"dark\"\n}\n";
    fs::write(fx.settings(), original).unwrap();
    let mut h = fx.start(&store, None, procs("claude"));
    let add = AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Add,
    };
    h.ask_consent(1);
    h.send(add.clone());
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");

    let written = fs::read(fx.settings()).unwrap();
    assert!(fx.adapter().integration_present(Some(&written)));
    assert!(String::from_utf8_lossy(&written).contains("\"theme\": \"dark\""));
    let saved = backups(&fx.config, "settings.json");
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert_eq!(fs::read(&saved[0]).unwrap(), original);
    assert_eq!(
        store.items(),
        vec![(AdapterId::new(CLAUDE_CODE_ID).unwrap(), ConsentState::Added)]
    );

    // A second Add (no question pending) changes nothing and backs up nothing.
    h.send(add);
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
    assert_eq!(fs::read(fx.settings()).unwrap(), written);
    assert_eq!(backups(&fx.config, "settings.json"), saved);
    assert!(
        !fs::read_dir(&fx.config).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".witty-tmp")),
        "no temp file left"
    );
}

#[test]
fn settings_write_creates_a_missing_file() {
    let fx = fixture();
    let store = MemStore::default();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Add,
    });
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
    let written = fs::read(fx.settings()).unwrap();
    assert!(fx.adapter().integration_present(Some(&written)));
    assert_eq!(backups(&fx.config, "settings.json"), Vec::<PathBuf>::new());
    let mode = fs::metadata(fx.settings()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn settings_write_keeps_symlink_and_mode() {
    let fx = fixture();
    let dotfiles = fx.dir.path().join("dotfiles");
    fs::create_dir(&dotfiles).unwrap();
    let target = dotfiles.join("claude-settings.json");
    let original = b"{\"model\":\"opus\"}";
    fs::write(&target, original).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    std::os::unix::fs::symlink(&target, fx.settings()).unwrap();

    let mut h = fx.start(&MemStore::default(), None, procs("claude"));
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Add,
    });
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");

    let link = fs::symlink_metadata(fx.settings()).unwrap();
    assert!(link.file_type().is_symlink(), "the symlink stays a symlink");
    assert_eq!(fs::read_link(fx.settings()).unwrap(), target);
    let written = fs::read(&target).unwrap();
    assert!(fx.adapter().integration_present(Some(&written)));
    let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640, "the target keeps its mode");
    let saved = backups(&dotfiles, "claude-settings.json");
    assert_eq!(saved.len(), 1, "the backup sits beside the target");
    assert_eq!(fs::read(&saved[0]).unwrap(), original);
}

#[test]
fn settings_write_refuses_invalid_json() {
    let fx = fixture();
    let store = MemStore::default();
    let original = b"{ \"hooks\": not json";
    fs::write(fx.settings(), original).unwrap();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Add,
    });
    let seen = h.barrier();
    assert!(
        matches!(seen.as_slice(), [AgentEvent::Notice(_)]),
        "{seen:?}"
    );
    assert_eq!(fs::read(fx.settings()).unwrap(), original);
    assert_eq!(backups(&fx.config, "settings.json"), Vec::<PathBuf>::new());
    assert_eq!(store.items(), Vec::new());
}

#[test]
fn settings_write_failure_leaves_original() {
    if witty_platform::own_euid() == 0 {
        // Root ignores folder permissions; nothing to test.
        return;
    }
    let fx = fixture();
    let store = MemStore::default();
    let original = b"{\"theme\":\"light\"}\n";
    fs::write(fx.settings(), original).unwrap();
    fs::set_permissions(&fx.config, fs::Permissions::from_mode(0o555)).unwrap();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Add,
    });
    let seen = h.barrier();
    fs::set_permissions(&fx.config, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        matches!(seen.as_slice(), [AgentEvent::Notice(_)]),
        "{seen:?}"
    );
    assert_eq!(fs::read(fx.settings()).unwrap(), original);
    let names: Vec<String> = fs::read_dir(&fx.config)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let mut names = names;
    names.sort();
    assert_eq!(names, ["projects", "sessions", "settings.json"]);
    assert_eq!(store.items(), Vec::new());
}

/// The backup this write made holds the original bytes; it is never pruned, even when other
/// backups carry larger numbers (a clock stepped back).
#[test]
fn the_new_backup_survives_pruning_behind_far_future_backups() {
    let fx = fixture();
    let original = b"{\"theme\":\"dark\"}";
    fs::write(fx.settings(), original).unwrap();
    for n in [90_000_000_001_u64, 90_000_000_002, 90_000_000_003] {
        fs::write(
            fx.config.join(format!("settings.json.witty-backup-{n}")),
            b"future",
        )
        .unwrap();
    }
    let mut h = fx.start(&MemStore::default(), None, procs("claude"));
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Add,
    });
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
    let saved = backups(&fx.config, "settings.json");
    assert_eq!(saved.len(), 3, "{saved:?}");
    assert!(
        saved.iter().any(|p| fs::read(p).unwrap() == original),
        "the original's backup is kept: {saved:?}"
    );
}

/// A settings file without its owner's write bit is the user's own "do not touch": Add refuses
/// it before any backup, says so, and the next detection asks again.
#[test]
fn a_read_only_settings_file_is_not_changed() {
    let fx = fixture();
    let store = MemStore::default();
    fs::write(fx.settings(), "{}\n").unwrap();
    fs::set_permissions(fx.settings(), fs::Permissions::from_mode(0o444)).unwrap();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    let seen = h.barrier();
    assert!(
        matches!(seen.as_slice(), [AgentEvent::Notice(n)] if n.contains("read-only")),
        "{seen:?}"
    );
    assert_eq!(fs::read(fx.settings()).unwrap(), b"{}\n");
    let mode = fs::metadata(fx.settings()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o444);
    assert_eq!(backups(&fx.config, "settings.json"), Vec::<PathBuf>::new());
    assert_eq!(store.items(), Vec::new());

    h.claude_in(2);
    h.expect("ConsentNeeded again", is_consent_needed);
}

/// A settings file that another user owns (here a symlink to `/etc/passwd`) is refused by its
/// owner before Witty reads it as settings.
#[test]
fn a_settings_file_of_another_user_is_not_changed() {
    if witty_platform::own_euid() == 0 {
        // Root owns `/etc/passwd`; nothing to test.
        return;
    }
    let fx = fixture();
    let store = MemStore::default();
    std::os::unix::fs::symlink("/etc/passwd", fx.settings()).unwrap();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    let seen = h.barrier();
    assert!(
        matches!(seen.as_slice(), [AgentEvent::Notice(n)]
            if n.contains("belongs to another user") && !n.contains("cannot parse")),
        "{seen:?}"
    );
    assert_eq!(store.items(), Vec::new());
}
