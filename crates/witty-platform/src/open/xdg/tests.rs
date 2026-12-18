use std::time::{Duration, Instant};

use super::super::reaper::program_failure;
use super::super::tests::unwatched;
use super::*;

fn bounded_stdout(command: &mut Command, limit: Duration) -> Option<Vec<u8>> {
    super::bounded_stdout(command, limit, None)
}

#[test]
fn open_path_refuses_a_relative_path() {
    let err = XdgDesktop::new(None, None, None)
        .open_path(Path::new("-x"), unwatched())
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn file_type_refuses_a_relative_path() {
    // `-x` would be an option to xdg-mime: refused before anything runs.
    assert_eq!(
        XdgDesktop::new(None, None, None).file_type(Path::new("-x")),
        None
    );
    // The crate's own manifest is there (tests run in the crate's folder), yet relative.
    assert_eq!(
        XdgDesktop::new(None, None, None).file_type(Path::new("Cargo.toml")),
        None
    );
}

#[test]
fn file_type_answers_are_plain_mime_types() {
    assert_eq!(
        filetype_answer(b"text/plain\n").as_deref(),
        Some("text/plain")
    );
    assert_eq!(
        filetype_answer(b"Text/X-ShellScript\n").as_deref(),
        Some("text/x-shellscript")
    );
    for bad in [&b""[..], b"text/plain; charset=x\n", b"\xff/x", b"a/b c"] {
        assert_eq!(filetype_answer(bad), None, "{bad:?}");
    }
}

#[test]
fn a_slow_command_is_cut_off_at_the_deadline() {
    let started = Instant::now();
    assert_eq!(
        bounded_stdout(Command::new("sleep").arg("5"), XDG_MIME_TIMEOUT),
        None
    );
    assert!(
        started.elapsed() < XDG_MIME_TIMEOUT + Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_quick_command_answers() {
    assert_eq!(
        bounded_stdout(
            Command::new("printf").arg("text/plain\\n"),
            XDG_MIME_TIMEOUT
        )
        .as_deref(),
        Some(&b"text/plain\n"[..])
    );
    assert_eq!(
        bounded_stdout(&mut Command::new("false"), XDG_MIME_TIMEOUT),
        None
    );
    assert_eq!(
        bounded_stdout(&mut Command::new("/nonexistent/witty-x"), XDG_MIME_TIMEOUT),
        None
    );
}

#[test]
fn spawn_detached_refuses_no_program() {
    let err = XdgDesktop::new(None, None, None)
        .spawn_detached(&[], unwatched())
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn failure_text_names_each_xdg_open_code() {
    use std::os::unix::process::ExitStatusExt;
    let code = |n: i32| ExitStatus::from_raw(n << 8);
    assert_eq!(xdg_open_failure(code(0)), None);
    for (n, text) in [
        (1, "xdg-open refused its arguments (exit status 1)"),
        (2, "xdg-open found nothing there (exit status 2)"),
        (3, "the desktop lacks a tool xdg-open needs (exit status 3)"),
        (4, "the desktop could not open it (exit status 4)"),
        (7, "xdg-open failed (exit status 7)"),
    ] {
        assert_eq!(xdg_open_failure(code(n)).as_deref(), Some(text), "{n}");
    }
    assert_eq!(
        xdg_open_failure(ExitStatus::from_raw(9)).as_deref(),
        Some("xdg-open was stopped by signal 9")
    );
    assert_eq!(program_failure("code", code(0)), None);
    assert_eq!(
        program_failure("code", code(1)).as_deref(),
        Some("code exited with status 1")
    );
    assert_eq!(
        program_failure("code", ExitStatus::from_raw(15)).as_deref(),
        Some("code was stopped by signal 15")
    );
}

#[test]
fn spawn_detached_refuses_an_empty_program() {
    for argv in [
        vec![String::new()],
        vec![String::new(), "/a.txt".to_owned()],
    ] {
        let err = XdgDesktop::new(None, None, None)
            .spawn_detached(&argv, unwatched())
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{argv:?}");
    }
}

#[test]
fn desktop_ids_are_one_file_name() {
    assert!(is_desktop_id("org.kde.kate.desktop"));
    for id in ["", "kate", "../x.desktop", "a/b.desktop", ".hidden.desktop"] {
        assert!(!is_desktop_id(id), "{id:?}");
    }
}

#[test]
fn the_name_comes_from_the_desktop_entry_group() {
    let text = "[Desktop Entry]\nType=Application\nName[de]=Kate DE\nName=Kate\nName=Other\n\
                    \n[Desktop Action new]\nName=New Window\n";
    assert_eq!(desktop_entry_name(text).as_deref(), Some("Kate"));
}

#[test]
fn a_name_in_another_group_does_not_count() {
    let text = "[Desktop Action x]\nName=Nope\n[Desktop Entry]\nExec=x\n";
    assert_eq!(desktop_entry_name(text), None);
    assert_eq!(desktop_entry_name(""), None);
    assert_eq!(desktop_entry_name("[Desktop Entry]\nName=\n"), None);
}

#[test]
fn name_values_keep_inner_spaces() {
    let text = "# c\n[Desktop Entry]\nName = Text Editor \n";
    // `Name =` with spaces around the equals is not the key `Name=`; the strict form is what desktops write.
    assert_eq!(desktop_entry_name(text), None);
    assert_eq!(
        desktop_entry_name("[Desktop Entry]\nName= Text Editor \n").as_deref(),
        Some("Text Editor")
    );
}

#[test]
fn applications_dirs_follow_the_xdg_defaults() {
    let home = Some(PathBuf::from("/home/u"));
    assert_eq!(
        XdgDesktop::new(None, None, home.clone()).applications,
        [
            "/home/u/.local/share/applications",
            "/usr/local/share/applications",
            "/usr/share/applications"
        ]
        .map(PathBuf::from)
    );
    assert_eq!(
        XdgDesktop::new(Some("/d".into()), Some("/a:rel:/b".into()), home).applications,
        ["/d/applications", "/a/applications", "/b/applications"].map(PathBuf::from)
    );
    // Empty is unset; with no home, only the data dirs.
    assert_eq!(
        XdgDesktop::new(Some("".into()), Some("".into()), None).applications,
        ["/usr/local/share/applications", "/usr/share/applications"].map(PathBuf::from)
    );
}

/// Whether process `pid` is gone or a zombie, within a second.
fn ends_soon(pid: &str) -> bool {
    let stat = format!("/proc/{pid}/stat");
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(1) {
        match std::fs::read_to_string(&stat) {
            Err(_) => return true,
            Ok(text)
                if text
                    .rsplit(") ")
                    .next()
                    .is_some_and(|rest| rest.starts_with('Z')) =>
            {
                return true;
            }
            Ok(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    false
}

#[test]
fn a_child_left_running_past_the_deadline_is_killed_with_its_group() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let started = Instant::now();
    // Long enough for the shell to write the file on a loaded machine, and far from the child's end.
    let out = bounded_stdout(
        Command::new("sh")
            .arg("-c")
            .arg("sleep 120 & echo $! > \"$1\"; wait")
            .arg("sh")
            .arg(&pid_file),
        Duration::from_secs(5),
    );
    assert_eq!(out, None);
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
    let grandchild = std::fs::read_to_string(&pid_file).unwrap();
    assert!(
        ends_soon(grandchild.trim()),
        "the shell's sleep outlived the deadline"
    );
}

/// Whether process `pid` is gone, and no zombie either, within ten seconds.
fn reaped_soon(pid: &str) -> bool {
    let stat = format!("/proc/{pid}/stat");
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(10) {
        if !std::path::Path::new(&stat).exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn a_killed_child_leaves_no_zombie() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    // Killed for too much output, which comes after the file is written: no deadline to miss.
    let out = bounded_stdout(
        Command::new("sh")
            .arg("-c")
            .arg("echo $$ > \"$1\"; exec cat /dev/zero")
            .arg("sh")
            .arg(&pid_file),
        Duration::from_secs(60),
    );
    assert_eq!(out, None);
    let child = std::fs::read_to_string(&pid_file).unwrap();
    assert!(reaped_soon(child.trim()), "the killed child was not reaped");
}

#[test]
fn a_background_child_holding_the_output_open_does_not_hold_the_answer() {
    // The command exits at once, but a background child keeps its standard output open: the answer is what
    // was written by the deadline, not a read that waits for the child.
    let started = Instant::now();
    let out = bounded_stdout(
        Command::new("sh").arg("-c").arg("echo hi; sleep 30 &"),
        Duration::from_millis(300),
    );
    assert_eq!(out.as_deref(), Some(&b"hi\n"[..]));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn editor_vars_come_from_env_output() {
    let vars = editor_vars(b"Welcome!\nVISUAL=nvim\nPATH=/bin\nEDITOR=vi -e\n");
    assert_eq!(
        (vars.visual.as_deref(), vars.editor.as_deref()),
        (Some("nvim"), Some("vi -e"))
    );
    // Unset or empty is none; the last line of a name wins (an rc's greeting comes first).
    let vars = editor_vars(b"EDITOR=\nVISUAL=a\nVISUAL=b\nMY_VISUAL=c\n");
    assert_eq!((vars.visual.as_deref(), vars.editor), (Some("b"), None));
    assert_eq!(editor_vars(b""), ShellEditor::default());
}

#[test]
fn a_desktop_file_has_a_byte_limit_and_must_be_regular() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.desktop");
    let mut text = String::from("[Desktop Entry]\nName=Reader\n");
    std::fs::write(&path, &text).unwrap();
    assert_eq!(application_name(&path).as_deref(), Some("Reader"));
    text.push_str(&"x".repeat(BOUNDED_OUTPUT_MAX));
    std::fs::write(&path, text).unwrap();
    assert!(application_name(&path).is_none());
    assert!(application_name(dir.path()).is_none());
    let fifo = dir.path().join("blocked.desktop");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    let (answer, received) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = answer.send(application_name(&fifo));
    });
    assert_eq!(received.recv_timeout(Duration::from_secs(5)).unwrap(), None);
}
