use super::*;

const NO_WINDOW: Conditions = Conditions {
    window_open: false,
    paused: false,
    markup: false,
};
const WINDOW: Conditions = Conditions {
    window_open: true,
    ..NO_WINDOW
};

/// A decision with no errors at start, past its first Overview (a window open).
fn ready() -> SettingsNotice {
    let mut n = SettingsNotice::new(&[]);
    assert_eq!(n.on_overview(WINDOW), vec![]);
    n
}

fn e(s: &str) -> SettingsError {
    SettingsError::of(None, s, s)
}

fn note(summary: &str, body: &str) -> NoticeAction {
    NoticeAction::Show(Notification {
        workspace: String::new(),
        summary: summary.to_owned(),
        body: body.to_owned(),
        urgency: 1,
        expiry: Expiry::ServiceDefault,
    })
}

#[test]
fn a_reload_with_errors_and_no_window_shows_one_notice() {
    let mut n = ready();
    assert_eq!(
        n.on_reload(&[e("a")], NO_WINDOW),
        vec![note("config.toml has an error", "a")]
    );
}

#[test]
fn two_errors_name_the_count_and_show_the_first() {
    let mut n = ready();
    assert_eq!(
        n.on_reload(&[e("a"), e("b")], NO_WINDOW),
        vec![note("config.toml has 2 errors", "a")]
    );
}

#[test]
fn the_same_errors_are_announced_once() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    assert!(n.shown(7));
    assert_eq!(n.on_reload(&[e("a")], NO_WINDOW), vec![]);
}

#[test]
fn a_moved_error_is_not_announced_again() {
    let mut n = ready();
    let at =
        |line: usize| SettingsError::of(Some("font"), "too big", &format!("{line}:11: too big"));
    assert_eq!(
        n.on_reload(&[at(2)], NO_WINDOW),
        vec![note("config.toml has an error", "2:11: too big")]
    );
    assert!(n.shown(7));
    // A line added above it: the same error at another place.
    assert_eq!(n.on_reload(&[at(3)], NO_WINDOW), vec![]);
    // Errors that trade places are the same set.
    let other = SettingsError::of(Some("window"), "bad", "9:1: bad");
    n.on_reload(&[at(3), other.clone()], NO_WINDOW);
    assert!(n.shown(8));
    assert_eq!(n.on_reload(&[other, at(4)], NO_WINDOW), vec![]);
    // Another message under the same key is another error.
    let worse = SettingsError::of(Some("font"), "too small", "4:11: too small");
    assert_eq!(
        n.on_reload(&[worse], NO_WINDOW),
        vec![
            NoticeAction::Close(8),
            note("config.toml has an error", "4:11: too small")
        ]
    );
}

#[test]
fn a_config_error_is_known_by_its_key_and_message_and_shown_without_its_path() {
    let placed = |line| ConfigError::Invalid {
        path: "/home/u/.config/witty/config.toml".into(),
        line,
        col: 11,
        key: Some("font".into()),
        message: "font.size_px is too big".into(),
    };
    let (here, lower) = (
        SettingsError::from(&placed(2)),
        SettingsError::from(&placed(4)),
    );
    assert_eq!(here.text(), "2:11: font.size_px is too big");
    assert_eq!(lower.text(), "4:11: font.size_px is too big");
    assert_eq!(here.identity(), lower.identity());
    // An error with no place in the file is known, and shown, by its whole text.
    let io = ConfigError::Io {
        path: "/c/config.toml".into(),
        source: std::io::Error::other("denied"),
    };
    let e = SettingsError::from(&io);
    assert_eq!(e.text(), "/c/config.toml: denied");
    assert_eq!(e.identity(), (None, "/c/config.toml: denied"));
}

#[test]
fn a_window_open_marks_the_errors_seen() {
    let mut n = ready();
    assert_eq!(n.on_reload(&[e("a")], WINDOW), vec![]);
    assert_eq!(n.on_reload(&[e("a")], NO_WINDOW), vec![]);
}

#[test]
fn a_clean_load_withdraws_even_with_a_window_open() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.shown(7);
    assert_eq!(n.on_reload(&[], WINDOW), vec![NoticeAction::Close(7)]);
    // A show in flight is doomed too, and `seen` is cleared.
    n.on_reload(&[e("a")], NO_WINDOW);
    assert_eq!(n.on_reload(&[], WINDOW), vec![]);
    assert!(!n.shown(8));
    assert_eq!(
        n.on_reload(&[e("a")], NO_WINDOW),
        vec![note("config.toml has an error", "a")]
    );
}

#[test]
fn start_errors_with_a_window_at_the_first_overview_are_seen() {
    let mut n = SettingsNotice::new(&[e("a")]);
    assert_eq!(n.on_reload(&[e("a")], NO_WINDOW), vec![], "held");
    assert_eq!(n.on_overview(WINDOW), vec![]);
    assert_eq!(n.on_reload(&[e("a")], NO_WINDOW), vec![]);
}

#[test]
fn start_errors_with_no_window_at_the_first_overview_are_announced() {
    let mut n = SettingsNotice::new(&[e("a")]);
    assert_eq!(
        n.on_overview(NO_WINDOW),
        vec![note("config.toml has an error", "a")]
    );
    assert!(n.shown(7));
    // Only the first Overview decides.
    assert_eq!(n.on_overview(NO_WINDOW), vec![]);
    assert_eq!(n.on_reload(&[e("a")], NO_WINDOW), vec![]);
}

#[test]
fn a_reload_before_the_first_overview_is_held_and_the_latest_decided() {
    let mut n = SettingsNotice::new(&[e("a")]);
    assert_eq!(n.on_reload(&[e("b")], NO_WINDOW), vec![]);
    assert_eq!(n.on_reload(&[e("c")], NO_WINDOW), vec![]);
    assert_eq!(
        n.on_overview(NO_WINDOW),
        vec![note("config.toml has an error", "c")]
    );
    // A clean reload held: nothing to announce at the first Overview.
    let mut n = SettingsNotice::new(&[e("a")]);
    assert_eq!(n.on_reload(&[], NO_WINDOW), vec![]);
    assert_eq!(n.on_overview(NO_WINDOW), vec![]);
    assert_eq!(
        n.on_reload(&[e("a")], NO_WINDOW),
        vec![note("config.toml has an error", "a")]
    );
}

#[test]
fn a_window_open_with_a_different_set_closes_the_notice() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.shown(7);
    // The same set with a window open leaves it.
    assert_eq!(n.on_reload(&[e("a")], WINDOW), vec![]);
    assert_eq!(n.on_reload(&[e("b")], WINDOW), vec![NoticeAction::Close(7)]);
    assert!(!n.is_ours(7));
    assert_eq!(n.on_reload(&[e("b")], NO_WINDOW), vec![], "seen");
    // A show in flight is doomed.
    n.on_reload(&[e("c")], NO_WINDOW);
    assert_eq!(n.on_reload(&[e("d")], WINDOW), vec![]);
    assert!(!n.shown(8));
    assert!(!n.is_ours(8));
}

#[test]
fn a_pause_shows_nothing_and_leaves_seen() {
    let paused = Conditions {
        paused: true,
        ..NO_WINDOW
    };
    let mut n = ready();
    assert_eq!(n.on_reload(&[e("a")], paused), vec![]);
    // After the pause, a reload decides again.
    assert_eq!(
        n.on_reload(&[e("a")], NO_WINDOW),
        vec![note("config.toml has an error", "a")]
    );
    n.shown(7);
    // Another set while paused: nothing, and the notice on screen stays.
    assert_eq!(n.on_reload(&[e("b")], paused), vec![]);
    assert!(n.is_ours(7));
    // A clean reload still withdraws.
    assert_eq!(n.on_reload(&[], paused), vec![NoticeAction::Close(7)]);
    // At the first Overview too.
    let mut n = SettingsNotice::new(&[e("a")]);
    assert_eq!(n.on_overview(paused), vec![]);
    assert_eq!(
        n.on_reload(&[e("a")], NO_WINDOW),
        vec![note("config.toml has an error", "a")]
    );
}

#[test]
fn a_different_set_replaces_the_notice() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.shown(7);
    assert_eq!(
        n.on_reload(&[e("a"), e("b")], NO_WINDOW),
        vec![
            NoticeAction::Close(7),
            note("config.toml has 2 errors", "a")
        ]
    );
}

#[test]
fn a_clean_load_withdraws_and_forgets() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.shown(7);
    assert_eq!(n.on_reload(&[], NO_WINDOW), vec![NoticeAction::Close(7)]);
    assert_eq!(
        n.on_reload(&[e("a")], NO_WINDOW),
        vec![note("config.toml has an error", "a")]
    );
}

#[test]
fn withdrawn_while_in_flight_is_closed_on_arrival() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    assert_eq!(n.on_reload(&[], NO_WINDOW), vec![]);
    assert!(!n.shown(9));
    assert!(!n.is_ours(9));
}

#[test]
fn a_dismissed_notice_stays_seen() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.shown(7);
    n.closed(7);
    assert!(!n.is_ours(7));
    assert_eq!(n.on_reload(&[e("a")], NO_WINDOW), vec![]);
}

#[test]
fn forget_on_screen_keeps_seen() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.shown(7);
    n.forget_on_screen();
    assert!(!n.is_ours(7));
    assert_eq!(n.on_reload(&[e("a")], NO_WINDOW), vec![]);
    assert_eq!(n.on_reload(&[], NO_WINDOW), vec![]);
}

#[test]
fn a_failed_show_is_tried_again() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.show_failed();
    assert_eq!(
        n.on_reload(&[e("a")], NO_WINDOW),
        vec![note("config.toml has an error", "a")]
    );
}

#[test]
fn a_replaced_show_in_flight_is_closed_on_arrival_and_the_new_one_kept() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.on_reload(&[e("b")], NO_WINDOW);
    assert!(!n.shown(1));
    assert!(n.shown(2));
    assert!(n.is_ours(2));
}

#[test]
fn three_replacements_in_flight_leave_only_the_last() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.on_reload(&[e("b")], NO_WINDOW);
    n.on_reload(&[e("c")], NO_WINDOW);
    assert!(!n.shown(1));
    assert!(!n.shown(2));
    assert!(n.shown(3));
    assert!(n.is_ours(3));
}

#[test]
fn a_clean_load_then_a_new_set_while_in_flight() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    assert_eq!(n.on_reload(&[], NO_WINDOW), vec![]);
    n.on_reload(&[e("b")], NO_WINDOW);
    assert!(!n.shown(1));
    assert!(n.shown(2));
}

#[test]
fn a_show_not_sent_settles_the_newest() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.on_reload(&[e("b")], NO_WINDOW);
    // `b`'s show never left: `a`'s answer is still the one withdrawn, and `b` is tried again.
    n.show_not_sent();
    assert!(!n.shown(1));
    assert!(!n.is_ours(1));
    assert_eq!(
        n.on_reload(&[e("b")], NO_WINDOW),
        vec![note("config.toml has an error", "b")]
    );
}

#[test]
fn withdraw_returns_the_notice_on_screen_and_dooms_those_in_flight() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.shown(7);
    assert_eq!(n.withdraw(), Some(7));
    assert_eq!(n.withdraw(), None);
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    assert_eq!(n.withdraw(), None);
    assert!(!n.shown(8));
    // The errors stay seen.
    assert_eq!(n.on_reload(&[e("a")], NO_WINDOW), vec![]);
}

#[test]
fn forget_shown_returns_the_notice_on_screen_and_keeps_those_in_flight() {
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    n.shown(7);
    assert_eq!(n.forget_shown(), Some(7));
    assert!(!n.is_ours(7));
    assert_eq!(n.on_reload(&[e("a")], NO_WINDOW), vec![]);
    let mut n = ready();
    n.on_reload(&[e("a")], NO_WINDOW);
    assert_eq!(n.forget_shown(), None);
    assert!(n.shown(8));
    assert!(n.is_ours(8));
}

#[test]
fn the_body_is_cleaned_capped_and_escaped() {
    let mut n = ready();
    assert_eq!(
        n.on_reload(
            &[e("<b>x</b>")],
            Conditions {
                markup: true,
                ..NO_WINDOW
            }
        ),
        vec![note("config.toml has an error", "&lt;b&gt;x&lt;/b&gt;")]
    );
    let mut n = ready();
    let actions = n.on_reload(&[e(&"x".repeat(300))], NO_WINDOW);
    let [NoticeAction::Show(shown)] = actions.as_slice() else {
        panic!("one show expected");
    };
    assert_eq!(shown.body.chars().count(), MAX_MESSAGE + 1); // 200 characters and the cut mark
    assert!(shown.body.ends_with('…'));
}
