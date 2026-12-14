//! A history over its cap round trips as its newest cap rows.

use super::*;

#[test]
fn a_history_over_its_cap_round_trips_as_its_newest_cap_rows() {
    // Six 10-column lines in a full six-row history, then narrowed to 5 columns: the reflow keeps all twelve rows it
    // made (`History::REFLOW_CAP_MULTIPLE`), twice the cap.
    let mut source = crate::Terminal::new(small());
    let now = std::time::Instant::now();
    let lines: Vec<String> = (0..10)
        .map(|n| format!("{n}{n}{n}{n}{n}{n}{n}{n}{n}{n}"))
        .collect();
    source.feed(
        lines.join("\r\n").as_bytes(),
        now,
        &mut crate::event::Discard,
    );
    source.resize(Size::new(5, 4));
    let held = source.grid().history().len();
    assert!(held > 6, "the reflow kept {held} rows, not over the cap");

    let written = source.state_as_vt();
    let (_, _, state) = source.observe_parts();
    let mut target = crate::Terminal::new(state.config.clone());
    target.feed(&written, now, &mut crate::event::Discard);

    // The target's history is held to its cap as it reads the rows: the oldest `held - 6` are lost, the rest match.
    let (want, got) = (
        super::super::observe::observe(&source),
        super::super::observe::observe(&target),
    );
    assert_eq!(got.primary.history.len(), 6, "the target holds its cap");
    assert_eq!(got.primary.history[..], want.primary.history[held - 6..]);
    assert_eq!(got.primary.rows, want.primary.rows, "the screen is whole");
}
