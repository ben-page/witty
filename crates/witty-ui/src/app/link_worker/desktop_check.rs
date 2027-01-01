//! Whether the desktop opener may get a file, and the desktop's apps that decide it. A hover's check and a click's are
//! the same ([`WorkerCore::refusal`]). A child of [`link_worker`](super).

use std::path::Path;
use std::sync::Arc;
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

/// Total time for one request's desktop queries. The filesystem has its own deadlines.
pub(super) const METADATA_TIMEOUT: Duration = Duration::from_secs(2);

/// Where a file type's default app comes from for a desktop check.
#[derive(Clone, Copy)]
pub(super) enum TypeApp {
    /// The [`APPS_TTL`] cache: a hover's check, which the click makes again.
    Cached(Instant),
    /// The desktop, asked afresh: a click's check, as a stale answer could hand the file to an app that runs it.
    Fresh(Instant),
}

impl TypeApp {
    /// The hover already spent some time querying the app. Give it back only the time reading
    /// the head. A click starts its desktop checks here, still within its original deadline.
    fn deadline(self, disk: Duration) -> Instant {
        match self {
            Self::Cached(until) => until + disk,
            Self::Fresh(until) => until.min(Instant::now() + METADATA_TIMEOUT),
        }
    }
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
        deadline: Instant,
    ) -> DesktopCheck {
        let Some(found) = found else {
            return DesktopCheck::NotAsked;
        };
        let kind = found.facts.kind;
        let wanted = match kind {
            FileKind::Text => asked,
            FileKind::Pdf | FileKind::Image | FileKind::Audio | FileKind::Video => true,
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
        let check = match self.refusal(path, found, TypeApp::Cached(deadline), now) {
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
    /// and a click both ask here. A click gets both default apps afresh under one deadline.
    ///
    /// - Text: no execute bit, no `#!`, no `.desktop` name or `[Desktop Entry]` line, and an `xdg-mime` type
    ///   whose default app is the default `text/plain` app (a hover can use the [`APPS_TTL`] cache);
    ///   [`desktop_refusal`]. A head that is gone fails: "it is no longer there".
    /// - PDF: require the header, application/pdf and safe document permissions and name.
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
            FileKind::Text | FileKind::Pdf => {
                let reading = Instant::now();
                let head = self
                    .head(&found.canonical, type_app)?
                    .ok_or_else(|| OpenFailure::Failed("it is no longer there".to_owned()))?;
                let deadline = type_app.deadline(reading.elapsed());
                // A timeout must not hide a refusal the mode, head, name or type already decides.
                let query = self.file_type(path, type_app, deadline);
                let mime = query.as_ref().ok().and_then(|t| t.as_deref());
                if kind == FileKind::Pdf {
                    let refusal = witty_preview::pdf_desktop_refusal(&head, &name, mime);
                    if refusal == Some(DesktopRefusal::UnknownType) {
                        query?;
                    }
                    return Ok(refusal);
                }
                if let Some(why) = desktop_refusal(head.mode, &head.head, &name, mime, None, None)
                    && why != DesktopRefusal::UnknownType
                {
                    return Ok(Some(why));
                }
                let Some(file_type) = query? else {
                    return Ok(Some(DesktopRefusal::UnknownType));
                };
                let mut app = |mime: &str| match type_app {
                    TypeApp::Cached(_) => self.default_app(mime, now, deadline),
                    TypeApp::Fresh(_) => self.queries.default_app(mime, deadline),
                };
                let Some(own_app) = app(&file_type)? else {
                    return Ok(Some(DesktopRefusal::UnknownType));
                };
                let text_app = if file_type == "text/plain" {
                    Some(own_app.clone())
                } else {
                    app("text/plain")?
                };
                Ok(desktop_refusal(
                    head.mode,
                    &head.head,
                    &name,
                    Some(&file_type),
                    Some(&own_app.id),
                    text_app.as_ref().map(|a| a.id.as_str()),
                ))
            }
            FileKind::Image | FileKind::Audio | FileKind::Video => {
                let query = self.file_type(path, type_app, type_app.deadline(Duration::ZERO));
                let mime = query.as_ref().ok().and_then(|t| t.as_deref());
                let refusal = media_desktop_refusal(kind, &name, mime);
                if refusal == Some(DesktopRefusal::UnknownType) {
                    query?;
                }
                Ok(refusal)
            }
            FileKind::Folder | FileKind::Other => Ok(None),
        }
    }

    /// The mode and first bytes of the file at `canonical`: with the checks' deadline in a core that has them.
    fn head(
        &mut self,
        canonical: &Path,
        type_app: TypeApp,
    ) -> Result<Option<FileHead>, OpenFailure> {
        if let (TypeApp::Fresh(deadline), Some(prober)) = (type_app, &mut self.clicks) {
            let files = Arc::clone(&self.files);
            let at = canonical.to_path_buf();
            return prober
                .run_canonical_until(&canonical.to_string_lossy(), deadline, move || {
                    files.head(&at)
                })
                .map_err(super::worker_core::disk_error)?
                .map_err(|e| OpenFailure::Failed(e.to_string()));
        }
        match &mut self.checks {
            Some(checks) => checks.head(canonical).map_err(|e| e.to_string()),
            None => self.files.head(canonical).map_err(|e| e.to_string()),
        }
        .map_err(OpenFailure::Failed)
    }

    /// The desktop's type for the file at `path`. A hover asks once for each look at the file, a click always.
    fn file_type(
        &mut self,
        path: &str,
        type_app: TypeApp,
        deadline: Instant,
    ) -> std::io::Result<Option<String>> {
        let hover = matches!(type_app, TypeApp::Cached(_));
        if hover && let Some(kept) = self.facts.file_type(path) {
            return Ok(kept.clone());
        }
        let file_type = self.queries.file_type(Path::new(path), deadline)?;
        if hover {
            self.facts.set_file_type(path, file_type.clone());
        }
        Ok(file_type)
    }

    /// The desktop's app for the file at `path` with `facts`. A PDF's and a media file's is the one for the desktop's
    /// own type: the sniffed one can be wider (`audio/ogg` for `audio/x-vorbis+ogg`) and have another app. Asking for
    /// the type reads the file, so with [`Unmade::Leave`] only a kept one counts; with none, no app is named.
    pub(super) fn app_for(
        &mut self,
        path: &str,
        facts: &FileFacts,
        unmade: Unmade,
        now: Instant,
        deadline: Instant,
    ) -> Option<DesktopApp> {
        let file_type;
        let mime = match facts.kind {
            // The editor table keys on the default text app, whatever the file's own type.
            FileKind::Text => "text/plain",
            FileKind::Pdf | FileKind::Image | FileKind::Audio | FileKind::Video => {
                file_type = match unmade {
                    Unmade::Make => self
                        .file_type(path, TypeApp::Cached(deadline), deadline)
                        .unwrap_or_default(),
                    Unmade::Leave => self.facts.file_type(path).cloned().flatten(),
                };
                file_type.as_deref()?
            }
            FileKind::Folder | FileKind::Other => return None,
        };
        self.default_app(mime, now, deadline).unwrap_or_default()
    }

    /// The desktop's default app for `mime`, from the cache while the answer is younger than [`APPS_TTL`] at `now`.
    fn default_app(
        &mut self,
        mime: &str,
        now: Instant,
        deadline: Instant,
    ) -> std::io::Result<Option<DesktopApp>> {
        if let Some((at, app)) = self.apps.get(mime)
            && now.saturating_duration_since(*at) < APPS_TTL
        {
            return Ok(app.clone());
        }
        let app = self.queries.default_app(mime, deadline)?;
        self.apps.insert(mime.to_owned(), (now, app.clone()));
        Ok(app)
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
