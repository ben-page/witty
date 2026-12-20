use std::sync::Arc;

use super::{command, executable, scenario};
use crate::case::{ActivitySource, Expect, Mark, ParityCase, Row};
use witty_agents::GenericAdapter;

pub fn agy() -> ParityCase {
    let session = "cccc0004-cccc-4ccc-8ccc-000000000004";
    ParityCase {
        name: "Antigravity",
        adapter: Arc::new(GenericAdapter::new()),
        mark: |row| match row {
            Row::DetectByStatus | Row::FileRoots => Mark::Supported,
            Row::BuiltinProfile => Mark::KnownGap(744),
            Row::DetectByProfile
            | Row::DetectByProcess
            | Row::DetectHoweverLaunched
            | Row::DetectByHook
            | Row::BehindShell => Mark::KnownGap(745),
            Row::SessionAndTitle | Row::Resume => Mark::KnownGap(746),
            Row::ActivityFromFiles | Row::ActivityFromHooks => Mark::KnownGap(747),
            Row::LaunchHooks | Row::GlobalHooks => Mark::KnownGap(748),
            Row::UserDocs => Mark::KnownGap(749),
        },
        expect: Expect {
            id: "agy",
            display_name: "Antigravity",
            processes: vec![command(&["agy"]), executable("/opt/bin/agy")],
            launched: vec![
                command(&["wrapper", "agy"]),
                executable("/usr/local/bin/agy"),
            ],
            not_agents: vec![
                command(&["agy", "--print"]),
                command(&["agy", "server"]),
                command(&["bash"]),
            ],
            session,
            status_report: Some(witty_core::StatusReport {
                state: witty_core::ReportState::Working,
                app: Some("agy".into()),
                id: None,
                title: Some("parity sample".into()),
                msg: None,
            }),
            resume: vec!["agy".into(), "--conversation".into(), session.into()],
            settings_path: Some("/work/gemini/config/hooks.json".into()),
            settings: include_bytes!("../../fixtures/parity/agy/hooks.json"),
            activity_source: ActivitySource::HooksOnly,
            secrets: vec![
                "/work/gemini/antigravity-cli/gemini-credentials.json".into(),
                "/work/gemini/antigravity-cli/oauth_creds.json".into(),
                "/work/gemini/oauth_creds.json".into(),
            ],
            ..scenario(include_str!("../../fixtures/parity/agy/hooks.jsonl"), 10)
        },
    }
}
