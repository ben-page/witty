//! What a window can open after the foreground program has gone.
#![allow(clippy::expect_used)]

mod common;

use common::queries::{print, server, server_with, target_at, wait_row};
use common::{TestClient, TestServer, attach, canonical_tempdir, pos, script, select_range};
use witty_protocol::{LinkTargetView, Pos, PosRange, WireText};

const PROMPT: &str = "\x1b]7;file://localhost/tmp\x07\x1b]133;A\x07";

fn file(path: &str) -> LinkTargetView {
    LinkTargetView::File {
        path: WireText::cut(path),
        line: None,
        col: None,
    }
}

fn target(c: &mut TestClient, t: u64, text: &str) -> Option<LinkTargetView> {
    let row = wait_row(c, t, text);
    let at = pos(c, t, row, 1);
    let request = u32::try_from(c.links.len()).expect("few requests") + 1;
    target_at(c, t, request, at)
}

#[test]
fn a_finished_remote_session_leaves_no_local_links() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    let term = script(&spawner, t);
    term.output(format!("{PROMPT}/etc/hosts\r\n").as_bytes());
    term.set_elsewhere(true);
    term.output(
        b"/etc/passwd\r\nsrc/x.rs:3\r\n~/a\r\nfile:///etc/group\r\n\
        \x1b]8;;file:///etc/hosts\x07hosts\x1b]8;;\x07\r\nhttps://a.example\r\n\
        \x1b]8;;http://b.example\x07web\x1b]8;;\x07\r\n",
    );
    term.set_elsewhere(false);
    // The prompt can share a batch with the last of the program's output.
    term.output(format!("{PROMPT}/tmp\r\n").as_bytes());
    print(&mut c, &spawner, t, "/etc/shells\r\n", "/etc/shells");

    assert_eq!(target(&mut c, t, "/etc/hosts"), Some(file("/etc/hosts")));
    assert_eq!(target(&mut c, t, "/etc/shells"), Some(file("/etc/shells")));
    for text in [
        "/etc/passwd",
        "src/x.rs:3",
        "~/a",
        "file:///etc/group",
        "hosts",
        "/tmp",
    ] {
        assert_eq!(target(&mut c, t, text), None, "{text}");
    }
    for (text, url) in [
        ("https://a.example", "https://a.example"),
        ("web", "http://b.example"),
    ] {
        assert_eq!(
            target(&mut c, t, text),
            Some(LinkTargetView::Url(WireText::cut(url)))
        );
    }
}

#[test]
fn a_remote_shells_marks_change_nothing() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    let term = script(&spawner, t);
    term.output(format!("{PROMPT}$\r\n").as_bytes());
    term.set_elsewhere(true);
    term.output(
        b"\x1b]133;A\x07src/a.rs\r\n\x1b]7;file://elsewhere/home\x07\x1b]133;A\x07src/b.rs\r\n",
    );
    term.set_elsewhere(false);
    term.output(format!("{PROMPT}$\r\n").as_bytes());
    print(&mut c, &spawner, t, "src/c.rs\r\n", "src/c.rs");

    assert_eq!(target(&mut c, t, "src/c.rs"), Some(file("/tmp/src/c.rs")));
    assert_eq!(target(&mut c, t, "src/a.rs"), None);
    assert_eq!(target(&mut c, t, "src/b.rs"), None);
}

#[test]
fn a_shell_without_marks_is_covered() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    let term = script(&spawner, t);
    term.set_cwd(Some("/tmp".into()));
    term.output(b"src/before.rs\r\n");
    term.set_elsewhere(true);
    term.output(b"src/remote.rs\r\n");
    term.set_elsewhere(false);
    term.output(b"$\r\n");
    print(&mut c, &spawner, t, "src/after.rs\r\n", "src/after.rs");

    assert_eq!(
        target(&mut c, t, "src/before.rs"),
        Some(file("/tmp/src/before.rs"))
    );
    assert_eq!(
        target(&mut c, t, "src/after.rs"),
        Some(file("/tmp/src/after.rs"))
    );
    assert_eq!(target(&mut c, t, "src/remote.rs"), None);
}

#[test]
fn a_session_longer_than_the_scrollback_stays_elsewhere() {
    let (server, spawner) = server_with(|cfg| cfg.settings.emulator.scrollback = 10);
    let (mut c, t) = attach(&server);
    let term = script(&spawner, t);
    term.set_elsewhere(true);
    term.output(format!("{PROMPT}start\r\n").as_bytes());
    term.output(&b"/etc/hosts\r\n".repeat(200));
    term.set_elsewhere(false);
    print(&mut c, &spawner, t, &format!("{PROMPT}done\r\n"), "done");

    let oldest = c.oldest[&t];
    let end = Pos::new(oldest.screen, oldest.line, oldest.offset + 9);
    assert_eq!(
        select_range(&mut c, t, PosRange::new(oldest, end)),
        "/etc/hosts"
    );
    assert_eq!(target_at(&mut c, t, 1, oldest), None);
}

#[test]
fn a_local_command_after_a_clear_links_again() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    let term = script(&spawner, t);
    term.set_elsewhere(true);
    term.output(b"/etc/hosts\r\n");
    term.set_elsewhere(false);
    print(&mut c, &spawner, t, "$\r\n", "$");
    let row = wait_row(&mut c, t, "/etc/hosts");
    assert_eq!(target(&mut c, t, "/etc/hosts"), None);

    term.output(b"\x1b[H\x1b[J/etc/group\r\n");
    assert_eq!(wait_row(&mut c, t, "/etc/group"), row);
    assert_eq!(target(&mut c, t, "/etc/group"), Some(file("/etc/group")));
}

#[test]
fn a_real_ssh_leaves_no_local_links() {
    let (_d, dir) = canonical_tempdir();
    let ssh = format!("{dir}/ssh");
    std::fs::write(
        &ssh,
        "#!/bin/sh\necho ready; read x; echo go; read y; echo /etc/hosts\n",
    )
    .expect("write the script");
    std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("make the script executable");

    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    // Printed locally before ssh starts. Only the current foreground can suppress these links.
    c.type_str(t, "printf 'sandbox:/etc/profile\\n\\033]8;;sandbox:/etc/profile\\007explicit\\033]8;;\\007\\n'\n");
    for text in ["sandbox:/etc/profile", "explicit"] {
        assert_eq!(target(&mut c, t, text), Some(file("/etc/profile")));
    }
    c.type_str(t, &format!("'{ssh}'\n"));
    wait_row(&mut c, t, "ready");
    // Observe both transitions so a stale idle report cannot stand for the shell's return.
    c.wait_until("ssh in the foreground", |c| c.busy.get(&t) == Some(&true));
    for text in ["sandbox:/etc/profile", "explicit"] {
        assert_eq!(target(&mut c, t, text), None);
    }
    c.type_str(t, "\n");
    wait_row(&mut c, t, "go");
    c.type_str(t, "\n");
    wait_row(&mut c, t, "/etc/hosts");
    c.wait_until("the shell in the foreground", |c| {
        c.busy.get(&t) == Some(&false)
    });
    c.type_str(t, "echo one\n");
    wait_row(&mut c, t, "one");
    c.type_str(t, "echo /etc/passwd\n");
    for text in ["sandbox:/etc/profile", "explicit"] {
        assert_eq!(target(&mut c, t, text), Some(file("/etc/profile")));
    }
    assert_eq!(target(&mut c, t, "/etc/passwd"), Some(file("/etc/passwd")));
    assert_eq!(target(&mut c, t, "/etc/hosts"), None);
}

#[test]
fn a_local_file_hover_cannot_be_reused_on_a_remote_run_with_the_same_id() {
    for uri in ["file:///etc/hosts", "sandbox:/etc/hosts"] {
        let (server, spawner) = server();
        let (mut c, t) = attach(&server);
        let term = script(&spawner, t);
        let run = |text| format!("\x1b]8;id=x;{uri}\x07{text}\x1b]8;;\x07\r\n");
        term.output(run("local").as_bytes());
        term.set_elsewhere(true);
        term.output(run("remote").as_bytes());
        term.set_elsewhere(false);
        term.output(b"$\r\n");
        print(&mut c, &spawner, t, &run("again"), "again");
        let local = wait_row(&mut c, t, "local");
        let again = wait_row(&mut c, t, "again");
        let at = pos(&c, t, local, 1);
        let hit = common::queries::link_at(&mut c, t, 1, at).expect("local run");
        assert_eq!(hit.target, file("/etc/hosts"));
        assert_eq!(
            hit.ranges,
            [local, again].map(|r| PosRange::new(pos(&c, t, r, 0), pos(&c, t, r, 4)))
        );
        assert_eq!(target(&mut c, t, "remote"), None);
    }
}

#[test]
fn a_path_with_a_remote_middle_row_does_not_link_at_either_end() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    let term = script(&spawner, t);
    // A style-only batch consumes the tail without printing on another row.
    term.output(format!("{}{}", " ".repeat(75), "/tmp/").as_bytes());
    term.set_elsewhere(true);
    term.output("a".repeat(80).as_bytes());
    term.set_elsewhere(false);
    term.output(b"\x1b[0m");
    print(&mut c, &spawner, t, "/local\r\n", "/local");
    let last = wait_row(&mut c, t, "/local");
    for (request, row, col) in [(1, last - 2, 77), (2, last, 1)] {
        let at = pos(&c, t, row, col);
        assert_eq!(target_at(&mut c, t, request, at), None);
    }
}

#[test]
fn shared_file_links_check_the_shell_mark_for_each_run() {
    for uri in ["file:///etc/hosts", "sandbox:/etc/hosts"] {
        let (server, spawner) = server();
        let (mut c, t) = attach(&server);
        // No reader flags. Only the prompt on the intervening line knows about the remote job.
        let run = |text| format!("\x1b]8;id=x;{uri}\x07{text}\x1b]8;;\x07\r\n");
        let remote = "\x1b]7;file://elsewhere/home\x07\x1b]133;A\x07file://elsewhere/tmp/a\r\n";
        let output = format!(
            "{PROMPT}{}{remote}{}{PROMPT}{}",
            run("first"),
            run("other"),
            run("again")
        );
        print(&mut c, &spawner, t, &output, "again");
        let local = [wait_row(&mut c, t, "first"), wait_row(&mut c, t, "again")];
        assert_eq!(target(&mut c, t, "other"), None);
        assert_eq!(
            target(&mut c, t, "file://elsewhere/tmp/a"),
            Some(LinkTargetView::RefusedHost(WireText::cut("elsewhere")))
        );
        for (request, row) in [3, 4].into_iter().zip(local) {
            let at = pos(&c, t, row, 1);
            let hit = common::queries::link_at(&mut c, t, request, at).expect("local run");
            assert_eq!(hit.target, file("/etc/hosts"));
            assert_eq!(
                hit.ranges,
                local.map(|r| PosRange::new(pos(&c, t, r, 0), pos(&c, t, r, 4)))
            );
        }
    }
}

#[test]
fn a_wrapped_file_link_cannot_cross_a_remote_mark() {
    for uri in ["file:///etc/hosts", "sandbox:/etc/hosts"] {
        let (server, spawner) = server();
        let (mut c, t) = attach(&server);
        let start = format!("\x1b]8;id=x;{uri}\x07");
        let end = "\x1b]8;;\x07\r\n";
        let remote = "\x1b]7;file://elsewhere/tmp\x07\x1b]133;C\x07";
        let local = "\x1b]7;file:///tmp\x07\x1b]133;C\x07";
        // Print the first cell of each continuation before marking it, so the soft wrap has happened.
        let output = format!(
            "{PROMPT}{start}{}x{remote}{}y{local}end{end}{start}local{end}",
            "a".repeat(80),
            "b".repeat(79)
        );
        print(&mut c, &spawner, t, &output, "local");
        let r = wait_row(&mut c, t, "local");
        assert_eq!(wait_row(&mut c, t, "yend"), r - 1);
        for (request, row) in [1, 2, 3].into_iter().zip(r - 3..r) {
            let at = pos(&c, t, row, 1);
            assert_eq!(target_at(&mut c, t, request, at), None);
        }
        let at = pos(&c, t, r, 1);
        let hit = common::queries::link_at(&mut c, t, 4, at).expect("local run");
        assert_eq!(
            hit.ranges,
            [PosRange::new(pos(&c, t, r, 0), pos(&c, t, r, 4))]
        );
    }
}

#[test]
fn a_remote_middle_mark_disables_wrapped_plain_paths_but_not_web_urls() {
    for start in [
        "file:///tmp/",
        "sandbox:/tmp/",
        "/tmp/",
        "src/",
        "https://e.test/",
    ] {
        let (server, spawner) = server();
        let (mut c, t) = attach(&server);
        let remote = "\x1b]7;file://elsewhere/tmp\x07\x1b]133;C\x07";
        let local = "\x1b]7;file:///tmp\x07\x1b]133;C\x07";
        let output = format!(
            "{PROMPT}{start}{}x{remote}{}y{local}end\r\ndone\r\n",
            "a".repeat(80 - start.len()),
            "b".repeat(79)
        );
        print(&mut c, &spawner, t, &output, "done");
        let r = wait_row(&mut c, t, "done");
        for (request, row) in [1, 2, 3].into_iter().zip(r - 3..r) {
            let at = pos(&c, t, row, 1);
            let hit = common::queries::link_at(&mut c, t, request, at);
            if start.starts_with("https:") {
                assert!(matches!(
                    hit.expect("web link").target,
                    LinkTargetView::Url(_)
                ));
            } else {
                assert!(hit.is_none(), "{start} at row {row}");
            }
        }
    }
}

#[test]
fn sandbox_links_obey_row_flags_and_the_latest_osc_7() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    let term = script(&spawner, t);
    let both = |name| {
        format!("sandbox:/tmp/{name}\r\n\x1b]8;;sandbox:/tmp/{name}\x07{name}\x1b]8;;\x07\r\n")
    };
    term.output(format!("{PROMPT}{}", both("local")).as_bytes());
    term.set_elsewhere(true);
    term.output(both("remote").as_bytes());
    term.set_elsewhere(false);
    print(&mut c, &spawner, t, "$\r\n", "$");
    for text in ["sandbox:/tmp/remote", "remote"] {
        assert_eq!(target(&mut c, t, text), None);
    }
    for text in ["sandbox:/tmp/local", "local"] {
        assert_eq!(target(&mut c, t, text), Some(file("/tmp/local")));
    }
    print(
        &mut c,
        &spawner,
        t,
        "\x1b]7;file://elsewhere/tmp\x07away\r\n",
        "away",
    );
    for text in ["sandbox:/tmp/local", "local"] {
        assert_eq!(target(&mut c, t, text), None);
    }
}
