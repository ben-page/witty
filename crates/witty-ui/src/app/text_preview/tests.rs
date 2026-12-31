//! Text and Markdown use the same bounded preview worker.
use super::*;
use witty_preview::TextPreview;

#[test]
fn markdown_is_readable_without_executing_html_or_fetching_images() {
    let doc = Document::new(&TextPreview {
        text: "# Title\n\n- **one** and `two`\n- ![alt](https://example.org/img)\n\n<div>hello</div>".into(),
        truncated: false,
    }, true, None);
    let text = doc
        .chunks
        .iter()
        .map(|chunk| chunk.job.text.as_str())
        .collect::<String>();
    assert!(text.starts_with("Title"));
    assert_eq!(doc.chunks[1].marker.as_deref(), Some("•"));
    assert!(text.contains("one and two"));
    assert!(text.contains("alt"));
    assert!(text.contains("<div>hello</div>"));
    assert!(!text.contains("https://"));
}

#[test]
fn source_keeps_markup_and_starts_a_chunk_at_the_requested_line() {
    let doc = Document::new(
        &TextPreview {
            text: "intro\n# Title\nrest".into(),
            truncated: true,
        },
        false,
        Some(2),
    );
    assert!(doc.truncated);
    assert_eq!(doc.chunks[doc.start].job.text, "# Title\nrest");
}

#[test]
fn text_preview_draws_a_real_markdown_document_and_closes_without_opening_it() {
    use crate::app::test_support::{FrameIn, button_in, term, term_view, text};
    use witty_protocol::{LinkView, WireText};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.MD");
    std::fs::write(&path, "# Heading\n\nThe **body**.").unwrap();
    let mut app = ClientApp::for_test();
    crate::chrome::install_fonts(&app.ctx);
    app.show(crate::app::test_support::tabs(&[(1, 1)], 0));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.settle();
    let width = app.pane_rects(term(1)).0.width();
    app.files = Arc::new(witty_preview::LocalFiles);
    app.activate_link(Hover {
        term: term(1),
        link: LinkView::new(
            vec![],
            LinkTargetView::File {
                path: WireText::cut(path.to_str().unwrap()),
                line: None,
                col: None,
            },
        ),
        facts: Some(witty_preview::FileFacts {
            kind: FileKind::Text,
            mime: Some("text/plain".into()),
        }),
        app: None,
        desktop: crate::links::DesktopCheck::Refused,
        armed: true,
        cells: vec![],
    });
    let side = app.text_preview.panel.as_mut().unwrap();
    let Content::Loading { reply, .. } = &side.content else {
        panic!("awaiting the worker")
    };
    side.content = Content::Ready(reply.recv_timeout(Duration::from_secs(10)).unwrap());
    let out = app.frame(FrameIn::idle());
    let (_, title) = text(&out, "notes.MD");
    let (_, heading) = text(&out, "Heading");
    let (_, body) = text(&out, "The body.");
    assert!(title.bottom() < heading.top() && heading.bottom() <= body.top());
    let mut panel = crate::app::test_support::AREA;
    panel.min.x = app.pane_rects(term(1)).0.right();
    panel.min.y = title.top() - 12.;
    let close = button_in(&out, "×", panel).center();
    app.move_to(close);
    for pressed in [true, false] {
        app.frame(FrameIn::new(vec![crate::test_events::primary(close, pressed)]).after(0.1));
    }
    app.frame(FrameIn::idle());
    assert!(app.text_preview.panel.is_none());
    assert!((app.pane_rects(term(1)).0.width() - width).abs() < 1.);
}

fn render_reader(width: f32, markdown: &str) -> egui::FullOutput {
    let ctx = egui::Context::default();
    crate::chrome::install_fonts(&ctx);
    let mut doc = Document::new(
        &TextPreview {
            text: markdown.into(),
            truncated: false,
        },
        true,
        None,
    );
    let colors = crate::chrome::chrome_colors(&witty_config::scheme("crisp-dark").unwrap());
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, 900.),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| doc.show(ui, &colors));
    out.textures_delta.clear();
    out
}

#[test]
fn reader_gives_sections_more_space_than_paragraphs() {
    use crate::app::test_support::text;
    let out = render_reader(
        486.,
        "# Title\n\nFirst paragraph\n\nSecond paragraph\n\n## Subtitle\n\nMore",
    );
    let (heading, title) = text(&out, "Title");
    let (body, first) = text(&out, "First paragraph");
    let (_, second) = text(&out, "Second paragraph");
    let (_, subtitle) = text(&out, "Subtitle");
    assert_eq!(
        heading.job.sections[0].format.font_id,
        crate::chrome::medium(25.5)
    );
    assert_eq!(
        body.job.sections[0].format.font_id,
        egui::FontId::proportional(15.)
    );
    assert!(first.height() >= 23. && first.top() - title.bottom() >= 9.);
    assert!(second.top() - first.bottom() >= 10.);
    assert!(subtitle.top() - second.bottom() >= 20.);
}

#[test]
fn reader_wraps_nested_items_and_indents_quotes() {
    use crate::app::test_support::text;
    let item = "A long instruction that wraps onto a second line in a narrow panel";
    let out = render_reader(
        240.,
        &format!("Start\n\n9. {item}\n   - Nested\n10. Next\n\n> Note"),
    );
    let (_, start) = text(&out, "Start");
    let (_, number) = text(&out, "9.");
    let (lines, outer) = text(&out, item);
    let (_, nested) = text(&out, "Nested");
    let (_, next) = text(&out, "Next");
    let (_, note) = text(&out, "Note");
    assert!(lines.rows.len() > 1 && outer.right() < 240.);
    assert!(number.right() < outer.left() && nested.left() > outer.left());
    assert!((outer.left() - next.left()).abs() < 1.);
    assert!(note.left() > start.left() && note.top() - next.bottom() >= 15.);
}

#[test]
fn reader_pads_code_without_an_extra_trailing_row() {
    use crate::app::test_support::{shapes, text};
    let out = render_reader(320., "Run `this`\n\n```sh\ncargo test\n```");
    let (inline, _) = text(&out, "Run this");
    let (block, code) = text(&out, "cargo test");
    assert_eq!(block.rows.len(), 1);
    let fill = inline.job.sections.last().unwrap().format.background;
    assert_ne!(fill, egui::Color32::TRANSPARENT);
    assert!(shapes(&out).iter().any(|shape| matches!(shape,
        egui::Shape::Rect(rect) if rect.fill == fill && rect.rect.contains_rect(code.expand(11.))
    )));
}

#[test]
fn reader_recolors_inline_code_in_an_open_document() {
    use crate::app::test_support::{shapes, text};
    let ctx = egui::Context::default();
    crate::chrome::install_fonts(&ctx);
    let mut doc = Document::new(
        &TextPreview {
            text: "Try `help`".into(),
            truncated: false,
        },
        true,
        None,
    );
    for name in ["crisp-dark", "crisp-light"] {
        let colors = crate::chrome::chrome_colors(&witty_config::scheme(name).unwrap());
        crate::chrome::apply_style(&ctx, &colors);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| doc.show(ui, &colors));
        out.textures_delta.clear();
        let (body, rect) = text(&out, "Try help");
        assert_eq!(body.job.sections[1].format.background, colors.well);
        assert!(shapes(&out).iter().any(|shape| matches!(shape,
            egui::Shape::Rect(paper) if paper.fill == colors.field && paper.rect.contains_rect(rect.expand(19.))
        )));
    }
}

#[test]
fn long_code_has_padding_only_at_the_ends_of_the_block() {
    use crate::app::test_support::{shapes, text};
    let row = "x".repeat(64);
    let lines = format!("{row}\n").repeat(32);
    let out = render_reader(700., &format!("```\n{lines}```"));
    let (_, last) = text(&out, &row);
    let blocks: Vec<_> = shapes(&out)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.rect.width() > 600. && rect.rect.width() < 700. => {
                Some(rect)
            }
            _ => None,
        })
        .collect();
    let [first, second] = blocks.as_slice() else {
        panic!("two code chunks")
    };
    assert!((first.rect.bottom() - second.rect.top()).abs() < 1.);
    assert_eq!(first.corner_radius.sw, 0);
    assert_eq!(second.corner_radius.nw, 0);
    assert!((last.top() - second.rect.top()).abs() < 1.);
    assert!((second.rect.bottom() - last.bottom() - 12.).abs() < 1.);
}

fn open_preview(path: &Path, desktop: &crate::app::test_support::FakeDesktop) -> ClientApp {
    use crate::app::test_support::{tabs, term, term_view};
    use witty_protocol::{LinkView, WireText};

    let mut app = ClientApp::for_test();
    crate::chrome::install_fonts(&app.ctx);
    app.show(tabs(&[(1, 1)], 0));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.settle();
    app.files = Arc::new(witty_preview::LocalFiles);
    app.text_preview = Preview::new(Arc::new(desktop.clone()));
    app.link_worker =
        crate::app::link_worker::LinkWorker::inline(app.files.clone(), Arc::new(desktop.clone()));
    app.activate_link(Hover {
        term: term(1),
        link: LinkView::new(
            vec![],
            LinkTargetView::File {
                path: WireText::cut(path.to_str().unwrap()),
                line: None,
                col: None,
            },
        ),
        facts: app.files.facts(path).unwrap(),
        app: None,
        desktop: crate::links::DesktopCheck::Refused,
        armed: true,
        cells: vec![],
    });
    let side = app.text_preview.panel.as_mut().expect("side preview");
    let Content::Loading { reply, .. } = &side.content else {
        panic!("worker")
    };
    side.content = Content::Ready(reply.recv_timeout(Duration::from_secs(10)).unwrap());
    app.settle();
    app
}

fn click_action(app: &mut ClientApp, label: &str) {
    use crate::app::test_support::{AREA, FrameIn, button_in, term};
    let mut panel = AREA;
    panel.min.x = app.pane_rects(term(1)).0.right();
    let pos = button_in(&app.frame(FrameIn::idle()), label, panel).center();
    app.move_to(pos);
    for pressed in [true, false] {
        app.frame(FrameIn::new(vec![crate::test_events::primary(pos, pressed)]).after(0.1));
    }
    app.flush_worker();
}

#[test]
fn browser_action_checks_the_target_and_handler_again() {
    use crate::app::test_support::{DesktopCall, FakeDesktop};
    use witty_platform::DesktopApp;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a counter.html");
    let desktop = FakeDesktop::default();
    let handler = DesktopApp {
        name: "Browser".into(),
        id: "browser.desktop".into(),
    };
    desktop
        .file_types
        .lock()
        .unwrap()
        .push((path.to_str().unwrap().into(), "text/html".into()));
    for mime in ["text/html", "x-scheme-handler/https"] {
        desktop
            .apps
            .lock()
            .unwrap()
            .push((mime.into(), handler.clone()));
    }
    std::fs::write(&path, "<button>Count</button>").unwrap();
    let mut app = open_preview(&path, &desktop);
    let opens = || {
        desktop
            .calls()
            .into_iter()
            .filter(|call| {
                matches!(
                    call,
                    DesktopCall::Path(_) | DesktopCall::Spawn(_) | DesktopCall::Url(_)
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(opens(), []);
    click_action(&mut app, "Open in browser");
    assert_eq!(opens(), [DesktopCall::Path(path.clone())]);
    desktop.apps.lock().unwrap()[0].1.id = "other.desktop".into();
    click_action(&mut app, "Open in browser");
    desktop.apps.lock().unwrap()[0].1 = handler;
    desktop.file_types.lock().unwrap()[0].1 = "text/plain".into();
    click_action(&mut app, "Open in browser");
    desktop.file_types.lock().unwrap()[0].1 = "text/html".into();
    std::fs::write(&path, "<button>Replacement</button>").unwrap();
    click_action(&mut app, "Open in browser");
    assert_eq!(opens(), [DesktopCall::Path(path)]);
}

#[test]
fn image_previews_fit_zoom_and_leave_external_open_explicit() {
    use crate::app::test_support::{DesktopCall, FakeDesktop, FrameIn, shapes, text};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("map.png");
    image::RgbaImage::new(800, 400).save(&path).unwrap();
    let desktop = FakeDesktop::default();
    desktop
        .file_types
        .lock()
        .unwrap()
        .push((path.to_str().unwrap().into(), "image/png".into()));
    let mut app = open_preview(&path, &desktop);
    let out = app.frame(FrameIn::idle());
    text(&out, "800 × 400");
    let width = |app: &mut ClientApp| {
        let out = app.frame(FrameIn::idle());
        shapes(&out)
            .into_iter()
            .find_map(|shape| match shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    let rect = mesh.calc_bounds();
                    assert!((rect.width() - rect.height() * 2.).abs() < 1.);
                    Some(rect.width())
                }
                _ => None,
            })
            .expect("drawn image")
    };
    let fit = width(&mut app);
    assert!(fit > 0. && fit < 800.);
    click_action(&mut app, "+");
    assert!(width(&mut app) > fit);
    click_action(&mut app, "−");
    assert!((width(&mut app) - fit).abs() < 1.);
    let percent = format!("{}%", (fit / 8.).round());
    click_action(&mut app, &percent);
    assert_eq!(width(&mut app), 800.);
    text(&app.frame(FrameIn::idle()), "100%");
    click_action(&mut app, "Fit");
    assert!((width(&mut app) - fit).abs() < 1.);
    let opens = || {
        desktop
            .calls()
            .into_iter()
            .filter(|c| matches!(c, DesktopCall::Path(_)))
            .collect::<Vec<_>>()
    };
    assert_eq!(opens(), []);
    click_action(&mut app, "Open externally");
    assert_eq!(opens(), [], "desktop refused");
    let side = app.text_preview.panel.as_mut().unwrap();
    let Subject::File(hover) = &mut side.subject else {
        panic!("a file")
    };
    hover.desktop = crate::links::DesktopCheck::Opens;
    side.enabled = true;
    click_action(&mut app, "Open externally");
    assert_eq!(opens(), [DesktopCall::Path(path.clone())]);
    std::fs::write(&path, "no longer an image").unwrap();
    click_action(&mut app, "Open externally");
    assert_eq!(opens(), [DesktopCall::Path(path)]);
}

#[test]
fn a_file_preview_copies_the_files_whole_path() {
    use crate::app::test_support::{AREA, FakeDesktop, FrameIn, button_in, term};
    let dir = tempfile::tempdir().unwrap();
    for (name, body) in [
        ("notes.md", "# Hi"),
        ("page.html", "<p>Hi</p>"),
        ("log.txt", "Hi"),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, body).unwrap();
        let mut app = open_preview(&path, &FakeDesktop::default());
        app.profiles.home = Some(dir.path().to_str().unwrap().into());
        let mut panel = AREA;
        panel.min.x = app.pane_rects(term(1)).0.right();
        let pos = button_in(&app.frame(FrameIn::idle()), "Copy path", panel).center();
        app.move_to(pos);
        let mut sent = Vec::new();
        for pressed in [true, false] {
            let click = vec![crate::test_events::primary(pos, pressed)];
            sent.extend(
                app.frame(FrameIn::new(click).after(0.1))
                    .platform_output
                    .commands,
            );
        }
        assert_eq!(
            sent,
            [egui::OutputCommand::CopyText(path.to_str().unwrap().into())],
            "{name}"
        );
    }
}
