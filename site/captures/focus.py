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
    time.sleep(.17)


def move(x, y):
    if connection.get_input_focus().focus != window:
        sys.exit("Witty is not focused")
    point = connection.screen().root.translate_coords(window, x, y)
    xtest.fake_input(connection, X.MotionNotify, x=point.x, y=point.y)
    connection.sync()
    time.sleep(.45)


def click(x, y, button=1):
    move(x, y)
    xtest.fake_input(connection, X.ButtonPress, button)
    connection.sync()
    time.sleep(.2)
    xtest.fake_input(connection, X.ButtonRelease, button)
    connection.sync()
    time.sleep(1)


scene = Path(tmp).name
shortcuts = {"history": "g", "merge": "g", "rebase": "g", "git": "g", "files": "b", "stage": "g", "manager": "e",
             "palette": "p", "search": "f"}
if scene in ("overview", "manager", "workspaces"):
    press("Alt_L", "w")
    press("r")
    time.sleep(.4)
    press("Control_L", "a")
    for letter in "harbor":
        press(letter)
    press("Return")
    time.sleep(.5)
    for name in ("storefront", "docs"):
        press("Control_L", "Shift_L", "d")
        time.sleep(.65)
        for letter in name:
            press(letter)
        press("Return")
        time.sleep(.5)
        press("Control_L", "Shift_L", "t")
        time.sleep(.5)
if scene == "overview":
    press("Control_L", "Shift_L", "o")
    time.sleep(1.25)
    click(380, 181)  # Group by workspace
    click(398, 699)  # Preview the blocked migration in Harbor
elif scene in shortcuts:
    press("Control_L", "Shift_L", shortcuts[scene])
    if scene in ("git", "stage", "files", "history", "merge", "rebase"):
        # Only this private checkout exists in the capture environment.
        # Wait for the blue Trust and Open button before clicking it.
        for _ in range(40):
            for offset in range(-90, 100, 6):
                pixel = window.get_image(487, 545 + offset, 1, 1, X.ZPixmap, 0xffffffff).data
                if pixel[0] > 200 and pixel[2] < 120:
                    break
            else:
                time.sleep(.15)
                continue
            break
        else:
            sys.exit("Missing Trust and Open button")
        time.sleep(.5)
        click(566, 558 + offset)
        time.sleep(.5)
        if scene == "stage":
            click(980, 645)  # Select the added line
        elif scene == "files":
            click(18, 389)  # Expand src
            click(117, 322)  # README.md
        elif scene == "merge":
            click(835, 267)  # Resolve
        elif scene == "rebase":
            click(840, 484, 3)  # Oldest change on this branch
            move(1070, 162)  # Interactive rebase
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
elif scene in ("wrap", "scroll", "light", "both", "bottom", "menus"):
    if scene in ("wrap", "scroll"):
        for _ in range(2):
            press("Control_L", "Shift_L", "t")
            time.sleep(.8)
    press("Control_L", "Alt_L", "3")
elif scene in ("tabs", "workspaces"):
    press("Alt_L", {"tabs": "t", "workspaces": "w"}[scene])
    if scene == "workspaces":
        press("w")
connection.close()
