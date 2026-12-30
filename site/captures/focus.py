#!/usr/bin/env python3
import re
import socket
import struct
import sys
import time
from pathlib import Path

_, tmp, display = sys.argv[:3]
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
time.sleep(.25)


def press(*chord):
    if connection.get_input_focus().focus != window:
        sys.exit("Witty is not focused")
    keys = [connection.keysym_to_keycode(XK.string_to_keysym(k)) for k in chord]
    for key in keys:
        xtest.fake_input(connection, X.KeyPress, key)
    for key in reversed(keys):
        xtest.fake_input(connection, X.KeyRelease, key)
    connection.sync()
    time.sleep(.25)


def click(x, y):
    if connection.get_input_focus().focus != window:
        sys.exit("Witty is not focused")
    point = connection.screen().root.translate_coords(window, x, y)
    xtest.fake_input(connection, X.MotionNotify, x=point.x, y=point.y)
    connection.sync()
    time.sleep(.25)
    xtest.fake_input(connection, X.ButtonPress, 1)
    connection.sync()
    time.sleep(.2)
    xtest.fake_input(connection, X.ButtonRelease, 1)
    connection.sync()
    time.sleep(1)


scene = Path(tmp).name
shortcuts = {"git": "g", "files": "b", "stage": "g", "manager": "e",
             "palette": "p", "search": "f"}
if scene in ("manager", "workspaces"):
    for name in ("website", "docs"):
        press("Control_L", "Shift_L", "d")
        for letter in name:
            press(letter)
        press("Return")
        time.sleep(.5)
if scene in shortcuts:
    press("Control_L", "Shift_L", shortcuts[scene])
    if scene in ("git", "stage", "files"):
        # Only this private checkout exists in the capture environment.
        # Wait for the blue Trust and Open button before clicking it.
        for _ in range(40):
            for offset in (0, 72, -72):
                pixel = window.get_image(350, 739 + offset, 1, 1, X.ZPixmap, 0xffffffff).data
                if pixel[0] > 200 and pixel[2] < 120:
                    break
            else:
                time.sleep(.15)
                continue
            break
        else:
            sys.exit("Missing Trust and Open button")
        time.sleep(.5)
        click(425, 739 + offset)
        if scene == "stage":
            click(604, 864 + offset)  # Select just the added line
        if scene == "files":
            click(145, 426 + offset)  # README.md
    if scene in ("palette", "search"):
        for letter in ("pane" if scene == "palette" else "refresh"):
            press(letter)
elif scene == "needs-you":
    press("Control_L", "Alt_L", "2")
elif scene == "shortcuts":
    press("Alt_L", "h")
    press("k")
elif scene == "split":
    press("Alt_L", "Shift_L", "Right")
elif scene == "scratch":
    press("F12")
elif scene in ("tabs", "menus", "workspaces"):
    press("Alt_L", {"tabs": "t", "menus": "f", "workspaces": "w"}[scene])
    if scene == "workspaces":
        press("w")
connection.close()
