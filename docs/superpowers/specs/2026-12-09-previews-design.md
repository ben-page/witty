# Media previews (v2): a card for image, audio and video links

**Status:** design, approved by the owner on 2026-12-09 as the second half of the links and previews design. The
links half shipped (landed in f6f8de3d; ADR-0036, `docs/user/links.md`) and was retired from this file (its last
version: `git show 7da71101:docs/superpowers/specs/2026-12-09-links-and-previews-design.md`). **Next:** a previews
plan. **Issue:** #155.

## Intent

The owner uses Witty daily and wants media files named in terminal output to preview: holding Ctrl over a
screenshot's path shows a card with its thumbnail, without leaving the terminal. Links already arm with Ctrl and show
a pill saying what Ctrl+click opens; for an image, audio or video file the pill grows into a card.

## What the links work already built

Previews build on these; read ADR-0036 and `docs/user/links.md` first.

- The window asks the server for the link under the pointer (`LinkAt` / `Link`); a file target is checked on the
  window's link worker (`crates/witty-ui/src/app/link_worker.rs`) before it shows, and the worker names the
  desktop's app for its type.
- `crates/witty-preview`: the `FileReader` trait, `LocalFiles`, `FileFacts { kind, mime }` and `FileKind`
  (folder, text, image, audio, video, other). It stats a file and sniffs its first bytes (`infer`); a FIFO or device
  is never read. Previews add metadata and thumbnails here, so decoders stay out of `witty-ui`, and the reader stays
  swappable for a remote client (#137).
- The armed pill (`crates/witty-ui/src/app/links.rs`), its escaping of control and bidi characters, the hover's
  drop rules (a redrawn row, a scroll), and Ctrl+click opening media through the guarded desktop opener.

## Goals

1. **A media preview card** for image, audio and video files, as the owner picked in the mockups.

## Non-goals

- Playing audio or video, or decoding video frames (MPL-2.0 decoders or GStreamer would be needed).
- Details for MKV and WebM (any-file row only until a container parser is added; #155).
- Fetching remote `http(s)://` media on hover (it would tell a server when you looked).

## Anti-goals

- **Nothing from output is ever executed**, and a file that crashes a decoder may take down one window, never the
  server (ADR-0014): the server never reads or decodes files for previews.
- **No cost when nobody points at text.** Nothing is decoded until a media link is armed.
- **Nothing blocks** the render loop: reading and decoding run off it.
- **No pop-ups on plain hover.** The card appears only with Ctrl held, as the pill does.

## Constraints

- `docs/engineering/standards.md` and the ADRs bind. Libraries use `thiserror`. The vocabulary is ADR-0006's.
- One client process per window (ADR-0014).
- Linux first.

## Decided by the owner

- **Media card:** for an image, audio or video file, the armed pill grows into a card (trigger "A"). The card stays up
  while the pointer is on the link or the card, even after Ctrl is released, so its button can be clicked. Layout:
  **large** (thumbnail on top, then name and details, then an "Open in <App>" button; mockup layout "2").
- **Ordering:** links first (shipped), then previews; both before the rest of the v2 list.

The mockups are in `.superpowers/brainstorm/549095-1796851380/content/` (`media-preview.html`; gitignored, local to
the owner's machine).

## Design

- Shown in place of the pill when the armed link is a regular file sniffed as image, audio or video. Large layout:
  thumbnail on top (*my call:* at most 240 px wide and 180 px tall, aspect kept), name, details, then an
  "Open in <App>" button. The card is interactive and stays while the pointer is on the link or the card; Esc or
  leaving both closes it.
- Details:
  - any file: name, size, modified time, sniffed type;
  - image: format and pixel size from the header, downscaled thumbnail;
  - audio: duration, codec, sample rate, bitrate, title and artist; embedded cover art as the thumbnail;
  - video: duration, resolution, codec (MP4/MOV), on a plain tile with ▶ (no frame).
- **Reading and decoding live in `witty-preview`** (*my call, for the owner's approval*; the links plan created the
  crate for stat and sniff: it keeps the decoder dependencies out of `witty-ui`'s compile and the reader swappable
  behind a trait for a remote client, #137; `witty-platform` is OS integration and should not carry image and audio
  decoders). The
  previews plan adds metadata and thumbnails to its trait and to `LocalFiles`. Candidate crates from #155, all
  permissive: `image`, `lofty`, `mp4`; `infer` is already in.
- Guards: regular files only (a FIFO or `/dev` path never blocks a read); header-only reads for metadata; *my call:*
  no thumbnail for files over 64 MiB or images over 50 megapixels (the card shows details only); a cache keyed by
  path, modified time and size, bounded in entries and bytes; one decode at a time per window; a decode slower than
  2 s shows the card without a thumbnail.
- *My call:* the "Open in <App>" button opens the file as Ctrl+click does: through the desktop opener, behind the
  same guards (`xdg-mime`'s type must match the sniffed kind).

## Task 0 (facts to check before building)

1. Check the candidate crates' current versions, licences and APIs, and that `cargo deny` passes.
2. Check how a decode on the link worker would queue behind file checks and opens (#257), and whether decoding needs
   its own thread.

## Left to the builder

- Thumbnail scaling filter, cache sizes, worker structure.
- A new ADR at landing if the reading crate's growth or the card's interaction warrants one (numbered at merge time).
