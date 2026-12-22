//! Replies to queries: device attributes, status reports and mode reports.

use crate::config::ReplyKind;
use crate::ops::Ctx;
use crate::state::{AnsiMode, DecMode, Modes, Screen, State};

/// The `Pm` value of a DECRPM reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModeReport {
    NotRecognized = 0,
    Set = 1,
    Reset = 2,
    PermanentlyReset = 4,
}

impl ModeReport {
    fn of(on: bool) -> Self {
        if on { Self::Set } else { Self::Reset }
    }
}

/// Answers `ESC Z` like DA1.
pub(crate) fn decid(ctx: &mut Ctx<'_>) {
    primary_attributes(ctx);
}

/// Answers DA1 (`CSI c`, `CSI 0 c`) with the configured identity.
pub(crate) fn primary_attributes(ctx: &mut Ctx<'_>) {
    let parameters: Vec<String> = ctx
        .state
        .config
        .identity
        .da1
        .iter()
        .map(u16::to_string)
        .collect();
    let text = format!("\x1b[?{}c", parameters.join(";"));
    ctx.reply(ReplyKind::PrimaryAttributes, text.as_bytes());
}

/// Answers DA2 (`CSI > c`, `CSI > 0 c`) with the configured terminal kind and version.
pub(crate) fn secondary_attributes(ctx: &mut Ctx<'_>) {
    let identity = &ctx.state.config.identity;
    let text = format!("\x1b[>{};{};0c", identity.da2_kind, identity.da2_version);
    ctx.reply(ReplyKind::SecondaryAttributes, text.as_bytes());
}

/// XTVERSION reports the workspace version the host uses in `TERM_PROGRAM_VERSION`.
pub(crate) fn version(ctx: &mut Ctx<'_>) {
    let version = ctx.state.config.identity.version;
    if ctx.state.config.replies.contains(ReplyKind::Version)
        && version.len() <= 64
        && version.bytes().all(|b| b.is_ascii_graphic())
    {
        let text = format!("\x1bP>|Witty({version})\x1b\\");
        ctx.reply(ReplyKind::Version, text.as_bytes());
    }
}

/// Answers DSR 5 (`CSI 5 n`): the terminal is OK.
pub(crate) fn status(ctx: &mut Ctx<'_>) {
    ctx.reply(ReplyKind::Status, b"\x1b[0n");
}

/// Answers DSR 6 (`CSI 6 n`) with the cursor position, relative to the top margin in origin mode.
pub(crate) fn cursor_position(ctx: &mut Ctx<'_>) {
    let origin = ctx.state.modes.dec(DecMode::Origin);
    let (row, col) = cursor_report(ctx.screen(), origin);
    let text = format!("\x1b[{row};{col}R");
    ctx.reply(ReplyKind::CursorPosition, text.as_bytes());
}

/// DECXCPR uses the same coordinates as DSR 6, with an explicit page number.
pub(crate) fn extended_cursor_position(ctx: &mut Ctx<'_>) {
    let origin = ctx.state.modes.dec(DecMode::Origin);
    let (row, col) = cursor_report(ctx.screen(), origin);
    let text = format!("\x1b[?{row};{col};1R");
    ctx.reply(ReplyKind::CursorPosition, text.as_bytes());
}

/// XTQMODKEYS returns the control that would restore the current modifyOtherKeys level.
pub(crate) fn modify_other_keys(ctx: &mut Ctx<'_>) {
    let level = ctx.state.modes.modify_other_keys().level();
    let text = format!("\x1b[>4;{level}m");
    ctx.reply(ReplyKind::ModeReport, text.as_bytes());
}

/// DECRQSS reports the active setting, or a negative reply without any echoed request bytes.
pub(crate) fn status_string(ctx: &mut Ctx<'_>, query: &[u8]) {
    use crate::encode::{push_decimal, write_sgr};
    let state = &ctx.state;
    let screen = state.screens.active();
    let mut out = b"\x1bP1$r".to_vec();
    match query {
        b"m" => write_sgr(&mut out, state.styles.get(screen.cursor.pen())),
        b" q" => {
            push_decimal(&mut out, state.cursor_style.code().unwrap_or(0));
            out.extend_from_slice(b" q");
        }
        b"s" => {
            push_decimal(&mut out, u32::from(screen.margins.left) + 1);
            out.push(b';');
            push_decimal(&mut out, u32::from(screen.margins.right) + 1);
            out.push(b's');
        }
        b"r" => {
            let margins = &screen.margins;
            push_decimal(&mut out, u32::from(margins.top) + 1);
            out.push(b';');
            push_decimal(&mut out, u32::from(margins.bottom) + 1);
            out.push(b'r');
        }
        b"*|" => {
            push_decimal(&mut out, u32::from(screen.grid.size().rows()));
            out.extend_from_slice(b"*|");
        }
        b">4m" => {
            out.extend_from_slice(b">4;");
            out.push(b'0' + state.modes.modify_other_keys().level());
            out.push(b'm');
        }
        _ => out[2] = b'0',
    }
    out.extend_from_slice(b"\x1b\\");
    ctx.reply(ReplyKind::ModeReport, &out);
}

/// Reports ANSI mode number `mode` (DECRQM, `CSI Pm $ p`).
pub(crate) fn request_ansi_mode(ctx: &mut Ctx<'_>, mode: u16) {
    let report = ansi_mode_report(&ctx.state.modes, mode);
    let text = format!("\x1b[{mode};{}$y", report as u8);
    ctx.reply(ReplyKind::ModeReport, text.as_bytes());
}

/// Reports DEC private mode number `mode` (DECRQM, `CSI ? Pm $ p`).
pub(crate) fn request_dec_mode(ctx: &mut Ctx<'_>, mode: u16) {
    let report = dec_mode_report(&ctx.state.modes, mode);
    let text = format!("\x1b[?{mode};{}$y", report as u8);
    ctx.reply(ReplyKind::ModeReport, text.as_bytes());
}

/// Reports the text area size in characters (`CSI 18 t`): `CSI 8 ; rows ; cols t`.
pub(crate) fn text_area_size(ctx: &mut Ctx<'_>) {
    let size = ctx.screen().grid.size();
    let text = format!("\x1b[8;{};{}t", size.rows(), size.cols());
    ctx.reply(ReplyKind::TextAreaSize, text.as_bytes());
}

/// XTWINOPS reports dimensions in height, width order. Keep detached terminals with
/// no previous resize silent rather than answering probes with a fictitious size.
pub(crate) fn pixel_size(ctx: &mut Ctx<'_>, cell: bool) {
    let (code, width, height) = if cell {
        let Some((w, h)) = ctx.state.cell_pixels else {
            return;
        };
        (6, u32::from(w), u32::from(h))
    } else {
        let Some((w, h)) = ctx.state.text_pixels() else {
            return;
        };
        (4, w, h)
    };
    let text = format!("\x1b[{code};{height};{width}t");
    ctx.reply(ReplyKind::TextAreaSize, text.as_bytes());
}

/// Mode 2048. Every enable reports the size, also when the mode was on already, so what was owed is settled.
pub(crate) fn set_size_reports(ctx: &mut Ctx<'_>, on: bool) {
    ctx.state.modes.set_dec(DecMode::SizeReports, on);
    if on {
        ctx.state.size_report_due = false;
        let report = size_report(ctx.state);
        ctx.reply(ReplyKind::TextAreaSize, &report);
    }
}

/// The in-band size report: `CSI 48 ; rows ; cols ; height ; width t`, with zero pixels while the host has no cell
/// metrics.
pub(crate) fn size_report(state: &State) -> Vec<u8> {
    let size = state.config.size;
    let (width, height) = state.text_pixels().unwrap_or_default();
    format!("\x1b[48;{};{};{height};{width}t", size.rows(), size.cols()).into_bytes()
}

fn ansi_mode_report(modes: &Modes, mode: u16) -> ModeReport {
    match AnsiMode::from_number(mode) {
        Some(known) => ModeReport::of(modes.ansi(known)),
        None if matches!(mode, 1 | 5 | 7 | 10 | 11 | 13..=19) => ModeReport::PermanentlyReset,
        None => ModeReport::NotRecognized,
    }
}

fn dec_mode_report(modes: &Modes, mode: u16) -> ModeReport {
    match DecMode::from_number(mode) {
        Some(known) => ModeReport::of(modes.dec(known)),
        None if mode == 8 => ModeReport::PermanentlyReset,
        None => ModeReport::NotRecognized,
    }
}

/// The cursor's 1-based `(row, col)` for a cursor position report; with `origin` the row is relative to the top
/// margin. A pending wrap still reports the last column.
fn cursor_report(screen: &Screen, origin: bool) -> (u16, u16) {
    let top = if origin { screen.margins.top } else { 0 };
    (
        (screen.cursor.row() + 1).saturating_sub(top),
        screen
            .cursor
            .col()
            .saturating_sub(if origin { screen.margins.left } else { 0 })
            + 1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Size;

    #[test]
    fn cursor_report_is_origin_relative() {
        let mut screen = Screen::new(Size::new(10, 5), 0);
        screen.margins.top = 1;
        screen.margins.bottom = 3;
        screen.cursor.move_to(2, 4);
        assert_eq!(cursor_report(&screen, true), (2, 5));
        assert_eq!(cursor_report(&screen, false), (3, 5));
    }
}
