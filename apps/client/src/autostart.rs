//! Linux desktop autostart for the ordinary detached server.

use std::io::{self, Read};
use std::{fs, path::Path};
use witty_platform::{
    FileMode, FileStamp, OnSymlink, ReplaceOptions, open_read_no_follow, owned_by_us, replace_file,
};

/// Manipulate only the exact entry this installation would create. A relocated
/// installation, an edited file and a desktop override are all left alone.
fn manage(config: &Path, server: &Path, want: Option<bool>) -> anyhow::Result<bool> {
    let base = config
        .parent()
        .filter(|p| p.ends_with("witty"))
        .and_then(Path::parent)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| anyhow::anyhow!("No desktop settings folder"))?;
    let dir = base.join("autostart");
    let path = dir.join("witty-server.desktop");
    let exe = server
        .to_str()
        .filter(|s| {
            server.is_absolute()
                && server.ends_with("witty-server")
                && !s
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '"' | '\\' | '$' | '`' | '%' | '='))
        })
        .ok_or_else(|| anyhow::anyhow!("The server path cannot be used for desktop startup"))?;
    let body = format!(
        "[Desktop Entry]\nType=Application\nName=Witty Server\nExec=\"{exe}\"\nTerminal=false\nX-Witty-Managed=true\n"
    );
    match fs::symlink_metadata(&dir) {
        Ok(m) => anyhow::ensure!(
            m.is_dir() && owned_by_us(&m),
            "Check ownership of your autostart folder"
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if want != Some(true) {
                return Ok(false);
            }
            fs::create_dir_all(&dir)?;
        }
        Err(e) => return Err(e.into()),
    }
    let current = match open_read_no_follow(&path) {
        Ok(file) => {
            let meta = file.metadata()?;
            anyhow::ensure!(
                meta.is_file() && owned_by_us(&meta),
                "Check your witty-server.desktop entry"
            );
            let mut text = Vec::new();
            file.take(body.len() as u64 + 1).read_to_end(&mut text)?;
            anyhow::ensure!(
                text == body.as_bytes(),
                "A different witty-server.desktop entry already exists"
            );
            Some(FileStamp::of(&meta))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    match (current, want) {
        (None, Some(true)) => {
            replace_file(
                &path,
                body.as_bytes(),
                &ReplaceOptions {
                    mode: FileMode::Private,
                    symlink: OnSymlink::ReplaceLink,
                    sync_dir: true,
                    unless_changed: Some(FileStamp::absent()),
                },
            )?;
            Ok(true)
        }
        (Some(stamp), Some(false)) => {
            anyhow::ensure!(
                FileStamp::of(&fs::symlink_metadata(&path)?) == stamp,
                "The login entry changed"
            );
            fs::remove_file(path)?;
            Ok(false)
        }
        _ => Ok(current.is_some()),
    }
}

/// Run one request outside the window thread. Each dialog allows only one
/// outstanding operation. Closing it discards the reply.
pub(super) fn request(config: std::path::PathBuf, want: Option<bool>) -> witty_ui::LoginReply {
    use witty_platform::launch;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let _ = std::thread::Builder::new()
        .name("witty-autostart".into())
        .spawn(move || {
            let server = launch::sibling_binary(launch::SERVER_PROGRAM);
            let _ = tx.send(manage(&config, &server, want).map_err(|e| e.to_string()));
        });
    rx
}
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_only_the_private_server_entry_changes() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("witty/config.toml");
        let path = home.path().join("autostart/witty-server.desktop");
        let server = Path::new("/opt/My Terminal/witty-server");
        let set = |want| manage(&config, server, want);
        assert!(!set(None).unwrap());
        assert!(!path.parent().unwrap().exists());
        assert!(set(Some(true)).unwrap());
        assert!(set(None).unwrap());
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\nExec=\"/opt/My Terminal/witty-server\"\n"));
        assert_eq!(
            witty_platform::mode_bits(&fs::metadata(&path).unwrap()) & 0o777,
            0o600
        );
        assert!(set(Some(true)).unwrap());
        assert!(!set(Some(false)).unwrap());
        assert!(!path.exists());
        assert!(!set(Some(false)).unwrap());
        assert!(!config.exists());
    }

    #[test]
    fn never_replaces_or_removes_modified_entries_or_links() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("witty/config.toml");
        let path = home.path().join("autostart/witty-server.desktop");
        let set = |want| manage(&config, Path::new("/opt/witty-server"), want);
        set(Some(true)).unwrap();
        let mine = fs::read_to_string(&path).unwrap() + "Hidden=true\n";
        fs::write(&path, &mine).unwrap();
        assert!(set(Some(false)).is_err());
        assert!(set(Some(true)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), mine);
        fs::rename(&path, home.path().join("backup")).unwrap();
        std::os::unix::fs::symlink(home.path().join("backup"), &path).unwrap();
        assert!(set(Some(false)).is_err());
        assert!(set(Some(true)).is_err());
        assert!(path.is_symlink());
    }

    #[test]
    fn never_injects_fields_or_uses_path_lookup() {
        let home = tempfile::tempdir().unwrap();
        for exe in [
            "witty-server",
            "/tmp/%F/witty-server",
            "/tmp/a\nExec=x/witty-server",
            "/tmp/$USER/witty-server",
        ] {
            assert!(
                manage(
                    &home.path().join("witty/config.toml"),
                    Path::new(exe),
                    Some(true)
                )
                .is_err()
            );
        }
        assert!(!home.path().join("autostart").exists());
    }
}
