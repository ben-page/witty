use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use witty_core::TerminalId as CoreTerminalId;
use witty_persist::JsonLayoutCodec;
use witty_pty::PtySpawner;
use witty_server::{Orphan, ServerConfig};
use witty_term::TermEvent;
use witty_term::ports::{EmulatorSettings, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner};

use super::{Call, Keeper, Old, Peer, layout, release, window_on};
use crate::common::{LIVENESS, TestServer, poll_until};
use witty_core::LayoutCodec;
use witty_platform::{seq_pair, wait_readable};
use witty_protocol::handoff::TAKEOVER_MAX_PACKET;
use witty_server::Upgrade;

/// The older server's sink: only the exit matters.
struct OldSink(Sender<Option<i32>>);

impl TerminalSink for OldSink {
    fn damaged(&self, _t: CoreTerminalId) {}
    fn events(&self, _t: CoreTerminalId, _ev: Vec<TermEvent>) {}
    fn exited(&self, _t: CoreTerminalId, code: Option<i32>) {
        let _ = self.0.send(code);
    }
}

/// Terminal 5 running `script` under `/bin/sh` on a real PTY, as the older server holds it; its exit's receiver.
fn spawn_old(script: &str) -> (Box<dyn TerminalIo>, Receiver<Option<i32>>) {
    let (tx, exited) = unbounded();
    let spec = SpawnSpec {
        shell: vec!["/bin/sh".into(), "-c".into(), script.into()],
        cwd: None,
        cols: 80,
        rows: 24,
        emulator: EmulatorSettings {
            colors: None,
            scrollback: 100,
            kitty_keyboard: false,
            grapheme_clustering: false,
        },
        ..SpawnSpec::default()
    };
    let handle = PtySpawner
        .spawn(CoreTerminalId::from(5), spec, Arc::new(OldSink(tx)))
        .expect("spawn");
    (handle, exited)
}

/// The screen the older server's terminal shows, as VT, once it shows `text`.
fn screen_once(handle: &dyn TerminalIo, text: &str) -> Vec<u8> {
    let mut vt = Vec::new();
    poll_until(&format!("{text:?} on the older server's screen"), || {
        vt = handle.shared().with(|s| s.state_as_vt());
        String::from_utf8_lossy(&vt).contains(text)
    });
    vt
}

/// A new server on real PTYs taking over terminal 5 from `old`, the keeper holding `fds` for it.
fn start_real(
    old: &Old,
    fds: (std::os::fd::OwnedFd, std::os::fd::OwnedFd),
    pid: u32,
) -> (TestServer, Arc<Keeper>, Peer, Sender<Option<i32>>) {
    let (code_tx, exit) = bounded(1);
    let keeper = Arc::new(Keeper {
        terminals: std::sync::Mutex::new(vec![Orphan {
            id: CoreTerminalId::from(5),
            pid,
            master: fds.0,
            pidfd: fds.1,
            exit,
        }]),
        ..Keeper::default()
    });
    let mut cfg = ServerConfig::for_tests();
    cfg.spawner = Arc::new(PtySpawner);
    cfg.keeper = keeper.clone();
    cfg.layout_codec = Some(Arc::new(JsonLayoutCodec));
    let (theirs, ours) = seq_pair().expect("pair");
    let upgrade = Upgrade {
        channel: ours,
        old: old.pid(),
        bind_own: old.bind_own(),
        install_integration: Box::new(|| None),
        fail_at: None,
        speaks: witty_protocol::handoff::TAKEOVER_PROTO,
    };
    let server = TestServer::taking_over(&old.sock, old.state.path(), cfg, upgrade);
    let peer = Peer {
        stream: theirs,
        buf: vec![0; TAKEOVER_MAX_PACKET],
    };
    (server, keeper, peer, code_tx)
}

/// The layout of [`layout`](super::layout) with terminal 5 alone.
fn layout_of_five() -> Vec<u8> {
    let mut l = layout(7);
    *l.workspaces[0].tabs[0].tree_mut().expect("split fixture") =
        witty_core::SavedPane::Leaf(super::saved(5));
    JsonLayoutCodec.encode(&l)
}

/// Nothing is read before `Released`, on a real PTY: what the program writes while both servers hold its
/// terminal paused stays in the kernel's buffer, then appears on the new server's screen once.
#[test]
fn nothing_is_read_before_released_on_a_real_pty() {
    let mut old = Old::start();
    let (handle, _exited) =
        spawn_old("echo first; read line; echo \"second $line\"; exec sleep 60");
    let screen = screen_once(handle.as_ref(), "first");
    handle.begin_pause();
    handle
        .await_pause(Instant::now() + witty_pty::PAUSE_WAIT)
        .expect("the older server pauses its reader");
    let fds = handle.keeper_fds().expect("the keeper's copies");
    let (probe, _) = handle.keeper_fds().expect("a copy to look at");
    let (server, _keeper, mut peer, _code) = start_real(&old, fds, handle.shell_pid());
    peer.expect_hello();
    peer.hand_over(&layout_of_five(), &[(5, &screen)], &old.handed_fds());
    assert!(peer.ready());
    // The program answers a line while no reader runs.
    handle.write(b"x\n".to_vec());
    assert!(
        wait_readable(&probe, Some(LIVENESS)).expect("wait"),
        "the program wrote"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        wait_readable(&probe, Some(Duration::ZERO)).expect("poll"),
        "what it wrote is still unread"
    );

    release(&mut old, &peer);
    let mut c = window_on(&server, 7);
    c.wait_screen(5, "second x");
    assert_eq!(c.screen_text(5).matches("second x").count(), 1);
    assert!(c.screen_text(5).contains("first"));
    drop(handle);
}

/// A program the older server already reaped (it ended before the upgrade, and its end was not yet handled):
/// the keeper never reports its exit, so the new server sees it from the pidfd once it reads, and closes it in
/// the keeper.
#[test]
fn a_program_the_old_server_reaped_is_closed_after_released() {
    let mut old = Old::start();
    let (handle, exited) = spawn_old("echo bye");
    let fds = handle.keeper_fds().expect("the keeper's copies");
    let pid = handle.shell_pid();
    assert_eq!(
        exited
            .recv_timeout(LIVENESS)
            .expect("the older server reaped it"),
        Some(0)
    );
    let (server, keeper, mut peer, _code) = start_real(&old, fds, pid);
    peer.expect_hello();
    peer.hand_over(&layout_of_five(), &[(5, b"bye")], &old.handed_fds());
    assert!(peer.ready());
    release(&mut old, &peer);
    poll_until("terminal 5 closed in the keeper", || {
        keeper.calls().contains(&Call::Close(5))
    });
    drop((server, handle));
}
