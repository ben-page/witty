//! The JSON-backed [`LayoutStore`]: the saved workspace layouts (ADR-0034).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use witty_core::{
    AdapterId, AgentSessionId, GitPage, GitTab, ID_LIMIT, LayoutCodec, LayoutDecodeError,
    LayoutStore, RepoId, SavedAgent, SavedLayout, SavedPane, SavedTab, SavedTerminal,
    SavedWorkspace, SplitDir, StoreError, TabContent, TabId, TerminalId, WorkspaceId,
};

use crate::store::{MAX_PROFILE_NAME, is_valid_profile_name, keep, text_if};
use crate::versioned::{JsonFormat, VersionedJsonFile, decode, encode, no_older_version};

/// Stores the saved workspace layouts in `<dir>/layouts.json`
/// (`{"version":5,"generation":7,"workspaces":[…]}`; the shared rules of `versioned` apply: an unreadable file is moved
/// aside, and while the file is a newer build's, this one keeps its layouts in `layouts.v5.json` beside it).
pub struct JsonLayoutStore {
    file: VersionedJsonFile<LayoutFormat>,
}

impl JsonLayoutStore {
    /// A store keeping its file in `dir`.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self {
            file: VersionedJsonFile::new(dir.join(FILE_NAME)),
        }
    }
}

const FILE_NAME: &str = "layouts.json";

/// `layouts.json`, at version 6. Version 2 added each terminal's `id` (ADR-0037); version 3 added each workspace's
/// and tab's; version 4 added each workspace's `shown`; version 5 added Git tabs.
struct LayoutFormat;

impl JsonFormat for LayoutFormat {
    const VERSION: u32 = 6;
    const SAVES_BESIDE: bool = true;
    type Body = BodyDto;

    fn migrate(from: u32, body: Value) -> Result<Value, serde_json::Error> {
        match from {
            // Version 2 only added a terminal's optional `id`, which version 1 never wrote: a version 1 body is a
            // version 2 body whose terminals have no id. It is parsed as one here, so a body that is not one fails
            // as corrupt at this step.
            // Version 3 added a workspace's and a tab's optional `id`, which version 2 never wrote: the same.
            // Version 4 added a workspace's `shown`, which defaults to false: an older layout has nothing shown.
            // Version 5 preserves the original terminal representation and adds Git as a separate tab kind.
            // Version 6 adds optional per-tab pane layers.
            1..=5 => serde_json::to_value(BodyDto::deserialize(body)?),
            // Version 1 is the first: no older version exists.
            _ => Err(no_older_version(from)),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct BodyDto {
    workspaces: Vec<WorkspaceDto>,
}

#[derive(Serialize, Deserialize)]
struct WorkspaceDto {
    /// Since version 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<u64>,
    name: String,
    #[serde(default)]
    renamed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    directory: Option<String>,
    tabs: Vec<TabDto>,
    #[serde(default)]
    active_tab: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scratch: Option<TerminalDto>,
    /// Since version 4.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    shown: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LayerDto {
    Stack { group: u16, active: bool },
    Float { pinned: bool, order: u16 },
}

impl From<witty_core::PaneLayer> for LayerDto {
    fn from(l: witty_core::PaneLayer) -> Self {
        match l {
            witty_core::PaneLayer::Stack { group, active } => Self::Stack { group, active },
            witty_core::PaneLayer::Float { pinned, order } => Self::Float { pinned, order },
        }
    }
}

impl From<LayerDto> for witty_core::PaneLayer {
    fn from(l: LayerDto) -> Self {
        match l {
            LayerDto::Stack { group, active } => Self::Stack { group, active },
            LayerDto::Float { pinned, order } => Self::Float { pinned, order },
        }
    }
}

#[derive(Serialize, Deserialize)]
struct TabDto {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    layers: Vec<(usize, LayerDto)>,
    /// Since version 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<u64>,
    #[serde(flatten)]
    content: TabDtoContent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_title: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum TabDtoContent {
    Terminals {
        tree: PaneDto,
        #[serde(default)]
        focused: usize,
    },
    Git {
        git: GitDto,
    },
}

#[derive(Serialize, Deserialize)]
struct GitDto {
    folder: Option<String>,
    page: GitPageDto,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum GitPageDto {
    Auto,
    Changes,
    History,
    Browser,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PaneDto {
    Leaf(TerminalDto),
    Split {
        dir: DirDto,
        ratio: f32,
        a: Box<PaneDto>,
        b: Box<PaneDto>,
    },
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum DirDto {
    Right,
    Down,
}

#[derive(Serialize, Deserialize)]
struct TerminalDto {
    /// Since version 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    command: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<AgentDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    running: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct AgentDto {
    adapter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<String>,
}

impl From<&SavedWorkspace> for WorkspaceDto {
    fn from(w: &SavedWorkspace) -> Self {
        Self {
            id: w.id.map(WorkspaceId::get),
            name: w.name.clone(),
            renamed: w.renamed,
            directory: w.directory.clone(),
            repo: w.repo.as_ref().map(|r| r.as_str().to_owned()),
            tabs: w.tabs.iter().map(TabDto::from).collect(),
            active_tab: w.active_tab,
            scratch: w.scratch.as_ref().map(TerminalDto::from),
            shown: w.shown,
        }
    }
}

impl From<&SavedTab> for TabDto {
    fn from(t: &SavedTab) -> Self {
        Self {
            layers: t
                .layers
                .iter()
                .map(|(index, l)| (*index, (*l).into()))
                .collect(),
            id: t.id.map(TabId::get),
            content: match &t.content {
                TabContent::Terminals { layout, focused } => TabDtoContent::Terminals {
                    tree: PaneDto::from(layout),
                    focused: *focused,
                },
                TabContent::Git(g) => TabDtoContent::Git {
                    git: GitDto {
                        folder: g.folder.clone(),
                        page: match g.page {
                            GitPage::Auto => GitPageDto::Auto,
                            GitPage::Changes => GitPageDto::Changes,
                            GitPage::History => GitPageDto::History,
                            GitPage::Browser => GitPageDto::Browser,
                        },
                    },
                },
            },
            custom_title: t.custom_title.clone(),
        }
    }
}

impl From<&SavedPane> for PaneDto {
    fn from(p: &SavedPane) -> Self {
        match p {
            SavedPane::Leaf(t) => Self::Leaf(TerminalDto::from(t)),
            SavedPane::Split { dir, ratio, a, b } => Self::Split {
                dir: match dir {
                    SplitDir::Right => DirDto::Right,
                    SplitDir::Down => DirDto::Down,
                },
                // JSON has no NaN or infinity: a ratio the model never holds is saved as an even split.
                ratio: if ratio.is_finite() { *ratio } else { 0.5 },
                a: Box::new(Self::from(a.as_ref())),
                b: Box::new(Self::from(b.as_ref())),
            },
        }
    }
}

impl From<&SavedTerminal> for TerminalDto {
    fn from(t: &SavedTerminal) -> Self {
        Self {
            id: t.id.map(TerminalId::get),
            cwd: t.cwd.clone(),
            title: t.title.clone(),
            profile: t.profile.clone(),
            command: t.command.clone(),
            agent: t.agent.as_ref().map(|a| AgentDto {
                adapter: a.adapter.as_str().to_owned(),
                session: a.session.as_ref().map(|s| s.as_str().to_owned()),
            }),
            running: t.running.clone(),
            held: t.held.clone(),
        }
    }
}

/// A stored id as `make` builds it, unless it is one core never issues (0, or at or past `ID_LIMIT`).
fn keep_id<T>(id: Option<u64>, make: fn(u64) -> T) -> Option<T> {
    keep(
        id,
        |id| (1..ID_LIMIT).contains(&id).then(|| make(id)),
        || tracing::warn!(field = "id", "dropped a stored layout value core rejects"),
    )
}

/// `s` cut to [`MAX_PROFILE_NAME`] characters (the core display-name cap), without NULs.
fn display_text(s: &str) -> String {
    let clean: String = s.chars().filter(|c| *c != '\0').collect();
    match clean.char_indices().nth(MAX_PROFILE_NAME) {
        Some((i, _)) => clean[..i].to_owned(),
        None => clean,
    }
}

/// A loaded workspace. What core or the wire would refuse is dropped (and logged, naming the field, never its text) or
/// cut, never the terminal: an id core never issues (0, or at or past `ID_LIMIT`), a command that is not valid command text, an agent whose ids core rejects, a profile name
/// the wire refuses; titles are cut to the wire's cap.
impl From<WorkspaceDto> for SavedWorkspace {
    fn from(w: WorkspaceDto) -> Self {
        Self {
            id: keep_id(w.id, WorkspaceId::from),
            name: display_text(&w.name),
            renamed: w.renamed,
            directory: w.directory.filter(|p| {
                std::path::Path::new(p).is_absolute()
                    && p.len() <= witty_core::git::MAX_PATH
                    && !p.contains('\0')
            }),
            repo: w.repo.map(RepoId::new),
            tabs: w.tabs.into_iter().map(SavedTab::from).collect(),
            active_tab: w.active_tab,
            scratch: w.scratch.map(SavedTerminal::from),
            shown: w.shown,
        }
    }
}

impl From<TabDto> for SavedTab {
    fn from(t: TabDto) -> Self {
        Self {
            layers: t
                .layers
                .into_iter()
                .map(|(index, l)| (index, l.into()))
                .collect(),
            id: keep_id(t.id, TabId::from),
            content: match t.content {
                TabDtoContent::Terminals { tree, focused } => TabContent::Terminals {
                    layout: SavedPane::from(tree),
                    focused,
                },
                TabDtoContent::Git { git } => TabContent::Git(GitTab {
                    source: None,
                    folder: git
                        .folder
                        .filter(|s| witty_core::git::valid_folder(s))
                        .map(witty_core::git::folder_key),
                    page: match git.page {
                        GitPageDto::Auto => GitPage::Auto,
                        GitPageDto::Changes => GitPage::Changes,
                        GitPageDto::History => GitPage::History,
                        GitPageDto::Browser => GitPage::Browser,
                    },
                }),
            },
            custom_title: t.custom_title.as_deref().map(display_text),
        }
    }
}

impl From<PaneDto> for SavedPane {
    fn from(p: PaneDto) -> Self {
        match p {
            PaneDto::Leaf(t) => Self::Leaf(SavedTerminal::from(t)),
            PaneDto::Split { dir, ratio, a, b } => Self::Split {
                dir: match dir {
                    DirDto::Right => SplitDir::Right,
                    DirDto::Down => SplitDir::Down,
                },
                ratio,
                a: Box::new(Self::from(*a)),
                b: Box::new(Self::from(*b)),
            },
        }
    }
}

impl From<TerminalDto> for SavedTerminal {
    fn from(t: TerminalDto) -> Self {
        let dropped = |field: &'static str| {
            tracing::warn!(field, "dropped a stored layout value core rejects");
        };
        let command_ok = || text_if(witty_core::is_valid_command_text);
        Self {
            id: keep_id(t.id, TerminalId::from),
            cwd: keep(t.cwd, text_if(|c| !c.contains('\0')), || dropped("cwd")),
            title: display_text(&t.title),
            profile: keep(t.profile, text_if(is_valid_profile_name), || {
                dropped("profile");
            }),
            command: keep(
                Some(t.command),
                |argv: Vec<String>| (!argv.iter().any(|a| a.contains('\0'))).then_some(argv),
                || dropped("command"),
            )
            .unwrap_or_default(),
            agent: keep(
                t.agent,
                |a| {
                    Some(SavedAgent {
                        adapter: AdapterId::new(&a.adapter).ok()?,
                        session: keep(
                            a.session,
                            |s| AgentSessionId::new(&s).ok(),
                            || {
                                dropped("agent session");
                            },
                        ),
                    })
                },
                || dropped("agent"),
            ),
            running: keep(t.running, command_ok(), || dropped("running")),
            held: keep(t.held, command_ok(), || dropped("held")),
        }
    }
}

fn layout_of(body: BodyDto) -> SavedLayout {
    SavedLayout {
        workspaces: body
            .workspaces
            .into_iter()
            .map(SavedWorkspace::from)
            .collect(),
    }
}

fn body_of(layout: &SavedLayout) -> BodyDto {
    BodyDto {
        workspaces: layout.workspaces.iter().map(WorkspaceDto::from).collect(),
    }
}

/// `layout` as the bytes `layouts.json` holds (the file's current version) but for the file's generation, so a layout
/// can travel without a file.
#[must_use]
pub fn encode_layout(layout: &SavedLayout) -> Vec<u8> {
    // Cannot fail: the body is plain strings, numbers and lists, and a ratio JSON cannot hold is saved as 0.5. Were it
    // to, a test build says so; a shipped one returns no bytes, which `decode_layout` refuses as corrupt.
    let encoded = encode::<LayoutFormat>(&body_of(layout));
    debug_assert!(encoded.is_ok(), "a layout did not encode: {encoded:?}");
    encoded.unwrap_or_default()
}

/// The layout in `bytes`, written by [`encode_layout`] of this or an older version (migrated); what core or the wire
/// would refuse is dropped, as when the file loads.
///
/// # Errors
///
/// [`StoreError::Newer`] for a layout of a newer version (nothing is changed), [`StoreError::Corrupt`] for bytes that
/// are not a layout.
pub fn decode_layout(bytes: &[u8]) -> Result<SavedLayout, StoreError> {
    decode::<LayoutFormat>(bytes, "the saved layout").map(layout_of)
}

/// The [`LayoutCodec`] of `layouts.json`'s format: [`encode_layout`] and [`decode_layout`].
#[derive(Clone, Copy, Debug, Default)]
pub struct JsonLayoutCodec;

impl LayoutCodec for JsonLayoutCodec {
    fn encode(&self, layout: &SavedLayout) -> Vec<u8> {
        encode_layout(layout)
    }

    fn decode(&self, bytes: &[u8]) -> Result<SavedLayout, LayoutDecodeError> {
        decode_layout(bytes).map_err(|e| match e {
            StoreError::Newer {
                found, supported, ..
            } => LayoutDecodeError::Newer { found, supported },
            StoreError::Corrupt(why) => LayoutDecodeError::Corrupt(why),
            // Decoding touches no storage; were it ever to, the bytes are still unread.
            other @ StoreError::Io { .. } => LayoutDecodeError::Corrupt(other.to_string()),
        })
    }
}

impl LayoutStore for JsonLayoutStore {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        Ok(self
            .file
            .load()?
            .map_or_else(SavedLayout::default, layout_of))
    }

    fn save(&self, layout: &SavedLayout) -> Result<(), StoreError> {
        self.file.save(&body_of(layout))
    }
}

#[cfg(test)]
mod beside_tests;
#[cfg(test)]
mod tests;
