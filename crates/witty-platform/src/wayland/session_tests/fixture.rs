//! A private Wayland display for the window-session tests. The Rust server in wayland-backend
//! handles the registry and sync requests. Only a surface and optional activation are offered.

use std::ffi::CString;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::ptr::NonNull;
use std::sync::Arc;
use std::thread;

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WaylandDisplayHandle,
    WaylandWindowHandle, WindowHandle,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_backend::message;
use wayland_backend::protocol::{
    Argument::{NewId, Object, Str},
    Message,
};
use wayland_backend::server::{
    Backend, ClientId, GlobalHandler, GlobalId, Handle, ObjectData, ObjectId,
};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{wl_compositor::WlCompositor, wl_surface::WlSurface};
use wayland_client::{Connection, Proxy, delegate_noop};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

use super::State;

#[derive(Default)]
pub(super) struct Seen {
    pub(super) activations: Vec<String>,
    pub(super) requests: u32,
    targeted: Option<ObjectId>,
    pub(super) closed: bool,
    surface: Option<ObjectId>,
}

struct Compositor;

impl GlobalHandler<Seen> for Compositor {
    fn bind(
        self: Arc<Self>,
        _: &Handle,
        _: &mut Seen,
        _: ClientId,
        _: GlobalId,
        _: ObjectId,
    ) -> Arc<dyn ObjectData<Seen>> {
        self
    }
}

impl ObjectData<Seen> for Compositor {
    fn request(
        self: Arc<Self>,
        handle: &Handle,
        seen: &mut Seen,
        _: ClientId,
        msg: Message<ObjectId, OwnedFd>,
    ) -> Option<Arc<dyn ObjectData<Seen>>> {
        let interface = msg.sender_id.interface();
        let method = interface.requests[usize::from(msg.opcode)].name;
        match (method, msg.args.as_slice()) {
            ("create_surface", [NewId(id)]) => {
                seen.surface = Some(id.clone());
                return Some(self);
            }
            ("get_activation_token", [NewId(_)]) => return Some(self),
            ("set_surface", [Object(id)]) => {
                assert_eq!(Some(id), seen.surface.as_ref());
                seen.targeted = Some(msg.sender_id);
            }
            ("commit", []) => {
                assert_eq!(seen.targeted.take(), Some(msg.sender_id.clone()));
                seen.requests += 1;
                let token = CString::new(format!("tok-{}", seen.requests)).unwrap();
                // xdg_activation_token_v1 has a single event, done.
                assert_eq!(interface.events[0].name, "done");
                handle
                    .send_event(message!(msg.sender_id, 0, [Str(Some(Box::new(token)))]))
                    .unwrap();
            }
            ("activate", [Str(Some(token)), Object(id)]) => {
                assert_eq!(Some(id), seen.surface.as_ref());
                seen.activations.push(token.to_str().unwrap().to_owned());
            }
            ("destroy", []) => {
                if interface.name == XdgActivationV1::interface().name {
                    seen.closed = true;
                }
            }
            _ => panic!("unexpected request {}.{method}", interface.name),
        }
        None
    }

    fn destroyed(self: Arc<Self>, _: &Handle, _: &mut Seen, _: ClientId, _: ObjectId) {}
}

fn serve(stream: UnixStream, activation: bool) -> Seen {
    let mut backend = Backend::<Seen>::new().unwrap();
    let mut handle = backend.handle();
    handle.create_global(WlCompositor::interface(), 1, Arc::new(Compositor));
    if activation {
        handle.create_global(XdgActivationV1::interface(), 1, Arc::new(Compositor));
    }
    let client = handle.insert_client(stream, Arc::new(())).unwrap();
    let mut seen = Seen::default();
    // A stalled roundtrip loses the connection instead of hanging the test.
    let timeout = Timespec {
        tv_sec: 10,
        tv_nsec: 0,
    };
    while handle.get_client_data(client.clone()).is_ok() {
        let fd = backend.poll_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        assert_eq!(poll(&mut fds, Some(&timeout)).unwrap(), 1, "client stalled");
        backend.dispatch_all_clients(&mut seen).unwrap();
        backend.flush(None).unwrap();
    }
    seen
}

/// The toolkit owns both proxies and does its own socket reads.
pub(super) struct Window {
    conn: Connection,
    surface: WlSurface,
}

impl Window {
    /// Read all events up to the server's sync reply without dispatching the guest queue.
    pub(super) fn read_events(&self) {
        self.conn.roundtrip().unwrap();
    }
}

delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore WlSurface);

#[allow(unsafe_code)]
impl HasDisplayHandle for Window {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let display = NonNull::new(self.conn.backend().display_ptr().cast()).unwrap();
        // SAFETY: the borrowed window keeps the connection owning this display alive.
        Ok(unsafe { DisplayHandle::borrow_raw(WaylandDisplayHandle::new(display).into()) })
    }
}

#[allow(unsafe_code)]
impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let surface = NonNull::new(self.surface.id().as_ptr().cast()).unwrap();
        // SAFETY: the test window owns the connection and keeps this surface alive throughout the borrow.
        Ok(unsafe { WindowHandle::borrow_raw(WaylandWindowHandle::new(surface).into()) })
    }
}

pub(super) fn with_display(activation: bool, check: impl FnOnce(&Window)) -> Seen {
    let (client, server) = UnixStream::pair().unwrap();
    let worker = thread::spawn(move || serve(server, activation));
    {
        let conn = Connection::from_socket(client)
            .expect("the private Wayland test needs libwayland-client");
        let (globals, queue) = registry_queue_init::<State>(&conn).unwrap();
        let qh = queue.handle();
        let compositor = globals.bind::<WlCompositor, _, _>(&qh, 1..=1, ()).unwrap();
        let surface = compositor.create_surface(&qh, ());
        let window = Window { conn, surface };
        check(&window);
        // Closing the guest leaves the toolkit's own objects and socket usable.
        assert!(window.surface.is_alive());
        window.surface.destroy();
        globals.destroy();
        window.conn.roundtrip().unwrap();
    }
    worker.join().unwrap()
}
