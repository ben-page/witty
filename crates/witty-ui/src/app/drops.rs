//! Paste a group of local paths at the drop position.

use super::{ClientApp, PasteFrom};
use crate::paste_check::PasteKind;
use witty_protocol::MAX_PASTE;

pub(super) struct Pending {
    text: String,
    // The backend position must still agree with any motion that came
    // with the drop. Cancel on movement before the answer arrives.
    expected: Option<witty_protocol::TerminalId>,
    started: std::time::Instant,
    panes: Vec<crate::mirror::PaneRect>,
    scale: f32,
    position: std::sync::mpsc::Receiver<(f32, f32)>,
}

impl ClientApp {
    pub(super) fn drop_files(&mut self, layer: egui::LayerId) {
        let files = self
            .ctx
            .input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        if files.is_empty() && self.raise.pending_drop.is_none() {
            return;
        }
        if self.dialog.is_open()
            || self.overview.is_some()
            || self.upgrade.holds_input()
            || egui::Popup::is_any_open(&self.ctx)
        {
            self.raise.set_pending_drop(None);
            return;
        }
        let scale = self.ctx.pixels_per_point();
        let motion = self
            .events
            .iter()
            .rev()
            .find(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone));
        if motion.is_some() && files.is_empty() {
            self.raise.set_pending_drop(None);
            return;
        }
        if !files.is_empty() {
            self.raise.set_pending_drop(None);
            let position = self.raise.drop_position(&self.ctx);
            let started = std::time::Instant::now();
            let expected = match motion {
                Some(egui::Event::PointerMoved(pos)) => {
                    let Some((term, grid)) = self.pane_at(*pos) else {
                        return;
                    };
                    if !grid.contains(*pos) || !self.on_panes(*pos, layer) {
                        return;
                    }
                    Some(term)
                }
                Some(_) => return,
                None => None,
            };
            let Some(text) = quoted_paths(&files) else {
                self.show_notice("The dropped paths are unsafe or too long to paste.");
                return;
            };
            self.raise.set_pending_drop(Some(Pending {
                expected,
                started,
                text,
                panes: self.mirror.panes().copied().collect(),
                scale,
                position,
            }));
        }
        let Some(pending) = self.raise.take_pending_drop() else {
            return;
        };
        if pending.started.elapsed() > std::time::Duration::from_millis(200)
            || scale.to_bits() != pending.scale.to_bits()
            || self.mirror.panes().ne(&pending.panes)
        {
            return;
        }
        let pos = match pending.position.try_recv() {
            Ok((x, y)) => egui::pos2(x, y),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.raise.set_pending_drop(Some(pending));
                self.ctx.request_repaint();
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.show_notice("Could not locate the file drop.");
                return;
            }
        };
        let Some((term, grid)) = self.pane_at(pos) else {
            return;
        };
        if pending.expected.is_none_or(|e| e == term)
            && grid.contains(pos)
            && self.on_panes(pos, layer)
        {
            self.paste_from(term, &pending.text, PasteKind::Plain, PasteFrom::Drop);
        }
    }
}

/// Keep every path quoted, including simple names. Outside the quotes
/// escape apostrophes and backslashes (fish treats adjacent backslashes
/// specially even in single quotes). Reject the group as a whole.
fn quoted_paths(files: &[egui::DroppedFileHandle]) -> Option<String> {
    let mut out = String::new();
    for file in files {
        let path = file.path();
        if !path.is_absolute() {
            return None;
        }
        let path = path.to_str()?;
        if path.len() > MAX_PASTE.saturating_sub(out.len()) {
            return None;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push('\'');
        for ch in path.chars() {
            match ch {
                '\'' | '\\' => out.extend(['\'', '\\', ch, '\'']),
                _ if witty_core::git::label_control(ch) => return None,
                _ => out.push(ch),
            }
            if out.len() >= MAX_PASTE {
                return None;
            }
        }
        out.push('\'');
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::ClientApp;
    use super::super::test_support::{FrameIn, split, term, term_view};
    use egui::{DroppedFile, Event};
    use witty_protocol::{ClientMsg, SplitDir};

    #[derive(Debug)]
    struct Fake(std::path::PathBuf);
    impl DroppedFile for Fake {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            panic!("file content is private")
        }
    }
    fn file(path: &str) -> egui::DroppedFileHandle {
        std::sync::Arc::new(Fake(path.into()))
    }

    fn window() -> ClientApp {
        let mut app = ClientApp::for_test();
        app.show(split(SplitDir::Right, term(1), term(2)));
        for t in [1, 2] {
            app.add_term(term(t), term_view(80, 24, 0, 0));
        }
        app.settle();
        app
    }

    fn drops(app: &mut ClientApp) -> Vec<ClientMsg> {
        app.take_sent()
            .into_iter()
            .filter(|m| {
                matches!(
                    m,
                    ClientMsg::DropPaths { .. }
                        | ClientMsg::Paste { .. }
                        | ClientMsg::PasteRaw { .. }
                )
            })
            .collect()
    }

    #[test]
    fn quotes_an_entire_drop_once_in_the_pointed_pane() {
        let mut app = window();
        let pos = app.shown_of(term(2)).unwrap().center();
        app.frame(
            FrameIn::new(vec![Event::PointerMoved(pos)])
                .dropping(vec![file("/tmp/a b"), file("/tmp/don't;$()")]),
        );
        let sent = drops(&mut app);
        let [ClientMsg::DropPaths { term: t, text }] = &sent[..] else {
            panic!("{sent:?}")
        };
        assert_eq!(*t, term(2));
        assert_eq!(text.as_str(), r"'/tmp/a b' '/tmp/don'\''t;$()'");
    }

    #[test]
    fn never_falls_back_to_focus_or_pastes_part_of_an_unsafe_drop() {
        let mut app = window();
        app.frame(FrameIn::idle().dropping(vec![file("/safe")]));
        assert_eq!(drops(&mut app), []);
        let pos = app.shown_of(term(1)).unwrap().center();
        for bad in [
            file("/tmp/\u{202e}cmd"),
            file("/tmp/\u{2068}cmd"),
            file("relative"),
            file("/tmp/a\nb"),
            file("/tmp/\x1b"),
            file(""),
        ] {
            app.frame(
                FrameIn::new(vec![Event::PointerMoved(pos)]).dropping(vec![file("/safe"), bad]),
            );
            assert_eq!(drops(&mut app), []);
        }
        app.frame(
            FrameIn::new(vec![Event::PointerMoved(egui::Pos2::ZERO)]).dropping(vec![file("/safe")]),
        );
        assert_eq!(drops(&mut app), []);
    }

    #[test]
    fn a_large_group_waits_for_confirmation_and_keeps_the_local_target_check() {
        let mut app = window();
        let pos = app.shown_of(term(2)).unwrap().center();
        let files = vec![file("/tmp/with spaces"); 4096];
        app.frame(FrameIn::new(vec![Event::PointerMoved(pos)]).dropping(files));
        assert!(app.dialog.is_open());
        assert_eq!(drops(&mut app), []);
        super::super::paste_tests::click_button(&mut app, "Paste");
        let sent = drops(&mut app);
        assert!(
            matches!(&sent[..],[ClientMsg::DropPaths{term:t,text}] if *t==term(2) && text.as_str().ends_with("'/tmp/with spaces'"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn unrepresentable_names_are_never_lossily_rewritten() {
        use std::os::unix::ffi::OsStringExt;
        let path = std::ffi::OsString::from_vec(vec![b'/', 255]);
        assert!(super::quoted_paths(&[std::sync::Arc::new(Fake(path.into()))]).is_none());
    }

    #[test]
    fn movement_or_a_changed_pane_cancels_a_delayed_drop() {
        for moved in [true, false] {
            let mut app = window();
            let pos = app.shown_of(term(2)).unwrap().center();
            let (tx, position) = std::sync::mpsc::channel();
            app.raise.pending_drop = Some(super::Pending {
                text: "'/tmp/test'".to_owned(),
                panes: app.mirror.panes().copied().collect(),
                scale: app.ctx.pixels_per_point(),
                position,
                expected: None,
                started: std::time::Instant::now(),
            });
            tx.send((pos.x, pos.y)).unwrap();
            if moved {
                app.frame(vec![Event::PointerMoved(pos)]);
            } else {
                app.show(super::super::test_support::tabs(&[(2, 2)], 0));
                app.frame(vec![]);
            }
            assert_eq!(drops(&mut app), []);
            assert!(app.raise.pending_drop.is_none());
        }
    }

    mod layered {
        use super::{ClientApp, ClientMsg, Event, FrameIn, file, term, window};
        use crate::app::{PasteFrom, paste_tests::click_button, test_support::text};
        use witty_protocol::{BroadcastInput, PaneLayer, TerminalId, TerminalView};

        fn start_group(app: &mut ClientApp) {
            let mut ws = app.mirror.workspace().unwrap().clone();
            for id in [term(1), term(2)] {
                let mut info = TerminalView::default();
                info.id = id;
                ws.terminals.try_push(info).unwrap();
            }
            app.show(ws);
            app.run_action(witty_config::Action::BroadcastInput);
            for label in [
                "Pane 1 · Terminal 1",
                "Pane 2 · Terminal 2",
                "Start broadcast",
            ] {
                app.frame(FrameIn::idle());
                let out = app.frame(FrameIn::idle());
                app.click_dialog(text(&out, label).1.center());
            }
            app.settle();
            assert!(app.broadcast.is_some());
            assert_eq!(app.key_target(), Some(term(1)));
        }

        fn place(app: &mut ClientApp, pos: egui::Pos2, count: usize) {
            let files = vec![file("/tmp/with spaces"); count];
            app.frame(FrameIn::new(vec![Event::PointerMoved(pos)]).dropping(files));
        }

        fn input(app: &mut ClientApp) -> Vec<ClientMsg> {
            app.take_sent()
                .into_iter()
                .filter(|m| {
                    matches!(
                        m,
                        ClientMsg::Broadcast { .. }
                            | ClientMsg::DropPaths { .. }
                            | ClientMsg::Text { .. }
                            | ClientMsg::Paste { .. }
                            | ClientMsg::PasteRaw { .. }
                    )
                })
                .collect()
        }

        fn assert_drop(app: &mut ClientApp, target: TerminalId, count: usize) {
            let sent = input(app);
            let [ClientMsg::DropPaths { term, text }] = &sent[..] else {
                panic!("expected a single local drop, got {sent:?}");
            };
            assert_eq!(*term, target);
            assert_eq!(text.as_str(), vec!["'/tmp/with spaces'"; count].join(" "));
        }

        #[test]
        fn broadcast_keeps_instant_and_confirmed_drops_on_the_pointed_pane() {
            let mut app = window();
            start_group(&mut app);
            app.mirror.term_mut(term(2)).unwrap().modes.bracketed_paste = true;
            assert!(app.paste_mode(term(2), PasteFrom::Drop));
            assert!(!app.paste_mode(term(1), PasteFrom::Window));
            for (target, count) in [(term(1), 1), (term(2), 1), (term(2), 4096)] {
                let pos = app.shown_of(target).unwrap().center();
                place(&mut app, pos, count);
                if count > 1 {
                    assert!(app.dialog.is_open());
                    assert_eq!(input(&mut app), []);
                    click_button(&mut app, "Paste");
                }
                assert_drop(&mut app, target, count);
                assert!(app.broadcast.is_some());
            }
            app.paste_to(term(1), "group", crate::paste_check::PasteKind::Plain);
            assert!(matches!(&input(&mut app)[..], [ClientMsg::Broadcast {
                input: BroadcastInput::Paste(text), members, ..
            }] if text.as_str() == "group" && members.len() == 2));
        }

        #[test]
        fn floating_grid_takes_the_drop_and_its_header_blocks_the_tile_below() {
            let mut app = window();
            let mut ws = app.mirror.workspace().unwrap().clone();
            ws.tabs[0].layers = [(
                term(2),
                PaneLayer::Float {
                    pinned: true,
                    order: 0,
                },
            )]
            .into();
            app.show(ws);
            start_group(&mut app);
            let [(id, header)] = app.mirror.headers() else {
                panic!("one floating header")
            };
            assert_eq!(*id, term(2));
            let header = header.center();
            place(&mut app, header, 1);
            assert_eq!(input(&mut app), []);
            let overlap = app
                .shown_of(term(1))
                .unwrap()
                .intersect(app.shown_of(term(2)).unwrap());
            assert!(overlap.is_positive());
            place(&mut app, overlap.center(), 1);
            assert_drop(&mut app, term(2), 1);
            assert!(app.broadcast.is_some());
        }

        #[test]
        fn a_drop_awaiting_approval_cannot_reach_a_newly_hidden_pane() {
            for zoom in [true, false] {
                let mut app = window();
                let pos = app.shown_of(term(2)).unwrap().center();
                place(&mut app, pos, 4096);
                assert!(app.dialog.is_open());
                assert_eq!(input(&mut app), []);
                if zoom {
                    app.zoom_pane(term(1));
                    app.relayout();
                } else {
                    let mut ws = app.mirror.workspace().unwrap().clone();
                    ws.tabs[0].layers = [
                        (
                            term(1),
                            PaneLayer::Stack {
                                group: 0,
                                active: true,
                            },
                        ),
                        (
                            term(2),
                            PaneLayer::Stack {
                                group: 0,
                                active: false,
                            },
                        ),
                    ]
                    .into();
                    app.show(ws);
                }
                assert!(app.shown_of(term(2)).is_none());
                if app.dialog.is_open() {
                    click_button(&mut app, "Paste");
                }
                assert_eq!(input(&mut app), []);
                app.settle();
                let pos = app.shown_of(term(1)).unwrap().center();
                place(&mut app, pos, 1);
                assert_drop(&mut app, term(1), 1);
            }
        }
    }
}
