# Clipboard history (Win+V)

Copy several things, paste any of them later. Press **Win+V**: the last
things you copied, newest first, with what each one is, where it came from
and when; **Enter** pastes the selected one into the window you were
typing in. Code in `src/shell/clip_history/` (#503); the launcher's part
in `src/shell/launcher/` (#585).

It takes the best of two designs:

| | Windows 11 (Win+V) | Raycast (Clipboard History) | OTW |
|---|---|---|---|
| Opens | Win+V, by the text caret | a hotkey, a centred window | Win+V, by the caret when the program shows one (CreateCaret/SetCaretPos), else centred |
| List | cards, newest first, pinned ones in place | list with a search box, pinned on top | search box, filters, **Pinned** then **Recent**, newest first |
| Preview | the card itself (a few lines, a thumbnail) | a side pane: the whole item, its app, type, size, times copied | a side pane: the whole text (wrapped), the picture, the file list; from, when, how often, characters/words/lines or size |
| Paste | click or Enter | Enter pastes into the front app, Cmd+Enter copies | Enter pastes into the window that had the keyboard, Ctrl+Enter copies only |
| Plain text | "Paste as text" in the ... menu | an action | Shift+Enter, or the actions menu |
| Pin / delete | ... menu, or the card's buttons | shortcuts | Ctrl+P, Delete, the row's pin and X buttons, the actions menu |
| Filters | none | All / Text / Images / Files / Links / Colours | All / Text / Links / Images / Files (Tab); colours get a swatch |
| Clear | "Clear all" (pinned stay) | "Delete all" (asks) | "Clear all" and Ctrl+Shift+Delete, asked first (pinned stay) |
| Turned off | Win+V explains and offers "Turn on" | — | the same: the panel says what it keeps and what never, Enter turns it on |
| Kept | 25 items, 4 MB each, pinned across restarts | days to months, everything | 25 unpinned, 4 MB each as kept (compressed), 48 MB in all; 25 pinned, kept across restarts |

## Keys

- Typing searches (every word must be in the text, the program's name or
  the kind: `image`, `link`); **Ctrl+Backspace** deletes a word.
- **Up**, **Down**, **Page Up**, **Page Down** move; **Home** and **End**
  too while nothing is typed.
- **Enter** pastes; **Shift+Enter** pastes as plain text; **Ctrl+Enter**
  copies without pasting; **Ctrl+1** to **Ctrl+9** paste the nth item.
- **Ctrl+P** pins or unpins; **Delete** removes the selected item (when the
  caret is at the end of what is typed; inside it, it edits);
  **Ctrl+Shift+Delete** clears every unpinned item (asked first).
- **Tab** / **Shift+Tab** go through the filters.
- **Ctrl+K**, the menu key or **Shift+F10** open the item's actions (as the
  launcher's action panel): Paste, Paste as plain text, Copy, Pin, Delete,
  Clear all unpinned, Clipboard settings.
- **Esc** closes the actions or the question, then empties the search, then
  closes the panel; **Win+V** again closes it, so does a click outside.

The mouse: a click on an item pastes it; the pin and X on the selected or
hovered row pin and delete; the right button opens the actions; the
filters and "Clear all" are clickable; the wheel scrolls.

The bottom line always says what Enter, Shift+Enter, Ctrl+P and Delete do
for the selected item.

## Pasting into the window that had the keyboard

The panel never takes the foreground from the program: like the launcher
and the notification area's panels, it takes the keyboard while it is
open and gives it back when it closes. Pasting puts the item on the
clipboard (every format the program gave, as given: Rich Text, HTML,
a DIB, CF_HDROP...) and then the desktop types **Ctrl+V** into the program
that has the keyboard, which is what Windows' clipboard history does with
SendInput. So any program pastes it its own way: Notepad as text, WordPad
with its formatting, Paint as a picture.

"Paste as plain text" puts only CF_UNICODETEXT and CF_TEXT there.

When the shell's own window had the keyboard: Settings gets Ctrl+V (its
fields paste the text's first line); the desktop and the folder window,
whose Ctrl+V pastes files of their own, only get the item on the
clipboard.

The paste is the shell's own change of the clipboard: it is not kept as a
new item, the item pasted moves to the top (it is what the clipboard holds
now).

## What is kept, and what never is

- A change is looked at only once it is whole: when the clipboard's
  listeners hear of it (`CloseClipboard` after `SetClipboardData`s, an
  EDIT control's copy, `OleSetClipboard`), recorded in
  `clipboard::System::notified`. A password manager copies the password
  and then its "keep this private" format; looking half-way through would
  have kept the password.
- **Never kept**: a copy with `ExcludeClipboardContentFromMonitorProcessing`
  (present at all), with `CanIncludeInClipboardHistory` other than a DWORD
  1, or with the older `Clipboard Viewer Ignore` (KeePass). Windows' rules.
- Formats that point at a live object in the program that copied (OLE's
  `Ole Private Data`, `DataObject`, `Object Descriptor`, `Embed Source`,
  `Link Source`, ...) are left out of what is kept; the DIBV5 beside a DIB
  too (it is made again from the DIB on demand).
- Formats of 64 KB and more are kept compressed (deflate), and the 4 MB
  limit is on what is kept. Paint's Select All + Copy on a 1920 x 1080
  screen is a 6 MB DIB: over 4 MB as it is (the first VM run skipped it as
  too large), a few kilobytes compressed. A copy over 64 MB as it is is not
  looked at.
- An item over 4 MB as kept: its other formats go first; if the text,
  picture or files alone are still over 4 MB, it is not kept (it pastes as
  usual).
- Kept: text (Unicode, else ANSI), pictures (DIB, DIBV5), files (CF_HDROP).
  A copy of none of these (only private formats of a program) is not kept.
- The same copy again moves the item up ("copied 3 times") instead of
  doubling it; a pinned one stays pinned.
- The oldest unpinned items go past 25, or past 48 MB in all; never a
  pinned one, never the newest.

## Where it came from

Each item says which program copied it (the clipboard's `changed_by`, the
process that closed the clipboard): the program's part of its main
window's title, Windows' "Document - Program" ("untitled - Paint"), else
its file description when that is a name ("Mozilla Firefox"), else its
file name ("Notepad"). The Win95 programs' descriptions are sentences
("Windows Notepad application file", "Microsoft® Paint"), which is why
the title comes first.

## Where it is kept

- The switch: `HKCU\Software\Microsoft\Clipboard\EnableClipboardHistory`,
  Windows' own value. **Off** until the user turns it on (in the Win+V
  panel, or Settings → Clipboard), as on Windows.
- Unpinned items only in memory: gone at a restart, a log off, or when the
  history is turned off.
- Pinned items in the user's local application data,
  `Microsoft\Windows\Clipboard\Pinned.otw` (`C:\Users\NAME\AppData\Local\...`;
  the legacy user's `C:\WINDOWS\Local Settings\Application Data\...`): each
  item's formats as given, where from, when, how often. The file goes when
  nothing is pinned. A damaged file gives back what could be read.
- Another user logging on gets their own history (their pinned items,
  nothing else).
- Nothing leaves the computer: there is no sync.

## Settings → Clipboard

The switch ("Clipboard history"), **Clear clipboard data** (the clipboard
and every unpinned item; pinned stay), how many items are kept and the
rules above in a few lines. `ms-settings:clipboard` opens it.

## In the launcher (#585)

- `clip` and words: the items that match, pinned first, then a row to open
  the Win+V panel. With the history off: one row saying so, Enter opens
  the panel, which offers to turn it on.
- Any search of three letters or more also shows up to three matching
  items in a **Clipboard** section, after the results and before the
  files (none while the history is off).
- An item's actions: **Paste** (Enter, into the program that had the
  keyboard), **Copy** (Ctrl+Enter), Paste as plain text, Pin/Unpin (the
  launcher stays open), Delete from clipboard history, Open clipboard
  history. Its picture is the copied picture's thumbnail.
- The command "Clipboard history" (also found by `paste`, `win+v`) opens
  the panel; Ctrl+Enter opens Settings → Clipboard. Clipboard items are not
  learned by the launcher's ranking.

## Screen readers and scale

- What is said (`Shell::spoken`): "Text, pinned, meeting notes, from
  Notepad, 2 minutes ago, 1 of 7"; a picture "Image, 640 x 480, ...";
  the filter when one is chosen ("Images only, ..."); an action with its
  keys ("Paste as plain text, Shift+Enter, action 2 of 7"); the question
  ("Clear all 5 unpinned items? Pinned items stay. Enter to clear, Escape
  to cancel."); with the history off, what it does and that Enter turns it
  on.
- Every size follows the user's scale (`LogPixels`, `panel::Scale`); on a
  screen too narrow for the preview pane (under 520 px at 100 %) the list
  takes the width.

## Not done (yet)

- Programs listening for clipboard changes (`AddClipboardFormatListener`)
  are not told of the shell's own changes (a paste from the history, the
  launcher's Copy): they see the new contents when they next look.
- The folder window's Copy of files keeps the files for its own Paste and
  does not put CF_HDROP on the clipboard, so copied files show in the
  history only when a program copies them.
