//! Modes and the cursor style: the DEC and ANSI modes, the mouse, keypad and `modifyOtherKeys` settings.
//!
//! Each mode is written once, by the part of the output its effect belongs in: most come after every row; origin
//! mode just before the cursor's place (setting it homes the cursor); autowrap, IRM and LNM after the cursor's place
//! (they change how bytes print, and setting them keeps a pending wrap); `?12` with the cursor style; `?1048` with
//! the saved cursor; the alternate-screen modes with the screens.

use crate::encode::{push_csi, push_decimal};
use crate::state::{AnsiMode, CursorShape, CursorStyle, DecMode, Keypad, Modes, ModifyOtherKeys};

/// Whether [`write_modes`] writes `mode`: a mode with no effect on the bytes written after it. The match names every
/// mode, so a mode added later must be placed.
fn is_plain(mode: DecMode) -> bool {
    match mode {
        DecMode::CursorKeys
        | DecMode::Columns132
        | DecMode::MouseX10
        | DecMode::ShowCursor
        | DecMode::MouseClick
        | DecMode::MouseDrag
        | DecMode::MouseMotion
        | DecMode::FocusEvents
        | DecMode::MouseUtf8
        | DecMode::MouseSgr
        | DecMode::AlternateScroll
        | DecMode::UrgencyOnBell
        | DecMode::SixelDisplay
        | DecMode::SixelPrivatePalette
        | DecMode::SixelCursorRight
        | DecMode::BracketedPaste
        | DecMode::SyncOutput => true,
        // Origin homes the cursor and autowrap changes how text prints (`write_origin`, `write_printing_modes`);
        // `?12` is one blink state with the cursor style's (`write_cursor_style`); setting `?1048` saves the cursor,
        // so it is written in its place, with the saved cursor; the alternate-screen modes switch screens and are
        // written with the screens.
        DecMode::Origin
        | DecMode::AutoWrap
        | DecMode::CursorBlink
        | DecMode::SaveCursor1048
        | DecMode::AltScreen47
        | DecMode::AltScreen1047
        | DecMode::AltScreen1049 => false,
    }
}

/// Writes every plain DEC mode that differs from a fresh terminal's, then the keypad and `modifyOtherKeys`. The
/// mouse modes read as their tracking level and encoding, so at most one of each is written. `?2026` starts a
/// synchronized update in the target, as it did in the source; its deadline is not carried
/// (`docs/engineering/witty-vt/state-writer.md`).
pub(super) fn write_modes(out: &mut Vec<u8>, modes: &Modes) {
    let fresh = Modes::default();
    for mode in DecMode::ALL.into_iter().filter(|mode| is_plain(*mode)) {
        let on = modes.dec(mode);
        if on != fresh.dec(mode) {
            write_dec(out, mode, on);
        }
    }
    match modes.keypad() {
        Keypad::Numeric => {}
        Keypad::Application => out.extend_from_slice(b"\x1b="),
    }
    let level = match modes.modify_other_keys() {
        ModifyOtherKeys::Off => None,
        ModifyOtherKeys::Level1 => Some(b'1'),
        ModifyOtherKeys::Level2 => Some(b'2'),
    };
    if let Some(level) = level {
        push_csi(out);
        out.extend_from_slice(b">4;");
        out.push(level);
        out.push(b'm');
    }
}

/// Sets origin mode (`?6`) when `modes` has it; this homes the cursor, so the cursor's place comes after.
pub(super) fn write_origin(out: &mut Vec<u8>, modes: &Modes) {
    if modes.dec(DecMode::Origin) {
        write_dec(out, DecMode::Origin, true);
    }
}

/// Resets autowrap and sets IRM and LNM as `modes` has them: after all text, since each changes how bytes print. None
/// clears a pending wrap.
pub(super) fn write_printing_modes(out: &mut Vec<u8>, modes: &Modes) {
    if !modes.dec(DecMode::AutoWrap) {
        write_dec(out, DecMode::AutoWrap, false);
    }
    for mode in AnsiMode::ALL {
        if modes.ansi(mode) {
            push_csi(out);
            push_decimal(out, u32::from(mode.number()));
            out.push(b'h');
        }
    }
}

/// Writes the cursor style (DECSCUSR), then `?12` when `blink_mode` differs from the blink DECSCUSR left. DECSCUSR
/// and `?12` set one blink state (`ops/modes.rs`); a shape left unset is not written, which leaves the blink reset.
pub(super) fn write_cursor_style(out: &mut Vec<u8>, style: CursorStyle, blink_mode: bool) {
    let CursorStyle { shape, blink } = style;
    let ps = match shape {
        CursorShape::Unset => None,
        CursorShape::Block => Some(1),
        CursorShape::Underline => Some(3),
        CursorShape::Bar => Some(5),
    };
    // Each shape's blinking code is odd, its steady one the next.
    let ps = ps.map(|ps| if blink { ps } else { ps + 1 });
    if let Some(ps) = ps {
        push_csi(out);
        push_decimal(out, ps);
        out.extend_from_slice(b" q");
    }
    let left = ps.is_some() && blink;
    if blink_mode != left {
        write_dec(out, DecMode::CursorBlink, blink_mode);
    }
}

/// Writes `CSI ? n h` or `CSI ? n l` for `mode`.
pub(super) fn write_dec(out: &mut Vec<u8>, mode: DecMode, on: bool) {
    push_csi(out);
    out.push(b'?');
    push_decimal(out, u32::from(mode.number()));
    out.push(if on { b'h' } else { b'l' });
}
