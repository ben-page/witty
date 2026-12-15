//! ↺ on the Shortcuts page for the two actions the page's other tests do not
//! reach: one with no default chord (↺ unbinds it) and one whose default chord
//! a profile holds (↺ asks Replace).

use jetty_config::{Action, ShortcutOwner, parse_chord};

use super::*;
use crate::settings_dialog::shortcuts::{default_chord, owner_name};

/// The reset button's text.
const RESET: &str = "↺";

/// What `text` loads to; it must load clean.
fn loaded(text: &str) -> Settings {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    std::fs::write(&path, text).expect("write the fixture");
    let l = jetty_config::load(&path, &Settings::default());
    assert!(l.errors.is_empty(), "{text}\n{:?}", l.errors);
    l.settings
}

/// An app with the Shortcuts page open over `settings`, filtered to `name`.
fn app_on(settings: Settings, name: &str) -> ClientApp {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(settings, |d| {
        d.category = Category::Shortcuts;
        name.clone_into(&mut d.shortcut_filter);
    })));
    app
}

/// Clicks the one ↺ the filtered page shows.
fn click_reset(app: &mut ClientApp) {
    let out = app.show_dialog(big(), 4, Vec::new());
    let resets: Vec<_> = texts(&out)
        .into_iter()
        .filter(|(t, _)| t == RESET)
        .collect();
    assert_eq!(resets.len(), 1, "one changed row shows ↺");
    click(app, big(), resets[0].1.center());
    app.show_dialog(big(), 1, Vec::new());
}

#[test]
fn reset_of_an_action_with_no_default_unbinds_it() {
    let a = Action::ALL
        .iter()
        .copied()
        .find(|a| default_chord(*a).is_none())
        .expect("an action is unbound by default");
    let name = owner_name(ShortcutOwner::Action(a), &Settings::default());
    let mut app = app_on(Settings::default(), &name);
    {
        let d = the_dialog(&mut app);
        let base = d.draft.base().clone();
        d.draft
            .shortcuts_mut()
            .set(&base, a, parse_chord("ctrl+alt+j").ok());
        assert!(d.draft.is_dirty(), "bound away from the default");
    }
    click_reset(&mut app);
    let d = the_dialog(&mut app);
    assert!(!d.draft.is_dirty(), "↺ unbound it, back to the file's");
    assert!(d.open_question().is_none(), "nothing to ask");
}

#[test]
fn reset_to_a_default_a_profile_holds_asks_replace() {
    let settings = loaded(
        "[keys]\nnew_tab = \"ctrl+alt+t\"\n\n[[profiles]]\nname = \"Notes\"\nshortcut = \"ctrl+shift+t\"\n",
    );
    let name = owner_name(ShortcutOwner::Action(Action::NewTab), &settings);
    let mut app = app_on(settings, &name);
    click_reset(&mut app);
    let d = the_dialog(&mut app);
    let q = d.open_question().cloned().expect("↺ asks");
    assert!(
        matches!(
            q,
            ShortcutQuestion::Replace {
                owner: ShortcutOwner::Action(Action::NewTab),
                taken: ShortcutOwner::Profile(_),
                ..
            }
        ),
        "{q:?}"
    );
    assert!(!d.draft.is_dirty(), "nothing changes before the answer");
}
