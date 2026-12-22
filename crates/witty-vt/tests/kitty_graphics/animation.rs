//! Kitty frame uploads, control, and composition.
//! <https://sw.kovidgoyal.net/kitty/graphics-protocol/#animation>
use super::{feed, send, show, terminal};
use witty_vt::Terminal;

fn canvas() -> Terminal {
    let mut t = terminal(8, 4);
    assert_eq!(
        send(&mut t, "a=T,i=3,s=2,v=1,f=24,c=2,r=1,C=1;/wAAAP8A"),
        "i=3;OK"
    );
    t
}

#[test]
fn frame_probe_and_chunked_payload_can_share_the_input_stream() {
    let mut t = canvas();
    let before = t.visible_images();
    assert_eq!(send(&mut t, "a=f,i=3,f=24,s=2,v=1,m=1;AP8A"), "");
    assert_eq!(send(&mut t, "a=q,i=31,e=f,r=1,X=1"), "i=31,e=f,r=1,X=1;OK");
    assert_eq!(t.visible_images(), before);
    assert_eq!(send(&mut t, "a=f,m=0;/wAA"), "i=3,r=2;OK");
    assert_ne!(t.visible_images(), before);
    assert_eq!(send(&mut t, "a=a,i=3,c=2,s=3,v=2"), "");
    assert_eq!(send(&mut t, "a=c,i=3,r=2,c=1,C=1"), "i=3;OK");
    assert_eq!(send(&mut t, "a=d,i=3,d=f,r=1"), "");
    assert_eq!(send(&mut t, "a=d,i=3,d=F,r=1"), "");
    assert_eq!(t.visible_images().placements, []);
}

#[test]
fn probes_describe_only_supported_animation_fields() {
    let mut t = canvas();
    assert_eq!(
        send(&mut t, "a=q,i=2,e=f,f=16,Y=4278190335,z=-1"),
        "i=2,e=f,z=-1,Y=4278190335;OK"
    );
    assert_eq!(
        send(&mut t, "a=q,i=2,e=a,s=2,v=100000,c=3,r=2,z=40"),
        "i=2,e=a,s=2,v=100000,r=2,c=3,z=40;OK"
    );
    assert_eq!(
        send(&mut t, "a=q,i=2,e=c,C=1,r=1,c=2"),
        "i=2,e=c,r=1,c=2,C=1;OK"
    );
    assert_eq!(send(&mut t, "a=q,i=2,e=d,d=F,r=3"), "i=2,e=d,r=3,d=F;OK");
}

#[test]
fn invalid_frame_edits_are_atomic() {
    let mut t = canvas();
    let original = t.visible_images();
    assert!(send(&mut t, "i=3,q=1,a=f;AAAA").starts_with("i=3,r=2;EINVAL:"));
    assert_eq!(t.visible_images(), original);
    for (cmd, error) in [
        ("a=c,i=3,c=1,r=1", "EINVAL:"),
        ("a=c,i=3,c=1,r=2", "ENOENT:"),
        ("a=c,i=3,c=1,r=1,x=1,w=2", "EINVAL:"),
        ("a=c,i=3,c=1,r=1,X=1,w=2", "EINVAL:"),
        ("a=f,i=3,f=24,s=1,v=1,x=2;/wAA", "EINVAL:"),
        ("a=f,i=3,f=8,s=1,v=1;/w==", "EINVAL:"),
        ("a=f,i=99,f=24,s=1,v=1;/wAA", "ENOENT:"),
    ] {
        let before = t.visible_images();
        assert!(send(&mut t, cmd).contains(error), "{cmd}");
        assert_eq!(t.visible_images(), before);
    }
    assert_eq!(send(&mut t, "a=c,i=3,c=1,r=1,w=1,x=1"), "i=3;OK");
}

#[test]
fn numbers_lookup_the_latest_image_and_suppress_success() {
    let mut t = terminal(8, 4);
    show(&mut t, "I=12");
    show(&mut t, "I=12");
    assert_eq!(
        send(&mut t, "a=f,I=12,f=24,s=1,v=1;AP8A"),
        "i=2,I=12,r=2;OK"
    );
    assert_eq!(send(&mut t, "a=f,I=12,q=1,f=24,s=1,v=1;AP8A"), "");
    assert_eq!(send(&mut t, "a=f,I=12,q=2,f=24,s=1,v=1;AA=="), "");
    assert_eq!(
        send(&mut t, "a=f,I=12,f=24,s=1,v=1;AP8A"),
        "i=2,I=12,r=4;OK"
    );
    feed(&mut t, b"\x1bc");
    assert!(send(&mut t, "a=c,I=12,c=1,r=2").contains("ENOENT:"));
}

use std::sync::Arc;
use witty_vt::{FrameSource, ImageAnimation, ImageFormat, ImageFrame};

fn snapshot(t: &Terminal) -> Arc<ImageAnimation> {
    let Some(a) = t.visible_images().sources[0].animation.clone() else {
        panic!("missing animation")
    };
    a
}

#[test]
fn patches_preserve_old_snapshots_and_do_not_move_the_cursor() {
    let mut t = canvas();
    let original = t.visible_images();
    assert_eq!(
        send(&mut t, "a=f,i=3,s=1,v=1,c=1,x=1,z=-1;AP8AgA=="),
        "i=3,r=2;OK"
    );
    let old = snapshot(&t);
    assert!(Arc::ptr_eq(&old, &snapshot(&t)));
    assert_eq!(
        old.frames,
        [
            ImageFrame { node: 0, gap_ms: 0 },
            ImageFrame { node: 1, gap_ms: 0 }
        ]
    );
    assert_eq!(old.ops[0].base, Some(0));
    assert_eq!(old.ops[0].at, [1, 0]);
    assert!(!old.ops[0].replace);
    assert_eq!(
        send(&mut t, "a=f,i=3,r=1,f=24,s=1,v=1,X=1,z=70;AAAA"),
        "i=3,r=1;OK"
    );
    let after = snapshot(&t);
    assert_eq!(
        after.frames,
        [
            ImageFrame {
                node: 2,
                gap_ms: 70
            },
            ImageFrame { node: 1, gap_ms: 0 }
        ]
    );
    assert_eq!(after.ops[0].base, Some(0));
    assert_eq!(after.ops[1].base, Some(0));
    assert!(after.ops[1].replace);
    assert_eq!(old.frames[0].node, 0);
    assert!(after.revision > old.revision);
    assert_eq!(t.cursor().col, 0);
    assert_eq!(t.cursor().row, 0);
    let edited = t.visible_images();
    assert_eq!(original.placements, edited.placements);
    assert_eq!(original.sources[0].id, edited.sources[0].id);
    assert!(Arc::ptr_eq(
        &original.sources[0].data,
        &edited.sources[0].data
    ));
    let (FrameSource::Patch { data: a, .. }, FrameSource::Patch { data: b, .. }) =
        (&old.ops[0].source, &after.ops[0].source)
    else {
        panic!("two patches")
    };
    assert!(Arc::ptr_eq(a, b));
}

#[test]
fn rgba_background_zlib_rgb_and_compressed_png_share_the_window_decoder() {
    const PNG: &str = "eJzrDPBz5+WS4mJgYOD19HAJYmBgYARhDiYGBoYJ5cH3GBgYeDxdHEM4rif/OH+AgYGZkZFB4m7vBgYGBgZPVz+XdU4JTQC37g9C";
    let mut t = canvas();
    assert_eq!(
        send(
            &mut t,
            "a=f,i=3,f=24,s=1,v=1,Y=4278190335,o=z;eJxj+M8AAAIBAQA="
        ),
        "i=3,r=2;OK"
    );
    let a = snapshot(&t);
    assert_eq!(a.frames[1].gap_ms, 40);
    assert_eq!(a.ops[0].background, 0xff00_00ff);
    assert_eq!(a.ops[0].base, None);
    assert!(matches!(
        a.ops[0].source,
        FrameSource::Patch {
            format: ImageFormat::Rgb,
            compressed: true,
            width: 1,
            height: 1,
            ..
        }
    ));
    assert_eq!(
        send(&mut t, &format!("a=f,i=3,f=100,S=69,o=z,x=1;{PNG}")),
        "i=3,r=3;OK"
    );
    let a = snapshot(&t);
    let FrameSource::Patch {
        data,
        format: ImageFormat::Png,
        compressed: true,
        width: 1,
        height: 1,
    } = &a.ops[1].source
    else {
        panic!("PNG patch")
    };
    assert_eq!(&data[..4], &69u32.to_be_bytes());
}

#[test]
fn controls_change_only_playback_and_explicit_seeks_are_observable() {
    let mut t = canvas();
    send(&mut t, "a=f,i=3,f=24,s=1,v=1;AP8A");
    let initial = snapshot(&t);
    assert_eq!(
        (initial.current, initial.state, initial.loops, initial.seek),
        (0, 1, 1, 0)
    );
    send(&mut t, "a=a,i=3,c=2,s=2,v=70000,z=70,r=1");
    let loading = snapshot(&t);
    assert_eq!(
        (loading.current, loading.state, loading.loops, loading.seek),
        (1, 2, 70000, 1)
    );
    assert_eq!(loading.frames[0].gap_ms, 70);
    assert_eq!(loading.ops, initial.ops);
    send(&mut t, "a=a,i=3,c=2,s=3,v=0,z=0,r=1");
    let playing = snapshot(&t);
    assert_eq!(
        (playing.current, playing.state, playing.loops, playing.seek),
        (1, 3, 70000, 2)
    );
    assert_eq!(playing.frames[0].gap_ms, 70);
    assert!(playing.revision > loading.revision);
    send(&mut t, "a=a,i=3,s=1,r=1,z=-1");
    let stopped = snapshot(&t);
    assert_eq!(
        (stopped.state, stopped.frames[0].gap_ms, stopped.seek),
        (1, 0, 2)
    );
}

#[test]
fn copies_refer_to_the_snapshot_at_copy_time_and_unreachable_ops_are_pruned() {
    let mut t = canvas();
    send(&mut t, "a=f,i=3,f=24,s=1,v=1;AP8A");
    send(&mut t, "a=f,i=3,f=24,s=1,v=1;AAAA");
    send(&mut t, "a=c,i=3,r=3,c=1,w=1,h=1,X=1,C=1");
    send(&mut t, "a=a,i=3,c=3");
    send(&mut t, "a=d,d=f,i=3,r=2");
    let a = snapshot(&t);
    assert_eq!(a.current, 1);
    assert_eq!(a.frames.len(), 2);
    assert_eq!(a.ops.len(), 2);
    assert_eq!((a.frames[0].node, a.frames[1].node), (2, 1));
    assert_eq!(a.ops[1].base, Some(0));
    assert_eq!(
        a.ops[1].source,
        FrameSource::Copy {
            node: 1,
            rect: [1, 0, 1, 1]
        }
    );
    send(&mut t, "a=d,d=F,i=3,r=2");
    let b = snapshot(&t);
    assert_eq!(b.frames.len(), 1);
    assert_eq!(b.current, 0);
    assert_eq!(b.ops, a.ops);
    assert!(b.revision > a.revision);
    send(&mut t, "a=f,i=3,r=1,s=2,v=1,f=24;AP8AAP8A");
    let c = snapshot(&t);
    assert_eq!(c.ops.len(), 1);
    assert_eq!(c.frames[0].node, 1);
    assert!(c.revision > b.revision);
    send(&mut t, "a=d,d=f,i=3");
    assert_eq!(snapshot(&t), c);
}

#[test]
fn deleting_first_frame_promotes_its_successor_and_retransmit_resets_everything() {
    let mut t = canvas();
    send(&mut t, "a=f,i=3,f=24,s=1,v=1,c=1;AP8A");
    let before = t.visible_images();
    send(&mut t, "a=d,d=f,i=3");
    let a = snapshot(&t);
    assert_eq!(
        a.frames,
        [ImageFrame {
            node: 1,
            gap_ms: 40
        }]
    );
    assert_eq!(a.ops[0].base, Some(0));
    let mut other = terminal(8, 4);
    feed(&mut other, &t.state_as_vt());
    assert_eq!(other.visible_images().sources, []);
    show(&mut t, "i=3");
    let new = t.visible_images();
    assert_ne!(new.sources[0].id, before.sources[0].id);
    assert!(new.sources[0].animation.is_none());
}

#[test]
fn frame_and_operation_limits_are_independent_and_replacement_can_recover_space() {
    let mut t = canvas();
    for n in 2..=256 {
        assert_eq!(
            send(&mut t, "a=f,i=3,f=24,s=1,v=1;AP8A"),
            format!("i=3,r={n};OK")
        );
    }
    assert!(send(&mut t, "a=f,i=3,f=24,s=1,v=1;AP8A").contains("E2BIG:"));
    assert_eq!(send(&mut t, "a=f,i=3,f=24,s=1,v=1,r=2;AP8A"), "i=3,r=2;OK");
    let before = snapshot(&t);
    assert_eq!(before.ops.len(), 256);
    assert!(send(&mut t, "a=f,i=3,f=24,s=1,v=1,r=2;AP8A").contains("E2BIG:"));
    assert!(Arc::ptr_eq(&before, &snapshot(&t)));
    assert_eq!(
        send(&mut t, "a=f,i=3,f=24,s=2,v=1,r=2;AP8AAP8A"),
        "i=3,r=2;OK"
    );
    assert_eq!(snapshot(&t).ops.len(), 255);
}
