//! Commands operate on published revisions and snapshot-relative rows. The
//! worker builds the actual preview, including the recovery ref and exact patch.

use super::{Context, Details, Intent, Message, Mode, Page, Request, Source, State, Ui, WirePath};
use egui::{Button, TextEdit};
use witty_protocol::{WireVec, write::manage::Name};

impl State {
    pub(super) fn reset_form(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        super::revision(ui, cx, "Reset to", &mut self.at);
        ui.radio_value(
            &mut self.mode,
            Mode::Soft,
            "Soft · Keep staged and working changes",
        );
        ui.radio_value(
            &mut self.mode,
            Mode::Mixed,
            "Mixed · Reset staging and keep working files",
        );
        ui.radio_value(
            &mut self.mode,
            Mode::Hard,
            "Hard · Discard tracked local changes",
        );
        ui.colored_label(
            cx.c.warn_text,
            "A recovery ref saves the old commit. It cannot restore staged or unstaged changes.",
        );
        let at = self.at.clone()?;
        ui.button("Review reset")
            .clicked()
            .then_some(Intent::Recovery(Request::Reset {
                mode: self.mode,
                at,
            }))
    }

    pub(super) fn split(&mut self, ui: &mut Ui) -> Option<Intent> {
        let Details::Split { paths, .. } = self.answer.as_ref()? else {
            return None;
        };
        ui.label("Check paths for the first commit. All remaining paths go into the second.");
        egui::ScrollArea::vertical()
            .id_salt("paths")
            .max_height(180.)
            .show(ui, |ui| {
                for (row, path) in (0u32..).zip(paths) {
                    let mut checked = self.selected.contains(&row);
                    if ui.checkbox(&mut checked, path.as_str()).changed() {
                        if checked {
                            self.selected.insert(row);
                        } else {
                            self.selected.remove(&row);
                        }
                    }
                }
            });
        ui.label(format!("First commit · {} paths", self.selected.len()));
        ui.add(
            TextEdit::multiline(&mut self.first)
                .desired_rows(2)
                .hint_text("First commit message"),
        );
        ui.label(format!(
            "Second commit · {} paths",
            paths.len().saturating_sub(self.selected.len())
        ));
        ui.add(
            TextEdit::multiline(&mut self.second)
                .desired_rows(2)
                .hint_text("Second commit message"),
        );
        let valid = !self.selected.is_empty()
            && self.selected.len() < paths.len()
            && witty_core::git::stage::valid_text(&self.first)
            && witty_core::git::stage::valid_text(&self.second);
        let (Ok(first), Ok(second)) = (
            Message::try_new(self.first.as_str()),
            Message::try_new(self.second.as_str()),
        ) else {
            ui.label("Keep each message within 16 KiB.");
            return None;
        };
        if ui.add_enabled(valid, Button::new("Review split")).clicked() {
            let rows = WireVec::try_new(self.selected.iter().copied().collect()).ok()?;
            return Some(Intent::Recovery(Request::Split {
                rows,
                first,
                second,
            }));
        }
        None
    }

    pub(super) fn patch(&mut self, ui: &mut Ui, cx: &Context<'_>, page: Page) -> Option<Intent> {
        let export = page == Page::Export;
        if let Source::Files { rows, staged } = &self.source {
            let side = if *staged { "Staged" } else { "Unstaged" };
            let count = rows.len();
            let noun = if count == 1 { "file" } else { "files" };
            ui.label(format!("{side} changes in {count} {noun}"));
        } else if let Source::Range(range) = &self.source {
            ui.monospace(format!("From  {}", range.from.as_ref()?));
            ui.monospace(format!("To    {}", range.to));
        } else if export {
            ui.radio_value(
                &mut self.source,
                Source::Working,
                "Unstaged tracked changes",
            );
            ui.radio_value(&mut self.source, Source::Staged, "Staged changes");
            if let Some(at) = self.at.clone() {
                ui.radio_value(&mut self.source, Source::Commit(at), "Selected commit");
                if matches!(self.source, Source::Commit(_)) {
                    super::revision(ui, cx, "Commit", &mut self.at);
                    self.source = Source::Commit(self.at.clone()?);
                }
            }
        }
        if export {
            ui.label("New patch file · up to 512 KiB");
        } else {
            ui.label("Choose a patch up to 512 KiB. Review checks that it applies cleanly to the index and working files.");
        }
        ui.add(TextEdit::singleline(&mut self.path).hint_text("/absolute/path/change.patch"));
        let valid = witty_core::git::valid_folder(&self.path);
        let label = if export {
            "Review export"
        } else {
            "Check patch"
        };
        if ui.add_enabled(valid, Button::new(label)).clicked() {
            let path = WirePath::new(self.path.as_str())?;
            let r = if export {
                Request::Export {
                    path,
                    source: self.source.clone(),
                }
            } else {
                Request::Import { path }
            };
            return Some(Intent::Recovery(r));
        }
        None
    }

    pub(super) fn log(&mut self, ui: &mut Ui) -> Option<Intent> {
        let action = ui
            .horizontal_wrapped(|ui| {
                if ui.button("Reflog and saved tips").clicked() {
                    return Some(Request::Log);
                }
                if ui.button("Find lost commits").clicked() {
                    return Some(Request::Lost);
                }
                None
            })
            .inner;
        if let Some(request) = action {
            return Some(Intent::Recovery(request));
        }
        let Details::Log(entries) = self.answer.as_ref()? else {
            return None;
        };
        if entries.is_empty() {
            ui.label("No commits found.");
            return None;
        }
        ui.add(
            TextEdit::singleline(&mut self.filter).hint_text("Filter by subject, ref or commit ID"),
        );
        let filter = self.filter.to_lowercase();
        egui::ScrollArea::vertical()
            .id_salt("entries")
            .max_height(250.)
            .show(ui, |ui| {
                for e in entries {
                    let id = e.oid.as_str();
                    if !id.contains(&filter) && !e.label.to_lowercase().contains(&filter) {
                        continue;
                    }
                    let label = format!("{}   {}", super::short(id), e.label.as_str());
                    if ui
                        .selectable_label(self.at.as_ref() == Some(&e.oid), label)
                        .clicked()
                    {
                        self.at = Some(e.oid.clone());
                    }
                }
            });
        ui.weak(format!("{} entries · up to 512 per lookup", entries.len()));
        let at = self.at.clone()?;
        ui.monospace(at.as_str());
        ui.add(TextEdit::singleline(&mut self.name).hint_text("New branch name"));
        let valid = witty_core::git::manage::valid_name(&self.name);
        if ui
            .add_enabled(valid, Button::new("Review recovery"))
            .clicked()
        {
            let name = Name::try_new(self.name.as_str()).ok()?;
            return Some(Intent::Recovery(Request::Recover { at, name }));
        }
        None
    }
}
