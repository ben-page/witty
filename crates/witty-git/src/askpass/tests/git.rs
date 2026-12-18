//! Exercise the real write adapter and "git credential fill" entirely offline.
//! The fixture presents a synthetic identity. Its helper may supply a password.

use super::*;

fn script(root: &Path, name: &str, body: &str) -> PathBuf {
    let path = root.join(name);
    std::fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path
}

fn isolated(root: &Path, completes: &str) -> crate::Git {
    // Use the private adapter entrypoint, substituting a fixed command for
    // the usual init or clone. It does not consult any actual repository.
    script(
        root,
        "git",
        r#"
PATH=/usr/bin:/bin
export PATH
printf 'protocol=https\nhost=example.invalid\n\n' |
    git -c "credential.helper=$HOME/fixture" credential fill
"#,
    );
    script(
        root,
        "fixture",
        r#"
test "$1" = get
printf 'username=fixture\n'
if test "$COMPLETES" = yes; then printf 'password=from-helper\n'; fi
"#,
    );
    let client = script(
        root,
        "synthetic-askpass",
        r#"
WITTY_SYNTHETIC_PROMPT="$1" "$CLIENT_TEST" --exact askpass::tests::a_child_helper_inherits_only_the_one_operation_and_checks_the_server_identity >/dev/null
printf 'from-window\n'
"#,
    );
    crate::Git::new([
        ("HOME".into(), root.into()),
        ("PATH".into(), root.into()),
        ("XDG_RUNTIME_DIR".into(), root.into()),
        ("COMPLETES".into(), completes.into()),
        (
            "CLIENT_TEST".into(),
            std::env::current_exe().unwrap().into(),
        ),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_ALLOW_PROTOCOL".into(), "".into()),
    ])
    .with_askpass(Some(client))
}

#[test]
fn a_configured_credential_helper_precedes_the_window_and_decline_stops_git() {
    for (completes, response, expected) in [
        ("yes", None, Some("from-helper")),
        ("no", Some("synthetic"), Some("from-window")),
        ("no", None, None),
    ] {
        let temp = tempfile::tempdir().unwrap();
        std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let git = isolated(temp.path(), completes);
        let window = Window::new(response);
        let result = crate::write::create(&git, temp.path().to_str().unwrap(), &[], &window);
        if let Some(value) = expected {
            let answer = String::from_utf8(result.unwrap().stdout).unwrap();
            assert!(answer.contains("username=fixture"));
            assert!(answer.contains(&format!("password={value}")));
        } else {
            let problem = result.err().unwrap();
            assert!(problem.uncertain && problem.message.contains("cancelled"));
            assert!(!problem.message.contains("fixture"));
        }
        let seen = window.seen.lock().unwrap();
        assert_eq!(seen.len(), usize::from(completes == "no"));
        if let Some((kind, label)) = seen.first() {
            assert_eq!(*kind, Prompt::Secret);
            assert!(label.contains("example.invalid") && !label.contains("fixture"));
        }
    }
}
