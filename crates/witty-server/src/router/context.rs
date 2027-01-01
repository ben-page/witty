//! Terminal context in the router: a lookup asked of the context service whenever a terminal's folder changes
//! (`folders` says when), and the service's answers stored in the model and sent to the window showing the terminal. An
//! answer for a folder the terminal has left since is dropped ([`ContextLookups`]). With auto workspace per repo on, a
//! first context or a change of repo may make its workspace adopt the repo, a move into another repo is offered to the
//! window, and a probe's answer places the tab that waited for it.
//!
//! The router never waits on the service: every call only sends, and answers
//! come back as [`RouterMsg::Context`] through [`ContextToRouter`].

mod lookups;

use crossbeam_channel::Sender;
use witty_core::{ContextAnswer, ContextKey, ContextSink, GitContext, TerminalId};
use witty_protocol::ServerMsg;
use witty_term::ports::TerminalIo;

pub(super) use lookups::ContextLookups;

use super::{Router, RouterMsg};
use witty_protocol::{WireName, WirePath};

/// The context service's sink: forwards every answer into the router's inbox.
pub(super) struct ContextToRouter {
    pub(super) tx: Sender<RouterMsg>,
}

impl ContextSink for ContextToRouter {
    /// Never blocks: the context host's `Drop` joins its thread, so a sink
    /// that waited on the router could deadlock against it. The inbox is
    /// unbounded, so `try_send` fails only once the router is gone, and the
    /// answer is then dropped.
    fn context(&self, answer: ContextAnswer) {
        let _ = self.tx.try_send(RouterMsg::Context(answer));
    }
}

impl Router {
    /// Called every busy poll; every fourth call (`StatusTracker::unshown_due`) looks at the folder of each live
    /// terminal that no window shows and whose shell reports none, so a detached terminal keeps its context. A look is
    /// at most three link reads in `/proc`: the folder, and the two mount namespaces compared. Shown terminals are
    /// looked at by the busy poll itself.
    pub(super) fn observe_unshown_cwds(&mut self) {
        if !self.status.unshown_due() {
            return;
        }
        let unshown: Vec<TerminalId> = self
            .terminals
            .ids()
            .filter(|t| self.connections.holder_of(*t).is_none())
            .collect();
        self.observe_cwds(&unshown);
    }

    /// Terminal `t`'s shell is at a prompt: the command before it may have changed the folder, which is then asked
    /// about, or the branch, which a refresh finds. With a program in front it is only refreshed. The shell behind that
    /// program has usually not moved. With type-ahead it can have: the prompt after a `cd` is handled when the next
    /// program is already in front. The poll then finds the folder of a shell that reports none.
    pub(super) fn follow_prompt(&mut self, t: TerminalId) {
        let shell = self
            .terminals
            .get(t)
            .is_some_and(TerminalIo::foreground_is_shell);
        if !(shell && self.follow_folder(t)) {
            self.context.refresh(t);
        }
    }

    /// Terminal `t`'s shell, or a program in front of it, reported its folder (OSC 7). Only a folder on this machine is
    /// taken, so a shell over ssh never hands a remote path to a local launch, split, context lookup or restore; the last
    /// local folder stays. The report doesn't say who sent it: it is taken for that of whoever is in front now (one
    /// ioctl). That is wrong if the foreground changed since; `Model::shell_mark` corrects it for an integrated shell.
    /// Returns whether the report was taken.
    pub(super) fn reported_cwd(&mut self, t: TerminalId, host: &str, path: String) -> bool {
        if !witty_term::is_local_host(host, self.host_name.as_deref()) {
            return false;
        }
        let changed = if self.shell_in_front_now(t) {
            self.model.set_cwd(t, path)
        } else {
            self.model.set_program_cwd(t, path)
        };
        if changed {
            self.follow_folder(t);
        }
        true
    }

    /// An answer from the context service. One for a folder its terminal has left since is dropped
    /// ([`ContextLookups::answered`]). A terminal's changed context is stored, and the workspace holding it gets a new
    /// view (if a window shows it) and a new Overview, both paced as the terminal's output is: every terminal's context
    /// answer is treated as caused by output, since most lookups are asked for by its output (a folder change, OSC 7, a
    /// prompt), though some come from a terminal's start, the poll or a detach. A first context or a change of repo may
    /// make that workspace adopt the repo (when the terminal is its only one), and a move into another repo is offered
    /// to the window showing the terminal (when it can move out) ([`maybe_adopt`](Self::maybe_adopt),
    /// [`offer_repo`](Self::offer_repo)).
    ///
    /// A probe's answer places the tab waiting for it. Answers for closed terminals and placed tabs change nothing.
    pub(super) fn on_context(&mut self, answer: ContextAnswer) {
        let ContextAnswer { key, folder, ctx } = answer;
        match key {
            ContextKey::Terminal(t) => {
                if !self.context.answered(t, &folder) {
                    return;
                }
                let Some(change) = self.model.set_context(t, ctx) else {
                    return;
                };
                let holder = self
                    .model
                    .workspaces()
                    .find(|wk| wk.terminals().contains(&t))
                    .map(|wk| wk.id);
                let Some(ws) = holder else {
                    return;
                };
                // Asked for by the terminal's output, so paced like it; the Overview is marked here too, as no
                // window may show `ws`. The workspace list, adoption and the offer go at once.
                self.refresh_from_output(ws);
                self.overview.mark_stale_from_output();
                self.publish_workspaces();
                if change.first || change.repo_changed {
                    self.maybe_adopt(ws);
                }
                if let Some(git) = change.offer {
                    self.offer_repo(t, &git);
                }
            }
            ContextKey::Probe(id) => {
                if let Some(ws) = self.placement.directories.remove(&id) {
                    if let Some(git) = ctx.git {
                        let fx = self.model.bind_directory_repo(ws, &git);
                        self.apply(fx);
                    }
                } else if let Some(p) = self.placement.answered(id) {
                    // Placed once an upgrade under way ends, if it does not hand over (see `takeover`).
                    if let Some((p, ctx)) = self.takeover.hold_placement(p, ctx) {
                        self.place_tab(p, Some(ctx));
                    }
                }
            }
        }
    }

    /// Offers the window showing terminal `t` a move to `git`'s repo
    /// workspace, when that window has auto workspace per repo on. The repo
    /// name is cut to the wire's cap.
    fn offer_repo(&mut self, t: TerminalId, git: &GitContext) {
        let holder = self.connections.holder_of(t);
        let Some(w) = holder.filter(|w| self.auto_on(*w)) else {
            return;
        };
        // A repo id longer than the wire carries gets no offer (its
        // terminal shows no context either).
        let Some(repo) = WirePath::new(git.repo.as_str()) else {
            return;
        };
        let msg = ServerMsg::RepoOffer {
            term: t.into(),
            repo,
            repo_name: WireName::cut(git.repo_name.as_str()),
        };
        self.connections.send(w, msg);
    }
}

#[cfg(test)]
mod tests {
    use witty_core::{Cwd, WindowId};
    use witty_protocol::{AttachTo, ClientMsg};
    use witty_term::TermEvent;

    use crate::router::test_support::{RouterHarness, config, recording_context, router};

    /// Delivers `ev` to the router as the PTY reader does.
    fn feed(r: &mut super::Router, t: witty_core::TerminalId, ev: TermEvent) {
        r.terminals.pending().merge(t, vec![ev]);
        r.term_events(t);
    }

    fn report(host: &str, path: &str) -> TermEvent {
        TermEvent::Cwd {
            host: host.into(),
            path: path.into(),
        }
    }

    /// A folder reported from another host (a shell over ssh) is not a
    /// local folder: launches, splits, the context and restore keep the
    /// last local one.
    #[test]
    fn only_a_local_osc7_folder_is_the_terminals_folder() {
        let mut r = router();
        r.host_name = Some("box".into());
        let (ws, _) = r.model.attach_window(WindowId::from(1)).expect("attach");
        let t = r.model.workspace(ws).expect("workspace").terminals()[0];
        let cwd = |r: &super::Router| r.model.terminal(t).map(|i| i.cwd.clone());

        feed(&mut r, t, report("", "/a"));
        assert_eq!(cwd(&r), Some(Cwd::Reported("/a".into())));
        feed(&mut r, t, report("far", "/remote"));
        assert_eq!(cwd(&r), Some(Cwd::Reported("/a".into())));
        feed(&mut r, t, report("localhost", "/b"));
        assert_eq!(cwd(&r), Some(Cwd::Reported("/b".into())));
        feed(&mut r, t, report("BOX", "/c"));
        assert_eq!(cwd(&r), Some(Cwd::Reported("/c".into())));
    }

    /// A terminal closed on purpose is forgotten at the close, once, not when its process is seen to end: this
    /// script never reports an exit, and one that comes late adds nothing.
    #[test]
    fn closing_a_terminal_forgets_its_context_before_it_exits() {
        let mut cfg = config();
        let calls = recording_context(&mut cfg);
        let mut h = RouterHarness::new(cfg);
        h.attach(1, AttachTo::Default);
        let now = h.r.now;
        h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
        let tabs = h.r.connections.terms_of(WindowId::from(1));
        let t = tabs[1];
        assert_eq!(calls.forgets(t), 0, "forgotten before it closed");

        h.terminal(t).hold_kill();
        h.from(1, ClientMsg::CloseTerminal { term: t.into() }, now);
        assert_eq!(calls.forgets(t), 1, "not forgotten at the close");
        h.terminal(t).exit(Some(0));
        h.tick(now);
        assert_eq!(calls.forgets(t), 1, "forgotten again at its exit");
    }

    /// A terminal whose process ends by itself is forgotten once, at its exit.
    #[test]
    fn a_terminal_that_exits_by_itself_is_forgotten_once() {
        let mut cfg = config();
        let calls = recording_context(&mut cfg);
        let mut h = RouterHarness::new(cfg);
        h.attach(1, AttachTo::Default);
        let now = h.r.now;
        h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
        let t = h.r.connections.terms_of(WindowId::from(1))[1];
        assert_eq!(calls.forgets(t), 0, "forgotten before it exited");
        h.terminal(t).exit(Some(0));
        h.tick(now);
        assert_eq!(calls.forgets(t), 1);
    }
}
