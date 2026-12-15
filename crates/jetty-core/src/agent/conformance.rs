//! The contract every [`AgentAdapter`] must meet.
//!
//! This is a test helper: it panics (asserts) on a violation, which is its purpose. It exists
//! under `cfg(test)` and the `conformance` feature, for adapter crates' own tests.

use super::{
    AdapterId, AgentAdapter, AgentInput, AgentIntegration, AgentOutput, DetectContext, Detection,
    MAX_HOOK_PAYLOAD, MonitorContext,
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

/// Asserts that `a` meets the adapter contract.
///
/// Checks that the id round-trips, an empty context detects `No`, `detect` accepts every one of
/// `samples`, and a monitor survives a fixed stream of garbage inputs without emitting
/// `Activity`, and every `Read` it asks for names a `max_bytes` above zero. An adapter with an
/// [`integration`](AgentAdapter::integration) is also held to the integration's contract.
///
/// # Panics
/// On any contract violation.
pub fn adapter_conformance(a: &dyn AgentAdapter, samples: &[DetectContext]) {
    let id = a.id();
    assert_eq!(AdapterId::new(id.as_str()), Ok(id), "id must round-trip");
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
    assert_no_activity(&initial, "monitor start");
    assert_reads_ask_for_bytes(&initial, "monitor start");

    let all_bytes: Vec<u8> = (0..=255).collect();
    let mut inputs = vec![
        AgentInput::Hook { json: Vec::new() },
        AgentInput::Hook {
            json: garbage_bytes(512),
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
    for path in ["", "/no/such", "relative", "\u{0}"] {
        let path = || path.to_owned();
        inputs.push(AgentInput::FileRead {
            path: path(),
            bytes: Vec::new(),
        });
        inputs.push(AgentInput::FileRead {
            path: path(),
            bytes: garbage_bytes(2048),
        });
        inputs.push(AgentInput::FileRead {
            path: path(),
            bytes: all_bytes.clone(),
        });
        inputs.push(AgentInput::FileMissing { path: path() });
        inputs.push(AgentInput::FileAppended {
            path: path(),
            bytes: Vec::new(),
        });
        inputs.push(AgentInput::FileAppended {
            path: path(),
            bytes: garbage_bytes(777),
        });
        inputs.push(AgentInput::FileReset { path: path() });
    }
    inputs.push(AgentInput::Tick);
    for input in inputs {
        let what = format!("{input:?}").chars().take(60).collect::<String>();
        let outs = monitor.handle(input);
        assert_no_activity(&outs, &what);
        assert_reads_ask_for_bytes(&outs, &what);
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
