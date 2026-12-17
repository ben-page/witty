//! What the pages read from the draft: built once per change, so a settled frame copies no
//! settings, and built again by a reload.

use witty_config::{Chord, bindings, set_action_chord};
use witty_platform::conformance::allocations;

use super::*;
use crate::settings_dialog::profiles::shortcuts_shown;
use crate::test_frame::settled_costs;

/// [`base`] with the first `n` actions each on a chord of its own, none of them a profile's.
fn rebound(n: usize) -> Settings {
    let mut s = base();
    for (&action, key) in Action::ALL.iter().zip('a'..='z').take(n) {
        let mut chord = Chord::default();
        (chord.ctrl, chord.alt, chord.shift) = (true, true, true);
        chord.key = key.to_string();
        set_action_chord(&mut s.keys, action, Some(&chord));
    }
    assert_eq!(s.keys.0.len(), n, "each an override");
    assert!(bindings(&s.keys).is_ok(), "[keys] resolves");
    assert_eq!(shortcuts_shown(&s), shortcuts_shown(&base()));
    s
}

/// [`base`] with a `shell` of `n` words.
fn shell_of(n: usize) -> Settings {
    let mut s = base();
    s.shell = Some(vec!["word".to_owned(); n]);
    s
}

/// What a settled frame allocates with the dialog over `settings` on `page`, with the page of the
/// profile `open` when given.
fn frame_cost(settings: Settings, page: Category, open: Option<&str>) -> u64 {
    let mut app = profiles_app(settings);
    the_dialog(&mut app).category = page;
    if let Some(name) = open {
        open_page(&mut app, name);
    }
    for _ in 0..4 {
        frame(&mut app);
    }
    let [cost] = settled_costs(|| [allocations(|| app.show_dialog(big(), 1, Vec::new())).1]);
    cost
}

/// In debug builds egui shares its map of widget names across all contexts. Another
/// test's frames can evict entries between samples, making our frame allocate again.
/// Run just this comparison in a fresh process, with the same allocation counter.
fn isolated(check: impl FnOnce()) {
    const CHILD: &str = "WITTY_SETTINGS_FRAME_CHILD";
    if std::env::var_os(CHILD).is_some() {
        check();
        return;
    }
    let thread = std::thread::current();
    let test = thread
        .name()
        .expect("the test harness names each test thread");
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "expected one successful run of {test}, got {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_frame_does_not_copy_the_settings() {
    isolated(|| {
        // The list's frame, then a profile's page's.
        let costs =
            |n| [None, Some("Notes")].map(|open| frame_cost(rebound(n), Category::Profiles, open));
        assert_eq!(costs(20), costs(0));
    });
}

#[test]
fn a_frame_of_the_shortcuts_page_does_not_copy_the_settings() {
    isolated(|| {
        let cost = |n| frame_cost(shell_of(n), Category::Shortcuts, None);
        assert_eq!(cost(20), cost(1));
    });
}

#[test]
fn a_reload_rebuilds_the_snapshot() {
    let mut moved = base();
    moved.profiles[1].shortcut = Some("ctrl+shift+j".into());
    let mut renamed = moved.clone();
    renamed.profiles[1].name = "Journal".into();
    // The page of a profile the file renamed closes: the list shows it.
    for (new, name, open, stays) in [
        (&renamed, "Journal", false, false),
        (&renamed, "Journal", true, false),
        (&moved, "Notes", true, true),
    ] {
        let mut app = profiles_app(base());
        if open {
            open_page(&mut app, "Notes");
            frame(&mut app);
            // To the Shortcut row.
            scroll(&mut app, TO_END);
        }
        let out = frame(&mut app);
        assert!(in_pane(&app, &out, "Notes") && in_pane(&app, &out, "Ctrl+Shift+K"));
        app.on_settings_loaded(new.clone(), &[]);
        let out = app.show_dialog(big(), 1, Vec::new());
        assert_eq!(in_pane(&app, &out, BACK), stays, "{name}: a page");
        for (shown, want) in [
            (name, true),
            ("Ctrl+Shift+J", true),
            ("Notes", name == "Notes"),
            ("Ctrl+Shift+K", false),
        ] {
            assert_eq!(
                in_pane(&app, &out, shown),
                want,
                "{name}, {open}: {shown:?}"
            );
        }
    }
}
