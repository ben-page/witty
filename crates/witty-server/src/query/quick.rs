//! Quick selection scans one row with bounded wrap context per lock acquisition.

use super::Answer;
use witty_protocol::{MAX_QUICK_MATCHES, Pos, QuickMatchView};
use witty_term::TermState;

pub(super) struct Scan {
    expressions: witty_protocol::QuickExpressions,
    patterns: Option<Box<witty_core::QuickPatterns>>,
    top: Pos,
    row: u16,
    matches: Vec<QuickMatchView>,
}

impl Scan {
    pub(super) fn new(top: Pos, expressions: witty_protocol::QuickExpressions) -> Self {
        Self {
            expressions,
            patterns: None,
            top,
            row: 0,
            matches: Vec::new(),
        }
    }

    /// A client that bypasses settings validation still gets only the
    /// built-ins when its list is invalid.
    pub(super) fn prepare(&mut self) {
        // The session prepares every row. Consume even an invalid list
        // once and keep a valid matcher and its caches for later rows.
        if !self.expressions.is_empty() {
            let expressions = std::mem::take(&mut self.expressions);
            self.patterns = witty_core::QuickPatterns::compile(expressions.as_slice())
                .ok()
                .map(Box::new);
        }
    }

    pub(super) fn step(&mut self, state: &TermState) -> Option<Answer> {
        if state.viewport_start() != Some(self.top) {
            return Some(Answer::Quick(Vec::new()));
        }
        let room = MAX_QUICK_MATCHES - self.matches.len();
        self.matches.extend(
            state
                .quick_select_with(self.row, room, self.patterns.as_deref_mut())
                .into_iter()
                .map(|m| QuickMatchView {
                    range: m.range,
                    link: m.link,
                }),
        );
        self.row += 1;
        (self.row >= state.size().1 || self.matches.len() == MAX_QUICK_MATCHES)
            .then(|| Answer::Quick(std::mem::take(&mut self.matches)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_protocol::{ScreenView, WireText};

    #[test]
    fn prepare_consumes_the_pattern_list_once_per_viewport_even_on_failure() {
        for (pattern, valid) in [("TASK-[0-9]+", true), ("[", false)] {
            let mut scan = Scan::new(
                Pos::new(ScreenView::Primary, 1, 0),
                [WireText::cut(pattern)].into(),
            );
            scan.prepare();
            assert!(scan.expressions.is_empty());
            let first = scan.patterns.as_deref().map(std::ptr::from_ref);
            assert_eq!(first.is_some(), valid);
            // A session prepares again before every row.
            scan.prepare();
            assert_eq!(scan.patterns.as_deref().map(std::ptr::from_ref), first);
        }
    }
}
