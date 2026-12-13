//! Tests for menu mode's keys, over the real bar order (File 0, Edit 1,
//! Pane 2, Tab 3, Workspace 4, Help 5) with test entries.

use super::*;
use crate::menus::tree::TOP_MENUS;
use egui::{Event, Pos2};
use jetty_config::{Action, Chord, default_bindings, parse_chord};
use jetty_protocol::TerminalId;

/// Menu mode's step for `ev` alone: a unit with no text.
fn menu_event(nav: &mut MenuNav, input: &MenuInput<'_>, ev: &Event) -> Option<MenuKey> {
    super::menu_event(nav, input, &crate::key_units::KeyUnit::lone(ev))
}

fn term() -> TerminalId {
    TerminalId::from(1)
}

/// The entries of one top menu: Terminal has a disabled Copy, a submenu
/// at index 1, a separator and Paste; Edit has New Tab and New Tab with
/// Profile (two profiles keyed 1 and 2); Tab has New Tab keyed n; Workspace
/// has New Window keyed w (the letter that opens Workspace).
fn menu(top: usize) -> Vec<Entry> {
    match top {
        0 => vec![
            Entry::command("Copy", None).letter('c'),
            Entry::submenu(
                "More",
                vec![Entry::command("Select All", Command::SelectAll(term())).letter('s')],
            )
            .letter('m'),
            Entry::separator(),
            Entry::command("Paste", Command::Paste(term())).letter('p'),
        ],
        1 => vec![
            Entry::command("New Tab", Command::NewTab).letter('n'),
            Entry::submenu(
                "New Tab with Profile",
                vec![
                    Entry::command("Shell", Command::NewTabWith(0)).letter('1'),
                    Entry::command("Claude Code", Command::NewTabWith(1)).letter('2'),
                ],
            )
            .letter('t'),
        ],
        3 => vec![Entry::command("New Tab", Command::NewTab).letter('n')],
        4 => vec![
            Entry::command("New Window", Command::NewWindow).letter('w'),
            Entry::separator(),
            Entry::command("Close Window", Command::CloseWindow).letter('c'),
        ],
        _ => vec![Entry::command("Font Bigger", Command::FontBigger).letter('f')],
    }
}

/// The entries of the level `path` opens.
fn open(path: &[usize]) -> Vec<Entry> {
    let Some((&top, rest)) = path.split_first() else {
        return Vec::new();
    };
    let mut level = menu(top);
    for &i in rest {
        level = match level.into_iter().nth(i).map(|e| e.kind) {
            Some(EntryKind::Submenu(sub)) => sub,
            _ => return Vec::new(),
        };
    }
    level
}

/// The letter of the entry labelled `label` in the level `path` opens.
fn letter(path: &[usize], label: &str) -> char {
    open(path)
        .iter()
        .find(|e| e.label == label)
        .and_then(|e| e.letter)
        .unwrap()
}

/// The egui key that types `c`.
fn key_of(c: char) -> Key {
    Key::from_name(&c.to_ascii_uppercase().to_string()).unwrap()
}

fn none() -> Modifiers {
    Modifiers::NONE
}

fn press(nav: &mut MenuNav, key: Key) -> MenuKey {
    menu_key(nav, TOP_MENUS, &open, key, none())
}

fn nav(mode: MenuBarMode) -> MenuNav {
    MenuNav {
        mode,
        ..MenuNav::default()
    }
}

fn opened(path: &[usize]) -> MenuBarMode {
    MenuBarMode::Open(path.to_vec())
}

#[test]
fn letter_opens_then_runs() {
    let mut n = nav(MenuBarMode::Bar);
    assert_eq!(press(&mut n, Key::W), MenuKey::Consumed);
    assert_eq!(n.mode, opened(&[4]));
    let new_window = key_of(letter(&[4], "New Window"));
    assert_eq!(press(&mut n, new_window), MenuKey::Run(Command::NewWindow));
    assert_eq!(n.mode, MenuBarMode::Off);
}

#[test]
fn shift_letter_picks_too() {
    let mut n = nav(MenuBarMode::Bar);
    assert_eq!(
        menu_key(&mut n, TOP_MENUS, &open, Key::W, Modifiers::SHIFT),
        MenuKey::Consumed
    );
    assert_eq!(n.mode, opened(&[4]));
}

#[test]
fn submenu_chain() {
    let mut n = nav(MenuBarMode::Bar);
    press(&mut n, Key::E);
    assert_eq!(n.mode, opened(&[1]));
    let with_profile = key_of(letter(&[1], "New Tab with Profile"));
    assert_eq!(press(&mut n, with_profile), MenuKey::Consumed);
    assert_eq!(n.mode, opened(&[1, 1]));
    assert_eq!(
        press(&mut n, Key::Num2),
        MenuKey::Run(Command::NewTabWith(1))
    );
    assert_eq!(n.mode, MenuBarMode::Off);
}

#[test]
fn esc_backs_out_one_level_then_leaves() {
    let mut n = nav(opened(&[0, 1]));
    assert_eq!(press(&mut n, Key::Escape), MenuKey::Consumed);
    assert_eq!(n.mode, opened(&[0]));
    assert_eq!(press(&mut n, Key::Escape), MenuKey::Consumed);
    assert_eq!(n.mode, MenuBarMode::Bar);
    assert_eq!(press(&mut n, Key::Escape), MenuKey::Left);
    assert_eq!(n.mode, MenuBarMode::Off);
}

#[test]
fn unknown_key_is_consumed_and_changes_nothing() {
    let cases: &[(MenuBarMode, Key, Modifiers)] = &[
        // No top menu has q.
        (MenuBarMode::Bar, Key::Q, none()),
        // Nothing in Workspace has z.
        (opened(&[4]), Key::Z, none()),
        // A letter with Ctrl or Alt is not a pick.
        (opened(&[4]), Key::W, Modifiers::CTRL),
        (MenuBarMode::Bar, Key::W, Modifiers::ALT),
        (opened(&[4]), Key::F5, none()),
        (opened(&[4]), Key::Space, none()),
        (opened(&[4]), Key::Backspace, none()),
    ];
    for (mode, key, mods) in cases {
        let mut n = nav(mode.clone());
        n.highlight = Some(0);
        assert_eq!(
            menu_key(&mut n, TOP_MENUS, &open, *key, *mods),
            MenuKey::Consumed,
            "{key:?}"
        );
        assert_eq!(&n.mode, mode, "{key:?}");
        assert_eq!(n.highlight, Some(0), "{key:?}");
    }
}

#[test]
fn disabled_entry_letter_is_consumed() {
    let mut n = nav(opened(&[0]));
    let copy = key_of(letter(&[0], "Copy"));
    assert_eq!(press(&mut n, copy), MenuKey::Consumed);
    assert_eq!(n.mode, opened(&[0]));
    // Enter on the highlighted disabled entry does nothing either.
    n.highlight = Some(0);
    assert_eq!(press(&mut n, Key::Enter), MenuKey::Consumed);
    assert_eq!(n.mode, opened(&[0]));
}

#[test]
fn arrows_and_enter_navigate() {
    let mut n = nav(MenuBarMode::Bar);
    // Down opens the first menu.
    press(&mut n, Key::ArrowDown);
    assert_eq!((n.mode.clone(), n.highlight), (opened(&[0]), None));
    press(&mut n, Key::ArrowDown);
    assert_eq!(n.highlight, Some(0));
    press(&mut n, Key::ArrowDown);
    assert_eq!(n.highlight, Some(1));
    // Right on a submenu opens it.
    press(&mut n, Key::ArrowRight);
    assert_eq!((n.mode.clone(), n.highlight), (opened(&[0, 1]), None));
    press(&mut n, Key::ArrowDown);
    assert_eq!(n.highlight, Some(0));
    // Left closes it, highlighting it in its parent.
    press(&mut n, Key::ArrowLeft);
    assert_eq!((n.mode.clone(), n.highlight), (opened(&[0]), Some(1)));
    // Down skips the separator; Up wraps.
    press(&mut n, Key::ArrowDown);
    assert_eq!(n.highlight, Some(3));
    press(&mut n, Key::ArrowDown);
    assert_eq!(n.highlight, Some(0));
    press(&mut n, Key::ArrowUp);
    assert_eq!(n.highlight, Some(3));
    assert_eq!(
        press(&mut n, Key::Enter),
        MenuKey::Run(Command::Paste(term()))
    );
    assert_eq!(n.mode, MenuBarMode::Off);

    // Left and Right switch top menus, wrapping.
    let mut n = nav(opened(&[4]));
    press(&mut n, Key::ArrowRight);
    assert_eq!(n.mode, opened(&[5]));
    press(&mut n, Key::ArrowRight);
    assert_eq!(n.mode, opened(&[0]));
    press(&mut n, Key::ArrowRight);
    assert_eq!(n.mode, opened(&[1]));
    press(&mut n, Key::ArrowLeft);
    assert_eq!(n.mode, opened(&[0]));

    // In the bar, Left and Right move the highlight; Enter opens it.
    let mut n = nav(MenuBarMode::Bar);
    press(&mut n, Key::ArrowLeft);
    assert_eq!(n.highlight, Some(5));
    press(&mut n, Key::ArrowRight);
    assert_eq!(n.highlight, Some(0));
    press(&mut n, Key::ArrowRight);
    press(&mut n, Key::Enter);
    assert_eq!((n.mode.clone(), n.highlight), (opened(&[1]), None));

    // Esc from a menu highlights it in the bar.
    press(&mut n, Key::Escape);
    assert_eq!((n.mode.clone(), n.highlight), (MenuBarMode::Bar, Some(1)));
}

// ---- Events: the `menu_mode` chord, the Alt tap, the menu chords ----

fn bindings() -> Vec<(Chord, Action)> {
    // `menu_mode` ships unbound; these tests bind its old chord.
    let mut b = default_bindings();
    b.push((
        jetty_config::parse_chord("ctrl+shift+space").unwrap(),
        Action::MenuMode,
    ));
    b
}

fn outside(_: Pos2) -> bool {
    false
}

fn input(bindings: &[(Chord, Action)], alt_tap: bool, chords: ChordKeys) -> MenuInput<'_> {
    MenuInput {
        tops: TOP_MENUS,
        open_entries: &open,
        bindings,
        alt_tap,
        chords,
        kept: &[],
        inside_menu: &outside,
    }
}

/// Both chord modifiers, as `[menus] chord_modifiers` ships.
const BOTH: ChordKeys = ChordKeys {
    ctrl: true,
    alt: true,
};

fn key_ev(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers,
    }
}

fn alt_down() -> Event {
    // On Wayland the modifiers arrive after the key: not yet Alt.
    key_ev(Key::AltLeft, true, none())
}

fn alt_up() -> Event {
    key_ev(Key::AltLeft, false, Modifiers::ALT)
}

fn ctrl_shift() -> Modifiers {
    Modifiers::CTRL | Modifiers::SHIFT
}

#[test]
fn leader_and_tap_toggle_off() {
    let b = bindings();
    let inp = input(&b, true, ChordKeys::NONE);
    let leader = key_ev(Key::Space, true, ctrl_shift());
    assert_eq!(
        b.iter()
            .find(|(_, a)| *a == Action::MenuMode)
            .map(|(c, _)| c),
        Some(&parse_chord("ctrl+shift+space").unwrap())
    );

    for mode in [MenuBarMode::Bar, opened(&[1]), opened(&[1, 1])] {
        let mut n = nav(mode.clone());
        assert_eq!(menu_event(&mut n, &inp, &leader), Some(MenuKey::Left));
        assert_eq!(n.mode, MenuBarMode::Off, "{mode:?}");

        let mut n = nav(mode.clone());
        assert_eq!(
            menu_event(&mut n, &inp, &alt_down()),
            Some(MenuKey::Consumed)
        );
        assert_eq!(menu_event(&mut n, &inp, &alt_up()), Some(MenuKey::Left));
        assert_eq!(n.mode, MenuBarMode::Off, "{mode:?}");
    }

    // Holding the leader repeats it: a repeat does not toggle.
    let mut n = nav(MenuBarMode::Bar);
    let repeat = Event::Key {
        key: Key::Space,
        physical_key: Some(Key::Space),
        pressed: true,
        repeat: true,
        modifiers: ctrl_shift(),
    };
    assert_eq!(menu_event(&mut n, &inp, &repeat), Some(MenuKey::Consumed));
    assert_eq!(n.mode, MenuBarMode::Bar);

    // Off: the tap enters, unless `alt_tap` is off.
    let mut n = MenuNav::default();
    assert_eq!(menu_event(&mut n, &inp, &alt_down()), None);
    assert_eq!(menu_event(&mut n, &inp, &alt_up()), Some(MenuKey::Consumed));
    assert_eq!(n.mode, MenuBarMode::Bar);
    let no_tap = input(&b, false, ChordKeys::NONE);
    let mut n = MenuNav::default();
    assert_eq!(menu_event(&mut n, &no_tap, &alt_down()), None);
    assert_eq!(menu_event(&mut n, &no_tap, &alt_up()), None);
    assert_eq!(n.mode, MenuBarMode::Off);
}

#[test]
fn alt_tap_detects_only_a_lone_tap() {
    let mut t = AltTap::default();
    assert!(!t.feed(&alt_down()));
    assert!(t.feed(&alt_up()));

    // Alt+B (back a word in bash) is not a tap.
    let mut t = AltTap::default();
    t.feed(&alt_down());
    t.feed(&key_ev(Key::B, true, Modifiers::ALT));
    t.feed(&key_ev(Key::B, false, Modifiers::ALT));
    assert!(!t.feed(&alt_up()));

    let mut t = AltTap::default();
    t.feed(&alt_down());
    t.feed(&Event::PointerButton {
        pos: Pos2::ZERO,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::ALT,
    });
    assert!(!t.feed(&alt_up()));

    let mut t = AltTap::default();
    t.feed(&alt_down());
    t.feed(&Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::ALT,
    });
    assert!(!t.feed(&alt_up()));

    // Pointer motion does not count; modifier changes do not either.
    let mut t = AltTap::default();
    t.feed(&alt_down());
    t.feed(&Event::PointerMoved(Pos2::ZERO));
    t.feed(&Event::ModifiersChanged(Modifiers::ALT));
    assert!(t.feed(&key_ev(Key::AltLeft, false, none())));

    // The right Alt key taps too; a release alone is not a tap.
    let mut t = AltTap::default();
    t.feed(&key_ev(Key::AltRight, true, Modifiers::ALT));
    assert!(t.feed(&key_ev(Key::AltRight, false, none())));
    assert!(!t.feed(&alt_up()));
}

#[test]
fn held_letters_and_enter_do_not_repeat_but_arrows_do() {
    let b = bindings();
    let inp = input(&b, true, ChordKeys::NONE);
    let repeat = |key| Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: true,
        modifiers: none(),
    };
    let mut n = nav(MenuBarMode::Bar);
    assert_eq!(
        menu_event(&mut n, &inp, &key_ev(Key::W, true, none())),
        Some(MenuKey::Consumed)
    );
    assert_eq!(n.mode, opened(&[4]));
    // The repeat of the W that opened Workspace must not pick New Window (w).
    assert_eq!(
        menu_event(&mut n, &inp, &repeat(Key::W)),
        Some(MenuKey::Consumed)
    );
    assert_eq!(n.mode, opened(&[4]));
    // Arrows repeat; Enter and Esc do not.
    assert_eq!(
        menu_event(&mut n, &inp, &repeat(Key::ArrowDown)),
        Some(MenuKey::Consumed)
    );
    assert_eq!(n.highlight, Some(0));
    assert_eq!(
        menu_event(&mut n, &inp, &repeat(Key::Enter)),
        Some(MenuKey::Consumed)
    );
    assert_eq!(
        menu_event(&mut n, &inp, &repeat(Key::Escape)),
        Some(MenuKey::Consumed)
    );
    assert_eq!((n.mode.clone(), n.highlight), (opened(&[4]), Some(0)));
}

#[test]
fn alt_with_another_modifier_is_not_a_tap() {
    // Ctrl or Shift held before Alt: the press shows it.
    for other in [Modifiers::CTRL, Modifiers::SHIFT, Modifiers::COMMAND] {
        let mut t = AltTap::default();
        t.feed(&key_ev(Key::AltLeft, true, other));
        assert!(
            !t.feed(&key_ev(Key::AltLeft, false, other | Modifiers::ALT)),
            "{other:?}"
        );
    }
    // Pressed during the tap: a modifier change shows it, even with no
    // key event (the Shift key's own event would disarm anyway).
    let mut t = AltTap::default();
    t.feed(&alt_down());
    t.feed(&Event::ModifiersChanged(Modifiers::ALT | Modifiers::SHIFT));
    t.feed(&Event::ModifiersChanged(Modifiers::ALT));
    assert!(!t.feed(&alt_up()));
    // Seen only on the release.
    let mut t = AltTap::default();
    t.feed(&alt_down());
    assert!(!t.feed(&key_ev(
        Key::AltLeft,
        false,
        Modifiers::ALT | Modifiers::CTRL
    )));
}

#[test]
fn altgr_is_not_a_tap() {
    // AltGr sends the right Alt key code, but never the Alt modifier.
    let mut t = AltTap::default();
    t.feed(&key_ev(Key::AltRight, true, none()));
    t.feed(&Event::ModifiersChanged(none()));
    assert!(!t.feed(&key_ev(Key::AltRight, false, none())));
}

#[test]
fn alt_tab_away_is_not_a_tap() {
    let mut t = AltTap::default();
    t.feed(&alt_down());
    t.reset();
    assert!(!t.feed(&alt_up()));

    // Focus loss as an event does the same.
    let mut t = AltTap::default();
    t.feed(&alt_down());
    t.feed(&Event::WindowFocused(false));
    t.feed(&Event::WindowFocused(true));
    assert!(!t.feed(&alt_up()));
}

#[test]
fn menu_chord_opens_on_ctrl_or_alt_and_a_top_letter() {
    for (i, top) in TOP_MENUS.iter().enumerate() {
        let key = key_of(top.letter);
        for mods in [Modifiers::CTRL, Modifiers::ALT] {
            assert_eq!(
                menu_chord(TOP_MENUS, BOTH, key, mods),
                Some(i),
                "{mods:?} {key:?}"
            );
        }
        // egui-winit reports Ctrl as Command too off the Mac.
        assert_eq!(
            menu_chord(TOP_MENUS, BOTH, key, Modifiers::CTRL | Modifiers::COMMAND),
            Some(i),
            "{key:?}"
        );
        assert_eq!(menu_chord(TOP_MENUS, BOTH, key, none()), None, "{key:?}");
    }
}

#[test]
fn menu_chord_needs_a_configured_modifier() {
    let ctrl_only = ChordKeys {
        ctrl: true,
        alt: false,
    };
    let alt_only = ChordKeys {
        ctrl: false,
        alt: true,
    };
    assert_eq!(
        menu_chord(TOP_MENUS, ctrl_only, Key::T, Modifiers::CTRL),
        Some(3)
    );
    assert_eq!(
        menu_chord(TOP_MENUS, ctrl_only, Key::T, Modifiers::ALT),
        None
    );
    assert_eq!(
        menu_chord(TOP_MENUS, alt_only, Key::T, Modifiers::ALT),
        Some(3)
    );
    assert_eq!(
        menu_chord(TOP_MENUS, alt_only, Key::T, Modifiers::CTRL),
        None
    );
    for mods in [Modifiers::CTRL, Modifiers::ALT] {
        assert_eq!(menu_chord(TOP_MENUS, ChordKeys::NONE, Key::T, mods), None);
    }
    // From the settings.
    let mut menus = jetty_config::MenuSettings::default();
    assert_eq!(ChordKeys::of(&menus), BOTH);
    menus.chord_modifiers = vec![jetty_config::ChordModifier::Alt];
    assert_eq!(ChordKeys::of(&menus), alt_only);
    menus.chord_modifiers = vec![jetty_config::ChordModifier::Ctrl];
    assert_eq!(ChordKeys::of(&menus), ctrl_only);
    menus.chord_modifiers.clear();
    assert_eq!(ChordKeys::of(&menus), ChordKeys::NONE);
}

#[test]
fn ctrl_alt_and_shifted_letters_are_never_menu_chords() {
    for mods in [
        Modifiers::CTRL | Modifiers::ALT,
        Modifiers::CTRL | Modifiers::SHIFT,
        Modifiers::ALT | Modifiers::SHIFT,
        Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT,
        Modifiers::CTRL | Modifiers::MAC_CMD,
        Modifiers::MAC_CMD,
    ] {
        assert_eq!(menu_chord(TOP_MENUS, BOTH, Key::T, mods), None, "{mods:?}");
    }
}

#[test]
fn ctrl_c_d_z_and_other_letters_open_nothing() {
    for (key, mods) in [
        (Key::C, Modifiers::CTRL),
        (Key::D, Modifiers::CTRL),
        (Key::Z, Modifiers::CTRL),
        (Key::A, Modifiers::CTRL),
        (Key::X, Modifiers::ALT),
        (Key::Num1, Modifiers::CTRL),
        (Key::F1, Modifiers::CTRL),
    ] {
        assert_eq!(
            menu_chord(TOP_MENUS, BOTH, key, mods),
            None,
            "{mods:?} {key:?}"
        );
        // Through the event path: nothing opens, the key goes on.
        let b = bindings();
        let mut n = MenuNav::default();
        assert_eq!(
            menu_event(&mut n, &input(&b, true, BOTH), &key_ev(key, true, mods)),
            None
        );
        assert_eq!(n.mode, MenuBarMode::Off, "{mods:?} {key:?}");
    }
}

#[test]
fn a_chord_then_a_plain_letter_runs_the_entry() {
    let b = bindings();
    let inp = input(&b, true, BOTH);
    for (chord, entry) in [
        (Modifiers::CTRL, none()),
        (Modifiers::ALT, none()),
        (Modifiers::CTRL, Modifiers::SHIFT),
    ] {
        let mut n = MenuNav::default();
        assert_eq!(
            menu_event(&mut n, &inp, &key_ev(Key::T, true, chord)),
            Some(MenuKey::Consumed)
        );
        assert_eq!(n.mode, opened(&[3]), "{chord:?}");
        // The chord modifier is let go first.
        assert_eq!(
            menu_event(&mut n, &inp, &key_ev(Key::T, false, chord)),
            Some(MenuKey::Consumed)
        );
        assert_eq!(
            menu_event(&mut n, &inp, &key_ev(Key::N, true, entry)),
            Some(MenuKey::Run(Command::NewTab)),
            "{chord:?} then {entry:?}"
        );
        assert_eq!(n.mode, MenuBarMode::Off);
    }
}

/// A repeat of `key` held with `mods`.
fn repeat_ev(key: Key, mods: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: true,
        modifiers: mods,
    }
}

#[test]
fn a_ctrl_key_in_menu_mode_leaves_and_goes_on() {
    let b = bindings();
    let inp = input(&b, true, BOTH);
    let ctrl = |key| key_ev(key, true, Modifiers::CTRL);

    // Ctrl+T then Ctrl+C: the second leaves and goes on; its repeat goes on
    // too (it is not dropped as a key that ended the mode by itself is).
    let mut n = MenuNav::default();
    assert_eq!(
        menu_event(&mut n, &inp, &ctrl(Key::T)),
        Some(MenuKey::Consumed)
    );
    assert_eq!(n.mode, opened(&[3]));
    assert_eq!(menu_event(&mut n, &inp, &ctrl(Key::C)), None);
    assert_eq!(n.mode, MenuBarMode::Off);
    assert_eq!(
        menu_event(&mut n, &inp, &repeat_ev(Key::C, Modifiers::CTRL)),
        None
    );

    // The same from the Alt tap's bar, and from a submenu: Ctrl or Alt, a
    // top letter included, never opens a menu.
    for (mode, key, mods) in [
        (MenuBarMode::Bar, Key::C, Modifiers::CTRL),
        (MenuBarMode::Bar, Key::T, Modifiers::CTRL),
        (MenuBarMode::Bar, Key::E, Modifiers::ALT),
        (opened(&[1, 1]), Key::B, Modifiers::ALT),
        (opened(&[4]), Key::ArrowDown, Modifiers::CTRL),
        (opened(&[4]), Key::T, Modifiers::CTRL | Modifiers::SHIFT),
    ] {
        let mut n = nav(mode.clone());
        assert_eq!(
            menu_event(&mut n, &inp, &key_ev(key, true, mods)),
            None,
            "{mode:?} {mods:?} {key:?}"
        );
        assert_eq!(n.mode, MenuBarMode::Off, "{mode:?} {mods:?} {key:?}");
    }

    // Ctrl+P, Ctrl+P: the first opens Pane, the second goes on.
    let mut n = MenuNav::default();
    assert_eq!(
        menu_event(&mut n, &inp, &ctrl(Key::P)),
        Some(MenuKey::Consumed)
    );
    assert_eq!(n.mode, opened(&[2]));
    assert_eq!(
        menu_event(&mut n, &inp, &key_ev(Key::P, false, Modifiers::CTRL)),
        Some(MenuKey::Consumed)
    );
    assert_eq!(menu_event(&mut n, &inp, &ctrl(Key::P)), None);
    assert_eq!(n.mode, MenuBarMode::Off, "no menu open");

    // The modifier keys themselves (pressed to start a chord, their own
    // modifier set as some platforms report it) are menu mode's: they
    // leave nothing.
    for (key, mods) in [
        (Key::ControlLeft, Modifiers::CTRL),
        (Key::ControlRight, Modifiers::CTRL),
        (Key::AltLeft, Modifiers::ALT),
        (Key::AltRight, Modifiers::ALT),
        (Key::ShiftLeft, Modifiers::CTRL | Modifiers::SHIFT),
        (Key::SuperLeft, Modifiers::CTRL),
    ] {
        let mut n = nav(opened(&[3]));
        assert_eq!(
            menu_event(&mut n, &inp, &key_ev(key, true, mods)),
            Some(MenuKey::Consumed),
            "{key:?}"
        );
        assert_eq!(n.mode, opened(&[3]), "{key:?}");
    }
}

#[test]
fn a_held_chord_keeps_its_menu() {
    let b = bindings();
    let inp = input(&b, true, BOTH);
    let mut n = MenuNav::default();
    assert_eq!(
        menu_event(&mut n, &inp, &key_ev(Key::T, true, Modifiers::CTRL)),
        Some(MenuKey::Consumed)
    );
    for _ in 0..3 {
        assert_eq!(
            menu_event(&mut n, &inp, &repeat_ev(Key::T, Modifiers::CTRL)),
            Some(MenuKey::Consumed)
        );
        assert_eq!(n.mode, opened(&[3]));
    }
}

#[test]
fn a_kept_chord_is_the_surfaces() {
    let b = bindings();
    let kept = [(Key::F, Modifiers::CTRL)];
    let inp = MenuInput {
        kept: &kept,
        ..input(&b, true, BOTH)
    };
    let mut n = MenuNav::default();
    // Off the Mac egui-winit sets Command with Ctrl: still the kept chord.
    for mods in [Modifiers::CTRL, Modifiers::CTRL | Modifiers::COMMAND] {
        assert_eq!(menu_event(&mut n, &inp, &key_ev(Key::F, true, mods)), None);
        assert_eq!(n.mode, MenuBarMode::Off);
    }
    // Alt+F is not the kept chord: it opens File.
    assert_eq!(
        menu_event(&mut n, &inp, &key_ev(Key::F, true, Modifiers::ALT)),
        Some(MenuKey::Consumed)
    );
    assert_eq!(n.mode, opened(&[0]));
}

#[test]
fn an_alt_chord_opens_only_with_alt_configured() {
    let b = bindings();
    let alt_f = key_ev(Key::F, true, Modifiers::ALT);
    let mut n = MenuNav::default();
    assert_eq!(
        menu_event(&mut n, &input(&b, true, ChordKeys::NONE), &alt_f),
        None
    );
    assert_eq!(n.mode, MenuBarMode::Off);
    assert_eq!(
        menu_event(
            &mut n,
            &input(
                &b,
                true,
                ChordKeys {
                    ctrl: false,
                    alt: true
                }
            ),
            &alt_f
        ),
        Some(MenuKey::Consumed)
    );
    assert_eq!(n.mode, opened(&[0]));
}

#[test]
fn a_click_outside_the_menus_leaves() {
    let b = bindings();
    let click = Event::PointerButton {
        pos: Pos2::new(5.0, 5.0),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: none(),
    };
    let mut n = nav(opened(&[1]));
    let inside = |_: Pos2| true;
    let inp = MenuInput {
        inside_menu: &inside,
        ..input(&b, true, ChordKeys::NONE)
    };
    // Inside: egui handles the click; the mode stays.
    assert_eq!(menu_event(&mut n, &inp, &click), None);
    assert_eq!(n.mode, opened(&[1]));
    // Outside: the mode ends, and the click goes on as usual.
    assert_eq!(
        menu_event(&mut n, &input(&b, true, ChordKeys::NONE), &click),
        None
    );
    assert_eq!(n.mode, MenuBarMode::Off);
}

#[test]
fn open_child_opens_a_submenu_as_its_letter_does() {
    // From the top menu: the same mode as the entry's letter gives.
    let mut by_letter = nav(opened(&[1]));
    press(&mut by_letter, key_of(letter(&[1], "New Tab with Profile")));
    let mut n = nav(opened(&[1]));
    n.highlight = Some(0);
    n.open_child(0, 1);
    assert_eq!(n.mode, by_letter.mode);
    assert_eq!(n.mode, opened(&[1, 1]));
    assert_eq!(n.highlight, None);
    // The parent of the open submenu: it stays open, the highlight starts over.
    n.highlight = Some(1);
    n.open_child(0, 1);
    assert_eq!((n.mode.clone(), n.highlight), (opened(&[1, 1]), None));
    // An entry of a level above the deepest closes the levels below it.
    let mut n = nav(opened(&[0, 1, 0]));
    n.open_child(0, 3);
    assert_eq!(n.mode, opened(&[0, 3]));
}

#[test]
fn open_child_ignores_a_level_that_is_not_open() {
    for mode in [MenuBarMode::Off, MenuBarMode::Bar, opened(&[1])] {
        let mut n = nav(mode.clone());
        n.highlight = Some(0);
        n.open_child(1, 0);
        assert_eq!((n.mode, n.highlight), (mode, Some(0)));
    }
}
