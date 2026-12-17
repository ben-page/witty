//! Whether the desktop opener may get a file, and the desktop's apps that decide it. A hover's check and a click's are
//! the same ([`WorkerCore::refusal`]). A child of [`link_worker`](super).

use std::path::Path;
use std::time::{Duration, Instant};

use witty_platform::{DesktopApp, EditorEnv, EditorSetting, OpenPlan, ShellEditor, plan_open};
use witty_preview::{
    DesktopRefusal, FileFacts, FileHead, FileKind, desktop_refusal, media_desktop_refusal,
};

use super::WorkerCore;
use super::checks::Found;
use super::jobs::OpenFailure;
use crate::links::DesktopCheck;

/// How long a type's default app is reused: a changed default app is seen this soon.
pub(super) const APPS_TTL: Duration = Duration::from_secs(30);

/// Where a file type's default app comes from for a desktop check.
#[derive(Clone, Copy)]
pub(super) enum TypeApp {
    /// The [`APPS_TTL`] cache: a hover's check, which the click makes again.
    Cached,
    /// The desktop, asked afresh: a click's check, as a stale answer could hand the file to an app that runs it.
    Fresh,
}

/// What a hover does when no desktop check it can use is kept with its file's facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unmade {
    /// It makes one.
    Make,
    /// It goes without: the check would read a file that is slow to answer. A kept `Refused` is no use to it: the
    /// slow file may have caused it (`xdg-mime` gave no answer in time), and with it the click would do nothing.
    Leave,
}

impl WorkerCore {
    /// Whether a hover's file `path`, checked to be `found`, may go to the desktop opener: checked for an
    /// image, audio or video file always, and for a text file when `asked` (no editor would open it). The
    /// check is cached with the facts, so a facts job answered from the cache makes none; one that asks after
    /// cached facts without a check makes it then, if `unmade` says so. [`Unmade::Leave`] gives a kept `Opens` alone.
    /// A check that cannot run (the file's head unreadable, or not read in time) is `NotAsked`: the click's own check
    /// then says why.
    pub(super) fn desktop_check(
        &mut self,
        path: &str,
        found: Option<&Found>,
        asked: bool,
        unmade: Unmade,
        now: Instant,
    ) -> DesktopCheck {
        let Some(found) = found else {
            return DesktopCheck::NotAsked;
        };
        let kind = found.facts.kind;
        let wanted = match kind {
            FileKind::Text => asked,
            FileKind::Image | FileKind::Audio | FileKind::Video => true,
            FileKind::Folder | FileKind::Other => false,
        };
        if !wanted {
            return DesktopCheck::NotAsked;
        }
        // The entry `found` came from, or was just put in.
        match (self.facts.desktop(path), unmade) {
            (Some(DesktopCheck::Opens), _) => return DesktopCheck::Opens,
            (_, Unmade::Leave) => return DesktopCheck::NotAsked,
            (Some(DesktopCheck::Refused), Unmade::Make) => return DesktopCheck::Refused,
            (Some(DesktopCheck::NotAsked) | None, Unmade::Make) => {}
        }
        let check = match self.refusal(path, found, TypeApp::Cached, now) {
            Ok(None) => DesktopCheck::Opens,
            Ok(Some(why)) => {
                tracing::debug!(?why, ?kind, "a hovered file is not for the desktop");
                DesktopCheck::Refused
            }
            Err(e) => {
                tracing::debug!(error = %e, "a hovered file's desktop check could not run");
                DesktopCheck::NotAsked
            }
        };
        self.facts.set_desktop(path, check);
        check
    }

    /// Why the file `path`, checked to be `found`, may not go to the desktop opener; `None` when it may. A hover
    /// and a click both ask here, so they run the same checks; only the type's default app comes from
    /// `type_app`.
    ///
    /// - Text: no execute bit, no `#!`, no `.desktop` name or `[Desktop Entry]` line, and an `xdg-mime` type
    ///   whose default app is the default `text/plain` app (that one from the [`APPS_TTL`] cache);
    ///   [`desktop_refusal`]. A head that is gone fails: "it is no longer there".
    /// - Image, audio or video: no `.desktop` name, and an `xdg-mime` type of `kind`'s own top type, not
    ///   `image/svg+xml`; [`media_desktop_refusal`]. No execute-bit check (FAT and NTFS mark every file so).
    /// - A folder, or another file: `None` (a folder goes as it is; another file never gets here).
    ///
    /// No answer from `xdg-mime` refuses.
    pub(super) fn refusal(
        &mut self,
        path: &str,
        found: &Found,
        type_app: TypeApp,
        now: Instant,
    ) -> Result<Option<DesktopRefusal>, OpenFailure> {
        let kind = found.facts.kind;
        let name = Path::new(path)
            .file_name()
            .map_or_else(Default::default, |n| n.to_string_lossy());
        match kind {
            FileKind::Text => {
                let head = self
                    .head(&found.canonical)?
                    .ok_or_else(|| OpenFailure::Failed("it is no longer there".to_owned()))?;
                let file_type = self.desktop.file_type(Path::new(path));
                let own_app = match (file_type.as_deref(), type_app) {
                    (None, _) => None,
                    (Some(t), TypeApp::Cached) => self.default_app(t, now),
                    (Some(t), TypeApp::Fresh) => self.desktop.default_app(t),
                };
                let text_app = self.default_app("text/plain", now);
                Ok(desktop_refusal(
                    head.mode,
                    &head.head,
                    &name,
                    file_type.as_deref(),
                    own_app.as_ref().map(|a| a.id.as_str()),
                    text_app.as_ref().map(|a| a.id.as_str()),
                ))
            }
            FileKind::Image | FileKind::Audio | FileKind::Video => {
                let file_type = self.desktop.file_type(Path::new(path));
                Ok(media_desktop_refusal(kind, &name, file_type.as_deref()))
            }
            FileKind::Folder | FileKind::Other => Ok(None),
        }
    }

    /// The mode and first bytes of the file at `canonical`: with the checks' deadline in a core that has them.
    fn head(&mut self, canonical: &Path) -> Result<Option<FileHead>, OpenFailure> {
        match &mut self.checks {
            Some(checks) => checks.head(canonical).map_err(|e| e.to_string()),
            None => self.files.head(canonical).map_err(|e| e.to_string()),
        }
        .map_err(OpenFailure::Failed)
    }

    /// The desktop's app for a file with `facts`.
    pub(super) fn app_for(&mut self, facts: &FileFacts, now: Instant) -> Option<DesktopApp> {
        let mime = match facts.kind {
            // The editor table keys on the default text app, whatever the file's own type.
            FileKind::Text => "text/plain",
            FileKind::Image | FileKind::Audio | FileKind::Video => facts.mime.as_deref()?,
            FileKind::Folder | FileKind::Other => return None,
        };
        self.default_app(mime, now)
    }

    /// The desktop's default app for `mime`, from the cache while the answer is younger than [`APPS_TTL`] at `now`.
    fn default_app(&mut self, mime: &str, now: Instant) -> Option<DesktopApp> {
        if let Some((at, app)) = self.apps.get(mime)
            && now.saturating_duration_since(*at) < APPS_TTL
        {
            return app.clone();
        }
        let app = self.desktop.default_app(mime);
        self.apps.insert(mime.to_owned(), (now, app.clone()));
        app
    }
}

/// Whether a text file `path` would go to the desktop opener, not an editor, given the login shell's
/// `editor` and the default text `app`. The window's own setting and variables have named no editor.
///
/// The window plans the same with what it knows: it asks for this check only when its setting is `auto`, and the worker
/// asks the login shell only when the window has neither `$VISUAL` nor `$EDITOR` (a blank one counts as set), so the
/// worker never knows an editor the window won't use.
pub(super) fn goes_to_desktop(
    path: &str,
    app: Option<&DesktopApp>,
    editor: Option<&ShellEditor>,
) -> bool {
    let env = EditorEnv {
        visual: editor.and_then(|e| e.visual.as_deref()),
        editor: editor.and_then(|e| e.editor.as_deref()),
        desktop_text_app: app.map(|a| a.id.as_str()),
    };
    matches!(
        plan_open(EditorSetting::Auto, &env, path, None, None),
        OpenPlan::Desktop
    )
}
