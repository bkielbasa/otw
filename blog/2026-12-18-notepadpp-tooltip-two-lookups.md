---
title: "A tooltip that said ＋: two USER32 lookups Notepad++ depends on"
date: 2026-12-18
issue: [729]
tags: [user32, debugging, emulation, testing]
description: "Notepad++'s toolbar tooltip was first empty and then showed '＋' instead of 'New'. Its handler depends on two lookup rules: RealChildWindowFromPoint skips hidden windows, and GetMenuString by command searches depth-first in item order. ChildWindowFromPoint and a level-by-level menu search both give a valid-looking wrong answer."
---

Tooltips are a small feature, but a lot of code depends on them. A
toolbar with `TBSTYLE_TOOLTIPS` creates its own tooltip control. When the
pointer rests on a button, the tooltip asks for the text with
`TTN_GETDISPINFO`, and the toolbar passes the question on to its parent.
What the program answers depends on how its own handler finds the button.
Anyone who reimplements Win32 has to match that.

OTW is an operating system that runs Windows programs by reimplementing the
Win32 API. When its tooltip control was first done, IrfanView's toolbar
tips showed at once ("Save as" under the Save button, 20 pixels below the
pointer, on `COLOR_INFOBK`). WinForms' `ToolTip` showed too. Notepad++ 8.9.9
did not. First its tip was empty, and then it was wrong.

## Empty: the tooltip asked and got nothing

A trace of the tooltip control (`OTW_TRACE_TOOLTIPS`) showed the sequence
working up to the text:

```
[tooltip] toolbar 0x103a mouse 0x200 0x130006: tip 0x103c
[tooltip] 0x103c relay move 0x103a (6,19): tool None -> Some(0), active true
[tooltip] 0x103c show timer: tool Some(0) -> Some(0)
[tooltip] 0x103c show tool 0: ""
```

The mouse move was relayed, the right button was found, and the initial
delay passed. `TTN_GETDISPINFOW` reached Notepad++ with the button's command
id, and Notepad++ answered with nothing. Its handler (`NppNotification.cpp`)
does not trust `idFrom` alone. It first checks *where* the pointer is. In
outline:

```cpp
POINT p;
::GetCursorPos(&p);
::MapWindowPoints(NULL, hMain, &p, 1);
HWND hWin = ::RealChildWindowFromPoint(hMain, p);
if (hWin == _rebarTop.getHSelf()) { getNameStrFromCmd(id, tip); ... return TRUE; }
else if (hWin == _mainDocTab.getHSelf()) { ... }   // a tab's full path
...
return FALSE;
```

OTW forwarded `RealChildWindowFromPoint` to its `ChildWindowFromPoint`.
That function returns the first child in Z order whose rectangle holds the
point, whether it is visible or not. A dump of Notepad++'s windows showed
why that matters here. The main window has several *hidden* children
parked at (0, 0): four 287x190 `#32770` dialogs and two 100x100 Scintilla
editors. All of them lie over the rebar at the top of the client area.

| child of the main window | rect | visible |
|---|---|---|
| `ReBarWindow32` (the toolbar's) | (0, 0) 1016x29 | yes |
| `#32770` "Selected Tab" (x4) | (0, 0) 287x190 | no |
| `Scintilla` (x2) | (0, 0) 100x100 | no |
| `SysTabControl32` | (0, 29) 1016x578 | yes |

So the lookup found a hidden dialog, Notepad++ decided the pointer was not
on its rebar, and the handler returned FALSE.

On Windows, `ChildWindowFromPoint` does include hidden and disabled
children. `RealChildWindowFromPoint` does not. Wine implements it as
`ChildWindowFromPointEx(parent, pt, CWP_SKIPTRANSPARENT | CWP_SKIPINVISIBLE)`.
OTW's `ChildWindowFromPointEx` also ignored its flags. Both now take them
(`CWP_SKIPINVISIBLE`, `CWP_SKIPDISABLED`, `CWP_SKIPTRANSPARENT`).

## Wrong: "＋" instead of "New"

With the rebar found, the tip came back as `＋` (U+FF0B, FULLWIDTH PLUS
SIGN). `getNameStrFromCmd` takes the text from the menu: it calls
`GetMenuString(mainMenu, cmdID, ..., MF_BYCOMMAND)`, cuts it at the tab and
drops the `&`. Notepad++ 8.x has *two* items with the command
`IDM_FILE_NEW` in its main menu: File > "&New\tCtrl+N", and a "＋" button
at the right end of the menu bar.

```mermaid
flowchart TD
    bar["menu bar"] --> file["&File (popup)"]
    bar --> edit["&Edit (popup)"]
    bar --> dots["..."]
    bar --> plus["＋ (IDM_FILE_NEW)"]
    file --> new["&New\tCtrl+N (IDM_FILE_NEW)"]
    file --> open["&Open..."]
```

The two orders give different answers:

- **Windows (Wine's `find_menu_item`):** walk the items in order. At a
  popup, search its submenu *right there*, before the items after it.
  File comes first, so the answer is "&New\tCtrl+N".
- **OTW before the fix:** match the items of one level first, then go
  into the submenus. The bar's own "＋" won.

In Windows' order, a popup whose submenu handle equals the id is only a
fallback. It is used when no item anywhere has that command.

```mermaid
sequenceDiagram
    participant TB as toolbar's tooltip
    participant TBR as toolbar
    participant N as Notepad++ main window
    participant U as USER32
    TB->>TBR: WM_NOTIFY TTN_GETDISPINFOW (idFrom = IDM_FILE_NEW)
    TBR->>N: forwarded (via the rebar)
    N->>U: GetCursorPos, MapWindowPoints
    N->>U: RealChildWindowFromPoint(main, pt)
    U-->>N: before: a hidden #32770 / after: the rebar
    N->>U: GetMenuString(menu, IDM_FILE_NEW, MF_BYCOMMAND)
    U-->>N: before: "＋" / after: "&New\tCtrl+N"
    N-->>TB: szText = "New"
```

## What it teaches

- **A wrong lookup can look right.** Both bugs returned a real window or
  a real menu item, never an error. A program that checks the result
  against its own handle (`hWin == _rebarTop`) turns a wrong window into
  silence. A program that takes the first match turns a wrong order into
  the wrong text. Neither crashes, and neither shows up as a missing
  function.
- **"Real" means "visible".** `ChildWindowFromPoint` is the raw geometric
  test. `RealChildWindowFromPoint` is what a program means by "the window
  under the pointer". Programs park hidden child dialogs at (0, 0) all the
  time.
- **Order is part of the contract.** Duplicate command ids are normal:
  menu bar buttons, toolbar mirrors, context menus built from the same
  ids. Searching by command has to be depth-first in item order.
- **Trace the conversation, not the call.** Each call looked fine alone.
  The bug only showed in the order of calls the program made while
  answering one notification.

OTW's unit tests pin both rules without Notepad++.
`real_child_window_from_point_skips_hidden_children` places hidden,
disabled and transparent children over a visible one.
`a_command_is_found_depth_first_in_order` builds File > New plus a bar
item with the same command. The real program is checked by
`tests/notepadpp_tooltips.rs`, which hovers the New button and expects the
tip "New" on screen.
