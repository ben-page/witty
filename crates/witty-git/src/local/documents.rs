//! Settings come only from Witty's private store. Each checkout retains its
//! own ignore and attributes files, with independent compare-before-save guards.
use super::{Preview, Problem, Success, Task};
use crate::trust::created;
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};
use witty_core::git::local::{Document, MAX_TEXT, Record, Settings, Store};
use witty_platform::{FileMode, FileStamp, OnSymlink, ReplaceOptions, replace_file};

#[derive(Default)]
pub(crate) struct Book {
    pub store: Option<Box<dyn Store>>,
    fetch: Mutex<Option<witty_core::git::local::FetchSettings>>,
    records: Mutex<Option<Vec<Record>>>,
}
impl Book {
    pub(crate) fn fetch(
        &self,
        common: &witty_core::git::Location,
        change: Option<(
            witty_core::git::remote::Preferences,
            witty_core::git::remote::Preferences,
        )>,
    ) -> Result<witty_core::git::remote::Preferences, Problem> {
        use witty_core::git::{local::FetchRecord, remote::Preferences};
        let failed = || Problem::new("Cannot access Witty’s Git fetch settings.");
        let created = created(common);
        let mut lock = self.fetch.lock().map_err(|_| failed())?;
        if lock.is_none() {
            *lock = Some(
                self.store
                    .as_ref()
                    .map(|s| s.load_fetch())
                    .transpose()
                    .map_err(|_| failed())?
                    .unwrap_or_default(),
            );
        }
        let all = lock.as_mut().ok_or_else(failed)?;
        let item = all
            .overrides
            .iter()
            .find(|r| r.common == *common && r.created == created);
        let current = Preferences {
            global: all.global,
            local: item.map_or(all.global, |r| r.options),
            custom: item.is_some(),
        };
        if !current.valid() {
            return Err(failed());
        }
        if let Some((before, after)) = change {
            if before != current || !after.valid() {
                return Err(Problem::stale());
            }
            let mut next = all.clone();
            next.global = after.global;
            next.overrides.retain(|r| r.common.path != common.path);
            if after.custom {
                next.overrides.push(FetchRecord {
                    common: common.clone(),
                    created,
                    options: after.local,
                });
            }
            if let Some(store) = &self.store {
                store.save_fetch(&next).map_err(|_| failed())?;
            }
            *all = next;
        }
        Ok(current)
    }

    pub(super) fn get(&self, task: &Task<'_>) -> Result<Option<String>, Problem> {
        self.access(task, None)
    }
    fn access(
        &self,
        task: &Task<'_>,
        change: Option<(Option<&str>, &str)>,
    ) -> Result<Option<String>, Problem> {
        let failed = || {
            Problem::new(
                "Cannot access repository settings. Check Witty’s private git-settings.json and its permissions.",
            )
        };
        let mut lock = self.records.lock().map_err(|_| failed())?;
        if lock.is_none() {
            *lock = Some(
                self.store
                    .as_ref()
                    .map(|s| s.load())
                    .transpose()
                    .map_err(|_| failed())?
                    .unwrap_or_default(),
            );
        }
        let records = lock.as_mut().ok_or_else(failed)?;
        let common = &task.id.common;
        let created = created(common);
        let body = records
            .iter()
            .find(|r| r.common == *common && r.created == created)
            .map(|r| r.body.clone());
        if let Some((before, after)) = change {
            if body.as_deref() != before {
                return Err(Problem::stale());
            }
            let mut next = records.clone();
            next.retain(|r| r.common.path != common.path);
            if !after.is_empty() {
                next.push(Record {
                    common: common.clone(),
                    created,
                    body: after.into(),
                });
            }
            if let Some(store) = &self.store {
                store.save(&next).map_err(|_| failed())?;
            }
            *records = next;
        }
        Ok(body)
    }
}

fn path(task: &Task<'_>, doc: Document) -> Result<PathBuf, Problem> {
    if task.bare {
        return Err(Problem::new("Open a worktree to edit tracked files."));
    }
    let name = match doc {
        Document::Ignore => ".gitignore",
        Document::Attributes => ".gitattributes",
        Document::Settings => return Err(Problem::invalid()),
    };
    Ok(Path::new(task.read.folder).join(name))
}
fn invalid() -> Problem {
    Problem::new(
        "Choose a regular UTF-8 file of at most 128 KiB without NUL bytes. Links are unavailable.",
    )
}
fn text(path: &Path) -> Result<(Option<String>, FileStamp), Problem> {
    let (bytes, stamp) = super::disk(path, MAX_TEXT).map_err(|_| invalid())?;
    let body = bytes
        .map(String::from_utf8)
        .transpose()
        .map_err(|_| invalid())?;
    if body.as_ref().is_some_and(|s| s.contains('\0')) {
        return Err(invalid());
    }
    Ok((body, stamp))
}
pub(super) fn read(task: &Task<'_>, doc: Document) -> Result<Option<String>, Problem> {
    if doc == Document::Settings {
        let body = task.read.git.settings.get(task)?;
        if let Some(s) = &body {
            Settings::parse(s).map_err(Problem::new)?;
        }
        return Ok(body);
    }
    Ok(text(&path(task, doc)?)?.0)
}

pub(super) fn review(
    task: &Task<'_>,
    doc: Document,
    before: Option<&str>,
    after: &str,
) -> Result<Preview, Problem> {
    if after.len() > MAX_TEXT || after.contains('\0') {
        return Err(invalid());
    }
    if read(task, doc)?.as_deref() != before {
        return Err(Problem::new(
            "The contents changed while you were editing. Copy your edits, reopen and review again.",
        ));
    }
    let description = if doc == Document::Settings {
        let settings = Settings::parse(after).map_err(Problem::new)?;
        let profile = settings
            .active
            .map_or("Git defaults", |i| &settings.profiles[i].email);
        format!(
            "Apply to all linked worktrees. New commits use {profile}. Actions run only by explicit request.\n\n{}",
            after.replace('\t', "   ")
        )
    } else {
        format!(
            "Replace {} in this checkout. Changes remain unstaged.\n\n{}",
            path(task, doc)?.display(),
            after
                .split('\n')
                .map(|s| crate::stage::label(s.as_bytes()))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    Ok(Preview {
        title: "Save repository changes".into(),
        confirm: "Save".into(),
        description,
        destructive: before.is_some(),
        ..Preview::default()
    })
}

pub(super) fn save(
    task: &Task<'_>,
    doc: Document,
    before: Option<&str>,
    after: &str,
) -> Result<Success, Problem> {
    if doc == Document::Settings {
        task.read.git.settings.access(task, Some((before, after)))?;
        return Ok(Success::new("Saved shared repository settings"));
    }
    let path = path(task, doc)?;
    let (current, stamp) = text(&path)?;
    if current.as_deref() != before {
        return Err(Problem::stale());
    }
    replace_file(
        &path,
        after.as_bytes(),
        &ReplaceOptions {
            mode: FileMode::KeepExisting,
            symlink: OnSymlink::ReplaceLink,
            sync_dir: true,
            unless_changed: Some(stamp),
        },
    )
    .map_err(|_| {
        Problem::new("The file changed or could not be saved. Check permissions and reopen it.")
    })?;
    Ok(Success::new("Saved working file"))
}
