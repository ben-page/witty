use super::*;
use egui::Color32;
use witty_protocol::{ImageAnimation, ImageBytes, ImageFormat, ImageFrame, WireVec};

fn source() -> ImageSource {
    ImageSource {
        id: 7,
        width: 2,
        height: 1,
        format: ImageFormat::Rgba,
        compressed: false,
        data: ImageBytes::try_new([255, 0, 0, 255, 0, 255, 0, 255].as_slice().into()).unwrap(),
        animation: Some(Box::new(ImageAnimation {
            frames: [
                ImageFrame {
                    node: 0,
                    gap_ms: 50,
                },
                ImageFrame {
                    node: 1,
                    gap_ms: 50,
                },
            ]
            .into(),
            ops: WireVec::default(),
            state: 3,
            seek: 0,
            revision: 0,
            loops: 1,
            current: 0,
        })),
    }
}

fn patch(base: Option<u16>, replace: bool) -> FrameOp {
    FrameOp {
        base,
        background: 0x00ff_00ff,
        at: [0, 0],
        replace,
        source: FrameSource::Patch {
            width: 1,
            height: 1,
            format: ImageFormat::Rgba,
            compressed: false,
            data: ImageBytes::try_new([0, 0, 255, 128].as_slice().into()).unwrap(),
        },
    }
}

fn copy(base: u16, node: u16) -> FrameOp {
    FrameOp {
        base: Some(base),
        background: 0,
        at: [1, 0],
        replace: true,
        source: FrameSource::Copy {
            node,
            rect: [0, 0, 1, 1],
        },
    }
}

#[test]
fn copy_from_the_same_canvas_uses_an_immutable_source_and_preserves_the_root() {
    let mut image = source();
    image.width = 3;
    image.data = ImageBytes::try_new(
        [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]
            .as_slice()
            .into(),
    )
    .unwrap();
    image.animation.as_mut().unwrap().ops = [FrameOp {
        source: FrameSource::Copy {
            node: 0,
            rect: [0, 0, 2, 1],
        },
        ..copy(0, 0)
    }]
    .into();
    let frame = compose(&image, 1, None).unwrap();
    assert_eq!(frame.pixels(), [Color32::RED, Color32::RED, Color32::GREEN]);
    assert_eq!(
        compose(&image, 0, None).unwrap().pixels(),
        [Color32::RED, Color32::GREEN, Color32::BLUE]
    );
}

#[test]
fn unshown_dependencies_can_be_patched_blended_or_replaced() {
    let mut image = source();
    image.animation.as_mut().unwrap().ops =
        [patch(Some(0), false), patch(None, true), copy(1, 2)].into();
    let frame = compose(&image, 3, None).unwrap();
    let blue = Color32::from_rgba_unmultiplied(0, 0, 255, 128);
    assert_eq!(frame.pixels(), [Color32::from_rgb(127, 0, 128), blue]);
    assert_eq!(
        compose(&image, 2, None).unwrap().pixels(),
        [blue, Color32::GREEN]
    );
}

#[test]
fn an_indexed_patch_is_resolved_with_the_current_palette() {
    let mut image = source();
    let patch = FrameOp {
        source: FrameSource::Patch {
            width: 1,
            height: 1,
            format: ImageFormat::Indexed,
            compressed: false,
            data: ImageBytes::try_new([5].as_slice().into()).unwrap(),
        },
        ..patch(None, true)
    };
    image.animation.as_mut().unwrap().ops = [patch].into();
    assert!(uses_palette(&image));
    assert!(compose(&image, 1, None).is_none());
    let mut palette = [witty_config::Rgb(0, 0, 0); 256];
    for color in [30, 50] {
        palette[5] = witty_config::Rgb(color, 0, 0);
        assert_eq!(
            compose(&image, 1, Some(&palette)).unwrap().pixels()[0],
            Color32::from_rgb(color, 0, 0)
        );
    }
}

#[test]
fn invalid_or_oversized_graphs_fail_without_spending_the_full_budget() {
    let mut image = source();
    image.animation.as_mut().unwrap().ops = [copy(0, 1)].into();
    assert!(compose(&image, 1, None).is_none());
    assert!(compose(&image, 2, None).is_none());
    let mut outside = copy(0, 0);
    outside.at = [u32::MAX, 1];
    image.animation.as_mut().unwrap().ops = [outside].into();
    assert!(compose(&image, 1, None).is_none());
    image.animation.as_mut().unwrap().ops = [copy(0, 0), copy(1, 1), copy(2, 2)].into();
    assert!(bounded(&image, 3, None, 15).is_none());
    assert!(bounded(&image, 3, None, 16).is_some());
    image.animation.as_mut().unwrap().ops = [copy(0, 0), copy(0, 0), copy(1, 2)].into();
    assert!(bounded(&image, 3, None, 16).is_none());
    assert!(bounded(&image, 3, None, 24).is_some());
}
