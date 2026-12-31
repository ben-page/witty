//! The contract every [`AgentAdapter`] must meet.
//!
//! This is a test helper: it panics (asserts) on a violation, which is its purpose. It exists
//! under `cfg(test)` and the `conformance` feature, for adapter crates' own tests.

use std::fmt;

use super::{
    AgentAdapter, AgentInput, AgentIntegration, AgentMessaging, AgentMonitor, AgentOutput,
    AgentSessionId, CallerId, DetectContext, Detection, ForegroundProcess, MAX_FIND_DEPTH,
    MAX_HOOK_PAYLOAD, MESSAGE_NOTICE, MonitorContext,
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

fn assert_valid_finds(outs: &[AgentOutput], what: &str) {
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
        } else if let AgentOutput::FindNested {
            root,
            depth,
            suffix,
        } = o
        {
            assert!(
                std::path::Path::new(root).is_absolute()
                    && !root.contains('\0')
                    && (1..=MAX_FIND_DEPTH).contains(depth)
                    && !suffix.is_empty()
                    && !suffix.contains(['/', '\0']),
                "a FindNested needs an absolute root, valid depth and suffix: {root:?}, {depth}, {suffix:?} ({what})"
            );
        }
    }
}

/// Every check a monitor's outputs must pass, for the outputs of `what`.
fn check_outputs(outs: &[AgentOutput], what: &str) {
    assert_no_activity(outs, what);
    assert_reads_ask_for_bytes(outs, what);
    assert_valid_finds(outs, what);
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

/// Malformed paths alongside a plausible match for the request.
fn garbage_paths(inside: String) -> Vec<String> {
    vec![
        String::new(),
        "relative".into(),
        "/no/such/../../etc/passwd".into(),
        inside,
    ]
}

/// Answer an actual request, keeping its path or search keys. A sample read
/// replaces the garbage. A sample transcript precedes the garbage and reset.
fn answer(request: AgentOutput, big: &[u8], files: &[(&str, &[u8])]) -> Vec<AgentInput> {
    let sample = |path: &str| {
        files
            .iter()
            .find_map(|&(p, data)| (p == path).then_some(data))
    };
    match request {
        AgentOutput::Read { path, .. } => vec![AgentInput::FileRead {
            bytes: sample(&path).unwrap_or(big).to_vec(),
            path,
        }],
        AgentOutput::Watch { path } => {
            let mut inputs = Vec::new();
            for bytes in sample(&path).into_iter().chain([big]) {
                inputs.push(AgentInput::FileAppended {
                    path: path.clone(),
                    bytes: bytes.to_vec(),
                });
            }
            inputs.push(AgentInput::FileReset { path });
            inputs
        }
        AgentOutput::Find { root, file_name } => {
            let inside = format!("{root}/no-such/{file_name}");
            vec![AgentInput::Found {
                root,
                file_name,
                paths: garbage_paths(inside),
            }]
        }
        AgentOutput::FindNested {
            root,
            depth,
            suffix,
        } => {
            let folders = "/no-such".repeat(usize::from(depth));
            let inside = format!("{root}{folders}/file{suffix}");
            vec![AgentInput::FoundNested {
                root,
                depth,
                suffix,
                paths: garbage_paths(inside),
            }]
        }
        _ => Vec::new(),
    }
}

/// Whether the suite answers `o` ([`answer`]).
fn is_request(o: &AgentOutput) -> bool {
    matches!(
        o,
        AgentOutput::Read { .. }
            | AgentOutput::Watch { .. }
            | AgentOutput::Find { .. }
            | AgentOutput::FindNested { .. }
    )
}

/// Hands an input to the monitor and checks all its outputs.
fn feed(monitor: &mut dyn AgentMonitor, input: AgentInput) -> Vec<AgentOutput> {
    let what = describe(&input);
    let outs = monitor.handle(input);
    check_outputs(&outs, &what);
    outs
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
            paths: paths.clone(),
        });
        inputs.push(AgentInput::FoundNested {
            root: "/no/such".into(),
            depth: 1,
            suffix: "x".into(),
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
/// and sampled foreground processes, garbage and large file reads, growth, hooks and both
/// kinds of find answers), then garbage answers to the reads, watches and finds it asked for,
/// from its start on (at most 64 answers). The monitor must never emit `Activity`. Every
/// `Read` must name a positive `max_bytes`. Both finds require an absolute `root`, with one
/// file name for `Find` or a valid depth and suffix for `FindNested`. Any launch command must
/// start with a program name for lookup on `PATH`. An adapter with an
/// [`integration`](AgentAdapter::integration) or [`messaging`](AgentAdapter::messaging) is also held to that contract:
/// the command that wakes an agent has the notice as one whole argument and nothing of the agent's but its program and
/// its session.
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

    if let Some(command) = a.launch_command() {
        assert!(
            command
                .first()
                .is_some_and(|name| !name.is_empty() && !name.contains('/')),
            "launch_command must name a program on PATH: {command:?}"
        );
    }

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
    let big = garbage_bytes(MIB);
    run_monitor(a, cx, garbage_inputs(samples, &big), &[], &big);

    if let Some(i) = a.integration() {
        integration_conformance(i);
    }
    if let Some(m) = a.messaging() {
        messaging_conformance(m);
    }
}

/// Session ids that a program would take for an option.
const OPTION_IDS: [&str; 3] = ["-", "-h", "--last"];
/// Stands for every text of the agent's own that must not get into a wake.
const AGENTS_TEXT: &str = "Level-map";

/// Asserts that an adapter's messaging meets its contract: its answers are steady; an adapter that waits has no command;
/// any other has one for a session with a UUID, none for an id that reads as an option, and the command has the notice as
/// one whole argument, the same words around it for every agent, and no text of the agent's own.
fn messaging_conformance(m: &dyn AgentMessaging) {
    let caller = |c: CallerId| matches!(c, CallerId::Session);
    let first = (caller(m.caller()), m.waits());
    assert_eq!(
        (caller(m.caller()), m.waits()),
        first,
        "messaging must answer the same on every call"
    );
    let session = |id: &str| AgentSessionId::new(id).unwrap_or_else(|e| panic!("{id}: {e}"));
    let (one, other) = (
        session("01234567-89ab-7def-8012-3456789abcde"),
        session("01234567-89ab-7def-8012-3456789abcdf"),
    );
    let named = ForegroundProcess {
        pid: 7,
        name: AGENTS_TEXT.into(),
        argv: vec!["agent".into(), AGENTS_TEXT.into()],
        env: vec![("AGENT_HOME".into(), AGENTS_TEXT.into())],
        open_files: vec![format!("/state/{AGENTS_TEXT}")],
        ..ForegroundProcess::default()
    };
    if m.waits() {
        for process in [None, Some(&named)] {
            assert_eq!(
                m.wake(&one, process, MESSAGE_NOTICE),
                None,
                "an adapter that waits has no command to wake its agent"
            );
        }
        return;
    }
    for id in OPTION_IDS {
        assert_eq!(
            m.wake(&session(id), None, MESSAGE_NOTICE),
            None,
            "a session id that is not safe on a command line must have no command: {id:?}"
        );
    }
    // The words around the program, the session and the notice.
    let words = |id: &AgentSessionId, process, notice: &str| -> Vec<String> {
        let argv = m
            .wake(id, process, notice)
            .unwrap_or_else(|| panic!("no command to wake {id}"));
        assert!(
            argv.first()
                .is_some_and(|p| !p.is_empty() && !p.starts_with('-')),
            "a wake must start with a program: {argv:?}"
        );
        let whole = argv[1..].iter().filter(|a| *a == notice).count();
        assert_eq!(
            whole, 1,
            "the notice must be one whole argument, once: {argv:?}"
        );
        argv[1..]
            .iter()
            .map(|a| match a {
                a if a == notice => "<notice>".to_owned(),
                a => a.replace(id.as_str(), "<session>"),
            })
            .collect()
    };
    let expected = words(&one, None, MESSAGE_NOTICE);
    for (id, process, notice) in [
        (&other, None, MESSAGE_NOTICE),
        (&one, Some(&named), MESSAGE_NOTICE),
        (&one, Some(&named), "another notice"),
    ] {
        assert_eq!(
            words(id, process, notice),
            expected,
            "a wake must hold nothing of the agent's but its program and its session"
        );
    }
}

/// Drives a fresh monitor with sample inputs, then answers up to 64 requests in
/// order as in [`adapter_conformance`]. Returns every output for the adapter's
/// tests to check. The samples and simulated files must describe no activity.
/// Files supply bytes for a matching read or the first growth of a watch.
/// Each watch also receives garbage and a reset.
///
/// # Panics
/// If the monitor reports activity or makes an invalid read or find request.
pub fn monitor_conformance(
    a: &dyn AgentAdapter,
    cx: MonitorContext,
    inputs: impl IntoIterator<Item = AgentInput>,
    files: &[(&str, &[u8])],
) -> Vec<AgentOutput> {
    run_monitor(a, cx, inputs, files, &garbage_bytes(MIB))
}

fn run_monitor(
    a: &dyn AgentAdapter,
    cx: MonitorContext,
    inputs: impl IntoIterator<Item = AgentInput>,
    files: &[(&str, &[u8])],
    big: &[u8],
) -> Vec<AgentOutput> {
    let (mut monitor, mut outputs) = a.monitor(cx);
    check_outputs(&outputs, "monitor start");
    for input in inputs {
        outputs.extend(feed(monitor.as_mut(), input));
    }

    // Newly issued requests join the end of the same queue.
    let mut next = 0;
    for _ in 0..MAX_ANSWERS {
        let Some(i) = (next..outputs.len()).find(|&i| is_request(&outputs[i])) else {
            break;
        };
        next = i + 1;
        for input in answer(outputs[i].clone(), big, files) {
            outputs.extend(feed(monitor.as_mut(), input));
        }
    }
    outputs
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
