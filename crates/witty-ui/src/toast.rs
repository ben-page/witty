//! The window's toasts: the offer to move a terminal to its new repo's
//! workspace, and where a tab this window moved or opened went
//! (`ServerMsg::Placed`). One slot each, shown for [`TOAST_TIME`], which
//! stands still while something covers them. Pure state with injected
//! instants; the drawing is in `app::toasts`.

use std::time::{Duration, Instant};

use witty_protocol::{PlacedView, TerminalId, WorkspaceId, WorkspaceSummary};

use crate::elide::short_name;

/// How long a toast stays up.
pub const TOAST_TIME: Duration = Duration::from_secs(8);

/// The button of a toast that says where a tab went.
pub const GO_TO_WORKSPACE: &str = "Go to Workspace";

/// What a toast is about, which its button acts on. Each kind has its own
/// slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// This terminal moved into a repo: its button moves it to that repo's
    /// workspace.
    Offer(TerminalId),
    /// A tab this window moved or opened is in this workspace: its button
    /// goes there.
    Placed(WorkspaceId),
}

/// A message with a button.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    /// What it is about.
    pub about: About,
    /// The message, built once, with `button`, when the toast arrives.
    pub text: String,
    /// The button's label.
    pub button: String,
    /// When it appeared, later by the time it was covered.
    shown_at: Instant,
}

/// The offer, and the repo it moves the terminal to.
struct Offer {
    toast: Toast,
    repo: String,
    repo_name: String,
}

/// The window's toasts: at most one of each kind; a newer one replaces an
/// older one of its kind.
#[derive(Default)]
pub struct Toasts {
    offer: Option<Offer>,
    placed: Option<Toast>,
    /// The window's list has had `placed`'s workspace. One that was never in
    /// it is not gone: the list is cut at `MAX_WORKSPACES`.
    placed_listed: bool,
    /// Since when something covers the toasts.
    covered: Option<Instant>,
}

impl Toasts {
    /// Shows an offer for `term`, now in `repo`, called `repo_name`, at `now`.
    /// `list` is the window's workspace list. Ignored when auto workspace per
    /// repo is off.
    pub fn offer(
        &mut self,
        term: TerminalId,
        repo: &str,
        repo_name: &str,
        list: &[WorkspaceSummary],
        now: Instant,
        auto_on: bool,
    ) {
        if auto_on {
            self.offer = Some(Offer {
                toast: Toast {
                    about: About::Offer(term),
                    text: toast_text(repo_name),
                    button: offer_label(repo, repo_name, list),
                    shown_at: now,
                },
                repo: repo.to_owned(),
                repo_name: repo_name.to_owned(),
            });
        }
    }

    /// Says at `now` that a tab is in workspace `id`, called `name` (`what`
    /// happened to it; `elsewhere`: another window shows it). `list` is the
    /// window's workspace list.
    pub fn placed(
        &mut self,
        id: WorkspaceId,
        name: &str,
        what: PlacedView,
        elsewhere: bool,
        list: &[WorkspaceSummary],
        now: Instant,
    ) {
        self.placed = Some(Toast {
            about: About::Placed(id),
            text: placed_text(name, what, elsewhere),
            button: GO_TO_WORKSPACE.to_owned(),
            shown_at: now,
        });
        self.placed_listed = false;
        self.workspaces_listed(list);
    }

    /// The toasts to draw at `now`, those that have not run out, oldest
    /// first.
    pub fn visible(&self, now: Instant) -> impl Iterator<Item = &Toast> {
        let (offer, placed) = (self.offer.as_ref().map(|o| &o.toast), self.placed.as_ref());
        let placed_first = match (offer, placed) {
            (Some(offer), Some(placed)) => placed.shown_at < offer.shown_at,
            _ => false,
        };
        let pair = if placed_first {
            [placed, offer]
        } else {
            [offer, placed]
        };
        pair.into_iter()
            .flatten()
            .filter(move |t| self.left(t, now) > Duration::ZERO)
    }

    /// How long `t` stays up after `now`.
    fn left(&self, t: &Toast, now: Instant) -> Duration {
        let now = self.covered.map_or(now, |since| since.min(now));
        TOAST_TIME.saturating_sub(now.saturating_duration_since(t.shown_at))
    }

    /// How long until the next visible toast runs out (`None`: no toast).
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.visible(now).map(|t| self.left(t, now)).min()
    }

    /// Something covers the toasts from `now` on: their time stands still
    /// until [`uncover`](Self::uncover).
    pub fn cover(&mut self, now: Instant) {
        self.covered.get_or_insert(now);
    }

    /// Nothing covers the toasts any more: their time goes on.
    pub fn uncover(&mut self, now: Instant) {
        let Some(since) = self.covered.take() else {
            return;
        };
        let offer = self.offer.as_mut().map(|o| &mut o.toast);
        for t in offer.into_iter().chain(&mut self.placed) {
            // One that came while they were covered has all its time.
            t.shown_at += now.saturating_duration_since(since.max(t.shown_at));
        }
    }

    /// Removes the toast about `about`.
    pub fn dismiss(&mut self, about: About) {
        self.offer.take_if(|o| o.toast.about == about);
        self.placed.take_if(|t| t.about == about);
    }

    /// Removes the offer: auto workspace per repo is off.
    pub fn withdraw_offer(&mut self) {
        self.offer = None;
    }

    /// Removes the message where a tab went: an upgrade aborted, and its
    /// button could leave the window's terminals unseen.
    pub fn withdraw_placed(&mut self) {
        self.placed = None;
    }

    /// Removes the offer if its terminal is no longer `live`.
    pub fn retain_terminals(&mut self, live: impl Fn(TerminalId) -> bool) {
        self.offer.take_if(|o| match o.toast.about {
            About::Offer(term) => !live(term),
            About::Placed(_) => false,
        });
    }

    /// Takes the window's new workspace list: the offer names the workspace
    /// its terminal goes to now, and the message about a workspace that was in
    /// the list and is gone goes.
    pub fn workspaces_listed(&mut self, list: &[WorkspaceSummary]) {
        if let Some(o) = &mut self.offer {
            o.toast.button = offer_label(&o.repo, &o.repo_name, list);
        }
        let Some(About::Placed(id)) = self.placed.as_ref().map(|t| t.about) else {
            return;
        };
        if list.iter().any(|w| w.id == id) {
            self.placed_listed = true;
        } else if self.placed_listed {
            self.placed = None;
        }
    }
}

/// The offer's message for a terminal now in repo `repo_name`.
pub fn toast_text(repo_name: &str) -> String {
    format!("This terminal is now in {}", short_name(repo_name).text)
}

/// What moving a terminal to the workspace of its repo `repo`, called
/// `repo_name`, is labelled, on the offer's button and in the Overview's row
/// menu: the workspace that has the repo in `list` (the window's workspace
/// list), by its own name; else the new one the server makes, called a new
/// one when another workspace has the repo's name. The server cuts `list` at
/// `MAX_WORKSPACES`: a workspace it leaves out counts as none, so the label then
/// names the repo, though the terminal goes to the repo's own workspace.
pub fn offer_label(repo: &str, repo_name: &str, list: &[WorkspaceSummary]) -> String {
    let (new, name) = destination(repo, repo_name, list);
    format!("Move to {new}{} workspace", short_name(name).text)
}

/// [`offer_label`] with the whole name; `None` when that one shows it whole.
pub fn whole_offer_label(repo: &str, repo_name: &str, list: &[WorkspaceSummary]) -> Option<String> {
    let (new, name) = destination(repo, repo_name, list);
    short_name(name)
        .cut
        .then(|| format!("Move to {new}{name} workspace"))
}

/// The workspace [`offer_label`] names: what goes before its name, and the
/// name.
fn destination<'a>(
    repo: &str,
    repo_name: &'a str,
    list: &'a [WorkspaceSummary],
) -> (&'static str, &'a str) {
    let has_repo = |w: &&WorkspaceSummary| w.repo.as_ref().is_some_and(|r| r.as_str() == repo);
    if let Some(w) = list.iter().find(has_repo) {
        ("", w.name.as_str())
    } else if list.iter().any(|w| w.name.as_str() == repo_name) {
        ("a new ", repo_name)
    } else {
        ("", repo_name)
    }
}

/// Where a tab went: `what` happened to it, in a workspace called `name`;
/// `elsewhere`: another window shows it.
fn placed_text(name: &str, what: PlacedView, elsewhere: bool) -> String {
    let name = short_name(name).text;
    match (what, elsewhere) {
        (PlacedView::Moved, false) => format!("Moved to {name}."),
        (PlacedView::Moved, true) => format!("Moved to {name}, open in another window."),
        (PlacedView::Opened, true) => format!("Opened in {name}, in another window."),
        (PlacedView::Opened, false) => format!("Opened in {name}."),
    }
}

#[cfg(test)]
mod tests {
    use witty_protocol::{WireName, WirePath};

    use super::*;

    fn t(n: u64) -> TerminalId {
        TerminalId::from(n)
    }

    /// What is up at `now`, oldest first.
    fn up(toasts: &Toasts, now: Instant) -> Vec<About> {
        toasts.visible(now).map(|t| t.about).collect()
    }

    fn offered(term: u64, now: Instant) -> Toasts {
        let mut toasts = Toasts::default();
        toasts.offer(t(term), "/a", "a", &[], now, true);
        toasts
    }

    /// A tab moved to workspace `id`, which no list had.
    fn move_to(toasts: &mut Toasts, id: u64, now: Instant) {
        let id = WorkspaceId::from(id);
        toasts.placed(id, "docs", PlacedView::Moved, false, &[], now);
    }

    #[test]
    fn offer_shows_until_toast_time() {
        let t0 = Instant::now();
        let toasts = offered(1, t0);
        let near = t0 + Duration::from_millis(7900);
        assert_eq!(up(&toasts, near), [About::Offer(t(1))]);
        assert_eq!(toasts.remaining(near), Some(Duration::from_millis(100)));
        assert_eq!(up(&toasts, t0 + TOAST_TIME), []);
        assert!(toasts.remaining(t0 + TOAST_TIME).is_none());
    }

    #[test]
    fn a_newer_toast_replaces_one_of_its_kind() {
        let t0 = Instant::now();
        let mut toasts = offered(1, t0);
        move_to(&mut toasts, 5, t0);
        let later = t0 + Duration::from_secs(5);
        toasts.offer(t(2), "/b", "b", &[], later, true);
        // The other kind stays, and is the older one now.
        let five = About::Placed(WorkspaceId::from(5));
        assert_eq!(up(&toasts, later), [five, About::Offer(t(2))]);
        move_to(&mut toasts, 6, later + Duration::from_secs(1));
        let six = About::Placed(WorkspaceId::from(6));
        // The new ones have their own full time.
        let past = t0 + Duration::from_secs(9);
        assert_eq!(up(&toasts, past), [About::Offer(t(2)), six]);
        assert_eq!(toasts.remaining(past), Some(Duration::from_secs(4)));
    }

    #[test]
    fn offer_ignored_when_auto_is_off() {
        let t0 = Instant::now();
        let mut toasts = Toasts::default();
        toasts.offer(t(1), "/a", "a", &[], t0, false);
        assert_eq!(up(&toasts, t0), []);
    }

    #[test]
    fn gone_terminal_clears_the_offer_alone() {
        let t0 = Instant::now();
        let mut toasts = offered(1, t0);
        move_to(&mut toasts, 5, t0);
        toasts.retain_terminals(|x| x == t(1));
        assert_eq!(up(&toasts, t0).len(), 2);
        toasts.retain_terminals(|x| x == t(2));
        assert_eq!(up(&toasts, t0), [About::Placed(WorkspaceId::from(5))]);
    }

    #[test]
    fn dismiss_clears_the_toast_it_names() {
        let t0 = Instant::now();
        let mut toasts = offered(1, t0);
        move_to(&mut toasts, 5, t0);
        toasts.dismiss(About::Placed(WorkspaceId::from(6)));
        assert_eq!(up(&toasts, t0).len(), 2, "another workspace's");
        toasts.dismiss(About::Offer(t(1)));
        assert_eq!(up(&toasts, t0), [About::Placed(WorkspaceId::from(5))]);
    }

    #[test]
    fn a_toast_that_comes_while_they_are_covered_has_all_its_time() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut toasts = offered(1, t0);
        toasts.cover(at(2));
        // Covered frame after frame, from the first on.
        toasts.cover(at(3));
        move_to(&mut toasts, 5, at(20));
        assert_eq!(up(&toasts, at(30)).len(), 2);
        toasts.uncover(at(30));
        assert_eq!(toasts.remaining(at(30)), Some(Duration::from_secs(6)));
        assert_eq!(
            up(&toasts, at(37)),
            [About::Placed(WorkspaceId::from(5))],
            "until 38"
        );
        assert_eq!(up(&toasts, at(38)), []);
    }

    #[test]
    fn toast_copy() {
        assert_eq!(toast_text("witty"), "This terminal is now in witty");
        let cut = format!("{}\u{2026}", "n".repeat(47));
        assert_eq!(
            toast_text(&"n".repeat(256)),
            format!("This terminal is now in {cut}")
        );
    }

    /// Workspace `id`, called `name`, of repo `repo`.
    fn ws(id: u64, name: &str, repo: Option<&str>) -> WorkspaceSummary {
        WorkspaceSummary {
            id: WorkspaceId::from(id),
            name: WireName::cut(name),
            repo: repo.and_then(WirePath::new),
            ..WorkspaceSummary::default()
        }
    }

    #[test]
    fn the_offer_names_the_workspace_it_goes_to() {
        let label = |list: &[WorkspaceSummary]| offer_label("/src/witty/.git", "witty", list);
        // None has the repo, and its name is free.
        let notes = ws(1, "notes", Some("/src/notes/.git"));
        assert_eq!(
            label(std::slice::from_ref(&notes)),
            "Move to witty workspace"
        );
        // One has it, under whatever name; a clone of that name is another repo.
        let clone = ws(2, "witty", Some("/fork/witty/.git"));
        let its_own = |name| ws(3, name, Some("/src/witty/.git"));
        for name in ["witty-2", "release prep"] {
            assert_eq!(
                label(&[notes.clone(), clone.clone(), its_own(name)]),
                format!("Move to {name} workspace")
            );
        }
        // None has it, and another workspace has its name.
        for taken in [clone, ws(2, "witty", None)] {
            assert_eq!(
                label(&[notes.clone(), taken]),
                "Move to a new witty workspace"
            );
        }
        // A long name is cut, the repo's and the workspace's.
        let long = "n".repeat(256);
        let cut = format!("Move to {}\u{2026} workspace", "n".repeat(47));
        let whole = format!("Move to {long} workspace");
        let list = [its_own(&long)];
        for (repo_name, list) in [("witty", list.as_slice()), (long.as_str(), &[])] {
            let repo = "/src/witty/.git";
            assert_eq!(offer_label(repo, repo_name, list), cut);
            assert_eq!(
                whole_offer_label(repo, repo_name, list),
                Some(whole.clone())
            );
        }
        assert_eq!(whole_offer_label("/src/witty/.git", "witty", &[]), None);
    }

    #[test]
    fn placed_copy() {
        use PlacedView::{Moved, Opened};
        assert_eq!(placed_text("docs", Moved, false), "Moved to docs.");
        assert_eq!(
            placed_text("docs", Moved, true),
            "Moved to docs, open in another window."
        );
        assert_eq!(
            placed_text("docs", Opened, true),
            "Opened in docs, in another window."
        );
        let long = "n".repeat(256);
        assert_eq!(
            placed_text(&long, Moved, false),
            format!("Moved to {}\u{2026}.", "n".repeat(47))
        );
    }
}
