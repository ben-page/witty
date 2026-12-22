//! The review resolves names at launch and never copies the live session into a template.
use super::*;
use crate::app::test_support::term;
use witty_protocol::{TerminalView, WireText};

#[test]
fn save_and_review_preserves_the_split_panels_and_folders() {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().unwrap().clone();
    let name = app.settings.get().profiles[0].name.clone();
    for id in [term(1), term(2)] {
        let mut info = TerminalView::default();
        info.id = id;
        info.profile = Some(WireName::cut(name.as_str()));
        info.cwd = WirePath::new("/work");
        info.held_command = Some(WireText::cut("private"));
        ws.terminals.try_push(info).unwrap();
    }
    app.show(ws);
    app.open_panel(term(1));
    let nodes = app.capture_layout().unwrap();
    assert_eq!(nodes.len(), 3);
    assert!(!format!("{nodes:?}").contains("private"));
    let ClientMsg::OpenLayout { nodes, .. } = app.resolve_layout("Build", &nodes).unwrap() else {
        panic!("review must open a new layout")
    };
    assert!(
        matches!(&nodes[0],LayoutLaunch::Split{dir:witty_protocol::SplitDir::Right,ratio} if (*ratio-0.5).abs()<f32::EPSILON)
    );
    assert!(
        matches!(&nodes[1],LayoutLaunch::Pane{spec,activity:true,..} if matches!(&spec.cwd,LaunchCwd::Path(path) if path.as_str()=="/work"))
    );
    assert!(matches!(
        &nodes[2],
        LayoutLaunch::Pane {
            activity: false,
            ..
        }
    ));
}

#[test]
fn missing_profiles_and_truncated_trees_cannot_launch() {
    let app = ClientApp::keyboard_on_1();
    let missing = TemplateNode::Pane {
        layer: None,
        profile: Some("missing".into()),
        folder: None,
        activity: false,
    };
    let split = TemplateNode::Split {
        dir: witty_core::SplitDir::Down,
        ratio: 0.5,
    };
    assert!(app.resolve_layout("Missing", &[missing]).is_err());
    assert!(app.resolve_layout("Truncated", &[split]).is_err());
    let shell = TemplateNode::Pane {
        layer: None,
        profile: None,
        folder: None,
        activity: false,
    };
    let ClientMsg::OpenLayout { nodes, .. } = app.resolve_layout("Shell", &[shell]).unwrap() else {
        panic!()
    };
    assert!(
        matches!(&nodes[0],LayoutLaunch::Pane{spec,..} if spec.command.is_empty() && spec.agent.is_none())
    );
}

#[test]
fn saving_the_layout_does_not_start_it() {
    let mut app = ClientApp::keyboard_on_1();
    app.run(crate::command::Command::SaveLayout);
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::Layout(_))));
    assert!(
        !app.take_sent()
            .iter()
            .any(|msg| matches!(msg, ClientMsg::OpenLayout { .. }))
    );
}
