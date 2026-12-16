//! The window's toasts: the offer to move a terminal to its new repo's
//! workspace, and where a tab this window moved or opened went
//! (`ServerMsg::Placed`). One slot each, shown for [`TOAST_TIME`], which
//! stands still while something covers them. Pure state with injected
//! instants; the drawing is in `app::toasts`.

use std::time::{Duration, Instant};

use jetty_protocol::{PlacedView, TerminalId, WorkspaceId, WorkspaceSummary};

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

/// The window's toasts: at most one of each kind; a newer one replaces an
/// older one of its kind.
#[derive(Default)]
pub struct Toasts {
    offer: Option<Toast>,
    placed: Option<Toast>,
    /// The window's list has had `placed`'s workspace. One that was never in
    /// it is not gone: the list is cut at `MAX_WORKSPACES`.
    placed_listed: bool,
    /// Since when something covers the toasts.
    covered: Option<Instant>,
}

impl Toasts {
    /// Shows an offer for `term`, now in `repo_name`, at `now`. Ignored when
    /// auto workspace per repo is off.
    pub fn offer(&mut self, term: TerminalId, repo_name: &str, now: Instant, auto_on: bool) {
        if auto_on {
            let (text, button) = toast_text(repo_name);
            self.offer = Some(Toast {
                about: About::Offer(term),
                text,
                button,
                shown_at: now,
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
        let placed_first = match (&self.offer, &self.placed) {
            (Some(offer), Some(placed)) => placed.shown_at < offer.shown_at,
            _ => false,
        };
        let pair = if placed_first {
            [&self.placed, &self.offer]
        } else {
            [&self.offer, &self.placed]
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
        for t in self.offer.iter_mut().chain(&mut self.placed) {
            // One that came while they were covered has all its time.
            t.shown_at += now.saturating_duration_since(since.max(t.shown_at));
        }
    }

    /// Removes the toast about `about`.
    pub fn dismiss(&mut self, about: About) {
        for slot in [&mut self.offer, &mut self.placed] {
            if slot.as_ref().is_some_and(|t| t.about == about) {
                *slot = None;
            }
        }
    }

    /// Removes the offer: auto workspace per repo is off.
    pub fn withdraw_offer(&mut self) {
        self.offer = None;
    }

    /// Removes the offer if its terminal is no longer `live`.
    pub fn retain_terminals(&mut self, live: impl Fn(TerminalId) -> bool) {
        self.offer.take_if(|t| match t.about {
            About::Offer(term) => !live(term),
            About::Placed(_) => false,
        });
    }

    /// Takes the window's new workspace list: the message about a workspace
    /// that was in it and is gone goes.
    pub fn workspaces_listed(&mut self, list: &[WorkspaceSummary]) {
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

/// The offer's message and its button label for `repo_name`.
pub fn toast_text(repo_name: &str) -> (String, String) {
    (
        format!("This terminal is now in {repo_name}"),
        format!("Move to {repo_name} workspace"),
    )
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
        toasts.offer(t(term), "a", now, true);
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
        toasts.offer(t(2), "b", later, true);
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
        toasts.offer(t(1), "a", t0, false);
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
        assert_eq!(
            toast_text("jetty"),
            (
                "This terminal is now in jetty".to_string(),
                "Move to jetty workspace".to_string()
            )
        );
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
