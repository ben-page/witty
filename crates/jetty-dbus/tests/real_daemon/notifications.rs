//! The notifications client against a fake server on a real daemon.

use super::*;

#[test]
#[ignore = "needs dbus-daemon; run with --ignored"]
fn real_notify_against_a_fake_server() {
    const NAME: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    let daemon = Daemon::start();
    let server = daemon.connect();
    let (calls_tx, calls) = mpsc::channel();
    server
        .export(
            PATH,
            Box::new(move |m: &Message| {
                calls_tx.send(m.clone()).unwrap();
                match m.member.as_deref() {
                    Some("Notify") => {
                        Reply::Ok(Signature::parse("u").unwrap(), vec![Value::U32(7)])
                    }
                    Some("GetCapabilities") => Reply::Ok(
                        Signature::parse("as").unwrap(),
                        vec![Value::Array(
                            Signature::parse("s").unwrap(),
                            vec![Value::Str("actions".into())],
                        )],
                    ),
                    _ => Reply::empty(),
                }
            }),
        )
        .unwrap();
    assert_eq!(
        request_name(&server, NAME).unwrap(),
        RequestNameReply::PrimaryOwner
    );
    let client = daemon.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    let notes = Notifications::new(&client, &identity(), tx).unwrap();
    assert_eq!(notes.owner_at_start(), Some(server.unique_name()));
    assert_eq!(notes.capabilities().unwrap(), vec!["actions"]);
    let shown = notes
        .notify(&Notification {
            summary: "Build".into(),
            body: "Failed".into(),
            urgency: 1,
            expiry: Expiry::ServerDefault,
        })
        .unwrap();
    // The bus names the server that answered by its unique name.
    assert_eq!(shown.id, 7);
    assert_eq!(shown.server, server.unique_name());
    let _ = calls.recv_timeout(WAIT).unwrap(); // GetCapabilities
    let notify = calls.recv_timeout(WAIT).unwrap();
    assert_eq!(notify.member.as_deref(), Some("Notify"));
    assert_eq!(notify.signature.as_str(), "susssasa{sv}i");
    let emit = |member: &str, sig: &str, body: Vec<Value>| {
        server.emit(PATH, NAME, member, sig, body).unwrap();
    };
    emit(
        "ActivationToken",
        "us",
        vec![Value::U32(7), Value::Str("tok".into())],
    );
    emit(
        "ActionInvoked",
        "us",
        vec![Value::U32(7), Value::Str("default".into())],
    );
    emit(
        "NotificationClosed",
        "uu",
        vec![Value::U32(7), Value::U32(2)],
    );
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::Clicked {
            id: 7,
            token: Some("tok".into())
        }
    );
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::Closed { id: 7 }
    );
    notes.close(shown.id, &shown.server).unwrap();
    let close = calls.recv_timeout(WAIT).unwrap();
    assert_eq!(close.member.as_deref(), Some("CloseNotification"));
    assert_eq!(close.destination.as_deref(), Some(server.unique_name()));
}
