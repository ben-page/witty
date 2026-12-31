//! Prepare the document and the optional browser action away from the render loop.
use super::picture::Picture;
use super::{Answer, Browser, Document, Loaded, Read, Source, TIMEOUT};
use crate::app::link_worker::html_browser;
use crate::links::push_shown;
use crossbeam_channel::{Receiver, Sender, bounded};
use egui::Context;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;
use witty_platform::{Desktop, DesktopQueries};
use witty_preview::FileReader;

impl Read {
    fn load(&self, files: &dyn FileReader, queries: &mut DesktopQueries, ctx: &Context) -> Answer {
        let limit = ctx.input(|i| i.max_texture_side);
        let (shown_path, line) = match &self.source {
            Source::Inline(image) => {
                let image = image
                    .decode()
                    .filter(|i| i.width() <= limit && i.height() <= limit)
                    .ok_or("Couldn’t preview this image. It may be damaged or too large.")?;
                return Ok(Loaded::Image(Picture::inline(ctx, image)));
            }
            Source::Image { path } => {
                let image = files
                    .image_preview(Path::new(path), limit)
                    .map_err(|_| "Couldn’t read this image.")?
                    .ok_or(
                        "Couldn’t preview this image. It may be missing, damaged or too large.",
                    )?;
                return Ok(Loaded::Image(Picture::new(ctx, &image)));
            }
            Source::Text { path, line } => (path, *line),
        };
        let path = Path::new(shown_path);
        if let Ok(Some((source, stamp))) = files.html_preview(path) {
            let mut shown = String::new();
            push_shown(&mut shown, shown_path);
            // An escaped or abbreviated name cannot authorize active content.
            let browser = (shown == *shown_path)
                .then(|| {
                    html_browser(queries, path, Instant::now() + TIMEOUT)
                        .ok()
                        .flatten()
                })
                .flatten()
                .map(|app| {
                    let mut warning = String::new();
                    push_shown(&mut warning, &app.name);
                    warning.push_str(" can run scripts and contact websites.");
                    Box::new(Browser {
                        stamp,
                        handler: app.id,
                        warning,
                    })
                });
            return Ok(Loaded::Text {
                doc: Document::new(&source, false, line),
                browser,
            });
        }
        let source = files
            .text_preview(path)
            .map_err(|_| "Couldn’t read this file.")?
            .ok_or("This file is missing or no longer contains UTF-8 text.")?;
        let markdown = path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| {
                ["md", "markdown", "mdown", "mkd"]
                    .iter()
                    .any(|s| ext.eq_ignore_ascii_case(s))
            });
        // A line number refers to the source, including blank lines and markup.
        Ok(Loaded::Text {
            browser: None,
            doc: Document::new(&source, markdown && line.is_none(), line),
        })
    }
}

/// One active read and at most one pending path per window, even on a stuck mount.
pub(super) struct Worker {
    pub(super) jobs: Sender<Read>,
    pub(super) pending: Receiver<Read>,
}

impl Worker {
    pub(super) fn spawn(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ctx: Context,
    ) -> Option<Self> {
        let (jobs, pending) = bounded::<Read>(1);
        let rx = pending.clone();
        std::thread::Builder::new()
            .name("witty-text-preview".into())
            .spawn(move || {
                let mut queries = DesktopQueries::new(desktop);
                for read in rx {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        read.load(&*files, &mut queries, &ctx)
                    }))
                    .unwrap_or(Err("Couldn’t prepare this preview."));
                    if read.reply.send(result).is_ok() {
                        ctx.request_repaint();
                    }
                }
            })
            .ok()?;
        Some(Self { jobs, pending })
    }
}
