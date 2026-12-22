//! Flag emoji in legacy cell widths: two regional indicators in neighbouring one-cell cells.
//!
//! Without mode 2027 a flag is two characters of one cell each, and the grid keeps them so: the
//! cursor, copying, selecting and overwriting see two cells. Only the drawing joins them, as one
//! glyph over both cells, when the emoji font has the flag ([`Atlas::flag`](crate::atlas::Atlas)).
//!
//! Indicators pair from the start of their run, as in Unicode's text segmentation (UAX #29, GB12
//! and GB13), so `🇬🇧🇫🇷` never shows the flag of `🇧🇫`. A run may begin before the row does; each
//! row's [`FlagLead`] says where its first cell stands.

use witty_protocol::{DecodedCell, flags};

/// Where a row's first cell stands in a run of regional indicators that began before the row.
/// It matters only when that cell is one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlagLead {
    /// It starts a pair: nothing before it needs a partner.
    #[default]
    First,
    /// It is the second half of a pair whose first half is not on the row, so it is drawn alone.
    Second,
    /// The text before it is not known. Its run is drawn as letters rather than guess a flag.
    Unknown,
}

/// The regional indicator that is all of `cell`'s text, in one cell. Not one with zero-width
/// characters (they end a pair), nor a mode 2027 cluster.
pub(crate) fn indicator(cell: &DecodedCell) -> Option<char> {
    // Every regional indicator is F0 9F 87 A6..BF: most cells are refused by length.
    let &[0xF0, 0x9F, 0x87, 0xA6..=0xBF] = cell.text.as_bytes() else {
        return None;
    };
    if cell.style.flags & flags::WIDE != 0 {
        return None;
    }
    cell.text.chars().next()
}

/// Where the cell after `before` stands, `before` being the row's cells up to it and `lead` the
/// row's own lead.
pub(crate) fn lead_after(before: &[DecodedCell], lead: FlagLead) -> FlagLead {
    let run = before
        .iter()
        .rev()
        .take_while(|c| indicator(c).is_some())
        .count();
    let start = if run == before.len() {
        lead
    } else {
        FlagLead::First
    };
    match start {
        FlagLead::First if run % 2 == 1 => FlagLead::Second,
        FlagLead::Second if run % 2 == 1 => FlagLead::First,
        start => start,
    }
}

/// Finds the pairs of a row, asked for each column in order.
pub(crate) struct FlagPairs {
    next: FlagLead,
}

impl FlagPairs {
    /// The pairs of a row whose first cell stands at `lead`.
    pub(crate) fn new(lead: FlagLead) -> Self {
        Self { next: lead }
    }

    /// The pair that starts at `col`, if one does.
    pub(crate) fn at(&mut self, cells: &[DecodedCell], col: usize) -> Option<(char, char)> {
        let Some(first) = cells.get(col).and_then(indicator) else {
            self.next = FlagLead::First;
            return None;
        };
        match self.next {
            FlagLead::First => {
                self.next = FlagLead::Second;
                let second = cells.get(col + 1).and_then(indicator)?;
                Some((first, second))
            }
            FlagLead::Second => {
                self.next = FlagLead::First;
                None
            }
            FlagLead::Unknown => None,
        }
    }
}

#[cfg(test)]
mod tests;
