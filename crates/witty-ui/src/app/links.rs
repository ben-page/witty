//! The link under the pointer in the window: asking the server what is under the pointer, taking its
//! answers and the link worker's, the grid's underline and the hand pointer. The state and its
//! rules are `crate::links`; the worker is `link_worker`; the pill is `link_pill`.
//!
//! Plain hover only underlines. With Ctrl held the link is armed: its text and underline take the
//! accent, the pointer is a hand, and a pill under its first cell says what Ctrl+click will open.
//! Ctrl+click opens it ([`ClientApp::open_link`]) by the same plan the pill showed, through the
//! worker; a terminal editor's new tab (a `Launch`) is sent once the worker has checked its file.
//! Nothing here touches the file system or the desktop: the worker does.

use std::time::Instant;

use egui::{CursorIcon, LayerId, Pos2};
use witty_config::LinksSettings;
use witty_platform::{DesktopApp, EditorEnv, EditorSetting, OpenPlan, plan_open};
use witty_preview::{FileFacts, FileKind};
use witty_protocol::{
    ClientMsg, LaunchCwd, LaunchPlace, LaunchSpec, LinkTargetView, LinkView, TerminalId, WireName,
    WireVec,
};

use super::link_worker::{Job, OPEN_TIMEOUT, Open, OpenFailure, Origin, Reply};
use super::windows::launch_notice;
use super::{ClientApp, EditorVars};
use crate::cell::Cell;
use crate::links::{Answer, DesktopCheck, Hover, not_for_desktop_notice, open_failure_notice};
use crate::profiles::wire_args;
use crate::term_view::range_cells;

/// The `[links] editor` and `editor_in_tab` settings as `plan_open` takes them: `"auto"` is `Auto`
/// whatever the switch; a template runs in a tab when `editor_in_tab` is set.
fn editor_setting(links: &LinksSettings) -> EditorSetting<'_> {
    let editor = links.editor.as_str();
    if editor == "auto" {
        EditorSetting::Auto
    } else if links.editor_in_tab {
        EditorSetting::TemplateInTab(editor)
    } else {
        EditorSetting::Template(editor)
    }
}

impl ClientApp {
    /// The pointer moved to `pos`: asks about the cell under it when it is over a terminal's grid
    /// (on the panes' layer), and drops the hover when it is not.
    pub(super) fn link_pointer_at(&mut self, pos: Pos2, layer: LayerId) {
        let over = self
            .on_panes(pos, layer)
            .then(|| self.pane_at(pos))
            .flatten()
            .filter(|(_, inner)| inner.contains(pos))
            .and_then(|(term, _)| Some((term, self.cell(term, pos)?)));
        match over {
            Some((term, cell)) => self.link_hover_moved(term, cell),
            None => self.drop_link_hover(),
        }
    }

    /// The pointer is over cell `cell` of `term`: sends a `LinkAt` when the cell is
    /// new and outside the hover's ranges.
    pub(super) fn link_hover_moved(&mut self, term: TerminalId, cell: Cell) {
        let Some(at) = self.pos_of(term, cell) else {
            self.drop_link_hover();
            return;
        };
        if self.links.moved(term, cell, at) {
            let request = self.next_request_id();
            self.links.requested(term, request);
            self.send(ClientMsg::LinkAt { term, request, at });
        }
    }

    /// Drops the hover; nothing is asked again until the pointer moves.
    pub(super) fn drop_link_hover(&mut self) {
        self.links.drop_hover();
    }

    /// Ctrl is held or not, as of this frame: arms or disarms the hover.
    pub(super) fn link_ctrl(&mut self, ctrl: bool) {
        self.links.set_ctrl(ctrl);
    }

    /// Takes the server's answer to a `LinkAt`.
    ///
    /// The answer may arrive a frame before the `TermUpdate` the server built from the same engine
    /// state (output that redrew the link's row). If that update changes the link's cells or moves
    /// its rows, it drops the hover, or the file waiting on the worker, when it is applied, so a
    /// stale underline lasts at most until it; one that redraws the same text keeps it.
    pub(super) fn apply_link(&mut self, term: TerminalId, request: u32, link: Option<LinkView>) {
        let cells_of = |link: &LinkView| {
            self.mirror.term(term).map_or_else(Vec::new, |v| {
                link.ranges
                    .iter()
                    .filter_map(|r| range_cells(*r, &v.row_starts, v.grid.cols()))
                    .collect()
            })
        };
        match self.links.answer(term, request, link, cells_of) {
            Answer::Ignore => {}
            Answer::Facts(path) => {
                let desktop_check = self.wants_desktop_check(&path);
                self.link_worker.send(Job::Facts {
                    term,
                    request,
                    path,
                    desktop_check,
                });
            }
            Answer::Hover(link) => self.show_link(term, link, None, None, DesktopCheck::NotAsked),
        }
    }

    /// Shows `link` in `term` as the hover, with its visible cells as the screen is now.
    fn show_link(
        &mut self,
        term: TerminalId,
        link: LinkView,
        facts: Option<FileFacts>,
        app: Option<DesktopApp>,
        desktop: DesktopCheck,
    ) {
        let Some(v) = self.mirror.term(term) else {
            return;
        };
        let cells = link
            .ranges
            .iter()
            .filter_map(|r| range_cells(*r, &v.row_starts, v.grid.cols()))
            .collect();
        self.links.set_hover(term, link, facts, app, desktop, cells);
    }

    /// Applies the link worker's replies that arrived (each frame, from `logic`).
    pub(super) fn drain_link_worker(&mut self) {
        while let Some(reply) = self.link_worker.try_recv() {
            match reply {
                Reply::RelaunchFailed { ticket, error } => self.relaunch_failed(&ticket, &error),
                Reply::ScreenshotSaved { result } => self.screenshot_saved(result),
                Reply::Launched { shows, result } => {
                    if let Err(e) = self.launch_answered(&shows, result) {
                        self.show_notice(launch_notice(&shows, &e));
                    }
                }
                Reply::Facts {
                    term,
                    request,
                    facts,
                    app,
                    editor,
                    desktop,
                } => {
                    // The login shell's editor stands in only for a window started with neither.
                    if let Some(vars) = editor
                        && self.editor_env.visual.is_none()
                        && self.editor_env.editor.is_none()
                    {
                        self.editor_env = EditorVars {
                            visual: vars.visual,
                            editor: vars.editor,
                        };
                    }
                    if let Some(link) = self.links.facts(term, request, facts.as_ref()) {
                        self.show_link(term, link, facts, app, desktop);
                        self.ctx.request_repaint();
                    }
                }
                // The terminal closed while the worker checked: its folder is gone, so no tab.
                Reply::Opened {
                    open: Open::InTab { term, .. },
                    origin: Origin::Link,
                    result: Ok(()),
                } if self.mirror.term(term).is_none() => {}
                Reply::Opened {
                    open:
                        Open::InTab {
                            argv,
                            term,
                            file,
                            deadline,
                        },
                    origin: Origin::Link,
                    result: Ok(()),
                } => {
                    // `profile` names a configured profile (Recently closed reopens by it), so an
                    // editor's name stays out of it. An argument over its cap is refused, never cut.
                    match wire_args(&argv) {
                        Ok(_) if Instant::now() >= deadline => {
                            self.show_notice(open_failure_notice(
                                &file,
                                true,
                                "the file check expired",
                                self.profiles.home.as_deref(),
                            ));
                        }
                        Ok(command) => self.send(ClientMsg::Launch {
                            spec: LaunchSpec {
                                profile: WireName::default(),
                                command,
                                cwd: LaunchCwd::FromTerminal(term),
                                env: WireVec::default(),
                                shell_integration: false,
                                agent: None,
                            },
                            place: LaunchPlace::NewTab,
                        }),
                        Err(e) => self.show_notice(format!("Not launched: {e}")),
                    }
                }
                Reply::Opened { result: Ok(()), .. } => {}
                Reply::Opened {
                    open,
                    origin: Origin::Link,
                    result: Err(OpenFailure::NotForDesktop { text }),
                } => {
                    let notice =
                        not_for_desktop_notice(open.target(), text, self.profiles.home.as_deref());
                    self.show_notice(notice);
                }
                Reply::Opened {
                    open,
                    origin: Origin::Link,
                    result: Err(OpenFailure::Failed(e)),
                } => {
                    let path = !matches!(open, Open::Url(_));
                    let notice =
                        open_failure_notice(open.target(), path, &e, self.profiles.home.as_deref());
                    self.show_notice(notice);
                }
                Reply::Opened {
                    origin: Origin::UserGuides,
                    result: Err(e),
                    ..
                } => self.user_guides_failed(&e),
            }
        }
    }

    /// Shows the hover in its terminal's grid and clears it elsewhere. The grid's copy changes only
    /// when the hover or its look does. A hover whose terminal is no longer drawn (another tab is
    /// shown, the scratch terminal was hidden) is dropped.
    pub(super) fn sync_link_view(&mut self) {
        let mirror = &self.mirror;
        if self
            .links
            .hover()
            .is_some_and(|h| mirror.pane(h.term).is_none())
        {
            self.links.drop_hover();
        }
        let want = self.links.hover().map(|h| (h.term, &h.cells, h.look()));
        for (t, v) in self.mirror.terms_mut() {
            let want = want.filter(|(term, _, _)| *term == t);
            let same = match (&v.grid.link, want) {
                (None, None) => true,
                (Some((cells, look)), Some((_, want_cells, want_look))) => {
                    cells == want_cells && *look == want_look
                }
                _ => false,
            };
            if !same {
                v.grid.link = want.map(|(_, cells, look)| (cells.clone(), look));
            }
        }
    }

    /// The armed link at cell `cell` of `term`, if the pointer is on one with Ctrl
    /// held.
    pub(super) fn armed_link_at(&self, term: TerminalId, cell: Cell) -> Option<&Hover> {
        let cols = self.mirror.term(term)?.grid.cols();
        self.links
            .hover()
            .filter(|h| h.armed && h.term == term && h.covers(cell, cols))
    }

    /// Shows the hand over an armed link, unless a resize cursor is already set (run after
    /// `resize_cursor`).
    pub(super) fn link_cursor(&self) {
        let armed = self.links.hover().is_some_and(|h| h.armed);
        if armed && self.ctx.output(|o| o.cursor_icon) == CursorIcon::Default {
            self.ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
    }

    /// How a text file `hover` names opens: `plan_open` by the `[links] editor` setting,
    /// `$VISUAL`/`$EDITOR` and the desktop's text app the worker named with the hover's facts.
    /// `None` when `hover` is not a text file. The pill and Ctrl+click both ask here, so they agree.
    /// A missing text app can also mean its lookup timed out. The plan can still name the desktop
    /// opener, which needs fresh checks at the click before it gets the file.
    pub(super) fn text_plan(&self, hover: &Hover) -> Option<OpenPlan> {
        let LinkTargetView::File { path, line, col } = &hover.link.target else {
            return None;
        };
        if hover.facts.as_ref().map(|f| f.kind) != Some(FileKind::Text) {
            return None;
        }
        let env = EditorEnv {
            visual: self.editor_env.visual.as_deref(),
            editor: self.editor_env.editor.as_deref(),
            desktop_text_app: hover.app.as_ref().map(|a| a.id.as_str()),
        };
        let setting = editor_setting(&self.settings.get().links);
        Some(plan_open(setting, &env, path, *line, *col))
    }

    /// Whether the worker should check a text file at `path` for the desktop opener with its facts:
    /// `plan_open`, by the window's setting and `$VISUAL`/`$EDITOR` alone, would hand it to the desktop. The
    /// worker, which names the text app and the login shell's editor, then runs the check only if they
    /// name no editor either. With an editor the worker skips the file type check, though it can
    /// still ask for the text app.
    pub(super) fn wants_desktop_check(&self, path: &str) -> bool {
        let env = EditorEnv {
            visual: self.editor_env.visual.as_deref(),
            editor: self.editor_env.editor.as_deref(),
            desktop_text_app: None,
        };
        let setting = editor_setting(&self.settings.get().links);
        matches!(
            plan_open(setting, &env, path, None, None),
            OpenPlan::Desktop
        )
    }

    /// Whether `hover`'s file is for the desktop opener, which the worker found won't take it: a text
    /// file whose plan is the desktop ([`Self::text_plan`]: an editor always wins), or an image, audio
    /// or video file, checked `Refused`. `Some(text)`, `text` for a text file; `None` otherwise. The
    /// pill and Ctrl+click both ask here: the pill says so, and the click sends nothing.
    pub(super) fn refused_for_desktop(&self, hover: &Hover) -> Option<bool> {
        if hover.desktop != DesktopCheck::Refused {
            return None;
        }
        match hover.facts.as_ref().map(|f| f.kind)? {
            FileKind::Text => {
                matches!(self.text_plan(hover), Some(OpenPlan::Desktop)).then_some(true)
            }
            FileKind::Image | FileKind::Audio | FileKind::Video => Some(false),
            FileKind::Folder | FileKind::Other => None,
        }
    }

    /// Opens `hover`'s link (a Ctrl+click on it), as its pill says:
    /// - a URL: the browser, through the worker;
    /// - a text file: the plan's editor in a new tab in the clicked terminal's folder (sent once the
    ///   worker has checked the file), or detached through the worker, or the desktop opener through
    ///   the worker (never for a script, a `.desktop` file or an executable);
    /// - an image, audio or video file, or a folder: the desktop opener, through the worker;
    /// - a file the pill says the desktop won't take ([`Self::refused_for_desktop`]), any other file,
    ///   or a refused link: nothing.
    ///
    /// The worker checks a file again before the desktop gets it; a failure comes back as a notice.
    pub(super) fn open_link(&mut self, hover: &Hover) {
        if self.refused_for_desktop(hover).is_some() {
            return;
        }
        let kind = hover.facts.as_ref().map(|f| f.kind);
        let deadline = Instant::now() + OPEN_TIMEOUT;
        let open = match (&hover.link.target, kind) {
            (LinkTargetView::Url(url), _) => Open::Url(url.to_string()),
            (LinkTargetView::File { path, .. }, Some(FileKind::Text)) => {
                match self.text_plan(hover) {
                    Some(OpenPlan::InTab { argv, .. }) => Open::InTab {
                        deadline,
                        argv,
                        file: path.to_string(),
                        term: hover.term,
                    },
                    Some(OpenPlan::Detached { argv, .. }) => Open::Editor {
                        deadline,
                        argv,
                        file: path.to_string(),
                    },
                    Some(OpenPlan::Desktop) | None => Open::Path {
                        deadline,
                        path: path.to_string(),
                        kind: FileKind::Text,
                    },
                }
            }
            (
                LinkTargetView::File { path, .. },
                Some(
                    kind @ (FileKind::Image | FileKind::Audio | FileKind::Video | FileKind::Folder),
                ),
            ) => Open::Path {
                deadline,
                path: path.to_string(),
                kind,
            },
            // `Other`, a file never checked, or a refused link.
            (LinkTargetView::File { .. }, Some(FileKind::Other) | None)
            | (LinkTargetView::RefusedScheme(_) | LinkTargetView::RefusedHost(_), _) => return,
        };
        self.link_worker.send(Job::Open {
            open,
            origin: Origin::Link,
        });
    }
}
