//! The link under a position: found in one query step under the terminal's lock, resolved after the lock is
//! released, when the session writes the answer.

/// The host check `resolve_link` makes, also used here for the mark's host and by the router for the OSC 7 host.
pub(crate) use witty_core::host_is_remote;
use witty_core::{Base, DetectedKind, RawLink, resolve_link};
use witty_protocol::convert::link_target_view;
use witty_protocol::{LinkView, MAX_LINK_RANGES, Pos, PosRange};
use witty_term::{LineText, RawHit, TermState};

/// What the router knows about a terminal when it hands a link query over.
#[derive(Debug, Default)]
pub(crate) struct LinkContext {
    /// The terminal's known folder: the base of a relative path printed where no mark knew one. Read when the
    /// query is handed over, for any link; used only for a relative path.
    pub(crate) known_cwd: Option<String>,
    /// Whether the terminal's latest OSC 7 named another host.
    pub(crate) remote_cwd: bool,
    /// The terminal's foreground process; its name is read only once a link is found.
    pub(crate) foreground: Option<u32>,
    /// The server's home folder, for `~/` paths.
    pub(crate) home: Option<String>,
    /// This machine's host name, read when the query is handed over; empty when unknown, so only an empty host or
    /// `localhost` is local.
    pub(crate) local_host: String,
}

impl LinkContext {
    /// Bytes of text the context holds, for the window's queue budget.
    pub(super) fn held(&self) -> usize {
        self.known_cwd.as_ref().map_or(0, String::len)
            + self.home.as_ref().map_or(0, String::len)
            + self.local_host.len()
    }
}

/// A link found under the terminal's lock, not yet resolved.
#[derive(Debug, PartialEq)]
pub(crate) struct Found {
    hit: RawHit,
    /// The folder (host, empty for none; path) current at the nearest shell mark at or above the link.
    cwd: Option<(String, String)>,
    elsewhere: bool,
}

/// The link at `at` in `state` (one read, reusing `scratch`), with the row flag and nearest mark
/// folder only for a hit that needs them ([`needs_mark_folder`]).
pub(super) fn find(state: &TermState, at: Pos, scratch: &mut LineText) -> Option<Found> {
    let mut hit = state.link_at(at, scratch).ok().flatten()?;
    let (cwd, elsewhere) = if needs_mark_folder(&hit.raw) {
        // The window reuses the target over every returned range. Bound the work
        // before checking the other runs of the same OSC 8 id. A single wrapped
        // path can also have a remote row between two local endpoints.
        cap_ranges(&mut hit.ranges, at);
        let mut elsewhere = true;
        hit.ranges.retain(|range| {
            let remote = state.elsewhere_in(*range).unwrap_or(true);
            if range.start <= at && at <= range.end {
                elsewhere = remote;
                true
            } else {
                !remote
            }
        });
        (state.cwd_at(at).ok().flatten(), elsewhere)
    } else {
        (None, false)
    };
    Some(Found {
        hit,
        cwd,
        elsewhere,
    })
}

/// `found` resolved against the folder current where it was printed, else the terminal's known folder. Paths are
/// off for a flagged row, a remote host at the mark or in the latest OSC 7, or a foreground program that
/// reaches another machine. `None` when nothing opens or a string in the target is over
/// [`MAX_LINK_BYTES`](witty_protocol::MAX_LINK_BYTES) ([`link_target_view`]); ranges past [`MAX_LINK_RANGES`] are
/// cut, keeping the one under `at`.
pub(super) fn resolve(found: Found, at: Pos, context: &LinkContext) -> Option<LinkView> {
    let Found {
        hit,
        cwd,
        elsewhere,
    } = found;
    let (host, dir) = match &cwd {
        Some((host, path)) => (host.as_str(), Some(path.as_str())),
        None if needs_folder(&hit.raw) => ("", context.known_cwd.as_deref()),
        None => ("", None),
    };
    let remote = elsewhere
        || host_is_remote(host, &context.local_host)
        || context.remote_cwd
        || context
            .foreground
            .is_some_and(witty_platform::process_is_elsewhere);
    let base = Base { dir, remote };
    let target = resolve_link(
        &hit.raw,
        &base,
        context.home.as_deref(),
        &context.local_host,
    )?;
    let mut ranges = hit.ranges;
    cap_ranges(&mut ranges, at);
    Some(LinkView::new(ranges, link_target_view(target)?))
}

/// Whether resolving `raw` needs the folder stored at the nearest mark above it: its path for a relative path,
/// its host for any plain-text path or `file:` URL (a path printed while on another machine is not ours). A web
/// URL needs neither, so its lookup never walks the scrollback for a mark.
fn needs_mark_folder(raw: &RawLink) -> bool {
    match raw {
        RawLink::Text(DetectedKind::Path { .. }) => true,
        RawLink::Uri(uri) | RawLink::Text(DetectedKind::Url(uri)) => uri
            .get(..5)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:")),
    }
}

/// Whether resolving `raw` needs a folder at all: only a relative plain-text path does (as [`resolve_link`]
/// reads it: not `/…` or `~/…`).
fn needs_folder(raw: &RawLink) -> bool {
    matches!(raw, RawLink::Text(DetectedKind::Path { path, .. })
        if !path.starts_with('/') && !path.starts_with("~/"))
}

/// Cuts `ranges` (text order) to [`MAX_LINK_RANGES`], keeping the one holding `at`: the first 63 and it, still in
/// text order, when it is past the cap.
fn cap_ranges(ranges: &mut Vec<PosRange>, at: Pos) {
    if ranges.len() <= MAX_LINK_RANGES {
        return;
    }
    if let Some(i) = ranges
        .iter()
        .position(|r| r.start <= at && at <= r.end)
        .filter(|&i| i >= MAX_LINK_RANGES)
    {
        ranges.swap(MAX_LINK_RANGES - 1, i);
    }
    ranges.truncate(MAX_LINK_RANGES);
}

#[cfg(test)]
mod tests {
    use witty_protocol::ScreenView;

    use super::*;

    #[test]
    fn only_a_path_or_a_file_url_asks_for_the_marks_folder() {
        let path = |p: &str| {
            RawLink::Text(DetectedKind::Path {
                path: p.into(),
                line: None,
                col: None,
            })
        };
        // A web URL needs neither the folder nor the host: no walk.
        assert!(!needs_mark_folder(&RawLink::Uri(
            "https://a.example".into()
        )));
        assert!(!needs_mark_folder(&RawLink::Text(DetectedKind::Url(
            "https://a.example".into()
        ))));
        assert!(!needs_mark_folder(&RawLink::Uri("ssh://box".into())));
        // A relative path needs the folder; any path and a file URL need the host the mark knew.
        assert!(needs_mark_folder(&path("src/a.rs")));
        assert!(needs_mark_folder(&path("/etc/hosts")));
        assert!(needs_mark_folder(&path("~/a")));
        assert!(needs_mark_folder(&RawLink::Uri("file:///etc/hosts".into())));
        assert!(needs_mark_folder(&RawLink::Uri("FILE:///etc/hosts".into())));
        // Only a relative path needs a folder at all.
        assert!(needs_folder(&path("src/a.rs")));
        assert!(!needs_folder(&path("/etc/hosts")));
        assert!(!needs_folder(&path("~/a")));
        assert!(!needs_folder(&RawLink::Uri("file:///etc/hosts".into())));
    }

    #[test]
    fn the_range_under_the_pointer_survives_the_cap() {
        let range = |line: u64| {
            PosRange::new(
                Pos::new(ScreenView::Primary, line, 0),
                Pos::new(ScreenView::Primary, line, 3),
            )
        };
        let mut ranges: Vec<PosRange> = (0..70).map(range).collect();
        cap_ranges(&mut ranges, Pos::new(ScreenView::Primary, 68, 2));
        assert_eq!(ranges.len(), MAX_LINK_RANGES);
        assert_eq!(
            ranges[..MAX_LINK_RANGES - 1],
            (0..63).map(range).collect::<Vec<_>>()
        );
        assert_eq!(
            ranges[MAX_LINK_RANGES - 1],
            range(68),
            "kept, last: text order holds"
        );
        // Under the cap, or the pointer on an early run: the first 64.
        let mut ranges: Vec<PosRange> = (0..70).map(range).collect();
        cap_ranges(&mut ranges, Pos::new(ScreenView::Primary, 3, 0));
        assert_eq!(ranges, (0..64).map(range).collect::<Vec<_>>());
    }
}
