//! Claude Code hook events, settings and payload reduction.

use serde_json::{Map, Value, json};

use crate::hook_settings::hooks_block;
pub(crate) use crate::hook_settings::{
    guarded_hook_command, hooks_present_json as hooks_present, merge_hooks_json as merge_hooks,
};

/// The hook events Witty registers, with their matcher.
const EVENTS: [(&str, Option<&str>); 7] = [
    ("SessionStart", None),
    ("SessionEnd", None),
    ("Notification", None),
    ("Stop", None),
    ("PreToolUse", Some("Bash")),
    ("PostToolUse", Some("Bash")),
    ("PostToolUseFailure", Some("Bash")),
];

/// The payload fields [`reduce_hook_payload`] keeps as they are (cut to [`MAX_FIELD_CHARS`]).
const KEPT_FIELDS: [&str; 10] = [
    "hook_event_name",
    "session_id",
    "transcript_path",
    "cwd",
    "source",
    "reason",
    "tool_name",
    "tool_use_id",
    "notification_type",
    "message",
];

/// Longest string a reduced payload keeps, in characters.
const MAX_FIELD_CHARS: usize = 2048;

/// The `{"hooks":{…}}` settings block, compact, that runs the guarded hook command; passed to
/// claude with `--settings` for a process Witty launches. Its entries are the global block's.
pub fn hook_settings_json(hook_command: &[String]) -> String {
    hooks_block(&EVENTS, guarded_hook_command(hook_command).as_deref()).to_string()
}

/// The settings block, pretty-printed, that runs the guarded hook command: the exact text
/// the consent dialog shows for the global settings.
pub(crate) fn global_hook_settings_json(hook_command: &[String]) -> String {
    format!(
        "{:#}",
        hooks_block(&EVENTS, guarded_hook_command(hook_command).as_deref())
    )
}

/// `s` cut to at most `max` characters.
fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Cuts a hook payload down to the fields the monitor reads; `None` if it is not a JSON object.
///
/// Keeps the [`KEPT_FIELDS`] that are strings, a true `is_interrupt`, the first line of `error` and
/// `tool_input.command`, each cut to 2048 characters. Everything else (notably `tool_response`,
/// which holds a command's whole output) is dropped. The result is compact (no line break): the
/// adapter's `reduce_hook`, which the hook client sends.
pub(crate) fn reduce_hook_payload(json: &[u8]) -> Option<Vec<u8>> {
    let v: Value = serde_json::from_slice(json).ok()?;
    let obj = v.as_object()?;
    let mut out = Map::new();
    for key in KEPT_FIELDS {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            out.insert(key.to_owned(), Value::String(cut(s, MAX_FIELD_CHARS)));
        }
    }
    if obj.get("is_interrupt") == Some(&Value::Bool(true)) {
        out.insert("is_interrupt".into(), Value::Bool(true));
    }
    if let Some(e) = obj.get("error").and_then(Value::as_str) {
        let first = e.lines().next().unwrap_or_default();
        out.insert(
            "error".to_owned(),
            Value::String(cut(first, MAX_FIELD_CHARS)),
        );
    }
    if let Some(c) = obj
        .get("tool_input")
        .and_then(|i| i.get("command"))
        .and_then(Value::as_str)
    {
        out.insert(
            "tool_input".to_owned(),
            json!({ "command": cut(c, MAX_FIELD_CHARS) }),
        );
    }
    serde_json::to_vec(&Value::Object(out)).ok()
}

/// The fields of a (reduced or raw) hook payload the monitor acts on.
#[derive(Debug, Default)]
pub(crate) struct HookPayload {
    pub event: String,
    pub session_id: Option<String>,
    pub transcript_path: Option<String>,
    pub tool_name: Option<String>,
    pub tool_use_id: Option<String>,
    pub command: Option<String>,
    pub error: Option<String>,
    pub interrupted: bool,
}

/// Reads a hook payload; `None` if it is not a JSON object with a `hook_event_name`.
pub(crate) fn parse_hook(json: &[u8]) -> Option<HookPayload> {
    let v: Value = serde_json::from_slice(json).ok()?;
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(HookPayload {
        event: text("hook_event_name")?,
        session_id: text("session_id"),
        transcript_path: text("transcript_path"),
        tool_name: text("tool_name"),
        tool_use_id: text("tool_use_id"),
        command: v
            .get("tool_input")
            .and_then(|i| i.get("command"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        error: text("error"),
        interrupted: v.get("is_interrupt") == Some(&Value::Bool(true)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::{ClaudeCodeAdapter, ClaudeConfig};
    use crate::hook_settings::HOOK_MARKER;
    use serde_json::Value;
    use witty_core::{AgentIntegration, IntegrationError};

    fn cmd() -> Vec<String> {
        vec!["/opt/witty/bin/witty-server".into(), "hook".into()]
    }

    fn addition() -> String {
        global_hook_settings_json(&cmd())
    }

    fn parse(bytes: &[u8]) -> Value {
        serde_json::from_slice(bytes).unwrap()
    }

    const EVENTS: [&str; 7] = [
        "SessionStart",
        "SessionEnd",
        "Notification",
        "Stop",
        "PreToolUse",
        "PostToolUse",
        "PostToolUseFailure",
    ];

    #[test]
    fn hook_commands_carry_the_marker() {
        assert_eq!(
            guarded_hook_command(&cmd()).unwrap(),
            r#"sh -c '[ -n "$WITTY_HOOK_SOCKET" ] && [ -x "/opt/witty/bin/witty-server" ] && exec "/opt/witty/bin/witty-server" hook; exit 0' 'witty-server hook'"#
        );
        // An odd path or a renamed executable still yields the marker in the guarded form.
        let odd = vec!["/a b/it's $x/witty-dev".to_owned(), "hook".to_owned()];
        assert!(guarded_hook_command(&odd).unwrap().contains(HOOK_MARKER));
        assert_eq!(guarded_hook_command(&[]), None);
    }

    #[cfg(unix)]
    #[test]
    fn guarded_command_runs_only_inside_witty() {
        let run = |cmd: &[String], socket: Option<&str>| {
            let mut c = std::process::Command::new("sh");
            c.arg("-c").arg(guarded_hook_command(cmd).unwrap());
            c.env_remove("WITTY_HOOK_SOCKET");
            if let Some(s) = socket {
                c.env("WITTY_HOOK_SOCKET", s);
            }
            let out = c.output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stderr), "", "{cmd:?}");
            (out.status.code(), String::from_utf8(out.stdout).unwrap())
        };
        let echo = vec!["/bin/echo".to_owned(), "hook".to_owned()];
        assert_eq!(run(&echo, Some("/s")), (Some(0), "hook\n".to_owned()));
        assert_eq!(run(&echo, None), (Some(0), String::new()));
        // The adapter id reaches the client as an argument of its own.
        let with_id = vec![
            "/bin/echo".to_owned(),
            "hook".to_owned(),
            "claude-code".to_owned(),
        ];
        assert_eq!(
            run(&with_id, Some("/s")),
            (Some(0), "hook claude-code\n".to_owned())
        );
        let gone = vec!["/no/such/witty-server".to_owned(), "hook".to_owned()];
        assert_eq!(run(&gone, Some("/s")), (Some(0), String::new()));
        // Quotes and `$` in the path survive both quoting layers.
        let odd = vec![
            "/no/such dir/it's $HOME `x`/witty-server".to_owned(),
            "hook".to_owned(),
        ];
        assert_eq!(run(&odd, Some("/s")), (Some(0), String::new()));
    }

    /// The global command the adapter writes passes its id to the hook client as an argument
    /// of its own, after `hook`.
    #[cfg(unix)]
    #[test]
    fn the_global_command_passes_the_adapter_id_as_its_own_argument() {
        let adapter = ClaudeCodeAdapter::new(ClaudeConfig {
            config_dir: "/home/u/.claude".into(),
            hook_command: vec!["/bin/echo".to_owned(), "hook".to_owned()],
        });
        let addition = parse(adapter.global_integration().unwrap().addition.as_bytes());
        let command = addition["hooks"]["Stop"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .to_owned();
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(&command)
            .env("WITTY_HOOK_SOCKET", "/s")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stderr), "");
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "hook claude-code\n");
    }

    #[test]
    fn merge_into_missing_file() {
        let out = merge_hooks(None, &addition()).unwrap();
        let text = String::from_utf8(out.clone()).unwrap();
        assert!(
            text.starts_with("{\n  \"hooks\": {\n    \"SessionStart\""),
            "{text}"
        );
        assert!(text.ends_with("}\n"));
        let v = parse(&out);
        let hooks = v["hooks"].as_object().unwrap();
        assert_eq!(hooks.keys().collect::<Vec<_>>(), EVENTS);
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "Bash");
        assert!(v["hooks"]["Stop"][0].get("matcher").is_none());
        assert_eq!(v["hooks"]["Stop"][0]["hooks"][0]["async"], true);
        assert!(hooks_present(Some(&out), &addition()));
        // An empty file is treated as an empty object.
        assert_eq!(merge_hooks(Some(b" \n"), &addition()).unwrap(), out);
    }

    #[test]
    fn merge_keeps_user_hooks_and_order() {
        let current = br#"{
  "model": "opus",
  "hooks": {
    "Stop": [{"hooks": [{"type": "command", "command": "notify-send done"}]}],
    "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "log-prompt"}]}]
  },
  "zeta": {"b": 1, "a": 2}
}"#;
        let out = merge_hooks(Some(current), &addition()).unwrap();
        let v = parse(&out);
        let top: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        assert_eq!(top, ["model", "hooks", "zeta"]);
        let zeta: Vec<_> = v["zeta"].as_object().unwrap().keys().cloned().collect();
        assert_eq!(zeta, ["b", "a"]);
        let hooks: Vec<_> = v["hooks"].as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            hooks,
            [
                "Stop",
                "UserPromptSubmit",
                "SessionStart",
                "SessionEnd",
                "Notification",
                "PreToolUse",
                "PostToolUse",
                "PostToolUseFailure"
            ]
        );
        let stop = v["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[0]["hooks"][0]["command"], "notify-send done");
        assert!(
            stop[1]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .contains(HOOK_MARKER)
        );
        assert_eq!(v["hooks"]["UserPromptSubmit"].as_array().unwrap().len(), 1);
        assert!(!hooks_present(Some(current), &addition()));
        assert!(hooks_present(Some(&out), &addition()));
    }

    #[test]
    fn merge_is_idempotent() {
        let once = merge_hooks(None, &addition()).unwrap();
        let twice = merge_hooks(Some(&once), &addition()).unwrap();
        assert_eq!(once, twice);
        assert!(hooks_present(Some(&once), &addition()));
        assert!(!hooks_present(None, &addition()));
        // Hand-formatted but equal: still present, and a merge changes no value.
        let compact = serde_json::to_vec(&parse(&once)).unwrap();
        assert!(hooks_present(Some(&compact), &addition()));
        assert_eq!(
            parse(&merge_hooks(Some(&compact), &addition()).unwrap()),
            parse(&once)
        );
    }

    #[test]
    fn merge_replaces_stale_witty_entries() {
        let witty = guarded_hook_command(&cmd()).unwrap();
        let stale =
            guarded_hook_command(&["/old/witty-server".to_owned(), "hook".to_owned()]).unwrap();
        let current = serde_json::json!({
            "hooks": {
                "Stop": [
                    {"hooks": [{"type": "command", "command": "notify-send done"}]},
                    {"hooks": [{"type": "command", "command": stale.clone(), "async": true}]},
                    {"hooks": [{"type": "command", "command": "after"}]}
                ],
                "PreToolUse": [
                    {"matcher": "Bash", "hooks": [
                        {"type": "command", "command": "user-first"},
                        {"type": "command", "command": stale.clone(), "async": true},
                        {"type": "command", "command": "/older/witty-server hook"}
                    ]}
                ]
            }
        });
        let current = serde_json::to_vec(&current).unwrap();
        assert!(
            !hooks_present(Some(&current), &addition()),
            "a stale path is not present"
        );

        let out = merge_hooks(Some(&current), &addition()).unwrap();
        let v = parse(&out);
        let commands = |event: &str| -> Vec<String> {
            v["hooks"][event]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|g| g["hooks"].as_array().unwrap().iter())
                .map(|h| h["command"].as_str().unwrap().to_owned())
                .collect()
        };
        // Replaced in place; user entries and their order untouched; the duplicate dropped.
        assert_eq!(
            commands("Stop"),
            ["notify-send done", witty.as_str(), "after"]
        );
        assert_eq!(commands("PreToolUse"), ["user-first", witty.as_str()]);
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "Bash");
        assert_eq!(commands("SessionStart"), [witty.as_str()]);
        assert!(hooks_present(Some(&out), &addition()));
        assert_eq!(
            merge_hooks(Some(&out), &addition()).unwrap(),
            out,
            "idempotent"
        );
    }

    /// A global entry written before hook commands named their adapter (same executable, no id)
    /// is Witty's but stale: the integration is not present, and one merge replaces it.
    #[test]
    fn an_entry_without_the_adapter_id_is_stale_and_replaced() {
        let adapter = ClaudeCodeAdapter::new(ClaudeConfig {
            config_dir: "/home/u/.claude".into(),
            hook_command: cmd(),
        });
        let old = guarded_hook_command(&cmd()).unwrap();
        let current = serde_json::json!({
            "hooks": {
                "Stop": [
                    {"hooks": [{"type": "command", "command": "notify-send done"}]},
                    {"hooks": [{"type": "command", "command": old.clone(), "async": true}]}
                ],
                "PreToolUse": [
                    {"matcher": "Bash", "hooks": [{"type": "command", "command": old, "async": true}]}
                ]
            }
        });
        let current = serde_json::to_vec(&current).unwrap();
        assert!(
            !adapter.integration_present(Some(&current)),
            "an entry without the id is stale"
        );

        let once = adapter.apply_integration(Some(&current)).unwrap();
        let v = parse(&once);
        for event in EVENTS {
            let witty: Vec<&str> = v["hooks"][event]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|g| g["hooks"].as_array().unwrap().iter())
                .filter_map(|h| h["command"].as_str())
                .filter(|c| c.contains(HOOK_MARKER))
                .collect();
            assert_eq!(witty.len(), 1, "{event}: {witty:?}");
            assert!(
                witty[0].contains("hook claude-code; exit 0"),
                "{event}: {}",
                witty[0]
            );
        }
        assert_eq!(
            v["hooks"]["Stop"][0]["hooks"][0]["command"],
            "notify-send done"
        );
        assert!(adapter.integration_present(Some(&once)));
        assert_eq!(
            adapter.apply_integration(Some(&once)).unwrap(),
            once,
            "a second merge changes nothing"
        );
    }

    #[test]
    fn merge_rejects_invalid_json_and_non_object() {
        for bad in [
            &b"not json"[..],
            b"[1]",
            b"null",
            b"\"s\"",
            b"{\"a\":",
            b"\xff",
        ] {
            assert!(
                matches!(
                    merge_hooks(Some(bad), &addition()),
                    Err(IntegrationError::Unparsable(_))
                ),
                "{bad:?}"
            );
            assert!(!hooks_present(Some(bad), &addition()));
        }
        for odd in [&br#"{"hooks":[]}"#[..], br#"{"hooks":{"Stop":{}}}"#] {
            assert!(
                matches!(
                    merge_hooks(Some(odd), &addition()),
                    Err(IntegrationError::Unsupported(_))
                ),
                "{odd:?}"
            );
        }
    }

    #[test]
    fn hook_payload_reduction_drops_tool_response() {
        let big = "x".repeat(5 * 1024 * 1024);
        let payload = serde_json::json!({
            "session_id": "s-1",
            "transcript_path": "/home/u/.claude/projects/-w/s-1.jsonl",
            "cwd": "/w",
            "hook_event_name": "PostToolUseFailure",
            "tool_name": "Bash",
            "tool_use_id": "toolu_9",
            "tool_input": {"command": "make", "description": "Build"},
            "tool_response": {"stdout": big, "stderr": ""},
            "error": format!("Exit code 2\n{}", "e".repeat(10_000)),
            "message": "m".repeat(5000),
            "permission_mode": "default",
        });
        let reduced = reduce_hook_payload(&serde_json::to_vec(&payload).unwrap()).unwrap();
        assert!(reduced.len() < 4096, "{}", reduced.len());
        let v = parse(&reduced);
        assert_eq!(v["tool_use_id"], "toolu_9");
        assert_eq!(v["hook_event_name"], "PostToolUseFailure");
        assert_eq!(v["error"], "Exit code 2");
        assert_eq!(v["message"].as_str().unwrap().chars().count(), 2048);
        assert_eq!(v["tool_input"]["command"], "make");
        assert!(v.get("tool_response").is_none());
        assert!(v.get("permission_mode").is_none());
        assert!(v["tool_input"].get("description").is_none());

        assert_eq!(reduce_hook_payload(b"[]"), None);
        assert_eq!(reduce_hook_payload(b"garbage"), None);
    }
}
