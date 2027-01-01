//! Positions in a terminal's text, and the ranges and spans that name them.
//!
//! A [`Pos`] mirrors the engine's position: it counts cells within a logical line, so it survives a resize and
//! names the same text until the engine evicts it.

use serde::{Deserialize, Serialize};

/// Which screen a position is on.
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
pub enum ScreenView {
    /// The primary screen, with its scrollback.
    #[default]
    Primary,
    /// The alternate screen.
    Alternate,
}

/// A cell's place in the terminal's text: a screen, a logical line, and a cell offset within it.
///
/// Positions order by screen, then line, then offset: the order the text reads in.
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
pub struct Pos {
    /// The screen.
    pub screen: ScreenView,
    /// The logical line. Numbers rise down the text but are not consecutive.
    pub line: u64,
    /// The cell offset within the logical line.
    pub offset: u32,
}

impl Pos {
    /// The position at `offset` cells into `line` of `screen`.
    #[must_use]
    pub fn new(screen: ScreenView, line: u64, offset: u32) -> Self {
        Self {
            screen,
            line,
            offset,
        }
    }
}

/// A run of text between two positions.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PosRange {
    /// The first cell.
    pub start: Pos,
    /// The last cell, included.
    pub end: Pos,
}

impl PosRange {
    /// The range from `start` to `end`, both included.
    #[must_use]
    pub fn new(start: Pos, end: Pos) -> Self {
        Self { start, end }
    }
}

/// What a span request selects around a position.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpanKind {
    /// The word at the position.
    #[default]
    Word,
    /// The whole logical line.
    Line,
    /// Nearest shell prompt strictly above the starting row, as a single cell.
    PreviousPrompt,
    /// Nearest shell prompt strictly below the starting row, as a single cell.
    NextPrompt,
    /// The prompt at or above the starting row, as a single cell.
    CommandPrompt,
    /// Output of the command at the starting row.
    CommandOutput,
    /// Output at the live cursor, or of the previous command at a fresh prompt.
    LastCommandOutput,
    /// Nearest failed command that starts strictly above the starting row, as a single cell.
    PreviousFailed,
}

/// Two-letter labels cover up to this many visible matches.
pub const MAX_QUICK_MATCHES: usize = 26 * 26;

/// A visible quick-select result. Resolve a link again before opening it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickMatchView {
    /// Inclusive positions of the label's text.
    pub range: PosRange,
    /// Whether to offer opening via the standard link resolver.
    pub link: bool,
}

/// Optional user-defined, copy-only Quick Select patterns.
pub type QuickExpressions = crate::WireVec<
    crate::WireText<{ witty_core::MAX_QUICK_PATTERN_BYTES }>,
    { witty_core::MAX_QUICK_PATTERNS },
>;
