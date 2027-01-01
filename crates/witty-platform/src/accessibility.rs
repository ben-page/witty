//! What the platform's screen readers do with a terminal.

/// Whether the screen readers of this platform say text that is inserted at a terminal's caret, without being
/// told by an announcement. On AT-SPI, Orca 51 does for a terminal with the focus: always where the insertion
/// ends at the caret, else only after some keys. Elsewhere a program has to announce its output.
pub const READERS_FOLLOW_TERMINALS: bool = cfg!(all(unix, not(target_vendor = "apple")));
