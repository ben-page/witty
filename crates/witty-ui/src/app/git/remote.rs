//! Git remote dialogs. The `names` index separates tracked refs by peer, `transport`
//! builds explicit fetch, pull and push requests, and `setup` handles new repositories
//! and configuration. The `tests` exercise the controls on a narrow window.

use super::{
    review::Intent as Review,
    write::{self, Context, Intent},
};
use crate::chrome::{self, ChromeColors};
use crate::hover::Hover as _;
use egui::{Button, ScrollArea, TextEdit, Ui, vec2};
use witty_protocol::{
    GitSnapshot, TabId,
    write::remote::{Change, Details, Name, Request},
};

mod names;
mod setup;
#[cfg(test)]
mod tests;
mod transport;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Page {
    Init,
    Clone,
    Peers,
    Fetch,
    Pull,
    Push,
    Changes,
}

impl Page {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Init => "Initialize repository",
            Self::Clone => "Clone repository",
            Self::Peers => "Manage remotes",
            Self::Fetch => "Fetch",
            Self::Pull => "Pull",
            Self::Push => "Push",
            Self::Changes => "Incoming and outgoing",
        }
    }
    fn new_repository(self) -> bool {
        matches!(self, Self::Init | Self::Clone)
    }
}

#[derive(Default)]
pub(super) struct State {
    page: Option<Page>,
    generation: u64,
    refs: names::Index,
    picker: names::Picker,
    peer: Option<Name>,
    details: Option<Details>,
    incoming: bool,
    clone_draft: setup::New,
    init_draft: setup::New,
    settings: setup::Settings,
    transport: transport::Transport,
    preferences: witty_protocol::write::remote::Preferences,
}

impl State {
    pub(super) fn picker(
        &mut self,
        ui: &mut Ui,
        tab: TabId,
        c: &ChromeColors,
        home: Option<&str>,
    ) -> Option<Intent> {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Init…").clicked() {
                self.page = Some(Page::Init);
            }
            if ui.button("Clone…").clicked() {
                self.page = Some(Page::Clone);
            }
        });
        let page = self.page.filter(|p| p.new_repository())?;
        let draft = if page == Page::Clone {
            &mut self.clone_draft
        } else {
            &mut self.init_draft
        };
        let (result, dismiss) = ui
            .push_id(("new-repository", tab, page), |ui| {
                write::modal(ui, "new-repository", c, 510., |ui, footer| {
                    footer.close = "Cancel";
                    ui.horizontal_wrapped(|ui| {
                        ui.heading(egui::RichText::new(page.title()).color(c.link_text));
                        if draft.dirty() && ui.button("Discard draft").clicked() {
                            *draft = setup::New::default();
                        }
                    });
                    draft.draw(ui, c, page == Page::Clone, footer, home)
                })
            })
            .inner;
        if dismiss {
            self.reset();
        }
        result
    }

    pub(super) fn start_clone_with_url(&mut self, url: String) {
        self.clone_draft.source = url;
        self.page = Some(Page::Clone);
    }

    pub(super) fn show(&mut self, cx: &Context<'_>, page: Page, peer: Option<&Name>) -> Intent {
        self.open(page, cx.generation, cx.data);
        if let Some(peer) = peer {
            self.peer = Some(peer.clone());
            self.transport.select(&self.refs, peer);
        }
        Intent::Remote(Request::Inspect)
    }

    pub(super) fn publish(&mut self, cx: &Context<'_>, name: &Name, tag: bool) -> Intent {
        let intent = self.show(cx, Page::Push, None);
        self.transport
            .publish(&self.refs, self.peer.as_ref(), name, tag);
        intent
    }

    fn open(&mut self, page: Page, generation: u64, data: &GitSnapshot) {
        self.reset();
        self.page = Some(page);
        self.preferences = data.fetch;
        self.generation = generation;
        self.refs = names::Index::new(data);
        self.peer = self.refs.preferred();
        self.incoming = data
            .upstream
            .as_ref()
            .is_none_or(|(_, _, behind)| *behind > 0);
        if let Some(name) = &self.peer {
            self.transport.select(&self.refs, name);
        }
    }

    pub(super) fn active(&self) -> bool {
        self.page.is_some()
    }

    pub(super) fn dirty(&self) -> bool {
        self.clone_draft.dirty() || self.init_draft.dirty() || self.settings.dirty()
    }

    pub(super) fn reset(&mut self) {
        *self = Self {
            clone_draft: std::mem::take(&mut self.clone_draft),
            init_draft: std::mem::take(&mut self.init_draft),
            settings: std::mem::take(&mut self.settings),
            ..Self::default()
        };
    }

    pub(super) fn details(&mut self, _id: u64, answer: &Details) {
        if self.page.is_some_and(|p| !p.new_repository()) {
            self.details = Some(answer.clone());
        }
    }

    pub(super) fn finished(&mut self, request: &Request, success: bool) {
        if !success {
            return;
        }
        // Only dismiss the form which submitted this request.
        let submitted = match request {
            Request::New {
                source: Some(_), ..
            } => {
                self.clone_draft = setup::New::default();
                Page::Clone
            }
            Request::New { source: None, .. } => {
                self.init_draft = setup::New::default();
                Page::Init
            }
            Request::Add { .. } => {
                self.settings.added();
                Page::Peers
            }
            Request::Edit { name, .. } | Request::Remove { name } => {
                self.settings.applied(name);
                Page::Peers
            }
            Request::Inspect => return,
            Request::Preferences(_) | Request::Fetch { .. } => Page::Fetch,
            Request::Pull { .. } => Page::Pull,
            Request::Push { .. } => Page::Push,
        };
        if self.page == Some(submitted) {
            self.reset();
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        let page = self.page.filter(|p| !p.new_repository())?;
        let (result, dismiss) = ui
            .push_id(("remote", cx.tab, page), |ui| {
                write::modal(
                    ui,
                    "remote",
                    cx.c,
                    match page {
                        Page::Changes | Page::Peers => 800.,
                        Page::Push | Page::Pull => 710.,
                        _ => 520.,
                    },
                    |ui, footer| {
                        cx.heading(ui, page.title());
                        if page == Page::Peers
                            && self.settings.dirty()
                            && ui.button("Discard all remote drafts").clicked()
                        {
                            self.settings = setup::Settings::default();
                        }
                        self.body(ui, cx, page, footer)
                    },
                )
            })
            .inner;
        if dismiss || matches!(result, Some(Intent::Review(_))) {
            self.reset();
        }
        result
    }

    fn body(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        page: Page,
        footer: &mut write::Footer<'_>,
    ) -> Option<Intent> {
        cx.show_root(ui);
        if cx.generation != self.generation {
            ui.colored_label(
                cx.c.warn_text,
                "The repository changed. Refresh the available names before continuing.",
            );
            if ui.button("Refresh remote details").clicked() {
                self.refresh(cx);
                return Some(Intent::Remote(Request::Inspect));
            }
            return None;
        }
        if let Some(name) = &cx.data.gone {
            ui.colored_label(cx.c.warn_text, format!("Upstream {name} was removed."));
        } else if page != Page::Push
            && let Some((name, ahead, behind)) = &cx.data.upstream
        {
            ui.label(format!(
                "{} → {name}   ·   {behind} incoming   {ahead} outgoing",
                cx.data.branch
            ));
        }
        ui.add_space(8.);
        if self.details.as_ref().is_some_and(|d| d.partial) || cx.data.incomplete {
            ui.colored_label(cx.c.warn_text, "Some names or changes were omitted.");
        }
        if self.details.is_none() {
            ui.weak("Remote details are unavailable.");
            if ui.button("Load remote details").clicked() {
                return Some(Intent::Remote(Request::Inspect));
            }
        }
        self.contents(ui, cx, page, footer)
    }

    fn refresh(&mut self, cx: &Context<'_>) {
        self.generation = cx.generation;
        self.refs = names::Index::new(cx.data);
        self.picker = names::Picker::default();
        self.details = None;
        if self
            .peer
            .as_ref()
            .is_some_and(|p| !self.refs.peers.contains(p))
        {
            self.peer = None;
        }
        self.transport.refresh();
        self.preferences = cx.data.fetch;
    }

    fn contents(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        page: Page,
        footer: &mut write::Footer<'_>,
    ) -> Option<Intent> {
        if page == Page::Changes {
            return self.changes(ui, cx);
        }
        self.choose_peer(ui, cx);
        if page == Page::Fetch
            && let Some(action) = self.preferences(ui, cx)
        {
            return Some(action);
        }
        if page == Page::Peers {
            return self
                .settings
                .draw(ui, cx.c, self.peer.as_ref(), &self.refs.peers, cx.home);
        }
        let Some(peer) = self.peer.as_ref() else {
            if self.refs.peers.is_empty() {
                ui.weak("No remote configured.");
                if ui.button("Add remote…").clicked() {
                    self.page = Some(Page::Peers);
                }
            } else {
                ui.weak("Choose a remote to continue.");
            }
            return None;
        };
        match page {
            Page::Fetch => self.transport.fetch(ui, cx, peer, footer),
            Page::Pull => self.transport.pull(ui, cx, &self.refs, peer, footer),
            Page::Push => self.transport.push(ui, cx, &self.refs, peer, footer),
            _ => None,
        }
    }

    fn preferences(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if cx.data.fetch_unavailable {
            ui.colored_label(
                cx.c.warn_text,
                "Automatic fetch is off because preferences could not be loaded.",
            );
            return None;
        }
        ui.separator();
        let prefs = &mut self.preferences;
        ui.colored_label(
            cx.c.link_text,
            if prefs.custom {
                "This repository and its worktrees"
            } else {
                "Defaults for all repositories"
            },
        );
        if ui
            .checkbox(&mut prefs.custom, "Override for this repository")
            .changed()
            && prefs.custom
        {
            prefs.local = prefs.global;
        }
        let options = if prefs.custom {
            &mut prefs.local
        } else {
            &mut prefs.global
        };
        ui.checkbox(&mut options.enabled, "Automatically fetch");
        ui.add_enabled_ui(options.enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Every");
                ui.add(
                    egui::DragValue::new(&mut options.minutes)
                        .range(1..=1440)
                        .suffix(" min"),
                );
                ui.checkbox(&mut options.on_open, "Fetch on open");
            });
            ui.checkbox(&mut options.prune, "Prune deleted remote branches")
                .hover_text(
                    "Remove obsolete remote-tracking branches. Keep local branches and tags.",
                );
        });
        if ui
            .add_enabled(*prefs != cx.data.fetch, Button::new("Save preferences"))
            .clicked()
        {
            return Some(Intent::Remote(Request::Preferences(*prefs)));
        }
        ui.separator();
        ui.strong("Fetch once");
        None
    }

    fn choose_peer(&mut self, ui: &mut Ui, cx: &Context<'_>) {
        if let Some(name) = self.picker.select(
            ui,
            cx.c,
            "Remote",
            self.peer.as_deref().unwrap_or(""),
            &self.refs.peers,
        ) && self.peer.as_ref() != Some(&name)
        {
            self.settings.changed_peer();
            if self.page == Some(Page::Push) {
                self.transport.change_peer(&self.refs, &name);
            } else {
                self.transport.select(&self.refs, &name);
            }
            self.peer = Some(name);
        }
        if let Some(items) = &self.details
            && let Some(peer) = items
                .remotes
                .iter()
                .find(|p| Some(&p.name) == self.peer.as_ref())
        {
            ui.add(egui::Label::new(crate::home_path::shorten(&peer.url, cx.home).as_ref()).wrap());
            if let Some(push) = &peer.push {
                ui.add(
                    egui::Label::new(format!(
                        "Push to {}",
                        crate::home_path::shorten(push, cx.home)
                    ))
                    .wrap(),
                );
            }
        }
    }

    fn changes(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        let items = self.details.as_ref()?;
        if cx.data.upstream.is_none() {
            ui.weak(
                "Set an upstream in Manage → Branches to compare incoming and outgoing commits.",
            );
            return None;
        }
        ui.weak("Based on locally fetched commits. Fetch to update these lists.");
        ui.horizontal_wrapped(|ui| {
            write::mode(ui, &mut self.incoming, true, "Incoming");
            write::mode(ui, &mut self.incoming, false, "Outgoing");
        });
        let rows = if self.incoming {
            &items.incoming
        } else {
            &items.outgoing
        };
        changes(ui, rows)
    }
}

fn changes(ui: &mut Ui, rows: &[Change]) -> Option<Intent> {
    if rows.is_empty() {
        ui.weak("No commits in this direction.");
        return None;
    }
    let mut action = None;
    let height = (ui.ctx().content_rect().height() * 0.5).clamp(78.0, 420.0);
    ScrollArea::vertical()
        .id_salt("remote-changes")
        .max_height(height)
        .show_rows(ui, 26.0, rows.len(), |ui, visible| {
            for change in &rows[visible] {
                let short = change.oid.get(..10).unwrap_or(&change.oid);
                let button = Button::new(format!("{short}  {}", change.subject)).truncate();
                if ui
                    .add_sized(vec2(ui.available_width(), 26.0), button)
                    .hover_text(format!("{}\n{}", change.oid, change.subject))
                    .clicked()
                {
                    action = Some(Intent::Review(Review::Inspect(change.oid.clone())));
                }
            }
        });
    action
}

fn field(ui: &mut Ui, c: &ChromeColors, value: &mut String, hint: &str, max: usize) -> bool {
    // An oversized paste must remain invalid rather than selecting its leading prefix.
    ui.label(hint);
    let edit = TextEdit::singleline(value)
        .margin(egui::Margin::symmetric(9, 7))
        .char_limit(max + 1)
        .desired_width(ui.available_width());
    chrome::text_field(ui, c, edit).changed()
}
