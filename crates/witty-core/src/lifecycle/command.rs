//! Command tracking on the model: arming shell integration and applying
//! shell marks, and (in the tests) the last command a closed session keeps
//! for Reopen to run again.

use super::Model;
use crate::command::{CommandEvent, CommandState, ShellMark};
use crate::ids::TerminalId;
use crate::model::{AgentInfo, MAX_DISPLAY_NAME, RecentAgent};

impl Model {
    /// Arms a terminal's command tracking with the integration nonce;
    /// unknown terminals are ignored.
    pub fn arm_shell_integration(&mut self, t: TerminalId, nonce: String) {
        checked!(self, {
            if let Some(info) = self.terminals.get_mut(&t) {
                info.command.arm(nonce);
            }
        });
    }

    /// Witty loads its integration script into terminal `t`'s shell, which thus reports its own folder.
    pub fn shell_loads_integration(&mut self, t: TerminalId) {
        checked!(self, {
            if let Some(info) = self.terminals.get_mut(&t) {
                info.integrated = true;
            }
        });
    }

    /// Applies a shell mark to a terminal's command state, pushing resulting
    /// events onto `out`; unknown terminals are ignored.
    pub fn shell_mark(&mut self, t: TerminalId, mark: ShellMark, out: &mut Vec<CommandEvent>) {
        checked!(self, {
            if let Some(info) = self.terminals.get_mut(&t) {
                if info.integrated && info.cwd.is_reported() && info.command.is_authentic(&mark) {
                    // The report before this mark was the shell's, whatever ran in front of it when it was handled.
                    info.cwd_behind = None;
                }
                let before = out.len();
                info.command.apply(mark, out);
                if let Some(CommandEvent::Started(run)) = out.get(before)
                    && run.trusted
                    && !run.text.as_deref().is_some_and(shell_exit)
                {
                    info.recent_agent = RecentAgent::Superseded;
                }
            }
        });
    }
}

fn shell_exit(line: &str) -> bool {
    matches!(line.split_whitespace().next(), Some("exit" | "logout"))
}

/// A plain program name only. Skip assignments, shell expressions and arguments.
fn program_name(line: &str) -> Option<&str> {
    let word = line.split_whitespace().next()?;
    if shell_exit(line)
        || !word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./+-".contains(&b))
    {
        return None;
    }
    let name = word.rsplit('/').next()?;
    (!matches!(name, "" | "." | "..") && name.len() <= MAX_DISPLAY_NAME).then_some(name)
}

/// A finished command can label the session but is never a re-run candidate.
pub(super) fn closed_title(
    title: String,
    command: &CommandState,
    agent: Option<&AgentInfo>,
) -> String {
    let (name, detail) = if let Some(a) = agent {
        (
            a.name.as_str(),
            a.title
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&title),
        )
    } else {
        if command
            .running()
            .is_some_and(|run| !run.text.as_deref().is_some_and(shell_exit))
        {
            return title;
        }
        let Some(program) = command
            .last()
            .filter(|c| c.trusted)
            .and_then(|c| c.text.as_deref())
            .and_then(program_name)
        else {
            return title;
        };
        (program, title.as_str())
    };
    if detail.trim().is_empty() || detail == super::DEFAULT_TITLE || detail == name {
        return name.to_owned();
    }
    let mut label = format!("{name} · {detail}");
    crate::truncate_chars(&mut label, MAX_DISPLAY_NAME);
    label
}

#[cfg(test)]
mod tests {
    use crate::command::{MarkKind, ShellMark};
    use crate::ids::{TerminalId, WorkspaceId};
    use crate::lifecycle::test_support::{run_command, spawned, w};
    use crate::lifecycle::{Effect, Model};
    use crate::model::Launch;
    use crate::time::UnixSeconds;

    fn mark(kind: MarkKind) -> ShellMark {
        ShellMark {
            kind,
            nonce: Some("n".into()),
        }
    }

    fn two_tabs() -> (Model, WorkspaceId, TerminalId) {
        let mut m = Model::new(vec![]);
        let (ws, _) = m.attach_window(w(1)).unwrap();
        m.new_tab(ws, Some("/proj".into()));
        let t = m.workspace(ws).unwrap().tabs[1].terminals()[0];
        (m, ws, t)
    }

    #[test]
    fn only_a_shell_exit_keeps_the_previous_agent_across_a_new_command() {
        for (line, expected, late) in [
            ("exit 0", "Claude Code", false),
            ("logout", "Claude Code", false),
            ("vim notes", "vim", false),
            ("vim notes", "vim", true),
        ] {
            let (mut m, _, t) = two_tabs();
            run_command(&mut m, t, "claude");
            m.set_detected_agent(
                t,
                Some(crate::AgentInfo {
                    icon: None,
                    adapter: crate::AdapterId::new("claude-code").unwrap(),
                    name: "Claude Code".into(),
                    title: None,
                    session: Some(crate::AgentSessionId::new("s-42").unwrap()),
                }),
            );
            m.shell_mark(t, mark(MarkKind::PromptStart), &mut vec![]);
            if !late {
                m.set_detected_agent(t, None);
            }
            run_command(&mut m, t, line);
            if late {
                m.set_detected_agent(t, None);
            }
            if line == "vim notes" {
                m.shell_mark(t, mark(MarkKind::PromptStart), &mut vec![]);
            }
            m.terminal_exited(t, UnixSeconds(5));
            let rec = &m.recently_closed()[0];
            assert_eq!(rec.title, expected);
            assert_eq!(rec.agent.is_some(), expected == "Claude Code");
            assert_eq!(rec.last_command, None);
        }
    }

    #[test]
    fn a_finished_program_labels_both_close_and_shell_exit_without_replaying_arguments() {
        for exit in [false, true] {
            let (mut m, _, t) = two_tabs();
            run_command(&mut m, t, "/usr/bin/claude --prompt private");
            m.shell_mark(t, mark(MarkKind::PromptStart), &mut vec![]);
            m.set_title(t, "shell".into());
            if exit {
                run_command(&mut m, t, "exit 0");
                m.terminal_exited(t, UnixSeconds(5));
            } else {
                m.close_terminal(t, UnixSeconds(5));
            }
            let rec = &m.recently_closed()[0];
            assert_eq!(rec.title, "claude · shell");
            assert_eq!(rec.last_command, None);
        }
    }

    #[test]
    fn only_the_latest_trusted_simple_program_name_can_label_a_session() {
        for (line, trusted, expected) in [
            ("vim notes", true, "vim"),
            ("echo secret", false, "terminal"),
            ("TOKEN=private cmd", true, "terminal"),
            ("exit", true, "terminal"),
            ("logout", true, "terminal"),
            ("$(private)", true, "terminal"),
        ] {
            let (mut m, _, t) = two_tabs();
            if trusted {
                run_command(&mut m, t, "claude");
                run_command(&mut m, t, line);
            } else {
                for kind in [MarkKind::CommandLine(line.into()), MarkKind::CommandStart] {
                    m.shell_mark(t, mark(kind), &mut vec![]);
                }
            }
            m.shell_mark(t, mark(MarkKind::PromptStart), &mut vec![]);
            m.close_terminal(t, UnixSeconds(5));
            assert_eq!(m.recently_closed()[0].title, expected, "{line}");
        }
    }

    #[test]
    fn closing_a_running_trusted_command_records_it() {
        let (mut m, _, t) = two_tabs();
        run_command(&mut m, t, "tail -f log");
        m.close_terminal(t, UnixSeconds(5));
        assert_eq!(
            m.recently_closed()[0].last_command.as_deref(),
            Some("tail -f log")
        );
    }

    #[test]
    fn closing_an_idle_shell_records_no_command() {
        let (mut m, _, t) = two_tabs();
        m.arm_shell_integration(t, "n".into());
        let mut out = Vec::new();
        for kind in [
            MarkKind::PromptStart,
            MarkKind::CommandLine("ls".into()),
            MarkKind::CommandStart,
            MarkKind::CommandEnd { exit: Some(0) },
            MarkKind::PromptStart,
        ] {
            m.shell_mark(t, mark(kind), &mut out);
        }
        m.close_terminal(t, UnixSeconds(5));
        assert_eq!(m.recently_closed()[0].last_command, None);
    }

    #[test]
    fn a_shell_that_exits_on_its_own_records_no_command() {
        // The user typed `exit`: the shell reported it as the running
        // command, then ended without Witty killing it.
        let (mut m, _, t) = two_tabs();
        run_command(&mut m, t, "exit");
        m.terminal_exited(t, UnixSeconds(5));
        let rec = &m.recently_closed()[0];
        assert_eq!(rec.last_command, None);
        assert_eq!(rec.cwd.as_deref(), Some("/proj"), "the session is kept");
    }

    #[test]
    fn quit_all_records_running_commands() {
        let (mut m, _, t) = two_tabs();
        run_command(&mut m, t, "npm run dev");
        m.quit_all(UnixSeconds(9));
        let with: Vec<_> = m
            .recently_closed()
            .iter()
            .filter(|r| r.last_command.as_deref() == Some("npm run dev"))
            .collect();
        assert_eq!(with.len(), 1);
        assert_eq!(m.recently_closed().len(), 2);
    }

    #[test]
    fn reopen_with_rerun_types_the_command_at_first_prompt() {
        let (mut m, ws, t) = two_tabs();
        run_command(&mut m, t, "tail -f log");
        m.close_terminal(t, UnixSeconds(5));
        let sid = m.recently_closed()[0].id;
        let fx = m.reopen_closed(ws, sid, true, None);
        let new = spawned(&fx)[0];
        assert!(fx.contains(&Effect::TypeAtFirstPrompt {
            id: new,
            text: "tail -f log".into()
        }));
    }

    #[test]
    fn reopen_without_rerun_or_without_a_command_types_nothing() {
        let (mut m, ws, t) = two_tabs();
        run_command(&mut m, t, "tail -f log");
        m.close_terminal(t, UnixSeconds(5));
        let sid = m.recently_closed()[0].id;
        let fx = m.reopen_closed(ws, sid, false, None);
        assert!(
            !fx.iter()
                .any(|e| matches!(e, Effect::TypeAtFirstPrompt { .. }))
        );

        m.new_tab(ws, None);
        let plain = m.workspace(ws).unwrap().tabs.last().unwrap().terminals()[0];
        m.close_terminal(plain, UnixSeconds(6));
        let sid = m.recently_closed()[0].id;
        let fx = m.reopen_closed(ws, sid, true, None);
        assert_eq!(spawned(&fx).len(), 1);
        assert!(
            !fx.iter()
                .any(|e| matches!(e, Effect::TypeAtFirstPrompt { .. }))
        );
    }

    fn profile_launch(command: &[&str]) -> Launch {
        Launch {
            command: command.iter().map(|s| (*s).to_owned()).collect(),
            profile: Some("Claude Code here".into()),
            ..Launch::default()
        }
    }

    #[test]
    fn close_records_the_profile() {
        let mut m = Model::new(vec![]);
        let (ws, _) = m.attach_window(w(1)).unwrap();
        let fx = m.new_tab_with(ws, None, profile_launch(&["claude"]));
        m.close_terminal(spawned(&fx)[0], UnixSeconds(5));
        assert_eq!(
            m.recently_closed()[0].profile.as_deref(),
            Some("Claude Code here")
        );
    }

    #[test]
    fn reopen_with_launch_starts_it_in_the_records_folder() {
        let (mut m, ws, t) = two_tabs();
        m.close_terminal(t, UnixSeconds(5));
        let sid = m.recently_closed()[0].id;
        let launch = profile_launch(&["claude"]);
        let fx = m.reopen_closed(ws, sid, false, Some(launch.clone()));
        assert!(matches!(
            &fx[0],
            Effect::SpawnTerminal { cwd, launch: l, .. }
                if cwd.as_deref() == Some("/proj") && *l == launch
        ));
        let new = spawned(&fx)[0];
        assert_eq!(
            m.terminal(new).unwrap().profile.as_deref(),
            Some("Claude Code here")
        );
    }

    #[test]
    fn reopen_with_a_command_launch_does_not_rerun() {
        let (mut m, ws, t) = two_tabs();
        run_command(&mut m, t, "tail -f log");
        m.close_terminal(t, UnixSeconds(5));
        let sid = m.recently_closed()[0].id;
        let fx = m.reopen_closed(ws, sid, true, Some(profile_launch(&["claude"])));
        assert_eq!(spawned(&fx).len(), 1);
        assert!(
            !fx.iter()
                .any(|e| matches!(e, Effect::TypeAtFirstPrompt { .. }))
        );

        // A shell launch (empty command) still types it.
        let (mut m, ws, t) = two_tabs();
        run_command(&mut m, t, "tail -f log");
        m.close_terminal(t, UnixSeconds(5));
        let sid = m.recently_closed()[0].id;
        let fx = m.reopen_closed(ws, sid, true, Some(profile_launch(&[])));
        assert!(
            fx.iter()
                .any(|e| matches!(e, Effect::TypeAtFirstPrompt { .. }))
        );
    }

    #[test]
    fn shell_mark_for_an_unknown_terminal_is_ignored() {
        let mut m = Model::new(vec![]);
        let mut out = Vec::new();
        m.arm_shell_integration(TerminalId::from(99), "n".into());
        m.shell_mark(TerminalId::from(99), mark(MarkKind::PromptStart), &mut out);
        assert_eq!(out, Vec::new());
    }
}
