//! Concurrent first starts (#659, ADR-0037). This test alone starts children in this binary,
//! because it reaps them all. The two starters and their descendants use the same private runtime and state.
#![allow(clippy::expect_used)]

mod support;

use std::fs;
use std::process::Stdio;
use std::time::Instant;

use support::keeper::{LIVENESS, children_of, cmdline, parent_of, poll, server_log};
use support::{Stray, keeper_log, keeper_pid, require_keeper, runtime_dir, server_command};
use witty_platform::{ChildExit, become_subreaper, connect_at, peer_pid, reap_any};

/// Kill and reap even on a failed assertion. As each parent dies, its surviving children
/// become ours. Only this test spawns processes in this binary.
struct Descendants;

impl Drop for Descendants {
    fn drop(&mut self) {
        let until = Instant::now() + LIVENESS;
        while Instant::now() < until {
            while let Ok(Some(_)) = reap_any() {}
            let children = children_of(std::process::id());
            if children.is_empty() {
                return;
            }
            for (pid, name) in children {
                if matches!(name.as_str(), "witty-keeper" | "witty-server") {
                    drop(Stray::open(pid, &name));
                }
            }
        }
    }
}

#[test]
fn two_first_starters_both_use_the_keeper_that_won_the_lock() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let hold = tmp.path().join("hold");
    fs::write(&hold, b"").expect("hold both launches");
    become_subreaper().expect("adopt the keepers after their starters exit");
    let _cleanup = Descendants;
    // Let the first starter make the runtime folder. Neither can launch the
    // keeper until both have tried Hello and reached the barrier.
    let starters = ["first", "second"].map(|name| {
        let err = tmp.path().join(name);
        let mut child = server_command(tmp.path(), &runtime)
            .env("WITTY_TEST_HOLD_KEEPER", &hold)
            .stderr(Stdio::from(fs::File::create(&err).expect("stderr")))
            .spawn()
            .expect("run the starter");
        let ready = hold.with_extension(child.id().to_string());
        poll("the starter needs a keeper", || {
            assert!(
                child.try_wait().expect("starter status").is_none(),
                "starter exited before reaching its launch; {:?}; {}",
                fs::read_to_string(&err),
                keeper_log(tmp.path())
            );
            ready.exists().then_some(())
        });
        (child, err)
    });
    fs::remove_file(&hold).expect("release both launches");
    for (mut child, err) in starters {
        let status = poll("the starter exits", || {
            child.try_wait().expect("starter status")
        });
        let said = fs::read_to_string(err).expect("read stderr");
        assert!(
            status.success() && said.is_empty(),
            "starter {status}: {said}; {}",
            keeper_log(tmp.path())
        );
    }

    // The loser may already be a zombie. Read both names before reaping either.
    let keepers = children_of(std::process::id());
    assert_eq!(keepers.len(), 2, "{keepers:?}");
    assert!(
        keepers.iter().all(|(_, name)| name == "witty-keeper"),
        "{keepers:?}"
    );
    let winner = keeper_pid(tmp.path()).expect("keeper started");
    assert!(keepers.iter().any(|&(pid, _)| pid == winner));
    let (loser, status) = poll("the second keeper exits", || reap_any().expect("reap"));
    assert_ne!(winner, loser, "the serving keeper exited");
    assert_eq!(status, ChildExit::Code(0));

    let log = keeper_log(tmp.path());
    assert_eq!(log.matches("keeper started").count(), 1, "{log}");
    assert_eq!(log.matches("started a server").count(), 2, "{log}");
    poll("the redundant server gives way", || {
        server_log(tmp.path())
            .contains("a server is already running")
            .then_some(())
    });
    let socket = runtime.join("witty/server.sock");
    let stream = connect_at(&socket).expect("the server answers");
    let pid = peer_pid(&stream).expect("serving pid");
    assert_eq!(parent_of(pid), winner);
    assert!(cmdline(pid).contains("--foreground --keeper"));
    poll("one server remains", || {
        (children_of(winner) == [(pid, "witty-server".to_owned())]).then_some(())
    });
    drop(stream);

    let server = Stray::open(pid, "witty-server").expect("server");
    assert!(server.stop(LIVENESS), "server kept running");
    assert_eq!(
        poll("the keeper exits", || reap_any().expect("reap")),
        (winner, ChildExit::Code(0))
    );
    assert_eq!(children_of(std::process::id()), []);
}
