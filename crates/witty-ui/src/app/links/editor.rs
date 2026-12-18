//! Checked/rechecked text-file opens. A terminal editor goes into a new tab under
//! the terminal's directory or the same reviewed worktree that requested the file.

use super::{ClientApp, Job, OPEN_TIMEOUT, Open, Origin, editor_setting, open_failure_notice};
use crate::profiles::wire_args;
use std::time::Instant;
use witty_platform::{EditorEnv, OpenPlan, plan_open};
use witty_preview::FileKind;
use witty_protocol::{
    ClientMsg, LaunchCwd, LaunchPlace, LaunchSpec, TabId, TerminalId, WireName, WireVec,
    WorkspaceId,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Source {
    Terminal(TerminalId),
    Git {
        workspace: WorkspaceId,
        tab: TabId,
        generation: u64,
    },
}

impl Source {
    fn cwd(&self, app: &ClientApp, file: &str) -> Option<LaunchCwd> {
        match *self {
            Self::Terminal(term) => app.mirror.term(term).map(|_| LaunchCwd::FromTerminal(term)),
            Self::Git {
                workspace,
                tab,
                generation,
            } => app
                .git
                .editor_root(workspace, tab, generation, file)
                .map(LaunchCwd::Path),
        }
    }
}

pub(super) fn target(plan: OpenPlan, path: &str, source: Source, deadline: Instant) -> Open {
    let file = path.to_owned();
    match plan {
        OpenPlan::InTab { argv, .. } => Open::InTab {
            deadline,
            argv,
            file,
            source,
        },
        OpenPlan::Detached { argv, .. } => Open::Editor {
            deadline,
            argv,
            file,
        },
        OpenPlan::Desktop => Open::Path {
            deadline,
            path: file,
            kind: FileKind::Text,
        },
    }
}

impl ClientApp {
    pub(in crate::app) fn open_git_file(&mut self, source: Source, path: &str, line: Option<u32>) {
        if source.cwd(self, path).is_none() {
            self.show_notice("The file is no longer in the selected worktree.".to_owned());
            return;
        }
        let env = EditorEnv {
            visual: self.editor_env.visual.as_deref(),
            editor: self.editor_env.editor.as_deref(),
            desktop_text_app: None,
        };
        let plan = plan_open(
            editor_setting(&self.settings.get().links),
            &env,
            path,
            line,
            None,
        );
        self.link_worker.send(Job::Open {
            open: target(plan, path, source, Instant::now() + OPEN_TIMEOUT),
            origin: Origin::Link,
        });
    }

    /// Recheck the source after the worker's file check. An argument over
    /// its cap is refused. A recently closed editor is never a profile.
    pub(super) fn launch_editor(
        &mut self,
        source: &Source,
        file: &str,
        argv: &[String],
        deadline: Instant,
    ) {
        let Some(cwd) = source.cwd(self, file) else {
            return;
        };
        match wire_args(argv) {
            Ok(_) if Instant::now() >= deadline => self.show_notice(open_failure_notice(
                file,
                true,
                "the file check expired",
                self.profiles.home.as_deref(),
            )),
            Ok(command) => self.send(ClientMsg::Launch {
                spec: LaunchSpec {
                    profile: WireName::default(),
                    command,
                    cwd,
                    env: WireVec::default(),
                    shell_integration: false,
                    agent: None,
                },
                place: LaunchPlace::NewTab,
            }),
            Err(e) => self.show_notice(format!("Not launched: {e}")),
        }
    }
}
