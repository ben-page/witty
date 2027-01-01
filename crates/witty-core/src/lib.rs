//! Witty core: pure domain. Must not depend on I/O, threads, OS, GUI or serde.

mod activation_token;
mod activity;
mod agent;
mod catalog;
mod client_state;
mod closing;
mod command;
mod command_line;
mod context;
mod elsewhere;
pub mod git;
pub mod hosting;
mod ids;
mod layers;
mod layout;
mod lifecycle;
mod links;
pub mod messaging;
mod model;
mod notify;
mod pacer;
mod panic_text;
mod ports;
mod program;
mod saved;
mod session;
mod status;
mod text;
mod time;

pub use activation_token::{MAX_ACTIVATION_TOKEN, valid_activation_token};
pub use activity::{
    ActivityEntry, ActivityEntryId, ActivityLimits, ActivityLog, EntryState, MAX_COMMAND_CHARS,
    MAX_ENTRIES,
};
pub use agent::{
    ActivityEvent, ActivityKey, AdapterId, AfterSetup, AgentAdapter, AgentError, AgentEvent,
    AgentIcon, AgentInput, AgentIntegration, AgentMessaging, AgentMonitor, AgentOutput,
    AgentSessionId, AskedAgain, AskedIn, CallerId, CommandOutcome, CommandOutput,
    ConsentChoiceCore, DetectContext, Detection, ForegroundProcess, GlobalIntegration,
    IntegrationError, LaunchPlan, LaunchRequest, MAX_ADAPTER_ID, MAX_FIND_DEPTH, MAX_HOOK_PAYLOAD,
    MAX_KEY_LEN, MCP_SERVER_NAME, MESSAGE_NOTICE, MessagingChange, MessagingSettings,
    MessagingSetup, MonitorContext, ServerEntry, SetupCommands, SetupEntry,
};
pub use catalog::{
    CatalogPort, CatalogRequest, TemplateNode, WorkspaceCatalog, valid_template_shape,
};
pub use client_state::{
    ClientState, DEFAULT_SCRATCH_HEIGHT, MAX_SCRATCH_HEIGHT, MIN_SCRATCH_HEIGHT, OverviewGrouping,
    OverviewLayout, WorkspacePreferences,
};
pub use closing::ClosedBy;
pub use command::{
    CommandEvent, CommandPhase, CommandRun, CommandState, FinishedCommand, MAX_COMMAND_LEN,
    MarkKind, ShellMark, is_valid_command_text, rerun_input,
};
pub use command_line::{
    TemplateProblem, check_editor_template, editor_template_is_valid, split as split_command_line,
};
pub use context::{
    Branch, ContextAnswer, ContextChange, ContextFact, ContextFolder, ContextKey, GitContext,
    RepoId, TerminalContext,
};
pub use elsewhere::{may_run_elsewhere, runs_elsewhere};
pub use ids::{ID_LIMIT, IdGen, SessionId, TabId, TerminalId, WakeId, WindowId, WorkspaceId};
pub use layers::{PaneAction, PaneLayer, visible_tiles};
pub use layout::{
    FocusDir, Layout, MAX_SPLIT_DEPTH, MAX_SPLIT_RATIO, MIN_SPLIT_RATIO, Rect, Removal, SplitDir,
    grid_dims,
};
pub use lifecycle::{DEFAULT_TITLE, Effect, LATE_ID_ROOM, LaunchNode, Model, Taken, WorkspaceDest};
pub use links::{
    Base, Detected, DetectedKind, Hint, LinkTarget, MAX_QUICK_PATTERN_BYTES, MAX_QUICK_PATTERNS,
    MAX_URI_BYTES, QuickPatterns, RawLink, Refusal, detect as detect_link, host_is_remote,
    quick_select, resolve as resolve_link,
};
pub use model::{
    AgentInfo, Attention, Cwd, GitPage, GitTab, Launch, MAX_DISPLAY_NAME, MAX_GIT_TABS,
    MAX_WORKSPACE_NAME, MAX_WORKSPACE_TERMINALS, Scratch, Tab, TabContent, TerminalInfo, Workspace,
};
pub use notify::{
    MAX_NOTIFY_BODY, MAX_NOTIFY_TITLE, NotifySource, Occasion, TerminalNotification, Urgency,
};
pub use pacer::PushPacer;
pub use panic_text::{panic_message, panic_text};
pub use ports::{
    AgentSink, ClientStateStore, ConsentState, ConsentStore, ContextProvider, ContextRetry,
    ContextService, ContextSink, ContextSpawner, LayoutCodec, LayoutDecodeError, LayoutStore,
    MailboxStore, MessagingAnswer, MessagingAnswers, MessagingStore, NewerOnce, ProcessClock,
    ProcessLookup, SessionStore, StoreCause, StoreError,
};
pub use program::{
    DatabaseProvider, ForegroundCommand, Place, ProgramFact, ProgramProvider, Prompt, SshProvider,
};
pub use saved::{
    SavedAgent, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace, shell_line,
};
pub use session::{AgentSessionRef, RECENTLY_CLOSED_CAP, RecentlyClosed, SessionRecord};
pub use status::{
    MAX_RECORDS, Progress, ReportState, Status, StatusEngine, StatusInput, StatusReport,
    StatusThresholds, loudest,
};
pub use text::{truncate_bytes, truncate_chars};
pub use time::{UnixMillis, UnixSeconds};

/// The contract suites for adapter crates' tests: the one public path to them.
#[cfg(any(test, feature = "conformance"))]
pub mod conformance {
    pub use crate::agent::conformance::{adapter_conformance, monitor_conformance};
    pub use crate::ports::context_conformance::{
        context_service_conformance, silent_context_service_conformance,
    };
    pub use crate::ports::store_conformance::{
        Retention, client_state_store_conformance, consent_store_conformance,
        layout_store_conformance, mailbox_store_conformance, messaging_store_conformance,
        session_store_conformance,
    };
    pub use crate::program::conformance::program_provider_conformance;
}
