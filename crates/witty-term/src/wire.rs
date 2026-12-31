//! Conversions between the protocol's wire types and the engine's. Every match names each wire variant, so a new
//! one is a compile error here rather than a default (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use witty_protocol::{
    KeyCode, KeyKind, KeyName, MouseKind, Pos, ScreenView, SpanKind as WireSpanKind,
};
use witty_vt::{Key, Modifiers, MouseButton, NamedKey, Position, ScreenKind};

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
pub(crate) fn key_event(ev: &witty_protocol::KeyEvent) -> Option<witty_vt::KeyEvent> {
    let key = match ev.key {
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Named(name) => Key::Named(named_key(name)?),
    };
    let kind = match ev.kind {
        KeyKind::Press => witty_vt::KeyKind::Press,
        KeyKind::Repeat => witty_vt::KeyKind::Repeat,
        KeyKind::Release => witty_vt::KeyKind::Release,
    };
    Some(witty_vt::KeyEvent {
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
pub(crate) fn mouse_event(ev: witty_protocol::MouseEvent) -> Option<witty_vt::MouseEvent> {
    let button = match ev.button {
        0 => Some(MouseButton::Left),
        1 => Some(MouseButton::Middle),
        2 => Some(MouseButton::Right),
        _ => None,
    };
    let (kind, button) = match ev.kind {
        MouseKind::Press => (witty_vt::MouseKind::Press, button?),
        MouseKind::Release => (witty_vt::MouseKind::Release, button?),
        MouseKind::Move => (
            witty_vt::MouseKind::Move,
            button.unwrap_or(MouseButton::None),
        ),
        MouseKind::WheelUp => (witty_vt::MouseKind::Press, MouseButton::WheelUp),
        MouseKind::WheelDown => (witty_vt::MouseKind::Press, MouseButton::WheelDown),
    };
    Some(witty_vt::MouseEvent {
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
pub(crate) fn search_from(from: witty_protocol::SearchFrom) -> witty_vt::SearchFrom {
    match from {
        witty_protocol::SearchFrom::At(at) => witty_vt::SearchFrom::At(from_wire(at)),
        witty_protocol::SearchFrom::Edge(screen) => witty_vt::SearchFrom::Edge(screen_kind(screen)),
    }
}

/// The engine's screen for the wire's.
fn screen_kind(screen: ScreenView) -> ScreenKind {
    match screen {
        ScreenView::Primary => ScreenKind::Primary,
        ScreenView::Alternate => ScreenKind::Alternate,
    }
}

/// The engine query corresponding to a wire span.
pub(crate) enum SpanQuery {
    Text(witty_vt::SpanKind),
    Marks(witty_vt::MarkQuery),
}

#[must_use]
pub(crate) fn span_kind(kind: WireSpanKind) -> SpanQuery {
    match kind {
        WireSpanKind::Word => SpanQuery::Text(witty_vt::SpanKind::Word),
        WireSpanKind::Line => SpanQuery::Text(witty_vt::SpanKind::Line),
        WireSpanKind::PreviousPrompt => SpanQuery::Marks(witty_vt::MarkQuery::PreviousPrompt),
        WireSpanKind::PreviousFailed => SpanQuery::Marks(witty_vt::MarkQuery::PreviousFailed),
        WireSpanKind::NextPrompt => SpanQuery::Marks(witty_vt::MarkQuery::NextPrompt),
        WireSpanKind::CommandPrompt => SpanQuery::Marks(witty_vt::MarkQuery::CommandPrompt),
        WireSpanKind::CommandOutput => SpanQuery::Marks(witty_vt::MarkQuery::CommandOutput),
        WireSpanKind::LastCommandOutput => SpanQuery::Marks(witty_vt::MarkQuery::LastCommandOutput),
    }
}

/// The engine's pattern kind for the wire's.
#[must_use]
pub(crate) fn pattern_kind(kind: witty_protocol::PatternKind) -> witty_vt::PatternKind {
    match kind {
        witty_protocol::PatternKind::Literal => witty_vt::PatternKind::Literal,
        witty_protocol::PatternKind::Regex => witty_vt::PatternKind::Regex,
    }
}

/// The engine's case mode for the wire's.
#[must_use]
pub(crate) fn case_mode(case: witty_protocol::CaseMode) -> witty_vt::CaseMode {
    match case {
        witty_protocol::CaseMode::Sensitive => witty_vt::CaseMode::Sensitive,
        witty_protocol::CaseMode::Insensitive => witty_vt::CaseMode::Insensitive,
        witty_protocol::CaseMode::Smart => witty_vt::CaseMode::Smart,
    }
}

/// The engine's search direction for the wire's.
#[must_use]
pub(crate) fn direction(direction: witty_protocol::Direction) -> witty_vt::Direction {
    match direction {
        witty_protocol::Direction::Forward => witty_vt::Direction::Forward,
        witty_protocol::Direction::Backward => witty_vt::Direction::Backward,
    }
}

#[cfg(test)]
mod tests;
