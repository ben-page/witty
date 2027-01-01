//! The data control clipboard against a private compositor that offers a seat and, when asked to, the protocol.

use std::os::unix::net::UnixStream;
use std::thread::JoinHandle;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_backend::protocol::Argument::{Fd, NewId, Object, Str};
use wayland_backend::protocol::{Argument, Message};
use wayland_backend::server::{
    Backend, ClientId, GlobalHandler, GlobalId, Handle, ObjectData, ObjectId,
};

use wayland_client::Proxy;

use super::*;

/// Long enough for any answer here; only a fault waits it out.
const LONG: Duration = Duration::from_secs(10);

/// Who owns the clipboard.
enum Owner {
    /// A program the test stands in for, offering `mime`: its text, or `None` for one that never sends it.
    Program {
        mime: &'static str,
        text: Option<&'static str>,
    },
    /// A client's source.
    Client(ObjectId),
}

#[derive(Default)]
struct Desk {
    owner: Option<Owner>,
    devices: Vec<ObjectId>,
    /// The sources' names for their text.
    mimes: Vec<(ObjectId, String)>,
    /// Pipes of a program that never sends, held open.
    stalled: Vec<OwnedFd>,
}

struct Global;

impl GlobalHandler<Desk> for Global {
    fn bind(
        self: Arc<Self>,
        _: &Handle,
        _: &mut Desk,
        _: ClientId,
        _: GlobalId,
        _: ObjectId,
    ) -> Arc<dyn ObjectData<Desk>> {
        self
    }
}

fn send(
    handle: &Handle,
    to: &ObjectId,
    event: &str,
    args: impl IntoIterator<Item = Argument<ObjectId, std::os::fd::RawFd>>,
) {
    let opcode = to
        .interface()
        .events
        .iter()
        .position(|e| e.name == event)
        .expect("an event of this interface");
    let message = Message {
        sender_id: to.clone(),
        opcode: u16::try_from(opcode).unwrap(),
        args: args.into_iter().collect(),
    };
    handle.send_event(message).unwrap();
}

fn string(s: &str) -> Argument<ObjectId, std::os::fd::RawFd> {
    Str(Some(Box::new(std::ffi::CString::new(s).unwrap())))
}

impl Desk {
    /// Tells `device` what the clipboard holds.
    fn tell(&self, handle: &Handle, device: &ObjectId) {
        let mimes: Vec<String> = match &self.owner {
            None => {
                send(handle, device, "selection", [Object(ObjectId::null())]);
                return;
            }
            Some(Owner::Program { mime, .. }) => vec![(*mime).to_owned()],
            Some(Owner::Client(source)) => self
                .mimes
                .iter()
                .filter(|(s, _)| s == source)
                .map(|(_, m)| m.clone())
                .collect(),
        };
        let client = handle.get_client(device.clone()).unwrap();
        let offer = handle
            .create_object(
                client,
                ExtDataControlOfferV1::interface(),
                1,
                Arc::new(Global),
            )
            .unwrap();
        send(handle, device, "data_offer", [NewId(offer.clone())]);
        for m in mimes {
            send(handle, &offer, "offer", [string(&m)]);
        }
        send(handle, device, "selection", [Object(offer)]);
    }
}

impl ObjectData<Desk> for Global {
    fn request(
        self: Arc<Self>,
        handle: &Handle,
        desk: &mut Desk,
        _: ClientId,
        msg: Message<ObjectId, OwnedFd>,
    ) -> Option<Arc<dyn ObjectData<Desk>>> {
        let interface = msg.sender_id.interface();
        let method = interface.requests[usize::from(msg.opcode)].name;
        let sender = msg.sender_id;
        let mut args = msg.args.into_iter();
        match (method, args.next(), args.next()) {
            ("create_data_source", Some(NewId(_)), _) => return Some(self),
            ("get_data_device", Some(NewId(device)), _) => {
                desk.tell(handle, &device);
                desk.devices.push(device);
                return Some(self);
            }
            ("offer", Some(Str(Some(mime))), _) => {
                desk.mimes.push((sender, mime.into_string().unwrap()));
            }
            ("set_selection", Some(Object(source)), _) => {
                let new = (!source.is_null()).then_some(Owner::Client(source));
                if let Some(Owner::Client(old)) = std::mem::replace(&mut desk.owner, new) {
                    send(handle, &old, "cancelled", []);
                }
                for device in &desk.devices {
                    desk.tell(handle, device);
                }
            }
            ("receive", Some(Str(Some(mime))), Some(Fd(to))) => match &desk.owner {
                Some(Owner::Program { text: None, .. }) => desk.stalled.push(to),
                Some(Owner::Program {
                    text: Some(text), ..
                }) => File::from(to).write_all(text.as_bytes()).unwrap(),
                Some(Owner::Client(source)) => {
                    use std::os::fd::AsRawFd;
                    send(
                        handle,
                        source,
                        "send",
                        [Str(Some(mime)), Fd(to.as_raw_fd())],
                    );
                }
                None => {}
            },
            ("destroy", ..) => {}
            _ => panic!("unexpected request {}.{method}", interface.name),
        }
        None
    }

    /// A client that goes takes its device and its text along.
    fn destroyed(self: Arc<Self>, handle: &Handle, desk: &mut Desk, _: ClientId, id: ObjectId) {
        desk.devices.retain(|d| *d != id);
        if matches!(&desk.owner, Some(Owner::Client(s)) if *s == id) {
            desk.owner = None;
            for device in &desk.devices {
                if handle.object_info(device.clone()).is_ok() {
                    desk.tell(handle, device);
                }
            }
        }
    }
}

/// A compositor whose clipboard `owner` holds, and `N` connections to it. It ends with the last of them.
fn desk<const N: usize>(
    data_control: bool,
    owner: Option<Owner>,
) -> ([Connection; N], JoinHandle<()>) {
    let pairs: [(UnixStream, UnixStream); N] = std::array::from_fn(|_| UnixStream::pair().unwrap());
    let (clients, servers): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
    let server = thread::spawn(move || {
        let mut backend = Backend::<Desk>::new().unwrap();
        let mut handle = backend.handle();
        handle.create_global(WlSeat::interface(), 1, Arc::new(Global));
        if data_control {
            handle.create_global(ExtDataControlManagerV1::interface(), 1, Arc::new(Global));
        }
        let ids: Vec<_> = servers
            .into_iter()
            .map(|s| handle.insert_client(s, Arc::new(())).unwrap())
            .collect();
        let mut desk = Desk {
            owner,
            ..Desk::default()
        };
        let timeout = Timespec {
            tv_sec: 20,
            tv_nsec: 0,
        };
        while ids
            .iter()
            .any(|id| handle.get_client_data(id.clone()).is_ok())
        {
            let fd = backend.poll_fd();
            let mut fds = [PollFd::new(&fd, PollFlags::IN)];
            assert_eq!(poll(&mut fds, Some(&timeout)).unwrap(), 1, "client stalled");
            backend.dispatch_all_clients(&mut desk).unwrap();
            backend.flush(None).unwrap();
        }
    });
    let connections: Vec<_> = clients
        .into_iter()
        .map(|c| Connection::from_socket(c).expect("the test needs libwayland-client"))
        .collect();
    let Ok(connections) = connections.try_into() else {
        panic!("one connection per pair");
    };
    (connections, server)
}

fn program(mime: &'static str, text: &'static str) -> Owner {
    Owner::Program {
        mime,
        text: Some(text),
    }
}

#[test]
fn the_clipboard_holds_only_its_own_text() {
    for (owner, held) in [
        (Some(program(TEXT[0], "copied\r\ntwice")), true),
        (Some(program(TEXT[2], "copied\ntwice")), true),
        (Some(program(TEXT[0], "copied")), false),
        (
            Some(program(
                TEXT[0],
                "another program's, and longer than ours by far",
            )),
            false,
        ),
        (Some(program("image/png", "copied\ntwice")), false),
        (None, false),
    ] {
        let ([conn], server) = desk(true, owner);
        assert_eq!(holds_on(&conn, "copied\ntwice", LONG), Some(held));
        drop(conn);
        server.join().unwrap();
    }
}

#[test]
fn an_owner_that_does_not_send_is_not_waited_for() {
    let owner = Owner::Program {
        mime: TEXT[0],
        text: None,
    };
    let ([conn], server) = desk(true, Some(owner));
    assert_eq!(holds_on(&conn, "copied", Duration::from_millis(50)), None);
    drop(conn);
    server.join().unwrap();
}

#[test]
fn an_empty_clipboard_takes_the_text_and_serves_it() {
    let ([window, other], server) = desk(true, None);
    assert_eq!(offer_on(&window, "copied"), ClipboardOffer::Made);
    for _ in 0..2 {
        assert_eq!(holds_on(&other, "copied", LONG), Some(true));
    }
    // Another program copies: ours ends with it, and the thread that served it goes (the compositor sees both
    // connections close).
    drop(window);
    let mut next = Clipboard::open(&other).unwrap();
    let source = next.manager.create_data_source(&next.queue.handle(), ());
    source.offer(TEXT[0].to_owned());
    next.device.set_selection(Some(&source));
    next.queue.roundtrip(&mut next.state).unwrap();
    drop((next, source, other));
    server.join().unwrap();
}

#[test]
fn what_another_program_copied_stays() {
    for owner in [
        program(TEXT[0], "theirs"),
        // Not text, and a program that does not answer: still not ours to replace.
        program("image/png", ""),
        Owner::Program {
            mime: TEXT[0],
            text: None,
        },
    ] {
        let ([window], server) = desk(true, Some(owner));
        assert_eq!(offer_on(&window, "copied"), ClipboardOffer::Taken);
        drop(window);
        server.join().unwrap();
    }
}

#[test]
fn a_compositor_without_data_control_says_nothing() {
    let ([conn], server) = desk(false, None);
    assert_eq!(holds_on(&conn, "copied", LONG), None);
    assert_eq!(offer_on(&conn, "copied"), ClipboardOffer::Unsupported);
    drop(conn);
    server.join().unwrap();
}
