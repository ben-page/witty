//! Ending a whole workspace: every terminal of its tabs, then its scratch terminal; and dropping a terminal that never
//! started.

use super::{Effect, Model};
use crate::ids::{TerminalId, WorkspaceId};
use crate::time::UnixSeconds;

impl Model {
    /// Ends workspace `ws`: every terminal of its tabs, then its scratch terminal, each recorded in Recently closed
    /// (their running command kept, as for a close). The workspace is removed; the window showing it, if any, gets
    /// `WorkspaceEnded` (the adapter decides whether that window shows another workspace or closes). Unknown `ws`: no
    /// effects.
    pub fn end_workspace(&mut self, ws: WorkspaceId, now_unix: UnixSeconds) -> Vec<Effect> {
        checked!(self, {
            let Some(wk) = self.workspaces.get(&ws) else {
                return Vec::new();
            };
            // Tabs' terminals in tab order, then the scratch terminal. Removing the last tab retires the workspace, which
            // ends the scratch terminal; it is then gone from the model, so ending it here again is a no-op.
            let ts = wk.terminals();
            self.end_terminals(&ts, now_unix, true)
        })
    }

    /// Ends terminal `t`, which never started (its spawn failed or was refused): removed from its layout, and its
    /// workspace retired if that was its last terminal, but never recorded in Recently closed and never killed (there
    /// is no process). `PersistRecentlyClosed` appears only when a retired workspace's scratch terminal was recorded.
    /// Unknown `t`: no effects.
    pub fn drop_unstarted(&mut self, t: TerminalId, now_unix: UnixSeconds) -> Vec<Effect> {
        checked!(self, {
            let mut fx = Vec::new();
            self.end_one(t, now_unix, false, false, &mut fx);
            if fx.contains(&Effect::PersistRecentlyClosed) && self.terminals.is_empty() {
                fx.push(Effect::ServerMayExit);
            }
            fx
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::ids::WorkspaceId;
    use crate::layout::SplitDir;
    use crate::lifecycle::test_support::{first_terminal, run_command, two_windows, w};
    use crate::lifecycle::{Effect, Model};
    use crate::time::UnixSeconds;

    fn count(fx: &[Effect], e: &Effect) -> usize {
        fx.iter().filter(|x| *x == e).count()
    }

    #[test]
    fn every_way_a_workspace_ends_reports_its_window_and_closes_none() {
        type End = fn(&mut Model, WorkspaceId, WorkspaceId) -> Vec<Effect>;
        let ways: [(&str, End); 5] = [
            ("terminal_exited", |m, b, _| {
                let t = first_terminal(m, b);
                m.terminal_exited(t, UnixSeconds(9))
            }),
            ("close_terminal", |m, b, _| {
                let t = first_terminal(m, b);
                m.close_terminal(t, UnixSeconds(9))
            }),
            ("close_tab", |m, b, _| {
                let tab = m.workspace(b).unwrap().tabs[0].id;
                m.close_tab(b, tab, UnixSeconds(9))
            }),
            ("end_workspace", |m, b, _| {
                m.end_workspace(b, UnixSeconds(9))
            }),
            ("move_tab_to_workspace", |m, b, a| {
                let tab = m.workspace(b).unwrap().tabs[0].id;
                m.move_tab_to_workspace(b, tab, a, None, UnixSeconds(9))
            }),
        ];
        for (name, end) in ways {
            for scratch in [false, true] {
                let case = format!("{name}, scratch: {scratch}");
                let (mut m, a, b) = two_windows();
                let (d, _) = m.attach_window(w(3)).unwrap();
                m.detach_window(w(3), UnixSeconds(2));
                if scratch {
                    m.toggle_scratch(b, None);
                }
                let fx = end(&mut m, b, a);
                let ended = Effect::WorkspaceEnded {
                    workspace: b,
                    window: w(2),
                };
                assert_eq!(count(&fx, &ended), 1, "{case}");
                assert!(
                    !fx.iter().any(|e| matches!(e, Effect::CloseWindow(_))),
                    "{case}"
                );
                assert!(m.workspace(b).is_none(), "{case}");
                assert_eq!(m.detached(), [d], "{case}");
                assert!(m.attach_window_to(w(2), d).is_some(), "{case}");
                assert_eq!(m.workspace(d).unwrap().shown_in, Some(w(2)), "{case}");
            }
        }
    }

    #[test]
    fn end_workspace_ends_every_terminal_once() {
        let (mut m, a, _) = two_windows();
        let t0 = first_terminal(&m, a);
        m.split(a, t0, SplitDir::Right, None);
        m.toggle_scratch(a, None);
        let ts = m.workspace(a).unwrap().terminals();
        assert_eq!(ts.len(), 4);
        let before = m.recently_closed().len();
        let fx = m.end_workspace(a, UnixSeconds(9));
        for t in &ts {
            assert_eq!(count(&fx, &Effect::KillTerminal(*t)), 1);
            assert!(m.terminal(*t).is_none());
        }
        assert_eq!(m.recently_closed().len(), before + 4);
        assert_eq!(count(&fx, &Effect::PersistRecentlyClosed), 1);
        assert_eq!(
            count(
                &fx,
                &Effect::WorkspaceEnded {
                    workspace: a,
                    window: w(1)
                }
            ),
            1
        );
        assert!(!fx.iter().any(|e| matches!(e, Effect::CloseWindow(_))));
        assert!(m.workspaces().all(|wk| wk.id != a));
        assert!(m.workspace(a).is_none());
    }

    #[test]
    fn end_workspace_leaves_other_workspaces_alone() {
        let (mut m, a, b) = two_windows();
        let tb = first_terminal(&m, b);
        let before = m.workspace(b).unwrap().clone();
        let fx = m.end_workspace(a, UnixSeconds(9));
        assert!(!fx.contains(&Effect::WorkspaceChanged(b)));
        assert!(!fx.iter().any(|e| matches!(e, Effect::CloseWindow(_))));
        assert!(!fx.contains(&Effect::WorkspaceEnded {
            workspace: b,
            window: w(2)
        }));
        assert_eq!(m.workspace(b).unwrap(), &before);
        assert!(m.terminal(tb).is_some());
    }

    #[test]
    fn end_detached_workspace_closes_no_window() {
        let (mut m, a, _) = two_windows();
        m.detach_window(w(1), UnixSeconds(5));
        assert_eq!(m.detached(), &[a]);
        let fx = m.end_workspace(a, UnixSeconds(9));
        assert!(
            !fx.iter()
                .any(|e| matches!(e, Effect::CloseWindow(_) | Effect::WorkspaceEnded { .. }))
        );
        assert_eq!(m.detached(), []);
        assert!(m.workspace(a).is_none());
        assert!(fx.iter().any(|e| matches!(e, Effect::KillTerminal(_))));
    }

    #[test]
    fn end_the_last_workspace_lets_the_server_exit() {
        let mut m = Model::new(vec![]);
        let (ws, _) = m.attach_window(w(1)).unwrap();
        let fx = m.end_workspace(ws, UnixSeconds(9));
        assert!(fx.contains(&Effect::ServerMayExit));
        assert!(m.should_exit(0));
    }

    #[test]
    fn end_unknown_or_ended_workspace_does_nothing() {
        let (mut m, a, b) = two_windows();
        m.end_workspace(a, UnixSeconds(9));
        assert_eq!(m.end_workspace(a, UnixSeconds(10)), vec![]);
        m.end_workspace(b, UnixSeconds(11));
        assert_eq!(m.end_workspace(b, UnixSeconds(12)), vec![]);
    }

    #[test]
    fn end_workspace_records_running_commands() {
        let (mut m, a, _) = two_windows();
        let t = first_terminal(&m, a);
        run_command(&mut m, t, "npm run dev");
        m.end_workspace(a, UnixSeconds(9));
        let with = m
            .recently_closed()
            .iter()
            .filter(|r| r.last_command.as_deref() == Some("npm run dev"))
            .count();
        assert_eq!(with, 1);
    }

    fn spawned(fx: &[Effect]) -> crate::ids::TerminalId {
        fx.iter()
            .find_map(|e| match e {
                Effect::SpawnTerminal { id, .. } => Some(*id),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn a_terminal_that_never_started_leaves_no_session() {
        let (mut m, a, _) = two_windows();
        let before = m.recently_closed().len();
        let tabs = m.workspace(a).unwrap().tabs.len();
        let active = m.workspace(a).unwrap().active_tab;
        let id = spawned(&m.new_tab(a, None));
        assert_eq!(m.workspace(a).unwrap().tabs.len(), tabs + 1);
        let fx = m.drop_unstarted(id, UnixSeconds(9));
        assert_eq!(m.recently_closed().len(), before);
        assert!(m.terminal(id).is_none());
        let wk = m.workspace(a).unwrap();
        assert_eq!(wk.tabs.len(), tabs);
        assert_eq!(wk.active_tab, active);
        assert!(fx.contains(&Effect::WorkspaceChanged(a)));
        assert!(!fx.contains(&Effect::PersistRecentlyClosed));
        assert!(!fx.iter().any(|e| matches!(e, Effect::KillTerminal(_))));
    }

    #[test]
    fn the_unstarted_half_of_a_split_leaves_the_first_terminal_focused() {
        let (mut m, a, _) = two_windows();
        let t0 = first_terminal(&m, a);
        let id = spawned(&m.split(a, t0, SplitDir::Right, None));
        m.drop_unstarted(id, UnixSeconds(9));
        let tab = &m.workspace(a).unwrap().tabs[0];
        assert_eq!(tab.layout.terminals(), vec![t0]);
        assert_eq!(tab.focused, t0);
        assert_eq!(m.recently_closed().len(), 0);
    }

    #[test]
    fn dropping_an_unknown_terminal_does_nothing() {
        let (mut m, a, _) = two_windows();
        let id = spawned(&m.new_tab(a, None));
        m.drop_unstarted(id, UnixSeconds(9));
        let before = m.saved_layout();
        assert_eq!(m.drop_unstarted(id, UnixSeconds(10)), vec![]);
        assert_eq!(m.saved_layout(), before);
    }

    #[test]
    fn dropping_the_only_terminal_retires_the_workspace_without_a_record() {
        let (mut m, _, b) = two_windows();
        let t = first_terminal(&m, b);
        let fx = m.drop_unstarted(t, UnixSeconds(9));
        assert!(m.workspace(b).is_none());
        assert_eq!(
            count(
                &fx,
                &Effect::WorkspaceEnded {
                    workspace: b,
                    window: w(2)
                }
            ),
            1
        );
        assert_eq!(m.recently_closed().len(), 0);
        assert!(!fx.contains(&Effect::PersistRecentlyClosed));
        assert!(!fx.iter().any(|e| matches!(e, Effect::KillTerminal(_))));
    }

    #[test]
    fn retiring_with_a_scratch_records_only_the_scratch() {
        let (mut m, _, b) = two_windows();
        m.toggle_scratch(b, None);
        let scratch = m.workspace(b).unwrap().scratch.unwrap().terminal;
        let t = first_terminal(&m, b);
        let fx = m.drop_unstarted(t, UnixSeconds(9));
        assert!(m.workspace(b).is_none());
        assert_eq!(m.recently_closed().len(), 1);
        assert_eq!(count(&fx, &Effect::PersistRecentlyClosed), 1);
        assert_eq!(count(&fx, &Effect::KillTerminal(scratch)), 1);
        assert_eq!(count(&fx, &Effect::KillTerminal(t)), 0);
    }
}
