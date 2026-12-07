---
title: "A dialog with no text: the Mac had no fonts where OTW looked"
date: 2026-12-07
issue: [167]
tags: [fonts, macos, qt, testing, debugging]
description: "VLC's first-start dialog came out blank on the macOS build host, and the test's click on Continue missed. The same commit passed on Linux. The runner on the host looks for fonts in Linux's folders; the Mac has none of them, and mini2 had fonts only because its build shell names two folders. With no font found, the runner now uses OTW's own set, the one bare metal ships."
---

OTW's real-program tests run on three build hosts: this PC (Ubuntu),
mini2 (NixOS, x86_64) and a Mac (Apple M5 Pro, macOS). On the Mac they run
in the same Unicorn-based headless runner (`otw-vm --run`), an x86_64 CPU
emulated on an ARM64 host. One of them failed there and nowhere else:
`vlc_installs_silently_and_shows_its_main_window`, with

```
Continue closed the first-start dialog
```

The test installs VLC 3.0.24 silently, starts `vlc.exe`, waits a minute
for VLC's *Privacy and Network Access Policy* dialog, clicks its Continue
button at a fixed point, (462, 385), and checks that the dialog has gone.
On mini2 the same commit passed, before and after an unrelated change, so
nothing recent had broken it.

## The evidence: a screenshot with no words in it

The screenshot the test leaves behind (`target/tmp/vlc_setup.ppm`) told
most of the story. The dialog was there, but it had **no text at all**:
group boxes with no captions, check boxes with no labels, a blank button at
about (495, 418), 33 pixels right of and below where the click went. Qt
lays out a dialog from its font metrics. With no font, the labels measure
nothing, the layout comes out a different size, and the button moves.

So the click did not miss because of timing, or because x86_64 code ran on
an ARM64 host. The question was why there were no fonts.

## Where the runner on a host looks for fonts

OTW renders TrueType itself (its own rasteriser behind GDI and
DirectWrite), from a font database built once at the first text call. On
bare metal the fonts are drive C:'s `C:\WINDOWS\FONTS`, filled by the image
build from `fonts/`, a pinned set of freely licensed stand-ins for
Windows' fonts (Liberation for Arial and Times New Roman, Selawik for Segoe
UI, Wine's Tahoma, and so on). On a host, the runner reads the host's
fonts instead:

```rust
fn font_dirs() -> Vec<PathBuf> {
    if let Some(dirs) = std::env::var_os("OTW_FONT_DIRS") {
        return std::env::split_paths(&dirs).collect();
    }
    // ...
    let mut dirs = vec![PathBuf::from("/usr/share/fonts"), PathBuf::from("/usr/local/share/fonts")];
    dirs.push(home.join(".local/share/fonts"));
    dirs.push(home.join(".fonts"));
    dirs
}
```

Those are Linux's folders. On each host:

| host | the four folders | `OTW_FONT_DIRS` | fonts found |
|---|---|---|---|
| this PC (Ubuntu) | `/usr/share/fonts` exists | not set | the system's |
| mini2 (NixOS) | none exists | set by the build shell (`shell.nix`) to DejaVu's and Liberation's store paths | DejaVu, Liberation |
| the Mac | none exists | not set | **none** |

NixOS has no `/usr/share/fonts` either. mini2 passed only because the
`nix-shell` every job runs in sets `OTW_FONT_DIRS`. The Mac's jobs run in
plain bash. Its fonts live in `/System/Library/Fonts` and
`/Library/Fonts`, which OTW never looked at, so the database came out
empty. Every `TextOut`/`ExtTextOut` drew nothing, every `GetTextExtentPoint32`
measured zero, and Qt laid the dialog out around empty strings.

```mermaid
flowchart TD
    A[first text call] --> B{OTW_FONT_DIRS set?}
    B -- yes --> C[those folders]
    B -- no --> D[Linux's four font folders]
    D --> E{any .ttf/.ttc found?}
    C --> F[font database]
    E -- yes --> F
    E -- "no (macOS; NixOS outside its shell)" --> G["before: empty database<br/>text draws nothing, measures 0"]
    E -- "no (after the fix)" --> H["fonts/: OTW's own set,<br/>as on bare metal"]
    H --> F
```

## The fix

The test was not wrong: it clicked where Continue is when there are fonts.
OTW was wrong to run programs with no fonts at all when it carries its own
set. Now, when `OTW_FONT_DIRS` is not set and the host's folders hold no
font, the runner on a host loads `fonts/` from the source tree: the same
files bare metal has in `C:\WINDOWS\FONTS`. A host that has fonts keeps
them, and `OTW_FONT_DIRS` still names exactly what is used.

A unit test pins the three cases without any program: folders that do not
exist or are empty give OTW's set (Tahoma among its families); with no set
of its own (when `OTW_FONT_DIRS` names the folders) they give nothing; and
a folder with one font gives that font and nothing more.

On the Mac, the VLC test now passes in 158 s. Its screenshot shows VLC's
main window with its menu bar, and the policy dialog was closed by the
click on Continue.

## What it teaches

- A blank dialog in a screenshot points to fonts before it points to input
  or timing. Layout depends on text metrics, so missing fonts move buttons
  as well as hiding their labels.
- When a test passes on one host and fails on another, compare the
  environment the job runs in, not only the OS. Here the difference was not
  Linux against macOS but an environment variable set by one host's build
  shell. NixOS, a Linux, would have failed the same way outside that shell.
- A program that carries its own fonts should not depend on the host for
  them. The hosted runner now falls back to the set the real OS ships.
