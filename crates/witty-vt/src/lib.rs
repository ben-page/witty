//! Witty's VT engine: a byte parser, screen state, replies and input encoding.
//!
//! The crate is pure. It depends on no Witty crate, no `serde`, and does no I/O, threading or clock reads; time
//! arrives as an argument. The embedder builds a [`Terminal`], feeds it the program's output with
//! [`Terminal::feed`], reads the screen back through [`Terminal::grid`] and [`Terminal::take_damage`], and sends
//! what [`Terminal::encode_key`] and its siblings produce to the program.
//!
//! The architecture is described in `docs/engineering/witty-vt.md`.

#[macro_use]
mod flags;
mod colors;
mod config;
mod dispatch;
mod encode;
mod event;
mod grid;
mod input;
mod ops;
mod parser;
mod query;
mod state;
mod state_vt;
mod terminal;
mod width;

pub use colors::{ColorOverrides, TerminalColors};
pub use config::{Config, Features, Identity, ReplyKind, ReplyKinds, Size};
pub use event::{
    Discard, Event, MarkProtocol, Notification, NotifySource, ProgressReport, ProgressState,
    ShellMark, Sink,
};
pub use grid::{
    Attrs, Blink, Cell, CellKind, Color, DamageReport, Grid, History, LinkId, MarkKinds, Point,
    Position, Row, ScreenKind, Style, StyleId, Styles, Underline,
};
pub use input::{
    InputModes, Key, KeyEvent, KeyKind, Modifiers, MouseButton, MouseEvent, MouseKind, NamedKey,
};
pub use ops::graphics::{
    FrameOp, FrameSource, ImageAnimation, ImageFormat, ImageFrame, ImagePlacement, ImageSnapshot,
    ImageSource,
};
pub use query::{
    CaseMode, Direction, LineText, LinkAt, MarkQuery, MarkStep, MarkWalk, PatternKind, QueryError,
    RangeStep, Search, SearchError, SearchFrom, SearchStep, SpanKind, SpanStep, TextProgress,
    TextRange, TextShape, WordWalk,
};
pub use state::{
    AnsiMode, CursorShape, DecMode, Keypad, KittyFlags, Modes, ModifyOtherKeys, MouseEncoding,
    MouseTracking,
};
pub use terminal::{CursorState, Terminal};
pub use width::UNICODE_VERSION;
