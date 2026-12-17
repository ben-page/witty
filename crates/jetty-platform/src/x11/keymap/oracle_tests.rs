//! The resolver against libxkbcommon, on a private Xvfb: for each layout, the map read with `GetMap` and the same
//! keymap's text from `xkbcomp`, compiled by libxkbcommon, must name the same keypad key for every keycode, real
//! modifier set and group of the keymap, and the same real modifiers for Alt, Super, Hyper, Meta and Num Lock. Needs `Xvfb`, `setxkbmap` and `xkbcomp`; never uses the owner's display.
//!
//! Only the keymap's own groups are compared, the only ones an X server sends in an event. Past them the two differ
//! by design: libxkbcommon first wraps the group by the keymap's count, the resolver goes by the key's own rule.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use x11rb::connection::RequestConnection as _;
use x11rb::protocol::xkb::{self, ConnectionExt as _, NameDetail};
use x11rb::protocol::xproto::{Atom, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use super::*;
use crate::keys::keysyms::keypad_key;
use crate::keys::real_mods::ModMap;
use crate::xkb::{Keymap, State};

/// How long Xvfb may take to report its display.
const START: Duration = Duration::from_secs(10);

/// The layouts compared: `setxkbmap`'s layout and options. In `us,de,fr` the keypad's decimal key has only two
/// groups, so the third goes by the key's out-of-range rule.
const LAYOUTS: [(&str, &[&str]); 7] = [
    ("us", &[]),
    ("us,de,fr,ru", &[]),
    ("us,de,fr", &[]),
    ("de", &["keypad:oss", "lv3:ralt_switch"]),
    ("fr", &["kpdl:commaoss"]),
    ("us", &["numpad:mac"]),
    ("us", &["altwin:hyper_win"]),
];

/// A private Xvfb, stopped (by its own pid) when dropped.
struct Xvfb {
    child: Child,
    display: String,
}

impl Xvfb {
    /// Starts Xvfb on a display it picks (`-displayfd`), with no TCP listener and no reset when the last client
    /// leaves (a reset would restore the default keymap).
    fn start() -> Self {
        let mut child = Command::new("Xvfb")
            .args(["-displayfd", "1", "-nolisten", "tcp", "-noreset"])
            .args(["-screen", "0", "640x480x24"])
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb starts (is it installed?)");
        let stdout = child.stdout.take().expect("Xvfb's stdout");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = tx.send(line);
        });
        let mut xvfb = Self {
            child,
            display: String::new(),
        };
        let line = rx.recv_timeout(START).expect("Xvfb reports its display");
        let number: u32 = line.trim().parse().expect("Xvfb's display number");
        xvfb.display = format!(":{number}");
        xvfb
    }
}

/// Runs `program` with `args` (which name the display), and returns its standard output.
fn run(program: &str, args: &[&str]) -> Vec<u8> {
    let out = Command::new(program)
        .args(args)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("{program} runs (is it installed?): {e}"));
    assert!(
        out.status.success(),
        "{program} {args:?}: {}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The core keyboard's map, read as an X11 key tap reads it: `GetMap` with [`map_parts`] in full, and the virtual
/// modifiers' indices from `GetNames`.
fn read_map(conn: &RustConnection) -> XkbMap {
    let device = xkb::ID::USE_CORE_KBD.into();
    let reply = conn
        .xkb_get_map(
            device,
            map_parts(),
            0u16.into(),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0u16.into(),
            0,
            0,
            0,
            0,
            0,
            0,
        )
        .expect("GetMap sent")
        .reply()
        .expect("GetMap's reply");
    let names = conn
        .xkb_get_names(device, NameDetail::VIRTUAL_MOD_NAMES)
        .expect("GetNames sent")
        .reply()
        .expect("GetNames' reply");
    let wanted: [Atom; 5] = VIRTUAL_MOD_NAMES.map(|name| {
        conn.intern_atom(true, name.as_bytes())
            .expect("InternAtom sent")
            .reply()
            .expect("InternAtom's reply")
            .atom
    });
    let vmods = virtual_mod_indices(
        names.virtual_mods.into(),
        names
            .value_list
            .virtual_mod_names
            .as_deref()
            .unwrap_or_default(),
        wanted,
    );
    XkbMap::new(&reply, vmods).expect("a usable map")
}

/// What one layout's comparison found.
#[derive(Default)]
struct Compared {
    comparisons: u64,
    /// The comparisons where libxkbcommon gave a keypad keysym.
    keypad: u64,
    different: u64,
    /// The first few differences.
    differences: Vec<String>,
}

/// The modifier map libxkbcommon gives the keymap `text`, as the Wayland tap builds it.
fn mod_map(text: &[u8]) -> ModMap {
    let keymap = Keymap::compile(text).expect("libxkbcommon compiles xkbcomp's keymap");
    let real = |name| keymap.real_mods(name).expect("a scratch state");
    ModMap::new(
        real(c"Alt"),
        real(c"Super"),
        real(c"Hyper"),
        real(c"Meta"),
        real(c"NumLock"),
    )
}

/// Compares the resolver on `map` with libxkbcommon on `text` for every keycode, real modifier set and group below
/// `groups` (the keymap's).
fn compare(map: &XkbMap, text: &[u8], groups: u16, out: &mut Compared) {
    let keymap = Keymap::compile(text).expect("libxkbcommon compiles xkbcomp's keymap");
    let mut state = State::new(&keymap).expect("a state");
    for group in 0..groups {
        for mods in 0..=255u8 {
            state.update_mask(u32::from(mods), 0, 0, u32::from(group));
            for keycode in 8..=255u8 {
                let ours = keypad_key(map.keysym(keycode, u16::from(mods) | group << 13));
                let theirs = keypad_key(state.key_sym(u32::from(keycode)));
                out.comparisons += 1;
                if theirs.is_some() {
                    out.keypad += 1;
                }
                if ours == theirs {
                    continue;
                }
                out.different += 1;
                if out.differences.len() < 20 {
                    out.differences.push(format!(
                        "keycode {keycode}, mods {mods:#04x}, group {group}: ours {ours:?}, libxkbcommon {theirs:?}"
                    ));
                }
            }
        }
    }
}

#[test]
#[ignore = "needs Xvfb, setxkbmap and xkbcomp"]
fn the_resolver_agrees_with_libxkbcommon() {
    assert!(
        crate::xkb::library().is_ok(),
        "this test needs libxkbcommon (libxkbcommon.so.0), which could not be loaded"
    );
    let xvfb = Xvfb::start();
    let (conn, _) = RustConnection::connect(Some(&xvfb.display)).expect("connect to Xvfb");
    conn.extension_information(xkb::X11_EXTENSION_NAME)
        .expect("QueryExtension")
        .expect("Xvfb has XKB");
    let version = conn
        .xkb_use_extension(1, 0)
        .expect("UseExtension sent")
        .reply()
        .expect("UseExtension's reply");
    assert!(version.supported, "XKB 1.0");

    let mut total = Compared::default();
    for (layout, options) in LAYOUTS {
        let mut args = vec![
            "-display",
            xvfb.display.as_str(),
            "-layout",
            layout,
            "-option",
            "",
        ];
        for option in options {
            args.extend(["-option", option]);
        }
        run("setxkbmap", &args);
        let text = run("xkbcomp", &["-w", "0", "-xkb", xvfb.display.as_str(), "-"]);
        let map = read_map(&conn);
        let mut one = Compared::default();
        // One group per layout.
        let groups = u16::try_from(layout.split(',').count()).expect("a few layouts");
        compare(&map, &text, groups, &mut one);
        let theirs = mod_map(&text);
        if map.mod_map() != theirs {
            one.different += 1;
            one.differences.push(format!(
                "the modifier map: ours {:?}, libxkbcommon {theirs:?}",
                map.mod_map()
            ));
        }
        println!(
            "{layout} {options:?}: {} comparisons, {} keypad keysyms, {} differences; {:?}",
            one.comparisons,
            one.keypad,
            one.different,
            map.mod_map()
        );
        assert!(
            one.keypad > 0,
            "{layout} {options:?}: no keypad keysym at all"
        );
        total.comparisons += one.comparisons;
        total.keypad += one.keypad;
        total.different += one.different;
        total.differences.extend(
            one.differences
                .into_iter()
                .map(|d| format!("{layout} {options:?}: {d}")),
        );
    }
    println!(
        "in all: {} comparisons, {} keypad keysyms, {} differences",
        total.comparisons, total.keypad, total.different
    );
    assert_eq!(
        total.different,
        0,
        "the resolver and libxkbcommon disagree; the first of each layout:\n{}",
        total.differences.join("\n")
    );
}
