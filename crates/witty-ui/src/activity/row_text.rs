//! The text a row shows: its mark, its command cut to one line and its
//! duration. Pure; held apart from [`super::ActivityPanel`], which only
//! stores what these produce.

use witty_protocol::{ActivityEntryView, EntryStateView};

/// Longest command a row shows, in characters (an ellipsis marks the cut).
const MAX_COMMAND_CHARS: usize = 200;

/// What a row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowText {
    /// ✓ passed, ✗ failed, ⋯ running, ■ interrupted.
    pub mark: char,
    /// The command's first line, cut at 200 characters; an ellipsis marks
    /// a cut or further lines.
    pub command: String,
    /// How long it ran ("0.1s", "4.2s", "1m 03s", "1h 02m"); while running,
    /// the time so far ("12s (running)", or "(running)" with no start time);
    /// empty when an ended entry has no duration.
    pub duration: String,
}

/// The text of entry `e`'s row; `now_unix_ms` (wall-clock milliseconds since
/// the Unix epoch) times a running entry.
#[must_use]
pub fn row_text(e: &ActivityEntryView, now_unix_ms: u64) -> RowText {
    let mark = match e.state {
        EntryStateView::Passed => '✓',
        EntryStateView::Failed { .. } => '✗',
        EntryStateView::Interrupted => '■',
        EntryStateView::Running => '⋯',
    };
    let duration = if e.state == EntryStateView::Running {
        running_duration(e, now_unix_ms)
    } else {
        ended_duration(e)
    };
    RowText {
        mark,
        command: command_text(&e.command),
        duration,
    }
}

/// A running entry's time so far at `now_unix_ms`: "12s (running)", or
/// "(running)" with no start time.
#[must_use]
pub fn running_duration(e: &ActivityEntryView, now_unix_ms: u64) -> String {
    e.started_unix_ms.map_or_else(
        || "(running)".to_owned(),
        |start| {
            let secs = now_unix_ms.saturating_sub(start) / 1000;
            let so_far = if secs < 60 {
                format!("{secs}s")
            } else {
                long_duration(secs)
            };
            format!("{so_far} (running)")
        },
    )
}

/// An ended entry's duration; empty while it runs or with none.
pub(super) fn ended_duration(e: &ActivityEntryView) -> String {
    match (e.state, e.duration_ms) {
        (EntryStateView::Running, _) | (_, None) => String::new(),
        (_, Some(ms)) => duration_text(ms),
    }
}

/// "4.2s" under a minute (rounded to tenths), else [`long_duration`].
fn duration_text(ms: u64) -> String {
    let tenths = ms.saturating_add(50) / 100;
    if tenths < 600 {
        format!("{}.{}s", tenths / 10, tenths % 10)
    } else {
        long_duration(ms.saturating_add(500) / 1000)
    }
}

/// "1m 03s" under an hour, else "1h 02m".
fn long_duration(secs: u64) -> String {
    if secs < 3600 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        let mins = secs / 60;
        format!("{}h {:02}m", mins / 60, mins % 60)
    }
}

/// The first non-blank line of `command`, cut at [`MAX_COMMAND_CHARS`],
/// with an ellipsis for a cut or further lines.
pub(super) fn command_text(command: &str) -> String {
    let mut lines = command.trim().lines();
    let first = lines.next().unwrap_or_default().trim_end();
    let mut out: String = first.chars().take(MAX_COMMAND_CHARS).collect();
    if lines.next().is_some() || first.chars().nth(MAX_COMMAND_CHARS).is_some() {
        out.push('…');
    }
    out
}
