//! What the window keeps of the settings file's thread: the holds on a reload.

use jetty_config::{SettingChange, TabPosition, TabStyle};

use super::*;

#[test]
fn a_pending_save_holds_the_reloaded_value_back() {
    let old = Settings::default();
    let mut new = old.clone();
    new.font.size_px += 3.0;
    new.tabs.style = TabStyle::Wrap;
    let held = hold_pending(new.clone(), &old, |s| {
        s == PendingSetting::FontSize || s == PendingSetting::TabStyle
    });
    assert_eq!(held, old);
    // Nothing pending: a hand edit applies.
    assert_eq!(hold_pending(new.clone(), &old, |_| false), new);
    // Each setting is held on its own.
    let held = hold_pending(new.clone(), &old, |s| s == PendingSetting::FontSize);
    assert_eq!(held.font.size_px, old.font.size_px);
    assert_eq!(held.tabs.style, TabStyle::Wrap);
}

#[test]
fn a_pending_position_save_holds_the_reloaded_value_back() {
    let old = Settings::default();
    let mut new = old.clone();
    new.tabs.position = TabPosition::Bottom;
    let held = hold_pending(new.clone(), &old, |s| s == PendingSetting::TabPosition);
    assert_eq!(held.tabs.position, TabPosition::Top);
    // Nothing pending: a hand edit applies.
    assert_eq!(hold_pending(new.clone(), &old, |_| false), new);
    // The style's pending flag does not hold the position.
    let held = hold_pending(new, &old, |s| s == PendingSetting::TabStyle);
    assert_eq!(held.tabs.position, TabPosition::Bottom);
}

#[test]
fn a_pending_panel_choice_holds_the_reloaded_value_back() {
    // The user opened an agent's panel; a reload of the file from before
    // the write must not close it again.
    let mut old = Settings::default();
    old.activity_panel.open_for_agents = true;
    let mut new = old.clone();
    new.activity_panel.open_for_agents = false;
    let held = hold_pending(new.clone(), &old, |s| {
        s == PendingSetting::ActivityPanelOpen
    });
    assert!(held.activity_panel.open_for_agents);
    assert!(
        !hold_pending(new, &old, |_| false)
            .activity_panel
            .open_for_agents
    );
}

#[test]
fn a_pending_panel_width_holds_the_reloaded_value_back() {
    let mut old = Settings::default();
    old.activity_panel.width_px = 360.0;
    let mut new = old.clone();
    new.activity_panel.width_px = 500.0;
    let held = hold_pending(new.clone(), &old, |s| {
        s == PendingSetting::ActivityPanelWidth
    });
    assert_eq!(held.activity_panel.width_px, 360.0);
    let held = hold_pending(new, &old, |_| false);
    assert_eq!(held.activity_panel.width_px, 500.0);
}

#[test]
fn a_panel_drag_holds_the_width_even_with_nothing_queued() {
    let w = PendingSetting::ActivityPanelWidth;
    assert!(held_during_drag(w, false, true));
    assert!(!held_during_drag(w, false, false));
    assert!(held_during_drag(w, true, false));
    assert!(!held_during_drag(PendingSetting::FontSize, false, true));
}

#[test]
fn each_pending_setting_is_counted_under_the_key_its_save_carries() {
    for (s, change) in [
        (PendingSetting::FontSize, SettingChange::FontSize(15.0)),
        (
            PendingSetting::TabStyle,
            SettingChange::TabStyle(TabStyle::Wrap),
        ),
        (
            PendingSetting::TabPosition,
            SettingChange::TabPosition(TabPosition::Bottom),
        ),
        (
            PendingSetting::ActivityPanelWidth,
            SettingChange::ActivityPanelWidth(400.0),
        ),
        (
            PendingSetting::ActivityPanelOpen,
            SettingChange::ActivityPanelOpen(true),
        ),
    ] {
        assert_eq!(s.key(), change.edit().key, "{s:?}");
    }
}
