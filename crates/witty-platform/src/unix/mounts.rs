//! The mount table of Linux: `/proc/self/mountinfo`.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{MountTable, PlatformError};

/// The table of the calling process.
const MOUNTINFO: &str = "/proc/self/mountinfo";
/// Most bytes read from the table; more is an error, never a cut (a cut table would miss mounts). A real table is
/// a few hundred kilobytes at most.
pub const MAX_MOUNT_TABLE_BYTES: u64 = 4 * 1024 * 1024;
const CONTEXT: &str = "reading the mount table";

/// The mount points in `/proc/self/mountinfo`, or in a fixture file of that layout.
#[derive(Debug, Clone)]
pub struct ProcMountTable {
    path: PathBuf,
}

impl ProcMountTable {
    /// The calling process's table, `/proc/self/mountinfo`.
    #[must_use]
    pub fn new() -> Self {
        Self::at(PathBuf::from(MOUNTINFO))
    }

    /// A table read from `path`, a file laid out as `/proc/self/mountinfo` (tests use a fixture).
    #[must_use]
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Default for ProcMountTable {
    fn default() -> Self {
        Self::new()
    }
}

impl MountTable for ProcMountTable {
    fn mount_points(&self) -> Result<Vec<String>, PlatformError> {
        let mut raw = Vec::new();
        File::open(&self.path)
            .and_then(|file| file.take(MAX_MOUNT_TABLE_BYTES + 1).read_to_end(&mut raw))
            .map_err(|source| PlatformError::io(CONTEXT, &self.path, source))?;
        if raw.len() as u64 > MAX_MOUNT_TABLE_BYTES {
            return Err(invalid(&self.path, "the table is larger than the bound"));
        }
        parse(&raw, &self.path)
    }
}

/// The mount table of this platform.
#[must_use]
pub fn mount_table() -> Arc<dyn MountTable> {
    Arc::new(ProcMountTable::new())
}

fn invalid(path: &Path, what: &'static str) -> PlatformError {
    PlatformError::io(
        CONTEXT,
        path,
        io::Error::new(io::ErrorKind::InvalidData, what),
    )
}

/// The fifth field of each line, unescaped; a point that is not UTF-8 is left out.
fn parse(raw: &[u8], path: &Path) -> Result<Vec<String>, PlatformError> {
    let mut points = Vec::new();
    for line in raw.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        let field = line
            .split(|&b| b == b' ')
            .nth(4)
            .ok_or_else(|| invalid(path, "a line has fewer than five fields"))?;
        let bytes =
            unescape(field).ok_or_else(|| invalid(path, "a bad escape in a mount point"))?;
        if bytes.first() != Some(&b'/') {
            return Err(invalid(path, "a mount point is not absolute"));
        }
        if bytes.contains(&0) {
            return Err(invalid(path, "a mount point holds a NUL"));
        }
        if let Ok(point) = String::from_utf8(bytes) {
            points.push(point);
        }
    }
    Ok(points)
}

/// Undoes the kernel's `\ooo` escapes (space, tab, newline, backslash); `None` for a `\` not followed by three
/// octal digits.
fn unescape(field: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&b, tail)) = rest.split_first() {
        if b == b'\\' {
            let digits = tail.get(..3)?;
            if !digits.iter().all(|d| (b'0'..=b'7').contains(d)) {
                return None;
            }
            let value = digits.iter().fold(0u32, |n, d| n * 8 + u32::from(d - b'0'));
            out.push(u8::try_from(value).ok()?);
            rest = &tail[3..];
        } else {
            out.push(b);
            rest = tail;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MountTable;
    use crate::conformance::mount_table_conformance;
    use std::io::Write;

    const LINE1: &str =
        "36 35 98:0 /mnt1 /mnt/parent rw,noatime master:1 - ext3 /dev/root rw,errors=continue";
    const LINE2: &str = "37 36 0:5 / /dev/shm rw shared:2 - tmpfs tmpfs rw";

    fn table(text: &[u8]) -> (tempfile::NamedTempFile, ProcMountTable) {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(text).unwrap();
        let t = ProcMountTable::at(file.path().to_path_buf());
        (file, t)
    }

    fn invalid_data(t: &ProcMountTable) -> bool {
        matches!(
            t.mount_points(),
            Err(crate::PlatformError::Io { context: "reading the mount table", source, .. })
                if source.kind() == std::io::ErrorKind::InvalidData
        )
    }

    #[test]
    fn parses_the_fifth_field_of_each_line() {
        let (_f, t) = table(format!("{LINE1}\n{LINE2}\n").as_bytes());
        assert_eq!(t.mount_points().unwrap(), ["/mnt/parent", "/dev/shm"]);
    }

    #[test]
    fn unescapes_space_tab_newline_and_backslash() {
        let (_f, t) = table(
            b"1 0 0:1 / /mnt/a\\040b\\011c rw - tmpfs t rw\n2 0 0:1 / /x\\134y rw - tmpfs t rw\n3 0 0:1 / /n\\012l rw - tmpfs t rw\n",
        );
        assert_eq!(t.mount_points().unwrap(), ["/mnt/a b\tc", "/x\\y", "/n\nl"]);
    }

    #[test]
    fn a_short_line_is_an_error_not_a_skip() {
        let (_f, t) = table(format!("{LINE1}\n1 2 3 /\n").as_bytes());
        assert!(invalid_data(&t));
    }

    #[test]
    fn a_bad_escape_is_an_error() {
        for point in ["/a\\04", "/a\\09x", "/a\\"] {
            let (_f, t) = table(format!("1 0 0:1 / {point} rw - tmpfs t rw\n").as_bytes());
            assert!(invalid_data(&t), "{point}");
        }
    }

    #[test]
    fn a_non_utf8_point_is_skipped_and_the_rest_kept() {
        let (_f, t) =
            table(b"1 0 0:1 / /bad\\377 rw - tmpfs t rw\n2 0 0:1 / /good rw - tmpfs t rw\n");
        assert_eq!(t.mount_points().unwrap(), ["/good"]);
    }

    #[test]
    fn an_oversized_table_is_an_error() {
        let line = format!("{LINE1}\n");
        let n = usize::try_from(MAX_MOUNT_TABLE_BYTES).unwrap() / line.len() + 2;
        let (_f, t) = table(line.repeat(n).as_bytes());
        assert!(invalid_data(&t));
    }

    #[test]
    fn blank_lines_are_skipped() {
        let (_f, t) = table(format!("\n{LINE1}\n\n{LINE2}\n\n").as_bytes());
        assert_eq!(t.mount_points().unwrap(), ["/mnt/parent", "/dev/shm"]);
    }

    #[test]
    fn exactly_the_bound_is_accepted_and_one_more_is_refused() {
        let line = format!("{LINE1}\n");
        let max = usize::try_from(MAX_MOUNT_TABLE_BYTES).unwrap();
        let mut text = line.repeat(max / line.len());
        // Pad the last line's final field so the text is exactly `max` bytes.
        text.truncate(text.len() - 1);
        text.push_str(&"x".repeat(max - text.len() - 1));
        text.push('\n');
        assert_eq!(text.len(), max);
        let (_f, t) = table(text.as_bytes());
        assert_eq!(t.mount_points().unwrap().len(), max / line.len());
        text.push('\n');
        let (_f, t) = table(text.as_bytes());
        assert!(invalid_data(&t));
    }

    #[test]
    fn an_octal_escape_over_a_byte_is_an_error() {
        let (_f, t) = table(b"1 0 0:1 / /a\\777 rw - tmpfs t rw\n");
        assert!(invalid_data(&t));
    }

    #[test]
    fn a_nul_point_is_an_error() {
        let (_f, t) = table(b"1 0 0:1 / /a\\000b rw - tmpfs t rw\n");
        assert!(invalid_data(&t));
    }

    #[test]
    fn a_relative_or_empty_point_is_an_error() {
        for line in [
            "1 0 0:1 / rel rw - tmpfs t rw\n",
            "1 0 0:1 /  rw - tmpfs t rw\n",
        ] {
            let (_f, t) = table(line.as_bytes());
            assert!(invalid_data(&t), "{line}");
        }
    }

    #[test]
    fn the_live_table_holds_root() {
        let t = ProcMountTable::new();
        assert!(t.mount_points().unwrap().iter().any(|p| p == "/"));
        mount_table_conformance(&t);
    }

    #[test]
    fn an_unreadable_file_is_an_io_error() {
        let t = ProcMountTable::at("/nonexistent/mountinfo".into());
        assert!(matches!(
            t.mount_points(),
            Err(crate::PlatformError::Io { .. })
        ));
    }
}
