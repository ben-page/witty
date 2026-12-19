//! Exercise the real launcher beside a private stand-in for witty-tray.

use std::fs;
use std::os::unix::{fs::PermissionsExt, process::ExitStatusExt};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use witty_server::HelperEnd;
use witty_server::testing::helper;

use super::TrayLauncher;

const INHERITED: &str = "unix:path=/test/inherited";
const CHILD: &str = "WITTY_TEST_LAUNCHER";

#[test]
fn the_tray_meets_the_launcher_contract() {
    let exe = std::env::current_exe().expect("test binary");
    if let Some(child) = std::env::var_os(CHILD) {
        assert_eq!(exe, std::path::PathBuf::from(child));
        let dir = std::env::current_dir().expect("private directory");
        assert_eq!(exe, dir.join("private-server"));
        assert!(!dir.join("witty-tray").try_exists().expect("check sibling"));
        exercise_launcher();
        fs::write("passed", "").expect("record test completion");
        return;
    }

    // current_exe resolves here in the child. Never put a helper beside the
    // original test binary, or inherit access to a desktop in the child.
    let dir = tempfile::tempdir_in(exe.parent().expect("test binary directory"))
        .expect("private test directory");
    let program = dir.path().join("private-server");
    fs::hard_link(exe, &program).expect("private test binary");
    let mut child = Command::new(&program)
        .args([
            "--nocapture",
            "--exact",
            "tray_helper::tests::conformance::the_tray_meets_the_launcher_contract",
        ])
        .stdout(Stdio::null())
        .current_dir(dir.path())
        .env_clear()
        .env("PATH", dir.path())
        .env("HOME", dir.path())
        .env(CHILD, &program)
        .env("DBUS_SESSION_BUS_ADDRESS", INHERITED)
        .spawn()
        .expect("launch test binary");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait().expect("poll test binary") {
            assert!(status.success(), "test binary exited with {status}");
            assert!(dir.path().join("passed").exists(), "test did not run");
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("launcher did not return");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn exercise_launcher() {
    helper::missing_program(&TrayLauncher);
    // The stand-in can finish only after launch returns and the test releases
    // it. Poll that file, stopping if the parent removed the test directory.
    fs::write(
        "witty-tray",
        r#"#!/bin/sh
printf '%s\n%s\n' "$WITTY_TRAY_LAUNCH_TOKEN" "$DBUS_SESSION_BUS_ADDRESS" >observed
tries=0
while [ ! -f release ]; do
    tries=$((tries + 1))
    [ "$tries" -lt 3000 ] && [ -d "$HOME" ] && /bin/sleep 0.01 || exit 99
done
read -r code <release || exit 98
exit "$code"
"#,
    )
    .expect("install stand-in");
    fs::set_permissions("witty-tray", fs::Permissions::from_mode(0o700))
        .expect("make stand-in executable");

    for (bus, code) in [(None, 0), (Some("unix:path=/test/window"), 7)] {
        let end = if code == 0 {
            HelperEnd::Exited
        } else {
            HelperEnd::Failed {
                how: ExitStatus::from_raw(code << 8).to_string(),
            }
        };
        let mut expected = String::new();
        helper::launched(&TrayLauncher, bus, &end, |token| {
            expected = format!("{}\n{}\n", token.as_str(), bus.unwrap_or(INHERITED));
            fs::write("code", format!("{code}\n")).expect("write exit code");
            fs::rename("code", "release").expect("release stand-in");
        });
        assert_eq!(
            fs::read_to_string("observed").expect("read observed environment"),
            expected
        );
        fs::remove_file("release").expect("reset release marker");
    }
}
