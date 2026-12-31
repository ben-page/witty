# Links

Witty makes links of the URLs and file paths in terminal output, and of the links programs send (OSC 8, as
`ls --hyperlink=auto`, `rg --hyperlink-format=default` and many other tools write). Ctrl+click opens one.

## Pointing, arming and opening

- **Point at a link** and it gets a quiet underline. Nothing else happens: no pop-up, no pointer change.
- **Hold Ctrl** over a link to arm it. It turns the accent colour, the pointer becomes a hand, and a pill under the link
  says what a click will do, for example "Preview in **Witty** · ~/src/main.rs, line 42" or
  "Open **https://example.org**". The pill always shows the full target, so link text can't hide where it goes.
- **Ctrl+click** an armed link to open it.
- **Right-click a file path** for **Open Preview**, the app or editor that opens it, and **Copy Path**. These rows
  sit above the usual pane menu. The menu opens even while a program reads the mouse.
  Witty refuses to copy a path with hidden characters or line breaks, which could run commands when pasted.

When [Codex](agents.md#codex) handles the mouse, it draws its own file links and receives plain clicks.
For local text files Witty waits until you hold Ctrl to add its underline.

Ctrl+click belongs to Witty only over an armed link. Anywhere else a Ctrl+click goes to the program, as before, when
the program has mouse reporting on (vim, htop, a full-screen agent). Shift+click is unchanged: it selects, even over
a link, and so does Ctrl+Shift+click. Links work in the scrollback too, but not while you drag a selection or while a
program holds a mouse button.

## Preview text

**Ctrl+click** a local text file to read it beside the terminal. Drag the panel’s left edge to resize
it. Click **×** to close it. Opening another text link replaces the preview. **Copy path** copies the
file’s full path.

- Witty displays UTF-8 files such as source code, logs, JSON and configuration files as text.
- Markdown files (`.md`, `.markdown`, `.mdown` and `.mkd`) show formatted headings, nested lists,
  quotes and emphasis. Witty shades inline code and code blocks to match your color scheme.
  Links and images show their labels. Witty fetches nothing and displays HTML as text.
- A link with a line number shows the source at that line, including for Markdown. A preview shows
  at most the first 128 KiB. Choose **Open in** followed by the editor’s name to open the whole file
  with the original line and column when the editor supports them.

To go straight to your editor on Ctrl+click, turn off **Settings → Terminal → Open text file previews**
or set [`open_text_file_previews = false`](settings.md#links) under `[links]`. Hold Ctrl over a path
to see where it will open. If Witty can’t identify a desktop viewer, the tooltip says **Open**.

## Open a local HTML document

Ctrl+click opens the source when text previews are on. Check the full path, then choose
**Open in browser** to launch it immediately. Scripts can run and contact websites. Only open
documents you trust. The agent name and link label tell you nothing about the safety of the code.

The button requires a local, regular UTF-8 `.html` or `.htm` file up to 8 MiB. Witty checks the
whole file even when only the first 128 KiB are visible. Paths through symbolic links, abbreviated
or escaped names, executable files, shebangs and desktop entries are ineligible. The desktop must
identify the file as HTML and use the same app for HTML and HTTPS. If the file or handler changes,
preview the path again. The usual editor action remains separate.

Ask the agent for a complete page starting with `<!doctype html>` and a link to that file,
or a link to its generated viewer. A fragment can depend on missing scripts or styles, and some
desktops classify it as plain text. An error message without a destination gives Witty nothing to open.

## Preview an image

Ctrl+click a local PNG or JPEG to see it beside the terminal. **Fit** keeps the whole image
in view as you resize the pane. Use **−** and **+** to zoom, then scroll to inspect details.
Click the percentage for actual size. **Open externally** sends the file to the desktop viewer
after the usual checks. **Copy path** copies the file’s full path. The **×** closes the pane.
An [image drawn in the terminal](inline-images.md#opening-an-image-at-full-size) opens here with a click.

Witty reads the file again for the pane. The [thumbnail limits](#inspect-local-media) also
apply here. The pane keeps the original proportions and shows the original dimensions, but
scales the preview down when either side exceeds 4,096 pixels or the renderer’s texture limit.
Use the external viewer for full detail in a larger image.

To go straight to the desktop viewer, turn off **Settings → Terminal → Open image file previews**
or set [`open_image_file_previews = false`](settings.md#links) under `[links]`.
The hover card still works.

## Inspect local media

Hold Ctrl over the path to an image, audio file or video. A card shows the path, file type, size and
last modification time. It stays usable while Witty reads the file.

- **Images** show a thumbnail for PNG and JPEG files. Witty also reads image dimensions when it can,
  including from GIF headers.
- **Audio** can show the title, artist, duration, codec, sample rate and bitrate. If the file contains
  PNG or JPEG cover art, the card can show it above the title.
- **Video** shows a play symbol. For MP4 and MOV files, Witty also looks for the resolution, codec
  and duration. Other containers such as MKV and WebM show basic details.

Witty never plays the media. Thumbnails fit within 240 by 180 pixels. Files over 64 MiB and images
over 50 million pixels keep their details without a thumbnail. The same applies when the thumbnail
takes two seconds or more. Damaged headers and unusually large tags can leave some details unavailable.

Release Ctrl and move onto the card to click **Open**. You can also press Tab to focus the button and
Enter or Space to open the file. Escape closes the card, as does moving away from both the link and the
card. Witty checks the file again before opening it. Pointing at a URL never downloads media.

## What opens where

| Link | Ctrl+click opens it in |
|---|---|
| `http://` or `https://` URL | the browser, through the desktop opener (`xdg-open`) |
| text file | the [side preview](#preview-text) or your [configured editor](settings.md#links) |
| PNG or JPEG | the [image preview](#preview-an-image) or the desktop viewer |
| PDF, other image, audio or video file | the desktop's default app for its type |
| folder | the file manager, through the desktop opener |
| any other file (a binary, an archive) | nothing; the pill says Witty opens text, PDFs and media only |
| another scheme (`ssh:`, `mailto:`, ...) | nothing; the pill names the scheme |
| a `file://` URL naming another machine | nothing; the pill names the machine |

A file path is a link only if it names an existing file or folder when you point at it. A FIFO, a socket or a device
is not a link. Witty checks again when you click; a file deleted in between shows a notice instead of opening.

A file on a disk or network mount that takes over a second becomes a link when it answers, if you still point at it.
Meanwhile other files on that mount are not links; everything else is. For a file that was this slow, Witty goes by
its last answer while the file cools down (up to five minutes), and checks again when you click.

Paths may carry a line and column: `src/main.rs:42`, `src/main.rs:42:7`, `src/main.rs(42)` and
`src/main.rs(42,7)` all work, as do `~/…`, `./…`, `../…` and bare names such as `README.md`. Witty reads at most
16 rows or 4 KiB of a line around the pointer, so a plain-text URL or path longer than that is not a link (an OSC 8
link is, however long its text).

When a tool prints `sandbox:/tmp/notes.md`, Witty checks `/tmp/notes.md` on this machine. This also works
when the tool hides the target behind link text. Use lowercase `sandbox:` and an absolute path starting with
one slash. Hosts, relative paths, escapes, query strings and fragments are unsupported. The usual file and
remote session checks apply.

If the opener fails to start, or reports a failure within 10 seconds, a notice says "Couldn't open …" with the reason.

## Which folder a relative path means

A relative path resolves against the folder that was current when its line was printed, not the folder you are in
now. Witty learns that folder at each prompt from [shell integration](shell-integration.md). Without shell
integration, or for lines printed before the first prompt, it uses the terminal's current folder.

## Remote sessions

While a remote program is in front, Witty stops linking file paths and local `file://` URLs throughout the terminal.
Web links still work. Witty recognises `ssh`, `sftp`, `mosh`, `mosh-client`, `et` and commands that enter a container
or another machine, including `docker exec`, `docker run`, `podman exec`, `kubectl exec`, `toolbox enter`,
`distrobox enter`, `incus shell`, `machinectl shell` and `vagrant ssh`. Commands that work on local files, such as
`docker build` and `kubectl apply`, keep their links.

After you disconnect, paths printed during the session stay plain text, including paths in `ssh`'s own messages.
The first local prompt can share a line or arrive with the last remote output, so its paths can stay plain text
too. New local output links again without clearing the screen. If the shell reported a folder on another host
(OSC 7), path links stay off until the shell reports a local folder.

Witty can miss `ssh` running in the background, inside `tmux`, under a script or behind another command in a
pipeline. A command that exits before Witty sees it can also be missed. An upgrade preserves the rows
already displayed, but can miss unread output from a program that exits during the upgrade. Check the
full path shown when you hold Ctrl before opening a file.

## What the desktop opener never gets

The desktop opener (`xdg-open`) may run what it's given, so Witty hands it a file only when the file is plainly a
document:

- the ordinary text action sends a file only when it has no execute bit (user, group or other),
  doesn't start with `#!`, isn't named `….desktop`, has no `[Desktop Entry]` line, and the desktop's default app for its type (`xdg-mime query
  filetype`, then `xdg-mime query default`) is the desktop's default app for plain text, so the desktop would open
  it in the text editor anyway. A Python file whose type opens in an interpreter or an IDE is refused; a TOML or
  JSON file whose type opens in the text editor goes. HTML and desktop types are always refused by this action.
  Only the [browser button](#open-a-local-html-document) can send a local HTML document to the desktop.
- a PDF needs a PDF version header and the desktop type `application/pdf`. Witty refuses files with
  execute permission, a `.desktop` name or a `[Desktop Entry]` line in the first 8 KiB.
- an image, audio or video file goes to it only when the desktop's type for it matches what its bytes are (an
  `image/` type for an image, and so on) and isn't `image/svg+xml`, and it isn't named `….desktop`;
- when `xdg-mime` is missing, fails or takes over 2 seconds, or a type has no default app, nothing goes to the
  desktop opener.

The pill warns you if the desktop refuses a PDF or a text file going straight to the desktop.
You can still preview text in Witty. When the desktop refuses it and no editor is configured,
the preview disables the editor button. For an image, audio or video file
the card disables the button and says "Desktop opening unavailable". Ctrl+click on a refused link does
nothing. Witty checks again on opening, so it can still refuse a file that changed since you pointed
at it or that it could not read then. A notice explains why. An editor still opens scripts and other text files.
Text files on FAT or NTFS mounts have every execute bit set, so they open only through an editor.
Set `[links] editor` (or `$VISUAL`) if your desktop has no text editor Witty knows.

## Programs see Witty

Witty starts each terminal with `TERM_PROGRAM=witty` and `TERM_PROGRAM_VERSION` so tools can recognize it.
[Codex launches](agents.md#viewing-images-in-codex-cli) get a graphics hint for that command and its children.
Witty doesn't set `FORCE_HYPERLINK`: children inherit it, and tools would then write link escapes into pipes and
files.
