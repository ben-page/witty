//! Input encoding through the public `Terminal` API: the encoders follow the modes the program sets.

use jetty_vt::{
    Config, InputModes, Key, KeyEvent, KeyKind, Modifiers, MouseButton, MouseEvent, MouseKind,
    NamedKey, Size, Terminal,
};

#[path = "support/common.rs"]
mod common;

use common::{feed, terminal};

fn press(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Modifiers::empty(),
        kind: KeyKind::Press,
        text: String::new(),
        shifted: None,
        base_layout: None,
    }
}

fn key(terminal: &Terminal, event: &KeyEvent) -> Vec<u8> {
    let mut out = Vec::new();
    terminal.encode_key(event, &mut out);
    out
}

fn paste(terminal: &Terminal, text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    terminal.encode_paste(text, &mut out);
    out
}

fn focus(terminal: &Terminal, focused: bool) -> Vec<u8> {
    let mut out = Vec::new();
    terminal.encode_focus(focused, &mut out);
    out
}

fn left_press() -> MouseEvent {
    MouseEvent {
        kind: MouseKind::Press,
        button: MouseButton::Left,
        row: 0,
        col: 0,
        mods: Modifiers::empty(),
    }
}

fn mouse(terminal: &Terminal, event: MouseEvent) -> Vec<u8> {
    let mut out = Vec::new();
    terminal.encode_mouse(&event, &mut out);
    out
}

#[test]
fn encoders_read_the_live_modes() {
    let mut t = terminal(10, 2);
    let up = press(Key::Named(NamedKey::Up));
    assert_eq!(key(&t, &up), b"\x1b[A");
    feed(&mut t, b"\x1b[?1h");
    assert_eq!(key(&t, &up), b"\x1bOA");
    feed(&mut t, b"\x1b[?1l");
    assert_eq!(key(&t, &up), b"\x1b[A");

    feed(&mut t, b"\x1b[?2004h");
    assert_eq!(paste(&t, "x"), b"\x1b[200~x\x1b[201~");
    feed(&mut t, b"\x1b[?2004l");
    assert_eq!(paste(&t, "x"), b"x");
}

#[test]
fn mouse_follows_the_mode_sequences() {
    let mut t = terminal(10, 2);
    let event = left_press();
    assert_eq!(mouse(&t, event), b"");
    feed(&mut t, b"\x1b[?1000h");
    assert_eq!(mouse(&t, event), b"\x1b[M !!");
    feed(&mut t, b"\x1b[?1006h");
    assert_eq!(mouse(&t, event), b"\x1b[<0;1;1M");
    feed(&mut t, b"\x1b[?1000l");
    assert_eq!(mouse(&t, event), b"");
}

#[test]
fn focus_follows_the_mode_sequence() {
    let mut t = terminal(10, 2);
    assert_eq!(focus(&t, true), b"");
    assert_eq!(focus(&t, false), b"");
    feed(&mut t, b"\x1b[?1004h");
    assert_eq!(focus(&t, true), b"\x1b[I");
    assert_eq!(focus(&t, false), b"\x1b[O");
}

#[test]
fn keypad_follows_deckpam() {
    let mut t = terminal(10, 2);
    let five = press(Key::Named(NamedKey::Kp5));
    assert_eq!(key(&t, &five), b"5");
    feed(&mut t, b"\x1b=");
    assert_eq!(key(&t, &five), b"\x1bOu");
    feed(&mut t, b"\x1b>");
    assert_eq!(key(&t, &five), b"5");
}

#[test]
fn kitty_feature_off_keeps_legacy_keys() {
    let mut config = Config::new(Size::new(10, 2));
    config.features.kitty_keyboard = false;
    let mut t = Terminal::new(config);
    feed(&mut t, b"\x1b[>1u");
    assert_eq!(key(&t, &press(Key::Named(NamedKey::Escape))), b"\x1b");
}

#[test]
fn kitty_feature_off_sends_text_as_utf8() {
    let mut config = Config::new(Size::new(10, 2));
    config.features.kitty_keyboard = false;
    let mut t = Terminal::new(config);
    feed(&mut t, b"\x1b[>24u");
    let mut out = Vec::new();
    t.encode_text("测试", &mut out);
    assert_eq!(out, "测试".as_bytes());
}

#[test]
fn every_encoder_appends() {
    let mut t = terminal(10, 2);
    feed(&mut t, b"\x1b[?1004h\x1b[?2004h\x1b[?1000h");
    let mut out = b"x".to_vec();
    t.encode_focus(true, &mut out);
    t.encode_paste("p", &mut out);
    t.encode_key(&press(Key::Char('a')), &mut out);
    t.encode_mouse(&left_press(), &mut out);
    assert!(out.starts_with(b"x\x1b[I\x1b[200~p\x1b[201~"));
    assert!(out.ends_with(b"\x1b[M !!"));
}

/// What each host input below sends, by the input's name.
type Sent = Vec<(&'static str, Vec<u8>)>;

/// One input's name and the bytes it sends.
type Expect = (&'static str, &'static [u8]);

/// Every encoder of `$from`, a [`Terminal`] or an [`InputModes`]: one input for each mode the encoders read.
macro_rules! sent {
    ($from:expr) => {{
        let from = $from;
        let wheel_up = MouseEvent {
            button: MouseButton::WheelUp,
            ..left_press()
        };
        let mut ctrl_one = press(Key::Char('1'));
        ctrl_one.mods = Modifiers::CTRL;
        let encode = |name, encode: &dyn Fn(&mut Vec<u8>)| {
            let mut out = Vec::new();
            encode(&mut out);
            (name, out)
        };
        let sent: Sent = vec![
            encode("up", &|o| {
                from.encode_key(&press(Key::Named(NamedKey::Up)), o)
            }),
            encode("escape", &|o| {
                from.encode_key(&press(Key::Named(NamedKey::Escape)), o);
            }),
            encode("enter", &|o| {
                from.encode_key(&press(Key::Named(NamedKey::Enter)), o);
            }),
            encode("keypad 5", &|o| {
                from.encode_key(&press(Key::Named(NamedKey::Kp5)), o);
            }),
            encode("ctrl+1", &|o| from.encode_key(&ctrl_one, o)),
            encode("text", &|o| from.encode_text("é", o)),
            encode("paste", &|o| from.encode_paste("a\n", o)),
            encode("paste raw", &|o| from.encode_paste_raw("a\n", o)),
            encode("focus", &|o| from.encode_focus(true, o)),
            encode("click", &|o| from.encode_mouse(&left_press(), o)),
            encode("wheel", &|o| from.encode_mouse(&wheel_up, o)),
        ];
        sent
    }};
}

/// What a fresh terminal sends, with `changes` in place of the entries they name.
fn fresh_but(changes: &[Expect]) -> Sent {
    let mut sent: Sent = [
        ("up", &b"\x1b[A"[..]),
        ("escape", b"\x1b"),
        ("enter", b"\r"),
        ("keypad 5", b"5"),
        ("ctrl+1", b"1"),
        ("text", "é".as_bytes()),
        ("paste", b"a\r"),
        ("paste raw", b"a\n"),
        ("focus", b""),
        ("click", b""),
        ("wheel", b""),
    ]
    .map(|(name, bytes)| (name, bytes.to_vec()))
    .to_vec();
    for (name, bytes) in changes {
        let Some(entry) = sent.iter_mut().find(|(n, _)| n == name) else {
            panic!("no input is named {name:?}");
        };
        entry.1 = bytes.to_vec();
    }
    sent
}

/// Feeds `program` to `t`, then checks what `t` and a copy of its modes send against `fresh_but(changes)`. The bytes
/// are written out because `Terminal` encodes through the copy: comparing the two alone would prove nothing.
#[track_caller]
fn assert_sends(mut t: Terminal, program: &str, changes: &[Expect]) {
    let before = t.input_modes();
    feed(&mut t, program.as_bytes());
    let want = fresh_but(changes);
    assert_eq!(sent!(&t), want, "the terminal after {program:?}");
    assert_eq!(sent!(&t.input_modes()), want, "the copy after {program:?}");
    assert_eq!(
        sent!(&before),
        fresh_but(&[]),
        "a copy from before {program:?} stays as it was"
    );
}

const BRACKETED_PASTE: Expect = ("paste", b"\x1b[200~a\r\x1b[201~");
const BRACKETED_PASTE_RAW: Expect = ("paste raw", b"\x1b[200~a\n\x1b[201~");

#[test]
fn input_modes_encode_like_the_terminal() {
    assert_eq!(InputModes::default(), terminal(10, 2).input_modes());
    assert_eq!(sent!(&InputModes::default()), fresh_but(&[]));

    let alone: [(&str, &[Expect]); 11] = [
        ("\x1b[?1h", &[("up", b"\x1bOA")]),
        ("\x1b=", &[("keypad 5", b"\x1bOu")]),
        (
            "\x1b[>1u",
            &[("escape", b"\x1b[27u"), ("ctrl+1", b"\x1b[49;5u")],
        ),
        // Every key escape-coded, with its text: the only flags that change text with no key.
        (
            "\x1b[>24u",
            &[
                ("escape", b"\x1b[27u"),
                ("enter", b"\x1b[13u"),
                ("keypad 5", b"\x1b[57404u"),
                ("ctrl+1", b"\x1b[49;5u"),
                ("text", b"\x1b[0;;233u"),
            ],
        ),
        // Alternate scroll is on in a fresh terminal, and only the alternate screen shows it.
        ("\x1b[?1049h", &[("wheel", b"\x1b[A")]),
        ("\x1b[?1049h\x1b[?1007l", &[]),
        (
            "\x1b[?1000h\x1b[?1006h",
            &[("click", b"\x1b[<0;1;1M"), ("wheel", b"\x1b[<64;1;1M")],
        ),
        ("\x1b[?1004h", &[("focus", b"\x1b[I")]),
        ("\x1b[?2004h", &[BRACKETED_PASTE, BRACKETED_PASTE_RAW]),
        ("\x1b[20h", &[("enter", b"\r\n")]),
        ("\x1b[>4;2m", &[("ctrl+1", b"\x1b[27;5;49~")]),
    ];
    for (program, changes) in alone {
        assert_sends(terminal(10, 2), program, changes);
    }

    let together = "\x1b[?1h\x1b=\x1b[?1049h\x1b[?1007h\x1b[?1000h\x1b[?1006h\x1b[?1004h\x1b[?2004h\x1b[20h\x1b[>4;2m";
    let reports: [Expect; 6] = [
        ("enter", b"\r\n"),
        BRACKETED_PASTE,
        BRACKETED_PASTE_RAW,
        ("focus", b"\x1b[I"),
        ("click", b"\x1b[<0;1;1M"),
        ("wheel", b"\x1b[<64;1;1M"),
    ];
    let mut changes = reports.to_vec();
    changes.extend([
        ("up", &b"\x1bOA"[..]),
        ("keypad 5", b"\x1bOu"),
        ("ctrl+1", b"\x1b[27;5;49~"),
    ]);
    assert_sends(terminal(10, 2), together, &changes);
    // A kitty flag takes the keys from DECCKM, the keypad mode and modifyOtherKeys.
    let mut changes = reports.to_vec();
    changes.extend([("escape", &b"\x1b[27u"[..]), ("ctrl+1", b"\x1b[49;5u")]);
    assert_sends(terminal(10, 2), &format!("{together}\x1b[>1u"), &changes);
}

#[test]
fn input_modes_carry_the_kitty_flags_in_force() {
    // Flags pushed on the alternate screen are that screen's own.
    let pushed = "\x1b[?1049h\x1b[>1u";
    let alternate: [Expect; 3] = [
        ("escape", b"\x1b[27u"),
        ("ctrl+1", b"\x1b[49;5u"),
        ("wheel", b"\x1b[A"),
    ];
    assert_sends(terminal(10, 2), pushed, &alternate);
    assert_sends(terminal(10, 2), &format!("{pushed}\x1b[?1049l"), &[]);

    // With the feature off a push changes nothing.
    let mut config = Config::new(Size::new(10, 2));
    config.features.kitty_keyboard = false;
    assert_sends(Terminal::new(config), "\x1b[>1u", &[]);
}
