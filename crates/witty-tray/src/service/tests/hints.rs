//! The one-time hints about the notification service.

use super::*;

#[test]
fn service_check_hint_once() {
    let h = start(Options::default());
    h.check
        .send(ServiceCheck {
            tray_host: false,
            notification_service: true,
        })
        .unwrap();
    let ClientMsg::DesktopServices {
        tray_host,
        notification_service,
        hint,
    } = h.next_out()
    else {
        panic!("expected DesktopServices");
    };
    assert!(!tray_host && notification_service);
    assert!(
        hint.expect("a hint the first time")
            .contains("AppIndicator")
    );
    let told = *h
        .saved_hints
        .lock()
        .unwrap()
        .last()
        .expect("the hint is saved");
    assert!(told.told_tray && !told.told_notifications, "{told:?}");

    // The next helper start has been told already.
    let h = start(Options {
        hints: told,
        ..Options::default()
    });
    h.check
        .send(ServiceCheck {
            tray_host: false,
            notification_service: true,
        })
        .unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::DesktopServices {
            tray_host: false,
            notification_service: true,
            hint: None,
        }
    );

    // Both present: nothing to say.
    let h = start(Options::default());
    h.check
        .send(ServiceCheck {
            tray_host: true,
            notification_service: true,
        })
        .unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::DesktopServices {
            tray_host: true,
            notification_service: true,
            hint: None,
        }
    );
    assert!(
        h.saved_hints.lock().unwrap().is_empty(),
        "nothing told, nothing saved"
    );
}

#[test]
fn no_hint_for_a_service_the_helper_does_not_use() {
    let h = start(Options {
        tray: false,
        ..Options::default()
    });
    h.check
        .send(ServiceCheck {
            tray_host: false,
            notification_service: true,
        })
        .unwrap();
    // Reported as not missing: no standing "install a tray host" line for
    // an icon the user turned off.
    assert_eq!(
        h.next_out(),
        ClientMsg::DesktopServices {
            tray_host: true,
            notification_service: true,
            hint: None,
        }
    );
}

#[test]
fn no_hint_for_notifications_when_they_are_off() {
    let h = start(Options {
        notifier: false,
        ..Options::default()
    });
    h.check
        .send(ServiceCheck {
            tray_host: true,
            notification_service: false,
        })
        .unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::DesktopServices {
            tray_host: true,
            notification_service: true,
            hint: None,
        }
    );
}

/// A tray that comes or goes while the helper runs changes what the Overview says, without a hint: it was there.
#[test]
fn a_later_check_is_reported_without_a_hint() {
    let h = start(Options::default());
    for tray_host in [true, false, true] {
        h.check
            .send(ServiceCheck {
                tray_host,
                notification_service: true,
            })
            .unwrap();
        assert_eq!(
            h.next_out(),
            ClientMsg::DesktopServices {
                tray_host,
                notification_service: true,
                hint: None,
            }
        );
    }
    assert!(
        h.saved_hints.lock().unwrap().is_empty(),
        "nothing told, nothing saved"
    );
}
