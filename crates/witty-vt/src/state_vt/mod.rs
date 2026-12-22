//! The state writer: VT bytes that recreate a terminal's state in a fresh terminal built from the same `Config`.
//!
//! It reads [`State`] and writes only sequences the engine already parses; nothing here runs while bytes are fed.

mod cells;
mod modes;
#[cfg(test)]
pub(crate) mod observe;
mod pending;
mod rows;
mod screen;
#[cfg(test)]
mod tests;

use crate::encode::push_csi;
use crate::grid::{Grid, Row, ScreenKind, Style};
use crate::parser::Parser;
use crate::state::{Charsets, DecMode, State, TitleState};

/// Appends to `out` the bytes that recreate `state`, and the place of the `parser` that feeds it, in a fresh terminal
/// built from the same configuration.
///
/// The order: what belongs to the primary screen alone (its saved cursor and kitty stack), then its rows; what
/// belongs to the alternate screen alone and its rows, entered and, when the primary is active, left again
/// ([`write_alternate`]); the state the active screen shares ([`write_shared`]); then the sequence the parser has not
/// finished ([`pending::write_pending`]).
///
/// Of each screen's history only the newest `cap` rows are written ([`held_rows`]): a reflow may leave more, but the
/// target reads the rows into a history held to the same cap, so it would drop the rest.
pub(crate) fn write(state: &State, parser: &Parser, dcs: &[u8], out: &mut Vec<u8>) {
    // Row replay enables clustering only for the tails of stored clusters. The live mode
    // is restored after the rows, even when the program disabled it at startup.
    if state.config.grapheme_clustering {
        modes::write_dec(out, DecMode::Graphemes, false);
    }
    let primary = state.screens.get(ScreenKind::Primary);
    let grid = &primary.grid;
    let mut writer = rows::Writer {
        styles: &state.styles,
        links: &state.links,
        pen: Style::default(),
        cwd: None,
        screen_rows: state.config.size.rows(),
    };
    let with_1048 = state.modes.dec(DecMode::SaveCursor1048);
    screen::write_screen(out, &mut writer, primary, with_1048);
    rows::write_rows(out, held_rows(grid), &mut writer);
    write_alternate(state, out, &mut writer, with_1048);
    write_shared(state, out, &mut writer);
    state.colors.overrides.write(out);
    pending::write_pending(parser, dcs, out);
}

/// The rows a target built from the same configuration holds once it has read them: the newest `cap` history rows,
/// then the grid's rows. A history a reflow left over its cap holds older rows too, which the target, held to its
/// cap, would drop.
fn held_rows(grid: &Grid) -> impl Iterator<Item = &Row> {
    let history = grid.history();
    history
        .iter()
        .skip(history.len().saturating_sub(history.cap()))
        .chain(grid.rows())
}

/// Writes the alternate screen: when it is active, the primary cursor's place (`CUP`); then entered with `?47h`, its
/// saved cursor and kitty stack, its rows from its top-left cell, then left with `?47l` when the primary is active.
///
/// It is written whether or not it is active, because `?47` and `?1049` leave its text, its saved cursor and its
/// kitty stack behind when the primary becomes active again. `?47` is the switch because it does nothing but switch:
/// `?1049h` would save the cursor over the primary's saved cursor, already written, and `?1047l` and `?1049h` clear
/// the alternate screen. `?47h` and `?47l` touch neither the primary's rows nor its history: a switch that scrolled
/// or cleared them would lose the primary's text. The switch gives the alternate screen the primary's cursor,
/// margins, tab stops and charsets, which are still those [`screen::write_screen`] requires; the active screen's own
/// are written after, by [`write_shared`]: a switch overwrites the inactive screen's, so they are not carried. The
/// primary's cursor place is the exception while the alternate screen is active: the switch leaves it there, and a
/// resize's reflow is anchored to it. Its pending wrap is not carried.
///
/// Every switch and every `?1048` set `?47`, `?1047` and `?1049` together to whether the alternate screen is
/// active, and only RIS otherwise sets them (it clears them and makes the primary active). So in the source the
/// three follow the active screen, and in the target they follow the screen these switches leave active, whichever
/// `?1048h` is written between them.
fn write_alternate(
    state: &State,
    out: &mut Vec<u8>,
    writer: &mut rows::Writer<'_>,
    with_1048: bool,
) {
    let alternate = state.screens.get(ScreenKind::Alternate);
    if state.screens.kind() == ScreenKind::Alternate {
        // The switch copies the primary's cursor and leaves it in place, where a resize's reflow is anchored to it.
        // The margins and origin mode are the defaults here, so the row is absolute, and a `CUP` ends a pending wrap.
        // The alternate's own cursor is placed later.
        let cursor = state.screens.get(ScreenKind::Primary).cursor;
        screen::write_cup(out, cursor.row(), cursor.col());
    }
    modes::write_dec(out, DecMode::AltScreen47, true);
    screen::write_screen(out, writer, alternate, with_1048);
    push_csi(out);
    out.push(b'H');
    rows::write_rows(out, held_rows(&alternate.grid), writer);
    if state.screens.kind() == ScreenKind::Primary {
        modes::write_dec(out, DecMode::AltScreen47, false);
    }
}

/// Writes the state the active screen shares, after all text, in an order where no sequence undoes an earlier one:
/// the tab stops and margins (each moves the cursor), the cursor style, the titles and the working directory, the
/// modes that change nothing printed, origin mode (it homes the cursor), the cursor's place and pending wrap (a
/// print, so under ASCII, autowrap and no IRM, or `ESC 8` when the save holds the cursor, which also restores the
/// pen and character sets), then what keeps a pending wrap: the character sets, autowrap, IRM and LNM, and the pen.
fn write_shared(state: &State, out: &mut Vec<u8>, writer: &mut rows::Writer<'_>) {
    let active = state.screens.active();
    let size = active.grid.size();
    screen::write_tabs(out, &active.tabs, size.cols());
    screen::write_margins(out, active.margins, size);
    if state.modes.dec(DecMode::LeftRightMargins) {
        modes::write_dec(out, DecMode::LeftRightMargins, true);
        if active.partial_width() {
            crate::encode::push_csi(out);
            crate::encode::push_decimal(out, u32::from(active.margins.left) + 1);
            out.push(b';');
            crate::encode::push_decimal(out, u32::from(active.margins.right) + 1);
            out.push(b's');
        }
    }
    let blink_mode = state.modes.dec(DecMode::CursorBlink);
    modes::write_cursor_style(out, state.cursor_style, blink_mode);
    write_titles(&state.title, out);
    if writer.cwd.as_deref() != state.cwd.as_deref() {
        write_cwd(out, state.cwd.as_deref());
    }
    modes::write_modes(out, &state.modes);
    modes::write_origin(out, &state.modes);
    // Under origin mode the cursor stays inside the margins, and its row counts from the top margin.
    let top = if state.modes.dec(DecMode::Origin) {
        active.margins.top
    } else {
        0
    };
    let origin = state.modes.dec(DecMode::Origin);
    let charsets = if screen::restores_place(active, origin) {
        // The save holds the cursor's place, pending wrap, pen and character sets.
        out.extend_from_slice(b"\x1b8");
        writer.pen = *writer.styles.get(active.cursor.pen());
        active.charsets
    } else {
        let left = if origin { active.margins.left } else { 0 };
        screen::write_place(
            out,
            writer,
            &active.grid,
            active.cursor,
            (top, left),
            active.last_col(),
        );
        Charsets::default()
    };
    screen::write_charsets(out, charsets, active.charsets);
    modes::write_printing_modes(out, &state.modes);
    screen::write_cursor_pen(out, writer, active.cursor);
}

/// Writes the title stack, oldest entry first, each set and then pushed (`CSI 22 t`), then the current title and
/// icon name. A name is written only when it differs from what the target holds; an empty one resets it.
fn write_titles(titles: &TitleState, out: &mut Vec<u8>) {
    let saved = titles
        .stack()
        .map(|saved| (saved.title.as_deref(), saved.icon_name.as_deref(), true));
    let current = (titles.title(), titles.icon_name(), false);
    let (mut held_title, mut held_icon_name) = (None, None);
    for (title, icon_name, push) in saved.chain([current]) {
        if held_title != title {
            write_osc(out, b"2;", title.unwrap_or_default().as_bytes());
        }
        if held_icon_name != icon_name {
            write_osc(out, b"1;", icon_name.unwrap_or_default().as_bytes());
        }
        (held_title, held_icon_name) = (title, icon_name);
        if push {
            push_csi(out);
            out.extend_from_slice(b"22t");
        }
    }
}

/// Makes the target's working directory `cwd` (`OSC 7`); `None` writes an empty one, which forgets it.
fn write_cwd(out: &mut Vec<u8>, cwd: Option<&[u8]>) {
    write_osc(out, b"7;", cwd.unwrap_or_default());
}

/// Writes `OSC head payload ST`.
fn write_osc(out: &mut Vec<u8>, head: &[u8], payload: &[u8]) {
    out.extend_from_slice(b"\x1b]");
    out.extend_from_slice(head);
    out.extend_from_slice(payload);
    out.extend_from_slice(b"\x1b\\");
}
