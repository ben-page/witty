//! What a new read of the file does to the profile rows: the reload rule
//! ([`ProfilesDraft::rebase`]), the undoing of an edit the new file
//! clashes with ([`ProfilesDraft::undo`]), and of every edit while a file
//! error locks the list ([`ProfilesDraft::undo_all`]).

use jetty_config::Profile;

use super::{ProfilesDraft, Row, RowId};

/// A row a reload keeps: its old place, the row, its profile now, and its
/// place in the file's new list (`None`: the file removed it).
type Kept = (usize, Row, Profile, Option<usize>);

impl ProfilesDraft {
    /// Adopts `new`, a new read of the file's list. A row follows the
    /// file's profile of its `was` name, unless edited: then the edit stays
    /// and its `was` becomes the file's. A row the file no longer has goes
    /// if unedited, and stays as an added row if edited. If the user did not
    /// add, delete or move rows, the order follows the file, new profiles
    /// taking their places (a kept row the file removed keeps its own).
    /// Otherwise the user's order stays and new profiles go at the end.
    /// Profiles the user deleted stay deleted.
    pub(in crate::settings_dialog) fn rebase(&mut self, new: &[Profile]) {
        let in_place = self.rows.len() == self.base.len()
            && self
                .rows
                .iter()
                .zip(&self.base)
                .all(|(r, b)| r.was_name() == Some(b.name.as_str()));
        let deleted: Vec<String> = self
            .base
            .iter()
            .filter(|b| {
                !self
                    .rows
                    .iter()
                    .any(|r| r.was_name() == Some(b.name.as_str()))
            })
            .map(|b| b.name.clone())
            .collect();
        let mut kept: Vec<Kept> = Vec::new();
        for (i, (row, now)) in self.rows.iter().zip(&self.now).enumerate() {
            let edited = row.is_edited(now);
            let at = row
                .was_name()
                .and_then(|name| new.iter().position(|f| f.name == name));
            let was = at.map(|j| new[j].clone());
            let now = match at {
                Some(j) if !edited => new[j].clone(),
                None if !edited => continue,
                _ => now.clone(),
            };
            kept.push((i, Row { id: row.id, was }, now, at));
        }
        let added: Vec<usize> = (0..new.len())
            .filter(|&j| !kept.iter().any(|k| k.3 == Some(j)) && !deleted.contains(&new[j].name))
            .collect();
        let mut out: Vec<(Row, Profile)> = Vec::with_capacity(kept.len() + added.len());
        if in_place {
            for (j, f) in new.iter().enumerate() {
                if let Some(k) = kept.iter().position(|k| k.3 == Some(j)) {
                    let (_, row, now, _) = kept.remove(k);
                    out.push((row, now));
                } else if added.contains(&j) {
                    out.push(self.file_row(f));
                }
            }
            // Left: the edited rows the file removed, each back at its place.
            for (i, row, now, _) in kept {
                out.insert(i.min(out.len()), (row, now));
            }
        } else {
            out.extend(kept.into_iter().map(|(_, row, now, _)| (row, now)));
            for f in added.iter().filter_map(|&j| new.get(j)) {
                out.push(self.file_row(f));
            }
        }
        (self.rows, self.now) = out.into_iter().unzip();
        self.base = new.to_vec();
    }

    /// A new row for the file's profile `p`, unedited.
    fn file_row(&mut self, p: &Profile) -> (Row, Profile) {
        let row = Row {
            id: self.fresh_id(),
            was: Some(p.clone()),
        };
        (row, p.clone())
    }

    /// Drops the edit of the row at `i`, noting it: the row goes back to
    /// the file's profile, or goes if the file does not have it. The name
    /// the row had and the name it has now (`None`: it went). `None` for a
    /// row that is not edited.
    pub(in crate::settings_dialog) fn undo(
        &mut self,
        i: usize,
    ) -> Option<(String, Option<String>)> {
        if !self.is_edited(i) {
            return None;
        }
        let dropped = self.now[i].name.clone();
        let id = self.rows[i].id;
        let back = if let Some(was) = self.rows[i].was.clone() {
            let name = was.name.clone();
            self.now[i] = was;
            Some(name)
        } else {
            self.now.remove(i);
            self.rows.remove(i);
            None
        };
        let row = back.is_some().then_some(id);
        self.note(
            row,
            format!(
                "config.toml changed \"{}\"; your changes to it were undone.",
                back.as_deref().unwrap_or(&dropped)
            ),
        );
        Some((dropped, back))
    }

    /// Adopts `new` with every edit dropped, as a reload with an error in
    /// `[keys]`, `[[profiles]]` or `[menus]` does: the list is the file's. Each
    /// profile the user changed is noted `note(name)`, by the name the file
    /// last had for it: an edited or added row, a row out of the file's order
    /// (the user moved it, or one past it) and a profile the user deleted. A
    /// change the new file made is not the user's, so is not noted.
    pub(in crate::settings_dialog) fn undo_all(
        &mut self,
        new: &[Profile],
        note: impl Fn(&str) -> String,
    ) {
        let mut names: Vec<&str> = Vec::new();
        for (row, now) in self.rows.iter().zip(&self.now) {
            if row.is_edited(now) {
                names.push(row.was_name().unwrap_or(&now.name));
            }
        }
        // The file's profiles in the draft's order, against the file's.
        let order: Vec<&str> = self.rows.iter().filter_map(Row::was_name).collect();
        let file = self
            .base
            .iter()
            .map(|b| b.name.as_str())
            .filter(|n| order.contains(n));
        names.extend(
            order
                .iter()
                .zip(file)
                .filter(|(a, b)| **a != *b)
                .map(|(a, _)| *a),
        );
        names.extend(
            self.base
                .iter()
                .filter(|b| !self.rows.iter().any(|r| r.was_name() == Some(&b.name)))
                .map(|b| b.name.as_str()),
        );
        let notes: Vec<(String, String)> = names
            .into_iter()
            .map(|name| (name.to_owned(), note(name)))
            .collect();
        self.adopt(new.to_vec());
        for (name, n) in notes {
            let row = self.rows.iter().find(|r| r.was_name() == Some(&name));
            self.note(row.map(|r| r.id), n);
        }
    }

    /// Adds `note`, about the row `row`, to the notes, once.
    fn note(&mut self, row: Option<RowId>, note: String) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
            self.note_rows.push(row);
        }
    }
}
