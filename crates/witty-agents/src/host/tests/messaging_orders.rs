//! Turning messages on and off with the steps in every order: the user's answers, a setup's thread, the agents and an
//! upgrade. The host thread's own state is driven step by step, and what a thread would do runs when the step says so.
//! They live in the crate for that: neither is a public port.

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;

use witty_core::{
    AskedIn, ConsentChoiceCore, MessagingAnswer, MessagingAnswers, MessagingStore, ServerEntry,
    WindowId,
};

use super::*;
use crate::host::SetupDone;
use crate::host::messaging_setup::Ended;
use crate::service::LastSave;
use crate::{ClaudeCodeAdapter, ClaudeConfig, CodexAdapter};

#[path = "../../../tests/host/messaging/vendors.rs"]
#[allow(dead_code, reason = "the fakes have more than these tests need")]
mod vendors;

use vendors::{EXE, Entry, Fakes, KINDS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The user clicks the switch of the kind, which is off.
    Click,
    Add,
    Never,
    NotNow,
    Off,
    /// The thread of a setup does its work.
    Works,
    /// The host hears of its end.
    Ends,
    AgentOpens,
    Held,
    /// The upgrade did not happen.
    LetGo,
}

const STEPS: [Step; 10] = [
    Step::Click,
    Step::Add,
    Step::Never,
    Step::NotNow,
    Step::Off,
    Step::Works,
    Step::Ends,
    Step::AgentOpens,
    Step::Held,
    Step::LetGo,
];

/// What is there before the first step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Before {
    Nothing,
    On,
    /// A yes that no longer fits.
    Doubted,
    /// An unfinished change, whose removal begins with the start.
    Unfinished,
    /// The same, and that removal failed.
    LeftOver,
}

const BEFORE: [Before; 5] = [
    Before::Nothing,
    Before::On,
    Before::Doubted,
    Before::Unfinished,
    Before::LeftOver,
];

#[derive(Clone, Default)]
struct Kept(Arc<Mutex<MessagingAnswers>>);

impl MessagingStore for Kept {
    fn load(&self) -> Result<MessagingAnswers, StoreError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save(&self, answers: &MessagingAnswers) -> Result<(), StoreError> {
        self.0.lock().unwrap().clone_from(answers);
        Ok(())
    }
}

/// The activity hook was refused: no question about it comes between.
struct NoHooks;

impl ConsentStore for NoHooks {
    fn load(&self) -> Result<Vec<(AdapterId, ConsentState)>, StoreError> {
        let never =
            |(id, ..): (&str, &str, [&str; 3])| (AdapterId::new(id).unwrap(), ConsentState::Never);
        Ok(KINDS.map(never).to_vec())
    }
    fn save(&self, _: &[(AdapterId, ConsentState)]) -> Result<(), StoreError> {
        Ok(())
    }
}

/// Every process is this program.
struct Runs(&'static str);

impl ProcessLookup for Runs {
    fn foreground(&self, pid: u32) -> Option<ForegroundProcess> {
        Some(ForegroundProcess {
            pid,
            name: self.0.into(),
            argv: vec![self.0.into()],
            start_ticks: 2000,
            ..ForegroundProcess::default()
        })
    }
}

type Work = Box<dyn FnOnce() + Send>;

/// Where everything is that outlives a host.
struct World {
    dir: tempfile::TempDir,
    fakes: Fakes,
    kept: Kept,
    kind: AdapterId,
    program: &'static str,
    /// The commands that add the entry and remove it.
    add: &'static str,
    remove: &'static str,
}

impl World {
    fn new((kind, program, [add, _, remove]): (&str, &'static str, [&'static str; 3])) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let fakes = Fakes {
            vendors: Arc::default(),
            settings: dir.path().join("settings.json"),
            gate: Arc::default(),
            write: Arc::default(),
            loses: Arc::default(),
        };
        Self {
            dir,
            fakes,
            kept: Kept::default(),
            kind: AdapterId::new(kind).unwrap(),
            program,
            add,
            remove,
        }
    }

    fn adapters(&self) -> [Arc<dyn AgentAdapter>; 2] {
        let hook = vec![EXE.to_owned(), "hook".to_owned()];
        let dir: PathBuf = self.dir.path().into();
        let claude = ClaudeCodeAdapter::new(ClaudeConfig {
            config_dir: dir.clone(),
            hook_command: hook.clone(),
        });
        let codex = CodexAdapter::new(Some(dir)).with_hook_command(hook);
        [Arc::new(claude), Arc::new(codex)]
    }

    fn entry(&self) -> ServerEntry {
        ServerEntry {
            command: [EXE, "mcp", self.kind.as_str()].map(str::to_owned).to_vec(),
            runtime_dir: None,
        }
    }

    /// Everything that turning messages on adds is in the agent's configuration.
    fn set_up(&self) {
        let entry = Entry::new(&self.entry().command.join(" "));
        self.fakes
            .vendors
            .lock()
            .unwrap()
            .entries
            .insert(self.program.into(), entry);
        self.with_settings(|s| fs::write(&self.fakes.settings, s.add(None).unwrap()).unwrap());
    }

    fn with_settings<R>(&self, f: impl Fn(&dyn witty_core::MessagingSettings) -> R) -> Option<R> {
        let adapters = self.adapters();
        let of_kind = adapters.iter().find(|a| a.id() == self.kind)?;
        of_kind.messaging()?.settings().map(f)
    }

    fn stored(&self) -> Option<MessagingAnswer> {
        let items = self.kept.0.lock().unwrap().items.clone();
        items.into_iter().find(|a| a.adapter == self.kind)
    }

    fn has_entry(&self) -> bool {
        self.fakes
            .vendors
            .lock()
            .unwrap()
            .entries
            .contains_key(self.program)
    }

    fn settings(&self) -> Option<Vec<u8>> {
        fs::read(&self.fakes.settings).ok()
    }

    fn is_whole(&self) -> bool {
        let settings = self.settings();
        self.has_entry() && self.with_settings(|s| s.is_added(settings.as_deref())) != Some(false)
    }

    fn has_settings(&self) -> bool {
        let settings = self.settings().unwrap_or_default();
        String::from_utf8(settings).unwrap().contains(EXE)
    }
}

/// One host in that world, and what it said.
struct Run<'a> {
    world: &'a World,
    host: HostThread,
    events: Receiver<AgentEvent>,
    /// The threads that were started and did nothing yet.
    waiting: Arc<Mutex<VecDeque<Work>>>,
    /// Those that did their work, of which the host did not hear yet.
    worked: usize,
    agents: u64,
    /// The question that a window shows.
    question: Option<u64>,
    /// Whether messages are on, as the page shows it.
    page: bool,
    notices: Vec<String>,
    /// The user's last answer, and how many notices there were before it.
    last: Option<(Step, usize)>,
}

impl<'a> Run<'a> {
    fn new(world: &'a World) -> Self {
        let (tx, events) = unbounded();
        let adapters = world.adapters().map(|a| Registered::read(a).unwrap());
        let messaging = HostMessaging {
            consent: Box::new(world.kept.clone()),
            runner: Arc::new(world.fakes.clone()),
            ..HostMessaging::off()
        };
        let mut host = HostThread::new(
            adapters.into(),
            Box::new(NoHooks),
            Arc::new(ChanSink(tx)),
            Box::new(Runs(world.program)),
            AgentHostConfig::default(),
            messaging,
            Arc::default(),
        );
        let waiting: Arc<Mutex<VecDeque<Work>>> = Arc::default();
        let started = Arc::clone(&waiting);
        host.messages.threads = Box::new(move |work| {
            started.lock().unwrap().push_back(work);
            Ok(())
        });
        let mut run = Self {
            world,
            host,
            events,
            waiting,
            worked: 0,
            agents: 0,
            question: None,
            page: false,
            notices: Vec::new(),
            last: None,
        };
        run.host.take_answers(LastSave::Any);
        run.hear();
        run
    }

    fn at_work(&self) -> usize {
        self.waiting.lock().unwrap().len() + self.worked
    }

    /// Takes what the host said.
    fn hear(&mut self) {
        for ev in self.events.try_iter() {
            match ev {
                AgentEvent::Messaging { adapter, on, .. } if adapter == self.world.kind => {
                    self.page = on;
                }
                AgentEvent::MessagesConsentNeeded {
                    adapter,
                    question,
                    ask: AskedIn::Window(_) | AskedIn::Terminal(_),
                    ..
                } => {
                    assert_eq!(adapter, self.world.kind);
                    self.question = Some(question);
                }
                AgentEvent::Notice(text) => self.notices.push(text),
                _ => {}
            }
        }
    }

    fn is_possible(&self, step: Step) -> bool {
        match step {
            Step::Click => !self.page && self.question.is_none(),
            Step::Add | Step::Never | Step::NotNow => self.question.is_some(),
            Step::Off => true,
            Step::Works => !self.waiting.lock().unwrap().is_empty(),
            Step::Ends => self.worked > 0,
            Step::AgentOpens => self.agents < 2,
            Step::Held => !self.host.messages.gate.is_held(),
            Step::LetGo => self.host.messages.gate.is_held(),
        }
    }

    fn cmd(&mut self, cmd: AgentCmd) {
        self.host.on_cmd(cmd);
    }

    fn answer(&mut self, step: Step, choice: ConsentChoiceCore) {
        if step != Step::NotNow {
            self.last = Some((step, self.notices.len()));
        }
        let question = self.question.take().unwrap();
        let adapter = self.world.kind.clone();
        self.cmd(AgentCmd::MessagesConsent {
            adapter,
            question,
            choice,
        });
    }

    fn take(&mut self, step: Step) {
        let adapter = self.world.kind.clone();
        match step {
            Step::Click => self.cmd(AgentCmd::AskMessages {
                adapter,
                window: WindowId::from(3),
            }),
            Step::Add => self.answer(step, ConsentChoiceCore::Add),
            Step::Never => self.answer(step, ConsentChoiceCore::Never),
            Step::NotNow => self.answer(step, ConsentChoiceCore::NotNow),
            Step::Off => {
                let stored = self.world.stored();
                // Otherwise there is nothing to turn off but a yes that waits, and no answer is stored.
                let any = stored.is_some_and(|a| a.changing || a.state.is_some());
                let answer = if any { step } else { Step::NotNow };
                self.last = Some((answer, self.notices.len()));
                self.question = None;
                self.cmd(AgentCmd::TurnMessagesOff { adapter });
            }
            Step::Works => {
                let work = self.waiting.lock().unwrap().pop_front().unwrap();
                work();
                self.worked += 1;
            }
            Step::Ends => {
                let done = self.host.messages.done().try_recv().unwrap();
                self.host.on_setup_done(done);
                self.worked -= 1;
            }
            Step::AgentOpens => {
                self.agents += 1;
                start(&mut self.host, self.agents);
            }
            Step::Held => {
                if self.host.messages.gate.hold() {
                    assert_eq!(self.at_work(), 0, "an upgrade begins during a setup");
                }
            }
            Step::LetGo => {
                assert!(self.host.messages.gate.release());
                self.host.on_msg(HostMsg::GoOnWithSetups);
            }
        }
        self.hear();
        assert!(self.at_work() <= 1, "two setups at once");
        assert!(
            self.at_work() == 0 || !self.host.messages.gate.is_held(),
            "a setup during an upgrade"
        );
        assert!(
            self.at_work() == 0 || self.question.is_none(),
            "a setup beside a question"
        );
    }

    /// All that can go on without the user does.
    fn settle(&mut self) {
        if self.is_possible(Step::LetGo) {
            self.take(Step::LetGo);
        }
        while let Some(step) = [Step::Works, Step::Ends]
            .into_iter()
            .find(|s| self.is_possible(*s))
        {
            self.take(step);
        }
    }

    fn check(&self) {
        let (world, stored) = (self.world, self.world.stored());
        let on = self.host.messages.on(&world.kind);
        assert_eq!(self.page, on, "the page");
        assert_eq!(
            stored.as_ref().is_some_and(MessagingAnswer::is_on),
            on,
            "the store"
        );
        assert!(!on || world.is_whole(), "on, and not all of it is there");
        let state = stored.as_ref().and_then(|a| a.state);
        match self.last {
            None => {}
            Some((Step::NotNow, _)) => assert!(!on),
            Some((Step::Add, before)) => {
                let told = self.notices[before..].iter();
                let refused = told.filter(|n| n.starts_with("Could not turn on")).count();
                assert_eq!(usize::from(!on), refused, "Add is done, or refused aloud");
            }
            Some(_) => assert_eq!(state, Some(ConsentState::Never), "no is stored"),
        }
        // A yes that no longer counts leaves everything until the user answers.
        let doubted = state == Some(ConsentState::Added) && !on;
        let told = |part: &str| self.notices.iter().any(|n| n.contains(part));
        if !on && !doubted {
            let entry = told(world.remove);
            let file = world.fakes.settings.display();
            let settings = told(&format!("{file} may still have Witty's hook"));
            assert!(entry || !world.has_entry(), "an entry left without a word");
            assert!(
                settings || !world.has_settings(),
                "settings left without a word"
            );
            let changing = stored.is_some_and(|a| a.changing);
            assert!(entry || settings || !changing, "left without a word");
        }
        let unfinished = self.notices.iter().filter(|n| n.contains("did not finish"));
        assert!(unfinished.count() <= 1, "told twice");
    }
}

/// How changing the agent's configuration does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Commands {
    Work,
    /// The one that adds the entry fails.
    NeverAdd,
    /// The one that removes it fails.
    NeverRemove,
    /// They work, and the user made the settings file read-only.
    ReadOnlySettings,
}

fn begin(world: &World, before: Before, commands: Commands) -> Run<'_> {
    let breaks = |command: &str| {
        let why = Err("it cannot".to_owned());
        let mut v = world.fakes.vendors.lock().unwrap();
        v.broken.insert(command.to_owned(), (0, why));
    };
    let store = |state, changing, set_up| {
        world.kept.0.lock().unwrap().items = vec![MessagingAnswer {
            state,
            changing,
            set_up,
            ..MessagingAnswer::new(world.kind.clone())
        }];
    };
    if before != Before::Nothing {
        world.set_up();
    }
    match before {
        Before::Nothing => {}
        Before::On => store(Some(ConsentState::Added), false, Some(world.entry())),
        Before::Doubted => store(Some(ConsentState::Added), false, None),
        Before::Unfinished | Before::LeftOver => store(None, true, None),
    }
    if before == Before::LeftOver || commands == Commands::NeverRemove {
        breaks(world.remove);
    }
    if commands == Commands::NeverAdd {
        breaks(world.add);
    }
    if commands == Commands::ReadOnlySettings {
        let file = &world.fakes.settings;
        if world.settings().is_none() {
            fs::write(file, "{}").unwrap();
        }
        let mut access = fs::metadata(file).unwrap().permissions();
        access.set_readonly(true);
        fs::set_permissions(file, access).unwrap();
    }
    let mut run = Run::new(world);
    if before == Before::LeftOver {
        run.settle();
        if commands != Commands::NeverRemove {
            let mut v = world.fakes.vendors.lock().unwrap();
            v.broken.remove(world.remove);
        }
    }
    run
}

/// Takes `steps` and checks what they come to. Those that are possible after them.
fn holds(world: &World, before: Before, commands: Commands, steps: &[Step]) -> Vec<Step> {
    let mut run = begin(world, before, commands);
    for step in steps {
        run.take(*step);
    }
    let possible = STEPS.into_iter().filter(|s| run.is_possible(*s)).collect();
    run.settle();
    if run.question.is_none() {
        run.check();
    }
    // An open question ends with its window at the latest.
    if run.question.is_some() {
        run.take(Step::NotNow);
        run.settle();
        run.check();
    }
    let (on, told) = (run.page, run.notices.clone());
    drop(run);
    let mut next = Run::new(world);
    next.settle();
    next.notices.splice(0..0, told);
    next.check();
    assert_eq!(next.page, on, "after a restart");
    possible
}

/// Every order of up to `left` more steps after `steps`.
fn sweep(
    kind: (&'static str, &'static str, [&'static str; 3]),
    of: (Before, Commands),
    steps: &mut Vec<Step>,
    left: usize,
    seen: &mut Seen,
) {
    let world = World::new(kind);
    let took = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        holds(&world, of.0, of.1, steps)
    }));
    seen.orders += 1;
    let possible = match took {
        Ok(possible) => possible,
        Err(why) => {
            let why = why
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| why.downcast_ref::<&str>().map(|s| (*s).to_owned()));
            seen.failed.push(format!(
                "{} {of:?} {steps:?}: {}",
                kind.0,
                why.unwrap_or_default()
            ));
            // What follows is no better.
            return;
        }
    };
    if left > 0 {
        for step in possible {
            steps.push(step);
            sweep(kind, of, steps, left - 1, seen);
            steps.pop();
        }
    }
}

#[derive(Default)]
struct Seen {
    orders: usize,
    failed: Vec<String>,
}

/// On means that all of it is there and stored, the user's last answer is the stored one, at most one setup runs, and
/// what is left is told.
#[test]
fn every_order_of_steps_ends_well() {
    let mut threads = Vec::new();
    for kind in KINDS {
        for before in BEFORE {
            for commands in [
                Commands::Work,
                Commands::NeverAdd,
                Commands::NeverRemove,
                Commands::ReadOnlySettings,
            ] {
                // Codex has none.
                if commands == Commands::ReadOnlySettings && kind.0 == "codex" {
                    continue;
                }
                threads.push(std::thread::spawn(move || {
                    let mut seen = Seen::default();
                    sweep(kind, (before, commands), &mut Vec::new(), 5, &mut seen);
                    seen
                }));
            }
        }
    }
    let (mut orders, mut failed) = (0, Vec::new());
    for t in threads {
        let seen = t.join().unwrap();
        orders += seen.orders;
        failed.extend(seen.failed);
    }
    failed.sort_by_key(String::len);
    let some = failed.iter().take(12).cloned().collect::<Vec<_>>();
    assert!(failed.is_empty(), "{} of {orders}: {some:#?}", failed.len());
    assert!(orders > 10_000, "{orders}");
}

/// An end that names another job changes nothing.
#[test]
fn an_end_counts_for_its_own_job_only() {
    for kind in KINDS {
        let world = World::new(kind);
        let mut run = begin(&world, Before::On, Commands::Work);
        run.take(Step::Off);
        run.take(Step::Works);
        let first = run.host.messages.done().try_recv().unwrap();
        let other = SetupDone {
            id: first.id.clone(),
            number: first.number + 1,
            ended: Ended::Off(Ok(())),
        };
        run.host.on_setup_done(other);
        assert!(!run.host.messages.gate.hold(), "the job still runs");
        assert!(world.stored().unwrap().changing);
        run.host.on_setup_done(first);
        assert!(run.host.messages.gate.hold());
        assert!(!world.stored().unwrap().changing);
    }
}
