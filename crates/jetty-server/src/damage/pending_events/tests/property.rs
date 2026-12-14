use super::*;

/// The events the coalescing property draws its sequences from: the same
/// alphabet as jetty-term's `batch/tests/property.rs`.
fn alphabet() -> [TermEvent; 7] {
    use ReportState::{Clear, Done, Working};
    let report = |id: &str, state| {
        TermEvent::ProgramStatus(StatusReport {
            state,
            id: Some(id.to_owned()),
            app: None,
            title: Some(format!("{state:?}({id})")),
            msg: Some(format!("{state:?}({id})")),
        })
    };
    [
        TermEvent::Bell,
        note(0),
        report("a", Working),
        report("a", Done),
        report("a", Clear),
        report("b", Working),
        // What `Event::Reset` produces: a report with no id.
        TermEvent::ProgramStatus(StatusReport {
            state: Clear,
            id: None,
            app: None,
            title: None,
            msg: None,
        }),
    ]
}

/// What the router gives the status engine for `event` (`router/commands.rs`).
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
        engine.apply(input.clone(), Duration::ZERO);
    }
    engine
}

/// The engines the coalescing property starts from, by name; a program has
/// the foreground in each.
fn pre_states() -> [(&'static str, jetty_core::StatusEngine); 3] {
    use ReportState::{Done, Working};
    use jetty_core::StatusInput::{ForegroundShell, Report};
    let a = |state| {
        Report(StatusReport {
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
        engine.apply(input, Duration::ZERO);
    }
    (
        engine.status(),
        engine.message().map(str::to_owned),
        engine.title().map(str::to_owned),
    )
}

/// What jetty-term's `EventBatch` keeps of `sequence` pushed whole, by the two
/// rules both apply under the caps (its `push` is crate-private, so this is a
/// local copy): a report supersedes an older report in its own part (no bell or
/// notification between); a bell replaces the last bell unless a report
/// follows that bell. The newer event sits at its own place.
fn reference_kept(sequence: &[TermEvent]) -> Vec<TermEvent> {
    let mut kept: Vec<TermEvent> = Vec::new();
    for e in sequence {
        match e {
            TermEvent::ProgramStatus(n) => {
                let part = kept
                    .iter()
                    .rposition(separates_reports)
                    .map_or(0, |i| i + 1);
                let mut at = 0;
                kept.retain(|k| {
                    let i = at;
                    at += 1;
                    !(i >= part && matches!(k, TermEvent::ProgramStatus(r) if n.supersedes(r)))
                });
            }
            TermEvent::Bell => {
                if let Some(b) = kept
                    .iter()
                    .rposition(|k| matches!(k, TermEvent::Bell))
                    .filter(|&b| !kept[b..].iter().any(separates_bells))
                {
                    kept.remove(b);
                }
            }
            _ => {}
        }
        kept.push(e.clone());
    }
    kept
}

/// The slot's coalescing, within a batch and across a slot and the next
/// batch, never changes what the status engine ends with (#340), and keeps
/// exactly what a batch of the whole sequence keeps.
#[test]
fn merging_in_any_split_never_changes_what_the_status_engine_ends_with() {
    const LONGEST: u32 = 5;
    let alphabet = alphabet();
    let pre_states = pre_states();
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    let (mut runs, mut sequence, mut out) = (0, Vec::new(), Vec::new());
    for len in 0..=LONGEST {
        for n in 0..alphabet.len().pow(len) {
            sequence.clear();
            let mut digits = n;
            for _ in 0..len {
                sequence.push(alphabet[digits % alphabet.len()].clone());
                digits /= alphabet.len();
            }
            let kept = reference_kept(&sequence);
            for split in 0..=sequence.len() {
                p.merge(t, sequence[..split].to_vec());
                p.merge(t, sequence[split..].to_vec());
                p.take(t, &mut out);
                assert_eq!(
                    out, kept,
                    "{sequence:?} merged split at {split} keeps what the whole batch keeps"
                );
                for (name, pre) in &pre_states {
                    assert_eq!(
                        end_state(pre, &out),
                        end_state(pre, &sequence),
                        "from {name}, {sequence:?} merged split at {split} as {out:?}"
                    );
                    runs += 1;
                }
            }
        }
    }
    // Every sequence of up to five events, at each of its len + 1 splits,
    // from each pre-state: 3 * sum over len of 7^len * (len + 1).
    let want: usize = (0..=LONGEST)
        .map(|l| 7_usize.pow(l) * (l as usize + 1))
        .sum();
    assert_eq!(runs, 3 * want);
}
