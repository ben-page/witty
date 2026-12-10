//! Terminal modes, mouse and cursor state, and the screen update.

use crate::{EncodedRow, Pos, TerminalId};
use serde::{Deserialize, Serialize};

/// Which mouse events the terminal application asked to receive.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum MouseMode {
    /// No mouse reporting.
    #[default]
    Off,
    /// Button presses and releases.
    Click,
    /// Plus motion while a button is held.
    Drag,
    /// All motion.
    Motion,
}

/// Terminal modes. The client reads `mouse` and `alt_screen`; the server
/// encodes input (since `PROTO_VERSION` 10), so the other fields are filled
/// truthfully but no longer drive the client.
// Independent terminal mode switches (programs set each one on its own); a state machine would not model them.
#[allow(clippy::struct_excessive_bools)]
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Modes {
    /// Application cursor keys.
    pub app_cursor: bool,
    /// Application keypad.
    pub app_keypad: bool,
    /// Bracketed paste.
    pub bracketed_paste: bool,
    /// Alternate screen active.
    pub alt_screen: bool,
    /// Mouse reporting mode.
    pub mouse: MouseMode,
    /// SGR mouse encoding.
    pub sgr_mouse: bool,
    /// Focus in/out reporting.
    pub focus_events: bool,
}

/// Cursor shape.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum CursorShape {
    /// Filled block.
    #[default]
    Block,
    /// Vertical bar.
    Beam,
    /// Underline.
    Underline,
    /// The program chose no shape; the client draws its configured cursor style.
    Unset,
}

/// Cursor position and appearance.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct CursorView {
    /// Viewport row.
    pub row: u16,
    /// Viewport column.
    pub col: u16,
    /// Whether the cursor is shown.
    pub visible: bool,
    /// Cursor shape.
    pub shape: CursorShape,
}

/// What happened to a mouse button or wheel.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum MouseKind {
    /// Button pressed.
    #[default]
    Press,
    /// Button released.
    Release,
    /// Pointer moved.
    Move,
    /// Wheel up.
    WheelUp,
    /// Wheel down.
    WheelDown,
}

/// A mouse event in terminal cell coordinates.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct MouseEvent {
    /// What happened.
    pub kind: MouseKind,
    /// Button number (0 left, 1 middle, 2 right).
    pub button: u8,
    /// Cell column.
    pub col: u16,
    /// Cell row.
    pub row: u16,
    /// Modifier bits (1 shift, 2 alt, 4 ctrl).
    pub mods: u8,
}

/// A screen update for one terminal.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[non_exhaustive]
pub struct TermUpdate {
    /// The terminal.
    pub term: TerminalId,
    /// Update sequence number, echoed back in `FrameDone`.
    pub seq: u64,
    /// Viewport columns.
    pub cols: u16,
    /// Viewport rows.
    pub rows: u16,
    /// Rows that changed (all rows if `full`).
    pub changed: Vec<EncodedRow>,
    /// True if `changed` replaces the whole viewport.
    pub full: bool,
    /// Cursor state.
    pub cursor: CursorView,
    /// Terminal modes.
    pub modes: Modes,
    /// Lines scrolled back from the bottom (0 = live).
    pub display_offset: u32,
    /// Lines of scrollback available.
    pub history: u32,
    /// Retired in `PROTO_VERSION` 10: always 0. Positions ([`Pos`]) replace
    /// epochs; they survive a resize and a clear.
    pub epoch: u32,
    /// Retired in `PROTO_VERSION` 10: always 0 (see [`TermUpdate::row_starts`]).
    pub scrolled: u64,
    /// The position of each viewport row's first cell, one per row. A cell's position is its row's start plus its
    /// column.
    pub row_starts: Vec<Pos>,
    /// The oldest position the update's screen holds: its first history row, or its top row with no history. A
    /// selection starting before it has been evicted.
    pub oldest: Pos,
}
