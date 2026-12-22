use super::*;
use witty_protocol::{ImageFrame, WireVec};

fn sequence(gaps: &[u32]) -> ImageAnimation {
    ImageAnimation {
        frames: WireVec::try_new(
            gaps.iter()
                .enumerate()
                .map(|(index, &gap_ms)| ImageFrame {
                    node: u16::try_from(index).unwrap(),
                    gap_ms,
                })
                .collect(),
        )
        .unwrap(),
        ops: WireVec::default(),
        current: 0,
        state: 3,
        loops: 1,
        seek: 0,
        revision: 0,
    }
}

fn step(player: &mut Playback, sequence: &ImageAnimation, ms: u64) -> Option<u16> {
    player.sample(sequence, Duration::from_millis(ms)).node
}

#[test]
fn skips_gapless_frames_including_root_and_skips_whole_elapsed_loops() {
    let mut player = Playback::default();
    let seq = sequence(&[0, 40, 0, 60, 0]);
    assert_eq!(step(&mut player, &seq, 0), Some(1));
    assert_eq!(step(&mut player, &seq, 39), Some(1));
    assert_eq!(step(&mut player, &seq, 40), Some(3));
    assert_eq!(step(&mut player, &seq, 100), Some(1));
    assert_eq!(step(&mut player, &seq, 1_000_000_000_099), Some(3));
    assert_eq!(step(&mut player, &seq, 1_000_000_000_100), Some(1));
}

#[test]
fn finite_run_holds_its_last_timed_frame_and_stop_resets_counter() {
    let mut player = Playback::default();
    let mut seq = sequence(&[15, 25, 0]);
    seq.loops = 3;
    assert_eq!(step(&mut player, &seq, 0), Some(0));
    assert_eq!(step(&mut player, &seq, 40), Some(0));
    assert_eq!(step(&mut player, &seq, 80), Some(1));
    assert_eq!(player.sample(&seq, Duration::from_secs(20)).wake, None);
    seq.state = 1;
    assert_eq!(step(&mut player, &seq, 20_001), Some(1));
    seq.state = 3;
    assert_eq!(step(&mut player, &seq, 20_005), Some(1));
    assert_eq!(step(&mut player, &seq, 20_030), Some(0));
}

#[test]
fn loading_parks_until_a_new_frame_arrives_then_gives_it_a_full_gap() {
    let mut player = Playback::default();
    let mut seq = sequence(&[10, 20]);
    seq.state = 2;
    assert_eq!(step(&mut player, &seq, 0), Some(0));
    let waiting = player.sample(&seq, Duration::from_millis(300));
    assert_eq!(waiting.node, Some(1));
    assert_eq!(waiting.wake, None);
    seq.frames
        .try_push(ImageFrame { node: 2, gap_ms: 0 })
        .unwrap();
    seq.frames
        .try_push(ImageFrame {
            node: 3,
            gap_ms: 100,
        })
        .unwrap();
    seq.revision += 1;
    assert_eq!(step(&mut player, &seq, 8000), Some(3));
    seq.state = 3;
    assert_eq!(step(&mut player, &seq, 8099), Some(3));
    assert_eq!(step(&mut player, &seq, 8100), Some(0));
}

#[test]
fn stop_freezes_the_visible_frame_and_an_explicit_seek_can_show_a_gapless_root() {
    let mut player = Playback::default();
    let mut seq = sequence(&[0, 10, 20]);
    assert_eq!(step(&mut player, &seq, 0), Some(1));
    assert_eq!(step(&mut player, &seq, 16), Some(2));
    seq.state = 1;
    assert_eq!(step(&mut player, &seq, 17), Some(2));
    seq.seek += 1;
    seq.current = 0;
    assert_eq!(step(&mut player, &seq, 18), Some(0));
    seq.seek += 1;
    seq.current = 1;
    seq.state = 3;
    assert_eq!(step(&mut player, &seq, 900), Some(1));
    seq.seek += 1;
    assert_eq!(step(&mut player, &seq, 917), Some(1));
    assert_eq!(step(&mut player, &seq, 927), Some(2));
}

#[test]
fn degenerate_timelines_do_not_spin() {
    for gaps in [&[0, 0][..], &[10, 0], &[20], &[]] {
        let mut clock = Playback::default();
        let seq = sequence(gaps);
        let current = clock.sample(&seq, Duration::ZERO);
        assert_eq!(current.wake, None);
        if gaps.iter().all(|&gap| gap == 0) {
            assert_eq!(current.node, None);
        } else {
            assert_eq!(current.node, Some(0));
        }
    }
}

#[test]
fn resuming_a_parked_loading_sequence_preserves_the_displayed_frame() {
    let mut player = Playback::default();
    let mut seq = sequence(&[40, 60]);
    seq.state = 2;
    assert_eq!(step(&mut player, &seq, 0), Some(0));
    assert_eq!(step(&mut player, &seq, 150), Some(1));
    seq.state = 3;
    assert_eq!(step(&mut player, &seq, 300), Some(1));
    assert_eq!(step(&mut player, &seq, 360), Some(0));
}
