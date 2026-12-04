---
title: "Alt+F4 and the sign of GetKeyState: why Qt saw no modifiers, and a Find box that Alt+F4 destroyed"
date: 2026-12-04
issue: [34, 36, 55]
tags: [input, user32, qt, debugging]
description: "GetKeyState must return 0xFF80 for a held key, not 0x8000: Qt tests bit 0x80 and saw no Ctrl or Alt. Alt+F4's SC_CLOSE belongs to the top-level window, not the focused child. And IsDialogMessage looks at the controls on show, from the dialog a page sits in."
---

Three keyboard reports arrived together from OTW's bare-metal desktop:

* **#34**: in NotepadNext (a Qt 6 program), Ctrl+S did nothing, and
  Alt+F4 didn't close the window. Typing and the menus worked.
* **#55**: Alt+F4 in Notepad++ ended it with an access violation.
* **#36**: in the Visual C++ Redistributable's installer, Alt+C didn't
  press "&Close" on the last page, and in an NSIS wizard Enter on a check
  box didn't press Finish.

All three looked like "Alt combinations arrive in a form Windows never
sends". Only one was really about the message itself. The others were a
return value with the wrong sign, a message sent to the wrong window, and
a dialog search that looked at the wrong set of controls.

## What a key press looks like on Windows

Pressing Alt+F4 over a window whose focus is a child control (an editor,
say) produces this sequence on Windows:

```mermaid
sequenceDiagram
    participant K as Keyboard
    participant Q as Thread's queue
    participant C as Focused child (editor)
    participant D as DefWindowProc
    participant T as Top-level window
    K->>Q: Alt down
    Q->>C: WM_SYSKEYDOWN VK_MENU, lParam 0x20380001
    K->>Q: F4 down
    Q->>C: WM_SYSKEYDOWN VK_F4, lParam 0x203E0001
    C->>D: (not handled)
    D-->>Q: PostMessage(GetAncestor(child, GA_ROOT), WM_SYSCOMMAND, SC_CLOSE, 0)
    Q->>T: WM_SYSCOMMAND SC_CLOSE, lParam 0
    T->>D: (not handled)
    D->>T: SendMessage WM_CLOSE (0, 0)
    T->>T: DestroyWindow, PostQuitMessage
```

In the lParam, bits 16 to 23 are the key's **scan code** (0x38 for Alt,
0x3E for F4), bit 24 marks the extended keys, and bit 29 says Alt was
held. The WM_SYSCOMMAND is *posted* to the **top-level window**, whichever
window had the focus.

## Qt: modifiers that were never held

NotepadNext was the easiest to reproduce. In OTW's headless runner a
scripted `Ctrl down, S (with its control character 0x13), Ctrl up`
inserted an "S" into the document. A later `Alt down, F4, Alt up` did
nothing. A trace of the USER32 calls Qt made while handling the Alt key's
WM_SYSKEYDOWN showed the problem, once the return values were printed:

```
dispatch 0x100c WM_SYSKEYDOWN w=0x12 l=0x20380001
GetKeyState(VK_LSHIFT)   = 0x0
GetKeyState(VK_LCONTROL) = 0x0
GetKeyState(VK_LMENU)    = 0xffff8001
...
PeekMessageW(WM_SYSCHAR)  = 0
```

Qt's key mapper (`QWindowsKeyMapper::translateKeyEventInternal`) builds
its modifier mask like this:

```cpp
nModifiers |= (GetKeyState(VK_LMENU) & 0x80 ? AltLeft : 0);
```

Next, on a WM_SYSKEYDOWN with Alt held, Qt calls `GetMenu(hwnd)` to let
native menus handle Alt accelerators. That call never came, because Qt
didn't think Alt was held: `0xffff8001 & 0x80` is 0.

OTW's GetKeyState returned 0x8000 for a held key, which is what the
documentation describes ("if the high-order bit is 1, the key is down").
Windows returns more than that. The thread's key state is a byte with 0x80
for "down", and GetKeyState hands that byte back as a `SHORT` with the
sign extended: a held key is **0xFF80** (‑128), plus bit 0 when the key is
toggled. Wine does the same (`(state & 0x80) ? 0xff80 : 0`). Both "the
high bit" and "bit 7" are set, and real programs test either one. Qt
tests bit 7. With that bit clear, Qt saw a plain S (no Ctrl, so no
shortcut, just text) and a plain F4 (no Alt, so it didn't hand the key on
to DefWindowProc as Alt+F4).

| | OTW before | Windows | Qt's `& 0x80` |
|---|---|---|---|
| key up | `0x00000000` | `0x00000000` | no |
| key held | `0xFFFF8000` | `0xFFFFFF80` | **no** / yes |
| held, toggled | `0xFFFF8001` | `0xFFFFFF81` | **no** / yes |

The fix returns `0xFFFFFF80 | toggled`. GetAsyncKeyState keeps 0x8000.

Two more things in the same code didn't match Windows, and they were
fixed too:

* **Left and right.** OTW answered VK_RCONTROL and VK_RMENU with the
  generic Ctrl and Alt state, so a left Alt looked like *both* Alts held. On
  Windows a left Ctrl plus a right Alt is AltGr, and Qt checks the sides.
  OTW's keyboard drivers deliver keys without their side, so the held key
  is now the left one and the right one is up. GetKeyboardState fills in
  the VK_L*/VK_R* bytes the same way.
* **Scan codes.** Key messages carried the *virtual-key* code in lParam
  bits 16-23: Ctrl's 0x11 is the scan code of W, and S's 0x53 is the
  keypad's Del. Qt hands the scan code to ToUnicode while building its key
  map and keeps it in every QKeyEvent. lParam now carries the real set-1
  scan code (the same table MapVirtualKey uses) and bit 24 for the
  extended keys.

With those changes NotepadNext saves on Ctrl+S, through its Save As
dialog, and exits with code 0 on Alt+F4.

## Notepad++: SC_CLOSE sent to the editor

OTW's DefWindowProc handled WM_SYSKEYDOWN VK_F4 like this:

```rust
if wparam == 0x73 && lparam & (1 << 29) != 0 {
    send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF060, 0); // SC_CLOSE to *hwnd*
}
```

`hwnd` is whatever window got the key: the focused control. In a Qt
program that is the top-level window, so nothing went wrong there. In a
Win32 program it is usually a child. DefWindowProc then turns SC_CLOSE
into WM_CLOSE for that child, and DefWindowProc's WM_CLOSE is
DestroyWindow. **Alt+F4 destroyed the focused control and left the
window open.**

The usual Notepad++ path didn't show it. Notepad++'s accelerator table
maps Alt+F4 to File > Exit, so TranslateAccelerator turns the key into
`WM_COMMAND 0x1A033` before DefWindowProc sees it. On bare metal, Alt+F4
on the editor exited with code 0 four times out of four, unsaved text
included. The bug showed up as soon as the focus was somewhere the
accelerator doesn't cover. With the Find dialog open (Ctrl+F), the focus
is in its "Find what" combo box. Alt+F4 there didn't close the dialog.
Afterwards the "Find what" box was simply **gone** from the dialog (the
QEMU screenshot shows a label and an empty space where the box used to
be). Typing went nowhere, and Notepad++ kept its handle to a destroyed
window. That is exactly the kind of state that ends in a 0xC0000005 later.
The original crash didn't reproduce on current master, but its cause was
plainly visible.

```mermaid
flowchart LR
    A["Alt+F4 with the focus<br/>in Find's combo box"] --> B{"DefWindowProc<br/>WM_SYSKEYDOWN VK_F4"}
    B -- "before: SendMessage(focus)" --> C["combo box gets SC_CLOSE"] --> D["WM_CLOSE → DestroyWindow(combo box)"] --> E["Find dialog without its box;<br/>Notepad++ holds a dead HWND"]
    B -- "now: PostMessage(GA_ROOT)" --> F["Find dialog gets SC_CLOSE"] --> G["WM_CLOSE: the dialog hides"]
```

The fix follows Windows. DefWindowProc posts `WM_SYSCOMMAND, SC_CLOSE, 0`
to the root of the window's parent chain (GetAncestor's GA_ROOT), and
does nothing if that window's class has CS_NOCLOSE.

## IsDialogMessage: the controls on show, from the right dialog

WiX's bootstrapper UI (the Visual C++ Redistributable's window) isn't a
dialog. It is a plain window whose "pages" are sets of buttons and labels
it shows and hides, and its message loop hands every message to
`IsDialogMessage(hwnd, &msg)`. Several pages have a "&Close" button. OTW
searched every child for the mnemonic, hidden ones included, and pressed
the first match it found: on the "Setup Successful" page, that was a
hidden button. Windows (`DIALOG_IsAccelerator` in Wine's terms) goes
through the controls in tab order, starting after the focused one and
wrapping around. It skips windows that are hidden or disabled and goes
into the visible ones that contain controls of their own. It asks each
control's WM_GETDLGCODE whether it is a button (send BM_CLICK) or a label
(move the focus to the next control that takes it). OTW now does the same,
and handles `&&` the way Windows does.

The NSIS case was a different search. On the last page of Notepad++'s
installer, a click on "Run Notepad++" gives the check box the focus. The
traced Enter went like this:

```
key 0xd down -> 0x107e "Button"            (the check box)
send 0x107e WM_GETDLGCODE                  -> DLGC_BUTTON
send 0x1076 DM_GETDEFID                    (0x1076: the page)
send 0x1076 WM_COMMAND id=1, control 0     (the page has no button 1)
```

The page is an nsDialogs dialog *inside* the wizard (DS_CONTROL), and
nsDialogs calls IsDialogMessage on the page. Windows first walks up from
such a dialog to the dialog it sits in (`DIALOG_FindMsgDestination`), so
Enter, Tab and mnemonics work across the whole wizard. OTW didn't, so it
asked the page for its default button and sent the command to the page.
Now Enter goes to the wizard, whose BS_DEFPUSHBUTTON is Finish.

Enter also follows Windows' rules in the details:

* a focused push button presses itself;
* otherwise DM_GETDEFID names the default button (DM_SETDEFID moves it,
  and its look), but only if that button is enabled;
* without a default button, IDOK;
* a multi-line edit box without ES_WANTRETURN doesn't take Enter.

## Checking it

* Unit tests pin each sequence: Alt+F4 on a focused child (the posted
  SC_CLOSE, the releases after it, the WM_CLOSE to the top-level window,
  the child left alone), CS_NOCLOSE, lParam scan codes and bits for
  Ctrl+S and an arrow key, GetKeyState's values on each side, mnemonics
  with hidden, disabled and label controls, and Enter from a check box
  on a DS_CONTROL page, from multi-line edit boxes, and with a disabled
  or moved default button.
* Real programs in the headless runner (`#[ignore]` tests): NotepadNext
  saves on Ctrl+S and exits 0 on Alt+F4; Notepad++'s installer finishes on
  Enter from its check box, and Notepad++ exits 0 on Alt+F4.
* On bare metal (QEMU, the same drive as before plus the fixes):
  in Notepad++'s Find dialog Alt+C ticks "Match &case", and Alt+F4 closes
  the dialog. Opened again, its "Find what" box is still there and takes
  typing, and Alt+F4 on the editor ends Notepad++ with code 0.
  NotepadNext's Ctrl+S opens Save As, Alt+S presses its "&Save", and
  Alt+F4 brings up "Save file?" and then ends with code 0. The Visual C++
  Redistributable's Alt+R presses "&Repair".

Two things are still open, and they were filed. After Burn's elevated
engine starts, the keys go to it instead of the window in front, so Alt+C
on "Setup Successful" never arrives (#135, and #134 for the headless
runner). And Qt stops running its Ctrl shortcuts after its first modal
dialog closes (#136).

## What it teaches

* Read return values the way the programs read them. "The high bit
  means down" is how the documentation describes GetKeyState, but
  programs test whichever bit their authors saw set, and Windows sets
  both. Printing what the program asked and what it got back
  (`OTW_TRACE_RESULTS`) found it in one run: the GetMenu call Qt should
  have made right after it was missing.
* Messages that close things belong to the top-level window. DefWindowProc
  sees every unhandled key of every child, so anything it does with a key
  has to find the right window first, or the window that gets closed is
  the one with the focus.
* A dialog search has to look at what the user sees: the controls on
  show, and the dialog the page sits in.
