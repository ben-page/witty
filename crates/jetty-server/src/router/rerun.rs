//! Re-run at a reopened shell's first prompt: typed once the shell's line
//! editor reads raw input, or dropped with a notice when no prompt appears.

use std::time::{Duration, Instant};

use jetty_core::TerminalId;

use super::Router;
use crate::Intervals;

/// A command to type at a reopened shell's first prompt.
///
/// It is not typed at the prompt mark itself: bash and zsh send that mark
/// before readline or zle take the terminal, while the tty is still in
/// cooked mode, where the kernel's line buffer (4095 bytes) cuts a long
/// line and newlines end lines. Line editors turn on bracketed paste (DECSET
/// 2004) once they read raw input, so the text is typed when that mode
/// turns on, or `Intervals::editor_fallback` after the prompt if it never does.
pub(super) struct PendingInput {
    text: String,
    /// When the re-run is dropped if no prompt has appeared.
    deadline: Instant,
    /// When the first prompt appeared.
    prompt_at: Option<Instant>,
    /// `Intervals::editor_fallback`.
    editor_fallback: Duration,
    /// `Intervals::editor_poll`.
    editor_poll: Duration,
}

/// What a pending re-run should do now.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum RerunStep {
    /// Keep waiting.
    Wait,
    /// Type it now.
    Type,
    /// Drop it with a notice: no prompt in time.
    Drop,
}

impl PendingInput {
    fn new(text: String, deadline: Instant, intervals: &Intervals) -> Self {
        Self {
            text,
            deadline,
            prompt_at: None,
            editor_fallback: intervals.editor_fallback,
            editor_poll: intervals.editor_poll,
        }
    }

    /// The first prompt appeared at `now`. A prompt after the deadline is a
    /// miss, even when the deadline has not been acted on yet.
    pub(super) fn prompt(&mut self, now: Instant) -> RerunStep {
        if self.prompt_at.is_some() {
            return RerunStep::Wait;
        }
        if now >= self.deadline {
            return RerunStep::Drop;
        }
        self.prompt_at = Some(now);
        RerunStep::Wait
    }

    /// What to do at `now`, with the terminal's bracketed-paste mode.
    fn step(&self, now: Instant, bracketed: bool) -> RerunStep {
        match self.prompt_at {
            None if now >= self.deadline => RerunStep::Drop,
            Some(at) if bracketed || now >= at + self.editor_fallback => RerunStep::Type,
            _ => RerunStep::Wait,
        }
    }

    /// When this re-run next needs a look.
    fn wake(&self, now: Instant) -> Instant {
        match self.prompt_at {
            None => self.deadline,
            Some(at) => (now + self.editor_poll).min(at + self.editor_fallback),
        }
    }
}

/// `d` for people: whole seconds as `5 s`, anything else as `200 ms`.
fn human(d: Duration) -> String {
    if d.subsec_millis() == 0 && d.as_secs() > 0 {
        format!("{} s", d.as_secs())
    } else {
        format!("{} ms", d.as_millis())
    }
}

impl Router {
    /// `Effect::TypeAtFirstPrompt`: waits for terminal `id`'s first prompt.
    /// Nothing waits for a terminal that failed to start.
    pub(super) fn type_at_first_prompt(&mut self, id: TerminalId, text: String) {
        if !self.terms.contains_key(&id) {
            return;
        }
        let deadline = self.now.at + self.intervals.rerun_prompt;
        self.pending_input
            .insert(id, PendingInput::new(text, deadline, &self.intervals));
    }

    /// When the pending re-runs next need a look: a deadline, or, for one
    /// waiting on its line editor, the next mode poll.
    pub(super) fn next_rerun_wake(&self) -> Option<Instant> {
        let now = self.now.at;
        self.pending_input.values().map(|p| p.wake(now)).min()
    }

    /// Types each re-run whose shell showed its prompt and whose line editor
    /// is reading (bracketed paste on, or `Intervals::editor_fallback` passed), in
    /// the terminal's current paste mode; drops, with a notice, each whose
    /// shell showed no prompt in time.
    pub(super) fn service_reruns(&mut self) {
        let now = self.now.at;
        let mut expired = Vec::new();
        let mut done = Vec::new();
        for (t, p) in &self.pending_input {
            let Some(h) = self.terms.get(t) else {
                done.push(*t);
                continue;
            };
            // Read only while the re-run waits for the line editor.
            let bracketed = p.prompt_at.is_some() && h.shared().with(|s| s.modes().bracketed_paste);
            match p.step(now, bracketed) {
                RerunStep::Wait => {}
                RerunStep::Type => {
                    h.write(jetty_core::rerun_input(&p.text, bracketed));
                    done.push(*t);
                }
                RerunStep::Drop => expired.push(*t),
            }
        }
        for t in done {
            self.pending_input.remove(&t);
        }
        for t in expired {
            self.drop_rerun(t);
        }
    }

    /// Drops terminal `t`'s re-run, telling the window that holds it.
    pub(super) fn drop_rerun(&mut self, t: TerminalId) {
        let Some(p) = self.pending_input.remove(&t) else {
            return;
        };
        tracing::info!(terminal = t.get(), "re-run dropped: no prompt");
        let text = format!(
            "Did not re-run `{}`: the shell showed no prompt within {} \
             (is shell integration off?)",
            p.text,
            human(self.intervals.rerun_prompt),
        );
        self.notify_holder(t, text);
    }
}

#[cfg(test)]
mod harness_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rerun_waits_for_the_line_editor_after_the_prompt() {
        let t0 = Instant::now();
        let mut p = PendingInput::new(
            "ls".into(),
            t0 + Duration::from_secs(5),
            &Intervals::default(),
        );
        assert_eq!(p.step(t0, true), RerunStep::Wait, "no prompt yet");
        assert_eq!(p.wake(t0), t0 + Duration::from_secs(5));
        assert_eq!(p.prompt(t0), RerunStep::Wait);
        // Cooked mode at the prompt mark: not yet.
        assert_eq!(p.step(t0, false), RerunStep::Wait);
        assert_eq!(p.wake(t0), t0 + Intervals::default().editor_poll);
        // The line editor turned bracketed paste on.
        assert_eq!(
            p.step(t0 + Intervals::default().editor_poll, true),
            RerunStep::Type
        );
        // It never does: typed after the fallback.
        let just_before = t0
            + Intervals::default()
                .editor_fallback
                .saturating_sub(Duration::from_millis(1));
        assert_eq!(p.step(just_before, false), RerunStep::Wait);
        assert_eq!(
            p.step(t0 + Intervals::default().editor_fallback, false),
            RerunStep::Type
        );
        assert_eq!(
            p.wake(just_before),
            t0 + Intervals::default().editor_fallback
        );
    }

    #[test]
    fn a_prompt_after_the_deadline_drops_the_rerun() {
        let t0 = Instant::now();
        let deadline = t0 + Duration::from_secs(5);
        let mut p = PendingInput::new("ls".into(), deadline, &Intervals::default());
        assert_eq!(p.step(deadline, false), RerunStep::Drop);
        // Arriving before the deadline was acted on: still a miss.
        assert_eq!(p.prompt(deadline), RerunStep::Drop);
        assert_eq!(p.prompt_at, None);
    }

    #[test]
    fn timeouts_read_as_people_write_them() {
        assert_eq!(human(Duration::from_secs(5)), "5 s");
        assert_eq!(human(Duration::from_millis(200)), "200 ms");
        assert_eq!(human(Duration::from_millis(1500)), "1500 ms");
    }
}
