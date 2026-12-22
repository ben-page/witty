use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use witty_core::{TabId, TerminalId, WorkspaceId};

#[test]
fn the_json_layout_store_meets_the_store_contract() {
    use witty_core::conformance::{Retention, layout_store_conformance};
    let mut dirs = Vec::new();
    layout_store_conformance(
        || {
            let dir = tempfile::tempdir().unwrap();
            let store = JsonLayoutStore::new(dir.path());
            dirs.push(dir);
            store
        },
        Retention::Keeps,
    );
}

fn term(cwd: &str) -> SavedTerminal {
    SavedTerminal {
        cwd: Some(cwd.into()),
        title: format!("t {cwd}"),
        ..SavedTerminal::default()
    }
}

pub(super) fn sample() -> SavedLayout {
    let agent = SavedTerminal {
        profile: Some("Claude Code here".into()),
        command: vec!["claude".into()],
        agent: Some(SavedAgent {
            adapter: AdapterId::new("claude-code").unwrap(),
            session: Some(AgentSessionId::new("s-1").unwrap()),
        }),
        ..term("/w/agent")
    };
    let busy = SavedTerminal {
        running: Some("npm run dev".into()),
        held: Some("make watch".into()),
        ..term("/w/web")
    };
    SavedLayout {
        workspaces: vec![
            SavedWorkspace {
                id: None,
                name: "brave-otter".into(),
                renamed: false,
                directory: None,
                repo: None,
                tabs: vec![SavedTab {
                    layers: Vec::new(),
                    id: None,
                    content: witty_core::TabContent::Terminals {
                        layout: SavedPane::Leaf(term("/home")),
                        focused: 0,
                    },
                    custom_title: None,
                }],
                active_tab: 0,
                scratch: None,
                shown: false,
            },
            SavedWorkspace {
                id: None,
                name: "witty".into(),
                renamed: true,
                directory: Some("/w".into()),
                repo: Some(RepoId::new("/w/.git".into())),
                tabs: vec![
                    SavedTab {
                        layers: Vec::new(),
                        id: None,
                        content: witty_core::TabContent::Terminals {
                            layout: SavedPane::Split {
                                dir: SplitDir::Right,
                                ratio: 0.3,
                                a: Box::new(SavedPane::Leaf(agent)),
                                b: Box::new(SavedPane::Split {
                                    dir: SplitDir::Down,
                                    ratio: 0.6,
                                    a: Box::new(SavedPane::Leaf(busy)),
                                    b: Box::new(SavedPane::Leaf(term("/w"))),
                                }),
                            },
                            focused: 2,
                        },
                        custom_title: Some("servers".into()),
                    },
                    SavedTab {
                        layers: Vec::new(),
                        id: None,
                        content: witty_core::TabContent::Terminals {
                            layout: SavedPane::Leaf(term("/w/docs")),
                            focused: 0,
                        },
                        custom_title: None,
                    },
                ],
                active_tab: 1,
                scratch: Some(term("/tmp")),
                shown: false,
            },
        ],
    }
}

#[test]
fn layouts_round_trip_privately() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonLayoutStore::new(dir.path());
    store.save(&sample()).unwrap();
    assert_eq!(store.load().unwrap(), sample());
    let mode = fs::metadata(dir.path().join("layouts.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn an_empty_layout_round_trips_and_a_missing_file_loads_empty() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonLayoutStore::new(dir.path());
    assert_eq!(store.load().unwrap(), SavedLayout::default());
    store.save(&sample()).unwrap();
    store.save(&SavedLayout::default()).unwrap();
    assert_eq!(store.load().unwrap(), SavedLayout::default());
}

#[test]
fn the_file_is_versioned_and_holds_no_screen_contents() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonLayoutStore::new(dir.path());
    store.save(&sample()).unwrap();
    let v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("layouts.json")).unwrap())
            .unwrap();
    assert_eq!(v["version"], 6);
    let tab = &v["workspaces"][1]["tabs"][0];
    assert_eq!(tab["tree"]["split"]["dir"], "right");
    let leaf = &tab["tree"]["split"]["a"]["leaf"];
    let mut keys: Vec<&str> = leaf
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["agent", "command", "cwd", "profile", "title"]);
}

#[test]
fn a_failed_save_leaves_the_previous_layouts_whole() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonLayoutStore::new(dir.path());
    store.save(&sample()).unwrap();
    // The save cannot read the file it replaces (it checks the version on disk first), so it fails: the previous
    // layouts stay, and no temp file is left. (A save failing while it writes leaves its temp file behind it, never
    // a torn `layouts.json`: `atomic` writes beside the file and renames.)
    let file = dir.path().join("layouts.json");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    let failed = store.save(&SavedLayout::default());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(failed, Err(StoreError::Io { .. })), "{failed:?}");
    assert_eq!(store.load().unwrap(), sample());
    let names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["layouts.json"]);
}

#[test]
fn a_corrupt_file_is_moved_aside() {
    for content in [
        "{ not json",
        r#"{"workspaces": []}"#,
        r#"{"version": 1, "workspaces": 3}"#,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layouts.json");
        fs::write(&file, content).unwrap();
        let store = JsonLayoutStore::new(dir.path());
        assert!(
            matches!(store.load(), Err(StoreError::Corrupt(_))),
            "{content}"
        );
        assert!(!file.exists());
        let kept = fs::read_dir(dir.path())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("layouts.json.corrupt-")
            })
            .count();
        assert_eq!(kept, 1);
        assert_eq!(store.load().unwrap(), SavedLayout::default());
    }
}

#[test]
fn what_core_or_the_wire_would_refuse_is_dropped_on_load_keeping_the_terminal() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("layouts.json"),
        format!(
            r#"{{"version":1,"workspaces":[{{"name":"w","tabs":[{{"tree":{{"leaf":{{
                "cwd":"/ok","title":"{long}","profile":"a\u0000b","running":"rm\u001b[2J",
                "held":"{toolong}","agent":{{"adapter":"Not Valid","session":"s"}}
            }}}}}}]}}]}}"#,
            long = "t".repeat(300),
            toolong = "a".repeat(witty_core::MAX_COMMAND_LEN + 1),
        ),
    )
    .unwrap();
    let loaded = JsonLayoutStore::new(dir.path()).load().unwrap();
    let SavedPane::Leaf(t) = loaded.workspaces[0].tabs[0].tree().unwrap() else {
        panic!("a leaf");
    };
    assert_eq!(t.cwd.as_deref(), Some("/ok"));
    assert_eq!(t.title.chars().count(), MAX_PROFILE_NAME);
    assert_eq!(t.profile, None);
    assert_eq!(t.running, None);
    assert_eq!(t.held, None);
    assert_eq!(t.agent, None);
}

#[test]
fn a_ratio_json_cannot_hold_is_saved_as_an_even_split() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonLayoutStore::new(dir.path());
    let mut layout = sample();
    if let SavedPane::Split { ratio, .. } = layout.workspaces[1].tabs[0].tree_mut().unwrap() {
        *ratio = f32::NAN;
    }
    store.save(&layout).unwrap();
    let restored = store.load().unwrap();
    let SavedPane::Split { ratio, .. } = restored.workspaces[1].tabs[0].tree().unwrap() else {
        panic!("a split");
    };
    assert!((ratio - 0.5).abs() < f32::EPSILON);
}

/// `sample()` with an id on every terminal: the leaves in order from 11, the scratch 99.
fn with_ids() -> SavedLayout {
    fn number(p: &mut SavedPane, next: &mut u64) {
        match p {
            SavedPane::Leaf(t) => {
                t.id = Some(TerminalId::from(*next));
                *next += 1;
            }
            SavedPane::Split { a, b, .. } => {
                number(a, next);
                number(b, next);
            }
        }
    }
    let mut layout = sample();
    let mut next = 11;
    for (i, wk) in (7..).zip(&mut layout.workspaces) {
        wk.id = Some(WorkspaceId::from(i));
        for (j, t) in (8 * i..).zip(&mut wk.tabs) {
            t.id = Some(TabId::from(j));
            number(t.tree_mut().unwrap(), &mut next);
        }
    }
    layout.workspaces[0].scratch = Some(SavedTerminal {
        id: Some(TerminalId::from(99)),
        ..term("/s")
    });
    layout
}

#[test]
fn ids_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonLayoutStore::new(dir.path());
    store.save(&with_ids()).unwrap();
    assert_eq!(store.load().unwrap(), with_ids());
    let v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("layouts.json")).unwrap())
            .unwrap();
    assert_eq!(v["workspaces"][0]["tabs"][0]["tree"]["leaf"]["id"], 11);
    assert_eq!(v["workspaces"][0]["scratch"]["id"], 99);
}

#[test]
fn a_version_1_layout_migrates_with_no_ids() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layouts.json");
    fs::write(
        &file,
        r#"{"version":1,"workspaces":[{"name":"w","renamed":true,"tabs":[{"tree":{"split":{
            "dir":"down","ratio":0.25,
            "a":{"leaf":{"cwd":"/a","title":"a","command":["htop"]}},
            "b":{"leaf":{"cwd":"/b","title":"b","held":"make"}}
        }},"focused":1}],"active_tab":0,"scratch":{"cwd":"/s","title":"s"}}]}"#,
    )
    .unwrap();
    let store = JsonLayoutStore::new(dir.path());
    let loaded = store.load().unwrap();
    let wk = &loaded.workspaces[0];
    assert_eq!((wk.name.as_str(), wk.renamed), ("w", true));
    let leaves = wk.tabs[0].terminals();
    let got: Vec<(Option<TerminalId>, Option<&str>)> =
        leaves.iter().map(|t| (t.id, t.cwd.as_deref())).collect();
    assert_eq!(got, [(None, Some("/a")), (None, Some("/b"))]);
    assert_eq!(leaves[0].command, ["htop"]);
    assert_eq!(leaves[1].held.as_deref(), Some("make"));
    assert_eq!(wk.scratch.as_ref().map(|s| s.id), Some(None));
    // Saved again, it is the current version.
    store.save(&loaded).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(v["version"], 6);
    assert_eq!(store.load().unwrap(), loaded);
}

#[test]
fn an_id_out_of_range_is_dropped_keeping_the_terminal() {
    for id in [0, witty_core::ID_LIMIT, u64::MAX] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("layouts.json"),
            format!(
                r#"{{"version":2,"workspaces":[{{"name":"w","tabs":[{{"tree":{{"leaf":{{"id":{id},"cwd":"/ok"}}}}}}]}}]}}"#
            ),
        )
        .unwrap();
        let loaded = JsonLayoutStore::new(dir.path()).load().unwrap();
        let SavedPane::Leaf(t) = loaded.workspaces[0].tabs[0].tree().unwrap() else {
            panic!("a leaf");
        };
        assert_eq!((t.id, t.cwd.as_deref()), (None, Some("/ok")), "{id}");
    }
}

#[test]
fn workspace_and_tab_ids_out_of_range_are_dropped_keeping_the_workspace() {
    for id in [0, witty_core::ID_LIMIT, u64::MAX] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("layouts.json"),
            format!(
                r#"{{"version":4,"workspaces":[{{"id":{id},"name":"w","tabs":[{{"id":{id},"tree":{{"leaf":{{"cwd":"/ok"}}}}}}]}}]}}"#
            ),
        )
        .unwrap();
        let loaded = JsonLayoutStore::new(dir.path()).load().unwrap();
        assert_eq!(loaded.workspaces.len(), 1, "{id}");
        let wk = &loaded.workspaces[0];
        assert_eq!((wk.id, wk.name.as_str()), (None, "w"), "{id}");
        assert_eq!(wk.tabs.len(), 1, "{id}");
        assert_eq!(wk.tabs[0].id, None, "{id}");
        assert_eq!(wk.tabs[0].terminals()[0].cwd.as_deref(), Some("/ok"));
    }
}

#[test]
fn a_previous_version_layout_migrates_without_ids() {
    let v2 = br#"{"version":2,"workspaces":[{"name":"w","tabs":[{"tree":{"leaf":{"id":11,"cwd":"/a"}}}]}]}"#;
    let loaded = decode_layout(v2).unwrap();
    let wk = &loaded.workspaces[0];
    assert_eq!(wk.id, None);
    assert_eq!(wk.tabs[0].id, None);
    assert_eq!(wk.tabs[0].terminals()[0].id, Some(TerminalId::from(11)));
    // A version 1 layout the same, with no terminal id either.
    let v1 =
        br#"{"version":1,"workspaces":[{"name":"w","tabs":[{"tree":{"leaf":{"cwd":"/a"}}}]}]}"#;
    let loaded = decode_layout(v1).unwrap();
    assert_eq!(loaded.workspaces[0].tabs[0].id, None);
    assert_eq!(loaded.workspaces[0].tabs[0].terminals()[0].id, None);
}

#[test]
fn decode_refuses_a_newer_version() {
    let newer = br#"{"version":7,"workspaces":[]}"#;
    assert!(matches!(
        decode_layout(newer),
        Err(StoreError::Newer {
            found: 7,
            supported: 6,
            ..
        })
    ));
    // A log line names what was refused as the saved layout.
    let why = decode_layout(newer).unwrap_err().to_string();
    assert!(
        why.starts_with("the saved layout is store version 7"),
        "{why}"
    );
    assert!(matches!(
        decode_layout(b"not json"),
        Err(StoreError::Corrupt(_))
    ));
}

#[test]
fn encode_then_decode_is_identity() {
    let layout = with_ids();
    assert_eq!(decode_layout(&encode_layout(&layout)).unwrap(), layout);
    let v: serde_json::Value = serde_json::from_slice(&encode_layout(&layout)).unwrap();
    assert_eq!(v["version"], 6);
    assert_eq!(v["workspaces"][0]["id"], 7);
    assert_eq!(v["workspaces"][0]["tabs"][0]["id"], 56);
}

/// The codec port is `encode_layout` and `decode_layout`: it round-trips, and tells a newer layout from bytes that
/// are not one (an upgrade's fallback steps 1 and 2).
#[test]
fn the_layout_codec_round_trips_and_tells_newer_from_corrupt() {
    let codec = JsonLayoutCodec;
    let layout = with_ids();
    assert_eq!(codec.encode(&layout), encode_layout(&layout));
    assert_eq!(codec.decode(&codec.encode(&layout)), Ok(layout));
    assert_eq!(
        codec.decode(br#"{"version":7,"workspaces":[]}"#),
        Err(LayoutDecodeError::Newer {
            found: 7,
            supported: 6
        })
    );
    assert!(matches!(
        codec.decode(b"not json"),
        Err(LayoutDecodeError::Corrupt(_))
    ));
}

#[test]
fn shown_round_trips() {
    let mut layout = with_ids();
    layout.workspaces[0].shown = true;
    let back = decode_layout(&encode_layout(&layout)).unwrap();
    assert_eq!(back, layout);
    assert!(back.workspaces[0].shown);
    let v: serde_json::Value = serde_json::from_slice(&encode_layout(&layout)).unwrap();
    assert_eq!(v["version"], 6);
}

#[test]
fn a_previous_version_layout_migrates_with_nothing_shown() {
    let v3 = br#"{"version":3,"workspaces":[{"id":5,"name":"w","tabs":[{"id":6,"tree":{"leaf":{"id":7,"cwd":"/a"}}}]}]}"#;
    let layout = decode_layout(v3).unwrap();
    assert_eq!(layout.workspaces.len(), 1);
    assert!(!layout.workspaces[0].shown);
    assert_eq!(layout.workspaces[0].id, Some(WorkspaceId::from(5)));
}

#[test]
fn git_tabs_round_trip_without_terminal_ids_and_previous_layouts_stay_terminal_tabs() {
    let old = br#"{"version":4,"workspaces":[{"name":"harbor","tabs":[{"id":7,"tree":{"leaf":{"id":9}}}]}]}"#;
    let mut layout = decode_layout(old).unwrap();
    let wk = &mut layout.workspaces[0];
    assert_eq!(wk.tabs[0].terminals()[0].id, Some(TerminalId::from(9)));
    for (folder, page) in [
        (None, witty_core::GitPage::History),
        (Some("/repo/linked".into()), witty_core::GitPage::Browser),
    ] {
        let tab = SavedTab {
            layers: Vec::new(),
            id: None,
            content: witty_core::TabContent::Git(witty_core::GitTab {
                source: None,
                folder,
                page,
            }),
            custom_title: Some("Changes".into()),
        };
        wk.tabs.push(tab);
    }
    wk.active_tab = 2;
    let bytes = encode_layout(&layout);
    assert_eq!(decode_layout(&bytes).unwrap(), layout);
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["version"], 6);
    assert!(v["workspaces"][0]["tabs"][2].get("tree").is_none());
}

#[test]
fn layers_round_trip_with_the_layout_and_default_to_tiles_in_v5() {
    let mut layout = sample();
    let tab = &mut layout.workspaces[0].tabs[0];
    tab.layers.push((
        0,
        witty_core::PaneLayer::Float {
            pinned: true,
            order: 1,
        },
    ));
    assert_eq!(decode_layout(&encode_layout(&layout)).unwrap(), layout);
    let before = decode_layout(
        br#"{"version":5,"workspaces":[{"name":"w","tabs":[{"tree":{"leaf":{"cwd":"/work"}}}]}]}"#,
    )
    .unwrap();
    assert_eq!(before.workspaces[0].tabs[0].layers, []);
}
