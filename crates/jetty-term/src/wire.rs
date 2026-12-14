//! Conversions between the protocol's wire types and the engine's. Every match names each wire variant, so a new
//! one is a compile error here rather than a default (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use jetty_protocol::{
    KeyCode, KeyKind, KeyName, MouseKind, Pos, ScreenView, SpanKind as WireSpanKind,
};
use jetty_vt::{Key, Modifiers, MouseButton, NamedKey, Position, ScreenKind};

/// Declares the `KeyName` to `NamedKey` mapping from one list of names, and `ALL` for tests.
macro_rules! named_key_map {
    ($($variant:ident),+ $(,)?) => {
        /// The engine's key for a wire key name; `None` for a function key outside `F1` to `F35`.
        fn named_key(name: KeyName) -> Option<NamedKey> {
            Some(match name {
                $(KeyName::$variant => NamedKey::$variant,)+
                KeyName::F(n) if (1..=35).contains(&n) => NamedKey::F(n),
                KeyName::F(_) => return None,
            })
        }

        /// Every fixed key name with the engine key it maps to.
        #[cfg(test)]
        const ALL_NAMED: &[(KeyName, NamedKey)] = &[$((KeyName::$variant, NamedKey::$variant)),+];
    };
}

named_key_map! {
        Escape, Enter, Tab, Backspace, Insert, Delete, Left, Right, Up, Down, PageUp, PageDown,
        Home, End, CapsLock, ScrollLock, NumLock, PrintScreen, Pause, Menu, Kp0, Kp1, Kp2, Kp3, Kp4,
        Kp5, Kp6, Kp7, Kp8, Kp9, KpDecimal, KpDivide, KpMultiply, KpSubtract, KpAdd, KpEnter,
        KpEqual, KpSeparator, KpLeft, KpRight, KpUp, KpDown, KpPageUp, KpPageDown, KpHome, KpEnd,
        KpInsert, KpDelete, KpBegin, MediaPlay, MediaPause, MediaPlayPause, MediaReverse, MediaStop,
        MediaFastForward, MediaRewind, MediaTrackNext, MediaTrackPrevious, MediaRecord, LowerVolume,
        RaiseVolume, MuteVolume, LeftShift, LeftControl, LeftAlt, LeftSuper, LeftHyper, LeftMeta,
        RightShift, RightControl, RightAlt, RightSuper, RightHyper, RightMeta, IsoLevel3Shift,
        IsoLevel5Shift,
}

/// The engine's key event for the wire's, or `None` for a function key outside `F1` to `F35`.
#[must_use]
pub(crate) fn key_event(ev: &jetty_protocol::KeyEvent) -> Option<jetty_vt::KeyEvent> {
    let key = match ev.key {
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Named(name) => Key::Named(named_key(name)?),
    };
    let kind = match ev.kind {
        KeyKind::Press => jetty_vt::KeyKind::Press,
        KeyKind::Repeat => jetty_vt::KeyKind::Repeat,
        KeyKind::Release => jetty_vt::KeyKind::Release,
    };
    Some(jetty_vt::KeyEvent {
        key,
        mods: modifiers(ev.mods),
        kind,
        text: ev.text.as_str().to_owned(),
        shifted: ev.shifted,
        base_layout: ev.base_layout,
    })
}

/// The engine's modifiers for kitty's modifier bits; bits the engine has no modifier for are dropped.
#[must_use]
pub(crate) fn modifiers(bits: u8) -> Modifiers {
    Modifiers::from_bits_truncate(bits)
}

/// The engine's mouse event for the wire's, or `None` when the wire describes one the engine cannot
/// (a button other than 0 to 2 on a press or release).
///
/// `MouseEvent::mods` bit layout: bit 0 shift, bit 1 alt, bit 2 ctrl. For `Move` events a button
/// other than 0 to 2 means no button is held.
#[must_use]
pub(crate) fn mouse_event(ev: jetty_protocol::MouseEvent) -> Option<jetty_vt::MouseEvent> {
    let button = match ev.button {
        0 => Some(MouseButton::Left),
        1 => Some(MouseButton::Middle),
        2 => Some(MouseButton::Right),
        _ => None,
    };
    let (kind, button) = match ev.kind {
        MouseKind::Press => (jetty_vt::MouseKind::Press, button?),
        MouseKind::Release => (jetty_vt::MouseKind::Release, button?),
        MouseKind::Move => (
            jetty_vt::MouseKind::Move,
            button.unwrap_or(MouseButton::None),
        ),
        MouseKind::WheelUp => (jetty_vt::MouseKind::Press, MouseButton::WheelUp),
        MouseKind::WheelDown => (jetty_vt::MouseKind::Press, MouseButton::WheelDown),
    };
    Some(jetty_vt::MouseEvent {
        kind,
        button,
        row: ev.row,
        col: ev.col,
        mods: modifiers(ev.mods),
    })
}

/// The wire's position for the engine's.
#[must_use]
pub(crate) fn to_wire(p: Position) -> Pos {
    let screen = match p.screen() {
        ScreenKind::Primary => ScreenView::Primary,
        ScreenKind::Alternate => ScreenView::Alternate,
    };
    Pos::new(screen, p.line(), p.offset())
}

/// The engine's position for the wire's. A forged position names nothing; queries answer `Gone`.
#[must_use]
pub(crate) fn from_wire(p: Pos) -> Position {
    Position::new(screen_kind(p.screen), p.line, p.offset)
}

/// The engine's search start for the wire's.
#[must_use]
pub(crate) fn search_from(from: jetty_protocol::SearchFrom) -> jetty_vt::SearchFrom {
    match from {
        jetty_protocol::SearchFrom::At(at) => jetty_vt::SearchFrom::At(from_wire(at)),
        jetty_protocol::SearchFrom::Edge(screen) => jetty_vt::SearchFrom::Edge(screen_kind(screen)),
    }
}

/// The engine's screen for the wire's.
fn screen_kind(screen: ScreenView) -> ScreenKind {
    match screen {
        ScreenView::Primary => ScreenKind::Primary,
        ScreenView::Alternate => ScreenKind::Alternate,
    }
}

/// The engine's span kind for the wire's.
#[must_use]
pub(crate) fn span_kind(kind: WireSpanKind) -> jetty_vt::SpanKind {
    match kind {
        WireSpanKind::Word => jetty_vt::SpanKind::Word,
        WireSpanKind::Line => jetty_vt::SpanKind::Line,
    }
}

/// The engine's pattern kind for the wire's.
#[must_use]
pub(crate) fn pattern_kind(kind: jetty_protocol::PatternKind) -> jetty_vt::PatternKind {
    match kind {
        jetty_protocol::PatternKind::Literal => jetty_vt::PatternKind::Literal,
        jetty_protocol::PatternKind::Regex => jetty_vt::PatternKind::Regex,
    }
}

/// The engine's case mode for the wire's.
#[must_use]
pub(crate) fn case_mode(case: jetty_protocol::CaseMode) -> jetty_vt::CaseMode {
    match case {
        jetty_protocol::CaseMode::Sensitive => jetty_vt::CaseMode::Sensitive,
        jetty_protocol::CaseMode::Insensitive => jetty_vt::CaseMode::Insensitive,
        jetty_protocol::CaseMode::Smart => jetty_vt::CaseMode::Smart,
    }
}

/// The engine's search direction for the wire's.
#[must_use]
pub(crate) fn direction(direction: jetty_protocol::Direction) -> jetty_vt::Direction {
    match direction {
        jetty_protocol::Direction::Forward => jetty_vt::Direction::Forward,
        jetty_protocol::Direction::Backward => jetty_vt::Direction::Backward,
    }
}

#[cfg(test)]
mod tests;
