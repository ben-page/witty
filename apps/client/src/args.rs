//! The command line: the usage line, [`Args`] and their parsing, and what a launch reads from its environment (the
//! activation token, the session variables for `Attach.env`).

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, bail};
use jetty_config::Action;
use jetty_platform::launch;
use jetty_protocol::{AttachTo, ClientEnv, OverviewRequest, WireName, WireText, WireToken};

/// The usage line. The window-launch flags other than the Overview's are hidden (they are for Jetty's own launches),
/// so it names only those two; it takes their spelling from [`launch`].
pub(crate) fn usage() -> String {
    format!(
        "usage: jetty [{} [{}]] [--foreground-server] [--maximized] [--screenshot FILE MS] [--debug-action NAME]...",
        launch::FLAG_OVERVIEW,
        launch::FLAG_CONFIRM_QUIT_ALL
    )
}

/// Parsed command line.
#[derive(Default)]
pub(crate) struct Args {
    pub(crate) foreground_server: bool,
    pub(crate) screenshot: Option<(PathBuf, Duration)>,
    pub(crate) debug_actions: Vec<Action>,
    pub(crate) grid: Option<(u16, u16)>,
    pub(crate) maximized: bool,
    pub(crate) attach: AttachTo,
    /// The profile the first tab starts with (hidden `--profile NAME`).
    pub(crate) profile: Option<String>,
    /// `--overview [--confirm-quit-all]`: open the Overview for this.
    pub(crate) overview: Option<OverviewRequest>,
    /// `-h` / `--help`: `main` prints the usage and exits.
    pub(crate) help: bool,
    /// `--relaunched [--clipboard-fd N]`: this window replaced an older build's in an upgrade (ADR-0037).
    pub(crate) relaunched: Option<Relaunched>,
}

/// What `--relaunched` came with.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Relaunched {
    /// `--clipboard-fd N`: the descriptor holding the text the replaced window carried.
    pub(crate) clipboard_fd: Option<i32>,
}

/// Parses `COLSxROWS` (each 2..=1000 columns, 1..=1000 rows).
fn parse_grid(s: &str) -> anyhow::Result<(u16, u16)> {
    let (c, r) = s
        .split_once('x')
        .context("--grid needs COLSxROWS, for example 103x28")?;
    let cols: u16 = c.parse().context("--grid COLS must be a number")?;
    let rows: u16 = r.parse().context("--grid ROWS must be a number")?;
    let max = jetty_protocol::MAX_DIM;
    if !(2..=max).contains(&cols) || !(1..=max).contains(&rows) {
        bail!("--grid {s} is out of range (2..={max} columns, 1..={max} rows)");
    }
    Ok((cols, rows))
}

/// Parses a nonzero id given after `flag`.
fn parse_id(flag: &str, what: &str, value: Option<String>) -> anyhow::Result<u64> {
    let id: u64 = value
        .with_context(|| format!("{flag} needs {what}"))?
        .parse()
        .with_context(|| format!("{flag} {what} must be a number"))?;
    if id == 0 {
        bail!("{flag} {what} must not be 0");
    }
    Ok(id)
}

/// Parses a descriptor number given after `flag`: never a standard stream (0, 1, 2).
fn parse_fd(flag: &str, value: Option<String>) -> anyhow::Result<i32> {
    let fd: i32 = value
        .with_context(|| format!("{flag} needs N"))?
        .parse()
        .with_context(|| format!("{flag} N must be a number"))?;
    if fd < 3 {
        bail!("{flag} N must be 3 or more");
    }
    Ok(fd)
}

pub(crate) fn parse_args(mut it: impl Iterator<Item = String>) -> anyhow::Result<Args> {
    // The flags' spellings for the messages; the match below names them by path, so no pattern binds by mistake.
    use launch::{
        FLAG_ATTACH_WORKSPACE as ATTACH, FLAG_CONFIRM_QUIT_ALL as CONFIRM, FLAG_CWD_FROM as CWD,
        FLAG_NAME as NAME, FLAG_NEW_WORKSPACE as NEW, FLAG_OVERVIEW as OVERVIEW,
        FLAG_PROFILE as PROFILE,
    };
    let mut args = Args::default();
    let mut attach_workspace = None;
    let mut new_workspace = false;
    let mut cwd_from = None;
    let mut profile = None;
    let mut name = None;
    let mut overview = false;
    let mut confirm_quit_all = false;
    let mut relaunched = false;
    let mut clipboard_fd = None;
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--foreground-server" => args.foreground_server = true,
            "--screenshot" => {
                let file = it.next().context("--screenshot needs FILE MS")?;
                let ms: u64 = it
                    .next()
                    .context("--screenshot needs FILE MS")?
                    .parse()
                    .context("--screenshot MS must be a number")?;
                args.screenshot = Some((file.into(), Duration::from_millis(ms)));
            }
            "--debug-action" => {
                let name = it.next().context("--debug-action needs NAME")?;
                args.debug_actions.push(name.parse()?);
            }
            "--grid" => {
                let spec = it.next().context("--grid needs COLSxROWS")?;
                args.grid = Some(parse_grid(&spec)?);
            }
            "--maximized" => args.maximized = true,
            launch::FLAG_ATTACH_WORKSPACE => {
                attach_workspace = Some(parse_id(&arg, "ID", it.next())?);
            }
            launch::FLAG_NEW_WORKSPACE => new_workspace = true,
            launch::FLAG_CWD_FROM => cwd_from = Some(parse_id(&arg, "TERMINAL", it.next())?),
            launch::FLAG_PROFILE => {
                let value = it.next();
                profile = Some(value.with_context(|| format!("{arg} needs NAME"))?);
            }
            // Display text: cut on a character boundary, as the window cut it.
            launch::FLAG_NAME => {
                let value = it.next();
                name = Some(WireName::cut(
                    value.with_context(|| format!("{arg} needs NAME"))?,
                ));
            }
            launch::FLAG_OVERVIEW => overview = true,
            launch::FLAG_CONFIRM_QUIT_ALL => confirm_quit_all = true,
            launch::FLAG_RELAUNCHED => relaunched = true,
            launch::FLAG_CLIPBOARD_FD => clipboard_fd = Some(parse_fd(&arg, it.next())?),
            "-h" | "--help" => args.help = true,
            other => bail!("unknown argument {other:?}\n{}", usage()),
        }
    }
    if overview && cwd_from.is_some() {
        bail!("{OVERVIEW} excludes {CWD}");
    }
    if overview && (attach_workspace.is_some() || new_workspace) {
        bail!("{OVERVIEW} excludes {ATTACH} and {NEW}");
    }
    if confirm_quit_all && !overview {
        bail!("{CONFIRM} needs {OVERVIEW}");
    }
    args.attach = match (attach_workspace, new_workspace, cwd_from) {
        _ if overview => AttachTo::Overview,
        (Some(_), true, _) => bail!("{ATTACH} and {NEW} exclude each other"),
        (_, false, Some(_)) => bail!("{CWD} needs {NEW}"),
        (Some(id), false, None) => AttachTo::Workspace(id.into()),
        (None, true, cwd_from) => AttachTo::NewWorkspace {
            cwd_from: cwd_from.map(Into::into),
            name: name.take(),
        },
        (None, false, None) => AttachTo::Default,
    };
    if profile.is_some() && !new_workspace {
        bail!("{PROFILE} needs {NEW}");
    }
    // Taken by a new workspace's attach above.
    if name.is_some() {
        bail!("{NAME} needs {NEW}");
    }
    if clipboard_fd.is_some() && !relaunched {
        bail!(
            "{} needs {}",
            launch::FLAG_CLIPBOARD_FD,
            launch::FLAG_RELAUNCHED
        );
    }
    args.relaunched = relaunched.then_some(Relaunched { clipboard_fd });
    args.profile = profile;
    args.overview = overview.then_some(if confirm_quit_all {
        OverviewRequest::ConfirmQuitAll
    } else {
        OverviewRequest::Show
    });
    Ok(args)
}

/// The activation token the desktop started this process with: Wayland's
/// `XDG_ACTIVATION_TOKEN`, else X11's `DESKTOP_STARTUP_ID`, whichever is first
/// set, non-empty and one the protocol accepts. An empty or malformed value
/// is dropped and the next one is tried.
pub(crate) fn launch_token(xdg: Option<String>, startup_id: Option<String>) -> Option<WireToken> {
    [xdg, startup_id]
        .into_iter()
        .flatten()
        .find_map(|t| WireToken::try_new(t).ok())
}

/// This process's session variables for `Attach.env` (ADR-0030's list), read through `get`; an empty value, or one
/// the protocol would refuse, is dropped (the server would close the connection over it).
pub(crate) fn client_env(get: impl Fn(&str) -> Option<String>) -> ClientEnv {
    let var = |name: &str| {
        get(name)
            .filter(|v| jetty_protocol::valid_client_env_value(v))
            .and_then(|v| WireText::try_new(v).ok())
    };
    ClientEnv {
        display: var("DISPLAY"),
        wayland_display: var("WAYLAND_DISPLAY"),
        ssh_auth_sock: var("SSH_AUTH_SOCK"),
        session_bus: var("DBUS_SESSION_BUS_ADDRESS"),
    }
}

#[cfg(test)]
pub(crate) mod tests;
