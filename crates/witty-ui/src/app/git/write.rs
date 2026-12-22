//! Shared Git action controls and selection context. The `controls` module draws the
//! review and authentication prompts. The `dispatch` module binds a decision to its tab.
//! The `dialog` module keeps actions below the scrolling form.
//! The `session` module keeps the results and close warnings with that tab.
mod controls;
mod dialog;
pub(super) use dialog::{Footer, modal, mode};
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
    pub home: Option<&'a str>,
}
pub(super) enum Intent {
    Rewrite(rewrite::Request),
    Recovery(recovery::Request),
    Extensions(extensions::Request),
    Local(local::Request),
    Stage(stage::Request),
    FolderFiles(stage::Request),
    Remote(remote::Request),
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

pub(super) type Target = (witty_protocol::WorkspaceId, TabId, Option<WirePath>);

/// Keep the draft and command outcome attached to their original tab and checkout.
/// Replacing a board or viewing a sibling worktree must not transplant them.
#[allow(clippy::struct_excessive_bools)] // Activity, recovery, review and visibility are independent.
#[derive(Default)]
pub(super) struct State {
    pub stage: super::stage::State,
    pub manage: super::manage::State,
    pub(super) checkout: Option<super::checkout::Launch>,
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
    pub recovered: bool,
    pub show_details: bool,
    failed_push: Option<Push>,
    comparing: Option<Push>,
    declined_review: bool,
    /// One click can apply one prepared index edit. Never carry it into recovery.
    direct_index: bool,
}

impl State {
    pub(super) fn begin_hosting_checkout(&mut self, request: u64, generation: u64) {
        self.request = Some(request);
        self.generation = generation;
        self.operation = 0;
        self.running = true;
        self.direct_index = false;
        self.declined_review = false;
        self.review = None;
        self.prompt = None;
        self.submit = None;
        self.progress = "Preparing pull/merge request checkout…".into();
    }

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

struct Push {
    peer: remote::Name,
    source: remote::Name,
    destination: remote::Name,
}

impl State {
    pub(super) fn after_fetch(&mut self, view: &mut super::View) {
        use witty_protocol::{GitRefKind, review::Comparison};
        let Some(push) = self.comparing.take() else {
            return;
        };
        let Some(board) = &view.board else { return };
        let oid = |kind, name: &str| {
            board
                .data
                .references
                .iter()
                .find(|r| r.kind == kind && r.name == name)?
                .oid
                .clone()
        };
        let target = format!("{}/{}", push.peer, push.destination);
        if let (Some(from), Some(to)) = (
            oid(GitRefKind::Branch, &push.source),
            oid(GitRefKind::RemoteBranch, &target),
        ) {
            view.queued = Some(super::review::Intent::Range(Comparison {
                from: Some(from),
                to,
                merge_base: false,
            }));
        } else {
            view.notice = Some(format!(
                "Fetched {}, but {} or {target} is unavailable for comparison.",
                push.peer, push.source
            ));
        }
    }

    fn publication_error(&self) -> Option<Push> {
        let witty_protocol::write::Request::Remote(r) = self.submit.as_ref()? else {
            return None;
        };
        let remote::Request::Push {
            name,
            source,
            destination,
            tag: false,
            mode: remote::Mode::Publish,
            ..
        } = r.as_ref()
        else {
            return None;
        };
        Some(Push {
            peer: name.clone(),
            source: source.clone(),
            destination: destination.clone(),
        })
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
                if !out.success || !out.refresh {
                    self.comparing = None;
                }
                self.failed_push = if out.success || self.declined_review {
                    None
                } else {
                    self.publication_error()
                };
                if self
                    .checkout
                    .as_mut()
                    .is_some_and(|launch| !launch.finish(&out))
                {
                    self.checkout = None;
                }
                self.finished(out.success);
                refresh = out.refresh;
                let declined = self.declined_review && !out.refresh && !out.uncertain;
                if !declined {
                    self.show_details =
                        report || !out.success || out.uncertain || out.open.is_some();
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
        self.direct_index = false;
        self.declined_review = false;
        refresh
    }
}
