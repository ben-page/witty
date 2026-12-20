use std::sync::Arc;

use serde_json::Value;
use witty_core::{AgentAdapter, CommandOutcome, ForegroundProcess, LaunchPlan};

#[derive(Clone, Copy, Debug)]
pub enum Row {
    DetectByProfile,
    DetectByProcess,
    DetectHoweverLaunched,
    DetectByHook,
    DetectByStatus,
    SessionAndTitle,
    ActivityFromFiles,
    ActivityFromHooks,
    LaunchHooks,
    GlobalHooks,
    Resume,
    FileRoots,
    BehindShell,
    BuiltinProfile,
    UserDocs,
}

#[derive(Clone, Copy)]
pub enum Mark {
    Supported,
    KnownGap(u32),
}

pub type RowFn = fn(&ParityCase) -> Result<(), String>;

pub struct ParityCase {
    pub name: &'static str,
    pub adapter: Arc<dyn AgentAdapter>,
    pub expect: Expect,
    pub mark: fn(Row) -> Mark,
}

#[derive(Default)]
pub enum ActivitySource {
    #[default]
    Files,
    HooksOnly,
}

pub type Files = Vec<(String, Vec<u8>)>;

/// The case decodes its own CLI arguments into a settings object.
pub type LaunchSettings = fn(&LaunchPlan) -> Result<Value, String>;

#[derive(Default)]
pub struct Expect {
    pub id: &'static str,
    pub display_name: &'static str,
    pub processes: Vec<ForegroundProcess>,
    pub launched: Vec<ForegroundProcess>,
    pub not_agents: Vec<ForegroundProcess>,
    pub files: Files,
    pub hooks: Vec<Vec<u8>>,
    pub session: &'static str,
    pub title: Option<&'static str>,
    pub status_report: Option<witty_core::StatusReport>,
    pub terminal_title: Option<&'static str>,
    pub activity: Vec<(String, CommandOutcome)>,
    pub activity_source: ActivitySource,
    pub transcript: Option<String>,
    pub resume: Vec<String>,
    pub settings_path: Option<String>,
    pub settings: &'static [u8],
    pub launch_settings: Option<LaunchSettings>,
    pub secrets: Vec<String>,
}
