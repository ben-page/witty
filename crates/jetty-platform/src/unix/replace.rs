//! Replacing a file whole: a temp file beside it, written and synced, then renamed over it; and the
//! sweep of the temp files a crashed save left behind.

use std::ffi::OsString;
use std::fs::{self, File, Metadata, Permissions};
use std::io::{self, Write as _};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use rustix::fs::{Gid, fchown};
use rustix::io::Errno;

use super::files::{create_new_private_file, file_change_time, file_identity, mode_bits};

/// The permission bits [`replace_file`] gives the new file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileMode {
    /// 0600, whatever the replaced file had: a file only Jetty reads.
    Private,
    /// The replaced file's permission bits, as its owner chose them; 0600 for a new file, and for
    /// anything at the path that is not a regular file (a link's own bits are never taken). With
    /// [`OnSymlink::WriteThrough`] the replaced file is the link's final target. A replaced regular
    /// file's group is kept too, so the same people can read it; when we may not give the new file
    /// that group (`EPERM`: it is not one of ours), it gets the group a new file gets.
    KeepExisting,
}

/// What [`replace_file`] does with a symlink at the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnSymlink {
    /// The new file is renamed over whatever is at the path, a link included; the link's old
    /// target is untouched.
    ReplaceLink,
    /// A link at the path (or a chain of them) is resolved, and its final target is replaced; the
    /// links stay links. A dangling link is refused (`NotFound`), so nothing is created through it.
    WriteThrough,
}

/// The choices a caller of [`replace_file`] makes, each named at the call site (there is no
/// default). The fixed guarantees are [`replace_file`]'s.
#[derive(Clone, Copy, Debug)]
pub struct ReplaceOptions {
    /// The new file's permission bits.
    pub mode: FileMode,
    /// A symlink at the path: replaced, or written through.
    pub symlink: OnSymlink,
    /// Sync the folder after the rename, so the rename itself survives a crash: for a file a person
    /// was told is saved. A folder sync that fails after a good rename is not an error (the file is
    /// correct).
    pub sync_dir: bool,
    /// Replace only if the file to be renamed over still matches this stamp (taken from the file
    /// the caller read, or [`FileStamp::absent`] when there was none); otherwise
    /// [`ReplaceError::Changed`] and nothing is renamed. With [`OnSymlink::WriteThrough`] the stamp
    /// is compared with the link's target, and a link at the path that no longer resolves to the
    /// same target is a change too. With [`OnSymlink::ReplaceLink`] it is compared with whatever is
    /// at the path itself (a link's own metadata), so a stamp taken through a link always reads as
    /// changed.
    pub unless_changed: Option<FileStamp>,
}

/// What identifies a version of a file: which file it is (device and inode), its size, and its
/// modification and status change times (the change time moves on an in-place rewrite that
/// restored the modification time), or that there was no file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    file: Option<Stamped>,
}

/// The parts of a [`FileStamp`] of a file that exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamped {
    id: (u64, u64),
    len: u64,
    modified: Option<SystemTime>,
    changed: (i64, i64),
}

impl FileStamp {
    /// The stamp of the file `meta` describes. Take it from the file read (its open handle's
    /// metadata), so the stamp and the bytes are of the same file.
    #[must_use]
    pub fn of(meta: &Metadata) -> Self {
        Self {
            file: Some(Stamped {
                id: file_identity(meta),
                len: meta.len(),
                modified: meta.modified().ok(),
                changed: file_change_time(meta),
            }),
        }
    }

    /// The stamp of no file: the caller found none, so any file there now is another program's.
    #[must_use]
    pub fn absent() -> Self {
        Self { file: None }
    }
}

/// Why [`replace_file`] did not replace the file. In every case the file at the path is as it was
/// and no temp file is left.
#[derive(Debug, thiserror::Error)]
pub enum ReplaceError {
    /// The file no longer matches [`ReplaceOptions::unless_changed`]: another program changed,
    /// replaced, deleted or created it, or swapped a symlink in. Nothing was renamed.
    #[error("the file changed since it was read; nothing was written")]
    Changed,
    /// An I/O error.
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl From<ReplaceError> for io::Error {
    /// For a caller that passes no [`ReplaceOptions::unless_changed`], so [`ReplaceError::Changed`]
    /// cannot happen: an I/O error is itself, a change is an error of kind `Other` with its message.
    fn from(e: ReplaceError) -> Self {
        match e {
            ReplaceError::Io(e) => e,
            ReplaceError::Changed => Self::other(e),
        }
    }
}

/// Replaces the file at `path` with `bytes`, whole: a reader sees the old file or the new one,
/// never part of either.
///
/// Fixed, whatever the options: the temp file is beside the file it replaces (so the rename
/// stays on one file system), named `.<file name>.<pid>.<n>.jetty-tmp` (hidden, unique per process
/// and save, and ending in neither the file's name nor its extension); it is created exclusively,
/// so a link or anything else already at its name is never followed or reused; its group (with
/// [`FileMode::KeepExisting`], the replaced file's when we may give it) and then its mode are set
/// before the first byte; it is synced (`fsync`) before the rename; and it is removed on any
/// failure. [`ReplaceOptions`] names the rest: the mode, a symlink at `path`, the folder sync and
/// the stamp check. The stamp is compared just before the rename, after the temp file is written
/// and synced, with the file to be renamed over read without following a link (with
/// [`OnSymlink::WriteThrough`], the link's resolved target).
///
/// It blocks the calling thread for the file work, two `fsync`s with `sync_dir`.
///
/// # Errors
/// [`ReplaceError::Changed`] when the stamp no longer matches; [`ReplaceError::Io`] for any I/O
/// error: `AlreadyExists` when something is at each of the temp names tried (8; a planted entry
/// is skipped, never followed or removed), `NotFound` for a missing folder or a dangling link
/// written through, and the rename's error when `path` is a folder. Nothing is replaced in
/// either case.
pub fn replace_file(
    path: &Path,
    bytes: &[u8],
    options: &ReplaceOptions,
) -> Result<(), ReplaceError> {
    replace_with(path, bytes, options, next_temp_number(), || {})
}

/// [`replace_file`] with the temp file's number `n` and a step (`after_sync`) run after the temp
/// file is written and synced, before the stamp check: the tests' seam. Production passes the
/// next number and a no-op.
fn replace_with(
    path: &Path,
    bytes: &[u8],
    options: &ReplaceOptions,
    n: u64,
    after_sync: impl FnOnce(),
) -> Result<(), ReplaceError> {
    // `Some` when a link at `path` is written through: its final target, as resolved now.
    let through_link = match options.symlink {
        OnSymlink::ReplaceLink => None,
        OnSymlink::WriteThrough => link_target(path)?,
    };
    let target = through_link.clone().unwrap_or_else(|| path.to_path_buf());
    let (mode, group) = match options.mode {
        FileMode::Private => (0o600, None),
        FileMode::KeepExisting => existing_mode(&target)?,
    };
    // `O_CREAT | O_EXCL`: anything at the temp name, a link included, fails with `EEXIST` and is
    // left alone; the next name is tried, up to `TEMP_ATTEMPTS`. From here on the temp file is
    // ours, and removed on every failure.
    let mut taken = None;
    let (tmp, file) = 'names: {
        for i in 0..TEMP_ATTEMPTS {
            let tmp = temp_path(&target, n.wrapping_add(i))?;
            match create_new_private_file(&tmp) {
                Ok(file) => break 'names (tmp, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => taken = Some(e),
                Err(e) => return Err(e.into()),
            }
        }
        let exhausted = taken.unwrap_or_else(|| io::ErrorKind::AlreadyExists.into());
        return Err(exhausted.into());
    };
    let replaced = write_temp(file, bytes, mode, group)
        .map_err(ReplaceError::Io)
        .and_then(|()| {
            after_sync();
            if let Some(stamp) = options.unless_changed {
                // A link written through must still name the same target: one retargeted (or
                // replaced, or removed) meanwhile is another program's change.
                if let Some(resolved) = &through_link
                    && link_target(path).ok().flatten().as_ref() != Some(resolved)
                {
                    return Err(ReplaceError::Changed);
                }
                if stamp_now(&target)? != stamp {
                    return Err(ReplaceError::Changed);
                }
            }
            Ok(fs::rename(&tmp, &target)?)
        });
    if replaced.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    replaced?;
    if options.sync_dir {
        // The rename is done and the file correct; a failed sync leaves only its durability across
        // a crash unconfirmed, so it is not an error.
        let _ = File::open(dir_of(&target)).and_then(|dir| dir.sync_all());
    }
    Ok(())
}

/// The next temp file number of this process.
fn next_temp_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The temp file for save `n` of `target`: `.<file name>.<pid>.<n>.jetty-tmp` in its folder.
fn temp_path(target: &Path, n: u64) -> io::Result<PathBuf> {
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path names no file"))?;
    let mut tmp = OsString::from(".");
    tmp.push(name);
    tmp.push(format!(".{}.{n}{TEMP_SUFFIX}", std::process::id()));
    Ok(target.with_file_name(tmp))
}

/// How many temp names one save tries (an entry planted at one is skipped) before it gives up.
const TEMP_ATTEMPTS: u64 = 8;

/// The end of every temp file's name.
const TEMP_SUFFIX: &str = ".jetty-tmp";

/// The final target of a symlink at `path` (through any chain of links); `None` when `path` is not
/// a link (or nothing is there), so a write through it replaces `path` itself.
fn link_target(path: &Path) -> io::Result<Option<PathBuf>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => fs::canonicalize(path).map(Some),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The permission bits and group of the regular file at `target` (not following a link); 0600 and
/// no group when there is none.
fn existing_mode(target: &Path) -> io::Result<(u32, Option<Gid>)> {
    match fs::symlink_metadata(target) {
        Ok(m) if m.is_file() => Ok((mode_bits(&m) & 0o7777, Some(Gid::from_raw(m.gid())))),
        Ok(_) => Ok((0o600, None)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((0o600, None)),
        Err(e) => Err(e),
    }
}

/// Gives the temp file `group` when there is one (`fchown`; `EPERM`, a group not ours, keeps the
/// group it has), then sets its mode (`fchmod`, exact whatever the umask, and after the group, since
/// a change of group may clear the set-id bits), then writes and syncs it.
fn write_temp(mut file: File, bytes: &[u8], mode: u32, group: Option<Gid>) -> io::Result<()> {
    if let Some(group) = group {
        match fchown(&file, None, Some(group)) {
            Ok(()) | Err(Errno::PERM) => {}
            Err(e) => return Err(e.into()),
        }
    }
    file.set_permissions(Permissions::from_mode(mode))?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// The stamp of what is at `target` now, not following a link.
fn stamp_now(target: &Path) -> io::Result<FileStamp> {
    match fs::symlink_metadata(target) {
        Ok(m) => Ok(FileStamp::of(&m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(FileStamp::absent()),
        Err(e) => Err(e),
    }
}

/// The folder holding `file` (`.` for a bare name).
fn dir_of(file: &Path) -> &Path {
    match file.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// A temp file older than this is a leftover of a crashed save. Younger ones may be a sibling
/// process's save in flight.
const STALE_TMP_AGE: Duration = Duration::from_mins(10);

/// True for `.<base>.<digits>.<digits>.jetty-tmp`, the name [`temp_path`] produces.
fn is_temp_name(name: &str, base: &str) -> bool {
    let Some(ids) = name
        .strip_prefix('.')
        .and_then(|r| r.strip_prefix(base))
        .and_then(|r| r.strip_prefix('.'))
        .and_then(|r| r.strip_suffix(TEMP_SUFFIX))
    else {
        return false;
    };
    let mut parts = ids.split('.');
    let digits =
        |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    digits(parts.next()) && digits(parts.next()) && parts.next().is_none()
}

/// Removes the leftover temp files of crashed saves of `path`: regular files beside it named
/// `.<file name>.<digits>.<digits>.jetty-tmp` and last modified more than ten minutes before
/// `now`. Younger files (a sibling process may be mid-save), future-dated files, links and anything
/// whose metadata cannot be read are left alone. Returns how many were removed; a folder that
/// cannot be listed or a file that cannot be removed is skipped.
pub fn remove_stale_temps(path: &Path, now: SystemTime) -> usize {
    let Some(base) = path.file_name().and_then(|n| n.to_str()) else {
        return 0;
    };
    let Ok(entries) = fs::read_dir(dir_of(path)) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|n| is_temp_name(n, base))
        {
            continue;
        }
        let temp = entry.path();
        let Ok(meta) = fs::symlink_metadata(&temp) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let stale = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age > STALE_TMP_AGE);
        if stale && fs::remove_file(&temp).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_error_converts_into_io_error() {
        let e = io::Error::from(ReplaceError::Io(io::Error::from(io::ErrorKind::NotFound)));
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        let e = io::Error::from(ReplaceError::Changed);
        assert_eq!(e.kind(), io::ErrorKind::Other);
        assert_eq!(e.to_string(), ReplaceError::Changed.to_string());
    }
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use std::time::Duration;
    use std::{fs, io, thread};

    /// A state file's options: private, a link at the path replaced, no folder sync, no stamp.
    fn state() -> ReplaceOptions {
        ReplaceOptions {
            mode: FileMode::Private,
            symlink: OnSymlink::ReplaceLink,
            sync_dir: false,
            unless_changed: None,
        }
    }

    /// A file a person edits: its bits kept, the folder synced.
    fn kept(symlink: OnSymlink, unless_changed: Option<FileStamp>) -> ReplaceOptions {
        ReplaceOptions {
            mode: FileMode::KeepExisting,
            symlink,
            sync_dir: true,
            unless_changed,
        }
    }

    /// The permission bits of `path`, without following a symlink.
    fn mode_of(path: &Path) -> u32 {
        fs::symlink_metadata(path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o7777
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
    }

    fn is_link(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
    }

    /// The names in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read_dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn no_temp_in(dir: &Path) {
        let left = names(dir);
        assert!(
            !left.iter().any(|n| n.ends_with(".jetty-tmp")),
            "a temp file stayed: {left:?}"
        );
    }

    #[test]
    fn each_option_does_what_it_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let d = dir.path();

        // KeepExisting keeps a 0644 file's bits; a new file gets 0600.
        let wide = d.join("wide");
        fs::write(&wide, b"old").expect("write");
        set_mode(&wide, 0o644);
        replace_file(&wide, b"new", &kept(OnSymlink::ReplaceLink, None)).expect("replace");
        assert_eq!(fs::read(&wide).expect("read"), b"new");
        assert_eq!(mode_of(&wide), 0o644);
        let fresh = d.join("fresh");
        replace_file(&fresh, b"new", &kept(OnSymlink::ReplaceLink, None)).expect("create");
        assert_eq!(fs::read(&fresh).expect("read"), b"new");
        assert_eq!(mode_of(&fresh), 0o600);

        // Private over a 0644 file: 0600.
        let private = d.join("private");
        fs::write(&private, b"old").expect("write");
        set_mode(&private, 0o644);
        replace_file(&private, b"new", &state()).expect("replace");
        assert_eq!(fs::read(&private).expect("read"), b"new");
        assert_eq!(mode_of(&private), 0o600);

        // WriteThrough on a link to a link: the final target is replaced, with its own bits, and
        // both links stay links. The stamp is taken through the link, as the settings writer
        // stamps the file it read.
        let real = d.join("real");
        fs::write(&real, b"old").expect("write");
        set_mode(&real, 0o640);
        let inner = d.join("inner");
        symlink(&real, &inner).expect("symlink");
        let outer = d.join("outer");
        symlink(&inner, &outer).expect("symlink");
        let stamp = FileStamp::of(&fs::metadata(&outer).expect("stat"));
        replace_file(
            &outer,
            b"through",
            &kept(OnSymlink::WriteThrough, Some(stamp)),
        )
        .expect("write through");
        assert!(is_link(&outer) && is_link(&inner), "the links stay links");
        assert_eq!(fs::read(&real).expect("read"), b"through");
        assert_eq!(mode_of(&real), 0o640);

        // WriteThrough on a dangling link: refused; nothing is created through it, the link stays.
        let dangling = d.join("dangling");
        symlink(d.join("missing"), &dangling).expect("symlink");
        let err = replace_file(&dangling, b"x", &kept(OnSymlink::WriteThrough, None))
            .expect_err("a dangling link is refused");
        assert!(
            matches!(&err, ReplaceError::Io(e) if e.kind() == io::ErrorKind::NotFound),
            "{err:?}"
        );
        assert!(!d.join("missing").exists(), "nothing created through it");
        assert!(is_link(&dangling));

        // ReplaceLink: the link becomes a file of its own; its old target is untouched.
        let theirs = d.join("theirs");
        fs::write(&theirs, b"theirs").expect("write");
        set_mode(&theirs, 0o644);
        let state_link = d.join("state");
        symlink(&theirs, &state_link).expect("symlink");
        replace_file(&state_link, b"ours", &state()).expect("replace the link");
        assert!(!is_link(&state_link));
        assert_eq!(fs::read(&state_link).expect("read"), b"ours");
        assert_eq!(mode_of(&state_link), 0o600);
        assert_eq!(fs::read(&theirs).expect("read"), b"theirs");
        assert_eq!(mode_of(&theirs), 0o644);

        // KeepExisting never takes a link's own bits (0777): a link replaced is a new file, 0600.
        let wide_link = d.join("wide-link");
        symlink(&theirs, &wide_link).expect("symlink");
        replace_file(&wide_link, b"ours", &kept(OnSymlink::ReplaceLink, None)).expect("replace");
        assert_eq!(mode_of(&wide_link), 0o600);
        assert_eq!(fs::read(&theirs).expect("read"), b"theirs");

        no_temp_in(d);
    }

    #[test]
    fn a_planted_entry_at_the_temp_name_is_skipped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hints.json");
        let victim = dir.path().join("victim");
        fs::write(&victim, b"victim").expect("write");
        set_mode(&victim, 0o644);
        // A link at the first name: the write lands under the next one.
        let n = next_temp_number();
        let first = temp_path(&path, n).expect("a file name");
        symlink(&victim, &first).expect("plant");
        replace_with(&path, b"new", &state(), n, || {}).expect("the planted name is skipped");
        assert_eq!(fs::read(&path).expect("read"), b"new");
        assert_eq!(fs::read(&victim).expect("read"), b"victim");
        assert_eq!(mode_of(&victim), 0o644);
        assert!(is_link(&first), "the planted link is not ours to remove");
        fs::remove_file(&first).expect("unplant");
        // Every name tried is taken: the error, and nothing written or left of ours.
        let n = next_temp_number();
        for i in 0..TEMP_ATTEMPTS {
            symlink(&victim, temp_path(&path, n + i).expect("a file name")).expect("plant");
        }
        let err = replace_with(&path, b"newer", &state(), n, || {}).expect_err("all taken");
        assert!(
            matches!(&err, ReplaceError::Io(e) if e.kind() == io::ErrorKind::AlreadyExists),
            "{err:?}"
        );
        assert_eq!(fs::read(&path).expect("read"), b"new");
        assert_eq!(fs::read(&victim).expect("read"), b"victim");
        let left = names(dir.path());
        assert_eq!(
            left.iter().filter(|n| n.ends_with(".jetty-tmp")).count(),
            usize::try_from(TEMP_ATTEMPTS).expect("small"),
            "only the planted links: {left:?}"
        );
    }

    #[test]
    fn a_link_at_the_temp_name_is_never_written_through() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hints.json");
        fs::write(&path, b"before").expect("write");
        let ours = dir.path().join("ours");
        fs::write(&ours, b"ours").expect("write");
        set_mode(&ours, 0o644);
        for options in [state(), kept(OnSymlink::WriteThrough, None)] {
            // The temp name this save will use, planted with a link to a file of ours.
            let n = next_temp_number();
            let tmp = temp_path(&path, n).expect("a file name");
            symlink(&ours, &tmp).expect("plant");
            replace_with(&path, b"new", &options, n, || {})
                .expect("the planted name is skipped, not followed");
            assert_eq!(
                fs::read(&ours).expect("read"),
                b"ours",
                "not written through"
            );
            assert_eq!(mode_of(&ours), 0o644, "not re-moded through");
            assert!(is_link(&tmp), "the planted link is not ours to remove");
            assert_eq!(fs::read(&path).expect("read"), b"new");
            fs::write(&path, b"before").expect("reset");
            fs::remove_file(&tmp).expect("unplant");
        }
        // The next save takes a fresh name and lands.
        replace_file(&path, b"new", &state()).expect("replace");
        assert_eq!(fs::read(&path).expect("read"), b"new");
        assert_eq!(fs::read(&ours).expect("read"), b"ours");
        assert_eq!(names(dir.path()), ["hints.json", "ours"]);
    }

    /// One save of `jetty's` over `settings.json` (holding `original`, or missing) with the stamp
    /// taken before, and `change` run after the temp file is written and synced, just before the
    /// stamp check. Returns the folder, the path and the result.
    fn save_racing(
        symlink: OnSymlink,
        original: Option<&[u8]>,
        change: impl FnOnce(&Path),
    ) -> (tempfile::TempDir, PathBuf, Result<(), ReplaceError>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        let stamp = match original {
            Some(bytes) => {
                fs::write(&path, bytes).expect("write");
                FileStamp::of(&fs::metadata(&path).expect("stat"))
            }
            None => FileStamp::absent(),
        };
        let options = kept(symlink, Some(stamp));
        let result = replace_with(&path, b"jetty's", &options, next_temp_number(), || {
            change(&path);
        });
        (dir, path, result)
    }

    #[test]
    fn a_target_changed_since_the_stamp_is_refused() {
        let changed = |r: &Result<(), ReplaceError>| matches!(r, Err(ReplaceError::Changed));
        for symlink_option in [OnSymlink::WriteThrough, OnSymlink::ReplaceLink] {
            // Unchanged: the save lands, over a file and where none was.
            let (dir, path, r) = save_racing(symlink_option, Some(b"original"), |_| {});
            r.expect("an unchanged file is replaced");
            assert_eq!(fs::read(&path).expect("read"), b"jetty's");
            no_temp_in(dir.path());
            let (dir, path, r) = save_racing(symlink_option, None, |_| {});
            r.expect("a still-missing file is created");
            assert_eq!(fs::read(&path).expect("read"), b"jetty's");
            no_temp_in(dir.path());

            // Rewritten in place: same length, modification time restored (the change time moves).
            let (dir, path, r) = save_racing(symlink_option, Some(b"original"), |p| {
                thread::sleep(Duration::from_millis(20));
                let modified = fs::metadata(p).and_then(|m| m.modified()).expect("mtime");
                let mut f = fs::OpenOptions::new().write(true).open(p).expect("open");
                io::Write::write_all(&mut f, b"THEIRS!!").expect("rewrite");
                f.set_modified(modified).expect("restore mtime");
            });
            assert!(changed(&r), "in place: {r:?}");
            assert_eq!(fs::read(&path).expect("read"), b"THEIRS!!");
            no_temp_in(dir.path());

            // Replaced by a rename.
            let (dir, path, r) = save_racing(symlink_option, Some(b"original"), |p| {
                let other = p.with_file_name("other");
                fs::write(&other, b"theirs").expect("write");
                fs::rename(&other, p).expect("rename");
            });
            assert!(changed(&r), "renamed over: {r:?}");
            assert_eq!(fs::read(&path).expect("read"), b"theirs");
            no_temp_in(dir.path());

            // Deleted.
            let (dir, path, r) = save_racing(symlink_option, Some(b"original"), |p| {
                fs::remove_file(p).expect("delete");
            });
            assert!(changed(&r), "deleted: {r:?}");
            assert!(!path.exists(), "the delete stands");
            no_temp_in(dir.path());

            // Created, where the stamp said absent.
            let (dir, path, r) = save_racing(symlink_option, None, |p| {
                fs::write(p, b"theirs").expect("create");
            });
            assert!(changed(&r), "created: {r:?}");
            assert_eq!(fs::read(&path).expect("read"), b"theirs");
            no_temp_in(dir.path());

            // Swapped for a symlink.
            let (dir, path, r) = save_racing(symlink_option, Some(b"original"), |p| {
                let elsewhere = p.with_file_name("elsewhere");
                fs::write(&elsewhere, b"theirs").expect("write");
                fs::remove_file(p).expect("remove");
                symlink(&elsewhere, p).expect("symlink");
            });
            assert!(changed(&r), "swapped for a link: {r:?}");
            assert!(is_link(&path), "the link stands");
            assert_eq!(fs::read(&path).expect("read"), b"theirs");
            no_temp_in(dir.path());
        }
    }

    /// One `WriteThrough` save of `jetty's` through the link `settings.json` -> `real.json` (holding
    /// `original`), stamped through the link, with `change` (given the link) run after the temp
    /// file is synced. Returns the folder, the link, its target and the result.
    fn save_through_link_racing(
        change: impl FnOnce(&Path),
    ) -> (
        tempfile::TempDir,
        PathBuf,
        PathBuf,
        Result<(), ReplaceError>,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let real = dir.path().join("real.json");
        fs::write(&real, b"original").expect("write");
        let link = dir.path().join("settings.json");
        symlink(&real, &link).expect("symlink");
        let stamp = FileStamp::of(&fs::metadata(&link).expect("stat"));
        let options = kept(OnSymlink::WriteThrough, Some(stamp));
        let result = replace_with(&link, b"jetty's", &options, next_temp_number(), || {
            change(&link);
        });
        (dir, link, real, result)
    }

    #[test]
    fn a_link_written_through_is_checked_where_it_points() {
        let changed = |r: &Result<(), ReplaceError>| matches!(r, Err(ReplaceError::Changed));

        // Unchanged: the save lands in the target and the link stays.
        let (dir, link, real, r) = save_through_link_racing(|_| {});
        r.expect("an unchanged target is replaced");
        assert!(is_link(&link));
        assert_eq!(fs::read(&real).expect("read"), b"jetty's");
        no_temp_in(dir.path());

        // Another program saves the link's target (by a rename, as an editor does).
        let (dir, link, real, r) = save_through_link_racing(|l| {
            let other = l.with_file_name("other");
            fs::write(&other, b"theirs").expect("write");
            fs::rename(&other, l.with_file_name("real.json")).expect("rename");
        });
        assert!(changed(&r), "target saved: {r:?}");
        assert!(is_link(&link));
        assert_eq!(fs::read(&real).expect("read"), b"theirs");
        no_temp_in(dir.path());

        // The link is pointed at another file: neither file gets Jetty's bytes.
        let (dir, link, real, r) = save_through_link_racing(|l| {
            let elsewhere = l.with_file_name("elsewhere.json");
            fs::write(&elsewhere, b"theirs").expect("write");
            let new_link = l.with_file_name("new-link");
            symlink(&elsewhere, &new_link).expect("symlink");
            fs::rename(&new_link, l).expect("retarget");
        });
        assert!(changed(&r), "retargeted: {r:?}");
        assert_eq!(fs::read(&real).expect("read"), b"original");
        assert_eq!(fs::read(&link).expect("read"), b"theirs");
        assert_eq!(
            fs::read_link(&link).expect("readlink"),
            dir.path().join("elsewhere.json")
        );
        no_temp_in(dir.path());

        // The link is replaced by a file of its own: the target is no longer what the path names.
        let (dir, link, real, r) = save_through_link_racing(|l| {
            fs::remove_file(l).expect("unlink");
            fs::write(l, b"theirs").expect("write");
        });
        assert!(changed(&r), "link replaced by a file: {r:?}");
        assert_eq!(fs::read(&real).expect("read"), b"original");
        assert_eq!(fs::read(&link).expect("read"), b"theirs");
        no_temp_in(dir.path());
    }

    #[test]
    fn a_failed_write_leaves_no_temp_file() {
        for options in [state(), kept(OnSymlink::WriteThrough, None)] {
            let dir = tempfile::tempdir().expect("tempdir");
            let missing = dir.path().join("no-such-folder").join("f");
            let err = replace_file(&missing, b"x", &options).expect_err("no folder");
            assert!(
                matches!(&err, ReplaceError::Io(e) if e.kind() == io::ErrorKind::NotFound),
                "{err:?}"
            );
            assert_eq!(names(dir.path()), Vec::<String>::new());

            let target = dir.path().join("target");
            fs::create_dir(&target).expect("mkdir");
            let err = replace_file(&target, b"x", &options).expect_err("a folder is no file");
            assert!(matches!(err, ReplaceError::Io(_)), "{err:?}");
            assert_eq!(names(dir.path()), ["target"]);
            assert_eq!(names(&target), Vec::<String>::new());
        }
    }

    #[test]
    fn each_save_gets_its_own_temp_file() {
        for name in ["client-state.json", "config.toml", "jetty.fish"] {
            let path = Path::new("/state").join(name);
            let a = temp_path(&path, next_temp_number()).expect("a file name");
            let b = temp_path(&path, next_temp_number()).expect("a file name");
            assert_ne!(a, b);
            for t in [&a, &b] {
                let file = t.file_name().and_then(|n| n.to_str()).expect("utf-8");
                assert!(file.starts_with(&format!(".{name}.")), "{file}");
                assert!(file.ends_with(".jetty-tmp"), "{file}");
                assert!(!file.ends_with(name), "{file}");
                assert_eq!(t.extension().and_then(|e| e.to_str()), Some("jetty-tmp"));
                assert!(
                    file.contains(&format!(".{}.", std::process::id())),
                    "{file}"
                );
                assert_eq!(t.parent(), path.parent());
            }
        }
    }

    #[test]
    fn overlapping_saves_each_leave_a_whole_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("client-state.json");
        let contents: Vec<String> = (0..8).map(|i| format!("{i}").repeat(64 * 1024)).collect();
        thread::scope(|s| {
            for c in &contents {
                let (path, contents) = (&path, &contents);
                s.spawn(move || {
                    for _ in 0..20 {
                        replace_file(path, c.as_bytes(), &state()).expect("replace");
                        let now = fs::read_to_string(path).expect("read");
                        assert!(contents.contains(&now), "a torn file: {} bytes", now.len());
                    }
                });
            }
        });
        let left: Vec<_> = fs::read_dir(dir.path())
            .expect("read_dir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("client-state.json")]);
    }

    fn temp_in(dir: &Path, name: &str, age: Option<Duration>) -> PathBuf {
        let p = dir.join(name);
        let f = fs::File::create(&p).expect("create");
        if let Some(age) = age {
            f.set_modified(SystemTime::now() - age).expect("set mtime");
        }
        p
    }

    #[test]
    fn stale_temp_is_removed_and_fresh_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("client-state.json");
        let old = temp_in(
            dir.path(),
            ".client-state.json.1.0.jetty-tmp",
            Some(Duration::from_mins(11)),
        );
        let fresh = temp_in(dir.path(), ".client-state.json.2.0.jetty-tmp", None);
        assert_eq!(remove_stale_temps(&path, SystemTime::now()), 1);
        assert!(!old.exists());
        assert!(fresh.exists());
    }

    #[test]
    fn future_modified_time_is_not_stale() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("client-state.json");
        let t = temp_in(dir.path(), ".client-state.json.1.0.jetty-tmp", None);
        fs::File::options()
            .write(true)
            .open(&t)
            .expect("open")
            .set_modified(SystemTime::now() + Duration::from_secs(3600))
            .expect("set mtime");
        assert_eq!(remove_stale_temps(&path, SystemTime::now()), 0);
        assert!(t.exists());
    }

    #[test]
    fn unrelated_files_are_never_removed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("client-state.json");
        let old = Some(Duration::from_secs(3600));
        let mut keep = vec![];
        for n in [
            ".client-state.json.bak",
            ".x.1.2.jetty-tmp",
            "client-state.json.1.2.jetty-tmp",
            ".client-state.json.1.jetty-tmp",
            ".client-state.json..2.jetty-tmp",
            ".client-state.json.1..jetty-tmp",
            ".client-state.json.a.2.jetty-tmp",
            ".client-state.json.+1.2.jetty-tmp",
            ".client-state.json.1.2.jetty-tmp.bak",
            ".client-state.json.1.2.3.jetty-tmp",
        ] {
            keep.push(temp_in(dir.path(), n, old));
        }
        let d = dir.path().join(".client-state.json.7.7.jetty-tmp");
        fs::create_dir(&d).expect("mkdir");
        keep.push(d);
        assert_eq!(remove_stale_temps(&path, SystemTime::now()), 0);
        for k in keep {
            assert!(k.exists(), "{}", k.display());
        }
    }

    #[test]
    fn symlink_named_like_a_temp_is_left_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("client-state.json");
        let target = temp_in(dir.path(), "target", Some(Duration::from_secs(3600)));
        let link = dir.path().join(".client-state.json.3.3.jetty-tmp");
        symlink(&target, &link).expect("symlink");
        assert_eq!(remove_stale_temps(&path, SystemTime::now()), 0);
        assert!(link.symlink_metadata().is_ok() && target.exists());
    }

    /// The group of `path`, without following a symlink.
    fn group_of(path: &Path) -> u32 {
        use std::os::unix::fs::MetadataExt as _;
        fs::symlink_metadata(path).expect("metadata").gid()
    }

    /// One of our supplementary groups other than our effective one, if we have any.
    fn other_group_of_ours() -> Option<u32> {
        let egid = rustix::process::getegid();
        rustix::process::getgroups()
            .ok()?
            .into_iter()
            .find(|g| *g != egid)
            .map(rustix::process::Gid::as_raw)
    }

    #[test]
    fn a_kept_file_keeps_its_group() {
        // Needs a supplementary group other than our effective one; without one, nothing to show.
        let Some(group) = other_group_of_ours() else {
            return;
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        fs::write(&path, b"old").expect("write");
        std::os::unix::fs::chown(&path, None, Some(group)).expect("chgrp");
        set_mode(&path, 0o640);
        for symlink in [OnSymlink::ReplaceLink, OnSymlink::WriteThrough] {
            replace_file(&path, b"new", &kept(symlink, None)).expect("replace");
            assert_eq!(group_of(&path), group, "{symlink:?}");
            assert_eq!(mode_of(&path), 0o640, "{symlink:?}");
            assert_eq!(fs::read(&path).expect("read"), b"new");
        }
        no_temp_in(dir.path());
    }

    #[test]
    fn a_kept_file_with_our_group_stays_so() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        fs::write(&path, b"old").expect("write");
        let before = group_of(&path);
        replace_file(&path, b"new", &kept(OnSymlink::ReplaceLink, None)).expect("replace");
        assert_eq!(group_of(&path), before);
        assert_eq!(fs::read(&path).expect("read"), b"new");
    }
}
