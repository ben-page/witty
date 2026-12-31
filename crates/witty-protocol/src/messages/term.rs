//! Terminal modes, mouse and cursor state, and the screen update.

use crate::{EncodedRow, Pos, TerminalId};
use serde::{Deserialize, Serialize};

/// Which mouse events the terminal application asked to receive.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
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

/// The host palette and OSC colors of one terminal. Missing slots use window defaults.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ScreenColors {
    /// Default foreground after OSC 10.
    pub foreground: Option<[u8; 3]>,
    /// Default background after OSC 11.
    pub background: Option<[u8; 3]>,
    /// Cursor after OSC 12.
    pub cursor: Option<[u8; 3]>,
    /// Selection background.
    pub selection: Option<[u8; 3]>,
    /// Host palette, indexed in ANSI order.
    pub ansi: Option<[[u8; 3]; 16]>,
    /// OSC 4 colors that supersede the host palette and extended colors.
    pub indexed: crate::WireVec<(u8, [u8; 3]), 256>,
    /// DEC reverse video.
    pub reverse: bool,
}

/// A screen update for one terminal.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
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
    pub viewport_offset: u32,
    /// Lines of scrollback available.
    pub history: u32,
    /// The position of each viewport row's first cell, one per row. A cell's position is its row's start plus its
    /// column. `None` when they are the ones this session last sent for the terminal (a client keeps the last set
    /// it received); every full update carries them (`Some`).
    pub row_starts: Option<Vec<Pos>>,
    /// The oldest position the update's screen holds: its first history row, or its top row with no history. A
    /// selection starting before it has been evicted.
    pub oldest: Pos,
    /// Replacement visible image snapshot. None retains the preceding snapshot even on a full text update.
    pub images: Option<Box<crate::ImageSnapshot>>,
    /// Replacement palette, including a reset to defaults. None keeps the last palette even on a full update.
    pub colors: Option<Box<ScreenColors>>,
    /// The viewport rows that belong to the prompt or command line of a failed command, in ascending order. `None`
    /// when they are the ones this session last sent for the terminal; every full update carries them.
    pub failed_rows: Option<Vec<u16>>,
}
