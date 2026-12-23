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
        .map(|chunk| chunk.text.as_str())
        .collect::<String>();
    assert!(text.starts_with("Title"));
    assert!(text.contains("• one and two"));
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
    assert_eq!(doc.chunks[doc.start].text, "# Title\nrest");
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
