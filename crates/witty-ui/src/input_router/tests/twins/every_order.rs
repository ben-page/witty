//! Every short order in which two twins go down, repeat and come up, in every cut into frames.

use std::collections::HashSet;

use super::*;

/// Every order in which `keys` can go down, repeat and come up in `steps` events, then all come up. Only the last key
/// pressed repeats, while it is held, as on a real keyboard.
fn orders(keys: &[OnKeyboard], steps: usize) -> Vec<Vec<Does>> {
    fn go(
        keys: &[OnKeyboard],
        left: usize,
        held: &mut Vec<OnKeyboard>,
        last: Option<u32>,
        so_far: &mut Vec<Does>,
        out: &mut Vec<Vec<Does>>,
    ) {
        if left == 0 {
            let mut all = so_far.clone();
            all.extend(held.iter().map(|&k| Up(k)));
            out.push(all);
            return;
        }
        for &k in keys {
            if let Some(i) = held.iter().position(|h| h.code == k.code) {
                so_far.push(Up(k));
                held.remove(i);
                go(keys, left - 1, held, last, so_far, out);
                held.insert(i, k);
                so_far.pop();
                if last == Some(k.code) {
                    so_far.push(Again(k));
                    go(keys, left - 1, held, last, so_far, out);
                    so_far.pop();
                }
            } else {
                so_far.push(Down(k));
                held.push(k);
                go(keys, left - 1, held, Some(k.code), so_far, out);
                held.pop();
                so_far.pop();
            }
        }
    }
    let mut out = Vec::new();
    go(
        keys,
        steps,
        &mut Vec::new(),
        None,
        &mut Vec::new(),
        &mut out,
    );
    out
}

/// `does` cut into frames in every way: bit `i` of the cut ends a frame after event `i`.
fn cuts(does: &[Does]) -> impl Iterator<Item = Vec<&[Does]>> {
    (0..1_usize << (does.len() - 1)).map(move |cut| {
        let mut frames = Vec::new();
        let mut from = 0;
        for i in 0..does.len() {
            if i + 1 == does.len() || cut >> i & 1 == 1 {
                frames.push(&does[from..=i]);
                from = i + 1;
            }
        }
        frames
    })
}

/// The name a key goes by.
fn name_of(k: OnKeyboard) -> KeyCode {
    match k.recorded {
        RecordedKey::Keypad(key) => named(keypad_name(key)),
        RecordedKey::MainTwin(KeypadKey::Left) => LEFT,
        RecordedKey::MainTwin(_) => KeyCode::Char(k.text.chars().next().expect("a text key")),
    }
}

/// What the program should get for `does`.
fn ideal(does: &[Does]) -> Vec<Sent> {
    does.iter()
        .map(|d| match *d {
            Down(k) | DownUnseen(k) => press(name_of(k), k.text),
            Again(k) => again(name_of(k), k.text),
            Up(k) | UpUnseen(k) => up(name_of(k)),
        })
        .collect()
}

/// Each of `does` typed once, and no key is down in the program at the end.
fn assert_typed_and_up(does: &[Does], sent: &[Routed], what: &str) {
    let mut typed = does
        .iter()
        .filter(|d| !matches!(d, Up(_) | UpUnseen(_)))
        .count();
    let mut down = HashSet::new();
    for r in sent {
        match r {
            Routed::Key(e) if e.kind == KeyKind::Release => {
                down.remove(&e.key);
                continue;
            }
            Routed::Key(e) => {
                down.insert(e.key);
            }
            Routed::Text(_) => {}
            other => panic!("{what}: {other:?}"),
        }
        assert!(typed > 0, "{what}: typed twice: {sent:?}");
        typed -= 1;
    }
    assert_eq!(typed, 0, "{what}: not typed: {sent:?}");
    assert_eq!(down, HashSet::new(), "{what}: left down: {sent:?}");
}

/// Whether a key repeats before another goes down in one of `frames`: egui gives nothing to tell which of the two
/// presses the record is for.
fn is_ambiguous(frames: &[&[Does]]) -> bool {
    frames.iter().any(|f| {
        f.iter().enumerate().any(|(i, d)| {
            matches!(d, Again(k) if f[i..].iter().any(|d| matches!(d, Down(o) if o.code != k.code)))
        })
    })
}

/// Runs every order of `steps` events of `keys` in every cut into frames, each record in its event's frame.
fn assert_kept_apart(keys: &[OnKeyboard], steps: usize) {
    for does in orders(keys, steps) {
        for frames in cuts(&does) {
            let mut k = Keyboard::new();
            let sent: Vec<_> = frames
                .iter()
                .flat_map(|f| k.frame_with(f, Modifiers::NONE))
                .collect();
            let what = format!("{:?}", frames.iter().map(|f| ideal(f)).collect::<Vec<_>>());
            if is_ambiguous(&frames) {
                assert_typed_and_up(&does, &sent, &what);
            } else {
                assert_eq!(as_keys(sent), ideal(&does), "{what}");
            }
            assert!(k.all_up(), "{what}");
        }
    }
}

#[test]
fn every_order_of_two_twins_in_any_frames_keeps_them_apart() {
    assert_kept_apart(&[MAIN_5, KP_5], 6);
}

#[test]
fn every_order_of_keypad_four_and_both_its_main_twins_keeps_them_apart() {
    // Num Lock off: Keypad 4 shares its egui key with the Left arrow and its physical key with the 4.
    assert_kept_apart(&[MAIN_4, KP_LEFT, MAIN_LEFT], 4);
}

/// `d` with no record in its frame.
fn unseen(d: Does) -> Does {
    match d {
        Down(k) => DownUnseen(k),
        Up(k) => UpUnseen(k),
        other => other,
    }
}

/// Runs `frames` with the records of each frame's last `late(frame)` events a frame late, which is how a tap that is
/// behind gives them, and checks that nothing is typed twice, lost or left down. With `drops_first`, the first frame
/// is the first with the keyboard back, whose drain the app drops.
fn assert_late_records_hold(frames: &[&[Does]], drops_first: bool, late: impl Fn(usize) -> usize) {
    let mut k = Keyboard::new();
    k.drops_records = drops_first;
    let mut sent = Vec::new();
    let mut owed: Vec<Does> = Vec::new();
    let mut what = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        for d in owed.drain(..) {
            k.late(d);
        }
        let on_time = f.len() - late(i).min(f.len());
        let (seen, behind) = f.split_at(on_time);
        let does: Vec<_> = seen
            .iter()
            .copied()
            .chain(behind.iter().map(|&d| unseen(d)))
            .collect();
        owed.extend(behind);
        let got = k.frame_with(&does, Modifiers::NONE);
        what.push(format!(
            "{:?} + late {:?} -> {got:?}",
            ideal(seen),
            ideal(behind)
        ));
        sent.extend(got);
    }
    let does: Vec<_> = frames.iter().flat_map(|f| f.iter().copied()).collect();
    assert_typed_and_up(&does, &sent, &what.join("\n"));
}

#[test]
fn no_twin_stays_down_whatever_records_come_a_frame_late() {
    for twins in [[MAIN_5, KP_5], [MAIN_4, KP_LEFT], [MAIN_LEFT, KP_LEFT]] {
        for does in orders(&twins, 4) {
            for frames in cuts(&does) {
                // Each frame's last record late or not, in every combination; then whole frames late.
                for which in 0..1_usize << frames.len() {
                    assert_late_records_hold(&frames, false, |i| which >> i & 1);
                    assert_late_records_hold(&frames, false, |i| (which >> i & 1) * usize::MAX);
                }
            }
        }
    }
}

#[test]
fn no_twin_stays_down_when_the_first_frames_records_are_dropped() {
    for twins in [[MAIN_5, KP_5], [MAIN_4, KP_LEFT], [MAIN_LEFT, KP_LEFT]] {
        for does in orders(&twins, 5) {
            for frames in cuts(&does) {
                let mut k = Keyboard::new();
                k.drops_records = true;
                let sent: Vec<_> = frames
                    .iter()
                    .flat_map(|f| k.frame_with(f, Modifiers::NONE))
                    .collect();
                let what = format!("{:?}", frames.iter().map(|f| ideal(f)).collect::<Vec<_>>());
                assert_typed_and_up(&does, &sent, &what);
            }
        }
    }
}

#[test]
fn no_twin_stays_down_when_the_first_frames_records_are_dropped_and_others_come_late() {
    // The first frame's events never get a record, so a late record must not be spent on one of them.
    for twins in [[MAIN_5, KP_5], [MAIN_4, KP_LEFT], [MAIN_LEFT, KP_LEFT]] {
        for does in orders(&twins, 4) {
            for frames in cuts(&does) {
                for which in 0..1_usize << frames.len() {
                    assert_late_records_hold(&frames, true, |i| which >> i & 1);
                    assert_late_records_hold(&frames, true, |i| (which >> i & 1) * usize::MAX);
                }
            }
        }
    }
}

#[test]
fn a_frames_late_records_are_spent_in_their_order() {
    // Keypad 5's press is a repeat to egui, so it is not remembered: the main 5's record is of the first press left,
    // Keypad 5's of the last.
    let first = [Down(MAIN_5), Down(KP_5), Up(MAIN_5), Again(KP_5)];
    for drops_first in [false, true] {
        assert_late_records_hold(&[&first, &[Again(KP_5), Up(KP_5)]], drops_first, |i| {
            if i == 0 { usize::MAX } else { 0 }
        });
    }
}
