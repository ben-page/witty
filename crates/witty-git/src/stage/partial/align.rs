//! Preserve the positions of complete pairs selected out of a larger replacement.
//! Git groups removals before additions. Keeping the omitted removals as context
//! would put every selected addition after that context. Match offsets only for
//! equal-size runs with identical choices on each side. Independent choices retain
//! their original order. The extra storage is bounded by the number of picks.

use super::{Lines, Problem, scan};
use std::collections::BTreeMap;

type Pairs<'a> = BTreeMap<(u8, u32), scan::Row<'a>>;

#[derive(Default)]
struct Side<'a> {
    count: usize,
    picked: Vec<(usize, scan::Row<'a>)>,
}

impl<'a> Side<'a> {
    fn add(&mut self, row: scan::Row<'a>, lines: &Lines<'_>) {
        if lines.contains_key(&(row.sign, row.number)) {
            self.picked.push((self.count, row));
        }
        self.count += 1;
    }
}

fn flush<'a>(old: &mut Side<'a>, new: &mut Side<'a>, result: &mut Pairs<'a>) {
    if old.count == new.count
        && old.count > old.picked.len()
        && !old.picked.is_empty()
        && old
            .picked
            .iter()
            .map(|x| x.0)
            .eq(new.picked.iter().map(|x| x.0))
    {
        for ((_, before), (_, after)) in old.picked.drain(..).zip(new.picked.drain(..)) {
            let left = (b'-', before.number);
            let right = (b'+', after.number);
            result.insert(left, after);
            result.insert(right, before);
        }
    }
    old.picked.clear();
    new.picked.clear();
    old.count = 0;
    new.count = 0;
}

pub(super) fn pairs<'a>(full: &'a [u8], selected: &Lines<'_>) -> Result<Pairs<'a>, Problem> {
    let mut pairs = Pairs::new();
    if selected.keys().next().map(|key| key.0) == selected.keys().next_back().map(|key| key.0) {
        return Ok(pairs);
    }
    let (mut old, mut new) = (Side::default(), Side::default());
    scan::walk(full, true, |r| {
        match r.sign {
            b'-' => old.add(r, selected),
            b'+' => new.add(r, selected),
            _ => flush(&mut old, &mut new, &mut pairs),
        }
        Ok(())
    })?;
    flush(&mut old, &mut new, &mut pairs);
    Ok(pairs)
}
