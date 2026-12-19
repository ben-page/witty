//! Activity belongs in the right-hand pane. Every modal shares one decision path
//! with Escape and outside clicks declining a review or authentication request.
use super::super::{Action, View, remote::Page};
use super::{Context, Intent, Prompt, State, modal};
use crate::chrome::ChromeColors;
use egui::{Button, Label, RichText, TextEdit, Ui};
use witty_protocol::{
    GitSnapshot, TabId, WireText,
    review::Oid,
    write::{Command, Prompt as Kind, Review},
};

impl<'a> Context<'a> {
    pub(in crate::app::git) fn new(
        tab: TabId,
        view: &View,
        data: &'a GitSnapshot,
        commit: Option<&'a Oid>,
        background: Option<&'a str>,
        c: &'a ChromeColors,
    ) -> Self {
        Self {
            tab,
            data,
            c,
            generation: view.generation,
            selected: view.selected(),
            commit,
            patch: view.patch_id,
            background,
        }
    }
}

impl State {
    pub(super) fn form_open(&self) -> bool {
        self.stage.active()
            || self.integration.active()
            || self.manage.active()
            || self.rewrite.active()
            || self.recovery.active()
            || self.extensions.active()
            || self.local.active()
            || self.remote.active()
    }
    pub(in crate::app::git) fn active(&self) -> bool {
        self.running || self.form_open() || self.show_details
    }

    pub(in crate::app::git) fn file(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        row: u32,
        staged: bool,
    ) -> Option<Intent> {
        if self.running {
            return None;
        }
        if cx.data.files.get(row as usize)?.conflict {
            self.integration.conflict(ui, cx, row)
        } else {
            self.stage.file(ui, cx, row, staged)
        }
    }
    pub(in crate::app::git) fn transport(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        busy: bool,
    ) -> Option<Action> {
        ui.add_enabled_ui(!busy && !self.running && !self.show_details, |ui| {
            [Page::Push, Page::Pull, Page::Fetch]
                .into_iter()
                .find_map(|page| {
                    if (page != Page::Pull || !cx.data.bare)
                        && transport_button(ui, page, cx.c).clicked()
                    {
                        return Some(self.remote.show(cx, page, None));
                    }
                    None
                })
                .map(Action::from)
        })
        .inner
    }

    fn quiet_result(&self) -> bool {
        self.outcome
            .as_ref()
            .is_some_and(|out| out.success && !out.uncertain && out.open.is_none())
    }

    pub(in crate::app::git) fn tools(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        busy: bool,
    ) -> Option<Action> {
        if self.quiet_result() && ui.button("Last Git result…").clicked() {
            self.show_details = true;
            ui.close();
        }
        ui.add_enabled_ui(!busy && !self.running && !self.show_details, |ui| {
            self.rewrite
                .button(ui, cx)
                .or_else(|| self.recovery.button(ui, cx))
                .or_else(|| self.extensions.button(ui, cx))
                .or_else(|| self.local.button(ui, cx))
                .map(Action::from)
        })
        .inner
    }

    pub(in crate::app::git) fn buttons(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        busy: bool,
    ) -> Option<Action> {
        let mut action = None;
        if let Some(name) = cx.background {
            ui.weak(format!("Fetching {name} every 5 min"));
        }
        if self.integration.dirty() || cx.data.ongoing.is_some() {
            ui.separator();
            action = ui
                .add_enabled_ui(!busy && !self.active(), |ui| {
                    self.integration.operation(ui, cx)
                })
                .inner
                .map(Action::from)
                .or(action);
        }
        self.status(ui, cx.c).or(action)
    }

    pub(in crate::app::git) fn status(&mut self, ui: &mut Ui, c: &ChromeColors) -> Option<Action> {
        if self.review.is_some() || self.prompt.is_some() {
            return None;
        }
        if self.running {
            return ui
                .horizontal(|ui| {
                    ui.spinner();
                    let mut result = None;
                    if self.operation != 0 && ui.button("Cancel").clicked() {
                        result = Some(Intent::Control(Command::Cancel(self.operation)).into());
                    }
                    ui.add(Label::new(&self.progress).truncate());
                    result
                })
                .inner;
        }
        if self.quiet_result() {
            return None;
        }
        let outcome = self.outcome.as_ref()?;
        let mut close = false;
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            let color = if outcome.uncertain {
                c.warn_text
            } else if outcome.success {
                c.status_text.done
            } else {
                c.error_text
            };
            let first = outcome.message.lines().next().unwrap_or_default();
            let end = first.floor_char_boundary(first.len().min(140));
            ui.colored_label(color, &first[..end])
                .on_hover_text(outcome.message.as_str());
            if let Some(path) = &outcome.open {
                if ui.button("Open in Next Tab").clicked() {
                    action = Some(Intent::Open(path.clone()).into());
                }
                if ui.button("New Terminal Here").clicked() {
                    action = Some(Intent::Shell(path.clone()).into());
                }
            }
            if (outcome.uncertain
                || end < outcome.message.len()
                || !outcome.detail.is_empty()
                || outcome.commit.is_some())
                && ui.button("Details…").clicked()
            {
                self.show_details = true;
            }
            close = ui.small_button("Dismiss").clicked();
        });
        if close {
            self.outcome = None;
        }
        action
    }

    pub(in crate::app::git) fn overlay(
        &mut self,
        ui: &mut Ui,
        tab: TabId,
        view: &View,
        c: &ChromeColors,
    ) -> Option<Action> {
        if self.operation != 0 {
            if let Some(question) = &mut self.prompt {
                return question.ask(ui, self.operation, c).map(Action::from);
            }
            if let Some(review) = &self.review {
                // Keep the server's prepared operation, generation checks and cancellation path.
                if self.direct_index && !review.destructive && review.watch.is_none() {
                    return Some(Intent::Control(Command::Confirm(self.operation)).into());
                }
                return decision(ui, review, self.operation, &mut self.review_page, c)
                    .map(Action::from);
            }
        }
        if self.running {
            return None;
        }
        if self.show_details {
            self.details(ui, c);
            return None;
        }
        let data = &view.board.as_ref()?.data;
        let cx = Context::new(
            tab,
            view,
            data,
            view.review.here.commit.as_ref(),
            self.background.as_deref(),
            c,
        );
        ui.scope(|ui| {
            if self.rewrite.active() {
                return self.rewrite.draw(ui, &cx);
            }
            if self.recovery.active() {
                return self.recovery.draw(ui, &cx);
            }
            if self.extensions.active() {
                return self.extensions.draw(ui, &cx);
            }
            if self.local.active() {
                return self.local.draw(ui, &cx);
            }
            if self.stage.active() {
                self.stage.draw(ui, &cx)
            } else if self.integration.active() {
                self.integration.draw(ui, &cx)
            } else if self.manage.active() {
                self.manage.draw(ui, &cx)
            } else {
                self.remote.draw(ui, &cx)
            }
        })
        .inner
        .map(Action::from)
    }

    fn details(&mut self, ui: &Ui, c: &ChromeColors) {
        let Some(outcome) = &self.outcome else {
            self.show_details = false;
            return;
        };
        let mut close = false;
        let (_, dismiss) = modal(ui, "git-outcome", |ui| {
            ui.heading(if outcome.success {
                "Git completed"
            } else {
                "Git could not finish"
            });
            ui.label(outcome.message.as_str());
            if outcome.uncertain {
                ui.colored_label(c.warn_text,"Check the working copy and affected refs before retrying. Some changes may have been applied.");
            }
            if let Some(id) = &outcome.commit {
                ui.monospace(id.as_str());
            }
            paged(ui, &outcome.detail, &mut self.review_page);
            close = ui.button("Close").clicked();
            None
        });
        if close || dismiss {
            self.show_details = false;
        }
    }
}

fn decision(
    ui: &Ui,
    review: &Review,
    id: u64,
    page: &mut usize,
    c: &ChromeColors,
) -> Option<Intent> {
    let (choice, dismiss) = modal(ui, "git-review", |ui| {
        ui.heading(review.title.as_str());
        ui.monospace(review.folder.as_str());
        if let Some(peer) = &review.watch {
            ui.colored_label(c.warn_text,format!("Also fetch {peer} every five minutes while this tab is active. Background fetches cannot ask for credentials."));
        }
        ui.separator();
        paged(ui, &review.description, page);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Cancel").clicked() {
                return Some(Intent::Control(Command::Cancel(id)));
            }
            let color = if review.destructive {
                c.error_text
            } else {
                c.strong
            };
            let yes = Button::new(RichText::new(review.confirm.as_str()).strong().color(color));
            ui.add(yes)
                .clicked()
                .then_some(Intent::Control(Command::Confirm(id)))
        })
        .inner
    });
    if dismiss {
        Some(Intent::Control(Command::Cancel(id)))
    } else {
        choice
    }
}

/// Bound layout on each frame even when the complete diff spans megabytes.
fn paged(ui: &mut Ui, body: &str, page: &mut usize) {
    const BYTES: usize = 8192;
    let pages = body.len().div_ceil(BYTES).max(1);
    *page = (*page).min(pages - 1);
    if pages > 1 {
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(*page > 0, Button::new("Previous")).clicked() {
                *page -= 1;
            }
            ui.label(format!("Page {} of {pages}", *page + 1));
            if ui
                .add_enabled(*page + 1 < pages, Button::new("Next"))
                .clicked()
            {
                *page += 1;
            }
        });
    }
    let start = body.floor_char_boundary(*page * BYTES);
    let end = body.floor_char_boundary(((*page + 1) * BYTES).min(body.len()));
    if start < end {
        ui.add(
            Label::new(RichText::new(&body[start..end]).monospace())
                .wrap()
                .selectable(true),
        );
    }
}

impl Prompt {
    fn ask(&mut self, ui: &Ui, operation: u64, c: &ChromeColors) -> Option<Intent> {
        let mut deny = false;
        let mut submit = false;
        let host = self.kind == Kind::Host;
        let (_, dismiss) = modal(ui, "git-prompt", |ui| {
            ui.heading(if host {
                "Verify SSH host"
            } else {
                "Git authentication"
            });
            ui.label(&self.text);
            if host {
                ui.colored_label(
                    c.warn_text,
                    "Check this fingerprint with the server administrator before you accept it.",
                );
            } else {
                let response = ui.add(
                    TextEdit::singleline(&mut self.answer)
                        .id_salt(("git-auth", operation, self.id))
                        .char_limit(4097)
                        .password(self.kind == Kind::Secret)
                        .desired_width(f32::INFINITY),
                );
                // The widget otherwise carries previous answers in its undo stack
                // after a timeout, cancellation or switch to another worktree.
                if let Some(mut edit) = TextEdit::load_state(ui.ctx(), response.id) {
                    edit.clear_undoer();
                }
                if self.focus {
                    response.request_focus();
                    self.focus = false;
                }
                submit = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if self.answer.len() > 4096 {
                    ui.colored_label(
                        c.warn_text,
                        "The answer exceeds 4,096 bytes. Enter a shorter value.",
                    );
                }
                ui.weak("Witty sends this answer once. It does not save it.");
            }
            let enabled = host
                || (!self.answer.is_empty()
                    && self.answer.len() <= 4096
                    && !self.answer.chars().any(char::is_control));
            submit &= enabled;
            ui.horizontal_wrapped(|ui| {
                deny = ui.button(if host { "Reject" } else { "Cancel" }).clicked();
                submit |= ui
                    .add_enabled(
                        enabled,
                        Button::new(if host { "Accept fingerprint" } else { "Send" }),
                    )
                    .clicked();
            });
            None
        });
        if !submit && !deny && !dismiss {
            return None;
        }
        let answer = (submit && !dismiss && !deny).then(|| {
            WireText::cut(if host {
                "yes".into()
            } else {
                std::mem::take(&mut self.answer)
            })
        });
        Some(Intent::Control(Command::Reply {
            operation,
            challenge: self.id,
            answer,
        }))
    }
}

fn transport_button(ui: &mut Ui, page: Page, c: &ChromeColors) -> egui::Response {
    let title = page.title();
    let font = egui::FontId::proportional(13.);
    let text = ui.painter().layout_no_wrap(title.into(), font, c.text);
    let (rect, r) =
        ui.allocate_exact_size(egui::vec2(text.size().x + 34., 26.), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), title));
    let style = ui.style().interact(&r);
    let p = ui.painter();
    p.rect(
        rect,
        4.,
        style.bg_fill,
        style.bg_stroke,
        egui::StrokeKind::Inside,
    );
    let center = rect.left_center() + egui::vec2(14., 0.);
    let stroke = egui::Stroke::new(1.4, c.text);
    let d = if page == Page::Push { -1. } else { 1. };
    let point = |x, y: f32| center + egui::vec2(x, y * d);
    p.line_segment([point(0., -6.), point(0., 3.)], stroke);
    p.add(egui::Shape::line(
        vec![point(-4., -1.), point(0., 3.), point(4., -1.)],
        stroke,
    ));
    if page == Page::Fetch {
        p.line_segment([point(-6., 6.), point(6., 6.)], stroke);
    }
    p.galley(center + egui::vec2(11., -text.size().y * 0.5), text, c.text);
    r
}
