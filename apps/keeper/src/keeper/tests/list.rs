//! `List`'s answer, in parts that fit a packet.

use super::*;
use crate::keeper::terminals::held_parts;
use jetty_protocol::keeper::HeldTerminal;

fn held(n: u64) -> Vec<HeldTerminal> {
    (1..=n)
        .map(|i| HeldTerminal {
            terminal: TerminalId(i),
            server: 10,
            pid: 100 + u32::try_from(i).expect("small"),
        })
        .collect()
}

fn ids(parts: &[FromKeeper]) -> Vec<(&'static str, usize)> {
    parts
        .iter()
        .map(|p| match p {
            FromKeeper::Held { terminals } => ("Held", terminals.len()),
            FromKeeper::HeldMore { terminals } => ("HeldMore", terminals.len()),
            other => panic!("not a list part: {other:?}"),
        })
        .collect()
}

#[test]
fn a_list_over_the_packet_goes_in_parts_for_a_v3_peer() {
    let parts = held_parts(held(5), 2, 3);
    assert_eq!(ids(&parts), [("HeldMore", 2), ("HeldMore", 2), ("Held", 1)]);
    // The parts, in order, are the whole list.
    let all: Vec<HeldTerminal> = parts
        .into_iter()
        .flat_map(|p| match p {
            FromKeeper::Held { terminals } | FromKeeper::HeldMore { terminals } => terminals,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(all, held(5));
}

#[test]
fn a_whole_number_of_parts_still_ends_in_a_held() {
    assert_eq!(
        ids(&held_parts(held(4), 2, 3)),
        [("HeldMore", 2), ("Held", 2)]
    );
    assert_eq!(ids(&held_parts(held(2), 2, 3)), [("Held", 2)]);
}

#[test]
fn an_empty_list_is_one_empty_held() {
    assert_eq!(
        held_parts(vec![], 2, 3),
        [FromKeeper::Held { terminals: vec![] }]
    );
}

/// A part size of 0 is taken as 1, so the parts end.
#[test]
fn a_part_size_of_zero_still_ends() {
    assert_eq!(
        ids(&held_parts(held(2), 0, 3)),
        [("HeldMore", 1), ("Held", 1)]
    );
}

/// A v2 peer cannot read parts: it gets the first `per`, as one `Held`.
#[test]
fn a_v2_peer_gets_one_held_cut_to_the_part_size() {
    assert_eq!(
        held_parts(held(5), 2, 2),
        [FromKeeper::Held { terminals: held(2) }]
    );
    assert_eq!(
        held_parts(held(1), 2, 2),
        [FromKeeper::Held { terminals: held(1) }]
    );
}

/// A `List` sends each part, in order, to a v3 connection.
#[test]
fn a_list_sends_each_part() {
    let mut rig = Rig::new();
    let (server, _starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);
    let _ = s.received();
    assert_eq!(rig.msg(&s, ToKeeper::List, vec![]), Flow::Go);
    assert_eq!(s.msgs(), [FromKeeper::Held { terminals: vec![] }]);
}
