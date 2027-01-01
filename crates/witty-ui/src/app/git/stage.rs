//! Working-copy actions and the commit editor. `files` owns path selection and `draft`
//! keeps unsent text in this tab and worktree. The `tests` exercise the actual egui controls.

use super::write::{Context, Footer, Intent, modal};
use crate::chrome;
use crate::hover::Hover as _;
use egui::{Button, Ui};
use witty_protocol::write::stage::{Action, Details, Request};

mod draft;
mod files;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct State {
    open: bool,
    loading: bool,
    data: Option<Details>,
    draft: draft::Draft,
    picker: Option<files::Picker>,
    error: Option<&'static str>,
}

impl State {
    #[cfg(test)]
    pub(super) fn test_draft(&mut self) {
        self.draft.offer("private draft");
    }

    pub(super) fn active(&self) -> bool {
        self.open || self.picker.is_some()
    }
    pub(super) fn dirty(&self) -> bool {
        self.draft.dirty()
    }

    pub(super) fn reset(&mut self) {
        self.open = false;
        self.loading = false;
        self.data = None;
        self.picker = None;
        self.error = None;
        self.draft.reset();
    }

    pub(super) fn details(&mut self, _id: u64, answer: &Details) {
        if self.open {
            self.loading = false;
            self.error = None;
            self.draft.defaults(answer);
            if self.draft.amending()
                && !self.dirty()
                && let Some(message) = &answer.previous_message
            {
                self.draft.offer(message);
            }
            self.data = Some(answer.clone());
        }
    }

    pub(super) fn finished(&mut self, request: &Request, success: bool) {
        match request {
            Request::Commit(submitted) => {
                if success && self.draft.wire().as_ref() == Ok(submitted.as_ref()) {
                    *self = Self::default();
                }
            }
            Request::Compose { .. } => {
                self.loading = false;
                if !success {
                    self.error = Some(
                        "Could not load commit details. You can retry without losing your draft.",
                    );
                }
            }
            Request::Files { .. } | Request::Partial { .. } | Request::TrashRepository(_) => {}
        }
    }

    pub(super) fn compose(&mut self) -> Option<Intent> {
        if self.loading {
            return None;
        }
        self.picker = None;
        self.open = true;
        self.loading = true;
        self.error = None;
        Some(Intent::Stage(Request::Compose { template: None }))
    }

    pub(super) fn message(&mut self, ui: &mut Ui, cx: &Context<'_>, tall: bool) {
        self.draft.summary(ui, cx);
        if tall {
            self.draft
                .body(ui, cx, (ui.available_height() - 40.).max(32.), false);
        }
    }

    pub(super) fn amend(&mut self, ui: &mut Ui, cx: &Context<'_>) {
        self.draft.amend(ui, cx, None);
    }

    pub(super) fn commit_label(&self, cx: &Context<'_>) -> String {
        if self.draft.amending() {
            "Amend…".to_string()
        } else {
            format!("Commit ({})…", files::count(cx.data, Action::Unstage))
        }
    }

    fn messages(&mut self, ui: &mut Ui) -> Option<Intent> {
        let info = self.data.as_ref()?;
        let mut request = None;
        ui.horizontal_wrapped(|ui| {
            if !info.recent.is_empty() {
                ui.menu_button("Recent messages", |ui| {
                    ui.set_max_width(340.0);
                    for message in &info.recent {
                        let subject = message.lines().next().unwrap_or_default();
                        if ui.add(Button::new(subject).truncate()).clicked() {
                            self.draft.offer(message);
                            ui.close();
                        }
                    }
                });
            }
            if let Some(path) = &info.template
                && ui
                    .add_enabled(!self.loading, Button::new("Load template"))
                    .hover_text(path.as_str())
                    .clicked()
            {
                self.loading = true;
                request = Some(Intent::Stage(Request::Compose {
                    template: Some(path.clone()),
                }));
            }
            if self.draft.amending()
                && let Some(message) = &info.previous_message
                && ui.button("Use HEAD message").clicked()
            {
                self.draft.offer(message);
            }
        });
        request
    }

    fn editor(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        footer: &mut Footer<'_, ()>,
    ) -> Option<Intent> {
        let staged = files::count(cx.data, Action::Unstage);
        cx.heading(ui, "Commit changes");
        ui.label(format!("{}  ·  {staged} staged", cx.data.branch));
        if self.loading {
            ui.colored_label(cx.c.dim, "Reading commit details…");
        }
        if let Some(error) = self.error {
            ui.colored_label(cx.c.warn_text, error);
            if !self.loading && ui.button("Reload details").clicked() {
                return self.compose();
            }
        }
        if let Some(intent) = self.messages(ui) {
            return Some(intent);
        }
        self.draft.editor(ui, cx);
        if let Some(info) = &self.data {
            self.draft.options(ui, cx, info);
            ui.add_space(8.);
            self.draft.identity(ui, cx, info);
            ui.add_space(8.);
        }
        if staged == 0 && !self.draft.amending() {
            ui.colored_label(cx.c.dim, "Stage changes or amend the current commit.");
        }
        let enabled = !self.loading
            && self
                .data
                .as_ref()
                .is_some_and(|info| self.draft.allowed(cx, info, staged));
        let title = if self.draft.amending() {
            "Review amend"
        } else {
            "Review commit"
        };
        footer.review(title, enabled.then_some(()));
        None
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if !self.active() {
            return None;
        }
        let mut intent = None;
        let (submitted, dismissed) = ui
            .push_id(("commit", cx.tab), |ui| {
                modal(ui, "stage", cx.c, 700., |ui, footer| {
                    chrome::check_box_style_to(ui.style_mut(), cx.c);
                    if let Some(picker) = &mut self.picker {
                        picker.draw(ui, cx, footer);
                    } else {
                        intent = self.editor(ui, cx, footer);
                    }
                    footer.close = if self.open && self.dirty() {
                        "Keep draft and close"
                    } else {
                        "Close"
                    };
                    None
                })
            })
            .inner;
        if submitted.is_some() {
            intent = if let Some(picker) = &self.picker {
                picker.submit()
            } else {
                match self.draft.wire() {
                    Ok(commit) => Some(Intent::Stage(Request::Commit(Box::new(commit)))),
                    Err(err) => {
                        self.error = Some(err);
                        None
                    }
                }
            };
        }
        if dismissed || matches!(intent, Some(Intent::Stage(Request::Files { .. }))) {
            self.reset();
        }
        intent
    }
}
