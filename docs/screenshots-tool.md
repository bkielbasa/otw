# Screenshots

OTW takes screenshots of a region, a window or the whole screen (#504).
The overlay and its rules are `src/shell/capture.rs` (pure, unit-tested);
the markup window is `src/shell/markup.rs` (pure, unit-tested, #615);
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

A program's low-level keyboard hook (WH_KEYBOARD_LL) is asked about
Print Screen before the shell, as about every key (#814): one that
refuses it keeps it, and no screenshot is taken. RegisterHotKey is not
implemented for any key yet, so a program's Print Screen hot key does not
fire.

Settings, Clipboard has two switches for screenshots (#2442,
`src/shell/screenshots/prefs.rs`), both on at first:

| Switch | On | Off |
| --- | --- | --- |
| Save screenshots | Copied, and a PNG in Pictures\Screenshots | Copied only; the notice says so and has no file to open |
| Print Screen opens the capture bar | The overlay | The whole screen at once, as before Windows 11 |

The overlay's "Then edit" saves the picture whatever the first switch
says: the markup window edits a file. A file is named by the second it
was taken in, "Screenshot 2026-12-28 090503.png"; another in the same
second is "... 090503 (2).png", none is written over.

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
  the mode, D the delay, P the pointer, E "then edit" (#615). Tab goes into the toolbar and,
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

The delay (none, 3, 5 or 10 seconds), "Pointer: on/off" and "Then edit:
on/off" (open the picture in the markup window once it is taken) are on
the toolbar and kept for next time (`HKCU\Software\OTW\Screenshots`,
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
  with none, the shell's picture viewer, below), **Edit** opens it in the markup
  window (below), **Copy** puts it on the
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

After a restart (or a log off and on) the notice is still in the
notification centre with its buttons (#617): `Notifications.txt` keeps
each button's label and action (a program's buttons are dropped, the
program being gone). Its thumbnail is not kept there: it is made again
from the file, one notice a tick, newest first, so a long list does not
hold up the log on; a file that is gone is tried once and the notice
stays without a picture.

## Markup (#615)

A small window of the shell (`src/shell/markup.rs`) to crop, draw on and
hide parts of a screenshot, then copy or save it. It opens from the
notice's **Edit**, or at once after a capture with the overlay's "Then
edit" (E). Like Task Manager it stays on top of the programs and has the
keyboard until the user clicks elsewhere; a click on it takes the
keyboard back.

### What Snipping Tool and macOS do, and what OTW takes

| | Windows 11 Snipping Tool | macOS (Preview / the thumbnail's Markup) | OTW |
| --- | --- | --- | --- |
| Tools | Ballpoint pen, highlighter, eraser, ruler, crop, shapes, text | Sketch, draw, shapes (arrow, rectangle, oval, loupe), text, sign, crop | Crop, pen, highlighter, arrow, rectangle, oval, text, blur, eraser |
| A tool picked | Stays until another is picked; each pen keeps its colour and width | Shape tools insert one shape; style picked on the side | Stays (Snipping Tool); each tool keeps its own colour and width, kept for next time |
| A shape drawn | Flattened at once | An object: handles, move, restyle, delete | In the picture at once, and the last one keeps its handles: drag, the arrow keys, a colour or width picked change it; Delete removes it (macOS's handiness, without objects that could hide what is under them) |
| Shift | Straight line with the ruler | Constrains lines to 45°, boxes to squares | Straight pen line, 45° arrow, square, circle |
| Text | Has one | Has one | Typed where clicked (or at a spot moved with the arrows, then Enter); Enter puts it in, Shift+Enter starts a line; then it moves like a shape, and a colour or size picked restyles it |
| Eraser | Takes out a whole stroke | None listed above | Takes out the whole mark it is pressed or dragged over (a line, a shape, a text, a blur); with the keys, the arrows pick a mark and Enter takes it out; undo puts it back |
| Zoom | (not compared) | (not compared) | Ctrl+plus, Ctrl+minus, Ctrl+wheel (at the pointer), Ctrl+0 fits; the wheel scrolls, the view follows what the keys draw |
| Crop | Handles, then apply | Handles, applied when done | Handles (as the overlay's region), Enter or Apply or another tool applies it, Esc puts it back |
| Highlighter | Translucent, over the text | A highlight shape that dims the rest | Multiplies: the paper turns yellow, black text stays black, a stroke over itself does not darken |
| Hiding a part | None (text redaction is a separate "text actions" feature) | None (people draw a filled box) | Blur: pixelates in large blocks, or a black box (B again) |
| Undo | Ctrl+Z / Ctrl+Y | Cmd+Z | Ctrl+Z / Ctrl+Y (Ctrl+Shift+Z) for every change: each line, shape, blur, crop |
| Clipboard | "Automatically copy changes" (on by default) | Drag the thumbnail out | Follows the edits while the clipboard still holds this screenshot |
| Closing with changes | Asks (a setting) | Saves on Done | Asks: Save, Don't save, Cancel |
| Keyboard | Ctrl shortcuts; tools by Tab | Menu shortcuts | Everything, with each key shown by its button |

### Blur destroys what it covers

A Gaussian blur of text can be read back (deblurring, or trying every
string through the same blur), and small-block pixelation of text can be
matched block by block against a known font (Depix, 2020). So the blur
here:

- pixelates in blocks of at least 16 pixels at 100 % (32 at 200 %), and a
  quarter of the area's shorter side when that is larger, so a line of
  text is one or two blocks tall;
- makes each block the average of its pixels with every channel rounded
  to a multiple of 32, which takes away most of the exact averages
  Depix-style matching needs;
- offers a plain black box (B again) for what must not leave a trace;
- keeps the original pixels only in memory, for undo: Copy, Save, Save as
  and the clipboard get the flattened picture, the notice's thumbnail is
  made again from it on Save (and its text says the new size after a
  crop), and the clipboard, while it still holds
  the screenshot, takes the blurred picture, so the clear one is not
  pasted by mistake.

### Keys

Every button shows its key, and the line under the picture says the keys
of what is being done.

| Keys | What happens |
| --- | --- |
| C, P, H, A, R, O, T, B, E | Crop, pen, highlighter, arrow, rectangle, oval, text, blur (B again: pixelate or black box), eraser |
| 1 to 6 | Red, yellow, green, blue, black, white |
| [ and ] (or - and +) | Thinner, thicker (1 to 32 pixels at 100 %); a text: smaller, larger (13 to 52 pixels tall) |
| Ctrl+plus, Ctrl+minus, Ctrl+0 | Zoom in, out (5 % to 1600 %), fit; Ctrl+wheel zooms at the pointer, the wheel scrolls (Shift: across) |
| Text: typing | Letters go into the text (the tools' and colours' keys too); Backspace; Shift+Enter a new line; Enter puts it in; Esc drops it |
| Eraser: arrows, Enter | Pick a mark (it is outlined), take it out |
| Arrows | Pen: move the pen (drawing when it is down). A shape or the crop: move it (Ctrl: ten pixels at the user's scale). No shape yet: make one in the middle |
| Shift+arrows, Alt+arrows | Move a shape's end (a box's bottom right), its start (top left) |
| Enter | Pen: down, and up again (the line goes in). A shape: keep it. Crop: apply |
| Delete | Remove the shape just drawn |
| Esc | Let go of what is being drawn (or typed), then put the crop back, then the eraser's pick, then close (asking when there are changes) |
| Ctrl+Z, Ctrl+Y, Ctrl+Shift+Z | Undo, redo |
| Ctrl+C, Ctrl+S, Ctrl+Shift+S, Ctrl+W | Copy (CF_DIB and PNG), save over the file, save as (PNG, or BMP by the name), close |
| Tab | Through the buttons, then back to the picture; arrows move between buttons, Enter or Space uses one, Esc goes back to the picture |

A screen reader hears each button with its state and key ("Arrow, toggle
button, On, shortcut A"), and on the picture: the file, its size, the
changes and whether they are saved, the tool with its colour and width,
what is being drawn ("Arrow from 100, 75 to 200, 150") and the keys that
work now.

### Mouse and pen

A drag draws; a press without a drag draws nothing (a dot with the
pen). Lines are smoothed through the middles of the points the pointer
reports, so a fast stroke with a pen or a mouse is a curve, not a
polygon, and have round ends; their edges are antialiased. A shape's
handles and edges can be taken from 8 pixels away at 100 % (more at a
larger scale), and the pointer's shape says what a drag there does.

### Scale

The window, its buttons, handles, swatches, the widths offered and the
keyboard's steps grow with the user's scale (LogPixels). The picture is
edited in its own pixels and shown at its size or smaller to fit (each
pixel of the view the average of those it covers), never larger unless
zoomed in (then its pixels show as squares, so a pen can be put on one).
The zoom's steps and maths are `src/shell/zoom.rs`, shared with the
picture viewer. On a
narrow window the buttons drop their keys from the label, then show the
tools by their letter; the names stay for the screen reader.

### Save

Save writes over the file (a PNG, or a BMP when its name ends in .bmp).
Save as asks for a path as the notice's does; the window edits that file
from then on. Only one markup window is open: asked to open another
picture while it has changes, it stays and says so.

## The picture viewer (#616)

`src/shell/viewer.rs`: a small window of the shell that shows a PNG,
BMP, JPEG or GIF (the first frame; what is transparent over white), with
the decoders of otw-win32-core. A screenshot's notice and a double click
(or Enter) in the folder window open it.

- **Only where nothing else opens pictures.** The kinds are .png, .bmp,
  .jpg, .jpeg, .jpe, .jfif and .gif. The viewer opens one when the user's
  associations (the registry's classes and UserChoice, then `WIN.INI
  [Extensions]`) name no program that is on the drive: once IrfanView or
  any program registers .png, it opens them; Paint keeps .bmp where
  Windows 95's Paint is installed; a program uninstalled with its class
  left behind gives them back to the viewer. It is not a class in the
  registry (Settings' Default apps does not list it): it is what opens
  a picture when nothing does.
- **Fit, never enlarged**, as Windows' Photos and Photo Viewer: as large
  as the window allows up to 100 %. Ctrl+plus, Ctrl+minus, Ctrl+wheel
  (at the pointer) and the buttons zoom; Ctrl+0 (and 1:1) shows its
  pixels 1:1; F (and Fit) fits it again. Larger than the window, it
  scrolls with the arrows, the wheel (Shift: across) or a drag.
- **The folder in turn:** Left and Right (PageUp and PageDown always,
  also when the arrows scroll; Home and End: the first and last; the
  wheel when it fits) go through the folder's pictures in the folder
  window's order, round from the last to the first, as Photo Viewer
  does.
- **Ctrl+C** copies it (CF_DIB and PNG, as a screenshot), **E** opens it
  in the markup window, **O** opens its folder with it chosen,
  **Delete** asks as the folder window asks and moves it to the Recycle
  Bin; the next picture shows, and the viewer closes with the last.
  Esc or Ctrl+W closes.
- The line under it: its size in pixels, the file's size, where it is in
  the folder, the zoom. Every button shows its key; Tab goes through
  them and back to the picture; a screen reader hears the picture
  ("Pictures, b.png, 20 by 10 pixels, 1.9 KB, picture 2 of 3 in its
  folder, fitted, 100 %.") and the keys. At the user's scale.
- Like the markup window it stays on top of the programs' windows; of
  the two, the one used last is in front. The wheel over either is
  theirs even where a program's window is under it.
- Since #2442: an icon file (.ico, its largest image) opens from the
  folder window; L and R turn what shows a quarter (the file is not
  changed) and Ctrl+S saves it as shown as "<name> (copy).png" beside
  it; F11 shows the picture alone on the whole screen (F11 or Escape
  goes back). These four have buttons at the right of the line under
  the picture.
- A picture is bounded before it is decoded (`viewer/load.rs`), since
  the shell decodes on its own thread: a file over 256 MB is not read,
  a picture over 40 megapixels (8000 x 8000 is 64) is not decoded, and
  the window says which; a damaged file says so too. A GIF shows its
  first frame.

## Not yet

- The picture viewer is not offered to programs: a program's
  ShellExecute of a .png nothing is registered for still fails with
  SE_ERR_NOASSOC.
- Programs listening to the clipboard (WM_CLIPBOARDUPDATE) are not told
  when the shell puts a picture there: they see it when they next look.
