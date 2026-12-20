---
program: guests.py
issues: [828, 845, 859, 862]
prints: "mirrored DCs and windows, #828, #821 and #822. MIRROR.EXE self clicks and types for itself (SendInput works ..."
kept_as: []
---

# guests-mirror: `guests.py`

Runs 50309224593, 50310332519, 50311576625 and 50316057893 (2026-12-18,
Windows Server 2025 10.0.26100.34034 and Server 2022 10.0.20348.6019, a
trimmed copy of this workflow on branch `ci-828` running
`guests.py REPO OUT MIRROR MIRROR32`): mirrored DCs and windows, #828,
#821 and #822. `MIRROR.EXE self` clicks and types for itself (SendInput
works in the runner's session; windows, dialogs, message boxes, popup
menus and property sheets all show) and saves pictures of the screen
(`MIRROR-*.BMP` beside its output). Each run added probes to
scripts/guests/mirror.c; in the last one its 164 checks all pass, on both
images, 32- and 64-bit, and OTW was changed to pass the same checks
(the `the_mirror_guests_*` tests of
`crates/otw-win32-core/src/win32/gdi/mirror/tests.rs` and those
scripts/guests/mirror.c names; #901 lists the checks no unit test holds). What it printed and is not checked is in
follow-up issues: StretchBlt with a negative width (#842), a trailing
space's place on a mirrored DC and an edit's right-to-left hit testing
(#843), GetScrollBarInfo and other answers not about mirroring (#844).
The console's ReadConsoleOutputCharacterA gave a space for a double-width
character on both (#827).

Runs 50324295889 and 50333635996 (2026-12-18, the same two images, a
trimmed copy of this workflow on branch `ci-844`, the same command) added
the probes those three issues and #845 needed, printed and not checked:
StretchBlt and StretchDIBits with negative extents on both axes, on
unmirrored, mirrored and orientation-preserving DCs, from a mirrored source
and from a bottom-up DIB; where the runs of "abc def " and its like lie on
a mirrored DC; GetScrollBarInfo, GetComboBoxInfo, every WM_WINDOWPOSCHANGING
and WM_WINDOWPOSCHANGED of a child's and a top-level window's creation,
showing and SetWindowPos; an edit's rectangle, caret and hit testing; three
more message boxes' styles; a list view's NM_CLICK in each column and
below the rows; popup menus and a menu bar walked with the arrow keys from
WM_ENTERIDLE (MN_GETHMENU, GetMenuItemRect, GetMenuBarInfo, EndMenu), in
unmirrored and mirrored windows; a trackbar, an up-down, a header, a tree
view and a tab control in a mirrored window. The 32- and 64-bit outputs
were the same but for handles, the pointer size and how many WM_ENTERIDLE
came, and the two images' but
for the menus' widths. With all of it the guest takes about 100 s there
(guests.py's limit is 300 s).

Runs 50468588074, 50469810356, 50470740686, 50471502373 and 50472016596
(2026-12-19, the same two images, a trimmed copy of this workflow on
branch `ci-845`, the same command; the last is the binaries in
binaries/guests) added the MIRROR guest's "families" section for #845,
printed and not checked: the common controls one family at a time in an
unmirrored and in a WS_EX_LAYOUTRTL window, and wizards. The first run
stopped at the date picker (it waits in a loop of its own while its
calendar is down; the guest now closes it from a timer). What Windows
does in a mirrored window: a tab control's Left and Right keys are
turned round (Right selects the tab before, which is at the screen's
right), Home and End are not, no key wraps, WM_GETDLGCODE is 0x81; a
tree view's Left expands and goes to the first child and Right goes to
the parent and collapses; a list view's Left goes on to the next column
(LVS_LIST) or item (LVS_ICON) and Right back, while LVM_GETNEXTITEM's
LVNI_TOLEFT and LVNI_TORIGHT keep their meaning; a trackbar's Left and
Right are turned round and Up, Down, Page Up, Page Down, Home and End
are not; a date picker's and a month calendar's arrow keys are not
turned round; the month calendar's title reads "May 2020" as unmirrored,
so MCM_HITTEST has the year before the month along x, and its arrows
keep their client places; a progress bar fills from the screen's right;
a toolbar's drop-down arrow is at its button's client right (the
screen's left); a date picker's button, a DTS_UPDOWN one's up-down and
an up-down's place beside its buddy are the mirror image; a rebar's
bands, grippers and band texts run from the right and a gripper dragged
to the screen's right makes the band before it narrower; a status bar's
text is at its right and its size grip at the left; a tracking tooltip
is where it is put and not mirrored. A wizard (PSH_WIZARD, PSH_WIZARD97)
is not mirrored by PSH_RTLREADING (the sheet gets WS_EX_RTLREADING, the
buttons stay), nor by an owner that is mirrored; only a page whose
template has WS_EX_LAYOUTRTL is. The pictures (`MIRROR-FAM0A`, `0B`,
`1A`, `1B`.BMP) show both windows. The guest's drag presses the button
with the point still in dx and dy and no MOUSEEVENTF_MOVE: Windows
presses under the cursor.

Runs 50496433591 and 50497192720 (2026-12-19, Windows Server 2025
10.0.26100.34034 and Server 2022 10.0.20348.6019, a trimmed copy of this
workflow on branch `ci-843` running `guests.py REPO OUT MIRROR-left
MIRROR32-left`, the guest's "leftovers" section alone, `MIRROR.EXE self
leftovers`; the second is the binaries in binaries/guests) for #843 and
#845. The 32- and 64-bit outputs and the two images' are the same but for
a list view's CDDS_ITEMPREPAINT rectangle, which comctl32 5 leaves
unset. What Windows does on a mirrored DC: TextOutA and ExtTextOutA with
bytes past ASCII are laid out as the W call of their characters in the
code page of the font's character set (Arial ANSI "café:", Greek "αβ:",
MS Gothic Shift-JIS "あ:", "Hi　", "1　2", "Hiｱ:"), a double-byte
character whole with its cells (one a byte); lpDx with TA_UPDATECP draws
the run where it is drawn without the flag (a character placed right to
left at the right of its cell) and moves the position by the cells as
given: past the run with TA_LEFT, to its start with TA_RIGHT, not at all
with TA_CENTER, as on an unmirrored DC. comctl32 5: an image list made
with ILC_MIRROR draws its images unreflected on a mirrored DC,
ILD_MIRROR changes nothing, ILC_PERITEMMIRROR lists take no image. In a
WS_EX_LAYOUTRTL window an owner-drawn list box's and button's
WM_DRAWITEM rcItem and the NM_CUSTOMDRAW rc of a list view, a tree view
and a toolbar are the unmirrored ones (client coordinates), the DC
mirrored (GetLayout 1). A rebar band's chevron is its last 12 columns
and whole height, RBN_CHEVRONPUSHED's rc that, in logical coordinates
mirrored or not. A status bar's SBARS_SIZEGRIP answers WM_NCHITTEST with
HTBOTTOMRIGHT along its last 17 columns, its whole height, also in a
window that is not sizable; mirrored with HTBOTTOMLEFT along the
screen's first 18. A hover tooltip (TTF_SUBCLASS) of a tool in a
mirrored window appears at the pointer, 18 below it, unmirrored, as for
an unmirrored one.

Runs 50364178613, 50366315121 and 50367855888 (2026-12-18, Windows Server
2025 and Server 2022, a trimmed copy of this workflow on branch `ci-859`,
`guests.py REPO OUT MIRROR MIRROR32`) added the MIRROR guest's "probes"
section, printed and not checked, for #859 to #862: the scroll bar
metrics (17), EnableScrollBar's and SIF_DISABLENOSCROLL's states in
GetScrollBarInfo, SBS_*ALIGN scroll bar controls, a list box's, a
multiline edit's, a list view's and a tree view's bars, an up-down's
width; every message of a child, a WS_POPUP and an overlapped window
made, shown (SW_SHOW, SW_SHOWNA, SetWindowPos), hidden and destroyed,
with an owned popup and a modeless dialog; an edit's formatting
rectangle and margins by border, font (with gdi32's GetCharWidthInfo for
each) and width, EM_SETMARGINS, and a right-to-left reading edit's
character places and hit testing; a combo box's hwndItem and hwndList and
the messages they get (subclassed) for the combo box's own. The first run
stopped after the scroll bars (the probe's window procedure asked for the
window's text while logging WM_GETTEXT); its scroll bar lines are the
same in the later two. The 32- and 64-bit outputs and the two images'
are the same in that section but for handles and pointers.
