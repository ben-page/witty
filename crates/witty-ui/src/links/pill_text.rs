//! The pill's text, and the escaping of everything it shows: what Ctrl+click on a link will do, or why it
//! won't ([`pill_text`]), and the notices for a link that failed to open. A child of [`links`](super), which
//! holds the hover state.

use std::ops::Range;

use witty_preview::{FileFacts, FileKind};
use witty_protocol::LinkTargetView;

/// The pill's text, plain, with the byte range shown bold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PillText {
    /// Everything shown, escaped.
    pub text: String,
    /// The part shown bold (the app's name, or the URL), if any.
    pub bold: Option<Range<usize>>,
}

impl PillText {
    /// Appends `s` as shown (escaped), bold or not.
    fn push(&mut self, s: &str, bold: bool) {
        let start = self.text.len();
        push_shown(&mut self.text, s);
        if bold {
            self.bold = Some(start..self.text.len());
        }
    }
}

/// The most characters of any one piece of text (a URL, a path) the pill shows; a longer one keeps
/// its start and its end (a path's file name) around a "…".
const MAX_SHOWN_CHARS: usize = 300;

/// Whether `c` is shown as U+FFFD: a C0 or C1 control, DEL, a bidirectional mark, embedding,
/// override or isolate (which could make shown text read as something else), or a line or
/// paragraph separator.
fn hidden_char(c: char) -> bool {
    matches!(
        c,
        '\u{0}'..='\u{1f}'
            | '\u{7f}'..='\u{9f}'
            | '\u{61c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// Whether `s` holds a character the pill masks ([`hidden_char`]): it is not what it looks like,
/// and a line break in it could run what follows once pasted into a shell.
pub(crate) fn has_hidden(s: &str) -> bool {
    s.chars().any(hidden_char)
}

/// Appends `s` to `out` as the pill shows it: hidden characters ([`hidden_char`]) as U+FFFD, and at
/// most [`MAX_SHOWN_CHARS`] characters, the middle of a longer `s` elided with "…". Counts
/// characters, so a cut never splits one.
pub(crate) fn push_shown(out: &mut String, s: &str) {
    let shown = |c: char| if hidden_char(c) { '\u{fffd}' } else { c };
    let count = s.chars().count();
    if count <= MAX_SHOWN_CHARS {
        out.extend(s.chars().map(shown));
        return;
    }
    let head = (MAX_SHOWN_CHARS - 1) / 2;
    let tail = MAX_SHOWN_CHARS - 1 - head;
    out.extend(s.chars().take(head).map(shown));
    out.push('…');
    out.extend(s.chars().skip(count - tail).map(shown));
}

/// The notice for a link that failed to open: "Couldn't open {target}: {error}", both escaped and
/// shortened as the pill shows them, and a file's `home` shown as `~` (`path`: `target` is a file,
/// not an address).
#[must_use]
pub(crate) fn open_failure_notice(
    target: &str,
    path: bool,
    error: &str,
    home: Option<&str>,
) -> String {
    let shown = if path {
        crate::home_path::shorten(target, home)
    } else {
        target.into()
    };
    let mut text = String::from("Couldn't open ");
    push_shown(&mut text, &shown);
    text.push_str(": ");
    push_shown(&mut text, error);
    text
}

/// The notice for a file the desktop opener is not given (a script, a `.desktop` file or an
/// executable): "Witty won't hand {path} to the desktop", the path escaped and shortened as the pill
/// shows it. For a text file (`text`) it adds "; set [links] editor to open it": an editor may.
#[must_use]
pub(crate) fn not_for_desktop_notice(path: &str, text: bool, home: Option<&str>) -> String {
    let mut notice = String::from("Witty won't hand ");
    push_shown(&mut notice, &crate::home_path::shorten(path, home));
    notice.push_str(" to the desktop");
    if text {
        notice.push_str("; set [links] editor to open it");
    }
    notice
}

/// What opens a file a link names, as the pill says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Opener<'a> {
    /// Witty's text panel.
    Preview,
    /// The editor `plan_open` chose for a text file; it opens at the link's line.
    Editor(&'a str),
    /// The desktop's default app for a PDF, image, audio or video file.
    App(&'a str),
    /// The desktop opener: `plan_open` found no editor, the type's app is unknown, or the target is
    /// not a file. It cannot open at a line.
    Desktop,
    /// Nothing: the file is for the desktop opener, which won't get it (a script, a `.desktop` file,
    /// an executable, or a type it would not open as such). `text`: a text file, which an editor may
    /// open instead.
    NotForDesktop {
        /// It is a text file.
        text: bool,
    },
}

/// The pill for a link to `target`: what Ctrl+click will do, or why it won't.
///
/// `facts` are the worker's for a file; `opener` says what opens it. `home` is shown as `~` in
/// paths. For the desktop opener the pill reads "Open · {path}" with nothing bold; only an editor
/// is followed by a text file's line (", line {n}"). For a file the desktop won't take
/// ([`Opener::NotForDesktop`]) it reads [`not_for_desktop_notice`], with nothing bold.
#[must_use]
pub(crate) fn pill_text(
    target: &LinkTargetView,
    facts: Option<&FileFacts>,
    opener: Opener<'_>,
    home: Option<&str>,
) -> PillText {
    if let (LinkTargetView::File { path, .. }, Opener::NotForDesktop { text }) = (target, opener) {
        return PillText {
            text: not_for_desktop_notice(path, text, home),
            bold: None,
        };
    }
    let mut p = PillText::default();
    let open_with = |p: &mut PillText| match opener {
        Opener::Preview => {
            p.push("Preview in ", false);
            p.push("Witty", true);
            p.push(" · ", false);
        }
        Opener::Editor(name) | Opener::App(name) => {
            p.push("Open in ", false);
            p.push(name, true);
            p.push(" · ", false);
        }
        // `NotForDesktop` names a file, answered above.
        Opener::Desktop | Opener::NotForDesktop { .. } => p.push("Open · ", false),
    };
    match target {
        LinkTargetView::Url(url) => {
            p.push("Open ", false);
            p.push(url, true);
        }
        LinkTargetView::File { path, line, .. } => {
            let shown = crate::home_path::shorten(path, home);
            match facts.map(|f| f.kind) {
                Some(FileKind::Text) => {
                    open_with(&mut p);
                    p.push(&shown, false);
                    // Both previews and editors open at the line; the desktop opener opens the file.
                    if let (Some(n), Opener::Editor(_) | Opener::Preview) = (line, opener) {
                        p.push(&format!(", line {n}"), false);
                    }
                }
                Some(FileKind::Pdf | FileKind::Image | FileKind::Audio | FileKind::Video) => {
                    open_with(&mut p);
                    p.push(&shown, false);
                }
                Some(FileKind::Folder) => {
                    p.push("Open folder · ", false);
                    p.push(&shown, false);
                }
                // `Other`, and no facts (never hovered).
                _ => {
                    p.push(&shown, false);
                    p.push(" · Witty opens text, PDFs and media only", false);
                }
            }
        }
        LinkTargetView::RefusedScheme(scheme) => {
            p.push("Witty doesn't open ", false);
            p.push(scheme, false);
            p.push(": links", false);
        }
        LinkTargetView::RefusedHost(host) => {
            p.push("File on ", false);
            p.push(host, false);
            p.push(", not this computer", false);
        }
    }
    p
}
