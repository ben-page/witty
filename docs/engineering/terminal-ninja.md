# Terminal Ninja results for Witty on Linux

As of 2026-12-22, Witty passes **33 of 37** [Linux matrix](https://terminal.ninja/tools/linux-terminal-feature-support/)
rows with default settings. That includes 20 of 23 visual rows, both interactions and 11 of 12 protocol
queries. Three rows reflect deliberate opt-ins for ligatures and emoji width. The remaining gap is
in-band resize. The counts follow
[Terminal Ninja’s data](https://terminal.ninja/data/linux-terminal-features.json)
([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)). The measurements below are Witty’s.

## Setup

The baseline at `48c9aca59` passed 31 rows. A repeat of the visual script for
[#782](https://github.com/ben-page/witty/issues/782) confirmed the overline and [flag](#flag-recheck) fixes.
The interaction and protocol results are from the baseline.

Each run used a fresh [private Xvfb session](../rules/process/gui-checks.md) on Linux with its own home,
settings, runtime directory, state and D-Bus session. The debug client used software rendering (llvmpipe)
and a 100 × 41 grid of 9 × 19 pixel cells. The only profile entry launched the test directly in the PTY.
The baseline used no multiplexer or user settings. Witty supplied Monaspace Neon NF. The system had
Noto Color Emoji and CJK fonts installed. Emoji and CJK coverage can vary with system fonts.

## Visual script

After reviewing [the script](https://terminal.ninja/terminal-test.sh), run `sh terminal-test.sh` in the
test terminal and compare the screenshot with [the guide](https://terminal.ninja/tools/terminal-test/).
The tested file’s SHA-256 was `926d749c2914f5f92c383df45eb29d6181e5e1522471583c71968522563233f6`.

The header reported `Witty(0.1.0)`, `TERM=xterm-256color` and `COLORTERM=truecolor`. The link row
displayed “the feature matrix”. Its interaction check and the independent identity query appear below.
Each linked row counts once, including the three ramps that together test truecolor.

| Script sample | Default | Observation |
|---|---|---|
| [Truecolor](https://terminal.ninja/tools/linux-terminal-feature-support/#truecolor) | Pass | Sampling each cell centre gave 32 distinct reds, six bands in the indexed comparison and 32 distinct rainbow colours. |
| [Named colours](https://terminal.ninja/tools/linux-terminal-feature-support/#named-colours) | Pass | The red and blue bars matched the indexed pair pixel for pixel. |
| [Italic](https://terminal.ninja/tools/linux-terminal-feature-support/#italic) | Pass | The letters slanted. |
| [Bold italic](https://terminal.ninja/tools/linux-terminal-feature-support/#bold-italic) | Pass | The slant remained and the strokes thickened. |
| [Dim](https://terminal.ninja/tools/linux-terminal-feature-support/#dim) | Pass | The sample and hints were visibly fainter than the labels. |
| [Strike](https://terminal.ninja/tools/linux-terminal-feature-support/#strikethrough) | Pass | A horizontal line crossed the word. |
| [Overline](https://terminal.ninja/tools/linux-terminal-feature-support/#overline) | Pass | A continuous 72-pixel line spanned all eight letters in both the default font and JetBrains Mono. |
| [Single underline](https://terminal.ninja/tools/linux-terminal-feature-support/#underline-single) | Pass | One continuous rule. |
| [Double underline](https://terminal.ninja/tools/linux-terminal-feature-support/#underline-double) | Pass | Two distinct parallel rules. |
| [Undercurl](https://terminal.ninja/tools/linux-terminal-feature-support/#undercurl) | Pass | A wave ran under the word. |
| [Dotted underline](https://terminal.ninja/tools/linux-terminal-feature-support/#underline-dotted) | Pass | Separate dots. |
| [Dashed underline](https://terminal.ninja/tools/linux-terminal-feature-support/#underline-dashed) | Pass | Longer strokes with gaps. |
| [Underline colour](https://terminal.ninja/tools/linux-terminal-feature-support/#underline-colour) | Pass | All five patterns turned red while the letters kept their foreground colour. |
| [Ligatures](https://terminal.ninja/tools/linux-terminal-feature-support/#ligatures) | Opt-in | All seven operators showed separate characters. Enabling ligatures joined all seven in the same font. |
| [Nerd Font](https://terminal.ninja/tools/linux-terminal-feature-support/#nerd-font) | Pass | All six icons were recognisable with the bundled font. |
| [Simple emoji](https://terminal.ninja/tools/linux-terminal-feature-support/#emoji) | Pass | One colour thumb aligned with the ruler. |
| [Skin tone](https://terminal.ninja/tools/linux-terminal-feature-support/#emoji-skin-tone) | Opt-in | A separate swatch followed the thumb. The next bar was two cells late. |
| [Flag](https://terminal.ninja/tools/linux-terminal-feature-support/#emoji-flag) | Pass | The UK flag filled two cells. See the [recheck](#flag-recheck). |
| [Family](https://terminal.ninja/tools/linux-terminal-feature-support/#emoji-zwj) | Opt-in | Three people appeared separately, adding four more cells of drift. |
| [CJK](https://terminal.ninja/tools/linux-terminal-feature-support/#cjk-width) | Pass | All bars aligned with the ruler. Each character occupied two cells. |
| [Box and blocks](https://terminal.ninja/tools/linux-terminal-feature-support/#box-drawing) | Pass | The outline joined at all corners. The steps rose evenly and the three shades were distinct. |
| [Sixel](https://terminal.ninja/tools/linux-terminal-feature-support/#sixel) | Pass | The red rectangle measured 60 × 18 pixels. |
| [Kitty graphics](https://terminal.ninja/tools/linux-terminal-feature-support/#kitty-graphics) | Pass | The green square measured 19 × 19 pixels, centred in its 54 × 19 pixel slot. |

A separate sample combined SGR 53 with strike and a red underline across a space and a wide character.
SGR 55 removed only the overline. After enabling it again, SGR 0 cleared all three lines.

The Kitty input is square (8 × 8 pixels) and asks for six columns and one row. The
[Kitty placement rule](https://sw.kovidgoyal.net/kitty/graphics-protocol/#controlling-displayed-image-layout)
preserves aspect ratio when both dimensions are set. The side margins measured 17 and 18 pixels.

### Why the defaults differ

[ADR-0023](../adr/0023-scrollback-search-ui-select-mode-and-ligatures.md) makes joining punctuation a
user preference. With `ligatures = true` under `[font]`, the samples `->`, `=>`, `!=`, `===`, `<=`, `>=`
and `::` all changed shape. The same bundled font supports both presentations.

To start new terminals with clustering on, enable **Settings → Terminal → Grapheme clustering**
([settings guide](../user/settings.md#top-level)). For a temporary check, use the sequence below.

With [mode 2027](witty-vt/operations.md#grapheme-clusters-and-margins) enabled before running the script
(`printf '\033[?2027h'`), all four emoji appeared as single glyphs and every bar aligned. Reset with
`printf '\033[?2027l'`. To separate cell width from drawing, the PTY probe printed each sample from
column one, sent `CSI 6 n` and subtracted one from the reported column.

| Cells advanced | Thumb | With skin tone | UK flag | Family | 日本語 |
|---|---:|---:|---:|---:|---:|
| Sum of glibc 2.44 `wcwidth` per code point in `C.UTF-8` | 2 | 4 | 2 | 6 | 6 |
| Witty default | 2 | 4 | 2 | 6 | 6 |
| Witty with 2027 set | 2 | 2 | 2 | 2 | 6 |

With clustering on, a program summing `wcwidth` would predict a cursor position two columns too far
right after the modified thumb and four after the family. Keeping clustering opt-in avoids that mismatch.
The flag was a separate gap because the pair advances two cells either way.

### Flag recheck

[#791](https://github.com/ben-page/witty/issues/791) joins the pair [when drawing](witty-vt/operations.md#flags-in-legacy-widths)
and leaves the cells alone. On 2026-12-22 a branch build with that change ran on a private headless mutter
display through Xwayland, with the bundled font and Noto Color Emoji. A probe printed the UK flag and a bar
from column one. The later visual script run also showed the flag in place of the two letters.

With 2027 reset and with it set, one flag filled two cells, the bar followed in the third and `CSI 6 n`
reported column 3. Three flags in a row reported column 7 in both modes. By default a lone indicator, and
a pair the font lacks, showed as letters.

## Additional Linux matrix checks

### Interactions

| Feature | Default | Observation |
|---|---|---|
| [OSC 8](https://terminal.ninja/tools/linux-terminal-feature-support/#hyperlinks) | Pass | Hover underlined the link. Ctrl added a target preview. Identical plain text stayed unchanged in both cases. Ctrl-click sent the exact Linux matrix URL to a test opener. |
| [OSC 52 copy](https://terminal.ninja/tools/linux-terminal-feature-support/#clipboard-write) | Pass | The focused program sent `OSC 52;c;d2l0dHktbmluamEtNzgz BEL`. A separate X11 client read `witty-ninja-783` from the private clipboard. |

The script prints the link and leaves the clipboard alone. The separate copy test started with an unowned
X11 clipboard. With [`program_writes`](../user/settings.md#clipboard) set to `"ask"` in a fresh run,
Witty prompted for 15 bytes and **Deny** left the clipboard unowned. In the default run, after verifying
the write, `OSC 52;c;? BEL` returned no data to the PTY before the status reply or in the following
500 ms. A clipboard write never grants the program permission to read clipboard contents.

### Protocol replies

These 12 rows measure what the terminal reports. They do not exercise delivery of events or key presses.
In a raw PTY, each query was followed by `CSI 5 n`. Read through the `CSI 0 n` reply to delimit the answer.
For mode queries, `2` means recognised and currently reset, while `0` means unrecognised.
Spaces between control names and parameters are for readability.

| Feature and query | Default | Reply |
|---|---|---|
| [Kitty keyboard](https://terminal.ninja/tools/linux-terminal-feature-support/#kitty-keyboard) `CSI ?u` | Pass | `CSI ?0u` (no flags set) |
| [Synchronised output](https://terminal.ninja/tools/linux-terminal-feature-support/#synchronized-output) `CSI ?2026$p` | Pass | `CSI ?2026;2$y` |
| [Bracketed paste](https://terminal.ninja/tools/linux-terminal-feature-support/#bracketed-paste) `CSI ?2004$p` | Pass | `CSI ?2004;2$y` |
| [Focus events](https://terminal.ninja/tools/linux-terminal-feature-support/#focus-events) `CSI ?1004$p` | Pass | `CSI ?1004;2$y` |
| [SGR mouse](https://terminal.ninja/tools/linux-terminal-feature-support/#sgr-mouse) `CSI ?1006$p` | Pass | `CSI ?1006;2$y` |
| [Grapheme clustering](https://terminal.ninja/tools/linux-terminal-feature-support/#grapheme-clusters) `CSI ?2027$p` | Pass | `CSI ?2027;2$y` |
| [Theme](https://terminal.ninja/tools/linux-terminal-feature-support/#colour-scheme-query) `CSI ?996n` | Pass | `CSI ?997;1n` (dark) |
| [Theme notices](https://terminal.ninja/tools/linux-terminal-feature-support/#colour-scheme-updates) `CSI ?2031$p` | Pass | `CSI ?2031;2$y` |
| [In-band resize](https://terminal.ninja/tools/linux-terminal-feature-support/#in-band-resize) `CSI ?2048$p` | Gap | `CSI ?2048;0$y` (added after this run, [#785](https://github.com/ben-page/witty/issues/785)) |
| [Foreground and background](https://terminal.ninja/tools/linux-terminal-feature-support/#colour-queries) `OSC 10;? ST` and `OSC 11;? ST` | Pass | `OSC 10;rgb:dada/dada/dada ST` and `OSC 11;rgb:1b1b/1c1c/1f1f ST` |
| [XTVERSION](https://terminal.ninja/tools/linux-terminal-feature-support/#xtversion) `CSI >q` | Pass | `DCS >\|Witty(0.1.0) ST` |
| [XTGETTCAP](https://terminal.ninja/tools/linux-terminal-feature-support/#xtgettcap) `DCS +q544E ST` | Pass | `DCS 1+r544E=787465726D2D323536636F6C6F72 ST` (`TN` = `xterm-256color`) |
