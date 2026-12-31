use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::agent::{
    AdapterId, AfterSetup, AgentMessaging, AgentSessionId, CallerId, CommandOutput,
    ForegroundProcess, GlobalIntegration, IntegrationError, MessagingSettings, MessagingSetup,
    ServerEntry, SetupCommands, SetupEntry,
};

struct Quiet;
struct QuietMonitor;

impl AgentMonitor for QuietMonitor {
    fn handle(&mut self, _: AgentInput) -> Vec<AgentOutput> {
        Vec::new()
    }
}

impl AgentAdapter for Quiet {
    fn id(&self) -> AdapterId {
        AdapterId::generic()
    }
    fn display_name(&self) -> String {
        "Quiet".into()
    }
    fn detect(&self, cx: &DetectContext) -> Detection {
        if cx.profile_adapter.is_some() {
            Detection::ByProfile
        } else {
            Detection::No
        }
    }
    fn monitor(&self, _: MonitorContext) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        (Box::new(QuietMonitor), Vec::new())
    }
}

#[test]
fn trivial_adapter_conforms() {
    let sample = DetectContext {
        profile_adapter: Some(AdapterId::generic()),
        ..DetectContext::default()
    };
    adapter_conformance(&Quiet, &[sample]);
}

/// The word the fake integration adds to a file of one word per line: present when a line is
/// it. A line holding a space is unparsable.
const MARK: &[u8] = b"witty";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Flaw {
    /// None: a correct adapter with an integration.
    No,
    AcceptsGarbageIntegration,
    DetectsEmptyContext,
    ChattyMonitor,
    /// `global_integration` names another file on each call.
    UnsteadyIntegration,
    /// `apply_integration` returns contents `integration_present` does not accept.
    AppliesWithoutPresence,
    /// `apply_integration` always fails, though a global integration is offered.
    AppliesNothing,
    /// `reduce_hook` returns its input as is, which need not be one JSON object.
    ReducesToNonObject,
    /// `file_roots` names a relative folder.
    RelativeRoot,
    EmptyLaunchCommand,
    EmptyLaunchProgram,
    LaunchByPath,
    /// `global_integration` has an empty summary.
    EmptySummary,
    /// The monitor starts by reading with a cap of zero.
    ZeroCapRead,
    /// `id` names another valid id on each call.
    UnsteadyId,
    /// The monitor starts with an `Activity`.
    ChattyStart,
    /// The monitor starts by asking for a Find whose file name is two components.
    BadFind,
    /// The command to wake an agent has the agent's name in it.
    WakeNamesTheAgent,
    /// The notice is only a part of an argument.
    WakeWrapsTheNotice,
    /// Any session id goes into the command.
    WakeTakesAnyId,
    /// It says that it waits, and has a command all the same.
    WakesAWaiter,
    /// `setup` puts the agent's name into a command.
    SetupNamesTheAgent,
    /// `setup_entry` takes every entry for Witty's.
    TakesEveryEntry,
    /// Any check that fails says that there is no entry.
    TakesAFailureForNone,
    /// `restart` puts any session id on the command line.
    RestartTakesAnyId,
    /// What `settings` removes leaves a part behind.
    RemovesHalf,
}

struct Flawed {
    flaw: Flaw,
    calls: AtomicU32,
}

fn flawed(flaw: Flaw) -> Flawed {
    Flawed {
        flaw,
        calls: AtomicU32::new(0),
    }
}

struct ChattyMonitor;

fn command_started() -> AgentOutput {
    AgentOutput::Activity(crate::agent::ActivityEvent::CommandStarted {
        key: crate::agent::ActivityKey::new("k").unwrap(),
        command: "x".into(),
        at_unix_ms: None,
    })
}

impl AgentMonitor for ChattyMonitor {
    fn handle(&mut self, _: AgentInput) -> Vec<AgentOutput> {
        vec![command_started()]
    }
}

impl AgentAdapter for Flawed {
    fn id(&self) -> AdapterId {
        if self.flaw == Flaw::UnsteadyId {
            let n = self.calls.fetch_add(1, Ordering::Relaxed);
            AdapterId::new(&format!("flawed-{n}")).unwrap()
        } else {
            AdapterId::generic()
        }
    }
    fn display_name(&self) -> String {
        String::new()
    }
    fn detect(&self, _: &DetectContext) -> Detection {
        if self.flaw == Flaw::DetectsEmptyContext {
            Detection::ByProfile
        } else {
            Detection::No
        }
    }
    fn monitor(&self, _: MonitorContext) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        if self.flaw == Flaw::ChattyMonitor {
            (Box::new(ChattyMonitor), Vec::new())
        } else if self.flaw == Flaw::ZeroCapRead {
            let read = AgentOutput::Read {
                path: "/state/projects/a".into(),
                max_bytes: 0,
            };
            (Box::new(QuietMonitor), vec![read])
        } else if self.flaw == Flaw::ChattyStart {
            (Box::new(QuietMonitor), vec![command_started()])
        } else if self.flaw == Flaw::BadFind {
            let find = AgentOutput::Find {
                root: "/state".into(),
                file_name: "a/b".into(),
            };
            (Box::new(QuietMonitor), vec![find])
        } else {
            (Box::new(QuietMonitor), Vec::new())
        }
    }
    fn integration(&self) -> Option<&dyn AgentIntegration> {
        Some(self)
    }
    fn messaging(&self) -> Option<&dyn AgentMessaging> {
        Some(self)
    }
    fn launch_command(&self) -> Option<Vec<String>> {
        match self.flaw {
            Flaw::EmptyLaunchCommand => Some(Vec::new()),
            Flaw::EmptyLaunchProgram => Some(vec![String::new()]),
            Flaw::LaunchByPath => Some(vec!["bin/agent".into()]),
            _ => None,
        }
    }
    fn file_roots(&self) -> Vec<String> {
        let root = if self.flaw == Flaw::RelativeRoot {
            "state/projects"
        } else {
            "/state/projects"
        };
        vec![root.into()]
    }
}

impl AgentMessaging for Flawed {
    fn caller(&self) -> CallerId {
        CallerId::Session
    }
    fn waits(&self) -> bool {
        self.flaw == Flaw::WakesAWaiter
    }
    fn wake(
        &self,
        session: &AgentSessionId,
        process: Option<&ForegroundProcess>,
        notice: &str,
    ) -> Option<Vec<String>> {
        let safe = !session.as_str().starts_with('-') && !session.as_str().contains(' ');
        if !safe && self.flaw != Flaw::WakeTakesAnyId {
            return None;
        }
        let mut argv = vec!["agent".to_owned(), "tell".into(), session.to_string()];
        if self.flaw == Flaw::WakeWrapsTheNotice {
            argv.push(format!("--text={notice}"));
        } else {
            argv.push(notice.to_owned());
        }
        if let Some(p) = process
            && self.flaw == Flaw::WakeNamesTheAgent
        {
            argv.push(p.name.clone());
        }
        Some(argv)
    }
    fn setup(&self, process: Option<&ForegroundProcess>) -> Option<MessagingSetup> {
        let command = |word: &str| {
            let mut argv = vec!["agent".to_owned(), word.to_owned(), "witty".to_owned()];
            if let Some(p) = process
                && self.flaw == Flaw::SetupNamesTheAgent
            {
                argv.push(p.name.clone());
            }
            argv
        };
        Some(MessagingSetup {
            commands: SetupCommands {
                add: command("add"),
                check: command("get"),
                remove: command("remove"),
            },
            entry: ServerEntry {
                command: vec!["witty".into()],
                runtime_dir: None,
            },
            settings: Some(GlobalIntegration {
                path: "/no/such/settings".into(),
                addition: "wait\nrule".into(),
                summary: "Witty adds two words.".into(),
            }),
            after: AfterSetup::Nothing,
        })
    }
    fn setup_entry(&self, output: &CommandOutput) -> SetupEntry {
        match self.flaw {
            Flaw::TakesEveryEntry => SetupEntry::Stale,
            Flaw::TakesAFailureForNone if output.code != 0 => SetupEntry::Absent,
            _ if output.code != 0 => SetupEntry::Unclear,
            _ => SetupEntry::Other,
        }
    }
    fn settings(&self) -> Option<&dyn MessagingSettings> {
        Some(self)
    }
    fn restart(&self, session: Option<&AgentSessionId>) -> Vec<String> {
        let safe = |s: &&AgentSessionId| {
            self.flaw == Flaw::RestartTakesAnyId || !s.as_str().starts_with('-')
        };
        let id = session.filter(safe).map(ToString::to_string);
        ["agent".to_owned()].into_iter().chain(id).collect()
    }
}

/// The lines messages need, in a file of one word per line.
const NEEDED: [&str; 2] = ["wait", "rule"];

fn words(current: &[u8]) -> Result<Vec<String>, IntegrationError> {
    if current.contains(&b' ') || current.contains(&b'[') {
        return Err(IntegrationError::Unparsable("not one word per line".into()));
    }
    let text = String::from_utf8_lossy(current);
    Ok(text.lines().map(str::to_owned).collect())
}

fn file(words: &[String]) -> Vec<u8> {
    words.iter().fold(Vec::new(), |mut out, w| {
        out.extend_from_slice(w.as_bytes());
        out.push(b'\n');
        out
    })
}

impl MessagingSettings for Flawed {
    fn add(&self, current: Option<&[u8]>) -> Result<Vec<u8>, IntegrationError> {
        let mut words = words(current.unwrap_or_default())?;
        for needed in NEEDED {
            if !words.iter().any(|w| w == needed) {
                words.push(needed.to_owned());
            }
        }
        Ok(file(&words))
    }
    fn is_added(&self, current: Option<&[u8]>) -> bool {
        current.is_some_and(|c| self.add(Some(c)).is_ok_and(|new| new == c))
    }
    fn users_rules(&self, _: Option<&[u8]>, _: &[String]) -> Vec<String> {
        Vec::new()
    }
    fn remove(&self, current: &[u8], keep: &[String]) -> Result<Vec<u8>, IntegrationError> {
        let mut words = words(current)?;
        if self.flaw == Flaw::RemovesHalf {
            // One line each time.
            words.pop();
            return Ok(file(&words));
        }
        words.retain(|w| !NEEDED.contains(&w.as_str()) || keep.contains(w));
        Ok(file(&words))
    }
}

impl AgentIntegration for Flawed {
    fn global_integration(&self) -> Option<GlobalIntegration> {
        let n = if self.flaw == Flaw::UnsteadyIntegration {
            self.calls.fetch_add(1, Ordering::Relaxed)
        } else {
            0
        };
        Some(GlobalIntegration {
            path: format!("/no/such/settings-{n}"),
            addition: "witty".into(),
            summary: if self.flaw == Flaw::EmptySummary {
                String::new()
            } else {
                "Witty can add a marker.".into()
            },
        })
    }
    fn integration_present(&self, current: Option<&[u8]>) -> bool {
        current.is_some_and(|c| c.split(|&b| b == b'\n').any(|line| line == MARK))
    }
    fn apply_integration(&self, current: Option<&[u8]>) -> Result<Vec<u8>, IntegrationError> {
        if self.flaw == Flaw::AppliesNothing {
            return Err(IntegrationError::Unparsable("never applies".into()));
        }
        let current = current.unwrap_or_default();
        if self.flaw != Flaw::AcceptsGarbageIntegration && current.contains(&b' ') {
            return Err(IntegrationError::Unparsable("not one word per line".into()));
        }
        if self.flaw == Flaw::AppliesWithoutPresence || self.integration_present(Some(current)) {
            return Ok(current.to_vec());
        }
        let mut out = current.to_vec();
        out.extend_from_slice(MARK);
        out.push(b'\n');
        Ok(out)
    }
    fn reduce_hook(&self, payload: &[u8]) -> Option<Vec<u8>> {
        if self.flaw == Flaw::ReducesToNonObject {
            return Some(payload.to_vec());
        }
        (!payload.is_empty()).then(|| format!("{{\"len\":{}}}", payload.len()).into_bytes())
    }
}

#[test]
fn adapter_with_an_integration_conforms() {
    adapter_conformance(&flawed(Flaw::No), &[]);
}

#[test]
#[should_panic(expected = "refuse unparsable")]
fn accepting_garbage_integration_fails_conformance() {
    adapter_conformance(&flawed(Flaw::AcceptsGarbageIntegration), &[]);
}

#[test]
#[should_panic(expected = "must not detect")]
fn detecting_an_empty_context_fails_conformance() {
    adapter_conformance(&flawed(Flaw::DetectsEmptyContext), &[]);
}

#[test]
#[should_panic(expected = "Activity from garbage")]
fn activity_from_garbage_fails_conformance() {
    adapter_conformance(&flawed(Flaw::ChattyMonitor), &[]);
}

#[test]
#[should_panic(expected = "same on every call")]
fn an_unsteady_global_integration_fails_conformance() {
    adapter_conformance(&flawed(Flaw::UnsteadyIntegration), &[]);
}

#[test]
#[should_panic(expected = "must supply a summary")]
fn an_empty_summary_fails_conformance() {
    adapter_conformance(&flawed(Flaw::EmptySummary), &[]);
}

#[test]
#[should_panic(expected = "integration_present")]
fn applying_without_presence_fails_conformance() {
    adapter_conformance(&flawed(Flaw::AppliesWithoutPresence), &[]);
}

#[test]
#[should_panic(expected = "must accept an absent file")]
fn an_apply_that_always_fails_fails_conformance() {
    adapter_conformance(&flawed(Flaw::AppliesNothing), &[]);
}

#[test]
#[should_panic(expected = "one JSON object")]
fn reducing_a_hook_to_a_non_object_fails_conformance() {
    adapter_conformance(&flawed(Flaw::ReducesToNonObject), &[]);
}

#[test]
#[should_panic(expected = "launch_command must name a program on PATH")]
fn an_empty_launch_command_fails_conformance() {
    adapter_conformance(&flawed(Flaw::EmptyLaunchCommand), &[]);
}

#[test]
#[should_panic(expected = "launch_command must name a program on PATH")]
fn an_empty_launch_program_fails_conformance() {
    adapter_conformance(&flawed(Flaw::EmptyLaunchProgram), &[]);
}

#[test]
#[should_panic(expected = "launch_command must name a program on PATH")]
fn a_launch_path_fails_conformance() {
    adapter_conformance(&flawed(Flaw::LaunchByPath), &[]);
}

#[test]
#[should_panic(expected = "file_roots must be absolute")]
fn a_relative_file_root_fails_conformance() {
    adapter_conformance(&flawed(Flaw::RelativeRoot), &[]);
}

#[test]
#[should_panic(expected = "at least one byte")]
fn a_read_with_no_cap_fails_conformance() {
    adapter_conformance(&flawed(Flaw::ZeroCapRead), &[]);
}

#[test]
#[should_panic(expected = "same on every call")]
fn an_unsteady_id_fails_conformance() {
    adapter_conformance(&flawed(Flaw::UnsteadyId), &[]);
}

#[test]
#[should_panic(expected = "monitor start")]
fn activity_at_monitor_start_fails_conformance() {
    adapter_conformance(&flawed(Flaw::ChattyStart), &[]);
}

#[test]
#[should_panic(expected = "a Find must name one file in an absolute folder")]
fn a_find_without_one_file_name_fails_conformance() {
    adapter_conformance(&flawed(Flaw::BadFind), &[]);
}

#[test]
#[should_panic(expected = "nothing of the agent's")]
fn a_wake_with_a_name_fails_conformance() {
    adapter_conformance(&flawed(Flaw::WakeNamesTheAgent), &[]);
}

#[test]
#[should_panic(expected = "one whole argument")]
fn a_wake_that_wraps_the_notice_fails_conformance() {
    adapter_conformance(&flawed(Flaw::WakeWrapsTheNotice), &[]);
}

#[test]
#[should_panic(expected = "not safe")]
fn a_wake_with_any_id_fails_conformance() {
    adapter_conformance(&flawed(Flaw::WakeTakesAnyId), &[]);
}

#[test]
#[should_panic(expected = "waits has no command")]
fn a_wake_of_an_agent_that_waits_fails_conformance() {
    adapter_conformance(&flawed(Flaw::WakesAWaiter), &[]);
}

#[test]
#[should_panic(expected = "nothing of an agent's")]
fn a_setup_with_a_name_fails_conformance() {
    adapter_conformance(&flawed(Flaw::SetupNamesTheAgent), &[]);
}

#[test]
#[should_panic(expected = "must be left alone")]
fn a_setup_that_takes_every_entry_fails_conformance() {
    adapter_conformance(&flawed(Flaw::TakesEveryEntry), &[]);
}

#[test]
#[should_panic(expected = "must be left alone")]
fn a_setup_that_takes_a_failed_check_for_none_fails_conformance() {
    adapter_conformance(&flawed(Flaw::TakesAFailureForNone), &[]);
}

#[test]
#[should_panic(expected = "must not be on it")]
fn a_restart_with_any_id_fails_conformance() {
    adapter_conformance(&flawed(Flaw::RestartTakesAnyId), &[]);
}

#[test]
#[should_panic(expected = "removing twice must change nothing")]
fn a_removal_that_leaves_a_part_fails_conformance() {
    adapter_conformance(&flawed(Flaw::RemovesHalf), &[]);
}

/// Asks to read [`AskAgain::PATH`] as it starts and again on every answer to that read,
/// counting the answers.
struct AskAgain(Arc<AtomicU32>);

impl AskAgain {
    const PATH: &str = "/state/r";

    fn read() -> AgentOutput {
        AgentOutput::Read {
            path: Self::PATH.into(),
            max_bytes: 1024,
        }
    }
}

impl AgentMonitor for AskAgain {
    fn handle(&mut self, input: AgentInput) -> Vec<AgentOutput> {
        match input {
            AgentInput::FileRead { path, .. } if path == Self::PATH => {
                self.0.fetch_add(1, Ordering::Relaxed);
                vec![Self::read()]
            }
            _ => Vec::new(),
        }
    }
}

impl AgentAdapter for AskAgain {
    fn id(&self) -> AdapterId {
        AdapterId::generic()
    }
    fn display_name(&self) -> String {
        "Ask again".into()
    }
    fn detect(&self, _: &DetectContext) -> Detection {
        Detection::No
    }
    fn monitor(&self, _: MonitorContext) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        (Box::new(AskAgain(Arc::clone(&self.0))), vec![Self::read()])
    }
}

#[test]
fn a_monitor_that_asks_again_is_answered_64_times() {
    let answers = Arc::new(AtomicU32::new(0));
    adapter_conformance(&AskAgain(Arc::clone(&answers)), &[]);
    assert_eq!(answers.load(Ordering::Relaxed), 64);
}

#[test]
fn the_object_check_accepts_exactly_one_json_object_on_one_line() {
    for good in [
        &b"{}"[..],
        b" { } ",
        br#"{"a":[1,-2.5e3,0,true,false,null,{"b":"\u00e9\n\""}],"c":"\u00e9"}"#,
        "{\"\u{e9}\":1E+2}".as_bytes(),
    ] {
        assert!(
            is_one_json_object(good),
            "{}",
            String::from_utf8_lossy(good)
        );
    }
    for bad in [
        &b""[..],
        b"[]",
        b"null",
        b"\"s\"",
        b"1",
        b"{",
        b"{} {}",
        b"{}x",
        br#"{"a":}"#,
        br#"{"a":1,}"#,
        br#"{"a" 1}"#,
        br"{a:1}",
        br#"{"a":01}"#,
        br#"{"a":-}"#,
        br#"{"a":1.}"#,
        br#"{"a":"\x"}"#,
        br#"{"a":"\u12"}"#,
        b"{\"a\":\"\x01\"}",
        b"{\"a\":\"\xff\"}",
        b"{\n}",
        b"{\"a\":\"b\"}\r",
    ] {
        assert!(!is_one_json_object(bad), "{}", String::from_utf8_lossy(bad));
    }
    let deep = format!("{{\"a\":{}{}}}", "[".repeat(1000), "]".repeat(1000));
    assert!(!is_one_json_object(deep.as_bytes()), "nesting is bounded");
}

#[test]
#[should_panic(expected = "FindNested")]
fn conformance_rejects_a_relative_nested_root() {
    check_outputs(
        &[AgentOutput::FindNested {
            root: "relative".into(),
            depth: 3,
            suffix: "-x".into(),
        }],
        "monitor start",
    );
}

#[test]
fn conformance_answers_nested_requests_with_garbage() {
    let request = AgentOutput::FindNested {
        root: "/sessions".into(),
        depth: 3,
        suffix: "-x".into(),
    };
    assert!(is_request(&request));
    let answers = answer(request, &[], &[]);
    let [
        AgentInput::FoundNested {
            root,
            depth,
            suffix,
            paths,
        },
    ] = answers.as_slice()
    else {
        panic!("expected FoundNested, got {answers:?}");
    };
    assert_eq!(
        (root.as_str(), *depth, suffix.as_str()),
        ("/sessions", 3, "-x")
    );
    assert!(paths.iter().any(String::is_empty));
    assert!(
        paths.iter().any(|p| p.starts_with("/sessions/")
            && p.ends_with("-x")
            && p.matches('/').count() == 5)
    );
}
