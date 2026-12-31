use std::fs;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::Instant;

use witty_agents::{AgentCmd, CLAUDE_CODE_ID};
use witty_core::AgentEvent;
use witty_core::{AdapterId, ConsentChoiceCore};

use crate::scripted::*;
use crate::support::*;

/// The shape of every "changed between read and rename" case: the other writer's change runs
/// inside `apply_integration`; the Add is refused with the one Notice, the other writer's result
/// is left as `after` says, nothing is backed up, and the next detection asks again and writes.
pub(crate) fn assert_refused_then_asked_again(
    dir: &tempfile::TempDir,
    scripted: Scripted,
    visible: &Path,
    after: impl Fn(),
) {
    let id = AdapterId::new("s1").unwrap();
    let mut h = scripted_host(vec![scripted]);
    h.ask_consent(1);
    h.send(add(id.clone()));
    let AgentEvent::Notice(text) = h.expect("a Notice", is_notice) else {
        unreachable!()
    };
    assert!(text.contains("Could not add"), "{text}");
    // The change check refused it, not a panic in the racing action (which also says "Could not add").
    assert!(
        text.contains("changed while Witty prepared the change"),
        "{text}"
    );
    after();
    let seen = h.barrier();
    assert!(seen.iter().all(|e| !is_notice(e)), "one Notice: {seen:?}");
    let names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names
            .iter()
            .all(|n| !n.contains("witty-backup") && !n.contains("tmp")),
        "no backup or temp file: {names:?}"
    );

    h.claude_in(2);
    h.expect("ConsentNeeded again", is_consent_needed);
    h.send(add(id));
    h.barrier();
    assert_eq!(
        fs::read(visible).unwrap(),
        b"scripted",
        "the second Add wrote"
    );
}

#[test]
fn a_file_changed_since_it_was_read_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, b"{\"theme\":\"dark\"}").unwrap();
    let theirs: &[u8] = b"{\"theme\":\"light\",\"other\":true}";
    let p = path.clone();
    let scripted = Scripted::new("s1")
        .offering(&path)
        .racing(move || fs::write(&p, theirs).unwrap());
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(
            fs::read(&path).unwrap(),
            theirs,
            "the other writer's bytes survive"
        );
    });
}

/// An in-place rewrite of the same length that sets the modification time back leaves the file's
/// identity, size and modification time as they were; only the change time (which a user cannot
/// set) tells it apart.
#[test]
fn a_rewrite_that_kept_the_inode_size_and_mtime_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, b"{\"theme\":\"dark\"}").unwrap();
    let theirs: &[u8] = b"{\"theme\":\"mono\"}";
    let p = path.clone();
    let scripted = Scripted::new("s1").offering(&path).racing(move || {
        let meta = fs::metadata(&p).unwrap();
        let (modified, before) = (
            meta.modified().unwrap(),
            witty_platform::file_change_time(&meta),
        );
        let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
        // Rewrite until the change time moves: on a tick-granular clock the first write can land
        // in the tick the stamp was taken in (spins, no sleep).
        let start = Instant::now();
        loop {
            f.write_all_at(theirs, 0).unwrap();
            let now = witty_platform::file_change_time(&f.metadata().unwrap());
            assert!(start.elapsed() < WAIT, "the change time never moved");
            if now != before {
                break;
            }
        }
        f.set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
    });
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(
            fs::read(&path).unwrap(),
            theirs,
            "the other writer's bytes survive"
        );
    });
}

#[test]
fn a_file_created_since_it_was_found_missing_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let p = path.clone();
    let scripted = Scripted::new("s1")
        .offering(&path)
        .racing(move || fs::write(&p, b"{}").unwrap());
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(fs::read(&path).unwrap(), b"{}");
    });
}

#[test]
fn a_file_deleted_since_it_was_read_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, b"{}").unwrap();
    let p = path.clone();
    let scripted = Scripted::new("s1")
        .offering(&path)
        .racing(move || fs::remove_file(&p).unwrap());
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert!(!path.exists(), "nothing was written over the deletion");
    });
}

#[test]
fn a_file_replaced_by_another_since_it_was_read_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, b"{}").unwrap();
    // The same size and bytes, a new file: only its identity differs.
    let (p, side) = (path.clone(), dir.path().join("side"));
    let scripted = Scripted::new("s1").offering(&path).racing(move || {
        fs::write(&side, b"{}").unwrap();
        fs::rename(&side, &p).unwrap();
    });
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(fs::read(&path).unwrap(), b"{}");
    });
}

#[test]
fn a_symlink_swapped_in_since_it_was_read_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let elsewhere = dir.path().join("elsewhere.json");
    fs::write(&path, b"{}").unwrap();
    fs::write(&elsewhere, b"{}").unwrap();
    let (p, e) = (path.clone(), elsewhere.clone());
    let scripted = Scripted::new("s1").offering(&path).racing(move || {
        fs::remove_file(&p).unwrap();
        std::os::unix::fs::symlink(&e, &p).unwrap();
    });
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(
            fs::read(&elsewhere).unwrap(),
            b"{}",
            "the link's target is untouched"
        );
    });
}

#[test]
fn a_symlinked_settings_file_changed_since_it_was_read_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.json");
    let path = dir.path().join("settings.json");
    fs::write(&target, b"{\"a\":1}").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let theirs: &[u8] = b"{\"a\":1,\"b\":2}";
    let t = target.clone();
    let scripted = Scripted::new("s1")
        .offering(&path)
        .racing(move || fs::write(&t, theirs).unwrap());
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(fs::read(&target).unwrap(), theirs);
        assert!(
            fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    });
}

#[test]
fn only_the_newest_backups_are_kept() {
    let fx = fixture();
    fs::write(fx.settings(), b"{\"theme\":\"dark\"}").unwrap();
    for n in 1..=5 {
        fs::write(
            fx.config.join(format!("settings.json.witty-backup-{n}")),
            format!("old {n}"),
        )
        .unwrap();
    }
    // Never deleted: a look-alike name, a folder with a backup's name, another file's backup.
    let lookalike = fx.config.join("settings.json.witty-backup-12x");
    let folder = fx.config.join("settings.json.witty-backup-99999");
    let other = fx.config.join("other.json.witty-backup-1");
    fs::write(&lookalike, b"keep").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(&other, b"keep").unwrap();

    let mut h = fx.start(&MemStore::default(), None, procs("claude"));
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Add,
    });
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");

    let files: Vec<String> = backups(&fx.config, "settings.json")
        .iter()
        .filter(|p| p.is_file())
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files.len(), 3, "{files:?}");
    assert!(
        files.contains(&"settings.json.witty-backup-5".to_owned()),
        "{files:?}"
    );
    assert!(
        files.contains(&"settings.json.witty-backup-4".to_owned()),
        "{files:?}"
    );
    assert!(
        files
            .iter()
            .any(|n| n != "settings.json.witty-backup-5" && n != "settings.json.witty-backup-4"),
        "this write's own backup is the newest: {files:?}"
    );
    assert!(lookalike.is_file() && other.is_file() && folder.is_dir());
}

fn antigravity_host(home: &Path) -> Host {
    use std::sync::Arc;
    let adapter = witty_agents::AntigravityAdapter::new(
        Some(home.to_path_buf()),
        HOOK_COMMAND.map(String::from).to_vec(),
    );
    start_adapters(
        vec![
            Arc::new(adapter),
            Arc::new(witty_agents::GenericAdapter::new()),
        ],
        &MemStore::default(),
        None,
        Box::new(procs("agy")),
        SHORT,
    )
}

#[test]
fn native_groups_keep_user_handlers() {
    use serde_json::{Value, json};
    let fx = fixture();
    let config = fx.dir.path().join("config");
    fs::create_dir(&config).unwrap();
    let path = config.join("hooks.json");
    let target = fx.dir.path().join("linked.json");
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let original = json!({
        "logger":{"PreToolUse":[{"matcher":"run_command","hooks":[{"command":"log"}]}]},
        "disabled":{"enabled":false,"Stop":[{"command":"keep"}]},
        "witty":{"Stop":[{"type":"command","command":"notify"}]}
    });
    fs::write(&target, original.to_string()).unwrap();
    let id = AdapterId::new("antigravity").unwrap();
    let mut h = antigravity_host(fx.dir.path());
    h.claude_in(1);
    let AgentEvent::ConsentNeeded {
        integration,
        file_exists,
        ..
    } = h.expect("consent", is_consent_needed)
    else {
        unreachable!()
    };
    assert_eq!(Path::new(&integration.path), path);
    assert!(file_exists);
    let addition: Value = serde_json::from_str(&integration.addition).unwrap();
    let group = &addition["witty"];
    for command in [
        &group["SessionStart"][0],
        &group["Stop"][0],
        &group["PreToolUse"][0]["hooks"][0],
        &group["PostToolUse"][0]["hooks"][0],
    ] {
        let cmd = command["command"].as_str().unwrap();
        assert!(
            cmd.contains("WITTY_HOOK_SOCKET")
                && cmd.contains("hook antigravity")
                && cmd.contains("witty-server hook")
        );
    }
    h.send(add(id.clone()));
    h.barrier();
    assert!(path.is_symlink());
    let mut merged: Value = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
    assert_eq!(merged["logger"], original["logger"]);
    assert_eq!(merged["disabled"], original["disabled"]);
    assert_eq!(merged["witty"]["Stop"][0], original["witty"]["Stop"][0]);
    assert_eq!(merged["witty"]["Stop"][1], group["Stop"][0]);
    assert_eq!(
        fs::read_to_string(&backups(fx.dir.path(), "linked.json")[0]).unwrap(),
        original.to_string()
    );
    merged["witty"]["Stop"][1]["command"] = json!("sh -c 'exit 0' 'witty-server hook'");
    fs::write(&target, merged.to_string()).unwrap();
    let mut again = antigravity_host(fx.dir.path());
    again.ask_consent(2);
    again.send(add(id));
    again.barrier();
    let repaired: Value = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
    assert_eq!(
        repaired["witty"]["Stop"],
        json!([{"type":"command","command":"notify"},group["Stop"][0]])
    );
}

#[test]
fn unchanged_consent_is_required() {
    let fx = fixture();
    let config = fx.dir.path().join("config");
    fs::create_dir(&config).unwrap();
    let path = config.join("hooks.json");
    let id = AdapterId::new("antigravity").unwrap();
    for (before, after, choice) in [
        (
            "{}",
            r#"{"user":{"enabled":false}}"#,
            ConsentChoiceCore::Add,
        ),
        ("{", "{", ConsentChoiceCore::Add),
        ("{}", "{}", ConsentChoiceCore::NotNow),
    ] {
        fs::write(&path, before).unwrap();
        let mut h = antigravity_host(fx.dir.path());
        h.ask_consent(1);
        if before != after {
            fs::write(&path, after).unwrap();
        }
        h.send(AgentCmd::Consent {
            adapter: id.clone(),
            choice,
        });
        let events = h.barrier();
        assert_eq!(fs::read_to_string(&path).unwrap(), after);
        assert_eq!(
            events.iter().any(is_notice),
            choice == ConsentChoiceCore::Add
        );
        assert_eq!(
            backups(&config, "hooks.json"),
            Vec::<std::path::PathBuf>::new()
        );
    }
}

#[test]
fn a_profile_without_launch_hooks_offers_setup_only_after_process_detection() {
    let fx = fixture();
    let mut h = antigravity_host(fx.dir.path());
    h.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: None,
        profile_adapter: Some(AdapterId::new("antigravity").unwrap()),
    });
    assert!(!h.barrier().iter().any(is_consent_needed));
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(std::process::id()),
        shell: false,
    });
    assert!(h.barrier().iter().any(is_consent_needed));
}

#[test]
fn retargeting_a_hook_symlink_invalidates_consent() {
    let fx = fixture();
    let config = fx.dir.path().join("config");
    fs::create_dir(&config).unwrap();
    let path = config.join("hooks.json");
    let first = fx.dir.path().join("first");
    let second = fx.dir.path().join("second");
    fs::write(&first, "{}").unwrap();
    fs::write(&second, "{}").unwrap();
    std::os::unix::fs::symlink(&first, &path).unwrap();
    let mut h = antigravity_host(fx.dir.path());
    h.ask_consent(1);
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&second, &path).unwrap();
    h.send(add(AdapterId::new("antigravity").unwrap()));
    assert!(h.barrier().iter().any(is_notice));
    assert!(path.is_symlink());
    assert_eq!(fs::read_to_string(first).unwrap(), "{}");
    assert_eq!(fs::read_to_string(second).unwrap(), "{}");
}

#[test]
fn only_add_creates_the_hook_directory() {
    let home = tempfile::tempdir().unwrap();
    let mut h = antigravity_host(home.path());
    h.ask_consent(1);
    assert!(!home.path().join("config").exists());
    h.send(add(AdapterId::new("antigravity").unwrap()));
    let seen = h.barrier();
    assert!(home.path().join("config/hooks.json").is_file(), "{seen:?}");
}

#[test]
fn codex_add_preserves_a_symlink_and_the_users_latest_hooks() {
    use witty_core::{AgentAdapter, ConsentState};
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("dotfile.json");
    let path = dir.path().join("hooks.json");
    std::os::unix::fs::symlink(&target, &path).unwrap();
    fs::write(&target, "{}").unwrap();
    let store = MemStore::default();
    let (mut h, a) = crate::consent::codex_host(dir.path(), &store);
    h.claude_in(1);
    assert!(h.barrier().iter().any(is_consent_needed));
    // An edit invalidates the offer. Only a fresh Add can write and back it up.
    let latest = include_bytes!("../fixtures/parity/codex/hooks.json");
    fs::write(&target, latest).unwrap();
    h.send(add(a.id()));
    assert!(h.barrier().iter().any(is_notice));
    assert_eq!(fs::read(&target).unwrap(), latest);
    assert!(path.is_symlink());
    assert_eq!(
        backups(dir.path(), "dotfile.json"),
        [] as [std::path::PathBuf; 0]
    );
    assert_eq!(store.items(), [] as [(AdapterId, ConsentState); 0]);
    h.ask_consent(2);
    h.send(add(a.id()));
    let seen = h.barrier();
    assert!(!seen.iter().any(is_notice), "{seen:?}");
    assert!(path.is_symlink());
    assert_eq!(store.items(), [(a.id(), ConsentState::Added)]);
    let backups = backups(dir.path(), "dotfile.json");
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read(&backups[0]).unwrap(), latest);
    let after = fs::read(&target).unwrap();
    assert!(a.integration().unwrap().integration_present(Some(&after)));
    let json: serde_json::Value = serde_json::from_slice(&after).unwrap();
    assert_eq!(
        json["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        "example-logger"
    );
    for event in [
        "SessionStart",
        "PreToolUse",
        "PostToolUse",
        "Interrupt",
        "Stop",
    ] {
        let groups = json["hooks"][event].as_array().unwrap();
        assert_eq!(
            groups
                .iter()
                .filter(|g| g["hooks"][0]["command"]
                    .as_str()
                    .unwrap()
                    .contains("hook codex"))
                .count(),
            1
        );
    }
    assert_eq!(
        a.integration()
            .unwrap()
            .apply_integration(Some(&after))
            .unwrap(),
        after
    );
}

#[test]
fn codex_add_refuses_an_invalid_change_before_add() {
    use witty_core::AgentAdapter;
    let dir = tempfile::tempdir().unwrap();
    let (mut h, a) = crate::consent::codex_host(dir.path(), &MemStore::default());
    h.claude_in(1);
    assert!(h.barrier().iter().any(is_consent_needed));
    let path = dir.path().join("hooks.json");
    let invalid = br#"{"hooks":"edited"}"#;
    fs::write(&path, invalid).unwrap();
    h.send(add(a.id()));
    assert!(h.barrier().iter().any(is_notice));
    assert_eq!(fs::read(&path).unwrap(), invalid);
    assert_eq!(
        backups(dir.path(), "hooks.json"),
        [] as [std::path::PathBuf; 0]
    );
}
