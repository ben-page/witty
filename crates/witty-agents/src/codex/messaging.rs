//! How Codex takes part in messages between agents.

use std::ffi::OsStr;
use std::path::Path;

use witty_core::{AgentMessaging, AgentSessionId, CallerId, ForegroundProcess};

use super::{CodexAdapter, uuid};

/// The CLI's name on `PATH`.
const PROGRAM: &str = "codex";
/// What Linux adds to a running executable's path once an update replaced the file.
const DELETED_MARK: &str = " (deleted)";

/// One shared server can run the threads of many terminals, so a call names its thread. `codex queue` (0.149.0 and later)
/// stores a message that the thread takes when it is idle. Its success says only that the message is stored.
impl AgentMessaging for CodexAdapter {
    fn caller(&self) -> CallerId {
        CallerId::Session
    }

    fn waits(&self) -> bool {
        false
    }

    fn wake(
        &self,
        session: &AgentSessionId,
        process: Option<&ForegroundProcess>,
        notice: &str,
    ) -> Option<Vec<String>> {
        uuid(session.as_str()).then(|| {
            vec![
                program(process.and_then(|p| p.exe.as_deref())),
                "queue".to_owned(),
                "--thread".to_owned(),
                session.to_string(),
                "--message".to_owned(),
                notice.to_owned(),
            ]
        })
    }
}

/// The CLI that `exe` is, the running agent's executable, so that the same version takes the message. The name on `PATH`
/// for any other: an npm install runs in `node`.
fn program(exe: Option<&str>) -> String {
    exe.map(|exe| exe.strip_suffix(DELETED_MARK).unwrap_or(exe))
        .filter(|exe| {
            let path = Path::new(exe);
            path.is_absolute() && path.file_name() == Some(OsStr::new(PROGRAM))
        })
        .unwrap_or(PROGRAM)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use witty_core::MESSAGE_NOTICE;

    use super::*;

    const THREAD: &str = "01234567-89ab-7def-8012-3456789abcde";

    fn wake(session: &str, exe: Option<&str>) -> Option<Vec<String>> {
        let p = ForegroundProcess {
            exe: exe.map(str::to_owned),
            ..ForegroundProcess::default()
        };
        let session = AgentSessionId::new(session).unwrap();
        CodexAdapter::new(None).wake(&session, Some(&p), MESSAGE_NOTICE)
    }

    #[test]
    fn the_notice_is_queued_for_the_thread() {
        assert_eq!(
            wake(THREAD, Some("/opt/codex/bin/codex")).unwrap(),
            [
                "/opt/codex/bin/codex",
                "queue",
                "--thread",
                THREAD,
                "--message",
                MESSAGE_NOTICE
            ]
        );
    }

    #[test]
    fn only_a_uuid_is_a_thread() {
        for id in ["s-1", "--last", "01234567-89ab-7def-8012-3456789abcdeX"] {
            assert_eq!(wake(id, None), None, "{id}");
        }
    }

    /// An npm install runs in `node`, and an update leaves the running file deleted.
    #[test]
    fn the_program_is_the_running_codex_or_the_one_on_the_path() {
        for (exe, program) in [
            (Some("/opt/codex/bin/codex"), "/opt/codex/bin/codex"),
            (
                Some("/opt/codex/bin/codex (deleted)"),
                "/opt/codex/bin/codex",
            ),
            (Some("/usr/bin/node"), "codex"),
            (Some("bin/codex"), "codex"),
            (None, "codex"),
        ] {
            assert_eq!(wake(THREAD, exe).unwrap()[0], program, "{exe:?}");
        }
    }
}
