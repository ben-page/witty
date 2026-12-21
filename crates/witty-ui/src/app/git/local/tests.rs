//! Draft recovery, scope selection and texture validation.
use super::*;
use witty_protocol::{GitSnapshot, TabId};

#[test]
fn editor_drafts_survive_dismissal_and_declined_review() {
    let mut state = State::default();
    state.details(
        1,
        &Details::Document(Document::Ignore, Some(Text::cut("before"))),
    );
    state.body = "after".into();
    assert!(state.dirty());
    state.reset();
    assert!(!state.active());
    assert!(state.dirty());
    let r = state.save(Document::Ignore).unwrap();
    assert!(matches!(&r,Request::Save{before:Some(t),after,..} if t=="before" && after=="after"));
    state.finished(&r, false);
    assert!(state.dirty());
    state.finished(&r, true);
    assert!(!state.dirty());
}
#[test]
fn narrow_settings_editor_and_action_scope() {
    let data = GitSnapshot::default();
    let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
    let cx = Context {
        tab: TabId(7),
        data: &data,
        c: &colors,
        generation: 9,
        selected: Some(GitQuery::Working {
            row: 3,
            staged: true,
            options: witty_protocol::review::Options::default(),
        }),
        commit: None,
        patch: None,
        home: None,
        background: None,
    };
    assert!(matches!(
        target(&cx, Scope::File),
        Some(Target::Working {
            row: 3,
            staged: true
        })
    ));
    assert!(target(&cx, Scope::Commit).is_none());
    let mut state = State::default();
    state.details(1, &Details::Document(Document::Settings, None));
    let ui = egui::Context::default();
    let frame = || egui::RawInput {
        screen_rect: Some(crate::app::test_support::window(395., 660.)),
        ..Default::default()
    };
    let mut draw = || {
        ui.run_ui(frame(), |ui| {
            state.draw(ui, &cx);
        })
    };
    draw().textures_delta.clear();
    let mut output = draw();
    output.textures_delta.clear();
    crate::app::test_support::text(&output, "Identity profiles");
}
#[test]
fn bad_pixels_never_reach_the_texture_allocator() {
    let mut pic = Image {
        size: [1, 1],
        thumb: [1, 1],
        rgba: witty_protocol::WireVec::default(),
    };
    assert!(pixels(&pic).is_none());
    pic.rgba = [0, 1, 2, 3].into();
    assert!(pixels(&pic).is_some());
    pic.thumb = [u32::MAX, u32::MAX];
    assert!(pixels(&pic).is_none());
}
