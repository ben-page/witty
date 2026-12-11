//! The link under a position: found in one query step under the terminal's lock, resolved after the lock is
//! released, when the session writes the answer.

use jetty_core::{Base, DetectedKind, RawLink, resolve_link};
use jetty_protocol::convert::link_target_view;
use jetty_protocol::{LinkView, MAX_LINK_RANGES, Pos, PosRange};
use jetty_term::{LineText, RawHit, TermState};

/// Programs whose output names another machine's or a container's files: in their foreground, plain-text paths
/// are not links. Each comes with the subcommands that enter the other side; with none listed, any run does. A
/// name with subcommands counts only when one is among its arguments (before a `--`), so `docker build` and
/// `kubectl apply`, which work on this machine's files, still link their paths.
const ELSEWHERE: &[(&str, &[&str])] = &[
    ("ssh", &[]),
    ("mosh-client", &[]),
    ("mosh", &[]),
    ("et", &[]),
    ("docker", &["exec", "run", "attach"]),
    ("podman", &["exec", "run", "attach"]),
    ("nerdctl", &["exec", "run", "attach"]),
    ("kubectl", &["exec", "attach", "run", "debug"]),
    ("oc", &["exec", "attach", "run", "debug", "rsh"]),
    ("toolbox", &["enter", "run"]),
    ("distrobox", &["enter"]),
    ("distrobox-enter", &[]),
    ("lxc", &["exec", "shell"]),
    ("incus", &["exec", "shell"]),
    ("machinectl", &["shell", "login"]),
    ("vagrant", &["ssh"]),
];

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
}

/// The link at `at` in `state` (one read, reusing `scratch`), with the folder at the nearest mark above it only for a
/// hit that needs it ([`needs_mark_folder`]).
pub(super) fn find(state: &TermState, at: Pos, scratch: &mut LineText) -> Option<Found> {
    let hit = state.link_at(at, scratch).ok().flatten()?;
    let cwd = if needs_mark_folder(&hit.raw) {
        state.cwd_at(at).ok().flatten()
    } else {
        None
    };
    Some(Found { hit, cwd })
}

/// `found` resolved against the folder current where it was printed, else the terminal's known folder. Paths are
/// off when the mark's host or the terminal's latest OSC 7 host is another machine, or when a program that
/// reaches another machine is in the foreground. `None` when nothing opens or a string in the target is over
/// [`MAX_LINK_BYTES`](jetty_protocol::MAX_LINK_BYTES) ([`link_target_view`]); ranges past [`MAX_LINK_RANGES`] are
/// cut, keeping the one under `at`.
pub(super) fn resolve(found: Found, at: Pos, context: &LinkContext) -> Option<LinkView> {
    let Found { hit, cwd } = found;
    let (host, dir) = match &cwd {
        Some((host, path)) => (host.as_str(), Some(path.as_str())),
        None if needs_folder(&hit.raw) => ("", context.known_cwd.as_deref()),
        None => ("", None),
    };
    let remote = host_is_remote(host, &context.local_host)
        || context.remote_cwd
        || foreground_is_remote(context.foreground);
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

/// Whether process `pid` reaches another machine or a container ([`ELSEWHERE`]), so the paths printed while it
/// is in the foreground are not ours. Its command line is read only for a listed name.
fn foreground_is_remote(pid: Option<u32>) -> bool {
    let Some(pid) = pid else {
        return false;
    };
    let Some(name) = jetty_platform::process_name(pid) else {
        return false;
    };
    if !ELSEWHERE.iter().any(|(program, _)| *program == name) {
        return false;
    }
    let argv = jetty_platform::proc_identity(pid).map_or_else(Vec::new, |identity| identity.argv);
    runs_elsewhere(&name, &argv)
}

/// Whether the program named `name` (`/proc/<pid>/comm`) run as `argv` works on another machine's or a
/// container's files ([`ELSEWHERE`]). `argv[0]` is skipped; a script's path after an interpreter never equals a
/// subcommand.
fn runs_elsewhere(name: &str, argv: &[String]) -> bool {
    ELSEWHERE.iter().any(|(program, subcommands)| {
        *program == name
            && (subcommands.is_empty()
                || argv
                    .iter()
                    .skip(1)
                    .take_while(|arg| *arg != "--")
                    .any(|arg| subcommands.contains(&arg.as_str())))
    })
}

/// Whether `host`, from an OSC 7 or `file://` URL, names another machine: not empty, not `localhost`, not
/// `local_host`. The same test as [`resolve_link`] makes.
pub(crate) fn host_is_remote(host: &str, local_host: &str) -> bool {
    !(host.is_empty() || host.eq_ignore_ascii_case("localhost") || host == local_host)
}

#[cfg(test)]
mod tests {
    use jetty_protocol::ScreenView;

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

    #[test]
    fn a_program_into_another_machine_or_a_container_is_elsewhere() {
        let argv = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        // Another machine, whatever the arguments.
        assert!(runs_elsewhere("ssh", &argv(&["ssh", "box"])));
        assert!(runs_elsewhere("mosh-client", &[]));
        // A container's shell or command: its paths are the container's.
        assert!(runs_elsewhere(
            "docker",
            &argv(&["docker", "exec", "-it", "c", "bash"])
        ));
        assert!(runs_elsewhere(
            "docker",
            &argv(&["docker", "compose", "run", "web", "sh"])
        ));
        assert!(runs_elsewhere(
            "podman",
            &argv(&["podman", "run", "--rm", "-it", "f", "sh"])
        ));
        assert!(runs_elsewhere(
            "kubectl",
            &argv(&["kubectl", "exec", "-it", "pod", "--", "sh"])
        ));
        assert!(runs_elsewhere("toolbox", &argv(&["toolbox", "enter"])));
        assert!(runs_elsewhere(
            "distrobox-enter",
            &argv(&["/bin/sh", "/usr/bin/distrobox-enter", "box"])
        ));
        assert!(runs_elsewhere("incus", &argv(&["incus", "shell", "c1"])));
        assert!(runs_elsewhere(
            "machinectl",
            &argv(&["machinectl", "shell", "c1"])
        ));
        assert!(runs_elsewhere(
            "vagrant",
            &argv(&["/usr/bin/ruby", "/usr/bin/vagrant", "ssh"])
        ));
        // The same programs working on this machine's files still link their paths.
        assert!(!runs_elsewhere(
            "docker",
            &argv(&["docker", "build", "-t", "x", "."])
        ));
        assert!(!runs_elsewhere(
            "kubectl",
            &argv(&["kubectl", "apply", "-f", "k8s/app.yaml"])
        ));
        assert!(!runs_elsewhere("toolbox", &argv(&["toolbox", "list"])));
        // A word after `--` is the command's, not the program's.
        assert!(!runs_elsewhere(
            "docker",
            &argv(&["docker", "build", "--", "exec"])
        ));
        // No arguments read: a program that needs a subcommand doesn't count.
        assert!(!runs_elsewhere("docker", &[]));
        // Anything else.
        assert!(!runs_elsewhere("cargo", &argv(&["cargo", "run"])));
        assert!(!runs_elsewhere("bash", &argv(&["bash"])));
    }

    #[test]
    fn only_another_machine_is_remote() {
        assert!(!host_is_remote("", "box"));
        assert!(!host_is_remote("localhost", "box"));
        assert!(!host_is_remote("LocalHost", "box"));
        assert!(!host_is_remote("box", "box"));
        assert!(host_is_remote("elsewhere", "box"));
        // An unknown local name: only an empty host or localhost is local.
        assert!(host_is_remote("box", ""));
        assert!(!host_is_remote("", ""));
    }
}
