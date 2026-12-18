//! The configured shell failing to start: the server falls back and says so.

mod common;

use std::sync::Arc;

use common::{TestServer, attach};
use witty_core::TerminalId as CoreTerminalId;
use witty_protocol::ClientMsg;
use witty_pty::PtySpawner;
use witty_term::ports::{
    AdoptSpec, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

/// Fails to start `bad`; starts anything else on a real PTY.
struct RejectingSpawner {
    bad: &'static str,
}

impl TerminalSpawner for RejectingSpawner {
    fn spawn(
        &self,
        id: CoreTerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        if spec.shell.first().map(String::as_str) == Some(self.bad) {
            return Err(PtyError::EmptyShell { id });
        }
        PtySpawner.spawn(id, spec, sink)
    }

    fn adopt(
        &self,
        id: CoreTerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        PtySpawner.adopt(id, spec, sink)
    }
}

#[test]
fn a_bad_shell_setting_falls_back_with_a_notice() {
    let server = TestServer::start_with_config(|cfg| {
        cfg.settings.shell = vec!["no-such-shell".into(), "-l".into()];
        cfg.settings.fallback_shells = vec![vec!["also-missing".into()], vec!["/bin/sh".into()]];
        cfg.spawner = Arc::new(RejectingSpawner {
            bad: "no-such-shell",
        });
    });
    let (mut c, t) = attach(&server);
    c.wait_until("a notice", |c| !c.notices.is_empty());
    let notice = c.notices[0].clone();
    assert!(notice.contains("no-such-shell"), "{notice}");
    assert!(notice.contains("`shell`"), "names the setting: {notice}");
    assert!(
        notice.contains("/bin/sh"),
        "says what runs instead: {notice}"
    );
    // The terminal works.
    c.type_str(t, "echo fell$((1+1))back\n");
    c.wait_screen(t, "fell2back");

    // Later terminals use the fallback straight away: no second notice.
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = common::active_terms(&ws)[0];
    c.type_str(t2, "echo again$((2+2))\n");
    c.wait_screen(t2, "again4");
    assert_eq!(c.notices.len(), 1, "{:?}", c.notices);
}

#[test]
fn rejecting_spawner_terminal_contract() {
    witty_pty::testing::conformance::spawner(&RejectingSpawner { bad: "/dev/null" }, None);
}

#[test]
fn private_home_terminal_contract() {
    let home = tempfile::tempdir().expect("private home");
    let spawner = common::HomeSpawner {
        home: home.path().into(),
    };
    witty_pty::testing::conformance::spawner(&spawner, None);
}
