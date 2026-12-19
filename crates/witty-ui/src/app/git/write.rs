//! Shared Git action controls and selection context. The `controls` module draws the
//! review and authentication prompts. The `dispatch` module binds a decision to its tab.
//! The `session` module keeps the results and close warnings with that tab.
mod controls;
mod dispatch;
mod session;
use witty_protocol::{
    GitQuery, GitSnapshot, TabId, WirePath,
    review::Oid,
    write::{extensions, integration, local, manage, recovery, remote, rewrite, stage},
};

#[derive(Clone)]
pub(super) struct Context<'a> {
    pub tab: TabId,
    pub data: &'a GitSnapshot,
    pub c: &'a crate::chrome::ChromeColors,
    pub generation: u64,
    pub selected: Option<GitQuery>,
    pub commit: Option<&'a Oid>,
    pub patch: Option<u64>,
    pub background: Option<&'a str>,
}
pub(super) enum Intent {
    Rewrite(rewrite::Request),
    Recovery(recovery::Request),
    Extensions(extensions::Request),
    Local(local::Request),
    Stage(stage::Request),
    Remote(remote::Request),
    Background(Option<remote::Name>),
    Manage(manage::Request),
    Integration(integration::Request),
    Review(super::review::Intent),
    Open(WirePath),
    Parent(WirePath),
    Shell(WirePath),
    Issue(String),
    Compose,
    Control(witty_protocol::write::Command),
}

pub(super) fn modal(
    ui: &egui::Ui,
    name: &'static str,
    contents: impl FnOnce(&mut egui::Ui) -> Option<Intent>,
) -> (Option<Intent>, bool) {
    let area = ui.ctx().content_rect();
    let response = egui::Modal::new(ui.scope_id().with(name)).show(ui.ctx(), |ui| {
        ui.set_max_height((area.height() - 56.).max(70.));
        ui.set_width((area.width() - 48.0).clamp(100.0, 680.0));
        egui::ScrollArea::vertical()
            .max_height((area.height() - 60.0).max(70.0))
            .auto_shrink([false, true])
            .show(ui, contents)
            .inner
    });
    let close = response.should_close();
    if close {
        ui.ctx().request_repaint();
    }
    (response.inner, close)
}

pub(super) type Target = (witty_protocol::WorkspaceId, TabId, Option<WirePath>);

/// Keep the draft and command outcome attached to their original tab and checkout.
/// Replacing a board or viewing a sibling worktree must not transplant them.
#[allow(clippy::struct_excessive_bools)] // Activity, recovery, subscription and visibility are independent.
#[derive(Default)]
pub(super) struct State {
    pub stage: super::stage::State,
    pub manage: super::manage::State,
    pub integration: super::integration::State,
    pub rewrite: super::rewrite::State,
    pub recovery: super::recovery::State,
    pub extensions: super::extensions::State,
    pub local: super::local::State,
    pub remote: super::remote::State,
    pub running: bool,
    pub request: Option<u64>,
    pub operation: u64,
    pub generation: u64,
    pub submit: Option<witty_protocol::write::Request>,
    pub progress: String,
    pub review: Option<Box<witty_protocol::write::Review>>,
    prompt: Option<Prompt>,
    review_page: usize,
    pub outcome: Option<Box<witty_protocol::write::Outcome>>,
    pub background: Option<remote::Name>,
    pub next_fetch: Option<f64>,
    pub recovered: bool,
    pub automatic: bool,
    pub show_details: bool,
    declined_review: bool,
    /// One click can apply one prepared index edit. Never carry it into recovery.
    direct_index: bool,
}

impl State {
    pub(super) fn dirty(&self) -> bool {
        self.rewrite.dirty()
            || self.recovery.dirty()
            || self.extensions.dirty()
            || self.local.dirty()
            || self.stage.dirty()
            || self.manage.dirty()
            || self.integration.dirty()
            || self.remote.dirty()
    }
}

struct Prompt {
    id: u64,
    kind: witty_protocol::write::Prompt,
    text: String,
    answer: String,
    focus: bool,
}

impl State {
    fn finished(&mut self, success: bool) {
        use witty_protocol::write::Request;
        match self.submit.take() {
            Some(Request::Rewrite(r)) => self.rewrite.finished(&r, success),
            Some(Request::Recovery(r)) => self.recovery.finished(&r, success),
            Some(Request::Extensions(r)) => self.extensions.finished(&r, success),
            Some(Request::Local(r)) => self.local.finished(&r, success),
            Some(Request::Stage(r)) => self.stage.finished(&r, success),
            Some(Request::Manage(r)) => self.manage.finished(&r, success),
            Some(Request::Integration(r)) => self.integration.finished(&r, success),
            Some(Request::Remote(r)) => self.remote.finished(&r, success),
            None => {}
        }
    }

    pub(super) fn receive(&mut self, op: u64, event: witty_protocol::write::Event) -> bool {
        use witty_protocol::write::{Details, Event};
        if self.operation != 0 && self.operation != op && op != 0 {
            return false;
        }
        self.operation = op;
        let mut refresh = false;
        match event {
            Event::Progress(text) => {
                self.running = true;
                self.progress = text.into_string();
                return false;
            }
            Event::Review(plan) => {
                self.review_page = 0;
                self.review = Some(plan);
                return false;
            }
            Event::Prompt {
                challenge,
                kind,
                text,
            } => {
                self.prompt = Some(Prompt {
                    focus: true,
                    id: challenge,
                    kind,
                    text: text.into_string(),
                    answer: String::new(),
                });
                return false;
            }
            Event::Details(d) => {
                let id = self.request.unwrap_or_default();
                match d {
                    Details::Rewrite(s) => self.rewrite.details(id, &s),
                    Details::Recovery(s) => self.recovery.details(id, &s),
                    Details::Extensions(s) => self.extensions.details(id, &s),
                    Details::Local(s) => self.local.details(id, &s),
                    Details::Stage(s) => self.stage.details(id, &s),
                    Details::Manage(s) => self.manage.details(id, &s),
                    Details::Integration(s) => self.integration.details(id, &s),
                    Details::Remote(s) => self.remote.details(id, &s),
                }
                self.submit = None;
            }
            Event::Finished(out) => {
                // Listing locks is a report, including when the list is empty.
                let report = matches!(&self.submit, Some(witty_protocol::write::Request::Extensions(r))
                    if matches!(r.as_ref(), extensions::Request::Lfs(_, extensions::Lfs::Locks)));
                self.review_page = 0;
                self.finished(out.success);
                if let Some(name) = &out.watch {
                    self.background = Some(name.clone());
                    self.next_fetch = None;
                }
                if self.automatic {
                    self.next_fetch = None;
                    if !out.success {
                        self.background = None;
                    }
                }
                refresh = out.refresh;
                let declined = self.declined_review && !out.refresh && !out.uncertain;
                if !declined && (!self.automatic || !out.success) {
                    self.show_details = if out.success {
                        report
                    } else {
                        self.form_open()
                    };
                    self.outcome = Some(out);
                }
            }
            Event::Idle => self.submit = None,
        }
        self.request = None;
        self.review = None;
        self.prompt = None;
        self.progress.clear();
        self.operation = 0;
        self.running = false;
        self.automatic = false;
        self.direct_index = false;
        self.declined_review = false;
        refresh
    }
}
