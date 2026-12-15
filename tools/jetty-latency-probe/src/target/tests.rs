use super::*;

#[test]
fn preset_names() {
    let root = tempfile::tempdir().unwrap();
    assert!(Target::preset("alacritty", root.path()).is_some());
    assert!(Target::preset("spike", root.path()).is_some());
    assert!(Target::preset("nope", root.path()).is_none());
}

#[test]
fn alacritty_preset_prefers_bundled_binary() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        Target::preset("alacritty", root.path()),
        Some(Target::Alacritty {
            bin: PathBuf::from("alacritty")
        })
    );
    let bundled = root.path().join(BUNDLED_ALACRITTY);
    std::fs::create_dir_all(bundled.parent().unwrap()).unwrap();
    std::fs::write(&bundled, b"").unwrap();
    assert_eq!(
        Target::preset("alacritty", root.path()),
        Some(Target::Alacritty { bin: bundled })
    );
}

#[test]
fn explicit_alacritty_path_overrides_the_preset() {
    let root = tempfile::tempdir().unwrap();
    let pinned = Path::new("/pinned/alacritty");
    let preset = Target::preset("alacritty", root.path()).unwrap();
    assert_eq!(
        preset.clone().with_alacritty(Some(pinned)),
        Target::Alacritty {
            bin: pinned.to_path_buf()
        }
    );
    assert_eq!(preset.clone().with_alacritty(None), preset);
    let spike = Target::preset("spike", Path::new("/repo")).unwrap();
    assert_eq!(spike.clone().with_alacritty(Some(pinned)), spike);
}

#[test]
fn spike_preset_points_at_release_binaries() {
    let root = Path::new("/repo");
    assert_eq!(
        Target::preset("spike", root),
        Some(Target::Spike {
            server: root.join("spike/target/release/spike-server"),
            client: root.join("spike/target/release/spike_client"),
        })
    );
}

#[test]
fn jetty_preset_resolves_release_binaries() {
    let root = Path::new("/repo");
    let target = Target::preset("jetty", root).unwrap();
    assert_eq!(
        target,
        Target::Jetty {
            server: root.join("target/release/jetty-server"),
            client: root.join("target/release/jetty"),
            trace_dir: root.join("target/gate/latency-trace"),
        }
    );
    assert_eq!(target.label(), "jetty");
    assert!(PRESETS.contains(&"jetty"));
}

#[test]
fn jetty_check_names_the_build_command() {
    let target = Target::Jetty {
        server: PathBuf::from("/nonexistent/jetty-server"),
        client: PathBuf::from("/nonexistent/jetty"),
        trace_dir: PathBuf::from("/nonexistent/trace"),
    };
    let err = target.check().unwrap_err();
    assert!(matches!(err, TargetError::JettyNotFound { .. }), "{err:?}");
    assert!(err.to_string().contains("build_release_apps"), "{err}");
}

#[test]
fn parse_takes_presets_and_prefixed_commands() {
    let root = Path::new("/repo");
    assert!(matches!(
        Target::parse("spike", root),
        Ok(Target::Spike { .. })
    ));
    assert_eq!(
        Target::parse("cmd:foot -o x=y", root).unwrap(),
        Target::Command("foot -o x=y".into())
    );
    // A prefixed name is a command, never the preset of the same name.
    assert_eq!(
        Target::parse("cmd:alacritty", root).unwrap(),
        Target::Command("alacritty".into())
    );
    for spec in ["alacrity", "Spike", "cmd:", "cmd:  ", ""] {
        let err = Target::parse(spec, root).unwrap_err();
        assert!(
            matches!(&err, TargetError::UnknownTarget { spec: s } if s == spec),
            "{spec:?}: {err:?}"
        );
    }
}

#[test]
fn only_alacritty_identifies_its_binary() {
    let root = Path::new("/repo");
    assert_eq!(Target::parse("spike", root).unwrap().identify(), None);
    assert_eq!(Target::parse("cmd:foot", root).unwrap().identify(), None);
    let missing = Target::Alacritty {
        bin: PathBuf::from("/nonexistent/alacritty"),
    };
    assert_eq!(
        missing.identify().as_deref(),
        Some("alacritty binary: /nonexistent/alacritty (not found)")
    );
}
