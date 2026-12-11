//! Starting `jetty-server` when no server is running, and the error text a failed start reports.

use std::io;
use std::process::{Command, Stdio};

use jetty_platform::launch;

/// Most bytes of `jetty-server`'s stderr that a failed start reports.
const START_ERROR_MAX: usize = 512;

/// Starts the server. Normally `jetty-server` puts itself in the background
/// and returns once it answers; with `foreground` it runs as our child instead.
/// A server that did not start fails with what `jetty-server` said on stderr
/// ([`start_error_text`]), so the window can say why (#344).
pub(crate) fn start_server(foreground: bool) -> io::Result<()> {
    // `jetty-server` next to this executable if it is there, else from `PATH`.
    let exe = launch::sibling_binary(launch::SERVER_PROGRAM);
    if foreground {
        // Debug only: the child is not waited for while the window is open.
        Command::new(&exe)
            .arg("--foreground")
            .stdin(Stdio::null())
            .spawn()?;
        return Ok(());
    }
    let out = Command::new(&exe).stdin(Stdio::null()).output()?;
    let said = String::from_utf8_lossy(&out.stderr);
    if out.status.success() {
        // A warning (no log file, say): it reached our stderr before it was captured.
        if let Some(said) = start_error_text(&said) {
            tracing::warn!(stderr = %said, "jetty-server warned at start");
        }
        Ok(())
    } else {
        Err(io::Error::other(start_error_text(&said).unwrap_or_else(
            || format!("{} exited with {}", exe.display(), out.status),
        )))
    }
}

/// `stderr` on one line (each run of whitespace, line breaks included, made
/// one space; none at the ends) and cut to [`START_ERROR_MAX`] bytes on a char
/// boundary, ending in `…` when cut; `None` when it holds only whitespace.
fn start_error_text(stderr: &str) -> Option<String> {
    const CUT: char = '…';
    let text = stderr.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    if text.len() <= START_ERROR_MAX {
        return Some(text);
    }
    let end = text.floor_char_boundary(START_ERROR_MAX - CUT.len_utf8());
    Some(format!("{}{CUT}", text[..end].trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_error_is_the_trimmed_stderr_or_nothing() {
        assert_eq!(start_error_text(""), None);
        assert_eq!(start_error_text(" \n\t\n"), None);
        assert_eq!(
            start_error_text("another server uses the state folder (/s/jetty)\n").as_deref(),
            Some("another server uses the state folder (/s/jetty)")
        );
        let fits = "x".repeat(START_ERROR_MAX);
        assert_eq!(start_error_text(&fits).as_deref(), Some(fits.as_str()));
    }

    #[test]
    fn a_multi_line_start_error_is_folded_onto_one_line() {
        assert_eq!(
            start_error_text("Error: start background server\n\nCaused by:\n    no such file\n")
                .as_deref(),
            Some("Error: start background server Caused by: no such file")
        );
        assert_eq!(start_error_text("a \t\r\n b").as_deref(), Some("a b"));
    }

    #[test]
    fn a_long_start_error_is_cut_on_a_char_boundary() {
        let cut = start_error_text(&"x".repeat(START_ERROR_MAX + 1)).unwrap();
        assert!(cut.len() <= START_ERROR_MAX, "{} bytes", cut.len());
        assert!(cut.ends_with("xx…"), "{cut}");
        // Two-byte chars: some cut falls inside one.
        for pad in 0..3 {
            let text = format!("{}{}", "x".repeat(pad), "é".repeat(START_ERROR_MAX));
            let cut = start_error_text(&text).unwrap();
            assert!(cut.len() <= START_ERROR_MAX, "{} bytes", cut.len());
            assert!(cut.len() > START_ERROR_MAX - 8, "{} bytes", cut.len());
            assert!(cut.ends_with("é…"), "{cut}");
        }
    }
}
