use super::*;
use crate::testing::status::{alphabet, end_state, pre_states, sequences};

#[test]
fn coalescing_never_changes_what_the_status_engine_ends_with() {
    const LONGEST: u32 = 6;
    let alphabet = alphabet();
    let pre_states = pre_states();
    let mut runs = 0;
    let mut b = EventBatch::new();
    for sequence in sequences(&alphabet, LONGEST) {
        b.clear();
        for e in &sequence {
            b.push(e.clone());
        }
        for (name, pre) in &pre_states {
            assert_eq!(
                end_state(pre, b.events()),
                end_state(pre, &sequence),
                "from {name}, {sequence:?} batched as {:?}",
                b.events()
            );
            runs += 1;
        }
    }
    // Every sequence of up to six events (7^0 + ... + 7^6), from each pre-state.
    assert_eq!(runs, 3 * (7_usize.pow(LONGEST + 1) - 1) / 6);
}
