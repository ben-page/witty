//! The consented write into an agent's settings file: its global integration, and what messages between agents need.
//!
//! Runs only after the user chose Add in the consent dialog, or turned messages off. The file is never left half
//! written: the new contents go to a temp file beside it, synced, then renamed over it.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use witty_core::{AgentIntegration, IntegrationError};
use witty_platform::{
    FileMode, FileStamp, OnSymlink, ReplaceError, ReplaceOptions, create_new_private_file,
    mode_bits, owned_by_us, replace_file,
};

use crate::files::{MAX_READ, Symlink, open_regular, read_capped, read_regular};
use crate::guard::guarded;

/// Why the integration was not written. The original file is untouched in every case but
/// [`NotVerified`](Self::NotVerified), which says what became of it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum WriteError {
    /// The settings file could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// The settings file is not a regular file or is implausibly large.
    #[error("{0} is not a settings file Witty can change")]
    NotAFile(PathBuf),
    /// The settings file belongs to another user; nothing was read or written.
    #[error("{0} belongs to another user; Witty did not change it")]
    NotOurs(PathBuf),
    /// The settings file lacks its owner's write bit (the user's own "do not touch"); nothing
    /// was read or written.
    #[error("{0} is read-only; Witty did not change it")]
    ReadOnly(PathBuf),
    /// The adapter would not extend the current contents (invalid JSON, odd shape).
    #[error(transparent)]
    Integration(#[from] IntegrationError),
    /// The adapter panicked; nothing was written.
    #[error("the adapter failed while preparing the change")]
    AdapterPanicked,
    /// The file is no longer the one Witty read (changed, replaced, deleted, created or swapped
    /// for a symlink); nothing was written.
    #[error("{0} changed while Witty prepared the change; nothing was written")]
    ChangedSinceRead(PathBuf),
    /// The backup could not be written.
    #[error("cannot back up {path}: {source}")]
    Backup {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// The new contents could not be written.
    #[error("cannot write {path}: {source}")]
    Write {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// The file read back without the integration (something else changed it meanwhile).
    #[error("{path} did not keep the change; {after}")]
    NotVerified {
        /// The file.
        path: PathBuf,
        /// What became of it.
        after: AfterFailedVerify,
    },
}

impl WriteError {
    /// Whether some of the change can be in the file all the same.
    pub(crate) fn may_have_left_it(&self) -> bool {
        use AfterFailedVerify::{LeftAsIs, Removed, RestoreFailed, Restored};
        match self {
            Self::NotVerified { after, .. } => match after {
                RestoreFailed | LeftAsIs => true,
                Restored | Removed => false,
            },
            _ => false,
        }
    }
}

/// What Witty did with a settings file that read back without the integration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum AfterFailedVerify {
    /// It still held what Witty wrote, and the original contents were put back.
    #[error("the original was restored")]
    Restored,
    /// It still held what Witty wrote, but putting the original back failed.
    #[error("the original could not be put back; its backup is beside it")]
    RestoreFailed,
    /// Witty had created it and it still held what Witty wrote: it was removed.
    #[error("the file Witty created was removed")]
    Removed,
    /// Something else wrote it meanwhile: it was left as it is.
    #[error("something else changed it meanwhile, so Witty left it as it is")]
    LeftAsIs,
}

/// How many `<file>.witty-backup-<digits>` files (any ASCII digits) stay after a good write.
const BACKUPS_KEPT: usize = 3;

/// The settings file as Witty read it.
struct Original {
    bytes: Vec<u8>,
    stamp: FileStamp,
}

/// What to do with a settings file that failed its read-back check, given whether it existed
/// before Witty wrote it, what it holds now (`None`: unreadable or gone) and what Witty wrote.
/// Only a file still holding Witty's own bytes is touched: anything else is another writer's.
fn after_failed_verify(existed: bool, now: Option<&[u8]>, written: &[u8]) -> Undo {
    match (now == Some(written), existed) {
        (false, _) => Undo::Leave,
        (true, true) => Undo::Restore,
        (true, false) => Undo::Remove,
    }
}

/// [`after_failed_verify`]'s decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Undo {
    Restore,
    Remove,
    Leave,
}

/// A change of a settings file, whose contents are `None` where it is absent.
pub(crate) trait Change {
    /// The new contents; `None` to leave the file as it is.
    fn make(&self, current: Option<&[u8]>) -> Result<Option<Vec<u8>>, IntegrationError>;
    /// Whether `current` has the change.
    fn is_made(&self, current: Option<&[u8]>) -> bool;
}

/// Adding an adapter's global integration.
struct Integrate<'a>(&'a dyn AgentIntegration);

impl Change for Integrate<'_> {
    fn make(&self, current: Option<&[u8]>) -> Result<Option<Vec<u8>>, IntegrationError> {
        self.0.apply_integration(current).map(Some)
    }

    fn is_made(&self, current: Option<&[u8]>) -> bool {
        self.0.integration_present(current)
    }
}

/// Adds `integration` to the settings file at `path`, if that is still what the user was shown: see [`change`].
///
/// # Errors
/// [`WriteError`].
pub(crate) fn apply(
    path: &Path,
    integration: &dyn AgentIntegration,
    offered: FileStamp,
) -> Result<(), WriteError> {
    change(path, &Integrate(integration), Some(offered))
}

/// Fails if [`change`] would refuse the settings file at `path` as it is now, whatever the change.
///
/// # Errors
/// [`WriteError`].
pub(crate) fn check(path: &Path, offered: FileStamp) -> Result<(), WriteError> {
    let target = resolve(path)?;
    let original = read_original(&target)?;
    if original.map_or(FileStamp::absent(), |o| o.stamp) == offered {
        Ok(())
    } else {
        Err(WriteError::ChangedSinceRead(target))
    }
}

/// Makes `change` in the settings file at `path`. With `offered` the file has to be the one of that stamp.
///
/// A symlinked file is followed and its target written (the symlink stays). The original bytes
/// go to `<target>.witty-backup-<unix seconds>` first. The new contents keep the original's mode
/// (a new file gets 0600), and are read back and checked with
/// [`Change::is_made`]. A file that already has the change is left as it is. The file is checked again just before the rename, and after a
/// good write only the newest three backups stay.
///
/// # Errors
/// [`WriteError`]. The original file is unchanged, except after a failed read-back: a file still
/// holding what Witty wrote gets its original back (or, created by Witty, is removed), and one
/// another writer changed meanwhile is left alone ([`AfterFailedVerify`]).
pub(crate) fn change(
    path: &Path,
    change: &dyn Change,
    offered: Option<FileStamp>,
) -> Result<(), WriteError> {
    let target = resolve(path)?;
    let original = read_original(&target)?;
    let read = original.as_ref().map_or(FileStamp::absent(), |o| o.stamp);
    if offered.is_some_and(|offered| read != offered) {
        return Err(WriteError::ChangedSinceRead(target));
    }
    let new = guarded("settings change", || {
        change.make(original.as_ref().map(|o| o.bytes.as_slice()))
    })
    .ok_or(WriteError::AdapterPanicked)??;
    let Some(new) = new else {
        return Ok(());
    };
    if original.as_ref().is_some_and(|o| o.bytes == new) {
        return Ok(());
    }
    // Checked before the backup, so a refused write leaves none; the check before the rename is the
    // writer's.
    still_the_one_read(&target, original.as_ref())?;
    let backup = match &original {
        Some(o) => Some(
            write_backup(&target, &o.bytes).map_err(|source| WriteError::Backup {
                path: target.clone(),
                source,
            })?,
        ),
        None => None,
    };
    // The last check is inside the writer, after the temp file is written, so only the rename is
    // unguarded.
    if original.is_none()
        && let Some(parent) = target.parent()
        && !parent.exists()
    {
        fs::create_dir(parent).map_err(|source| WriteError::Write {
            path: parent.to_owned(),
            source,
        })?;
    }
    replace(&target, &new, Some(read)).map_err(|e| match e {
        ReplaceError::Changed => WriteError::ChangedSinceRead(target.clone()),
        ReplaceError::Io(source) => WriteError::Write {
            path: target.clone(),
            source,
        },
    })?;
    let reread = read_regular(&target, Symlink::Follow).ok();
    // A panic reads as "not there", so the file is put back like any failed read-back.
    if guarded("settings change", || change.is_made(reread.as_deref())) == Some(true) {
        prune_backups(&target, backup.as_deref());
        return Ok(());
    }
    let after = match (
        after_failed_verify(original.is_some(), reread.as_deref(), &new),
        &original,
    ) {
        (Undo::Restore, Some(o)) => match replace(&target, &o.bytes, None) {
            Ok(()) => AfterFailedVerify::Restored,
            Err(e) => {
                tracing::error!(
                    path = %target.display(),
                    error = %e,
                    "could not restore the settings file; its backup is beside it"
                );
                AfterFailedVerify::RestoreFailed
            }
        },
        (Undo::Remove, _) => match fs::remove_file(&target) {
            Ok(()) => AfterFailedVerify::Removed,
            Err(e) => {
                tracing::warn!(
                    path = %target.display(),
                    error = %e,
                    "could not remove the settings file Witty created"
                );
                AfterFailedVerify::LeftAsIs
            }
        },
        _ => AfterFailedVerify::LeftAsIs,
    };
    Err(WriteError::NotVerified {
        path: target,
        after,
    })
}

/// Fails unless `target` is still what was read: absent if it was absent, otherwise the same
/// regular file (identity, size, modification and change time). A symlink swapped in is not a
/// regular file. This is the early check, before the backup; the one before the rename is the
/// writer's.
fn still_the_one_read(target: &Path, original: Option<&Original>) -> Result<(), WriteError> {
    let now = fs::symlink_metadata(target);
    let same = match (&now, original) {
        (Err(e), None) => e.kind() == io::ErrorKind::NotFound,
        (Ok(m), Some(o)) => m.is_file() && FileStamp::of(m) == o.stamp,
        _ => false,
    };
    if same {
        Ok(())
    } else {
        Err(WriteError::ChangedSinceRead(target.to_path_buf()))
    }
}

/// Deletes all but the newest [`BACKUPS_KEPT`] of `target`'s backups. Only regular files named
/// exactly `<file name>.witty-backup-<ASCII digits>` in its folder count or are touched; the
/// newest has the largest number. A failure is logged: the write itself was good.
fn prune_backups(target: &Path, own: Option<&Path>) {
    let (Some(dir), Some(name)) = (target.parent(), target.file_name().and_then(|n| n.to_str()))
    else {
        return;
    };
    let prefix = format!("{name}.witty-backup-");
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!(
                path = %dir.display(),
                error = %e,
                "could not list old settings backups"
            );
            return;
        }
    };
    let mut found: Vec<(u128, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let file_name = e.file_name();
            let digits = file_name.to_str()?.strip_prefix(&prefix)?;
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some((digits.parse().ok()?, e.path()))
        })
        .collect();
    // This write's own backup holds the original bytes: it stays whatever its number, and the
    // newest others fill the remaining places.
    found.retain(|(_, p)| Some(p.as_path()) != own);
    found.sort_unstable_by(|a, b| b.cmp(a));
    let room = BACKUPS_KEPT - usize::from(own.is_some());
    for (_, old) in found.into_iter().skip(room) {
        if let Err(e) = fs::remove_file(&old) {
            tracing::warn!(
                path = %old.display(),
                error = %e,
                "could not delete an old settings backup"
            );
        }
    }
}

/// The file to write: `path`, or its symlink's final target.
fn resolve(path: &Path) -> Result<PathBuf, WriteError> {
    let read_err = |source| WriteError::Read {
        path: path.to_path_buf(),
        source,
    };
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => fs::canonicalize(path).map_err(read_err),
        Ok(_) => Ok(path.to_path_buf()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(path.to_path_buf()),
        Err(e) => Err(read_err(e)),
    }
}

/// The target's bytes and stamp, or `None` when it does not exist. Opened once, without
/// waiting on a FIFO, and checked through that open file: another user's file, or one without
/// its owner's write bit, is refused before a byte is read or backed up.
fn read_original(target: &Path) -> Result<Option<Original>, WriteError> {
    let read_err = |source| WriteError::Read {
        path: target.to_path_buf(),
        source,
    };
    let (file, meta) = match open_regular(target, Symlink::Follow) {
        Ok(opened) => opened,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) if e.kind() == io::ErrorKind::InvalidInput => {
            return Err(WriteError::NotAFile(target.to_path_buf()));
        }
        Err(e) => return Err(read_err(e)),
    };
    if !owned_by_us(&meta) {
        return Err(WriteError::NotOurs(target.to_path_buf()));
    }
    if mode_bits(&meta) & 0o200 == 0 {
        return Err(WriteError::ReadOnly(target.to_path_buf()));
    }
    if meta.len() > MAX_READ {
        return Err(WriteError::NotAFile(target.to_path_buf()));
    }
    let bytes = read_capped(file).map_err(read_err)?;
    Ok(Some(Original {
        bytes,
        stamp: FileStamp::of(&meta),
    }))
}

/// `path` with `suffix` appended to its file name.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Writes `bytes` to a new private `<target>.witty-backup-<unix seconds>`; a name already taken
/// moves to the next second.
fn write_backup(target: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    for n in 0..100 {
        let path = with_suffix(target, &format!(".witty-backup-{}", now + n));
        let mut f = match create_new_private_file(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let written = f.write_all(bytes).and_then(|()| f.sync_all());
        if written.is_err() {
            let _ = fs::remove_file(&path);
        }
        return written.map(|()| path);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free backup name",
    ))
}

/// Replaces `target` (already resolved through any link) with `bytes`, refusing when it no longer
/// matches `unless_changed`.
fn replace(
    target: &Path,
    bytes: &[u8],
    unless_changed: Option<FileStamp>,
) -> Result<(), ReplaceError> {
    // KeepExisting: the user's settings file keeps the mode they chose (0600 when new).
    // ReplaceLink: `target` is already the link's resolved target, and a link swapped in since the
    // read is refused, not followed. sync_dir: the user was told it is saved. The stamp is the
    // file as read (None when restoring: that file is Witty's own write).
    let options = ReplaceOptions {
        mode: FileMode::KeepExisting,
        symlink: OnSymlink::ReplaceLink,
        sync_dir: true,
        unless_changed,
    };
    replace_file(target, bytes, &options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_still_holding_what_witty_wrote_is_undone() {
        let written = b"witty";
        assert_eq!(
            after_failed_verify(true, Some(written), written),
            Undo::Restore
        );
        assert_eq!(
            after_failed_verify(false, Some(written), written),
            Undo::Remove
        );
        for existed in [true, false] {
            assert_eq!(
                after_failed_verify(existed, Some(b"theirs"), written),
                Undo::Leave,
                "another writer's file is never clobbered or removed"
            );
            assert_eq!(after_failed_verify(existed, None, written), Undo::Leave);
        }
    }

    #[test]
    fn a_failed_verify_says_what_became_of_the_file() {
        let msg = |after| {
            WriteError::NotVerified {
                path: PathBuf::from("/c/settings.json"),
                after,
            }
            .to_string()
        };
        assert_eq!(
            msg(AfterFailedVerify::Restored),
            "/c/settings.json did not keep the change; the original was restored"
        );
        for after in [
            AfterFailedVerify::RestoreFailed,
            AfterFailedVerify::Removed,
            AfterFailedVerify::LeftAsIs,
        ] {
            let text = msg(after);
            assert!(!text.contains("restored"), "{text}");
            assert!(text.starts_with("/c/settings.json did not keep the change; "));
        }
        assert!(msg(AfterFailedVerify::RestoreFailed).contains("backup"));
    }

    /// The host honours one `Add` per question, so `apply` on a file that already has the
    /// integration is reached only through a race; it still changes nothing.
    #[test]
    fn apply_leaves_a_file_with_the_integration_alone() {
        use crate::{ClaudeCodeAdapter, ClaudeConfig};
        let dir = tempfile::tempdir().unwrap();
        let adapter = ClaudeCodeAdapter::new(ClaudeConfig {
            config_dir: dir.path().to_path_buf(),
            hook_command: vec!["/opt/witty/witty-server".into(), "hook".into()],
        });
        let path = dir.path().join("settings.json");
        apply(&path, &adapter, FileStamp::absent()).unwrap();
        let first = fs::read(&path).unwrap();
        apply(
            &path,
            &adapter,
            FileStamp::of(&fs::metadata(&path).unwrap()),
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), first);
        let names: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(names.len(), 1, "no backup, no temp file");
    }
}
