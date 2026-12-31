//! Each check describes a user-visible capability, independent of the CLI syntax.
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use witty_agents::{AgentCmd, AgentHostConfig, GenericAdapter};
use witty_core::{
    ActivityEvent, AdapterId, AgentEvent, AgentInput, AgentIntegration, AgentOutput,
    AgentSessionId, DetectContext, Detection, ForegroundProcess, LaunchRequest, MonitorContext,
};

use crate::case::{ActivitySource, ParityCase};
use crate::{sim, support};

type Check = Result<(), String>;

fn status(c: &ParityCase) -> DetectContext {
    DetectContext {
        status_app: Some(c.expect.id.into()),
        ..DetectContext::default()
    }
}

fn detect(c: &ParityCase, cx: &DetectContext, want: Detection) -> Check {
    let got = c.adapter.detect(cx);
    if got != want {
        return Err(format!("expected {want:?}, got {got:?} for {cx:?}"));
    }
    Ok(())
}

pub fn detect_by_profile(c: &ParityCase) -> Check {
    let mut cx = DetectContext {
        profile_adapter: Some(AdapterId::new(c.expect.id).unwrap()),
        ..DetectContext::default()
    };
    detect(c, &cx, Detection::ByProfile)?;
    cx.foreground = Some(c.expect.processes[0].clone());
    cx.hook_seen = true;
    cx.status_app = Some(c.expect.id.into());
    detect(c, &cx, Detection::ByProfile)
}

fn by_process(
    c: &ParityCase,
    p: &ForegroundProcess,
    identity_files: Vec<(String, Vec<u8>)>,
) -> Check {
    let mut cx = DetectContext {
        foreground: Some(p.clone()),
        identity_files,
        ..DetectContext::default()
    };
    detect(c, &cx, Detection::ByProcess)?;
    cx.hook_seen = true;
    cx.status_app = Some(c.expect.id.into());
    detect(c, &cx, Detection::ByProcess)
}

pub fn detect_by_process(c: &ParityCase) -> Check {
    assert!(
        !c.expect.processes.is_empty() && !c.expect.not_agents.is_empty(),
        "missing process samples"
    );
    for p in &c.expect.processes {
        by_process(c, p, vec![])?;
    }
    for p in &c.expect.not_agents {
        let cx = DetectContext {
            foreground: Some(p.clone()),
            ..DetectContext::default()
        };
        detect(c, &cx, Detection::No)?;
    }
    Ok(())
}

pub fn detect_however_launched(c: &ParityCase) -> Check {
    assert!(!c.expect.launched.is_empty(), "missing launcher samples");
    for p in &c.expect.launched {
        let files = c
            .adapter
            .identity_file(p)
            .and_then(|path| {
                c.expect
                    .files
                    .iter()
                    .find(|(name, bytes)| *name == path && bytes.len() <= 64 * 1024)
            })
            .cloned()
            .into_iter()
            .collect();
        by_process(c, p, files)?;
    }
    Ok(())
}

pub fn detect_by_hook(c: &ParityCase) -> Check {
    let mut cx = DetectContext {
        hook_seen: true,
        ..DetectContext::default()
    };
    detect(c, &cx, Detection::ByHook)?;
    cx.status_app = Some(c.expect.id.into());
    detect(c, &cx, Detection::ByHook)
}

pub fn detect_by_status(c: &ParityCase) -> Check {
    detect(c, &status(c), Detection::ByStatusApp)
}

fn context(c: &ParityCase, detection: Detection) -> MonitorContext {
    MonitorContext {
        terminal: support::t(1),
        cwd: Some("/work/project".into()),
        detection,
        foreground: (detection == Detection::ByProcess).then(|| c.expect.processes[0].clone()),
    }
}

pub(crate) fn from_files(c: &ParityCase, restart: bool) -> Vec<AgentOutput> {
    let mut inputs = Vec::new();
    if let Some(title) = c.expect.terminal_title {
        inputs.push(AgentInput::TerminalTitle(title.into()));
    }
    if restart {
        let path = c
            .expect
            .transcript
            .as_ref()
            .expect("missing transcript path");
        let (_, bytes) = c
            .expect
            .files
            .iter()
            .find(|(p, _)| p == path)
            .expect("missing transcript sample");
        inputs.push(AgentInput::FileReset { path: path.clone() });
        inputs.push(AgentInput::FileAppended {
            path: path.clone(),
            bytes: bytes.clone(),
        });
    }
    sim::drive(
        &*c.adapter,
        context(c, Detection::ByProcess),
        inputs,
        &c.expect.files,
    )
}

fn integration(c: &ParityCase) -> Result<&dyn AgentIntegration, String> {
    c.adapter
        .integration()
        .ok_or_else(|| "no hook integration".into())
}

fn from_hooks(c: &ParityCase) -> Result<Vec<AgentOutput>, String> {
    assert!(!c.expect.hooks.is_empty(), "missing hook payloads");
    let integration = integration(c)?;
    let mut inputs = vec![];
    for (i, bytes) in c.expect.hooks.iter().enumerate() {
        let json = integration
            .reduce_hook(bytes)
            .ok_or_else(|| format!("hook {} rejected", i + 1))?;
        inputs.push(AgentInput::Hook {
            json,
            own_process: true,
        });
    }
    Ok(sim::drive(
        &*c.adapter,
        context(c, Detection::ByHook),
        inputs,
        &[],
    ))
}

pub fn session_and_title(c: &ParityCase) -> Check {
    let out = match c.expect.activity_source {
        ActivitySource::Files => from_files(c, false),
        ActivitySource::HooksOnly => from_hooks(c)?,
    };
    let session = AgentSessionId::new(c.expect.session).unwrap();
    if !out.contains(&AgentOutput::Session(session)) {
        return Err(format!("missing session {}", c.expect.session));
    }
    if let Some(title) = c.expect.title
        && observed_title(c, &out).as_deref() != Some(title)
    {
        return Err(format!("missing title {title:?}"));
    }
    Ok(())
}

fn activity(c: &ParityCase, outputs: &[AgentOutput], timed: bool) -> Check {
    let mut running = HashMap::new();
    let mut finished = Vec::new();
    for output in outputs {
        match output {
            AgentOutput::Activity(ActivityEvent::CommandStarted {
                key,
                command,
                at_unix_ms,
            }) => {
                if running.insert(key, (command, at_unix_ms)).is_some() {
                    return Err(format!("duplicate start for {key}"));
                }
            }
            AgentOutput::Activity(ActivityEvent::CommandFinished {
                key,
                outcome,
                output,
                at_unix_ms,
            }) => {
                let (command, start) = running
                    .remove(key)
                    .ok_or_else(|| format!("missing start for {key}"))?;
                if timed
                    && (!matches!((start, at_unix_ms), (Some(s), Some(e)) if e >= s)
                        || output.is_empty())
                {
                    return Err(format!(
                        "missing output or invalid timestamps for {command}"
                    ));
                }
                finished.push((command.clone(), *outcome));
            }
            _ => {}
        }
    }
    if !running.is_empty() || finished != c.expect.activity {
        return Err(format!(
            "expected {:?}, got {finished:?}, unfinished {running:?}",
            c.expect.activity
        ));
    }
    Ok(())
}

pub fn activity_from_files(c: &ParityCase) -> Check {
    if matches!(c.expect.activity_source, ActivitySource::HooksOnly) {
        assert!(
            c.expect.files.is_empty(),
            "hooks-only case has transcript samples"
        );
        activity_from_hooks(c)?;
        return user_docs(c);
    }
    let outputs = from_files(c, true);
    let mut runs = outputs.split(|o| *o == AgentOutput::ActivityReset);
    activity(c, runs.next().unwrap(), true)?;
    activity(c, runs.next().ok_or("missing ActivityReset")?, true)?;
    if runs.next().is_some() {
        return Err("extra ActivityReset".into());
    }
    Ok(())
}

pub fn activity_from_hooks(c: &ParityCase) -> Check {
    activity(c, &from_hooks(c)?, false)
}

mod settings;
pub use settings::{global_hooks, launch_hooks};

pub fn resume(c: &ParityCase) -> Check {
    let command = |id| c.adapter.resume_command(&AgentSessionId::new(id).unwrap());
    let got = command(c.expect.session);
    if got.as_ref() != Some(&c.expect.resume) {
        return Err(format!("expected {:?}, got {got:?}", c.expect.resume));
    }
    for id in ["-rf", "a/b"] {
        if command(id).is_some() {
            return Err(format!("accepted unsafe session {id}"));
        }
    }
    Ok(())
}

pub fn file_roots(c: &ParityCase) -> Check {
    let roots = c.adapter.file_roots();
    let covered = |path: &str| roots.iter().any(|r| Path::new(path).starts_with(r));
    for (path, _) in &c.expect.files {
        if !covered(path) {
            return Err(format!("{path} outside {roots:?}"));
        }
    }
    for path in &c.expect.secrets {
        if covered(path) {
            return Err(format!("{roots:?} expose {path}"));
        }
    }
    Ok(())
}

pub fn behind_shell(c: &ParityCase) -> Check {
    let procs = support::procs("bash");
    let shell = std::process::id();
    procs.spawn(shell, c.expect.processes[0].clone());
    // The generic profile acknowledges the barrier. It never detects a process.
    let mut adapters = vec![c.adapter.clone()];
    if c.adapter.id() != AdapterId::generic() {
        adapters.push(Arc::new(GenericAdapter::new()));
    }
    let mut host = support::start_adapters(
        adapters,
        &support::MemStore::default(),
        None,
        Box::new(procs),
        AgentHostConfig::default(),
    );
    let terminal = support::t(1);
    host.send(AgentCmd::TerminalStarted {
        terminal,
        cwd: Some("/work/project".into()),
        profile_adapter: None,
    });
    host.send(AgentCmd::Foreground {
        terminal,
        pid: Some(shell),
        shell: true,
    });
    if !host.barrier().contains(&AgentEvent::Background {
        terminal,
        running: true,
    }) {
        return Err("no running agent reported behind the shell".into());
    }
    Ok(())
}

pub fn builtin_profile(c: &ParityCase) -> Check {
    let id = c.expect.id;
    if !witty_config::KNOWN_AGENTS.iter().any(|(key, _)| *key == id) {
        return Err(format!("{id} missing from KNOWN_AGENTS"));
    }
    let command = c
        .adapter
        .launch_command()
        .ok_or_else(|| format!("no launch command for {id}"))?;
    let mut installed = witty_config::Installed::default();
    installed.agents.push(witty_config::InstalledAgent::new(
        id,
        &c.adapter.display_name(),
        command.clone(),
    ));
    let name = format!("{} here", c.expect.display_name);
    if !witty_config::builtin_profiles(&installed).iter().any(|p| {
        p.agent.as_deref() == Some(id) && p.name == name && p.command.as_ref() == Some(&command)
    }) {
        return Err(format!("no built-in profile for {id}"));
    }
    Ok(())
}

pub fn user_docs(c: &ParityCase) -> Check {
    let docs = include_str!("../../../../docs/user/agents.md");
    let heading = format!("## {}", c.expect.display_name);
    let mut lines = docs.lines();
    if !lines.any(|line| line == heading) {
        return Err(format!("missing heading {heading} in agents.md"));
    }
    if matches!(c.expect.activity_source, ActivitySource::HooksOnly) {
        let section = lines
            .take_while(|line| !line.starts_with("## "))
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if !section.contains("hooks")
            || !["require", "need", "only"]
                .iter()
                .any(|word| section.contains(word))
        {
            return Err(format!(
                "{heading} must explain that activity requires hooks"
            ));
        }
    }
    Ok(())
}

// The server uses a root status title when the monitor has no session title
// (witty-server/src/view.rs). Hooks need not duplicate an OSC title.
pub(super) fn observed_title(c: &ParityCase, outputs: &[AgentOutput]) -> Option<String> {
    outputs
        .iter()
        .rev()
        .find_map(|output| match output {
            AgentOutput::Title(title) if !title.is_empty() => Some(title.clone()),
            _ => None,
        })
        .or_else(|| {
            let report = c.expect.status_report.clone()?;
            assert_eq!(report.app.as_deref(), Some(c.expect.id));
            let mut engine = witty_core::StatusEngine::new(witty_core::StatusThresholds::default());
            engine.apply(
                witty_core::StatusInput::Report(report),
                std::time::Duration::ZERO,
            );
            engine.title().map(str::to_owned)
        })
}
