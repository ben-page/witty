//! Client commands and terminal events, applied by the router. A scroll or a
//! resize is only checked here: the window's session runs it (`crate::term_op`).
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use witty_core::{DEFAULT_TITLE, StatusInput, TerminalId, WindowId, WorkspaceId};
use witty_protocol::ClientMsg;
use witty_term::TermEvent;
use witty_term::ports::TerminalIo;

use super::Router;
use super::launch::model_launch;
use super::overview_actions::is_row_action;
use super::terminals::Called;
use super::view_pace::ViewCause;
use crate::query::Ask;
use crate::term_op::TermAct;

/// Which terminals a command from a connection may reach.
#[derive(Clone, Copy)]
pub(super) enum Reach {
    /// Those of its window's workspace: scrolling, clicking and selecting.
    Workspace,
    /// Those it shows: its workspace's and its preview. Typing (keys, text
    /// and raw input), pasting, focus reports and marking seen. Resizing
    /// reaches them too (`term_op`).
    Shown,
}

impl Router {
    /// The terminal `t` if client `w`'s workspace contains it.
    pub(super) fn owned(&self, w: WindowId, t: TerminalId) -> Option<&dyn TerminalIo> {
        let c = self.connections.shows(w)?;
        if !c.terms.contains(&t) {
            return None;
        }
        self.terminals.get(t)
    }

    /// The terminal `t` if connection `w` shows it: its window's workspace
    /// holds it, or its Overview previews it (a window or an empty window).
    pub(super) fn shown_to(&self, w: WindowId, t: TerminalId) -> Option<&dyn TerminalIo> {
        let shows = self.connections.get(w).is_some_and(|c| {
            c.preview() == Some(t) || c.shows().is_some_and(|s| s.terms.contains(&t))
        });
        if !shows {
            return None;
        }
        self.terminals.get(t)
    }

    /// [`guarded_in`](Self::guarded_in) for client `w`'s workspace.
    pub(super) fn guarded<R>(
        &mut self,
        window: WindowId,
        term: TerminalId,
        what: &'static str,
        call: impl FnOnce(&dyn TerminalIo) -> R,
    ) -> Option<R> {
        self.guarded_in(Reach::Workspace, window, term, what, call)
    }

    /// Runs `f` on terminal `t` if connection `w` can `reach` it, with
    /// a panic in `f` contained: the terminal is stopped
    /// (`Terminals::guarded`: killed, its later events dropped) and every
    /// client told once, so one terminal's bug does not end the router
    /// thread and every session. `None` when `w` cannot reach `t` or `f`
    /// panicked. Takes `&mut self` because the notice goes through
    /// `broadcast`.
    pub(super) fn guarded_in<R>(
        &mut self,
        reach: Reach,
        window: WindowId,
        term: TerminalId,
        what: &'static str,
        call: impl FnOnce(&dyn TerminalIo) -> R,
    ) -> Option<R> {
        match reach {
            Reach::Workspace => self.owned(window, term),
            Reach::Shown => self.shown_to(window, term),
        }?;
        self.guarded_term(term, what, call)
    }

    /// Runs `f` on terminal `t`, whether or not any window reaches it, with a panic
    /// in `f` contained as in [`guarded_in`](Self::guarded_in). For input
    /// the router sends on its own (see `held_presses`). `None` when `t` is
    /// gone or `f` panicked.
    pub(super) fn guarded_term<R>(
        &mut self,
        term: TerminalId,
        what: &'static str,
        call: impl FnOnce(&dyn TerminalIo) -> R,
    ) -> Option<R> {
        let called = self.terminals.guarded(term, what, call);
        self.told(called)
    }

    /// What a contained call on a terminal returned; `None` when it was gone
    /// or the call panicked, and then every window is told, once per terminal.
    fn told<R>(&mut self, called: Called<R>) -> Option<R> {
        match called {
            Called::Returned(r) => Some(r),
            Called::Gone => None,
            Called::Stopped { first } => {
                if first {
                    self.tell_stopped();
                }
                None
            }
        }
    }

    /// Where `tab` sits in `ws`; `None` when the workspace does not hold it.
    fn tab_position(&self, ws: WorkspaceId, tab: witty_core::TabId) -> Option<usize> {
        self.model
            .workspace(ws)?
            .tabs
            .iter()
            .position(|t| t.id == tab)
    }

    #[allow(clippy::too_many_lines)] // one arm per message: the match names every variant
    pub(super) fn command(&mut self, w: WindowId, msg: ClientMsg) {
        let Some(c) = self.connections.get(w) else {
            return;
        };
        let Some(ws) = c.shows().map(|s| s.workspace) else {
            self.observer_command(w, msg);
            return;
        };
        // Overview rows name their tab or terminal by id, in any workspace.
        if is_row_action(&msg) {
            self.row_action(w, msg);
            return;
        }
        let fx = match msg {
            ClientMsg::NewTab { cwd_from } => self.new_tab(w, ws, cwd_from),
            ClientMsg::Split { term, dir } => self.split(ws, term.into(), dir.into()),
            ClientMsg::ToggleScratch => self.toggle_scratch(ws),
            ClientMsg::PromoteScratch => self.model.promote_scratch(ws),
            ClientMsg::PromotePane { term } => self.model.promote_pane(ws, term.into()),
            ClientMsg::Focus { term } => self.model.focus(ws, term.into()),
            ClientMsg::OpenGit {
                workspace,
                target,
                another,
            } => {
                if WorkspaceId::from(workspace) != ws {
                    return;
                }
                self.open_git(w, ws, target, another)
            }
            ClientMsg::GitAction {
                workspace,
                tab,
                request,
                generation,
                command,
            } => {
                if WorkspaceId::from(workspace) == ws {
                    self.git_action(w, ws, tab.into(), request, generation, *command);
                }
                return;
            }
            ClientMsg::GitRead {
                workspace,
                tab,
                request,
                generation,
                query,
            } => {
                if WorkspaceId::from(workspace) == ws {
                    self.read_git(w, ws, tab.into(), request, generation, query);
                }
                return;
            }
            ClientMsg::DesktopTheme { light } => {
                self.set_desktop_theme(w, light);
                return;
            }
            ClientMsg::ClipboardAnswer { request, allow } => {
                self.answer_clipboard(w, request, allow);
                return;
            }
            ClientMsg::Hosting {
                workspace,
                tab,
                request,
                query,
            } => {
                if WorkspaceId::from(workspace) == ws {
                    self.hosting_query(w, ws, tab.into(), request, *query);
                }
                return;
            }
            ClientMsg::GitPage { tab, page } => {
                self.model.set_git_page(ws, tab.into(), page.into())
            }
            ClientMsg::SelectTab { tab } => match self.tab_position(ws, tab.into()) {
                Some(index) => self.model.select_tab(ws, index),
                None => return,
            },
            ClientMsg::MoveTab { tab, to } => match self.tab_position(ws, tab.into()) {
                Some(from) => {
                    let last = self.model.workspace(ws).map_or(0, |wk| wk.tabs.len() - 1);
                    self.model.move_tab(ws, from, index_of(to).min(last))
                }
                None => return,
            },
            // Only within the client's own workspace (`ws`): the model looks
            // the tab up there.
            ClientMsg::OpenLayout {
                workspace,
                name,
                nodes,
            } => {
                if WorkspaceId::from(workspace) == ws {
                    self.open_layout(w, ws, name.as_str(), nodes.into_vec());
                }
                return;
            }
            ClientMsg::Broadcast {
                tab,
                focused,
                members,
                input,
            } => {
                self.broadcast_input(w, tab, focused, &members, &input);
                return;
            }
            ClientMsg::ArrangePane { tab, term, action } => {
                self.model
                    .arrange_pane(ws, tab.into(), term.into(), action.into())
            }
            ClientMsg::SwapPanes { tab, first, second } => {
                self.model
                    .swap_panes(ws, tab.into(), first.into(), second.into())
            }
            ClientMsg::SetRatio { tab, a, b, ratio } => {
                self.model
                    .set_ratio(ws, tab.into(), a.into(), b.into(), ratio)
            }
            ClientMsg::Launch { spec, place } => self.launch(w, ws, &spec, &place),
            // The spec's folder is ignored: the record's folder is used.
            ClientMsg::ReopenClosed {
                session,
                rerun,
                launch,
            } => self.reopen_in(
                w,
                ws,
                session.into(),
                rerun,
                launch.as_ref().map(model_launch),
            ),
            ClientMsg::QuitAll => self.quit_all(w),
            ClientMsg::Detach => return self.detach(w),
            ClientMsg::DropTabOutside { tab } => return self.drop_tab_outside(w, tab.into()),
            ClientMsg::ClaimDroppedTab { tab, index } => {
                return self.claim_dropped_tab(w, tab.into(), index);
            }
            ClientMsg::SetPrefs(p) => return self.set_prefs(w, p),
            ClientMsg::RescanInstalled => return self.rescan_installed(),
            ClientMsg::SetWittyMode { on } => {
                self.connections.publish_witty_mode(on);
                return;
            }
            ClientMsg::CreateWorkspaceIn {
                directory,
                name,
                launch,
            } => {
                return self.create_workspace_in(w, directory, name.as_deref(), launch.as_ref());
            }
            ClientMsg::MoveWorkspace {
                workspace,
                new_window,
            } => {
                return self.move_workspace(w, workspace.into(), new_window);
            }
            ClientMsg::SwitchWorkspace { to, launch } => {
                return self.switch_workspace(w, &to, launch.as_ref());
            }
            ClientMsg::RenameWorkspace { workspace, name } => {
                return self.rename_workspace(workspace.into(), name.into_string());
            }
            ClientMsg::EndWorkspace { workspace } => {
                return self.end_workspace(w, workspace.into());
            }
            ClientMsg::SubscribeOverview { on } => return self.subscribe_overview(w, on),
            ClientMsg::WindowFocused { focused } => return self.window_focused(w, focused),
            ClientMsg::Preview { term } => return self.set_preview(w, term.map(Into::into)),
            ClientMsg::Reveal {
                term,
                activation_token,
            } => return self.reveal(w, term.into(), activation_token),
            ClientMsg::RaiseWorkspace {
                workspace,
                activation_token,
            } => return self.raise_workspace(w, workspace.into(), activation_token),
            ClientMsg::SetAttention { term, attention } => {
                return self.set_attention(term.into(), attention);
            }
            ClientMsg::ShowOverview {
                activation_token,
                request,
            } => return self.show_overview(w, activation_token, request),
            ClientMsg::AnswerHeld { term, run } => return self.answer_held(w, term.into(), run),
            ClientMsg::Sync { id } => return self.sync(w, id),
            // Commands aimed at one terminal, and those no window's workspace
            // acts on (`terminal_command` says who handles them). The row
            // actions (`Close*`, `RenameTab`, `MoveTab*`, `MoveTerminal*`)
            // never get here: `is_row_action` diverts them to `row_action`
            // first.
            other @ (ClientMsg::Hello { .. }
            | ClientMsg::Pace { .. }
            | ClientMsg::FrameDone { .. }
            | ClientMsg::Paste { .. }
            | ClientMsg::PasteRaw { .. }
            | ClientMsg::DropPaths { .. }
            | ClientMsg::Resize { .. }
            | ClientMsg::Scroll { .. }
            | ClientMsg::ScrollToBottom { .. }
            | ClientMsg::Mouse { .. }
            | ClientMsg::CloseTerminal { .. }
            | ClientMsg::CloseTab { .. }
            | ClientMsg::CloseUnlessRunning(_)
            | ClientMsg::RenameTab { .. }
            | ClientMsg::Attach { .. }
            | ClientMsg::MoveTabToNewWindow { .. }
            | ClientMsg::MoveTabToWorkspace { .. }
            | ClientMsg::MoveTerminalToWorkspace { .. }
            | ClientMsg::MarkSeen { .. }
            | ClientMsg::ActivityOutput { .. }
            | ClientMsg::Consent { .. }
            | ClientMsg::DesktopServices { .. }
            | ClientMsg::Key { .. }
            | ClientMsg::Text { .. }
            | ClientMsg::FocusReport { .. }
            | ClientMsg::SelectRange { .. }
            | ClientMsg::Span { .. }
            | ClientMsg::Search { .. }
            | ClientMsg::SearchVisible { .. }
            | ClientMsg::ScrollTo { .. }
            | ClientMsg::ScrollToOffset { .. }
            | ClientMsg::ScrollToTop { .. }
            | ClientMsg::MarkAllSeen
            | ClientMsg::MoveTerminalToNewWindow { .. }
            | ClientMsg::QuickSelect { .. }
            | ClientMsg::SubscribeMessages { .. }
            | ClientMsg::SetPairStopped { .. }
            | ClientMsg::DiscardMessage { .. }
            | ClientMsg::SetTerminalMessages { .. }
            | ClientMsg::SetAgentMessages { .. }
            | ClientMsg::LinkAt { .. }) => return self.terminal_command(w, other),
        };
        self.apply(fx);
    }

    /// Commands aimed at one terminal's PTY, emulator state or activity log,
    /// the answer to a consent request, what windows ask about messages
    /// between agents, and Clear all. Typing, pasting,
    /// marking seen and resizing reach the terminals connection `w` shows
    /// (its workspace's and its preview); Clear all reaches every terminal;
    /// everything else only its workspace's, so a preview never scrolls or
    /// clicks the real terminal.
    #[allow(clippy::too_many_lines)] // one arm per message: the match names every variant
    pub(super) fn terminal_command(&mut self, w: WindowId, msg: ClientMsg) {
        match msg {
            ClientMsg::ActivityOutput { term, entry } => {
                self.activity_output(w, term.into(), entry);
            }
            ClientMsg::Consent {
                adapter,
                about,
                choice,
            } => self.consent(w, &adapter, about, choice),
            ClientMsg::Paste { term, text } => self.paste(w, term, &text),
            ClientMsg::PasteRaw { term, text } => self.paste_raw(w, term, &text),
            ClientMsg::DropPaths { term, text } => self.drop_paths(w, term, &text),
            ClientMsg::QuickSelect {
                term,
                request,
                top,
                patterns,
            } => self.query(
                w,
                term,
                "quick select",
                Ask::Quick {
                    request,
                    top,
                    patterns,
                },
            ),
            ClientMsg::Key { term, event } => self.key(w, term, &event),
            ClientMsg::Text { term, text } => self.text(w, term, &text),
            ClientMsg::FocusReport { term, focused } => self.focus_report(w, term, focused),
            ClientMsg::MarkSeen { term } => {
                let t = term.into();
                if self.shown_to(w, t).is_some() {
                    self.status_input(t, StatusInput::Seen);
                }
            }
            ClientMsg::MarkAllSeen => self.mark_all_seen(),
            ClientMsg::Resize {
                term,
                cols,
                rows,
                cell_px,
            } => {
                self.term_op(
                    w,
                    term.into(),
                    TermAct::Resize {
                        cols,
                        rows,
                        cell_px,
                    },
                );
            }
            ClientMsg::Scroll { term, delta } => {
                self.term_op(w, term.into(), TermAct::Scroll(delta));
            }
            ClientMsg::ScrollToBottom { term } => {
                self.term_op(w, term.into(), TermAct::ScrollToBottom);
            }
            ClientMsg::Mouse { term, event } => self.mouse(w, term, event),
            // Every query is answered once, in its turn, even for a
            // terminal that is not the client's or whose call panicked: the
            // client queues its copies (see `queries`).
            ClientMsg::SelectRange { term, range, block } => {
                self.query(w, term, "select range", Ask::Text { range, block });
            }
            ClientMsg::Span {
                term,
                request,
                at,
                kind,
                word_chars,
            } => {
                let ask = Ask::Span {
                    request,
                    at,
                    kind,
                    word_chars: word_chars.into_string(),
                };
                self.query(w, term, "span", ask);
            }
            ClientMsg::Search {
                term,
                request,
                query,
            } => self.query(w, term, "search", Ask::Search { request, query }),
            ClientMsg::SearchVisible {
                term,
                request,
                query,
                within,
            } => {
                let ask = Ask::Visible {
                    request,
                    query,
                    within,
                };
                self.query(w, term, "search visible", ask);
            }
            ClientMsg::LinkAt { term, request, at } => self.link_at(w, term, request, at),
            ClientMsg::ScrollTo { term, at } => {
                self.term_op(w, term.into(), TermAct::ScrollTo(at));
            }
            ClientMsg::ScrollToTop { term, at } => {
                self.term_op(w, term.into(), TermAct::ScrollToTop(at));
            }
            ClientMsg::ScrollToOffset { term, offset } => {
                self.term_op(w, term.into(), TermAct::ScrollToOffset(offset));
            }
            ClientMsg::SubscribeMessages { on } => self.subscribe_messages(w, on),
            ClientMsg::SetPairStopped { a, b, stopped } => self.set_pair_stopped(a, b, stopped),
            ClientMsg::DiscardMessage { id } => self.discard_message(id),
            ClientMsg::SetTerminalMessages { term, on } => {
                self.set_terminal_messages(term.into(), on);
            }
            ClientMsg::SetAgentMessages { adapter, on } => self.wish_messages(w, &adapter, on),
            // Hello, Pace and FrameDone are handled by the client's threads,
            // Attach by the listener, and DesktopServices only from the tray
            // (`observer_command`); `command` handles the rest (`Sync`
            // included) before it gets here. The row actions (`Close*`, `RenameTab`, `MoveTab*`, `MoveTerminal*`) are
            // diverted to `row_action` by `is_row_action` before reaching this arm.
            ClientMsg::Sync { .. }
            | ClientMsg::Hello { .. }
            | ClientMsg::Pace { .. }
            | ClientMsg::FrameDone { .. }
            | ClientMsg::NewTab { .. }
            | ClientMsg::Split { .. }
            | ClientMsg::CloseTerminal { .. }
            | ClientMsg::CloseTab { .. }
            | ClientMsg::CloseUnlessRunning(_)
            | ClientMsg::Focus { .. }
            | ClientMsg::OpenGit { .. }
            | ClientMsg::GitPage { .. }
            | ClientMsg::CreateWorkspaceIn { .. }
            | ClientMsg::MoveWorkspace { .. }
            | ClientMsg::GitAction { .. }
            | ClientMsg::GitRead { .. }
            | ClientMsg::Hosting { .. }
            | ClientMsg::DesktopTheme { .. }
            | ClientMsg::ClipboardAnswer { .. }
            | ClientMsg::SelectTab { .. }
            | ClientMsg::MoveTab { .. }
            | ClientMsg::RenameTab { .. }
            | ClientMsg::ReopenClosed { .. }
            | ClientMsg::QuitAll
            | ClientMsg::Detach
            | ClientMsg::Broadcast { .. }
            | ClientMsg::OpenLayout { .. }
            | ClientMsg::ArrangePane { .. }
            | ClientMsg::SwapPanes { .. }
            | ClientMsg::SetRatio { .. }
            | ClientMsg::Attach { .. }
            | ClientMsg::MoveTabToNewWindow { .. }
            | ClientMsg::DropTabOutside { .. }
            | ClientMsg::ClaimDroppedTab { .. }
            | ClientMsg::ToggleScratch
            | ClientMsg::PromoteScratch
            | ClientMsg::Launch { .. }
            | ClientMsg::SetPrefs(_)
            | ClientMsg::RescanInstalled
            | ClientMsg::SetWittyMode { .. }
            | ClientMsg::SwitchWorkspace { .. }
            | ClientMsg::RenameWorkspace { .. }
            | ClientMsg::MoveTabToWorkspace { .. }
            | ClientMsg::MoveTerminalToWorkspace { .. }
            | ClientMsg::SubscribeOverview { .. }
            | ClientMsg::Preview { .. }
            | ClientMsg::Reveal { .. }
            | ClientMsg::SetAttention { .. }
            | ClientMsg::WindowFocused { .. }
            | ClientMsg::ShowOverview { .. }
            | ClientMsg::DesktopServices { .. }
            | ClientMsg::PromotePane { .. }
            | ClientMsg::EndWorkspace { .. }
            | ClientMsg::RaiseWorkspace { .. }
            | ClientMsg::AnswerHeld { .. }
            | ClientMsg::MoveTerminalToNewWindow { .. } => {}
        }
    }

    /// Applies what terminal `t`'s pending slot holds, in arrival order.
    pub(super) fn term_events(&mut self, t: TerminalId) {
        let _span = tracing::debug_span!("terminal", id = t.get()).entered();
        // The slot's lock is held only for the take: the reader merges into
        // a fresh slot while these are applied, and wakes the router again.
        // A panic below leaves `taken` empty, which only costs its capacity.
        let now = self.now.at;
        let mut events = self.terminals.take_events(t, now);
        // Whether the terminal's tab title may have changed.
        let mut retitled = false;
        // Whether its status or status message changed.
        let mut restatused = false;
        // Whether a program status report arrived (its app or title may
        // have changed).
        let mut reported = false;
        let mut rest = events.drain(..);
        while let Some(ev) = rest.next() {
            let before = self.before_event(t, &ev, rest.as_slice());
            restatused |= before.changed;
            match ev {
                TermEvent::Title(title) => {
                    if before.found {
                        self.model.set_title_found_with_place(t, title);
                    } else {
                        self.model.set_title(t, title);
                    }
                    retitled = true;
                }
                TermEvent::ResetTitle => {
                    self.model.set_title(t, DEFAULT_TITLE.to_owned());
                    retitled = true;
                }
                // The folder names the tab when the program sets no title. Its host decides whether paths link.
                TermEvent::Cwd { host, path } => {
                    self.note_cwd_host(t, &host);
                    retitled |= self.reported_cwd(t, &host, path);
                }
                TermEvent::Shell(mark) => restatused |= self.shell_mark(t, mark),
                TermEvent::Progress(p) => {
                    restatused |= self.status.apply(t, StatusInput::Progress(p), now);
                }
                TermEvent::ProgramStatus(r) => {
                    // A full terminal reset clears the root program status.
                    if r.state == witty_core::ReportState::Clear && r.id.is_none() {
                        self.clipboard.cancel(t);
                    }
                    restatused |= self.status.apply(t, StatusInput::Report(r), now);
                    reported = true;
                }
                TermEvent::Bell => restatused |= self.status.apply(t, StatusInput::Bell, now),
                TermEvent::ClipboardWrite(text) => self.program_clipboard(t, text),
                TermEvent::Notification(n) => {
                    restatused |= self.program_notification(t, &n, now);
                }
                // Events added to witty-term later are ignored until the
                // router has a use for them. Query replies are not events:
                // witty-pty writes them to the PTY itself.
                _ => {}
            }
        }
        drop(rest);
        self.terminals.reuse(events);
        if restatused {
            self.status_changed(&[t], ViewCause::Output);
        }
        if reported {
            self.sync_status_app(t);
            // A status record's title names the tab.
            retitled = true;
        }
        // The Overview shows every terminal's title and folder, attached or
        // not; it is paced as the view is.
        if retitled {
            self.overview.mark_stale_from_output();
        }
        // A tab shows its first pane's title, so only that terminal's is
        // offered at once, and only when it changed; the view is paced
        // (`paced_refresh`), so a pane retitling itself in a loop costs one
        // view per interval. The other panes' titles, which only the tab's
        // tooltip shows, go with the next poll (`poll_busy_all`). A window
        // whose paced view waits is not compared: that view carries the title,
        // and comparing would read folders.
        if retitled
            && let Some(w) = self.connections.holder_of(t)
            && !self.view_pace.is_pending(w)
            && let Some(ws) = self.connections.workspace_of(w)
            && self.names_a_tab(ws, t)
            && self.titles_changed(w)
        {
            self.refresh_from_output(ws);
        }
    }

    /// Hands `act` on terminal `t` to window `w`'s session, which runs it
    /// under the terminal's lock (`crate::session`): the router waits for no
    /// terminal. A resize is for a terminal `w` shows (its workspace's or its
    /// preview), and the last one received wins (`OpTurn`); a scroll only for
    /// one of `w`'s workspace, so a preview never scrolls the terminal it
    /// shows. Any other is dropped. A window over its backlog budget is
    /// marked overflowed (see `connections`).
    fn term_op(&mut self, w: WindowId, t: TerminalId, act: TermAct) {
        let reaches = match act {
            TermAct::Resize { .. } => self.shown_to(w, t),
            TermAct::Scroll(_)
            | TermAct::ScrollToBottom
            | TermAct::ScrollTo(_)
            | TermAct::ScrollToTop(_)
            | TermAct::ScrollToOffset(_) => self.owned(w, t),
        };
        if reaches.is_none() {
            return;
        }
        let built = self.terminals.op(t, w, act);
        if let Some(op) = self.told(built) {
            self.connections.send_with(w, |out| out.op(op));
        }
    }

    /// Whether `t` is the first pane of one of `ws`'s tabs, whose title is the tab's.
    fn names_a_tab(&self, ws: WorkspaceId, t: TerminalId) -> bool {
        self.model.workspace(ws).is_some_and(|wk| {
            let mut layouts = wk.tabs.iter().filter_map(witty_core::Tab::layout);
            layouts.any(|layout| layout.first() == t)
        })
    }
}

/// A wire index as a `usize`; out-of-range values stay out of range.
pub(super) fn index_of(i: u32) -> usize {
    usize::try_from(i).unwrap_or(usize::MAX)
}
