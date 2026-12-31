use std::collections::HashMap;
use std::panic::panic_any;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use witty_agents::GenericAdapter;
use witty_core::{
    AdapterId, AgentAdapter, AgentInput, AgentIntegration, AgentMonitor, AgentOutput,
    DetectContext, Detection, GlobalIntegration, IntegrationError, LaunchPlan, LaunchRequest,
    MonitorContext,
};

use crate::support::*;

/// What a [`Scripted`] adapter can be told to panic in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Call {
    Id,
    Name,
    Detect,
    Monitor,
    LaunchPlan,
    Integration,
    GlobalIntegration,
    IntegrationPresent,
    ApplyIntegration,
    FileRoots,
}

/// What a scripted panic carries.
#[derive(Clone, Copy)]
pub(crate) enum Payload {
    Text,
    /// Not a string: `catch_unwind` must cope with any payload.
    Other,
}

/// A small configurable adapter double: it detects a process named `scripted`, offers a global
/// integration at `integration` (a file of the test's choosing), and panics in the calls it is
/// told to, on the call number it is told to (1-based; every other call answers normally).
pub(crate) struct Scripted {
    pub(crate) id: AdapterId,
    pub(crate) name: String,
    pub(crate) integration: Option<GlobalIntegration>,
    pub(crate) panics: Mutex<Vec<(Call, usize, Payload)>>,
    pub(crate) calls: Mutex<HashMap<Call, usize>>,
    pub(crate) roots: Vec<String>,
    /// What the monitor asks for as it starts.
    pub(crate) asks: Vec<AgentOutput>,
    /// How long its monitor takes over each input.
    pub(crate) step: Duration,
    /// The status app it claims a terminal by, when its process is not in the foreground.
    pub(crate) app: Option<String>,
    /// Run inside `apply_integration`, the moment between the host's read of the settings file
    /// and its write: another writer's change.
    pub(crate) on_apply: Option<Box<dyn Fn() + Send + Sync>>,
}

impl Scripted {
    pub(crate) fn new(id: &str) -> Self {
        Self {
            id: AdapterId::new(id).unwrap(),
            name: format!("Scripted {id}"),
            integration: None,
            panics: Mutex::default(),
            calls: Mutex::default(),
            roots: Vec::new(),
            asks: Vec::new(),
            step: Duration::ZERO,
            app: None,
            on_apply: None,
        }
    }

    /// Claims a terminal whose status app is `app` (by status app), as well as by process.
    pub(crate) fn claiming_app(mut self, app: &str) -> Self {
        self.app = Some(app.to_owned());
        self
    }

    /// Runs `action` inside `apply_integration`, once: the other writer between read and write.
    pub(crate) fn racing(mut self, action: impl Fn() + Send + Sync + 'static) -> Self {
        let fired = std::sync::atomic::AtomicBool::new(false);
        self.on_apply = Some(Box::new(move || {
            if !fired.swap(true, std::sync::atomic::Ordering::SeqCst) {
                action();
            }
        }));
        self
    }

    /// Grants the file roots `roots`.
    pub(crate) fn rooted(mut self, roots: &[&Path]) -> Self {
        self.roots = roots
            .iter()
            .map(|r| r.to_string_lossy().into_owned())
            .collect();
        self
    }

    /// The monitor starts by asking for `asks`; it reports each answer as a title.
    pub(crate) fn asking(mut self, asks: Vec<AgentOutput>) -> Self {
        self.asks = asks;
        self
    }

    /// The monitor takes `step` over each input, as on a machine too busy to run it.
    pub(crate) fn taking(mut self, step: Duration) -> Self {
        self.step = step;
        self
    }

    /// Offers a global integration at `path`.
    pub(crate) fn offering(mut self, path: &Path) -> Self {
        self.integration = Some(GlobalIntegration {
            path: path.to_string_lossy().into_owned(),
            addition: "scripted".into(),
            summary: "scripted summary".into(),
        });
        self
    }

    /// Panics with a text payload on call number `nth` of `call`.
    pub(crate) fn panics_on(self, call: Call, nth: usize) -> Self {
        self.panics_with(call, nth, Payload::Text)
    }

    pub(crate) fn panics_with(self, call: Call, nth: usize, payload: Payload) -> Self {
        self.panics.lock().unwrap().push((call, nth, payload));
        self
    }

    /// Counts the call, and panics if it is the scripted one.
    pub(crate) fn enter(&self, call: Call) {
        let n = {
            let mut calls = self.calls.lock().unwrap();
            let n = calls.entry(call).or_default();
            *n += 1;
            *n
        };
        let hit = self
            .panics
            .lock()
            .unwrap()
            .iter()
            .find(|(c, nth, _)| *c == call && *nth == n)
            .map(|(_, _, p)| *p);
        match hit {
            Some(Payload::Text) => panic!("scripted panic in {call:?} call {n}"),
            Some(Payload::Other) => panic_any(7_u8),
            None => {}
        }
    }
}

/// Reports every file answer as a title: `read <path>`, `missing <path>`, `appended <path>`,
/// `found <root> <file_name> <paths joined by ,>`.
pub(crate) struct EchoMonitor {
    step: Duration,
}

impl AgentMonitor for EchoMonitor {
    fn handle(&mut self, input: AgentInput) -> Vec<AgentOutput> {
        std::thread::sleep(self.step);
        let title = match input {
            AgentInput::FileRead { path, .. } => format!("read {path}"),
            AgentInput::FileMissing { path } => format!("missing {path}"),
            AgentInput::FileAppended { path, .. } => format!("appended {path}"),
            AgentInput::Found {
                root,
                file_name,
                paths,
                ..
            } => format!("found {root} {file_name} {}", paths.join(",")),
            AgentInput::FoundNested {
                root,
                depth,
                suffix,
                paths,
            } => format!("nested {root} {depth} {suffix} {}", paths.join(",")),
            _ => return Vec::new(),
        };
        vec![AgentOutput::Title(title)]
    }
}

impl AgentAdapter for Scripted {
    fn id(&self) -> AdapterId {
        self.enter(Call::Id);
        self.id.clone()
    }
    fn display_name(&self) -> String {
        self.enter(Call::Name);
        self.name.clone()
    }
    fn detect(&self, cx: &DetectContext) -> Detection {
        self.enter(Call::Detect);
        match &cx.foreground {
            Some(p) if p.name == "scripted" => Detection::ByProcess,
            _ if self.app.is_some() && cx.status_app == self.app => Detection::ByStatusApp,
            _ => Detection::No,
        }
    }
    fn monitor(&self, _cx: MonitorContext) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        self.enter(Call::Monitor);
        (Box::new(EchoMonitor { step: self.step }), self.asks.clone())
    }
    fn file_roots(&self) -> Vec<String> {
        self.enter(Call::FileRoots);
        self.roots.clone()
    }
    fn launch_plan(&self, _req: &LaunchRequest) -> Option<LaunchPlan> {
        self.enter(Call::LaunchPlan);
        Some(LaunchPlan {
            args: vec!["--scripted".into()],
            env: Vec::new(),
        })
    }
    fn integration(&self) -> Option<&dyn AgentIntegration> {
        self.enter(Call::Integration);
        Some(self)
    }
}

impl AgentIntegration for Scripted {
    fn global_integration(&self) -> Option<GlobalIntegration> {
        self.enter(Call::GlobalIntegration);
        self.integration.clone()
    }
    fn integration_present(&self, current: Option<&[u8]>) -> bool {
        self.enter(Call::IntegrationPresent);
        current.is_some_and(|b| b.starts_with(b"scripted"))
    }
    fn apply_integration(&self, _current: Option<&[u8]>) -> Result<Vec<u8>, IntegrationError> {
        self.enter(Call::ApplyIntegration);
        if let Some(action) = &self.on_apply {
            action();
        }
        Ok(b"scripted".to_vec())
    }
    /// The host never reduces hooks: the hook client does.
    fn reduce_hook(&self, _payload: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

/// A host over `adapters` and the generic one, with `scripted` in the foreground of the test's
/// own pid.
pub(crate) fn scripted_host(adapters: Vec<Scripted>) -> Host {
    let mut all: Vec<Arc<dyn AgentAdapter>> = adapters
        .into_iter()
        .map(|a| Arc::new(a) as Arc<dyn AgentAdapter>)
        .collect();
    all.push(Arc::new(GenericAdapter::new()));
    start_adapters(
        all,
        &MemStore::default(),
        None,
        Box::new(procs("scripted")),
        SHORT,
    )
}
