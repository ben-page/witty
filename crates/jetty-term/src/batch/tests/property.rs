use super::*;

/// The events the coalescing property draws its sequences from.
fn alphabet() -> [TermEvent; 7] {
    use jetty_core::ReportState::{Clear, Done, Working};
    let report = |id: &str, state| {
        TermEvent::ProgramStatus(jetty_core::StatusReport {
            state,
            id: Some(id.to_owned()),
            app: None,
            title: Some(format!("{state:?}({id})")),
            msg: Some(format!("{state:?}({id})")),
        })
    };
    [
        TermEvent::Bell,
        note(),
        report("a", Working),
        report("a", Done),
        report("a", Clear),
        report("b", Working),
        // What `Event::Reset` produces: a report with no id.
        TermEvent::ProgramStatus(jetty_core::StatusReport {
            state: Clear,
            id: None,
            app: None,
            title: None,
            msg: None,
        }),
    ]
}

/// What the router gives the status engine for `event` (`router/commands.rs` in jetty-server).
fn status_input(event: &TermEvent) -> Option<jetty_core::StatusInput> {
    use jetty_core::StatusInput;
    match event {
        TermEvent::Bell => Some(StatusInput::Bell),
        TermEvent::Notification(n) => Some(StatusInput::Notification(n.status_text())),
        TermEvent::ProgramStatus(r) => Some(StatusInput::Report(r.clone())),
        _ => None,
    }
}

/// An engine with `inputs` applied.
fn engine(inputs: &[jetty_core::StatusInput]) -> jetty_core::StatusEngine {
    let mut engine = jetty_core::StatusEngine::new(jetty_core::StatusThresholds::default());
    for input in inputs {
        engine.apply(input.clone(), std::time::Duration::ZERO);
    }
    engine
}

/// The engines the coalescing property starts from, by name; a program has the foreground in
/// each.
fn pre_states() -> [(&'static str, jetty_core::StatusEngine); 3] {
    use jetty_core::ReportState::{Done, Working};
    use jetty_core::StatusInput::{ForegroundShell, Report};
    let a = |state| {
        Report(jetty_core::StatusReport {
            state,
            id: Some("a".to_owned()),
            app: None,
            title: None,
            msg: None,
        })
    };
    [
        ("no records", engine(&[ForegroundShell(false)])),
        (
            "a live Working(a)",
            engine(&[ForegroundShell(false), a(Working)]),
        ),
        (
            "a result record",
            engine(&[a(Done), ForegroundShell(true), ForegroundShell(false)]),
        ),
    ]
}

/// What the engine `pre` ends with after the router gives it `events`.
fn end_state<'a>(
    pre: &jetty_core::StatusEngine,
    events: impl IntoIterator<Item = &'a TermEvent>,
) -> (jetty_core::Status, Option<String>, Option<String>) {
    let mut engine = pre.clone();
    for input in events.into_iter().filter_map(status_input) {
        engine.apply(input, std::time::Duration::ZERO);
    }
    (
        engine.status(),
        engine.message().map(str::to_owned),
        engine.title().map(str::to_owned),
    )
}

#[test]
fn coalescing_never_changes_what_the_status_engine_ends_with() {
    const LONGEST: u32 = 6;
    let alphabet = alphabet();
    let pre_states = pre_states();
    let mut runs = 0;
    let mut sequence = Vec::new();
    let mut b = EventBatch::new();
    for len in 0..=LONGEST {
        for n in 0..alphabet.len().pow(len) {
            sequence.clear();
            let mut digits = n;
            for _ in 0..len {
                sequence.push(&alphabet[digits % alphabet.len()]);
                digits /= alphabet.len();
            }
            b.clear();
            for &e in &sequence {
                b.push(e.clone());
            }
            for (name, pre) in &pre_states {
                assert_eq!(
                    end_state(pre, b.events()),
                    end_state(pre, sequence.iter().copied()),
                    "from {name}, {sequence:?} batched as {:?}",
                    b.events()
                );
                runs += 1;
            }
        }
    }
    // Every sequence of up to six events (7^0 + ... + 7^6), from each pre-state.
    assert_eq!(runs, 3 * (7_usize.pow(LONGEST + 1) - 1) / 6);
}
