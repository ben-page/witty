//! The glue of [`crate::shortcuts`]: what a shortcut or built-in command does in this window, and doing it
//! (running the command, or showing the refusal's notice).

use witty_config::Action;

use super::ClientApp;
use crate::command::{Command, CommandId};

impl ClientApp {
    /// Carries out a shortcut (see [`Self::shortcut_outcome`]).
    pub(super) fn run_action(&mut self, action: Action) {
        self.carry_out_shortcut(self.shortcut_outcome(action));
    }

    /// Carries out a built-in command picked now (a palette row), as its
    /// chord would (see [`Self::builtin_outcome`]).
    pub(super) fn run_builtin(&mut self, id: CommandId) {
        self.carry_out_shortcut(self.builtin_outcome(id));
    }

    /// Runs the command, shows the notice, or does nothing.
    fn carry_out_shortcut(&mut self, outcome: Shortcut) {
        match outcome {
            Shortcut::Run(c) => self.run(c),
            Shortcut::Notice(text) => self.show_notice(text),
            Shortcut::Nothing => {}
        }
    }

    /// What a shortcut does: what its command does (see
    /// [`Self::builtin_outcome`]).
    pub(super) fn shortcut_outcome(&self, action: Action) -> Shortcut {
        CommandId::for_action(action).map_or(Shortcut::Nothing, |id| self.builtin_outcome(id))
    }

    /// What a built-in command does now: the command its spec resolves to
    /// in this window, else the spec's refusal notice, if any.
    pub(super) fn builtin_outcome(&self, id: CommandId) -> Shortcut {
        let facts = self.window_facts();
        let spec = id.spec();
        if let Some(c) = (spec.resolve)(&facts) {
            return Shortcut::Run(c);
        }
        (spec.refusal)(&facts).map_or(Shortcut::Nothing, Shortcut::Notice)
    }
}

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shortcut {
    /// Run this command.
    Run(Command),
    /// Refused: show this notice.
    Notice(&'static str),
    /// Nothing.
    Nothing,
}
