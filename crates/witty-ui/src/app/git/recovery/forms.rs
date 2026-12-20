//! Commands operate on published revisions and snapshot-relative rows. The
//! worker builds the actual preview, including the recovery ref and exact patch.

use super::super::write::Footer;
use super::{Context, Details, Intent, Message, Mode, Page, Request, Source, State, Ui, WirePath};
use egui::TextEdit;
use witty_protocol::WireVec;

impl State {
    pub(super) fn reset_form(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        footer: &mut Footer<'_>,
    ) -> Option<Intent> {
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
        footer.review(
            "Review reset",
            self.at.clone().map(|at| {
                Intent::Recovery(Request::Reset {
                    mode: self.mode,
                    at,
                })
            }),
        );
        None
    }

    pub(super) fn split(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        footer: &mut Footer<'_>,
    ) -> Option<Intent> {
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
        crate::chrome::text_field(
            ui,
            cx.c,
            TextEdit::multiline(&mut self.first)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text("First commit message"),
        );
        ui.label(format!(
            "Second commit · {} paths",
            paths.len().saturating_sub(self.selected.len())
        ));
        crate::chrome::text_field(
            ui,
            cx.c,
            TextEdit::multiline(&mut self.second)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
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
        footer.review(
            "Review split",
            WireVec::try_new(self.selected.iter().copied().collect())
                .ok()
                .filter(|_| valid)
                .map(|rows| {
                    Intent::Recovery(Request::Split {
                        rows,
                        first,
                        second,
                    })
                }),
        );
        None
    }

    pub(super) fn patch(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        page: Page,
        footer: &mut Footer<'_>,
    ) -> Option<Intent> {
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
        ui.label("Patch path");
        crate::chrome::text_field(
            ui,
            cx.c,
            TextEdit::singleline(&mut self.path)
                .desired_width(f32::INFINITY)
                .hint_text("/absolute/path/change.patch"),
        );
        let valid = witty_core::git::valid_folder(&self.path);
        let label = if export {
            "Review export"
        } else {
            "Check patch"
        };
        footer.review(
            label,
            WirePath::new(self.path.as_str())
                .filter(|_| valid)
                .map(|path| {
                    Intent::Recovery(if export {
                        Request::Export {
                            source: self.source.clone(),
                            path,
                        }
                    } else {
                        Request::Import { path }
                    })
                }),
        );
        None
    }
}
