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
