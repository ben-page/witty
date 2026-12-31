# Images in terminal output

A program can draw a screenshot, diagram or plot directly in a terminal. Witty displays static
images and Kitty animations in the pane, the scratch terminal and the Overview preview. A program
running over SSH can send image bytes too. It cannot use an image command to read a file on your
computer, fetch a URL, use shared memory or save a download.

## Opening an image at full size

Click an image to open it in the [side preview](links.md#preview-an-image) with the same **Fit** and
zoom controls as a file. You see every pixel the program sent. If the program shrank the picture
before drawing it, open the original file to see more. An animation opens as the frame you clicked.

Right-click an image for **Open Preview** and **Copy Image**, above the usual pane menu. The side
preview has a **Copy image** button too. An image in the output carries no file name, so there is
no path to copy.

This works while a program such as Codex reads the mouse. Drag from an image to select text, or to
send the drag to the program. To send the program a click on an image, hold Ctrl or Alt. An image drawn behind
text takes no clicks.

If you see a path to a local screenshot, [hold Ctrl over the path](links.md#inspect-local-media)
to preview the file. Sending a screenshot to an agent depends on the agent's own input controls.

## Choosing an output format

If a tool offers a choice, use direct output or a stream of image data. Some tools default to
asking the terminal to open a temporary file. Witty refuses that request.

- **Kitty graphics** accepts direct RGB, RGBA, palette indices with optional alpha, and PNG.
  All four pixel formats and PNG accept zlib compression. A compressed PNG needs the original
  length in `S`. Its first 8 KiB of compressed data must yield the PNG header. Finish a chunked
  transfer before starting another or switching screens. Indexed images use the terminal's colors and follow color changes.
- **Sixel** accepts raster data with repeats, pixel proportions and palette definitions. Transparent
  backgrounds show the terminal underneath. Opaque backgrounds start black. Each image has its
  own palette unless the sender selects shared registers with mode 1070 reset. Programs can
  request up to 256 color registers. The window determines the reported geometry.
- **iTerm2** accepts inline PNG and JPEG files, including multipart transfers. The sender must
  request inline display. Sizes can use cells, pixels or percentages of the terminal. Witty
  preserves the image proportions by default. If an image fills only part of the last cell,
  the cursor still advances past that cell. Witty does not advertise the file download capability.

## Placing and clearing Kitty images

Programs can query supported features, choose image IDs or let Witty assign IDs by image
number. They can reuse a picture, crop it, place it relative to another placement or use
Unicode placeholders. A relative placement can follow up to eight parent links. A placeholder
parent must be visible to position its children. An ordinary placement can sit beyond the
right edge of a narrow window and still have a visible child to its left.

A negative z value puts the image behind text. Below −1,073,741,824 it also goes behind cells
with explicit backgrounds. At zero or higher the image covers text. Equal z values draw in
image ID order. Programs can delete by ID, number, ID range, cursor, cell, row, column, layer
or all visible placements.

An erase clips ordinary images to the cells that remain. Text can be written over a
negative layer. Crops round to source pixels. If cutting holes would leave more than 64
pieces in one placement or exceed the terminal's 16,384 placement limit, Witty removes
that placement. Placeholder images follow their text. A change to how a line wraps can
still affect positions elsewhere on the screen ([#314](https://github.com/ben-page/witty/issues/314)).

Witty can acknowledge a transfer before the window finishes
decoding. A corrupt image can still fail to display after that acknowledgement.

## Playing Kitty animations

A program can add frames to a direct RGB, RGBA or PNG image. It can send a complete
frame, blend a patch into an existing frame or copy a rectangle between frames. It can
also choose a frame, change its display time, pause playback or set a loop count.
Palette-indexed images are static, as in the
[Kitty protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/#indexed-color-data).

Each window plays visible animations independently and shares up to 30 frame updates
per second across them. Fast animations can skip frames. A newly attached window can
start at a different point in the animation. An image can have up to 256 frames, including
the original. Witty keeps up to 256 operations needed to rebuild those frames. Earlier
edits can still use space if another frame depends on them. The image size limits below
include those edits. A frame that needs more than 128 MiB of working space to compose
can be omitted.

## How long images stay visible

Closing a window leaves the terminal running. When you reattach, Witty can display the images
the terminal still holds. A [server upgrade or restart](keep-terminals-running.md) clears
images. Ask the program to redraw them.

Each image can be up to 4,096 pixels wide and high with at most 16 MiB of source data. A
terminal holds up to 32 MiB of source data. At 4,096 sources a new image can evict
the oldest unused image on the same screen. Each window decodes one image at a time and keeps
up to 128 MiB of image textures. If several large pictures fill that budget, some may only
appear after you scroll the others out of view.
