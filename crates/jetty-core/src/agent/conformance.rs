//! The contract every [`AgentAdapter`] must meet.
//!
//! This is a test helper: it panics (asserts) on a violation, which is its purpose. It exists
//! under `cfg(test)` and the `conformance` feature, for adapter crates' own tests.

use std::collections::VecDeque;
use std::fmt;

use super::{
    AgentAdapter, AgentInput, AgentIntegration, AgentMonitor, AgentOutput, DetectContext,
    Detection, ForegroundProcess, MAX_HOOK_PAYLOAD, MonitorContext,
};
use crate::ids::TerminalId;

/// A fixed pseudo-random byte stream (an LCG), so runs are reproducible and need no dependency.
fn garbage_bytes(len: usize) -> Vec<u8> {
    let mut x: u32 = 0x1234_5678;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect()
}

/// Most of the monitor's requests the suite answers: a monitor that asks again on every answer
/// is answered this many times, then left.
const MAX_ANSWERS: usize = 64;
/// The size of a large garbage file read, file growth or hook.
const MIB: usize = 1024 * 1024;
/// How much of an input's description an assertion message shows.
const WHAT_CHARS: usize = 60;

fn assert_no_activity(outs: &[AgentOutput], what: &str) {
    assert!(
        !outs.iter().any(|o| matches!(o, AgentOutput::Activity(_))),
        "adapter emitted Activity from garbage ({what})"
    );
}

fn assert_reads_ask_for_bytes(outs: &[AgentOutput], what: &str) {
    assert!(
        !outs
            .iter()
            .any(|o| matches!(o, AgentOutput::Read { max_bytes: 0, .. })),
        "a Read must ask for at least one byte, naming its cap ({what})"
    );
}

fn assert_finds_name_one_file(outs: &[AgentOutput], what: &str) {
    for o in outs {
        if let AgentOutput::Find { root, file_name } = o {
            let one_file = !file_name.is_empty()
                && file_name != "."
                && file_name != ".."
                && !file_name.contains(['/', '\0']);
            assert!(
                one_file && std::path::Path::new(root).is_absolute(),
                "a Find must name one file in an absolute folder: {root:?}, {file_name:?} ({what})"
            );
        }
    }
}

/// Every check a monitor's outputs must pass, for the outputs of `what`.
fn check_outputs(outs: &[AgentOutput], what: &str) {
    assert_no_activity(outs, what);
    assert_reads_ask_for_bytes(outs, what);
    assert_finds_name_one_file(outs, what);
}

/// The start of `input`'s debug form, at most [`WHAT_CHARS`] characters, formatted no further
/// (a large input's bytes are never all formatted).
fn describe(input: &AgentInput) -> String {
    struct Bounded(String, usize);
    impl fmt::Write for Bounded {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            for c in s.chars() {
                if self.1 == 0 {
                    return Err(fmt::Error);
                }
                self.0.push(c);
                self.1 -= 1;
            }
            Ok(())
        }
    }
    let mut b = Bounded(String::new(), WHAT_CHARS);
    // An error only means the description is full.
    let _ = fmt::write(&mut b, format_args!("{input:?}"));
    b.0
}

/// The answers to one of the monitor's requests, in garbage: a `Read` gets 1 MiB of garbage, a
/// `Watch` a garbage growth then a reset, a `Find` garbage paths. Anything else is no request.
fn answer(request: AgentOutput, big: &[u8]) -> Vec<AgentInput> {
    match request {
        AgentOutput::Read { path, .. } => vec![AgentInput::FileRead {
            path,
            bytes: big.to_vec(),
        }],
        AgentOutput::Watch { path } => vec![
            AgentInput::FileAppended {
                path: path.clone(),
                bytes: big.to_vec(),
            },
            AgentInput::FileReset { path },
        ],
        AgentOutput::Find { root, file_name } => {
            let inside = format!("{root}/no-such/{file_name}");
            vec![AgentInput::Found {
                root,
                file_name,
                paths: vec![
                    String::new(),
                    "relative".into(),
                    "/no/such/../../etc/passwd".into(),
                    inside,
                ],
            }]
        }
        _ => Vec::new(),
    }
}

/// Whether the suite answers `o` ([`answer`]).
fn is_request(o: &AgentOutput) -> bool {
    matches!(
        o,
        AgentOutput::Read { .. } | AgentOutput::Watch { .. } | AgentOutput::Find { .. }
    )
}

/// Hands `input` to `monitor` and checks the outputs; returns the requests among them.
fn feed(monitor: &mut dyn AgentMonitor, input: AgentInput) -> impl Iterator<Item = AgentOutput> {
    let what = describe(&input);
    let outs = monitor.handle(input);
    check_outputs(&outs, &what);
    outs.into_iter().filter(is_request)
}

/// The fixed garbage the suite hands a monitor, whatever it asked for. `samples` add their
/// foreground processes.
fn garbage_inputs(samples: &[DetectContext], big: &[u8]) -> Vec<AgentInput> {
    let all_bytes: Vec<u8> = (0..=255).collect();
    let mut inputs = vec![
        AgentInput::Hook { json: Vec::new() },
        AgentInput::Hook {
            json: garbage_bytes(512),
        },
        AgentInput::Hook {
            json: garbage_bytes(64 * 1024),
        },
        AgentInput::Hook {
            json: all_bytes.clone(),
        },
        AgentInput::Hook {
            json: b"{\"a\":".to_vec(),
        },
        AgentInput::Hook {
            json: b"null".to_vec(),
        },
        AgentInput::Tick,
        AgentInput::Foreground(None),
    ];
    let odd_processes = [
        ForegroundProcess::default(),
        ForegroundProcess {
            pid: u32::MAX,
            ..ForegroundProcess::default()
        },
        ForegroundProcess {
            pid: 2,
            name: "x".repeat(4 * 1024),
            ..ForegroundProcess::default()
        },
        ForegroundProcess {
            pid: 3,
            argv: vec![String::new(); 10_000],
            ..ForegroundProcess::default()
        },
    ];
    let from_samples = samples.iter().filter_map(|s| s.foreground.clone());
    inputs.extend(
        odd_processes
            .into_iter()
            .chain(from_samples)
            .map(|p| AgentInput::Foreground(Some(p))),
    );
    for path in ["", "/no/such", "relative", "\u{0}"] {
        let path = || path.to_owned();
        for bytes in [
            Vec::new(),
            garbage_bytes(2048),
            all_bytes.clone(),
            big.to_vec(),
        ] {
            inputs.push(AgentInput::FileRead {
                path: path(),
                bytes,
            });
        }
        inputs.push(AgentInput::FileMissing { path: path() });
        for bytes in [Vec::new(), garbage_bytes(777), big.to_vec()] {
            inputs.push(AgentInput::FileAppended {
                path: path(),
                bytes,
            });
        }
        inputs.push(AgentInput::FileReset { path: path() });
    }
    let many: Vec<String> = (0..1_000).map(|i| format!("/no/such/{i}/x")).collect();
    for paths in [
        vec![String::new()],
        vec!["relative".to_owned()],
        vec!["/no/such/../../etc/passwd".to_owned()],
        many,
    ] {
        inputs.push(AgentInput::Found {
            root: "/no/such".into(),
            file_name: "x".into(),
            paths,
        });
    }
    inputs.push(AgentInput::Tick);
    inputs
}

/// Asserts that `a` meets the adapter contract.
///
/// Checks that `id` answers the same on every call, an empty context detects `No`, `detect`
/// accepts every one of `samples`, and a monitor survives garbage: a fixed stream of inputs (odd
/// and sampled foreground processes, garbage and large file reads, growth, hooks and `Found`
/// answers), then garbage answers to the `Read`s, `Watch`es and `Find`s it asked for, from its
/// start on (at most 64 answers). Through all of it the monitor must never emit `Activity`;
/// every `Read` it asks for must name a `max_bytes` above zero, and every `Find` an absolute
/// `root` and a `file_name` of one component. An adapter with an
/// [`integration`](AgentAdapter::integration) is also held to the integration's contract.
///
/// # Panics
/// On any contract violation.
pub fn adapter_conformance(a: &dyn AgentAdapter, samples: &[DetectContext]) {
    let id = a.id();
    for _ in 0..2 {
        assert_eq!(a.id(), id, "id must answer the same on every call");
    }
    assert_eq!(
        a.detect(&DetectContext::default()),
        Detection::No,
        "empty context must not detect"
    );
    for s in samples {
        let _ = a.detect(s);
        if let Some(p) = &s.foreground {
            let _ = a.identity_file(p);
        }
    }
    let _ = a.process_env();

    for root in a.file_roots() {
        assert!(
            std::path::Path::new(&root).is_absolute(),
            "file_roots must be absolute folders: {root:?}"
        );
    }

    let cx = MonitorContext {
        terminal: TerminalId::from(1),
        cwd: None,
        detection: Detection::ByProfile,
        foreground: None,
    };
    let (mut monitor, initial) = a.monitor(cx);
    check_outputs(&initial, "monitor start");
    let mut requests: VecDeque<AgentOutput> = initial.into_iter().filter(is_request).collect();
    let big = garbage_bytes(MIB);
    for input in garbage_inputs(samples, &big) {
        requests.extend(feed(monitor.as_mut(), input));
    }
    for _ in 0..MAX_ANSWERS {
        let Some(request) = requests.pop_front() else {
            break;
        };
        for input in answer(request, &big) {
            requests.extend(feed(monitor.as_mut(), input));
        }
    }

    if let Some(i) = a.integration() {
        integration_conformance(i);
    }
}

/// Asserts that an adapter's integration meets its contract: `global_integration` answers the
/// same on every call, `apply_integration` refuses unparsable bytes, and (while a global
/// integration is offered) accepts an absent file and its own output, and what it returns has the
/// integration (`integration_present`), and `reduce_hook` answers empty, garbage, non-object and
/// largest payloads with nothing or one JSON object on one line.
fn integration_conformance(i: &dyn AgentIntegration) {
    let first = i.global_integration();
    for _ in 0..3 {
        assert_eq!(
            i.global_integration(),
            first,
            "global_integration must answer the same on every call"
        );
    }
    assert!(
        i.apply_integration(Some(b"not json")).is_err(),
        "apply_integration must refuse unparsable input"
    );
    if let Some(g) = &first {
        assert!(
            !g.summary.trim().is_empty(),
            "global_integration must supply a summary: the sentence saying what is added and why"
        );
    }
    let mut current: Option<Vec<u8>> = None;
    // An adapter with no global integration to offer may refuse to apply it.
    if first.is_some() {
        for _ in 0..2 {
            // Absent, then the integration's own output applied again.
            let applied = i.apply_integration(current.as_deref()).unwrap_or_else(|e| {
                panic!("apply_integration must accept an absent file and its own output: {e}")
            });
            assert!(
                i.integration_present(Some(&applied)),
                "the output of apply_integration must satisfy integration_present"
            );
            current = Some(applied);
        }
    }
    let _ = i.integration_present(None);
    let _ = i.integration_present(Some(b"not json"));

    let mut largest = br#"{"hook_event_name":"Stop","x":""#.to_vec();
    largest.resize(MAX_HOOK_PAYLOAD - 2, b'a');
    largest.extend_from_slice(b"\"}");
    let garbage = garbage_bytes(512);
    let payloads: [&[u8]; 9] = [
        b"",
        &garbage,
        b"not json",
        b"{\"a\":",
        b"[]",
        b"null",
        b"\"s\"",
        b"1",
        &largest,
    ];
    for p in payloads {
        if let Some(event) = i.reduce_hook(p) {
            let what: String = String::from_utf8_lossy(p).chars().take(40).collect();
            assert!(
                is_one_json_object(&event),
                "reduce_hook must return nothing or one JSON object on one line (for {what:?})"
            );
        }
    }
}

mod json;
use json::is_one_json_object;

#[cfg(test)]
mod tests;
