//! Claude Code's adapter with a settings write that a test can hold up.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use witty_agents::ClaudeCodeAdapter;
use witty_core::{
    AdapterId, AgentAdapter, AgentIntegration, AgentMessaging, AgentMonitor, AgentOutput,
    AgentSessionId, CallerId, CommandOutput, DetectContext, Detection, ForegroundProcess,
    IntegrationError, MessagingSettings, MessagingSetup, MonitorContext, SetupEntry,
};

use super::vendors::Gate;

/// Everything but [`is_added`](MessagingSettings::is_added) is the adapter's own.
pub(super) struct SlowSettings {
    pub(super) claude: ClaudeCodeAdapter,
    pub(super) write: Arc<Mutex<Option<Gate>>>,
    pub(super) loses: Arc<AtomicBool>,
}

impl SlowSettings {
    fn messages(&self) -> &dyn AgentMessaging {
        self.claude.messaging().unwrap()
    }

    fn its_settings(&self) -> &dyn MessagingSettings {
        self.messages().settings().unwrap()
    }
}

impl AgentAdapter for SlowSettings {
    fn id(&self) -> AdapterId {
        self.claude.id()
    }
    fn display_name(&self) -> String {
        self.claude.display_name()
    }
    fn detect(&self, cx: &DetectContext) -> Detection {
        self.claude.detect(cx)
    }
    fn process_env(&self) -> &'static [&'static str] {
        self.claude.process_env()
    }
    fn monitor(&self, cx: MonitorContext) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        self.claude.monitor(cx)
    }
    fn integration(&self) -> Option<&dyn AgentIntegration> {
        self.claude.integration()
    }
    fn messaging(&self) -> Option<&dyn AgentMessaging> {
        Some(self)
    }
    fn file_roots(&self) -> Vec<String> {
        self.claude.file_roots()
    }
}

impl AgentMessaging for SlowSettings {
    fn caller(&self) -> CallerId {
        self.messages().caller()
    }
    fn waits(&self) -> bool {
        self.messages().waits()
    }
    fn wake(
        &self,
        session: &AgentSessionId,
        process: Option<&ForegroundProcess>,
        notice: &str,
    ) -> Option<Vec<String>> {
        self.messages().wake(session, process, notice)
    }
    fn setup(&self, process: Option<&ForegroundProcess>) -> Option<MessagingSetup> {
        self.messages().setup(process)
    }
    fn setup_entry(&self, output: &CommandOutput) -> SetupEntry {
        self.messages().setup_entry(output)
    }
    fn settings(&self) -> Option<&dyn MessagingSettings> {
        Some(self)
    }
    fn restart(&self, session: Option<&AgentSessionId>) -> Vec<String> {
        self.messages().restart(session)
    }
}

impl MessagingSettings for SlowSettings {
    fn add(&self, current: Option<&[u8]>) -> Result<Vec<u8>, IntegrationError> {
        self.its_settings().add(current)
    }
    /// The last look at the file that was written.
    fn is_added(&self, current: Option<&[u8]>) -> bool {
        let is = self.its_settings().is_added(current);
        let gate = self.write.lock().unwrap().take();
        if let Some((written, go)) = gate {
            let _ = written.send("written".to_owned());
            let _ = go.recv();
        }
        is && !self.loses.load(Ordering::SeqCst)
    }
    fn users_rules(&self, current: Option<&[u8]>, known: &[String]) -> Vec<String> {
        self.its_settings().users_rules(current, known)
    }
    fn remove(&self, current: &[u8], keep: &[String]) -> Result<Vec<u8>, IntegrationError> {
        self.its_settings().remove(current, keep)
    }
}
