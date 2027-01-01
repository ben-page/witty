//! File helpers shared by the JSON stores.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use witty_core::StoreError;

/// Maps an I/O failure on `path` to a [`StoreError`], keeping the [`io::Error`] itself as the source.
pub(crate) fn io_err(action: &'static str, path: &Path, e: io::Error) -> StoreError {
    StoreError::Io {
        action,
        path: path.display().to_string(),
        source: Box::new(e),
    }
}

/// The whole seconds since the Unix epoch: the number in the name of a file moved aside.
pub(crate) fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `path` with `suffix` after its whole name.
pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The first free name for the file at `path` to be set aside under: its own, `.<kind>-` and a number, from `secs` up.
pub(crate) fn free_name(path: &Path, kind: &str, secs: u64) -> PathBuf {
    let mut secs = secs;
    loop {
        let aside = with_suffix(path, &format!(".{kind}-{secs}"));
        // A name that cannot be looked up counts as free: its use then says why it fails.
        if fs::symlink_metadata(&aside).is_err() {
            return aside;
        }
        secs = secs.wrapping_add(1);
    }
}

/// Moves an unreadable file aside so it is never silently lost.
pub(crate) fn quarantine(path: &Path, why: &str) -> StoreError {
    let aside = free_name(path, "corrupt", unix_seconds());
    match fs::rename(path, &aside) {
        Ok(()) => StoreError::Corrupt(format!("{why}; moved to {}", aside.display())),
        Err(e) => StoreError::Corrupt(format!(
            "{why}; also failed to move {} aside: {e}",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_errors_keep_their_cause() {
        use std::error::Error as _;
        let cause = io::Error::new(io::ErrorKind::PermissionDenied, "no way in");
        let err = io_err("read", Path::new("/state/client-state.json"), cause);
        assert_eq!(
            err.to_string(),
            "read /state/client-state.json: no way in",
            "one line names the action, the path and the cause"
        );
        let StoreError::Io {
            action,
            path,
            source,
        } = &err
        else {
            panic!("not an Io error: {err:?}");
        };
        assert_eq!(*action, "read");
        assert_eq!(path, "/state/client-state.json");
        assert_eq!(source.to_string(), "no way in");
        assert_eq!(
            err.source().map(ToString::to_string).as_deref(),
            Some("no way in")
        );

        let os = io_err("read", Path::new("/x"), io::Error::from_raw_os_error(13));
        let kept = os
            .source()
            .and_then(|s| s.downcast_ref::<io::Error>())
            .expect("the io::Error itself is the source");
        assert_eq!(kept.raw_os_error(), Some(13), "the OS error code survives");
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_still_names_the_file() {
        use std::os::unix::ffi::OsStrExt as _;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/state/\xff\xfe.json"));
        let cause = io::Error::from(io::ErrorKind::NotFound);
        let err = io_err("write", path, cause);
        let msg = err.to_string();
        assert!(msg.starts_with("write /state/"), "{msg}");
        assert!(msg.contains(".json: "), "{msg}");
        assert!(msg.contains("\u{FFFD}\u{FFFD}"), "{msg}");
        let StoreError::Io { path, .. } = &err else {
            panic!("not an Io error: {err:?}");
        };
        assert_eq!(path, "/state/\u{FFFD}\u{FFFD}.json");
    }
}
