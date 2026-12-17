//! Where the CSV goes: a temp file beside the target, persisted onto it once the samples are written.

use std::io::{BufWriter, Write};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::Duration;

use anyhow::Context;
use witty_latency_probe::write_csv;

/// A temporary file beside `path`, so that persisting it onto `path` is a rename within one folder.
pub(super) fn csv_temp_file(path: &Path) -> anyhow::Result<tempfile::NamedTempFile> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    // 0666 before the umask, which `open` applies: the mode `File::create` gives, not the temp file's 0600.
    tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o666))
        .tempfile_in(dir)
        .with_context(|| format!("creating {}", path.display()))
}

/// Refuses a CSV path that cannot be written, before the screen-share dialog: a directory, a path that does not end
/// in a file name (`new/`), or a folder that takes no new file. It makes a temp file and drops it at once; the real
/// one is made once the signal handler is installed (`Devices::open`), so a signal during the dialog leaves nothing
/// behind. A folder can still change during the run, in which case the summary is printed and the samples are lost.
pub(super) fn check_csv_path(path: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(!path.is_dir(), "{} is a directory", path.display());
    // `file_name` ignores a trailing `/` or `/.`, but a rename onto such a path fails.
    let names_a_file = path.file_name().is_some_and(|name| {
        path.as_os_str()
            .as_encoded_bytes()
            .ends_with(name.as_encoded_bytes())
    });
    anyhow::ensure!(names_a_file, "{} does not name a file", path.display());
    csv_temp_file(path).map(drop)
}

/// Writes `samples` to `temp` and moves it onto `path`, replacing any file there.
pub(super) fn save_csv(
    mut temp: tempfile::NamedTempFile,
    path: &Path,
    samples: &[Option<Duration>],
) -> anyhow::Result<()> {
    let mut out = BufWriter::new(temp.as_file_mut());
    write_csv(&mut out, samples)
        .and_then(|()| out.flush())
        .with_context(|| format!("writing {}", path.display()))?;
    drop(out);
    temp.persist(path)
        .map_err(|e| e.error)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::time::Duration;

    use super::{csv_temp_file, save_csv};

    #[test]
    fn a_saved_csv_replaces_the_old_one_with_a_files_usual_mode() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("x.csv");
        fs::write(&path, "old")?;
        let usual = dir.path().join("usual");
        fs::File::create(&usual)?;
        let samples = [Some(Duration::from_micros(1500)), None];

        save_csv(csv_temp_file(&path)?, &path, &samples)?;

        assert_eq!(
            fs::read_to_string(&path)?,
            "sample,latency_ms\n0,1.500\n1,\n"
        );
        let mode = |p: &std::path::Path| fs::metadata(p).map(|m| m.permissions().mode());
        assert_eq!(mode(&path)?, mode(&usual)?);
        let mut names: Vec<_> = fs::read_dir(dir.path())?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<Result<_, _>>()?;
        names.sort();
        assert_eq!(names, ["usual", "x.csv"], "a temp file was left behind");
        Ok(())
    }
}
