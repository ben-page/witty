# 0067. Decode inline terminal images in each window

- Status: Accepted
- Date: 2026-12-21
- Decider: owner

## Context

A program can transmit a picture while no window is attached. It can also ask how much space the
picture will occupy and write its next prompt immediately. An Overview preview and a second window
can show the same terminal at different scales. If a window decides where an image goes, the cursor
and the text below it can disagree between views. If the server decodes images, window traffic
expands to raw pixels and the long-lived server runs the decoders for every terminal.

## Decision

Keep the geometry, placement, replies and bounded encoded sources in the terminal. Decode static and animated
images in a worker in each window. The server can operate without a window and reconnecting clients
can recover the visible images from a snapshot.

- The last accepted resize with a physical cell measurement supplies it to the PTY and the terminal.
  A resize without that measurement keeps the previous one. The same rule applies to an Overview
  resize under [ADR 0066](0066-typing-in-a-preview-resizes-its-terminal.md). A detached terminal
  retains its measurement. Before the first measurement the server reports zero pixel dimensions
  to the PTY and leaves size queries unanswered. A PTY pixel extent outside the platform's 16-bit
  range also becomes zero.
- [The engine](0020-own-vt-engine.md) processes direct Kitty RGB, RGBA and PNG data, sixel data
  and inline iTerm2 images. It decodes base64 transport and reads raster dimensions. It bounds
  transfer lengths, checks geometry and applies cursor movement independently of any decoder.
  An acknowledgement means the terminal accepted the transfer. If a worker subsequently rejects
  an encoded raster, the window omits that image. It sends no delayed reply to the program.
- Limit each raster axis to 4,096 pixels, each encoded source to 16 MiB and the terminal's retained
  encoded data to 32 MiB. Bound each terminal to 4,096 sources and 16,384 placements. Source IDs
  are generations, so reusing a program's ID cannot make stale pixels fit a new placement.
  Share immutable source bytes under the [terminal lock](0060-server-threads-and-who-takes-the-terminal-lock.md).
  Frame and write them on the session thread after releasing that lock.
- The first visible update includes a complete image snapshot. Subsequent updates include one only
  when the visible placements or their sources change. A replacement snapshot contains each
  visible source once. A window keeps a 128 MiB texture budget and bounds decode work separately.
- [Server upgrade](0055-the-upgrade-as-built.md) drops sources, placements and partial image data.
  Resume consuming any interrupted graphics string through its terminator. Do not enlarge the
  takeover format or persist images in workspace state.

## Consequences

Two windows may decode the same source. Scrolling an image can resend its encoded bytes. The
window does not need earlier image deltas to show a replacement snapshot. Ordinary typing over
an unchanged set of placements carries no source bytes.

**Rejected.** Printed bytes cannot authorize a host file read, a shared-memory transfer, a download
or URL retrieval.

## Revision for direct Kitty graphics

Use the locked flate2 implementation to read a 24-byte PNG header from at most 8,192
bytes of compressed input in the terminal. The four-byte big-endian uncompressed size
prefix counts against the source limit. Only the window inflates the full raster. It checks
the exact output length, stream end and dimensions. The terminal retains palette indices
for indexed images. Each window resolves the current terminal palette and discards stale
textures after a palette change.

Use cell rectangles to keep surviving parts of an erased placement. Bound each placement
to 64 rectangles and include fragments in the existing placement budget. A relative
placement follows at most eight parent links. Removing a parent removes its dependents.
At the source count limit an incoming image can replace the oldest unused named source
on that screen. The earlier byte limits still apply.


## Revision for Kitty animation

The server keeps encoded root pixels and immutable frame operations for direct RGB, RGBA
and PNG images. A later edit cannot change what an earlier copy reads. Frame numbers
index the current timeline. Each operation can refer only to the root or earlier canvases.
Prune unreferenced operations on edits. Limit a source to 256 frames and 256 retained
operations. Charge 32 bytes for the animation, eight per frame and 64 per operation in
addition to encoded payloads against both source and terminal budgets.

A snapshot includes the frame list, operations, playback controls and a revision counter.
Compare revisions alongside placements so that a seek or edit reaches every visible
window without sending pixels on every clock tick. A window keeps its own clock and
loop count per terminal image. Reconnecting can change the playback position. The
decoder shares its time between visible images and budgets up to 128 MiB of temporary
pixel storage for composition. A window displays at most 30 animation updates per second
across all images. The texture budget is separate. File and shared-memory transfers,
temporary file deletion and downloads remain disabled.

## Revision for clicks on images

A plain click on an image opens it in the side preview, and a right click opens Witty's menu,
even while the program reads the mouse. The agents that draw images also read the mouse, so
leaving them the click would leave the feature out where it is most used. The window withholds
the press until it knows what it is. Leaving the pressed cell sends the program the press and
the drag. A click with a modifier goes to the program, and so does one on an image behind text.
A program that wants plain clicks on its own images loses them. A program that needs them would
be evidence against this choice.

The preview holds the source rather than the placement, so it stays after the image scrolls away
or the program deletes it. That source and its texture are outside the budgets above, and there is
at most one of each. No protocol carries a file path with an image, so Witty offers none and
does not guess one from nearby text.
