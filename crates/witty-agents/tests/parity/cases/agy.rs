use std::sync::Arc;

use super::{command, executable, scenario};
use crate::case::{ActivitySource, Expect, Mark, ParityCase, Row};
use crate::support::HOOK_COMMAND;
use witty_agents::AntigravityAdapter;

pub fn agy() -> ParityCase {
    let session = "cccc0004-cccc-4ccc-8ccc-000000000004";
    let mut wrapper = command(&["wrapper", "agy"]);
    wrapper.open_files.push(format!(
        "/work/gemini/antigravity-cli/presence/{session}.lock"
    ));
    ParityCase {
        name: "Antigravity",
        adapter: Arc::new(AntigravityAdapter::new(
            Some("/work/gemini".into()),
            HOOK_COMMAND.map(String::from).to_vec(),
        )),
        mark: |row| match row {
            Row::BuiltinProfile => Mark::KnownGap(744),
            Row::DetectByStatus
            | Row::FileRoots
            | Row::DetectByProfile
            | Row::DetectByProcess
            | Row::DetectHoweverLaunched
            | Row::DetectByHook
            | Row::SessionAndTitle
            | Row::Resume
            | Row::BehindShell => Mark::Supported,
            Row::ActivityFromFiles | Row::ActivityFromHooks => Mark::KnownGap(747),
            Row::LaunchHooks | Row::GlobalHooks => Mark::KnownGap(748),
            Row::UserDocs => Mark::KnownGap(749),
        },
        expect: Expect {
            id: "antigravity",
            display_name: "Antigravity",
            processes: vec![command(&["agy"]), executable("/opt/bin/agy")],
            launched: vec![wrapper, executable("/usr/local/bin/agy")],
            not_agents: vec![
                command(&["wrapper", "agy"]),
                command(&["agy", "--print"]),
                command(&["agy", "server"]),
                command(&["bash"]),
            ],
            session,
            status_report: Some(witty_core::StatusReport {
                state: witty_core::ReportState::Working,
                app: Some("antigravity".into()),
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

#[test]
fn remote_rename_and_brief_reports_use_only_the_root_status_title() {
    use witty_core::{DetectContext, Detection};
    let mut case = agy();
    assert_eq!(
        case.adapter.detect(&DetectContext {
            status_app: Some("antigravity".into()),
            ..Default::default()
        }),
        Detection::ByStatusApp
    );
    for title in [Some("renamed"), None] {
        case.expect.status_report.as_mut().unwrap().title = title.map(str::to_owned);
        assert_eq!(crate::rows::observed_title(&case, &[]).as_deref(), title);
    }
}
