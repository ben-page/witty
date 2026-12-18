//! Well-known directories and files.

use super::process::passwd_home;
use crate::PlatformError;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

/// Application id used for directory and file names.
pub const APP_ID: &str = "witty";

/// `$XDG_RUNTIME_DIR/witty`, created with mode 0700 if missing.
///
/// There is deliberately no `/tmp` fallback: a world-writable location would
/// let other users pre-create or squat the server socket directory.
///
/// # Errors
/// Fails if `XDG_RUNTIME_DIR` is unset, or see [`runtime_dir_in`].
pub fn runtime_dir() -> Result<PathBuf, PlatformError> {
    let base = std::env::var_os("XDG_RUNTIME_DIR").ok_or(PlatformError::NoRuntimeDir)?;
    runtime_dir_in(Path::new(&base))
}

/// `base/witty`, created with mode 0700 if missing.
///
/// `base` itself must be an absolute path to an existing directory owned by this user; there is no
/// fallback to a relative path. An existing `base/witty` is refused when it is a symlink, is owned
/// by another user, or has any group/other permission bit set.
///
/// # Errors
/// [`PlatformError::UnsafeRuntimeDir`] on a refused `base` or directory, or an I/O error.
pub fn runtime_dir_in(base: &Path) -> Result<PathBuf, PlatformError> {
    check_runtime_base(base)?;
    let dir = base.join(APP_ID);
    match fs::symlink_metadata(&dir) {
        Ok(meta) => check_runtime_dir(&dir, &meta)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            create_runtime_dir(&dir)?;
        }
        Err(e) => return Err(PlatformError::io("inspect", &dir, e)),
    }
    Ok(dir)
}

/// Creates a runtime folder that was missing at the first inspection.
fn create_runtime_dir(dir: &Path) -> Result<(), PlatformError> {
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            // Another starter may have won the race. Inspect what appeared without following links.
            let meta =
                fs::symlink_metadata(dir).map_err(|e| PlatformError::io("inspect", dir, e))?;
            check_runtime_dir(dir, &meta)
        }
        Err(e) => Err(PlatformError::io("create", dir, e)),
    }
}

fn check_runtime_dir(dir: &Path, meta: &fs::Metadata) -> Result<(), PlatformError> {
    let unsafe_dir = |reason: &str| PlatformError::UnsafeRuntimeDir {
        path: dir.to_path_buf(),
        reason: reason.to_owned(),
    };
    if meta.file_type().is_symlink() {
        return Err(unsafe_dir("it is a symlink"));
    }
    if !meta.is_dir() {
        return Err(unsafe_dir("it is not a directory"));
    }
    if meta.uid() != crate::own_euid() {
        return Err(unsafe_dir("it is owned by another user"));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(unsafe_dir("group/other permission bits are set"));
    }
    Ok(())
}

/// Refuses a runtime base that is relative (or empty), missing, not a directory, owned by another
/// user, or has any group or other permission bit (XDG requires 0700). A symlinked base is
/// followed: the folder it names is the one checked.
fn check_runtime_base(base: &Path) -> Result<(), PlatformError> {
    let unsafe_base = |reason: &str| PlatformError::UnsafeRuntimeDir {
        path: base.to_path_buf(),
        reason: reason.to_owned(),
    };
    if !base.is_absolute() {
        return Err(unsafe_base("it is not an absolute path"));
    }
    let meta = match fs::metadata(base) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(unsafe_base("it does not exist"));
        }
        Err(e) => return Err(PlatformError::io("inspect", base, e)),
    };
    check_runtime_dir(base, &meta)
}

/// `$XDG_RUNTIME_DIR/witty/server.sock`.
///
/// # Errors
/// See [`runtime_dir`].
pub fn socket_path() -> Result<PathBuf, PlatformError> {
    Ok(socket_path_in(&runtime_dir()?))
}

/// `runtime_dir/server.sock`.
#[must_use]
pub fn socket_path_in(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("server.sock")
}

/// `runtime_dir/keeper.sock`: the keeper's socket (ADR-0037), where `witty-keeper` listens and `witty-server`
/// asks it to start a server.
#[must_use]
pub fn keeper_socket_in(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("keeper.sock")
}

/// `state_dir/keeper.log`: the keeper's log, which names where a start through it went wrong.
#[must_use]
pub fn keeper_log_in(state_dir: &Path) -> PathBuf {
    state_dir.join("keeper.log")
}

/// `$XDG_STATE_HOME/witty`, else `~/.local/state/witty`.
///
/// A relative `XDG_STATE_HOME` counts as unset.
///
/// # Errors
/// [`PlatformError::NoHome`] when `XDG_STATE_HOME` is unusable and there is no home folder.
pub fn state_dir() -> Result<PathBuf, PlatformError> {
    state_dir_from(
        std::env::var_os("XDG_STATE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        passwd_home,
    )
}

/// Pure form of [`state_dir`]. Empty and relative values count as unset (XDG rule); `passwd_home`
/// looks up the user database's home, and runs only when `home` is unusable.
///
/// # Errors
/// [`PlatformError::NoHome`] when the XDG value is unusable and there is no home.
pub fn state_dir_from(
    xdg_state_home: Option<&OsStr>,
    home: Option<&OsStr>,
    passwd_home: impl FnOnce() -> Option<PathBuf>,
) -> Result<PathBuf, PlatformError> {
    Ok(match absolute(xdg_state_home) {
        Some(x) => Path::new(x).join(APP_ID),
        None => home_dir_from(home, passwd_home)
            .ok_or(PlatformError::NoHome)?
            .join(".local/state")
            .join(APP_ID),
    })
}

/// `$XDG_CONFIG_HOME/witty/config.toml`, else `~/.config/witty/config.toml`.
///
/// A relative `XDG_CONFIG_HOME` counts as unset.
///
/// # Errors
/// [`PlatformError::NoHome`] when `XDG_CONFIG_HOME` is unusable and there is no home folder.
pub fn config_path() -> Result<PathBuf, PlatformError> {
    config_path_from(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        passwd_home,
    )
}

/// Pure form of [`config_path`]. Empty and relative values count as unset (XDG rule); `passwd_home`
/// looks up the user database's home, and runs only when `home` is unusable.
///
/// # Errors
/// [`PlatformError::NoHome`] when the XDG value is unusable and there is no home.
pub fn config_path_from(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
    passwd_home: impl FnOnce() -> Option<PathBuf>,
) -> Result<PathBuf, PlatformError> {
    Ok(match absolute(xdg_config_home) {
        Some(x) => Path::new(x).join(APP_ID).join("config.toml"),
        None => home_dir_from(home, passwd_home)
            .ok_or(PlatformError::NoHome)?
            .join(".config")
            .join(APP_ID)
            .join("config.toml"),
    })
}

/// The user's home folder: `$HOME` when set, not empty and absolute, else the user database's home;
/// `None` when neither is usable.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    home_dir_from(std::env::var_os("HOME").as_deref(), passwd_home)
}

/// Pure form of [`home_dir`]. An empty or relative `home` counts as unset; `passwd_home` is used
/// only when absolute.
#[must_use]
pub fn home_dir_from(
    home: Option<&OsStr>,
    passwd_home: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    absolute(home)
        .map(PathBuf::from)
        .or_else(|| passwd_home().filter(|p| p.is_absolute()))
}

/// The value when it is non-empty and an absolute path.
fn absolute(v: Option<&OsStr>) -> Option<&OsStr> {
    v.filter(|s| Path::new(s).is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A fresh runtime base with the mode XDG requires (`tempdir` creates 0755).
    fn private_base() -> tempfile::TempDir {
        tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap()
    }

    #[test]
    fn runtime_dir_created_0700() {
        let base = private_base();
        let dir = runtime_dir_in(base.path()).unwrap();
        assert_eq!(dir, base.path().join("witty"));
        let mode = fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        // Idempotent on an existing private directory.
        assert_eq!(runtime_dir_in(base.path()).unwrap(), dir);
    }

    /// The first inspection missed. Another starter creates the directory before our mkdir.
    #[test]
    fn a_concurrent_private_runtime_dir_is_accepted() {
        let base = private_base();
        let dir = runtime_dir_in(base.path()).unwrap();
        create_runtime_dir(&dir).unwrap();
    }

    #[test]
    fn a_concurrent_runtime_entry_must_still_be_private() {
        let base = private_base();
        let dir = base.path().join(APP_ID);
        let refused = |why: &str| {
            assert!(matches!(
                create_runtime_dir(&dir),
                Err(PlatformError::UnsafeRuntimeDir { path, reason }) if path == dir && reason == why
            ));
        };

        // Following this link would find a perfectly private directory.
        std::os::unix::fs::symlink(base.path(), &dir).unwrap();
        refused("it is a symlink");
        fs::remove_file(&dir).unwrap();
        fs::write(&dir, b"").unwrap();
        refused("it is not a directory");
        fs::remove_file(&dir).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o750)).unwrap();
        refused("group/other permission bits are set");
    }

    #[test]
    fn losing_the_runtime_base_preserves_the_creation_error() {
        let base = private_base();
        let dir = base.path().join(APP_ID);
        base.close().unwrap();
        assert!(matches!(
            create_runtime_dir(&dir),
            Err(PlatformError::Io { context: "create", path, source })
                if path == dir && source.kind() == io::ErrorKind::NotFound
        ));
    }

    #[test]
    fn runtime_dir_rejects_wide_permissions() {
        let base = private_base();
        let dir = base.path().join("witty");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            runtime_dir_in(base.path()),
            Err(PlatformError::UnsafeRuntimeDir { .. })
        ));
    }

    #[test]
    fn runtime_dir_rejects_symlink() {
        let base = private_base();
        let target = base.path().join("elsewhere");
        fs::create_dir(&target).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(&target, base.path().join("witty")).unwrap();
        assert!(matches!(
            runtime_dir_in(base.path()),
            Err(PlatformError::UnsafeRuntimeDir { .. })
        ));
    }

    /// `runtime_dir_in(base)` fails with `UnsafeRuntimeDir` naming `base`.
    fn refused_as_base(base: &Path) -> bool {
        matches!(
            runtime_dir_in(base),
            Err(PlatformError::UnsafeRuntimeDir { ref path, .. }) if path == base
        )
    }

    #[test]
    fn a_relative_or_empty_runtime_base_is_refused() {
        for base in [Path::new("rel/run"), Path::new("")] {
            assert!(
                refused_as_base(base),
                "{base:?} is refused as the runtime base"
            );
        }
        // Nothing was created relative to the current folder.
        assert!(!Path::new("rel").exists());
        assert!(!Path::new(APP_ID).exists());
    }

    #[test]
    fn a_runtime_base_that_is_a_file_is_refused() {
        let holder = tempfile::tempdir().unwrap();
        let file = holder.path().join("file");
        fs::write(&file, b"").unwrap();
        assert!(refused_as_base(&file));
    }

    #[test]
    fn a_missing_runtime_base_is_refused() {
        let holder = tempfile::tempdir().unwrap();
        let missing = holder.path().join("missing");
        assert!(refused_as_base(&missing));
        assert!(!missing.exists(), "a missing base is not created");
    }

    #[test]
    fn a_runtime_base_with_group_or_other_bits_is_refused() {
        for mode in [0o755, 0o750, 0o705] {
            let base = private_base();
            fs::set_permissions(base.path(), fs::Permissions::from_mode(mode)).unwrap();
            assert!(refused_as_base(base.path()), "{mode:o} is refused");
            assert!(!base.path().join(APP_ID).exists(), "nothing is created");
        }
        let base = private_base();
        assert!(runtime_dir_in(base.path()).is_ok(), "0700 is accepted");
    }

    #[test]
    fn a_runtime_base_owned_by_another_user_is_refused() {
        let base = Path::new("/");
        assert_ne!(
            fs::metadata(base).unwrap().uid(),
            crate::own_euid(),
            "needs a user who does not own /"
        );
        // The mode of / could also cause a refusal. Check why it failed.
        assert!(matches!(
            runtime_dir_in(base),
            Err(PlatformError::UnsafeRuntimeDir { path, reason })
                if path == base && reason == "it is owned by another user"
        ));
    }

    /// A passwd source with no entry.
    fn no_passwd() -> Option<PathBuf> {
        None
    }

    /// A passwd source returning `path`.
    fn passwd(path: &'static str) -> impl FnOnce() -> Option<PathBuf> {
        move || Some(PathBuf::from(path))
    }

    #[test]
    fn xdg_fallbacks() {
        let home = Some(OsStr::new("/home/u"));
        assert_eq!(
            state_dir_from(None, home, no_passwd).unwrap(),
            Path::new("/home/u/.local/state/witty")
        );
        assert_eq!(
            state_dir_from(Some(OsStr::new("/s")), home, no_passwd).unwrap(),
            Path::new("/s/witty")
        );
        assert_eq!(
            state_dir_from(Some(OsStr::new("")), home, no_passwd).unwrap(),
            Path::new("/home/u/.local/state/witty")
        );
        assert_eq!(
            config_path_from(None, home, no_passwd).unwrap(),
            Path::new("/home/u/.config/witty/config.toml")
        );
        assert_eq!(
            config_path_from(Some(OsStr::new("/c")), None, no_passwd).unwrap(),
            Path::new("/c/witty/config.toml")
        );
    }

    #[test]
    fn home_dir_from_home() {
        assert_eq!(
            home_dir_from(Some(OsStr::new("/home/u")), no_passwd),
            Some(PathBuf::from("/home/u"))
        );
        assert_eq!(home_dir_from(Some(OsStr::new("")), no_passwd), None);
        assert_eq!(home_dir_from(None, no_passwd), None);
    }

    #[test]
    fn an_unset_home_uses_the_passwd_home() {
        for home in [
            None,
            Some(OsStr::new("")),
            Some(OsStr::new(".")),
            Some(OsStr::new("rel/h")),
        ] {
            assert_eq!(
                home_dir_from(home, passwd("/home/pw")),
                Some(PathBuf::from("/home/pw"))
            );
            assert_eq!(
                state_dir_from(None, home, passwd("/home/pw")).unwrap(),
                Path::new("/home/pw/.local/state/witty")
            );
            assert_eq!(
                config_path_from(None, home, passwd("/home/pw")).unwrap(),
                Path::new("/home/pw/.config/witty/config.toml")
            );
        }
        // A usable HOME wins over the passwd home.
        assert_eq!(
            home_dir_from(Some(OsStr::new("/home/u")), passwd("/home/pw")),
            Some(PathBuf::from("/home/u"))
        );
    }

    #[test]
    fn the_passwd_home_is_looked_up_only_when_home_is_unusable() {
        use std::cell::Cell;
        let calls = Cell::new(0);
        let source = || {
            calls.set(calls.get() + 1);
            Some(PathBuf::from("/home/pw"))
        };
        let valid = Some(OsStr::new("/home/u"));
        let _ = home_dir_from(valid, source);
        let _ = state_dir_from(None, valid, source);
        let _ = config_path_from(None, valid, source);
        assert_eq!(
            calls.get(),
            0,
            "a valid HOME must not reach the user database"
        );
        for bad in [None, Some(OsStr::new("")), Some(OsStr::new("rel"))] {
            calls.set(0);
            let _ = home_dir_from(bad, source);
            assert_eq!(
                calls.get(),
                1,
                "an unusable HOME {bad:?} must look it up once"
            );
        }
        // An absolute XDG value needs no home at all.
        calls.set(0);
        let _ = state_dir_from(Some(OsStr::new("/s")), None, source);
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn relative_xdg_values_are_ignored() {
        let home = Some(OsStr::new("/home/u"));
        assert_eq!(
            config_path_from(Some(OsStr::new("cfg")), home, no_passwd).unwrap(),
            Path::new("/home/u/.config/witty/config.toml")
        );
        assert_eq!(
            state_dir_from(Some(OsStr::new("./st")), home, no_passwd).unwrap(),
            Path::new("/home/u/.local/state/witty")
        );
    }

    #[test]
    fn no_home_anywhere_is_an_error() {
        // A relative or empty passwd home is refused too.
        for pw in ["", "rel"] {
            for home in [None, Some(OsStr::new("")), Some(OsStr::new("."))] {
                assert_eq!(home_dir_from(home, passwd(pw)), None);
                assert!(matches!(
                    state_dir_from(None, home, passwd(pw)),
                    Err(PlatformError::NoHome)
                ));
                assert!(matches!(
                    config_path_from(Some(OsStr::new("cfg")), home, passwd(pw)),
                    Err(PlatformError::NoHome)
                ));
            }
        }
        assert!(matches!(
            state_dir_from(None, None, no_passwd),
            Err(PlatformError::NoHome)
        ));
    }

    #[test]
    fn a_relative_home_with_an_empty_passwd_home_is_an_error() {
        let rel = Some(OsStr::new("rel/h"));
        assert!(matches!(
            state_dir_from(None, rel, no_passwd),
            Err(PlatformError::NoHome)
        ));
        assert!(matches!(
            config_path_from(None, rel, passwd("")),
            Err(PlatformError::NoHome)
        ));
    }

    #[test]
    fn an_absolute_xdg_variable_works_with_no_home() {
        assert_eq!(
            state_dir_from(Some(OsStr::new("/s")), None, no_passwd).unwrap(),
            Path::new("/s/witty")
        );
        assert_eq!(
            config_path_from(Some(OsStr::new("/c")), None, no_passwd).unwrap(),
            Path::new("/c/witty/config.toml")
        );
    }

    #[test]
    fn only_one_xdg_variable_set_fails_the_other_path() {
        assert!(state_dir_from(Some(OsStr::new("/s")), None, no_passwd).is_ok());
        assert!(matches!(
            config_path_from(None, None, no_passwd),
            Err(PlatformError::NoHome)
        ));
        assert!(config_path_from(Some(OsStr::new("/c")), None, no_passwd).is_ok());
        assert!(matches!(
            state_dir_from(None, None, no_passwd),
            Err(PlatformError::NoHome)
        ));
    }
}
