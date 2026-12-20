//! Read only the local identifiers needed for comparison. Never print a match.
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn local_ids() -> Vec<String> {
    let mut ids = vec![];
    let home = env::var_os("HOME").map(PathBuf::from);
    let codex = env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|p| p.join(".codex")));
    if let Some(dir) = codex
        && let Ok(index) = fs::read_to_string(dir.join("session_index.jsonl"))
    {
        for line in index.lines() {
            if let Ok(row) = serde_json::from_str::<serde_json::Value>(line)
                && let Some(id) = row["id"].as_str().filter(|id| !id.is_empty())
            {
                ids.push(id.to_owned());
            }
        }
    }
    if let Some(home) = home
        && let Ok(projects) = fs::read_dir(home.join(".claude/projects"))
    {
        for project in projects.flatten() {
            let Ok(entries) = fs::read_dir(project.path()) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|e| e == "jsonl")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                {
                    ids.push(stem.to_owned());
                }
            }
        }
    }
    ids
}

fn inspect(dir: &Path, user: Option<&str>, ids: &[String]) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            inspect(&path, user, ids);
            continue;
        }
        assert!(kind.is_file(), "unexpected link in fixtures");
        let contents = fs::read_to_string(&path).unwrap();
        let sample = format!("{}\n{contents}", entry.file_name().to_string_lossy());
        assert!(!sample.contains("/home/"), "private home path in fixture");
        if let Some(user) = user {
            // A schema discriminator can coincide with an account name, as
            // can the prefix of a field (e.g. rootConversationId on CI).
            let discriminator = format!(r#""type":"{user}""#);
            assert!(
                !sample
                    .replace(&discriminator, "")
                    .split(|c: char| !c.is_alphanumeric() && !matches!(c, '-' | '_'))
                    .any(|word| word == user),
                "local username in fixture"
            );
        }
        assert!(
            !ids.iter().any(|id| sample.contains(id)),
            "local session id in fixture"
        );
        for (i, line) in contents.lines().enumerate() {
            assert!(
                serde_json::from_str::<serde_json::Value>(line).is_ok(),
                "invalid sample record at line {}",
                i + 1
            );
        }
        assert!(!contents.trim().is_empty(), "empty fixture");
    }
}

#[test]
fn fixtures_hold_no_private_data() {
    let user = env::var("USER").ok().filter(|u| !u.is_empty());
    inspect(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/parity")
            .as_path(),
        user.as_deref(),
        &local_ids(),
    );
}
