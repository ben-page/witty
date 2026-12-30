//! The caps on texts, unread mail and kept messages.

use super::*;

#[test]
fn text_of_16_kib_is_accepted_and_one_byte_more_refused() {
    let (mut m, a, b, _) = three();
    let full = "é".repeat(MAX_MESSAGE_TEXT / 2);
    assert_eq!(full.len(), 16_384);
    assert!(matches!(
        m.send(a, b, full.clone(), NOW),
        Ok(SendOutcome::Sent(_))
    ));
    assert_eq!(m.send(a, b, full + "x", NOW), Err(SendError::TooLong));
    for empty in ["", " \n\t"] {
        assert_eq!(m.send(a, b, empty.into(), NOW), Err(SendError::Empty));
    }
    assert_eq!(m.messages().len(), 1);
}

#[test]
fn the_21st_unread_is_refused() {
    let (mut m, a, b, c) = three();
    m.set_pause_after(50);
    for _ in 0..20 {
        sent(&mut m, a, b);
    }
    m.due_notices(NOW, |_| true);
    assert_eq!(send(&mut m, a, b), Err(SendError::MailboxFull));
    assert_eq!(send(&mut m, c, b), Err(SendError::MailboxFull));
    assert_eq!(m.read(b).len(), 20);
    sent(&mut m, a, b);
}

#[test]
fn a_held_message_keeps_its_place_in_a_filling_mailbox() {
    let (mut m, a, b, c) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    m.set_pause_after(50);
    for _ in 0..19 {
        sent(&mut m, c, b);
    }
    assert_eq!(send(&mut m, c, b), Err(SendError::MailboxFull));
    assert!(m.answer(q.id, Answer::Continue, NOW).unwrap().is_some());
    assert_eq!(m.read(b).len(), 20);
}

#[test]
fn a_full_mailbox_still_hears_from_witty() {
    let (mut m, a, b, c) = three();
    m.set_pause_after(50);
    sent(&mut m, a, b);
    for _ in 0..20 {
        sent(&mut m, c, a);
    }
    m.terminal_closed(term(2), NOW);
    let mail = m.read(a);
    assert_eq!(mail.len(), 21);
    assert_eq!(mail[20].from, Sender::Witty);
}

#[test]
fn the_501st_message_drops_the_oldest_read_one_first() {
    let (mut m, a, b, c) = three();
    let unread = sent(&mut m, a, c);
    let read = sent(&mut m, a, b);
    m.read(b);
    let next = sent(&mut m, a, b);
    for _ in 0..497 {
        m.user_typed(term(1), true, NOW);
        sent(&mut m, a, b);
        m.read(b);
    }
    assert_eq!(m.messages().len(), 500);
    assert!(m.message(read).is_some());
    m.take_changes();
    m.user_typed(term(1), true, NOW);
    let last = sent(&mut m, a, b);
    assert_eq!(m.messages().len(), MAX_KEPT_MESSAGES);
    assert!(m.message(read).is_none(), "the oldest read one");
    assert!(m.message(unread).is_some() && m.message(next).is_some());
    assert_eq!(m.take_changes(), [read, last], "a drop is a change");
}
