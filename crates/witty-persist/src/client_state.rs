//! The JSON-backed [`ClientStateStore`].

use crate::versioned::{JsonFormat, VersionedJsonFile, no_older_version};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use witty_core::git::explore::TreeSort;
use witty_core::{ClientState, ClientStateStore, OverviewGrouping, OverviewLayout, StoreError};

const FILE_NAME: &str = "client-state.json";

/// Stores [`ClientState`] in `<dir>/client-state.json`. After a downgrade the latest
/// whole state wins. Writers share `client-state.lock` and wait up to two seconds for it.
pub struct JsonClientStateStore {
    file: VersionedJsonFile<ClientStateFormat>,
}

impl JsonClientStateStore {
    /// A store keeping its file in `dir`.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self {
            file: VersionedJsonFile::new(dir.join(FILE_NAME)),
        }
    }
}

/// `client-state.json`: `{"version":1,"scratch_height":<fraction>,"overview":{"group":"status"|"workspace",
/// "quiet_folded":<bool>,"closed_folded":<bool>},"witty_mode":<bool>}`; `overview` and `witty_mode` are absent in a
/// file written before them. Missing `tree_sort` leaves all three options off.
/// The optional `workspaces` object maps saved workspace IDs to UI preferences.
struct ClientStateFormat;

impl JsonFormat for ClientStateFormat {
    const VERSION: u32 = 1;
    const SAVES_BESIDE: bool = true;
    const COPY_SUPERSEDED: bool = true;
    type Body = BodyDto;

    fn migrate(from: u32, _body: Value) -> Result<Value, serde_json::Error> {
        // Version 1 is the first: no older version exists.
        Err(no_older_version(from))
    }
}

#[derive(Serialize, Deserialize)]
struct BodyDto {
    scratch_height: f32,
    /// Absent in a file written before it: the default layout.
    #[serde(default)]
    overview: OverviewDto,
    #[serde(default, with = "TreeSortDto")]
    tree_sort: TreeSort,
    /// Absent in a file written before it: on.
    #[serde(default = "witty_mode_on")]
    witty_mode: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    workspaces: BTreeMap<u64, WorkspaceDto>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "TreeSort")]
struct TreeSortDto {
    ignore_case: bool,
    folders_first: bool,
    reverse: bool,
}

#[derive(Serialize, Deserialize)]
struct WorkspaceDto {
    #[serde(default)]
    git_sidebar_width: Option<u16>,
}

fn witty_mode_on() -> bool {
    true
}

/// [`OverviewLayout`] on disk.
#[derive(Serialize, Deserialize)]
struct OverviewDto {
    group: GroupingDto,
    quiet_folded: bool,
    closed_folded: bool,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum GroupingDto {
    Status,
    Workspace,
}

impl Default for OverviewDto {
    fn default() -> Self {
        Self::from(OverviewLayout::default())
    }
}

impl From<OverviewLayout> for OverviewDto {
    fn from(l: OverviewLayout) -> Self {
        Self {
            group: match l.group {
                OverviewGrouping::Status => GroupingDto::Status,
                OverviewGrouping::Workspace => GroupingDto::Workspace,
            },
            quiet_folded: l.quiet_folded,
            closed_folded: l.closed_folded,
        }
    }
}

impl From<OverviewDto> for OverviewLayout {
    fn from(d: OverviewDto) -> Self {
        Self {
            group: match d.group {
                GroupingDto::Status => OverviewGrouping::Status,
                GroupingDto::Workspace => OverviewGrouping::Workspace,
            },
            quiet_folded: d.quiet_folded,
            closed_folded: d.closed_folded,
        }
    }
}

impl ClientStateStore for JsonClientStateStore {
    fn load(&self) -> Result<ClientState, StoreError> {
        Ok(self.file.load()?.map_or_else(ClientState::default, |b| {
            let mut state = ClientState::default().with_scratch_height(b.scratch_height);
            state.overview = b.overview.into();
            state.tree_sort = b.tree_sort;
            state.witty_mode = b.witty_mode;
            for (id, prefs) in b.workspaces {
                state
                    .workspaces
                    .entry(id.into())
                    .or_default()
                    .git_sidebar_width = prefs.git_sidebar_width;
            }
            state
        }))
    }

    fn save(&self, state: &ClientState) -> Result<(), StoreError> {
        // Each window owns its own store. Keep the generation scan, replacement and
        // cleanup together across processes, including when the windows run different builds.
        let dir = self.file.path().parent().unwrap_or(Path::new("."));
        witty_platform::create_private_dir_all(dir)
            .map_err(|e| crate::atomic::io_err("create", dir, e))?;
        let lock = dir.join("client-state.lock");
        let _held =
            witty_platform::lock_file(&lock, std::time::Duration::from_secs(2)).map_err(|e| {
                StoreError::Io {
                    action: "lock",
                    path: lock.display().to_string(),
                    source: Box::new(e),
                }
            })?;
        self.file.save(&BodyDto {
            scratch_height: state.scratch_height(),
            overview: state.overview.into(),
            tree_sort: state.tree_sort,
            witty_mode: state.witty_mode,
            workspaces: state
                .workspaces
                .iter()
                .map(|(id, prefs)| {
                    (
                        id.get(),
                        WorkspaceDto {
                            git_sidebar_width: prefs.git_sidebar_width,
                        },
                    )
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests;
