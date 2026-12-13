//! The moves select mode queues for the viewport: a [`Motion`], a [`Move`]
//! as pressed, the bounded [`MoveQueue`] of them and the scroll [`Flight`]
//! asked for and not yet seen (model of [`super::SelectMode`]).

use jetty_protocol::Pos;

use super::{MAX_QUEUED_MOVES, SelectView};

/// A cursor move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
    /// Viewport rows down (negative: up).
    Rows(i32),
}

/// A move as pressed: the motion and whether Shift extended the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Move {
    pub(super) motion: Motion,
    pub(super) extend: bool,
}

/// The moves waiting for the viewport, oldest first, at most
/// [`MAX_QUEUED_MOVES`] (fixed capacity: pressing keys allocates nothing).
/// Once a press is dropped, every later press is too until the queue
/// empties, so what applies is always the first moves pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MoveQueue {
    moves: [Move; MAX_QUEUED_MOVES],
    len: usize,
    /// A press was dropped since the queue was last empty.
    overflowed: bool,
}

impl MoveQueue {
    pub(super) const EMPTY: Self = Self {
        moves: [Move {
            motion: Motion::Rows(0),
            extend: false,
        }; MAX_QUEUED_MOVES],
        len: 0,
        overflowed: false,
    };

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn front(&self) -> Option<Move> {
        self.moves[..self.len].first().copied()
    }

    /// Adds `m` behind the others; rows join the rows pressed just before
    /// them alike (Shift held or not). False, and `m` dropped, when full or
    /// when an earlier press was dropped (a join included).
    pub(super) fn push(&mut self, m: Move) -> bool {
        if self.overflowed {
            return false;
        }
        if let (Motion::Rows(n), Some(last)) = (m.motion, self.moves[..self.len].last_mut())
            && let Motion::Rows(prev) = last.motion
            && last.extend == m.extend
        {
            last.motion = Motion::Rows(prev.saturating_add(n));
            return true;
        }
        let Some(slot) = self.moves.get_mut(self.len) else {
            self.overflowed = true;
            return false;
        };
        *slot = m;
        self.len += 1;
        true
    }

    /// Replaces the first move's rows (clamped to what can still be moved).
    pub(super) fn set_front_rows(&mut self, n: i32) {
        if let Some(first) = self.moves[..self.len].first_mut() {
            first.motion = Motion::Rows(n);
        }
    }

    pub(super) fn pop_front(&mut self) -> Option<Move> {
        let first = self.front()?;
        self.moves[..self.len].rotate_left(1);
        self.len -= 1;
        if self.len == 0 {
            self.overflowed = false;
        }
        Some(first)
    }

    pub(super) fn clear(&mut self) {
        self.len = 0;
        self.overflowed = false;
    }
}

/// A scroll asked for and not yet seen in a view: where the viewport was
/// when it was asked, and when it expires.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Flight {
    /// Rows asked for (positive: back into history).
    rows: i32,
    /// The viewport's first row start then.
    top: Option<Pos>,
    /// Its display offset then.
    viewport_offset: u32,
    /// When it expires unseen.
    deadline: f64,
}

impl Flight {
    /// A flight of `rows` asked for in `v`, expiring unseen at `deadline`.
    pub(super) fn new(rows: i32, v: &SelectView<'_>, deadline: f64) -> Self {
        Self {
            rows,
            top: v.row_starts.first().copied(),
            viewport_offset: v.viewport_offset,
            deadline,
        }
    }

    /// When the flight expires unseen.
    pub(super) fn deadline(&self) -> f64 {
        self.deadline
    }

    /// Whether `v` shows the scroll landed, or that it never will. Output
    /// cannot fake a landing: at the live bottom it leaves the offset at 0
    /// (an upward scroll from there makes it positive), and a scrolled-back
    /// viewport stays on the text at its top. A viewport moved by the wheel
    /// counts as landed, so the owed rows are measured afresh.
    pub(super) fn settled(&self, v: &SelectView<'_>) -> bool {
        let moved = if self.viewport_offset == 0 {
            v.viewport_offset > 0
        } else {
            v.row_starts.first().copied() != self.top
        };
        let no_room = if self.rows > 0 {
            v.up_room() == 0
        } else {
            v.viewport_offset == 0
        };
        moved || no_room
    }
}
