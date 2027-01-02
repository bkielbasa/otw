---
program: entkey3022.c
issues: [3022, 3026]
prints: "What Enter presses in a task dialog (command links, ordinary buttons, radio buttons, verification box, expander) and in a dialog with command links and split buttons, with the focus set or moved by Tab, and with the default button turned off or unknown"
kept_as:
  - crates/otw-win32-comctl/src/win32/taskdialog/testdata/entkey3022-windows.txt
  - crates/otw-win32-controls/src/win32/controls/testdata/entkey3022-windows.txt
---

# entkey3022: `entkey3022.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `entkey3022.c` (`cl entkey3022.c user32.lib comctl32.lib`), 64-bit, run by `entkey3022.yml` on a branch of its own | Per step the focused control, DM_GETDEFID, and each Button's id, style kind and WM_GETDLGCODE; Enter posted to the focused window; TDN_BUTTON_CLICKED, TDN_EXPANDO_BUTTON_CLICKED or the dialog's WM_COMMAND. Run 52708108121, 2026-12-30, Windows Server 2025 and 2022: the same on both; replayed by `taskdialog/enter_tests.rs` and `controls/enter3022_tests.rs` | the two files above |

What it settled: in a task dialog Enter presses the focused push button or
command link (which takes the default look as the focus reaches it, by
SetFocus too); with the focus on a radio button or the verification box it
presses the default one; on the expander it opens or closes it.
DM_GETDEFID answers 1 there all the same. A default button turned off
passes the opening focus to the next. Tab goes through the radio group,
the command links, the expander, the verification box and the row's
buttons (#3026: from the second link to the third, the expander, the
verification box, Cancel, the radio group and the first link). A command
link's WM_GETDLGCODE is a push button's (0x2020, 0x2010 the default one;
a task dialog's add 3).
In a plain dialog the dialog manager's focus moves (Tab, WM_NEXTDLGCTL)
move the default look, SetFocus does not, and Enter presses a focused
button only if it has that look (else DM_GETDEFID's): OTW presses any
focused push button and does not move the look.
