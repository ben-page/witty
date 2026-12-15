use jetty_agents::{MAX_COMMAND_TEXT_CHARS, MAX_OUTPUT_BYTES, MAX_TITLE_CHARS};
use jetty_core::AgentEvent;
use jetty_core::{ActivityEvent, ActivityKey, AgentOutput, CommandOutcome};

use crate::scripted::*;
use crate::support::*;

/// A title, command text and command output over the host's caps reach the sink cut, on a
/// character boundary: multi-byte characters sit across each cap.
#[test]
fn agent_text_is_cut_before_the_sink() {
    let key = || ActivityKey::new("k").unwrap();
    let title = "\u{e9}".repeat(MAX_TITLE_CHARS + 5);
    let command = "\u{e9}".repeat(MAX_COMMAND_TEXT_CHARS + 5);
    // `\u{e9}` is two bytes: the cap falls in the middle of the last character kept.
    let output = format!("{}\u{e9}tail", "a".repeat(MAX_OUTPUT_BYTES - 1));
    let scripted = Scripted::new("s1").asking(vec![
        AgentOutput::Title(title),
        AgentOutput::Activity(ActivityEvent::CommandStarted {
            key: key(),
            command,
            at_unix_ms: None,
        }),
        AgentOutput::Activity(ActivityEvent::CommandFinished {
            key: key(),
            outcome: CommandOutcome::Passed,
            output,
            at_unix_ms: None,
        }),
    ]);
    let h = scripted_host(vec![scripted]);
    h.claude_in(1);
    let seen = h.collect_until("the activity", is_activity);
    let title = seen
        .iter()
        .find_map(|e| match e {
            AgentEvent::Title { title, .. } => Some(title.clone()),
            _ => None,
        })
        .expect("a title");
    assert_eq!(title, "\u{e9}".repeat(MAX_TITLE_CHARS));
    let Some(AgentEvent::Activity { events, .. }) = seen.last() else {
        panic!("{seen:?}");
    };
    let [
        ActivityEvent::CommandStarted { command, .. },
        ActivityEvent::CommandFinished { output, .. },
    ] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert_eq!(*command, "\u{e9}".repeat(MAX_COMMAND_TEXT_CHARS));
    assert_eq!(*output, "a".repeat(MAX_OUTPUT_BYTES - 1));
}

/// A cut text gives back the memory past its cap: a 16 MiB output cut to 4 MiB does not hold
/// 16 MiB through the router's channel.
#[test]
fn a_cut_agent_text_frees_its_excess() {
    const MARGIN: usize = 64;
    let key = || ActivityKey::new("k").unwrap();
    let scripted = Scripted::new("s1").asking(vec![
        AgentOutput::Title("t".repeat(MAX_TITLE_CHARS * 4)),
        AgentOutput::Activity(ActivityEvent::CommandStarted {
            key: key(),
            command: "c".repeat(MAX_COMMAND_TEXT_CHARS * 4),
            at_unix_ms: None,
        }),
        AgentOutput::Activity(ActivityEvent::CommandFinished {
            key: key(),
            outcome: CommandOutcome::Passed,
            output: "o".repeat(MAX_OUTPUT_BYTES * 4),
            at_unix_ms: None,
        }),
    ]);
    let h = scripted_host(vec![scripted]);
    h.claude_in(1);
    let mut seen = h.collect_until("the activity", is_activity);
    let Some(AgentEvent::Activity { events, .. }) = seen.pop() else {
        panic!("{seen:?}");
    };
    let title = seen
        .into_iter()
        .find_map(|e| match e {
            AgentEvent::Title { title, .. } => Some(title),
            _ => None,
        })
        .expect("a title");
    assert_eq!(title.len(), MAX_TITLE_CHARS);
    assert!(
        title.capacity() <= MAX_TITLE_CHARS + MARGIN,
        "title holds {}",
        title.capacity()
    );
    let [
        ActivityEvent::CommandStarted { command, .. },
        ActivityEvent::CommandFinished { output, .. },
    ] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert_eq!(command.len(), MAX_COMMAND_TEXT_CHARS);
    assert!(
        command.capacity() <= MAX_COMMAND_TEXT_CHARS + MARGIN,
        "command holds {}",
        command.capacity()
    );
    assert_eq!(output.len(), MAX_OUTPUT_BYTES);
    assert!(
        output.capacity() <= MAX_OUTPUT_BYTES + MARGIN,
        "output holds {}",
        output.capacity()
    );
}
