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
                sixel::start_sixel(&mut ctx, true);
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
