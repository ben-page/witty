use super::*;

use witty_term::testing::status::{alphabet, batched, end_state, pre_states, sequences};

/// The slot's coalescing, within a batch and across a slot and the next
/// batch, never changes what the status engine ends with (#340), and keeps
/// exactly what a batch of the whole sequence keeps. Sequences of up to five
/// events reach neither the batch's caps (16 bells, 64 reports) nor the
/// slot's, so the two must agree exactly.
#[test]
fn merging_in_any_split_never_changes_what_the_status_engine_ends_with() {
    const LONGEST: u32 = 5;
    let alphabet = alphabet();
    let pre_states = pre_states();
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    let (mut runs, mut out) = (0, Vec::new());
    for sequence in sequences(&alphabet, LONGEST) {
        let kept = batched(&sequence);
        for split in 0..=sequence.len() {
            p.merge(t, sequence[..split].to_vec());
            p.merge(t, sequence[split..].to_vec());
            p.take(t, &mut out, Instant::now());
            assert_eq!(
                out, kept,
                "{sequence:?} merged split at {split} keeps what the whole batch keeps"
            );
            for (name, pre) in &pre_states {
                assert_eq!(
                    end_state(pre, &out),
                    end_state(pre, &sequence),
                    "from {name}, {sequence:?} merged split at {split} as {out:?}"
                );
                runs += 1;
            }
        }
    }
    // Every sequence of up to five events, at each of its len + 1 splits,
    // from each pre-state: 3 * sum over len of 7^len * (len + 1).
    let want: usize = (0..=LONGEST)
        .map(|l| 7_usize.pow(l) * (l as usize + 1))
        .sum();
    assert_eq!(runs, 3 * want);
}
