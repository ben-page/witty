#!/usr/bin/env python3
import re
import socket
import struct
import sys
from pathlib import Path

_, tmp, display, *options = sys.argv
if not re.fullmatch(r":[1-9][0-9]*", display) or (Path(tmp) / "display").read_text().strip() != display[1:]:
    sys.exit("Refusing display " + display)

from Xlib import X, XK, Xatom
from Xlib.ext import xtest
from Xlib.display import Display

connection = Display(display)
with socket.fromfd(connection.fileno(), socket.AF_UNIX, socket.SOCK_STREAM) as peer:
    pid, _, _ = struct.unpack("3i", peer.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
    if pid != int((Path(tmp) / "xvfb").read_text()):
        sys.exit("Unexpected X server")

windows = connection.screen().root.query_tree().children
mapped = [w for w in windows if w.get_attributes().map_state == X.IsViewable]


def area(window):
    geometry = window.get_geometry()
    return geometry.width * geometry.height


window = max(mapped, key=area)
owner = window.get_full_property(connection.intern_atom("_NET_WM_PID"), Xatom.CARDINAL)
if not owner or Path(f"/proc/{owner.value[0]}/exe").resolve() != Path((Path(tmp) / "client").read_text().strip()):
    sys.exit("Unexpected window owner")
window.set_input_focus(X.RevertToParent, X.CurrentTime)
connection.sync()
if options == ["--tab-two"]:
    if connection.get_input_focus().focus != window:
        sys.exit("Witty is not focused")
    keys = [connection.keysym_to_keycode(XK.string_to_keysym(k)) for k in ("Control_L", "Alt_L", "2")]
    for key in keys:
        xtest.fake_input(connection, X.KeyPress, key)
    for key in reversed(keys):
        xtest.fake_input(connection, X.KeyRelease, key)
    connection.sync()
connection.close()
