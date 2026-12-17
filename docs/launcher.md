# The launcher (Alt+Space)

A search box over everything, like Raycast on the Mac or PowerToys Run:
press **Alt+Space**, type a few letters, press **Enter**. Code in
`src/shell/launcher/` (#507).

## What it finds and does

| Type | Example | Enter | Other actions (Ctrl+K) |
|---|---|---|---|
| Programs (Start menu, desktop, drive C:) | `ffx`, `np`, `paint` | Open | Open file location (Ctrl+Enter), Open as administrator (Ctrl+Shift+Enter, through User Account Control as always), Copy path (Ctrl+Shift+C), Uninstall... (Settings, Apps, with the program looked up) |
| Files and folders in your profile | `packing` | Open | Open file location, Open with... (the programs for its kind), Copy path |
| Settings pages, by their words | `dark`, `wallpaper`, `time zone`, `uninstall`, `bt` | Open the page | |
| Running windows | a window's title | Switch to it | Close the window, Close all of a program, Open file location |
| Commands | `lock`, `log off`, `sleep`, `restart`, `shut down`, `task manager`, `bluetooth`, `airplane mode` | Do it (Sleep, Restart and Shut down ask first) | Bluetooth settings |
| Sums | `12*7+3`, `15% of 240`, `240 + 15%`, `2^10`, `sqrt(2)`, `5!` | Copy the answer | Copy the sum and the answer |
| Units | `5 km in miles`, `72 f to c`, `2 GB in MB`, `3 cups to ml`, `100 km/h in mph`, `5 km` (to its usual counterpart) | Copy the number | |
| Dates and time zones | `days until 24 dec`, `days since 1 jan`, `date in 90 days`, `3 days ago`, `next friday`, `time in Tokyo` | Copy | |
| Clipboard history (when on, docs/clipboard-history.md) | `clip`, `clip address`; three letters or more also show up to three matching items | Paste into the window that had the keyboard | Copy (Ctrl+Enter), Paste as plain text, Pin/Unpin, Delete from clipboard history, Open clipboard history |
| Quicklinks | `gh 494` | Open | Copy link, Remove quicklink |
| Command line | `> ipconfig /all` | Run in the command prompt (it stays open with the output) | Copy the command |
| Anything | | Search the web (last row) | Copy the search's address |

With nothing typed it shows what you used lately and the running windows.

Data sizes are SI (1 GB = 1000 MB); KiB, MiB, GiB and TiB are powers of
1024. There are no currency conversions: they need rates from the network,
and the launcher sends nothing while you type.

## Keys

- **Enter** does the selected result's first action, **Ctrl+Enter** its
  second; **Ctrl+1** to **Ctrl+9** the first action of the nth result.
- **Up**, **Down**, **Page Up**, **Page Down** move through the results.
- **Tab**, **Ctrl+K**, or **Right** at the end of the text open the action
  panel; there **Up**, **Down**, **Enter**, and **Left**, **Tab** or **Esc**
  to close it.
- **Esc** closes the action panel or a question, else the launcher; so does
  the shortcut again, or a click outside.
- **Ctrl+Backspace** deletes a word.
- The bottom line always says what Enter and Ctrl+Enter do for the
  selected result.

## Ranking

Matching is fuzzy: the whole name, its start, the start of a later word,
the initials (`vsc`: Visual Studio Code), anywhere, and the letters in
order (`ffx`: Firefox), best first; shorter names and letters on word
starts score more. Programs come before settings and commands, those
before files.

What you pick is learned: a result picked for the same letters (or letters
that start the same way) moves up, twice is enough to put it first, and
picks fade with a two-week half-life. A file picked before joins the
programs in the Results section.

## The shortcut and Windows' Alt+Space

Windows gives Alt+Space to a window's system menu (Move, Size, Minimize,
Close). The launcher takes Alt+Space by default anyway, as Raycast takes
Option+Space, because it is the shortcut people reach for dozens of times a
day, and the system menu has another way in:

- **Alt+Shift+Space** opens the window menu while the launcher holds
  Alt+Space, in programs and in the shell's own folder window (the menu is
  also on the window's icon at the left of its caption).
- **"Launcher shortcut"** in the launcher moves it to Ctrl+Space,
  Win+Space or Ctrl+Alt+Space, or turns it off (Alt+Space is then the
  window menu's again), for whoever has a program that needs Alt+Space.

When the shortcut takes the keyboard from a program, the program has seen
Alt (or Ctrl) go down and would never see it come up; the desktop sends it
the key coming up, after an unassigned key (0xE8) going down and up, so
that Alt released "alone" does not open the program's menu bar
(`keys_for_program`).

## Where it keeps things

Under the user's `HKEY_CURRENT_USER\Software\OTW\Launcher`:

| Value | What |
|---|---|
| `Hotkey` | `alt` (default), `ctrl`, `win`, `ctrl+alt` or `off` |
| `SearchEngine` | `Google` (default), `DuckDuckGo` or `Bing` ("Launcher search engine" in the launcher) |
| `History` | the learned picks, a line each: count, last use, the letters, the result |
| `Quicklinks` | a line each: name, a tab, a URL, folder or command line; `{query}` stands for what is typed after the name |

"Clear launcher history" forgets the picks. Quicklinks are added from the
launcher itself: `quicklink gh https://github.com/bkielbasa/otw/issues/{query}`,
then Enter.

## The file index

The user's profile (Desktop, Documents, Downloads, Pictures and the rest;
not AppData, hidden folders, caches or `node_modules`), scanned a few
folders per desktop tick in the background, more while the launcher is
open, up to 250,000 names. It is scanned again on an opening two minutes or
more after the last scan; the old index answers until the new one is done.
Each name keeps its lower case and a 64-bit set of its letters and digits,
so a query skips most names with one AND: 100,000 names answer in a few
milliseconds (`files::tests::a_hundred_thousand_names_answer_in_time` keeps
it under 50 ms).
