//! Deterministic host file replies. Finish the requests from one external event
//! before delivering the next one, in particular before a transcript restart.
use std::path::Path;
use witty_core::{AgentAdapter, AgentInput, AgentOutput, MonitorContext};

type Samples = [(String, Vec<u8>)];

fn answer(request: &AgentOutput, files: &Samples) -> Option<AgentInput> {
    let contents = |path: &str| files.iter().find(|(p, _)| p == path).map(|(_, b)| b);
    match request {
        AgentOutput::Read { path, max_bytes } => Some(match contents(path) {
            Some(bytes) if bytes.len() <= *max_bytes => AgentInput::FileRead {
                path: path.clone(),
                bytes: bytes.clone(),
            },
            _ => AgentInput::FileMissing { path: path.clone() },
        }),
        AgentOutput::Watch { path } => contents(path).map(|bytes| AgentInput::FileAppended {
            path: path.clone(),
            bytes: bytes.clone(),
        }),
        AgentOutput::Find { root, file_name } => {
            let mut paths: Vec<_> = files
                .iter()
                .filter(|(path, _)| {
                    let path = Path::new(path);
                    path.parent().and_then(Path::parent) == Some(Path::new(root))
                        && path.file_name() == Some(file_name.as_ref())
                })
                .map(|(p, _)| p.clone())
                .collect();
            paths.sort();
            Some(AgentInput::Found {
                root: root.clone(),
                file_name: file_name.clone(),
                paths,
                complete: true,
            })
        }
        AgentOutput::FindNested {
            root,
            depth,
            suffix,
        } => {
            let mut paths: Vec<_> = files
                .iter()
                .filter(|(path, _)| {
                    Path::new(path).strip_prefix(root).is_ok_and(|relative| {
                        relative.components().count() == usize::from(*depth) + 1
                            && relative
                                .file_name()
                                .and_then(|name| name.to_str())
                                .is_some_and(|name| name.ends_with(suffix))
                    })
                })
                .map(|(p, _)| p.clone())
                .collect();
            paths.sort_by(|a, b| Path::new(b).parent().cmp(&Path::new(a).parent()));
            Some(AgentInput::FoundNested {
                root: root.clone(),
                depth: *depth,
                suffix: suffix.clone(),
                paths,
            })
        }
        _ => None,
    }
}

pub fn drive(
    adapter: &dyn AgentAdapter,
    cx: MonitorContext,
    inputs: Vec<AgentInput>,
    files: &Samples,
) -> Vec<AgentOutput> {
    let (mut monitor, mut outputs) = adapter.monitor(cx);
    let mut inputs = inputs.into_iter();
    let mut next = 0;
    for _ in 0..256 {
        let reply = outputs[next..].iter().find_map(|output| {
            next += 1;
            answer(output, files)
        });
        let Some(input) = reply.or_else(|| inputs.next()) else {
            return outputs;
        };
        outputs.extend(monitor.handle(input));
    }
    panic!("monitor still requesting inputs after 256 steps");
}

#[test]
fn nested_replies_match_depth_and_suffix_newest_first() {
    let paths = [
        "/r/2025/04/one-id.jsonl",
        "/r/2026/wrong-id.jsonl",
        "/r/2026/02/03/wrong-id.jsonl",
        "/r/2026/02/no-id.jsonl.bak",
        "/r/2026/02/almostid.jsonl",
        "/r/2026/02/two-id.jsonl",
        "/r/2026/12/three-id.jsonl",
        "/r2/2026/12/other-id.jsonl",
    ];
    let files = paths.map(|p| (p.into(), vec![]));
    let query = AgentOutput::FindNested {
        root: "/r".into(),
        depth: 2,
        suffix: "-id.jsonl".into(),
    };
    assert_eq!(
        answer(&query, &files),
        Some(AgentInput::FoundNested {
            root: "/r".into(),
            depth: 2,
            suffix: "-id.jsonl".into(),
            paths: vec![paths[6].into(), paths[5].into(), paths[0].into()],
        })
    );
}
