//! A host that knows both kinds of agent, over the fakes of their commands.

use std::fs;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_agents::{
    AgentCmd, AgentService, ClaudeCodeAdapter, ClaudeConfig, CodexAdapter, HostMessaging,
};
use witty_core::{
    AdapterId, AgentAdapter, AgentEvent, AskedAgain, AskedIn, ConsentChoiceCore, ConsentState,
    ForegroundProcess, GlobalIntegration, MessagingAnswer, WindowId,
};

use super::slow_settings::SlowSettings;
use super::vendors::*;
use crate::support::*;
use crate::wake::start_messaging;

/// A host that knows both kinds, with their configuration in a folder of its own.
pub(super) struct Rig {
    pub(super) host: Host,
    pub(super) procs: FakeProcs,
    pub(super) fakes: Fakes,
    pub(super) answers: MemAnswers,
    pub(super) hooks: MemStore,
    pub(super) dir: tempfile::TempDir,
    save_retry: Duration,
}

/// The activity hook was refused, so that no question about it comes between.
pub(super) fn no_hooks() -> MemStore {
    let never = |id| (AdapterId::new(id).unwrap(), ConsentState::Never);
    MemStore(Arc::new(Mutex::new(vec![
        never("claude-code"),
        never("codex"),
    ])))
}

pub(super) fn rig() -> Rig {
    rig_with(&[], no_hooks())
}

/// `answers` about messages and `hooks` about the activity hooks are stored.
pub(super) fn rig_with(answers: &[(&str, ConsentState)], hooks: MemStore) -> Rig {
    rig_saving(answers, hooks, Duration::from_millis(20))
}

/// What could not be saved is saved again in an hour.
pub(super) fn rig_slow_to_save() -> Rig {
    rig_saving(&[], no_hooks(), Duration::from_secs(3600))
}

fn rig_saving(answers: &[(&str, ConsentState)], hooks: MemStore, save_retry: Duration) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let procs = procs("bash");
    procs.set_clock("boot", 1000);
    let fakes = Fakes {
        vendors: Arc::default(),
        settings: dir.path().join("settings.json"),
        gate: Arc::default(),
        write: Arc::default(),
        loses: Arc::default(),
    };
    let answers = MemAnswers::with(answers);
    let mut host = started(&dir, &procs, &fakes, &answers, &hooks, (false, save_retry));
    host.barrier();
    Rig {
        host,
        procs,
        fakes,
        answers,
        hooks,
        dir,
        save_retry,
    }
}

pub(super) fn started(
    dir: &tempfile::TempDir,
    procs: &FakeProcs,
    fakes: &Fakes,
    answers: &MemAnswers,
    hooks: &MemStore,
    (later, save_retry): (bool, Duration),
) -> Host {
    let hook = hook_command();
    let claude = ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: dir.path().into(),
        hook_command: hook.clone(),
    });
    let codex = CodexAdapter::new(Some(dir.path().into())).with_hook_command(hook);
    let claude = SlowSettings {
        claude,
        write: Arc::clone(&fakes.write),
        loses: Arc::clone(&fakes.loses),
    };
    let adapters: Vec<Arc<dyn AgentAdapter>> = vec![Arc::new(claude), Arc::new(codex)];
    let env = [
        ("PATH", "/server/bin"),
        ("CLAUDE_CONFIG_DIR", dir.path().to_str().unwrap()),
        ("CODEX_HOME", ""),
        ("WITTY_TERMINAL_ID", "7"),
    ];
    let messaging = HostMessaging {
        consent: Box::new(answers.clone()),
        consent_later: later,
        runner: Arc::new(fakes.clone()),
        env: env.map(|(k, v)| (k.to_owned(), v.to_owned())).to_vec(),
        ..HostMessaging::off()
    };
    let mut cfg = SHORT;
    cfg.save_retry = save_retry;
    start_messaging(adapters, messaging, procs.clone(), cfg, hooks)
}

/// A question as the host put it.
#[derive(Debug)]
pub(super) struct Asked {
    pub(super) ask: AskedIn,
    pub(super) adapter: String,
    pub(super) again: Option<AskedAgain>,
    pub(super) number: u64,
    pub(super) command: String,
    pub(super) settings: Option<GlobalIntegration>,
    pub(super) file_exists: bool,
}

pub(super) fn is_asked(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::MessagesConsentNeeded { .. })
}

pub(super) fn asked(ev: AgentEvent) -> Asked {
    let AgentEvent::MessagesConsentNeeded {
        ask,
        adapter,
        again,
        question,
        command,
        settings,
        file_exists,
        ..
    } = ev
    else {
        panic!("not a question: {ev:?}")
    };
    Asked {
        ask,
        adapter: adapter.to_string(),
        again,
        number: question,
        command,
        settings,
        file_exists,
    }
}

pub(super) fn window() -> WindowId {
    WindowId::from(3)
}

pub(super) fn id(adapter: &str) -> AdapterId {
    AdapterId::new(adapter).unwrap()
}

pub(super) fn is_on(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::Messaging { on: true, .. })
}

pub(super) fn notices(seen: &[AgentEvent]) -> Vec<&str> {
    let text = seen.iter().filter_map(|e| match e {
        AgentEvent::Notice(text) => Some(text.as_str()),
        _ => None,
    });
    text.collect()
}

pub(super) fn restarts(seen: &[AgentEvent]) -> Vec<(u64, bool)> {
    let told = seen.iter().filter_map(|e| match e {
        AgentEvent::NeedsRestart { terminal, needed } => Some((terminal.get(), *needed)),
        _ => None,
    });
    told.collect()
}

impl Rig {
    /// Clicks the switch of `adapter`, and gives the question that comes.
    pub(super) fn ask(&self, adapter: &str) -> Asked {
        self.click(adapter);
        asked(self.host.expect("a question about messages", is_asked))
    }

    pub(super) fn click(&self, adapter: &str) {
        self.host.send(AgentCmd::AskMessages {
            adapter: id(adapter),
            window: window(),
        });
    }

    pub(super) fn answer(&self, q: &Asked, choice: ConsentChoiceCore) {
        self.host.send(AgentCmd::MessagesConsent {
            adapter: id(&q.adapter),
            question: q.number,
            choice,
        });
    }

    pub(super) fn turn_off(&self, adapter: &str) {
        self.host.send(AgentCmd::TurnMessagesOff {
            adapter: id(adapter),
        });
    }

    /// Turns messages on for `adapter`, and gives what the host told until they were.
    pub(super) fn turn_on(&self, adapter: &str) -> Vec<AgentEvent> {
        let q = self.ask(adapter);
        self.answer(&q, ConsentChoiceCore::Add);
        self.host.collect_until("messages on", is_on)
    }

    /// The same, until nothing of it runs any more.
    pub(super) fn turn_on_whole(&self, adapter: &str) {
        self.turn_on(adapter);
        self.rest();
    }

    /// Waits until no agent's configuration is being changed.
    pub(super) fn rest(&self) {
        self.until("the end of it", |r| r.host.service.hold_setups());
        self.host.service.go_on_with_setups();
    }

    /// Agent `name` runs in front of terminal `n` since `ticks`.
    pub(super) fn agent(&self, n: u64, name: &str, ticks: u64) {
        let pid = 9000 + u32::try_from(n).unwrap();
        self.agent_is(
            n,
            ForegroundProcess {
                start_ticks: ticks,
                ..process(pid, name)
            },
        );
    }

    pub(super) fn agent_is(&self, n: u64, p: ForegroundProcess) {
        let pid = Some(p.pid);
        self.procs.put(p);
        self.host.send(AgentCmd::TerminalStarted {
            terminal: t(n),
            cwd: None,
            profile_adapter: None,
        });
        self.host.send(AgentCmd::Foreground {
            terminal: t(n),
            pid,
            shell: false,
        });
    }

    pub(super) fn vendors(&self) -> MutexGuard<'_, Vendors> {
        self.fakes.vendors.lock().unwrap()
    }

    /// `program`'s entry named `witty` runs `command`.
    pub(super) fn has_entry(&self, program: &str, command: &str) {
        self.has(program, Entry::new(command));
    }

    pub(super) fn has(&self, program: &str, entry: Entry) {
        self.vendors().entries.insert(program.into(), entry);
    }

    pub(super) fn entry(&self, program: &str) -> Option<String> {
        let v = self.vendors();
        v.entries.get(program).map(|e| e.command.clone())
    }

    /// `command` comes to no end.
    pub(super) fn breaks(&self, command: &str, why: &str) {
        self.breaks_after(command, 0, Err(why.into()));
    }

    /// `command` works `good` times, and is `broken` from then on.
    pub(super) fn breaks_after(&self, command: &str, good: usize, broken: Broken) {
        self.vendors().broken.insert(command.into(), (good, broken));
    }

    /// The user says yes to messages for `adapter`; what they are told when that fails.
    pub(super) fn turn_on_in_vain(&self, adapter: &str) -> String {
        let q = self.ask(adapter);
        self.answer(&q, ConsentChoiceCore::Add);
        let seen = self.host.collect_until("a notice", is_notice);
        assert!(!seen.iter().any(is_on), "{seen:?}");
        notices(&seen)[0].to_owned()
    }

    /// Turns messages off for `adapter`; what they are told of what is left.
    pub(super) fn turn_off_in_part(&self, adapter: &str) -> String {
        self.turn_off(adapter);
        let AgentEvent::Notice(told) = self.host.expect("a notice", is_notice) else {
            unreachable!()
        };
        told
    }

    /// The commands that ran since the last call.
    pub(super) fn ran(&self) -> Vec<String> {
        let ran = std::mem::take(&mut self.vendors().ran);
        ran.into_iter().map(|(line, _)| line).collect()
    }

    pub(super) fn settings(&self) -> Option<String> {
        fs::read_to_string(&self.fakes.settings).ok()
    }

    /// Waits until `is` holds of what the threads change.
    pub(super) fn until(&self, what: &str, is: impl Fn(&Self) -> bool) {
        let deadline = std::time::Instant::now() + WAIT;
        while !is(self) {
            assert!(std::time::Instant::now() < deadline, "not in time: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Holds up every command from now on: each is told, and goes on with a word.
    pub(super) fn hold(&self) -> (Receiver<String>, Sender<()>) {
        let (started, told) = unbounded();
        let (go, wait) = unbounded();
        *self.fakes.gate.lock().unwrap() = Some((started, wait));
        (told, go)
    }

    /// Holds up the end of the next settings write: it is told once the file is written, and ends with a word.
    pub(super) fn hold_write(&self) -> (Receiver<String>, Sender<()>) {
        let (written, told) = unbounded();
        let (go, wait) = unbounded();
        *self.fakes.write.lock().unwrap() = Some((written, wait));
        (told, go)
    }

    /// The host ends, and another one starts with what is stored.
    pub(super) fn restart(&mut self) {
        self.host.barrier();
        self.start_again(false);
        self.host.barrier();
    }

    /// Another host starts with what is stored; the events that come of it wait. `later`: as an upgrade's new server.
    pub(super) fn start_again(&mut self, later: bool) {
        self.host = started(
            &self.dir,
            &self.procs,
            &self.fakes,
            &self.answers,
            &self.hooks,
            (later, self.save_retry),
        );
    }

    /// The answer stored about `adapter`.
    pub(super) fn stored(&self, adapter: &str) -> Option<MessagingAnswer> {
        let mut items = self.answers.items().into_iter();
        items.find(|a| a.adapter.as_str() == adapter)
    }

    /// Changes the answer stored about `adapter`.
    pub(super) fn change_stored(&self, adapter: &str, change: impl FnOnce(&mut MessagingAnswer)) {
        let mut kept = self.answers.kept();
        let found = kept.items.iter_mut();
        change(
            found
                .into_iter()
                .find(|a| a.adapter.as_str() == adapter)
                .unwrap(),
        );
        self.answers.put(kept);
    }
}
