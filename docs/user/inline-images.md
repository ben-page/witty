# Images in terminal output

A program can draw a screenshot, diagram or plot directly in a terminal. Witty displays static
images sent by the program in the pane, the scratch terminal and the Overview preview. A program
running over SSH can send image bytes too. It cannot use an image command to read a file on your
computer, fetch a URL, use shared memory or save a download.

If you see a path to a local screenshot, [hold Ctrl over the path](links.md#inspect-local-media)
to preview the file. Sending a screenshot to an agent depends on the agent's own input controls.

## Choosing an output format

If a tool offers a choice, use direct output or a stream of image data. Some tools default to
asking the terminal to open a temporary file. Witty refuses that request.

- **Kitty graphics** accepts direct RGB and RGBA pixels, including zlib compression, and PNG
  data. A program can send chunks, reuse an image, crop it and use Unicode placeholders.
  Finish one transfer before starting another. Witty supports deletion by image ID or all visible
  placements (`i`, `I`, `a`, `A`). Relative placements and the image-number selector are unsupported.
- **Sixel** accepts raster data with repeats and palette definitions. Transparent backgrounds
  show the terminal underneath. Opaque backgrounds start black. Each image has its own
  palette unless the sender selects shared registers with mode 1070 reset.
- **iTerm2** accepts inline PNG and JPEG files, including multipart transfers. The sender must
  request inline display. Witty does not advertise the file download capability.

Images share a layer above the text grid. Within the layer, lower z values draw first. Writing over
or erasing part of an ordinary placement removes the whole placement. Kitty placeholders move and disappear
with their text cells. Rewrapping a long line can shift an ordinary placement
([#314](https://github.com/ben-page/witty/issues/314)). Follow
[#56](https://github.com/ben-page/witty/issues/56) for finer placement controls. Animation
is unsupported. A program that uses other protocol features may leave a blank area. Witty can
acknowledge a transfer before the window finishes decoding. A corrupt image can still fail to
display after that acknowledgement.

## How long images stay visible

Closing a window leaves the terminal running. When you reattach, Witty can display the images
the terminal still holds. A [server upgrade or restart](keep-terminals-running.md) clears
images. Ask the program to redraw them.

Each image can be up to 4,096 pixels wide and high with at most 16 MiB of source data. A
terminal holds up to 32 MiB of source data. Each window decodes one image at a time and keeps
up to 128 MiB of image textures. If several large pictures fill that budget, some may only
appear after you scroll the others out of view.
