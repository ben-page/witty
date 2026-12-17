//! Header flags: only `NO_REPLY_EXPECTED` is kept; the others are read and dropped.

use witty_dbus::Message;

#[test]
fn other_flags_are_read_and_dropped() {
    let mut m = Message::method_return(7);
    m.serial = 3;
    m.destination = Some(":1.5".into());
    let mut bytes = m.encode().unwrap();
    bytes[2] = 0x7; // NO_REPLY_EXPECTED, NO_AUTO_START and ALLOW_INTERACTIVE_AUTHORIZATION
    let (decoded, used) = Message::decode(&bytes).unwrap();
    assert_eq!(used, bytes.len());
    assert!(decoded.no_reply);
    assert_eq!(decoded.encode().unwrap()[2], 0x1);
}
