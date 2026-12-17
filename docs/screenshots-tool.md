# Screenshots

OTW takes screenshots of a region, a window or the whole screen (#504).
The overlay and its rules are `src/shell/capture.rs` (pure, unit-tested);
the keys, the files, the clipboard and the notice are
`src/shell/screenshots.rs`; the desktop hands the shell the screen
(`baremetal/src/desktop.rs`, `take_screen`).

## Keys

| Keys | What happens |
| --- | --- |
| Print Screen | The overlay, in the mode used last |
| Win+Shift+S | The overlay (as on Windows) |
| Alt+Print Screen | The window in use, at once |
| Win+Print Screen | Every screen, at once |
| The launcher: "Take a screenshot" | Region, window, full screen, or a delay (#586) |
| Quick settings: the Screenshot tile | The overlay; the panel closes first, so it is not in the picture |

Print Screen is the shell's whoever has the keyboard, as Windows 11 does
by default since 2023 ("Use the Print screen key to open screen
capture"). Programs no longer see it as a key; every capture puts the
picture on the clipboard anyway, so a program that waited for the old
Print Screen behaviour still finds the screen there. A PS/2 keyboard
sends Alt+Print Screen as SysRq (scan code 54): it is taken as Print
Screen with Alt.

## The overlay

The screen freezes, dimmed, with a toolbar at the top of the screen the
pointer is on: Region, Window, Full screen, the delay, the pointer, and
Cancel. Below it, a line says what to do.

- **Frozen, not live.** Snipping Tool freezes; macOS's Cmd+Shift+5 does
  not. A frozen screen catches a tooltip or an animation as it was when
  the key went down, and the picture is exactly what the user saw while
  choosing.
- **Region.** A drag draws one; letting go captures it at once
  (Snipping Tool, Cmd+Shift+4). A click without a drag takes the window
  under the pointer (ShareX does this), so one mode covers both quick
  cases. The last region is offered again (Cmd+Shift+5): dragging its
  inside moves it, its handles size it, and Enter takes it; it is not
  captured on letting go, so it can be adjusted. Its size shows by it, in
  pixels.
- **Window.** The window under the pointer lights up with its title;
  a click takes it. With the keyboard, the arrows go through the windows
  front to back and Enter takes one. Space switches between region and
  window, as in Cmd+Shift+4.
- **Full screen.** The screen under the pointer. With one screen the
  toolbar's button captures at once (Snipping Tool); with several, a click
  or Enter picks one.
- **The keyboard alone does everything.** Esc cancels from anywhere, so
  does the right button. In region mode the first arrow (or Enter) makes
  a region of the middle half of the screen; the arrows move it a pixel,
  Ctrl+arrows ten (at the user's scale), Shift+arrows size it from its
  bottom-right corner, Ctrl+A selects the whole screen. R, W and F pick
  the mode, D the delay, P the pointer. Tab goes into the toolbar and,
  from its last button, back to the screen.
- **A screen reader** hears the toolbar's buttons as panels' items are
  heard ("Include pointer, toggle button, On") and, on the screen, what is
  picked and the keys that work ("Screen capture, region. Selected 640 by
  480 pixels at 100, 120. Enter captures it, ...").
- **The user's scale** (LogPixels) sizes the toolbar, the handles, the
  border and the text. The picture is never scaled: it is the screen's
  own pixels.
- **Several screens** (#23): the desktop passes the monitors' rectangles;
  the toolbar goes on the one the pointer is on, full-screen mode picks
  one, and Win+Print Screen takes all of them. Today there is one.

## The delay and the pointer

The delay (none, 3, 5 or 10 seconds) and "Pointer: on/off" are on the
toolbar and kept for next time (`HKCU\Software\OTW\Screenshots`,
`Options`), with the mode.

With a delay, the part is picked first, then the overlay goes and a
countdown shows at the top of the screen; the keyboard goes back to the
programs, so a menu can be opened. When the time is up the screen is
taken again and the part picked is cut from it (as Cmd+Shift+5's timer
does, rather than Snipping Tool's, which delays the overlay: picking
first means the menu is not closed by the click that picks). The
countdown is never in the picture: the screen is composed without it.
Print Screen again, or a click on the countdown, calls it off.

The pointer is drawn into the picture where it was, with the shape it
had, when the screen was taken. It is off by default, as on Windows.

## Afterwards

Every capture ends the same way:

- **The clipboard:** CF_DIB (programs get CF_BITMAP and CF_DIBV5 made
  from it, as Windows makes them) and the registered "PNG" format that
  Office, browsers and chat programs paste.
- **A file:** Pictures\Screenshots\Screenshot YYYY-MM-DD HHMMSS.png,
  Snipping Tool's name; a second one in the same second gets " (2)".
  The legacy user's Pictures is My Documents.
- **A notice** (#499) from "Screenshots", with the picture small under
  its text: a click opens the file (with the program for .png files;
  with none, its folder with it chosen), **Copy** puts it on the
  clipboard again, **Copy path** puts its path there as text (for a bug
  report or a chat), **Save as...** asks for a path: a name ending in
  .bmp saves a bitmap (what Windows 95's Paint opens), anything else a
  PNG. Where the user may not write, the dialog says so and stays, the
  name kept. The notice is silent and follows do not disturb like any
  other.

The overlay takes the keyboard but leaves the program in use as it was:
it is active again, with the keyboard, the moment the capture ends.
The program saw the modifiers of the shortcut go down: it gets an
unassigned key (0xE8) between, so Alt+Print Screen does not open its menu
bar, and, when the overlay keeps the keyboard (Win+Shift+S), the
modifiers come up for it at once; otherwise Shift would stay down for it
and its next Ctrl+V would be Ctrl+Shift+V. QEMU's PS/2 keyboard sends
Alt+Print Screen as Alt up, Alt down, SysRq, so there a program sees Alt
alone before SysRq and its menu bar opens anyway. A USB keyboard sends
no such thing (checked in a VM); a real PS/2 keyboard is not checked yet.

## Not yet

- Drawing on the picture (crop, pen, highlighter, arrow, blur): a
  follow-up issue.
- Programs listening to the clipboard (WM_CLIPBOARDUPDATE) are not told
  when the shell puts a picture there: they see it when they next look.
