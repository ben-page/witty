//! What turning messages on and off does to Claude Code's settings, and the commands it runs.

use serde_json::Value;
use witty_core::{
    AgentIntegration, AgentMessaging, CommandOutput, IntegrationError, MessagingSettings,
    SetupEntry,
};

use crate::claude::{ClaudeCodeAdapter, ClaudeConfig};

const RULES: [&str; 4] = [
    "mcp__witty__list_agents",
    "mcp__witty__send_message",
    "mcp__witty__reply_to_message",
    "mcp__witty__read_messages",
];

fn adapter_at(exe: &str) -> ClaudeCodeAdapter {
    ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: "/home/u/.claude".into(),
        hook_command: vec![exe.into(), "hook".into()],
    })
}

fn adapter() -> ClaudeCodeAdapter {
    adapter_at("/opt/witty/witty-server")
}

fn parse(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

/// The commands of `event`'s hooks, in order.
fn commands(settings: &[u8], event: &str) -> Vec<String> {
    let v = parse(settings);
    let groups = v["hooks"][event].as_array().cloned().unwrap_or_default();
    let hooks = groups.iter().flat_map(|g| g["hooks"].as_array().unwrap());
    hooks
        .map(|h| h["command"].as_str().unwrap().to_owned())
        .collect()
}

fn is_waiting(command: &str) -> bool {
    command.contains("hook claude-code --wait;")
}

/// The user's own settings, as Claude Code writes them: hooks on the same events, rules, and an order of their own.
const USERS: &str = r#"{
  "model": "opus",
  "permissions": {
    "deny": [
      "mcp__witty__send_message"
    ],
    "allow": [
      "Bash(git status)",
      "mcp__other__tool"
    ],
    "ask": [
      "mcp__witty__reply_to_message"
    ]
  },
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "notify-send done --wait",
            "timeout": 5
          }
        ]
      }
    ],
    "PreCompact": [
      {
        "matcher": "auto",
        "hooks": [
          {
            "type": "command",
            "command": "echo 'witty-server hook'"
          }
        ]
      }
    ]
  },
  "zeta": {
    "b": 1,
    "a": 2
  }
}
"#;

#[test]
fn the_text_shown_is_what_is_added() {
    let setup = adapter().setup(None).unwrap();
    let settings = setup.settings.unwrap();
    assert_eq!(settings.path, "/home/u/.claude/settings.json");
    let shown = parse(settings.addition.as_bytes());
    assert_eq!(parse(&adapter().add(None).unwrap()), shown);
    let wait = r#"sh -c '[ -n "$WITTY_HOOK_SOCKET" ] && [ -x "/opt/witty/witty-server" ] && exec "/opt/witty/witty-server" hook claude-code --wait; exit 0' 'witty-server hook'"#;
    let entry = serde_json::json!({
        "type": "command", "command": wait, "asyncRewake": true, "timeout": 604_800,
    });
    let expected = serde_json::json!({
        "hooks": {
            "SessionStart": [{"hooks": [entry]}],
            "Stop": [{"hooks": [entry]}],
        },
        "permissions": {"allow": RULES},
    });
    assert_eq!(shown, expected);
}

/// Both answers are the user's, so either can come first.
#[test]
fn the_waiting_hook_sits_beside_the_activity_hook() {
    let a = adapter();
    let activity = |s: &[u8]| a.apply_integration(Some(s)).unwrap();
    let messages = |s: &[u8]| a.add(Some(s)).unwrap();
    for start in ["{}", USERS] {
        let start = start.as_bytes();
        for (order, both) in [
            ("activity first", messages(&activity(start))),
            ("messages first", activity(&messages(start))),
        ] {
            assert!(a.integration_present(Some(&both)), "{order}");
            assert!(a.is_added(Some(&both)), "{order}");
            for event in ["SessionStart", "Stop"] {
                let all = commands(&both, event);
                let ours: Vec<&String> = all.iter().filter(|c| c.starts_with("sh -c")).collect();
                assert_eq!(ours.len(), 2, "{order}, {event}: {all:?}");
                let waiting = ours.iter().filter(|c| is_waiting(c)).count();
                assert_eq!(waiting, 1, "{order}, {event}: {all:?}");
            }
            assert_eq!(commands(&both, "SessionEnd").len(), 1);
        }
    }
}

#[test]
fn turning_messages_off_removes_only_its_own_entries() {
    let a = adapter();
    let with_activity = a.apply_integration(Some(USERS.as_bytes())).unwrap();
    for before in [USERS.as_bytes(), &with_activity] {
        let on = a.add(Some(before)).unwrap();
        assert_ne!(text(&on), text(before));
        let off = a.remove(&on, &a.users_rules(Some(before), &[])).unwrap();
        assert_eq!(text(&off), text(before));
    }
    // The activity hook alone goes as it came, too.
    let on = a.add(Some(USERS.as_bytes())).unwrap();
    let both = a.apply_integration(Some(&on)).unwrap();
    let off = a.remove(&both, &[]).unwrap();
    assert!(a.integration_present(Some(&off)));
    assert!(!text(&off).contains("--wait;"));
}

/// Nothing of Witty's is in the file, so it stays as the user wrote it.
#[test]
fn a_file_without_witty_is_not_written_anew() {
    let odd = b"{ \"model\":\"opus\" ,\"n\":1.0e3,\"hooks\":{},\"permissions\":{\"allow\":[]}}";
    assert_eq!(adapter().remove(odd, &[]).unwrap(), odd);
}

#[test]
fn a_rule_the_user_already_had_stays() {
    let a = adapter();
    let users = br#"{"permissions":{"allow":["mcp__witty__read_messages","Bash(ls)"]}}"#;
    let kept = a.users_rules(Some(users), &[]);
    assert_eq!(kept, ["mcp__witty__read_messages"]);
    let on = a.add(Some(users)).unwrap();
    let rules = parse(&on)["permissions"]["allow"].clone();
    assert_eq!(rules.as_array().unwrap().len(), 5, "none twice: {rules}");
    // Turned on again over Witty's own entries: only what was known to be the user's still is.
    assert_eq!(a.users_rules(Some(&on), &kept), kept);
    assert_eq!(a.users_rules(Some(&on), &[]), Vec::<String>::new());
    assert_eq!(parse(&a.remove(&on, &kept).unwrap()), parse(users));
}

#[test]
fn merging_twice_changes_nothing() {
    let a = adapter();
    for start in [None, Some(USERS.as_bytes())] {
        let once = a.add(start).unwrap();
        assert!(a.is_added(Some(&once)));
        assert_eq!(text(&a.add(Some(&once)).unwrap()), text(&once));
    }
}

#[test]
fn a_stale_path_is_replaced() {
    let old = adapter_at("/old/witty-server");
    let a = adapter();
    let stale = old.add(Some(USERS.as_bytes())).unwrap();
    assert!(!a.is_added(Some(&stale)));
    let new = a.add(Some(&stale)).unwrap();
    assert!(!text(&new).contains("/old/"));
    assert_eq!(text(&new), text(&a.add(Some(USERS.as_bytes())).unwrap()));
    // What an older build wrote goes too.
    assert_eq!(text(&a.remove(&stale, &[]).unwrap()), USERS);
}

/// The whole entry counts: with another timeout the wait would end early.
#[test]
fn an_entry_that_was_changed_is_replaced() {
    let a = adapter();
    let good = a.add(None).unwrap();
    for (from, to) in [
        ("604800", "60"),
        ("\"asyncRewake\": true", "\"asyncRewake\": false"),
        (
            "\"asyncRewake\": true",
            "\"asyncRewake\": true, \"async\": true",
        ),
    ] {
        let changed = text(&good).replacen(from, to, 1);
        assert_ne!(changed, text(&good), "{from}");
        assert!(!a.is_added(Some(changed.as_bytes())), "{to}");
        assert_eq!(
            text(&a.add(Some(changed.as_bytes())).unwrap()),
            text(&good),
            "{to}"
        );
    }
}

#[test]
fn an_allow_list_that_is_not_an_array_is_refused() {
    let a = adapter();
    for odd in [
        r#"{"permissions":{"allow":"Bash"}}"#,
        r#"{"permissions":{"allow":{}}}"#,
        r#"{"permissions":[]}"#,
        r#"{"hooks":{"Stop":{}}}"#,
    ] {
        let refused = a.add(Some(odd.as_bytes()));
        assert!(
            matches!(refused, Err(IntegrationError::Unsupported(_))),
            "{odd}: {refused:?}"
        );
        assert!(!a.is_added(Some(odd.as_bytes())));
        // Taking away finds nothing to take, and leaves it.
        assert_eq!(a.remove(odd.as_bytes(), &[]).unwrap(), odd.as_bytes());
    }
}

/// The guard hands its place to the waiter, so the exit code that wakes the agent is the waiter's.
#[cfg(unix)]
#[test]
fn the_waiters_exit_code_comes_through() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("witty-server");
    std::fs::write(&exe, "#!/bin/sh\necho \"$*\"\nexit 2\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let added = adapter_at(exe.to_str().unwrap()).add(None).unwrap();
    let command = commands(&added, "Stop").remove(0);
    let run = |socket: Option<&str>| {
        let mut sh = std::process::Command::new("sh");
        sh.arg("-c").arg(&command).env_remove("WITTY_HOOK_SOCKET");
        sh.envs(socket.map(|s| ("WITTY_HOOK_SOCKET", s)));
        let out = sh.output().unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap())
    };
    let waits = (Some(2), "hook claude-code --wait\n".to_owned());
    assert_eq!(run(Some("/s")), waits);
    assert_eq!(run(None), (Some(0), String::new()), "outside Witty");
}

#[test]
fn the_commands_are_claudes_own() {
    let commands = adapter().setup(None).unwrap().commands;
    let line = |argv: &[String]| argv.join(" ");
    assert_eq!(
        line(&commands.add),
        "claude mcp add --scope user witty -- /opt/witty/witty-server mcp claude-code"
    );
    assert_eq!(line(&commands.check), "claude mcp get witty");
    assert_eq!(
        line(&commands.remove),
        "claude mcp remove --scope user witty"
    );
    let none = ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: "/home/u/.claude".into(),
        hook_command: Vec::new(),
    });
    assert_eq!(none.setup(None), None);
}

/// What `claude mcp get witty` printed (2.1.358), for an entry of `scope` whose lines from its type on are `rest`.
fn shown(scope: &str, rest: &str) -> CommandOutput {
    CommandOutput {
        stdout: format!(
            "witty:\n  Scope: {scope}\n  Status: - Not checked (folder not trusted; run `claude` here)\n{rest}\nTo \
             remove this server, run: claude mcp remove witty -s user\n"
        ),
        ..CommandOutput::default()
    }
}

fn stdio(command: &str, args: &str) -> String {
    format!("  Type: stdio\n  Command: {command}\n  Args: {args}\n")
}

fn failed(code: i32, stderr: &str) -> CommandOutput {
    CommandOutput {
        code,
        stdout: String::new(),
        stderr: stderr.to_owned(),
    }
}

const USER_SCOPE: &str = "User config (available in all your projects)";

#[test]
fn only_a_witty_server_for_claude_is_wittys_entry() {
    let exe = "/opt/witty/witty-server";
    for (command, args, whose) in [
        (exe, "mcp claude-code", SetupEntry::Current),
        (
            "/old place/witty-server",
            "mcp claude-code",
            SetupEntry::Stale,
        ),
        (exe, "mcp codex", SetupEntry::Other),
        (exe, "mcp claude-code --debug", SetupEntry::Other),
        (
            "/opt/witty/witty-server-tool",
            "mcp claude-code",
            SetupEntry::Other,
        ),
        ("npx", "mcp claude-code", SetupEntry::Other),
        ("npx", "witty-server mcp claude-code", SetupEntry::Other),
    ] {
        let entry = adapter().setup_entry(&shown(USER_SCOPE, &stdio(command, args)));
        assert_eq!(entry, whose, "{command} {args}");
    }
    let http = "  Type: http\n  URL: https://example.com/witty-server\n";
    let twice = "  Command: npx\n  Command: /opt/witty/witty-server\n  Args: mcp claude-code\n";
    for rest in [http, twice] {
        let entry = adapter().setup_entry(&shown(USER_SCOPE, rest));
        assert_eq!(entry, SetupEntry::Other, "{rest}");
    }
}

/// `claude mcp get` answers for the folder it runs in, and shows an entry of the user's there in the place of the one
/// that Witty's commands change.
#[test]
fn an_entry_of_another_scope_is_never_wittys() {
    let ours = stdio("/opt/witty/witty-server", "mcp claude-code");
    for scope in [
        "Local config (private to you in this project)",
        "Project config (shared via .mcp.json)",
        "Something new",
    ] {
        for rest in [&ours, &stdio("/usr/bin/other", "local")] {
            let entry = adapter().setup_entry(&shown(scope, rest));
            assert_eq!(entry, SetupEntry::Hidden, "{scope}: {rest}");
        }
    }
    let mut none = shown("", &ours);
    none.stdout = none.stdout.replace("  Scope: \n", "");
    assert_eq!(adapter().setup_entry(&none), SetupEntry::Unclear);
}

/// A broken configuration fails with the same code as a missing entry.
#[test]
fn only_claudes_own_words_say_that_there_is_no_entry() {
    let none = "No MCP server named \"witty\". Run `claude mcp add` to add one.\n";
    let corrupted = "\nClaude configuration file at /p/.claude.json is corrupted: JSON Parse error: Expected '}'\n\n\
        Configuration error in /p/.claude.json: JSON Parse error: Expected '}'\n";
    for (output, entry) in [
        (failed(1, none), SetupEntry::Absent),
        (
            failed(1, &format!("(node) a warning\n{none}")),
            SetupEntry::Absent,
        ),
        (failed(2, none), SetupEntry::Unclear),
        (failed(1, corrupted), SetupEntry::Unclear),
        (failed(1, ""), SetupEntry::Unclear),
        (failed(1, "witty is not configured"), SetupEntry::Unclear),
        (
            failed(1, "No MCP server named \"witty-2\"."),
            SetupEntry::Unclear,
        ),
    ] {
        assert_eq!(adapter().setup_entry(&output), entry, "{output:?}");
    }
}
