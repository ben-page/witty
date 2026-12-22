//! Keep the terminal source budget available when a placement's last history row goes away.
use std::{sync::Arc, time::Instant};

use super::{
    Ctx, ImageFormat, ImagePlacement, ImageSource, MAX_SOURCE, MAX_TOTAL, install, iterm, kitty,
    sixel,
};
use crate::{Config, Discard, Size, ops::scrollback, state::State};

const RED: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVQI12P4z8AAAAMBAQAY3Y2wAAAAAElFTkSuQmCC";

fn screen() -> State {
    let mut config = Config::new(Size::new(8, 2));
    config.scrollback = 1;
    let mut state = State::new(config);
    state.cell_pixels = Some((8, 16));
    state
}

fn place(ctx: &mut Ctx<'_>, number: u32, data: Arc<[u8]>) {
    let src = ImageSource {
        id: 0,
        width: 4096,
        height: 1024,
        format: ImageFormat::Rgba,
        compressed: false,
        data,
        animation: None,
    };
    let rect = ImagePlacement {
        cols: 1,
        rows: 1,
        ..Default::default()
    };
    install(ctx, number, Some(src), Some((0, rect)), false).unwrap();
}

#[test]
fn transfer_headers_recover_space_after_the_history_anchor_is_evicted() {
    // Use a shared backing allocation for the two 4096x1024 sources, each charged at its full size.
    let bytes = Arc::<[u8]>::from(vec![0; MAX_SOURCE]);
    for protocol in ["kitty", "default kitty", "sixel", "iterm", "multipart"] {
        let mut state = screen();
        let mut ctx = Ctx {
            state: &mut state,
            now: Instant::now(),
            sink: &mut Discard,
        };
        place(&mut ctx, 0, bytes.clone());
        place(&mut ctx, 42, bytes.clone());
        assert_eq!(ctx.state.graphics.retained_bytes(), MAX_TOTAL);
        for _ in 0..3 {
            ctx.screen().linefeed();
        }
        match protocol {
            "kitty" => {
                kitty(&mut ctx, b"a=T,f=24,s=2,v=1,m=1;/wAA");
                kitty(&mut ctx, b"m=0;AP8A");
            }
            "default kitty" => {
                kitty(&mut ctx, b"i=23,f=24,s=2,v=1,m=1;/wAA");
                kitty(&mut ctx, b"m=0;AP8A");
                kitty(&mut ctx, b"a=p,i=23");
            }
            "sixel" => {
                sixel::start_sixel(&mut ctx, true, 7);
                sixel::sixel_byte(&mut ctx, b'~');
                sixel::end_sixel(&mut ctx, true);
            }
            "iterm" => iterm(&mut ctx, format!("File=inline=1:{RED}").as_bytes()),
            "multipart" => {
                iterm(&mut ctx, b"MultipartFile=inline=1");
                iterm(&mut ctx, format!("FilePart={RED}").as_bytes());
                iterm(&mut ctx, b"FileEnd");
            }
            _ => unreachable!(),
        }
        let g = &ctx.state.graphics;
        assert_eq!(g.visible(ctx.state, 0).placements.len(), 1, "{protocol}");
        assert_eq!(g.sources.len(), 2, "the named source remains reusable");
        assert!(g.retained_bytes() > MAX_SOURCE && g.retained_bytes() < MAX_TOTAL);
    }
}

#[test]
fn ed3_frees_anonymous_history_sources_immediately_but_keeps_live_and_named_images() {
    let mut state = screen();
    let mut ctx = Ctx {
        state: &mut state,
        now: Instant::now(),
        sink: &mut Discard,
    };
    let bytes = Arc::<[u8]>::from(vec![0; MAX_SOURCE]);
    place(&mut ctx, 0, bytes.clone());
    ctx.screen().linefeed();
    ctx.screen().linefeed();
    place(&mut ctx, 1, bytes);
    scrollback::erase_scrollback(&mut ctx);
    assert_eq!(ctx.state.graphics.retained_bytes(), MAX_SOURCE);
    assert_eq!(ctx.state.graphics.placements.len(), 1);
    assert_eq!(ctx.state.graphics.named.len(), 1);
}

#[test]
fn placement_cap_allows_replacement_but_rejects_growth() {
    let mut state = screen();
    let mut ctx = Ctx {
        state: &mut state,
        now: Instant::now(),
        sink: &mut Discard,
    };
    kitty(&mut ctx, b"a=T,i=1,p=1,f=24,s=1,v=1,C=1;/wAA");
    let g = &mut ctx.state.graphics;
    let rect = g.placements[0].rect;
    for number in 2..=super::MAX_PLACEMENTS {
        g.virtuals
            .insert((rect.source, u64::try_from(number).unwrap()), rect);
    }
    kitty(&mut ctx, b"a=p,i=1,p=1,c=2,r=1,C=1");
    assert_eq!(ctx.state.graphics.placements[0].rect.cols, 2);
    kitty(&mut ctx, b"a=p,i=1,p=2,c=2,r=1,U=1");
    assert_eq!(ctx.state.graphics.virtuals[&(rect.source, 2)].cols, 2);
    kitty(&mut ctx, b"a=p,i=1,c=1,r=1");
    assert_eq!(ctx.state.graphics.count(), super::MAX_PLACEMENTS);
    kitty(&mut ctx, b"a=T,i=1,p=2,f=24,s=1,v=1,C=1;AP8A");
    assert_eq!(ctx.state.graphics.count(), 1);
    assert_ne!(ctx.state.graphics.placements[0].rect.source, rect.source);
}

#[test]
fn source_cap_evicts_only_the_oldest_unused_source_on_valid_growth() {
    let mut state = screen();
    let mut ctx = Ctx {
        state: &mut state,
        now: Instant::now(),
        sink: &mut Discard,
    };
    kitty(&mut ctx, b"a=T,i=1,p=1,f=24,s=1,v=1,C=1;/wAA");
    kitty(&mut ctx, b"a=T,i=2,p=1,f=24,s=1,v=1,U=1;AP8A");
    let old = b"i=3,f=24,s=1,v=1;AP8A";
    kitty(&mut ctx, old);
    for n in 4..=super::MAX_SOURCES {
        kitty(&mut ctx, format!("i={n},f=24,s=1,v=1;AP8A").as_bytes());
    }
    let screen = ctx.state.screens.kind();
    assert_eq!(ctx.state.graphics.sources.len(), super::MAX_SOURCES);
    kitty(&mut ctx, b"i=7777,f=24,s=2,v=1;AP8A");
    assert_eq!(ctx.state.graphics.named[&(screen, 3)], 3);
    kitty(&mut ctx, b"i=4,f=24,s=1,v=1;/wAA");
    assert_ne!(ctx.state.graphics.named[&(screen, 4)], 4);
    assert_eq!(ctx.state.graphics.named[&(screen, 3)], 3);
    kitty(&mut ctx, b"i=7777,f=24,s=1,v=1;AP8A");
    let g = &ctx.state.graphics;
    assert_eq!(g.sources.len(), super::MAX_SOURCES);
    assert_eq!(g.named[&(screen, 1)], 1);
    assert_eq!(g.named[&(screen, 2)], 2);
    assert!(!g.named.contains_key(&(screen, 3)));
    assert!(g.named.contains_key(&(screen, 7777)));
    assert_eq!(g.retained_bytes(), 3 * super::MAX_SOURCES);
}

#[test]
fn unplaced_data_is_not_evicted_to_relax_the_byte_limit() {
    let mut state = screen();
    let mut ctx = Ctx {
        state: &mut state,
        now: Instant::now(),
        sink: &mut Discard,
    };
    let bytes = Arc::<[u8]>::from(vec![0; MAX_SOURCE]);
    place(&mut ctx, 1, bytes.clone());
    place(&mut ctx, 2, bytes);
    kitty(&mut ctx, b"a=d,d=a");
    kitty(&mut ctx, b"i=3,f=24,s=1,v=1;/wAA");
    assert_eq!(ctx.state.graphics.named.len(), 2);
    assert_eq!(ctx.state.graphics.retained_bytes(), MAX_TOTAL);
    kitty(&mut ctx, b"i=1,f=24,s=1,v=1;/wAA");
    assert_eq!(ctx.state.graphics.named.len(), 2);
    assert_eq!(ctx.state.graphics.retained_bytes(), MAX_SOURCE + 3);
}

#[test]
fn animation_overhead_and_patches_are_charged_until_replaced_or_deleted() {
    let mut state = screen();
    let mut ctx = Ctx {
        state: &mut state,
        now: Instant::now(),
        sink: &mut Discard,
    };
    kitty(&mut ctx, b"a=T,i=1,s=2,v=1,f=24,C=1;/wAAAP8A");
    kitty(&mut ctx, b"a=f,i=1,s=1,v=1,f=24,c=1;AP8A");
    let expected = 6 + 32 + 2 * 8 + 64 + 3;
    assert_eq!(ctx.state.graphics.retained_bytes(), expected);
    kitty(&mut ctx, b"a=f,i=1,s=2,v=1,f=24,m=1;AP8A");
    assert_eq!(ctx.state.graphics.retained_bytes(), expected + 3);
    kitty(&mut ctx, b"a=d,d=f,i=1,r=2");
    assert_eq!(ctx.state.graphics.retained_bytes(), 6 + 32 + 8);
    kitty(&mut ctx, b"a=f,i=1,s=1,v=1,f=24,c=1;AP8A");
    assert_eq!(ctx.state.graphics.retained_bytes(), expected);
    kitty(&mut ctx, b"a=c,i=1,r=2,c=1,w=1");
    assert_eq!(ctx.state.graphics.retained_bytes(), expected + 64);
    kitty(&mut ctx, b"a=T,i=1,s=1,v=1,f=24,C=1;/wAA");
    assert_eq!(ctx.state.graphics.retained_bytes(), 3);
    kitty(&mut ctx, b"a=a,i=1,s=2");
    assert_eq!(ctx.state.graphics.retained_bytes(), 3 + 32 + 8);
    kitty(&mut ctx, b"a=d,d=F,i=1");
    assert_eq!(ctx.state.graphics.retained_bytes(), 0);
}

#[test]
fn animation_rejects_both_source_and_terminal_overcommit_without_changing_state() {
    let mut state = screen();
    let mut ctx = Ctx {
        state: &mut state,
        now: Instant::now(),
        sink: &mut Discard,
    };
    let bytes = Arc::<[u8]>::from(vec![0; MAX_SOURCE]);
    place(&mut ctx, 1, bytes.clone());
    kitty(&mut ctx, b"a=f,i=1,s=1,v=1,f=24;AP8A");
    kitty(&mut ctx, b"a=f,i=1,s=2,v=1,f=24,m=1;AP8A");
    kitty(&mut ctx, b"a=a,i=1,s=2");
    assert_eq!(ctx.state.graphics.retained_bytes(), MAX_SOURCE);
    assert!(ctx.state.graphics.sources[&1].animation.is_none());
    let reserve = 3 + 32 + 2 * 8 + 64 + 3;
    place(&mut ctx, 2, Arc::from(&bytes[..MAX_SOURCE - reserve]));
    kitty(&mut ctx, b"a=T,i=3,s=1,v=1,f=24,C=1;/wAA");
    kitty(&mut ctx, b"a=f,i=3,s=1,v=1,f=24;AP8A");
    assert_eq!(ctx.state.graphics.retained_bytes(), MAX_TOTAL);
    kitty(&mut ctx, b"a=f,i=3,s=1,v=1,f=24;AAAA");
    assert_eq!(ctx.state.graphics.retained_bytes(), MAX_TOTAL);
    assert_eq!(
        ctx.state.graphics.sources[&3]
            .animation
            .as_ref()
            .unwrap()
            .frames
            .len(),
        2
    );
    kitty(&mut ctx, b"a=d,d=I,i=3");
    assert_eq!(ctx.state.graphics.retained_bytes(), MAX_TOTAL - reserve);
}
