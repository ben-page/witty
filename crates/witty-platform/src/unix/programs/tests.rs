use super::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use tempfile::tempdir;

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

fn executable(bin: &Path, name: &str, content: &str) -> PathBuf {
    fs::create_dir_all(bin).unwrap();
    let path = bin.join(name);
    fs::write(&path, content).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn finder(
    base: &Path,
    shells: &str,
    login_path: Option<OsString>,
    default: Option<PathBuf>,
) -> UnixPrograms {
    let file = base.join("shells");
    fs::write(&file, shells.replace("$root", base.to_str().unwrap())).unwrap();
    UnixPrograms::at(file, vec![], login_path, default)
}

#[test]
fn etc_shells_keeps_known_interactive_shells_once() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let bin = root.join("bin");
    let usr = root.join("usr/bin");
    let zsh = executable(&bin, "zsh", "");
    let fish = executable(&usr, "fish", "");
    symlink(&zsh, usr.join("zsh")).unwrap();
    for path in [
        "bin/rbash",
        "usr/bin/git-shell",
        "usr/bin/systemd-home-fallback-shell",
        "bin/sh",
        "bin/bash",
    ] {
        executable(root, path, "");
    }
    let shells = "
        $root/usr/bin/fish
        $root/bin/zsh
        $root/usr/bin/zsh
        $root/bin/rbash
        $root/usr/bin/git-shell
        $root/usr/bin/systemd-home-fallback-shell
        $root/bin/sh
        # $root/bin/bash

    ";
    let found = finder(root, shells, None, None).find(&[], deadline());
    assert_eq!(
        found.shells,
        [
            FoundShell {
                name: "zsh",
                display: "Zsh",
                path: zsh
            },
            FoundShell {
                name: "fish",
                display: "Fish",
                path: fish
            },
        ]
    );
}

#[test]
fn default_shell_is_left_out() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let shell = executable(root, "bash", "");
    let default = root.join("default");
    symlink(shell, &default).unwrap();
    let found = finder(root, "$root/bash", None, Some(default)).find(&[], deadline());
    assert_eq!(found.shells, []);
}

#[test]
fn missing_shell_files_are_left_out() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("fish"), "").unwrap();
    fs::create_dir(root.join("bash")).unwrap();
    let found = finder(root, "$root/fish\n$root/bash\n$root/zsh", None, None).find(&[], deadline());
    assert_eq!(found.shells, []);
}

#[test]
fn pwsh_and_nu_are_found_on_path_too() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for name in ["pwsh", "nu", "fish"] {
        executable(root, name, "");
    }
    let brew = root.join("brew");
    for name in ["bash", "zsh", "elvish", "xonsh", "tcsh", "ksh"] {
        executable(&brew, name, "");
    }
    let programs = finder(root, "", Some(root.into()), None).with_extra_dirs(vec![brew]);
    let found = programs.find(&[], deadline());
    assert_eq!(
        found.shells.iter().map(|s| s.display).collect::<Vec<_>>(),
        [
            "Bash",
            "Zsh",
            "Nushell",
            "PowerShell",
            "Elvish",
            "Xonsh",
            "tcsh",
            "ksh"
        ]
    );
}

#[test]
fn commands_resolve_on_the_login_path_first() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let first = root.join("first bin");
    let last = root.join("last");
    let target = executable(&last, "agent", "");
    fs::create_dir(&first).unwrap();
    symlink(&target, first.join("agent")).unwrap();
    fs::write(first.join("nonexec"), "").unwrap();
    fs::create_dir(first.join("directory")).unwrap();
    let path = std::env::join_paths([&first, &last]).unwrap();
    let found = finder(root, "", Some(path), None).find(
        &[
            "agent".into(),
            "nonexec".into(),
            "directory".into(),
            "sh".into(),
        ],
        deadline(),
    );
    assert_eq!(found.commands, [("agent".into(), first.join("agent"))]);
}

#[test]
fn login_failure_only_uses_etc_shells() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    executable(root, "fish", "");
    executable(root, "zsh", "");
    let programs = finder(root, "$root/fish", None, None).with_extra_dirs(vec![root.into()]);
    let found = programs.find(&["sh".into()], deadline());
    assert_eq!(found.commands, []);
    assert_eq!(found.shells.len(), 1);
    assert_eq!(found.shells[0].name, "fish");
}

#[test]
fn login_path_ignores_startup_noise() {
    let dir = tempdir().unwrap();
    let shell = executable(
        dir.path(),
        "shell",
        r#"#!/bin/sh
[ "$1" = -l ] && [ "$2" = -i ] && [ "$3" = -c ] || exit 1
printf 'hello\n'
PATH=/a:/b
eval "$4"
"#,
    );
    assert_eq!(login_path(&shell, deadline()), Some("/a:/b".into()));
}

#[test]
fn login_path_times_out() {
    let dir = tempdir().unwrap();
    let shell = executable(dir.path(), "shell", "#!/bin/sh\nexec sleep 10\n");
    let end = Instant::now() + Duration::from_millis(100);
    assert_eq!(login_path(&shell, end), None);
    assert!(Instant::now() < end + Duration::from_secs(1));
}

#[test]
fn a_bad_line_does_not_hide_an_alias_and_its_launch_path() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let real = executable(root, "real", "");
    let alias = root.join("zsh");
    symlink(&real, &alias).unwrap();
    symlink(&real, root.join("fish")).unwrap();
    let programs = finder(root, "", None, None);
    let mut lines = b"# \xff\n".to_vec();
    lines.extend_from_slice(
        format!("{}/fish\n{}/zsh # login\n", root.display(), root.display()).as_bytes(),
    );
    fs::write(&programs.etc_shells, lines).unwrap();
    let found = programs.find(&[], deadline());
    assert_eq!(
        found.shells,
        [FoundShell {
            name: "zsh",
            display: "Zsh",
            path: alias
        }]
    );
}

#[test]
fn the_default_bash_does_not_hide_a_distinct_homebrew_bash() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let default = executable(root, "bash", "");
    let brew = root.join("brew");
    let other = executable(&brew, "bash", "");
    let programs =
        finder(root, "$root/bash", Some(root.into()), Some(default)).with_extra_dirs(vec![brew]);
    let found = programs.find(&[], deadline());
    assert_eq!(
        found.shells,
        [FoundShell {
            name: "bash",
            display: "Bash",
            path: other
        }]
    );
}

#[test]
fn a_duplicate_does_not_hide_a_later_entry_on_the_same_search_path() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let zsh = executable(root, "zsh", "");
    symlink(&zsh, root.join("fish")).unwrap();
    symlink(&zsh, root.join("nu")).unwrap();
    let last = root.join("last");
    let fish = executable(&last, "fish", "");
    let nu = executable(&last, "nu", "");
    let path = std::env::join_paths([root, &last]).unwrap();
    let programs = finder(
        root,
        "$root/zsh\n$root/fish\n$root/last/fish",
        Some(path),
        None,
    );
    let found = programs.find(&[], deadline());
    assert_eq!(
        found.shells.into_iter().map(|s| s.path).collect::<Vec<_>>(),
        [zsh, fish, nu]
    );
}

#[test]
fn omit_the_shell_witty_starts_when_it_differs_from_the_login_shell() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let bash = executable(root, "bash", "");
    let zsh = executable(root, "zsh", "");
    let programs = finder(
        root,
        "$root/bash\n$root/zsh",
        Some(root.as_os_str().to_owned()),
        Some(bash),
    );
    for selected in ["zsh", zsh.to_str().unwrap()] {
        let found = programs.find_for_shell(&[], deadline(), Some(selected));
        assert_eq!(
            found.shells.iter().map(|s| s.name).collect::<Vec<_>>(),
            ["bash"]
        );
    }
}
