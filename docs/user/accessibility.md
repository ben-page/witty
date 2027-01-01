# Reading terminal output

On Linux, Witty uses AccessKit to expose a terminal through AT-SPI when desktop accessibility
is active. Give the window focus and choose a terminal pane. Your reader can inspect the text
on that pane's screen and the caret when it's visible. Wrapped rows continue the same line,
also when you read by line. Blank rows below the last text are left out.
Other terminals stay out of the terminal text, including previews in Overview.

Scroll up to read history. With [shell integration](shell-integration.md), use **Previous Prompt**
or **Next Prompt** in Edit or the command palette to move between marked prompts. These actions
have no default shortcuts. You can [assign keys](keyboard.md#settings) in Settings.

## Announcements

As output scrolls, your reader gets the new lines, not the whole screen again. When output comes
too fast to follow, it gets the latest screen about twice a second.

On Linux, a reader such as Orca says text that appears at the caret itself. Witty sends polite
announcements of output elsewhere on the screen, and of output after a paste, while you're at
the bottom of the terminal. On other systems it announces all changed output. It skips the
initial screen, unchanged redraws and history you scroll through. During a burst it combines
updates and sends at most 256 characters every half second. An announcement can miss output
that scrolled away or changed again. Use the terminal text to review what remains.

## The Overview and the workspace list

Each row of the [Overview](notifications-and-tray.md#the-overview) has a name that says what it
shows, its status included, such as "build, Needs you, garden". The reader's focus follows the
row you select with the arrow keys. The workspace list names its workspaces and says how many
terminals need you.

## Limits

- The terminal exposes up to 1,024 visible rows and 131,072 cells, keeping the bottom rows
  on larger screens. Concealed characters and text covered by another pane are omitted or
  replaced with blanks. A cell longer than 255 UTF-8 bytes becomes a replacement character.
- The activity panel exposes the controls it renders. It doesn't add a history of commands
  to the terminal text. Its output doesn't take keyboard focus or expose a selection range.
- The font picker exposes the rows it renders, including the keyboard target when you scroll
  away from it. Move through the list with the keyboard to reach more names.
