use super::*;
use crate::{InstalledAgent, InstalledShell, builtin_profiles, load, profile_bindings};
use std::sync::{Arc, Barrier};

const FILE: &str = "[[profiles]]\nname = 'Work' # keep my notes\n";
fn installed() -> Installed {
    Installed {
        agents: vec![InstalledAgent::new(
            "claude-code",
            "Claude Code",
            vec!["claude".into()],
        )],
        shells: vec![InstalledShell::new("zsh", "Zsh", "/usr/bin/zsh")],
    }
}

fn names(profiles: &[Profile]) -> Vec<&str> {
    profiles.iter().map(|p| p.name.as_str()).collect()
}

#[test]
fn builtin_profiles_follow_what_is_installed() {
    assert_eq!(names(&builtin_profiles(&Installed::default())), ["Shell"]);
    let built = builtin_profiles(&installed());
    assert_eq!(names(&built), ["Shell", "Claude Code here", "Zsh"]);
    assert_eq!(built[1].agent.as_deref(), Some("claude-code"));
    assert_eq!(built[2].command, Some(vec!["/usr/bin/zsh".to_owned()]));
    assert_eq!(built[2].icon.as_deref(), Some(">_"));
}

#[test]
fn to_append_skips_recorded_and_already_covered() {
    let mut profiles = builtin_profiles(&installed());
    profiles[1].name = "cc".into();
    profiles[2].name = "My zsh".into();
    assert_eq!(to_append(&installed(), &profiles, &HashSet::new()), []);
    let recorded = HashSet::from(["agent:claude-code".to_owned()]);
    assert_eq!(to_append(&installed(), &profiles[2..], &recorded), []);
}

fn fixture(text: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, text).unwrap();
    (dir, path)
}

#[test]
fn appending_keeps_existing_shortcut_places() {
    let (dir, path) = fixture(FILE);
    let before = load(&path, &Settings::default()).settings.profiles;
    assert_eq!(
        discover(&path, dir.path(), &installed()).unwrap(),
        ["Claude Code here", "Zsh"]
    );
    let after = load(&path, &Settings::default()).settings.profiles;
    assert_eq!(&after[..1], before);
    assert_eq!(
        profile_bindings(&after, &[]).unwrap()[..1],
        profile_bindings(&before, &[]).unwrap()
    );
    assert!(fs::read_to_string(path).unwrap().starts_with(FILE));
}

#[test]
fn two_clients_append_each_program_once() {
    let (dir, path) = fixture(FILE);
    let barrier = Arc::new(Barrier::new(2));
    let mut replies = std::thread::scope(|s| {
        let start = || {
            s.spawn(|| {
                barrier.wait();
                discover(&path, dir.path(), &installed()).unwrap()
            })
        };
        let replies = [start(), start()];
        replies.map(|r| r.join().unwrap())
    });
    replies.sort();
    assert_eq!(replies[0], [] as [String; 0]);
    assert_eq!(replies[1], ["Claude Code here", "Zsh"]);
    assert_eq!(
        names(&load(&path, &Settings::default()).settings.profiles),
        ["Work", "Claude Code here", "Zsh"]
    );
}

#[test]
fn nothing_is_appended_while_profiles_has_an_error() {
    for text in [
        "[[profiles]]\nname=''\n",
        "[[profiles]]\nname=42\n",
        "[[profiles]\n",
        "[font]\nsize_px=16.0\n",
    ] {
        let (dir, path) = fixture(text);
        assert_eq!(
            discover(&path, dir.path(), &installed()).unwrap(),
            [] as [String; 0]
        );
        assert_eq!(fs::read_to_string(path).unwrap(), text);
        assert!(!dir.path().join(STATE).exists());
    }
}

#[test]
fn a_deleted_profile_stays_deleted() {
    let (dir, path) = fixture(&format!(
        "{FILE}\n[[profiles]]\nname='cc'\nagent='claude-code'\ncommand=['claude']\n"
    ));
    assert_eq!(discover(&path, dir.path(), &installed()).unwrap(), ["Zsh"]);
    fs::write(&path, FILE).unwrap();
    assert_eq!(
        discover(&path, dir.path(), &installed()).unwrap(),
        [] as [String; 0]
    );
    assert_eq!(fs::read_to_string(path).unwrap(), FILE);
}

#[test]
fn a_symlinked_shell_with_arguments_covers_the_installed_shell() {
    let dir = tempfile::tempdir().unwrap();
    let alias = dir.path().join("my-shell");
    let shell = dir.path().join("zsh");
    fs::write(&shell, "").unwrap();
    std::os::unix::fs::symlink(&shell, &alias).unwrap();
    let mut scan = installed();
    scan.agents.clear();
    scan.shells[0].path = shell.to_str().unwrap().into();
    let profile = Profile {
        name: "My zsh".into(),
        command: Some(vec![alias.to_str().unwrap().into(), "-l".into()]),
        ..Profile::default()
    };
    assert_eq!(to_append(&scan, &[profile], &HashSet::new()), []);
}

#[test]
fn other_profiles_survive_a_name_collision_and_an_inline_list() {
    let (dir, path) = fixture("profiles = [{name = 'Zsh', command = ['ssh', 'work']}] # notes\n");
    assert_eq!(
        discover(&path, dir.path(), &installed()).unwrap(),
        ["Claude Code here", "Zsh (2)"]
    );
    let after = fs::read_to_string(path).unwrap();
    assert!(
        after.contains("{name = 'Zsh', command = ['ssh', 'work']}"),
        "{after}"
    );
    assert!(after.ends_with("# notes\n"));
}

#[test]
fn a_newer_record_is_left_alone() {
    let (dir, path) = fixture(FILE);
    let state = dir.path().join(STATE);
    let future = r#"{"version":2,"programs":[]}"#;
    fs::write(&state, future).unwrap();
    assert!(discover(&path, dir.path(), &installed()).is_err());
    assert_eq!(fs::read_to_string(state).unwrap(), future);
    assert_eq!(fs::read_to_string(path).unwrap(), FILE);
}

#[test]
fn a_named_default_can_select_an_installed_profile_at_startup() {
    let (_dir, path) = fixture("default_profile='Zsh'\n");
    let base = Settings::default();
    assert!(load(&path, &base).uses_builtin_profiles);
    let loaded = crate::load_with_installed(&path, &base, &installed());
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    assert_eq!(loaded.settings.default_profile_index(), 2);
    fs::write(&path, "[[profiles]]\nname='Shell'\n").unwrap();
    assert!(!load(&path, &base).uses_builtin_profiles);
}

#[test]
fn another_client_cannot_append_a_deleted_builtin_during_the_first_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let scan = installed();
    std::thread::scope(|s| {
        let reservation = Reservation::acquire(dir.path()).unwrap();
        fs::write(&path, FILE).unwrap();
        let other = s.spawn(|| discover(&path, dir.path(), &scan).unwrap());
        reservation.remember(&scan);
        assert_eq!(other.join().unwrap(), [] as [String; 0]);
    });
    assert_eq!(fs::read_to_string(path).unwrap(), FILE);
}
