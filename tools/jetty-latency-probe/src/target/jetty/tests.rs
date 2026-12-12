//! Tests of the Jetty target.

use crate::measure::Alive as _;

use super::super::test_support::{chain, strings};
use super::*;

fn env_value(env: &[(OsString, OsString)], name: &str) -> Option<PathBuf> {
    env.iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| PathBuf::from(v))
}

#[test]
fn jetty_env_turns_on_the_latency_trace() {
    let env = jetty_env(Path::new("/tmp/probe-root"), None, None);
    let trace = env.iter().find(|(name, _)| name == "JETTY_LATENCY_TRACE");
    assert_eq!(trace.map(|(_, v)| v.as_os_str()), Some(OsStr::new("1")));
}

#[test]
fn launch_logs_are_copied_server_first_into_one_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir_all(&root).unwrap();
    let [server, client] = JETTY_LOGS.map(|name| root.join(name));
    std::fs::write(&server, "server line\n").unwrap();
    std::fs::write(&client, "client line\n").unwrap();
    let to = dir.path().join("trace/jetty-1.log");
    copy_launch_logs(&[server.clone(), client.clone()], &to).unwrap();
    assert_eq!(
        std::fs::read_to_string(&to).unwrap(),
        "server line\nclient line\n"
    );
    // A log a child never wrote (it failed to start) is skipped.
    std::fs::remove_file(&client).unwrap();
    copy_launch_logs(&[server, client], &to).unwrap();
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "server line\n");
}

#[test]
fn a_launch_numbers_its_probe_log_like_its_jetty_log() {
    let dir = Path::new("/tmp/trace");
    assert_eq!(
        trace_logs(dir, 3),
        (dir.join("jetty-3.log"), dir.join("probe-3.log"))
    );
}

#[test]
fn two_targets_in_one_run_share_the_launch_count() {
    let dir = tempfile::tempdir().unwrap();
    let trace_dir = dir.path().join("trace");
    std::fs::create_dir_all(&trace_dir).unwrap();
    std::fs::write(trace_dir.join("jetty-1.log"), "an earlier run's").unwrap();
    let jetty = |name: &str| Target::Jetty {
        server: dir.path().join(format!("{name}-server")),
        client: dir.path().join(format!("{name}-client")),
        trace_dir: trace_dir.clone(),
    };
    let (a, b) = (jetty("a"), jetty("b"));
    let launches = Launches::default();
    let (
        Target::Jetty {
            trace_dir: a_dir, ..
        },
        Target::Jetty {
            trace_dir: b_dir, ..
        },
    ) = (&a, &b)
    else {
        unreachable!("both are Jetty targets");
    };
    let first = launches.next_trace_logs(a_dir).unwrap();
    // The folder was emptied for this run's first launch.
    assert!(!trace_dir.join("jetty-1.log").exists());
    std::fs::write(&first.0, "launch one's logs").unwrap();
    let second = launches.next_trace_logs(b_dir).unwrap();
    // The second target's launch is the run's second, and it left the
    // first's files alone: the folder is emptied once per run.
    assert_eq!(first, trace_logs(&trace_dir, 1));
    assert_eq!(second, trace_logs(&trace_dir, 2));
    assert_eq!(
        std::fs::read_to_string(&first.0).unwrap(),
        "launch one's logs"
    );
    // A run of its own starts again at 1 and empties the folder again.
    let next_run = Launches::default();
    assert_eq!(
        next_run.next_trace_logs(&trace_dir).unwrap(),
        trace_logs(&trace_dir, 1)
    );
    assert!(!first.0.exists());
}

#[test]
fn stop_reports_logs_it_could_not_copy() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("a-file");
    std::fs::write(&blocker, "").unwrap();
    // The copy's directory would sit under a plain file.
    let to = blocker.join("jetty-1.log");
    let running = Running {
        children: Children::default(),
        trace: Some(Trace {
            logs: Vec::new(),
            copy_to: to.clone(),
            sample_log: dir.path().join("probe-1.log"),
            private_root: tempfile::TempDir::new().unwrap(),
        }),
    };
    let err = running.stop().unwrap_err();
    assert!(
        matches!(&err, TargetError::CopyLogs { to: t, .. } if *t == to),
        "{err:?}"
    );
}

#[test]
fn samples_are_written_to_the_launch_probe_log() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("probe-1.log");
    let mut running = Running {
        children: Children::default(),
        trace: Some(Trace {
            logs: Vec::new(),
            copy_to: dir.path().join("jetty-1.log"),
            sample_log: log.clone(),
            private_root: tempfile::TempDir::new().unwrap(),
        }),
    };
    let samples = [
        SampleTimes {
            injected: 100,
            seen: Some(250),
        },
        SampleTimes {
            injected: 400,
            seen: None,
        },
    ];
    running.record_samples(&samples).unwrap();
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "injected=100 seen=250\ninjected=400 seen=none\n"
    );
    // A launch without a trace keeps nothing.
    let mut untraced = Running {
        children: Children::default(),
        trace: None,
    };
    untraced.record_samples(&samples).unwrap();
}

#[test]
fn jetty_env_disables_the_tray_helper() {
    let env = jetty_env(Path::new("/tmp/probe-root"), None, None);
    let tray = env.iter().find(|(name, _)| name == "JETTY_TRAY");
    assert_eq!(tray.map(|(_, v)| v.as_os_str()), Some(OsStr::new("0")));
}

#[test]
fn jetty_env_is_private_and_wayland_absolute() {
    let root = Path::new("/tmp/probe-root");
    let env = jetty_env(
        root,
        Some(OsStr::new("wayland-0")),
        Some(OsStr::new("/run/user/1000")),
    );
    assert_eq!(env_value(&env, "XDG_RUNTIME_DIR"), Some(root.join("run")));
    assert_eq!(env_value(&env, "XDG_STATE_HOME"), Some(root.join("state")));
    assert_eq!(env_value(&env, "XDG_CONFIG_HOME"), Some(root.join("cfg")));
    assert_eq!(
        env_value(&env, "WAYLAND_DISPLAY"),
        Some(PathBuf::from("/run/user/1000/wayland-0"))
    );
    // Nothing but the compositor socket points outside the private root
    // (the tray and latency trace flags are not paths).
    for (name, value) in &env {
        if !["WAYLAND_DISPLAY", "JETTY_TRAY", "JETTY_LATENCY_TRACE"]
            .contains(&name.to_str().unwrap())
        {
            assert!(Path::new(value).starts_with(root), "{name:?}");
        }
    }
    // An absolute display is kept as is.
    let env = jetty_env(
        root,
        Some(OsStr::new("/run/user/1000/wl-7")),
        Some(OsStr::new("/elsewhere")),
    );
    assert_eq!(
        env_value(&env, "WAYLAND_DISPLAY"),
        Some(PathBuf::from("/run/user/1000/wl-7"))
    );
    // A relative display with no runtime directory cannot be resolved:
    // leave it out rather than guess.
    let env = jetty_env(root, Some(OsStr::new("wayland-0")), None);
    assert_eq!(env_value(&env, "WAYLAND_DISPLAY"), None);
    let env = jetty_env(root, None, Some(OsStr::new("/run/user/1000")));
    assert_eq!(env_value(&env, "WAYLAND_DISPLAY"), None);
}

#[test]
fn jetty_client_line_is_maximized() {
    let client = Path::new("/r/jetty");
    assert_eq!(
        strings(&jetty_client_line(client, true)),
        ["/r/jetty", "--maximized"]
    );
    assert_eq!(strings(&jetty_client_line(client, false)), ["/r/jetty"]);
    for max in [true, false] {
        assert!(!strings(&jetty_client_line(client, max)).contains(&"--foreground-server".into()));
    }
}

#[test]
fn jetty_preset_config_loads_as_the_probe_shell() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, jetty_config_toml()).unwrap();
    let loaded = jetty_config::load(&path, &jetty_config::Settings::default());
    // An unknown or invalid key loads as an error beside the other keys.
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    // The argument list, not its text: a renamed key makes Jetty fall back
    // to the login shell.
    let shell: Vec<String> = SHELL.iter().map(|arg| (*arg).to_owned()).collect();
    assert_eq!(loaded.settings.shell, Some(shell));
}

#[test]
fn a_failed_jetty_launch_names_its_log() {
    let dir = tempfile::tempdir().unwrap();
    let trace_dir = dir.path().join("trace");
    // The server binary does not exist: the spawn fails.
    let missing = Target::Jetty {
        server: dir.path().join("no-such-server"),
        client: dir.path().join("no-such-client"),
        trace_dir: trace_dir.clone(),
    };
    let launches = Launches::default();
    let err = missing.spawn(&launches, false).err().unwrap();
    let text = chain(&err);
    assert!(text.contains("starting jetty-server"), "{text}");
    assert!(text.contains(trace_dir.to_str().unwrap()), "{text}");
    assert!(text.contains("jetty-"), "{text}");
    assert!(text.contains(".log"), "{text}");
    // The server exits at once and never listens.
    let exits = Target::Jetty {
        server: PathBuf::from("/bin/true"),
        client: dir.path().join("no-such-client"),
        trace_dir: trace_dir.clone(),
    };
    let text = chain(&exits.spawn(&launches, false).err().unwrap());
    assert!(text.contains(trace_dir.to_str().unwrap()), "{text}");
}

#[test]
fn a_failed_jetty_launch_reports_a_failed_log_copy() {
    let dir = tempfile::tempdir().unwrap();
    let trace_dir = dir.path().join("trace");
    // Launch 2's log path is a directory, so copying the logs there fails.
    std::fs::create_dir_all(trace_dir.join("jetty-2.log")).unwrap();
    let target = Target::Jetty {
        server: dir.path().join("no-such-server"),
        client: dir.path().join("no-such-client"),
        trace_dir: trace_dir.clone(),
    };
    let launches = Launches::default();
    launches.jetty.set(1);
    let err = target.spawn(&launches, false).err().unwrap();
    let text = chain(&err);
    assert!(text.contains("starting jetty-server"), "{text}");
    assert!(text.contains("copying the Jetty logs"), "{text}");
    assert!(
        matches!(&err, TargetError::JettyLaunch { copy: Some(_), .. }),
        "{err:?}"
    );
}

#[test]
fn jetty_server_line_runs_in_the_foreground() {
    assert_eq!(
        strings(&jetty_server_line(Path::new("/r/jetty-server"))),
        ["/r/jetty-server", "--foreground"]
    );
}

#[test]
fn prepare_jetty_root_makes_a_private_runtime_dir_and_the_settings_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Open to others before the call, whatever the umask: the call must
    // close it.
    std::fs::create_dir(root.join("run")).unwrap();
    std::fs::set_permissions(root.join("run"), std::fs::Permissions::from_mode(0o755)).unwrap();
    prepare_jetty_root(root).unwrap();
    let mode = std::fs::metadata(root.join("run"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700, "{mode:o}");
    assert!(root.join("state").is_dir());
    assert_eq!(
        std::fs::read_to_string(root.join("cfg/jetty/config.toml")).unwrap(),
        jetty_config_toml()
    );
    // A plain file where the runtime directory goes cannot be prepared.
    let blocked = tempfile::tempdir().unwrap();
    std::fs::write(blocked.path().join("run"), "").unwrap();
    let err = prepare_jetty_root(blocked.path()).unwrap_err();
    assert!(
        matches!(&err, TargetError::Io { context, .. } if *context == "preparing Jetty's private directory"),
        "{err:?}"
    );
}

#[test]
fn a_failed_sample_write_names_the_probe_log() {
    let dir = tempfile::tempdir().unwrap();
    let sample_log = dir.path().join("missing/probe-1.log");
    let trace = Trace {
        logs: Vec::new(),
        copy_to: dir.path().join("jetty-1.log"),
        sample_log: sample_log.clone(),
        private_root: tempfile::TempDir::new().unwrap(),
    };
    let samples = [SampleTimes {
        injected: 100,
        seen: Some(250),
    }];
    let err = trace.record(&samples).unwrap_err();
    assert!(
        matches!(&err, TargetError::SampleLog { path, .. } if *path == sample_log),
        "{err:?}"
    );
}

#[test]
fn finishing_a_trace_copies_the_logs_before_the_private_root_goes() {
    let dir = tempfile::tempdir().unwrap();
    let private_root = tempfile::TempDir::new().unwrap();
    let root = private_root.path().to_path_buf();
    let [server, client] = JETTY_LOGS.map(|name| root.join(name));
    std::fs::write(&server, "server line\n").unwrap();
    std::fs::write(&client, "client line\n").unwrap();
    let copy_to = dir.path().join("trace/jetty-1.log");
    let trace = Trace {
        logs: vec![server, client],
        copy_to: copy_to.clone(),
        sample_log: dir.path().join("trace/probe-1.log"),
        private_root,
    };
    trace.finish().unwrap();
    assert_eq!(
        std::fs::read_to_string(&copy_to).unwrap(),
        "server line\nclient line\n"
    );
    assert!(!root.exists(), "{}", root.display());
    // A failed copy still removes the root.
    let blocker = dir.path().join("a-file");
    std::fs::write(&blocker, "").unwrap();
    let private_root = tempfile::TempDir::new().unwrap();
    let root = private_root.path().to_path_buf();
    let trace = Trace {
        logs: Vec::new(),
        copy_to: blocker.join("jetty-2.log"),
        sample_log: dir.path().join("trace/probe-2.log"),
        private_root,
    };
    let err = trace.finish().unwrap_err();
    assert!(matches!(&err, TargetError::CopyLogs { .. }), "{err:?}");
    assert!(!root.exists(), "{}", root.display());
}
