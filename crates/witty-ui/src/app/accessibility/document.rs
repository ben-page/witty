//! What a reader has of the terminal's text, and the steps that bring it up to date.
//!
//! AccessKit's AT-SPI adapter compares the whole text before and after each tree and reports one removal and one
//! insertion for everything between the first difference and the last. Text that scrolled differs at both ends,
//! so in one tree all of it is removed and inserted again. [`Document`] gives such a change in two trees: one
//! without the rows that left, then one with the rows that came. The removal goes first, so the places in the
//! insertion's event are still right when a reader looks them up.
//!
//! Text that is not new, the history and what a resize uncovers, must not be inserted at all. The adapter compares
//! nothing where either tree has no text runs, so such a change goes through a tree without any.

use std::rc::Rc;

use witty_protocol::TerminalId;

use super::rows::{Caret, Row};

/// How long new lines stay as they are, so that a reader finds them where their event says.
const SETTLE: f64 = 0.1;
/// The longest a screen stays when each one replaces the whole of the last: nobody follows that output.
const FLOOD: f64 = 0.5;

/// Rows a reader can get, from the top, and the caret among them.
#[derive(Clone, Default)]
pub(super) struct Screen {
    /// How many rows of the terminal's view are above the first.
    pub first: u16,
    pub rows: Vec<Rc<Row>>,
    pub caret: Option<Caret>,
}

/// What a screen is of. Text is compared only between two screens of the same place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub term: TerminalId,
    pub alternate: bool,
    /// Columns, and the rows from the first to the end of the view.
    pub size: (u16, u16),
    /// Scrolled back into the history.
    pub history: bool,
}

/// What to do in a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Due {
    /// Read the screen and [`Document::take`] it.
    Read,
    /// The change is given in two steps and this was the second. Come again next frame.
    Stepped,
    /// Nothing for this many seconds: the reader keeps what it has.
    Wait(f64),
}

/// What a screen changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    /// A first look, another place or text that is not new.
    Moved,
    /// The same text.
    None,
    /// New output. `at_caret`: the text inserted for it ends at the caret.
    Output { at_caret: bool },
}

#[derive(Default)]
pub(super) struct Document {
    place: Option<Place>,
    shown: Screen,
    /// The second step of a change.
    next: Option<Screen>,
    /// What the reader had at the bottom when the user scrolled into the history.
    live: Option<(Place, Screen)>,
    /// How long `next` stays once it is shown, and until when what is shown does.
    stay: f64,
    until: f64,
    /// The last stay, while each screen replaced the whole of the one before.
    flood: f64,
}

impl Document {
    /// What the reader has now.
    pub(super) fn shown(&self) -> &Screen {
        &self.shown
    }

    /// Whether a second step is waiting for the next frame.
    pub(super) fn has_next(&self) -> bool {
        self.next.is_some()
    }

    /// What the frame at `now` has to do for a terminal at `place`.
    pub(super) fn due(&mut self, place: Place, now: f64) -> Due {
        let same = self.place == Some(place);
        let reachable = self
            .place
            .is_some_and(|p| (p.term, p.alternate) == (place.term, place.alternate));
        if reachable && let Some(next) = self.next.take() {
            self.shown = next;
            self.until = now + self.stay;
            return Due::Stepped;
        }
        if same && now < self.until {
            return Due::Wait(self.until - now);
        }
        Due::Read
    }

    /// Takes the terminal's `screen` at `place`.
    pub(super) fn take(&mut self, place: Place, screen: Screen, now: f64) -> Change {
        let last = self.place.replace(place);
        self.next = None;
        let Some(last) = last.filter(|l| l.term == place.term) else {
            *self = Self {
                place: Some(place),
                shown: screen,
                ..Self::default()
            };
            return Change::Moved;
        };
        if last.alternate != place.alternate {
            // A program opened or closed its own screen: all of it is news.
            let at_caret = inserts_at_caret(&self.shown, &screen);
            self.live = None;
            self.flood = 0.0;
            self.show(screen, now, SETTLE);
            return Change::Output { at_caret };
        }
        if place.history {
            if !last.history {
                self.live = Some((last, std::mem::take(&mut self.shown)));
            } else if same_rows(&self.shown, &screen) {
                self.shown = screen;
                return Change::None;
            }
            self.replace_unread(screen);
            return Change::Moved;
        }
        if last.history {
            let known = match self.live.take() {
                Some((at, shown)) if at == place => shown,
                live => up_to(screen, live.and_then(|(_, had)| last_line(&had))),
            };
            self.replace_unread(known);
            return Change::Moved;
        }
        if last.size != place.size {
            let line = last_line(&self.shown);
            self.replace_unread(up_to(screen, line));
            return Change::Moved;
        }
        self.advance(screen, now)
    }

    /// Takes new output on the live screen.
    fn advance(&mut self, mut screen: Screen, now: f64) -> Change {
        keep_blanks(&self.shown, &mut screen);
        if same_rows(&self.shown, &screen) {
            self.shown = screen;
            return Change::None;
        }
        let old = &self.shown.rows;
        let gone = screen.rows.first().map_or(0, |top| {
            old.iter().take_while(|row| row.pos < top.pos).count()
        });
        let flood = !old.is_empty() && gone == old.len();
        self.stay = if flood {
            (self.flood * 2.0).clamp(SETTLE, FLOOD)
        } else if changed_rows(&old[gone..], &screen.rows) > 1 {
            SETTLE
        } else {
            0.0
        };
        self.flood = if flood { self.stay } else { 0.0 };
        let kept = if flood {
            None
        } else if gone > 0 {
            Some(Screen {
                first: screen.first,
                rows: old[gone..].to_vec(),
                caret: self.shown.caret.filter(|c| c.row >= old[gone].pos),
            })
        } else {
            scrolled_within(&self.shown, &screen)
        };
        let Some(kept) = kept.filter(|kept| !same_rows(kept, &screen)) else {
            let at_caret = inserts_at_caret(&self.shown, &screen);
            let stay = self.stay;
            self.show(screen, now, stay);
            return Change::Output { at_caret };
        };
        let at_caret = inserts_at_caret(&kept, &screen);
        self.shown = kept;
        self.next = Some(screen);
        Change::Output { at_caret }
    }

    fn show(&mut self, screen: Screen, now: f64, stay: f64) {
        self.shown = screen;
        self.until = now + stay;
    }

    /// Goes to `screen` without an insertion.
    fn replace_unread(&mut self, screen: Screen) {
        self.shown = Screen::default();
        self.next = Some(screen);
        self.stay = SETTLE;
        self.flood = 0.0;
    }
}

/// Whether both have the same text in the same rows.
fn same_rows(a: &Screen, b: &Screen) -> bool {
    a.rows.len() == b.rows.len()
        && a.rows
            .iter()
            .zip(&b.rows)
            .all(|(a, b)| a.pos == b.pos && a.reads_as(b))
}

/// Keeps the blanks a row of `old` ended with because the caret was after them, such as a prompt's. They are
/// still there when the caret has left, and a reader would take their removal for a change.
fn keep_blanks(old: &Screen, new: &mut Screen) {
    let caret = new.caret.map(|c| c.row);
    for row in new.rows.iter_mut().filter(|row| Some(row.pos) != caret) {
        let was = old.rows.binary_search_by_key(&row.pos, |r| r.pos);
        if let Ok(was) = was.map(|i| &old.rows[i])
            && let Some(blanks) = was.text.strip_prefix(row.text.as_str())
            && was.follows == row.follows
            && blanks.bytes().all(|b| b == b' ')
        {
            *row = Rc::clone(was);
        }
    }
}

/// How many of `new`'s rows are not in `old`, which starts at the same row.
fn changed_rows(old: &[Rc<Row>], new: &[Rc<Row>]) -> usize {
    let same = old.iter().zip(new).filter(|(a, b)| a.reads_as(b)).count();
    new.len() - same
}

/// The line the last text is on.
fn last_line(screen: &Screen) -> Option<u64> {
    screen.rows.last().map(|row| row.pos.line)
}

/// `screen` down to `line`, the last one the reader had; all of it where that line is gone.
fn up_to(mut screen: Screen, line: Option<u64>) -> Screen {
    let known = |row: &Rc<Row>| line.is_some_and(|line| row.pos.line <= line);
    let keep = screen.rows.iter().take_while(|row| known(row)).count();
    if keep > 0 {
        screen.rows.truncate(keep);
        let last = screen.rows.last().map(|row| row.pos);
        screen.caret = screen.caret.filter(|c| Some(c.row) <= last);
    }
    screen
}

/// The rows `old` and `new` share when the text between some rows at the top and some at the bottom moved up or
/// down: `old` without the rows that left. `None` for any other change.
fn scrolled_within(old: &Screen, new: &Screen) -> Option<Screen> {
    let (a, b) = (&old.rows, &new.rows);
    let same = |(a, b): &(&Rc<Row>, &Rc<Row>)| a.reads_as(b);
    let top = a.iter().zip(b).take_while(same).count();
    let below = a[top..].iter().rev().zip(b[top..].iter().rev());
    let bottom = below.take_while(same).count();
    let (moved, into) = (&a[top..a.len() - bottom], &b[top..b.len() - bottom]);
    let matches = |x: &[Rc<Row>], y: &[Rc<Row>]| {
        x.iter().zip(y).all(|(x, y)| x.reads_as(y)) && x.iter().any(|row| !row.text.is_empty())
    };
    let most = moved.len().min(into.len());
    let kept = (1..most).rev().find_map(|n| {
        let (from, to) = (moved.len() - n, into.len() - n);
        if matches(&moved[from..], &into[..n]) {
            Some(from..moved.len())
        } else if matches(&moved[..n], &into[to..]) {
            Some(0..n)
        } else {
            None
        }
    })?;
    let rows: Vec<_> = a[..top]
        .iter()
        .chain(&moved[kept])
        .chain(&a[a.len() - bottom..])
        .cloned()
        .collect();
    let caret = old
        .caret
        .filter(|c| rows.iter().any(|row| row.pos == c.row));
    Some(Screen {
        first: new.first,
        rows,
        caret,
    })
}

/// Whether the text the adapter reports as inserted from `old` to `new` ends at `new`'s caret.
fn inserts_at_caret(old: &Screen, new: &Screen) -> bool {
    let (Some(caret), false) = (new.caret, old.rows.is_empty()) else {
        return false;
    };
    let ((a, _), (b, Some(row))) = (old.text(), new.text()) else {
        return false;
    };
    let caret = row + caret.bytes;
    let common = |x: &mut dyn Iterator<Item = (char, char)>| {
        x.take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>()
    };
    let start = common(&mut a.chars().zip(b.chars()));
    let end = common(&mut a[start..].chars().rev().zip(b[start..].chars().rev()));
    let end = b.len() - end;
    start < end && end == caret
}

impl Screen {
    /// The text as the adapter joins it, and where the caret's row starts in it.
    fn text(&self) -> (String, Option<usize>) {
        let mut text = String::new();
        let mut at = None;
        for (i, row) in self.rows.iter().enumerate() {
            if i > 0 && !row.goes_on_from(&self.rows[i - 1]) {
                text.push('\n');
            }
            if self.caret.is_some_and(|c| c.row == row.pos) {
                at = Some(text.len());
            }
            text.push_str(&row.text);
        }
        (text, at)
    }
}
