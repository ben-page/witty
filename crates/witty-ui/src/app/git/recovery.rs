//! Guided bisect and recovery tools. The action-specific controls live in
//! the `forms` module. The `tests` exercise narrow windows and stale state.
//! The `log` module draws the searchable recovery candidates.

use super::write::{self, Context, Intent};
use egui::Ui;
use std::collections::BTreeSet;
use witty_protocol::{
    WirePath,
    review::Oid,
    write::{
        manage::Message,
        recovery::{Details, Mark, Mode, Request, Source},
    },
};

mod forms;
mod log;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Reset,
    Split,
    Log,
    Bisect,
    Export,
    Import,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Reset => "Reset to commit",
            Self::Split => "Split HEAD",
            Self::Log => "Reflog and recovery",
            Self::Bisect => "Bisect",
            Self::Export => "Export patch",
            Self::Import => "Import patch",
        }
    }
    pub(super) fn lookup(self) -> Option<Intent> {
        Some(Intent::Recovery(match self {
            Self::Split => Request::InspectSplit,
            Self::Log => Request::Log,
            Self::Bisect => Request::Status,
            _ => return None,
        }))
    }
}

#[derive(Default)]
pub(super) struct State {
    page: Option<Page>,
    generation: u64,
    at: Option<Oid>,
    bad: Option<Oid>,
    answer: Option<Details>,
    selected: BTreeSet<u32>,
    first: String,
    second: String,
    original: String,
    mode: Mode,
    source: Source,
    filter: String,
    log_row: Option<usize>,
    lost: bool,
    name: String,
    path: String,
}

impl State {
    pub(super) fn export(&mut self, cx: &Context<'_>, source: Source) {
        self.open(cx, Page::Export);
        if let Source::Commit(at) = &source {
            self.at = Some(at.clone());
        }
        self.source = source;
    }
    pub(super) fn open(&mut self, cx: &Context<'_>, page: Page) {
        self.reset();
        self.generation = cx.generation;
        self.page = Some(page);
        self.at = cx.commit.or(cx.data.head.as_ref()).cloned();
        if page == Page::Export
            && let Some(at) = cx.commit
        {
            self.source = Source::Commit(at.clone());
        }
        if page == Page::Bisect {
            self.bad.clone_from(&cx.data.head);
            if self.at == self.bad {
                self.at = None;
            }
        }
    }

    pub(super) fn button(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if cx.data.bare {
            return None;
        }
        ui.separator();
        for page in [
            Page::Split,
            Page::Log,
            Page::Bisect,
            Page::Export,
            Page::Import,
        ] {
            if ui.button(format!("{}…", page.title())).clicked() {
                self.open(cx, page);
                ui.close();
                return page.lookup();
            }
        }
        None
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        let page = self.page?;
        let (intent, dismiss) = ui
            .push_id(("recovery", cx.tab), |ui| {
                write::modal(
                    ui,
                    "recovery",
                    cx.c,
                    if page == Page::Log { 820. } else { 560. },
                    |ui, footer| {
                        ui.heading(page.title());
                        ui.weak(cx.data.root.as_str());
                        ui.add_space(8.);
                        if cx.generation != self.generation {
                            ui.colored_label(cx.c.warn_text, "The snapshot changed");
                            ui.label("Reopen this tool to review the current checkout.");
                            return None;
                        }
                        if self.answer.is_none() && page.lookup().is_some() {
                            return if ui.button("Reload").clicked() {
                                if self.lost {
                                    Some(Intent::Recovery(Request::Lost))
                                } else {
                                    page.lookup()
                                }
                            } else {
                                None
                            };
                        }
                        match page {
                            Page::Reset => self.reset_form(ui, cx, footer),
                            Page::Split => self.split(ui, cx, footer),
                            Page::Log => self.log(ui, cx, footer),
                            Page::Bisect => self.bisect(ui, cx, footer),
                            Page::Export | Page::Import => self.patch(ui, cx, page, footer),
                        }
                    },
                )
            })
            .inner;
        if dismiss {
            self.reset();
        }
        intent
    }

    pub(super) fn active(&self) -> bool {
        self.page.is_some()
    }

    pub(super) fn dirty(&self) -> bool {
        !self.first.is_empty() || self.second != self.original
    }

    pub(super) fn reset(&mut self) {
        let first = std::mem::take(&mut self.first);
        let second = std::mem::take(&mut self.second);
        let original = std::mem::take(&mut self.original);
        *self = Self {
            first,
            second,
            original,
            ..Self::default()
        };
    }

    pub(super) fn details(&mut self, _: u64, details: &Details) {
        match (self.page, details) {
            (Some(Page::Split), Details::Split { subject, .. }) => {
                self.selected.clear();
                if self.second == self.original {
                    self.second = subject.to_string();
                }
                self.original = subject.to_string();
            }
            (Some(Page::Log), Details::Log(_)) => {
                self.at = None;
                self.log_row = None;
            }
            (Some(Page::Bisect), Details::Bisect { .. }) => {}
            _ => return,
        }
        self.answer = Some(details.clone());
    }

    pub(super) fn finished(&mut self, request: &Request, success: bool) {
        if success {
            if matches!(request, Request::Split { .. }) {
                *self = Self::default();
            } else {
                self.reset();
            }
        }
    }

    fn bisect(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        footer: &mut write::Footer<'_>,
    ) -> Option<Intent> {
        let Details::Bisect { active, done, text } = self.answer.as_ref()? else {
            return None;
        };
        if !active {
            ui.label("Find the first commit that introduced a bug. Start with two revisions you have tested.");
            revision(ui, cx, "Known good", &mut self.at);
            revision(ui, cx, "Known bad", &mut self.bad);
            let pair = self
                .at
                .clone()
                .zip(self.bad.clone())
                .filter(|(good, bad)| good != bad);
            footer.review(
                "Review search",
                pair.map(|(good, bad)| Intent::Recovery(Request::Start { good, bad })),
            );
            return None;
        }
        if *done {
            ui.strong("Review the result and restore the starting checkout.");
        } else {
            ui.label("Test the checked-out revision. Choose Good if the bug is absent, Bad if it is present, or Skip if this revision cannot be tested.");
        }
        let action = ui
            .horizontal_wrapped(|ui| {
                for (mark, label) in [
                    (Mark::Good, "Good"),
                    (Mark::Bad, "Bad"),
                    (Mark::Skip, "Skip"),
                    (Mark::Reset, "Reset bisect"),
                ] {
                    if (!done || mark == Mark::Reset) && ui.button(label).clicked() {
                        return Some(Intent::Recovery(Request::Bisect(mark)));
                    }
                }
                None
            })
            .inner;
        ui.monospace(text.as_str());
        action
    }
}

fn short(id: &str) -> &str {
    id.get(..10).unwrap_or(id)
}

fn revision(ui: &mut Ui, cx: &Context<'_>, label: &'static str, value: &mut Option<Oid>) {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        let title = value.as_ref().map_or("Choose commit", |oid| short(oid));
        egui::ComboBox::from_id_salt(label)
            .selected_text(title)
            .show_ui(ui, |ui| {
                for (kind, at) in [("Selected", cx.commit), ("HEAD", cx.data.head.as_ref())] {
                    if let Some(id) = at {
                        ui.selectable_value(
                            value,
                            Some(id.clone()),
                            format!("{kind}   {}", short(id)),
                        );
                    }
                }
                for commit in &cx.data.commits {
                    let id = &commit.oid;
                    let subject = commit.subject.chars().take(42).collect::<String>();
                    ui.selectable_value(
                        value,
                        Some(id.clone()),
                        format!("{}   {subject}", short(id)),
                    );
                }
            });
    });
    if let Some(id) = value {
        ui.monospace(id.as_str());
    } else {
        ui.weak("Choose from recent commits or select an older commit in History first.");
    }
}
