//! Each row's [`FlagLead`]: which flag letters pair across the start of a row. Child of `grid.rs`,
//! whose private fields it reads and writes.

use super::{GridView, mark};
use crate::flag::{FlagLead, indicator, lead_after};

impl GridView {
    /// Where row `r`'s first cell stands in a run of flag letters (regional indicators).
    #[must_use]
    pub fn flag_lead(&self, r: u16) -> FlagLead {
        self.flag_leads
            .get(usize::from(r))
            .copied()
            .unwrap_or_default()
    }

    /// Where the cell at `col` of row `r` stands in a run of flag letters; `cols` asks for the
    /// cell after the row.
    #[must_use]
    pub fn flag_lead_at(&self, r: u16, col: u16) -> FlagLead {
        let row = self.row(r);
        let before = &row[..usize::from(col).min(row.len())];
        lead_after(before, self.flag_lead(r))
    }

    /// Sets where row `r`'s first cell stands, marking the row dirty when that changes it.
    pub fn set_flag_lead(&mut self, r: u16, lead: FlagLead) {
        if let Some(old) = self.flag_leads.get_mut(usize::from(r))
            && *old != lead
        {
            *old = lead;
            mark(&mut self.marked, &mut self.dirty_rows, r);
        }
    }

    /// Works out every row's lead from the cells; call it once they are written. `continues(r)`
    /// says whether row `r` goes on with the text of the row above (for row 0, text above the
    /// grid). Reads one cell of a row that does not start with a flag letter.
    pub fn set_flag_leads(&mut self, continues: impl Fn(u16) -> bool) {
        for r in 0..self.rows {
            let split = self.row(r).first().is_some_and(|c| indicator(c).is_some()) && continues(r);
            let lead = match r.checked_sub(1) {
                _ if !split => FlagLead::First,
                Some(above) => self.flag_lead_at(above, self.cols),
                None => FlagLead::Unknown,
            };
            self.set_flag_lead(r, lead);
        }
    }
}
