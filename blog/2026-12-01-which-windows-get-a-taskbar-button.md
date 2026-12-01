---
title: "Which windows get a taskbar button: an installer that re-ran itself elevated"
date: 2026-12-01
issue: [100, 97]
tags: [installer, firefox, nsis, user32, debugging]
description: "While Firefox's stub installer ran, OTW's taskbar showed extra entries. A window trace showed why: the NSIS UAC plug-in's waiting copy keeps a full-screen layered tool window, and the installer's message box is owned by its wizard. Windows gives neither a button; OTW gave a button to every visible titled top-level window."
---

Firefox's stub installer is an NSIS program with the UAC plug-in. When a
standard user starts it, it does not ask for elevation for itself: it
starts a *second copy of itself*, elevated, with `/UAC:<window>` on the
command line, and the first copy waits for the second to finish. On OTW
the taskbar showed two entries while it ran, where Windows shows one.

## The rule OTW had

The shell's taskbar asked each process for its "taskbar windows":

```rust
gui.windows.iter().filter(|w| w.visible && w.parent == 0
    && w.style & WS_CHILD == 0 && !w.title.is_empty())
```

Visible, top-level, with a title. That is most of the rule, but not all
of it.

## What the processes really had

OTW's bare-metal kernel can dump every program's top-level windows to the
serial log every ten seconds (`OTW_KERNEL_ENV=OTW_TRACE_STATUS=1` at build
time). Running the stub with it, as a signed-in standard user, and
accepting the UAC prompt:

```
setup-stub.exe 0x501000 "NSISUACIPC" ""               visible true  at -32700,-32700 1x1     ex 0x80
setup-stub.exe 0x501002 "Button"     "setup-stub.exe" visible true  at 0,0 1920x1052          ex 0x800a0
...
setup-stub.exe 0x501000 "NSISUACIPC" ""               visible false
setup-stub.exe 0x601000 "#32770"     "Firefox Installer" visible true at 565,322 790x435      ex 0x0   owner 0x0
setup-stub.exe 0x601016 "#32770"     "Firefox Installer" visible true at 734,480 451x119      ex 0x1   owner 0x601000
```

The window handle names its process (`0x50....` is the unelevated outer
copy, `0x60....` the elevated inner one):

- The outer copy has the plug-in's IPC window, parked off screen, and,
  around the elevation prompt, a screen-sized `Button` with
  `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW` (`0x800a0`),
  titled with its file name. Visible, top-level, titled: a button.
- The inner copy has the wizard, and later a message box (`MB_ICONSTOP`,
  "It looks like Firefox couldn't be installed") whose owner is the
  wizard. Visible, top-level, titled "Firefox Installer": a second
  "Firefox Installer" button.

```mermaid
flowchart TD
    O["outer setup-stub.exe (unelevated)"] --> IPC["NSISUACIPC<br/>hidden, tool window"]
    O --> OV["Button 'setup-stub.exe'<br/>WS_EX_TOOLWINDOW, layered"]
    I["inner setup-stub.exe /UAC:… (elevated)"] --> W["#32770 'Firefox Installer'<br/>unowned"]
    W -. owns .-> MB["#32770 'Firefox Installer'<br/>message box"]
    OV -->|old rule| B1["button"]
    W -->|both rules| B2["button"]
    MB -->|old rule| B3["button"]
```

## Windows' rule

Windows gives a top-level visible window a taskbar button when it is
**not owned** and **not a tool window** — unless it has
`WS_EX_APPWINDOW`, which asks for a button whatever else is true. Owned
windows (dialogs, message boxes, property sheets) ride on their owner's
button; tool windows (palettes, overlays, the hidden helper windows
installers like to make) get none.

```rust
let own_button = w.ex_style & WS_EX_APPWINDOW != 0
    || (w.owner == 0 && w.ex_style & WS_EX_TOOLWINDOW == 0);
```

With that, the outer copy shows nothing, the inner copy shows its wizard
once, and the message box no longer adds an entry of its own. A unit
test builds exactly the window lists from the trace, for both
processes, and checks that one button comes out.

## The same session, another fix

The message box above is also the one from issue #97: OTW left a gap at
the left of the text for `MB_ICONSTOP` but drew nothing in it. Windows
builds its message box from a dialog with an `SS_ICON` static (control id
20) holding `LoadIcon(NULL, IDI_HAND)` (or `IDI_QUESTION`,
`IDI_EXCLAMATION`, `IDI_ASTERISK`); OTW's message box now does the same,
so the stub's "couldn't be installed" box shows its red stop sign.

## What it teaches

- "Visible top-level window" is not the taskbar's rule. Ownership and the
  tool-window style matter, and programs depend on them to hide helper
  windows — installers that re-run themselves more than most.
- A periodic dump of every process's windows, with styles, owners and
  positions, answers "where does this extra thing come from" faster than
  reading the program: the off-screen IPC window and the screen-sized
  transparent overlay are obvious in the log and invisible on the screen.
