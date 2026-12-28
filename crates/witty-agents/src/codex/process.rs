use std::ffi::OsStr;
use std::path::Path;

use witty_core::ForegroundProcess;

// Match the foreground samples produced by witty-platform's ProcFs.
const CMDLINE_MAX_ARGS: usize = 256;
const CMDLINE_MAX_BYTES: usize = 64 * 1024;

pub(super) fn local_cli(p: &ForegroundProcess) -> bool {
    let Some((_, args)) = p.argv.split_first() else {
        return false;
    };
    // A sample that reached either cap may have lost a trailing remote flag.
    if p.argv.len() >= CMDLINE_MAX_ARGS
        || p.argv.iter().map(|arg| arg.len() + 1).sum::<usize>() >= CMDLINE_MAX_BYTES
    {
        return false;
    }
    let exe = p.exe.as_deref().unwrap_or(&p.name);
    interactive_cli(exe, args)
}

pub(super) fn interactive_cli(exe: &str, args: &[String]) -> bool {
    match Path::new(exe).file_name().and_then(OsStr::to_str) {
        Some("codex") => interactive(args),
        Some("node" | "nodejs") => node_launcher_args(args).is_some_and(interactive),
        _ => false,
    }
}

fn node_launcher_args(mut args: &[String]) -> Option<&[String]> {
    while let Some((arg, rest)) = args.split_first() {
        match arg.as_str() {
            "--no-warnings" | "--enable-source-maps" => args = rest,
            "--" => {
                args = rest;
                break;
            }
            _ => break,
        }
    }
    let (script, args) = args.split_first()?;
    // Eval, preload, and unrelated scripts can all mention the launcher in their arguments.
    (!script.starts_with('-')
        && Path::new(script).ends_with("node_modules/@openai/codex/bin/codex.js"))
    .then_some(args)
}

/// The options and commands of the supported Codex CLI. Unknown options cannot establish
/// a local interactive invocation because they may select a different mode or consume a word.
fn interactive(args: &[String]) -> bool {
    let mut args = args.iter().map(String::as_str).peekable();
    let mut first_positional = true;
    let mut in_command = false;
    let is_value = |arg: &&str| !arg.starts_with('-') || *arg == "-";
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        if is_value(&arg) {
            if first_positional {
                match arg {
                    "agents" | "resume" | "fork" => in_command = true,
                    "exec" | "e" | "review" | "login" | "logout" | "mcp" | "mcp-server"
                    | "plugin" | "app-server" | "remote-control" | "cloud" | "completion"
                    | "update" | "doctor" | "sandbox" | "debug" | "queue" | "archive"
                    | "delete" | "migrate-rollouts" | "migrate-nfs-db" | "unarchive"
                    | "exec-server" | "features" | "help" => return false,
                    _ => {}
                }
                first_positional = false;
            } else if !in_command {
                return false;
            }
            continue;
        }

        let (flag, value) = if arg.starts_with("--") {
            arg.split_once('=')
                .map_or((arg, None), |(flag, value)| (flag, Some(value)))
        } else {
            arg.split_at_checked(2)
                .map_or((arg, None), |(flag, value)| {
                    (flag, (!value.is_empty()).then_some(value))
                })
        };
        match flag {
            "-c" | "--config" | "--enable" | "--disable" | "-i" | "--image" | "-m" | "--model"
            | "--local-provider" | "-p" | "--profile" | "-s" | "--sandbox" | "-C" | "--cd"
            | "--add-dir" | "-a" | "--ask-for-approval" => {
                if value.is_none() {
                    if args.next_if(is_value).is_none() {
                        return false;
                    }
                    if matches!(flag, "-i" | "--image") {
                        while args.next_if(is_value).is_some() {}
                    }
                }
            }
            "--strict-config"
            | "--oss"
            | "--approve-for-me"
            | "--dangerously-bypass-approvals-and-sandbox"
            | "--dangerously-bypass-hook-trust"
            | "--worktree"
            | "--search"
            | "--no-alt-screen"
            | "--no-daemon"
            | "--last"
            | "--all"
            | "--include-non-interactive"
                if value.is_none() => {}
            // This includes --remote, --cloud, and their related options.
            _ => return false,
        }
    }
    true
}
