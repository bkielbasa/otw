# Real Windows as a test oracle

None of OTW's machines runs Windows, but GitHub Actions' `windows-latest`
runners do, with Visual Studio and the Windows SDK (fxc.exe,
d3dcompiler_47, real gdi32). The programs here run there and print what
Windows does; their output is committed as test data and OTW's unit tests
compare with it.

| Program | Prints | Kept as |
| --- | --- | --- |
| `widenpath.c` | `GetPath` after `WidenPath` for caps, joins, widths, dashes, open and closed figures, mappings (#325) | `crates/otw-win32-core/src/win32/gdipath/widen_windows.rs` |
| `*.hlsl` + `reflect.cpp` | fxc's DXBC of shaders with interfaces and classes, its listing, and what `D3DReflect` says of it (#418) | `crates/otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/` |
| `namedsec.c` | the DACL and label an elevated process's named events, mutexes, semaphores, sections (#438) and pipes (#442) get (no descriptor, or explicit ones; session namespace and `Global\`), and what a UAC-filtered token of the same logon, one without the logon SID, another logon's, a Low one and Chromium's sandbox tokens (same access, limited with and without the logon SID, lockdown; #441) may do with them and make themselves | `crates/otw-win32-core/src/win32/security/testdata/namedsec-windows.txt` |
| `namedsec.c appcontainer` | real AppContainer, LPAC and capability-holding processes (CreateAppContainerProfile, CreateProcessAsUser with SECURITY_CAPABILITIES) opening an elevated process's pipes with various descriptors, and the name, DACL and label of the pipes they make (#447) | `crates/otw-win32-core/src/win32/security/testdata/namedsec-appcontainer-windows.txt` |
| `namedsec.c appcontainer-objects` | the same kind of AppContainer processes opening an elevated process's events, mutexes, semaphores and sections in `Global\` and in their own directory, files and keys, each with various DACLs (Everyone, ALL APPLICATION PACKAGES, the package, a capability, denials of each, NULL) and labels (Low, Medium, High, none), and folders and keys with inheritable entries; the kernel's names of what they make and open, and who finds their objects by which name (#449) | `crates/otw-win32-core/src/win32/security/testdata/namedsec-appcontainer-objects-windows.txt` |
| `deadqueue.c` | which thread's GetMessage/PeekMessage gets the messages of a window destroyed while they wait (posted ones, TranslateMessage's WM_CHAR, a key-up whose key-down destroyed the focus window), with which filters, from real SendInput too (#445) | `crates/otw-win32-core/src/win32/testdata/deadqueue-windows.txt` |
| `netfx443.c` | which entry RtlLookupFunctionEntry gives for a piece of a function moved away from it (a RUNTIME_FUNCTION whose UnwindData has bit 0 set) and what RtlVirtualUnwind does with the piece's own entry; VerLanguageNameW's names, CryptGetDefaultProviderW's providers, BCryptGetFipsAlgorithmMode (#443) | `crates/otw-win32-core/src/win32/testdata/netfx443-windows.txt` |
| `wpfuser.cpp` | what WPF asks of user32 and UIAutomationCore: SetMessageExtraInfo/GetMessageExtraInfo per thread and after taking posted and SendInput messages (#460), UiaGetReservedMixedAttributeValue/NotSupportedValue's objects and their QueryInterface, AddRef, Release (#457), and the title of a window whose class procedure is DefWindowProcW's address, subclassed by a Unicode procedure that passes WM_SETTEXT on with CallWindowProcW (#461) | inline, in the tests of `nt6/display.rs`, `user.rs`, `xp_user.rs` and `unicode.rs` (crates/otw-win32-core/src/win32) |
| `objctx.cpp` | COM's object contexts: CoGetContextToken and CoGetObjectContext outside an apartment, in single-threaded ones, in the multithreaded one (joined and implicit); the interfaces the context object answers, its AddRef and Release, IContextCallback::ContextCallback from inside the context (#466) | inline, in `crates/otw-win32-core/src/win32/nt6/objctx.rs`'s tests |
| `textanalyzer.cpp` | what DirectWrite's IDWriteTextAnalyzer(1) answers for a few strings and `fonts/LiberationSans-Regular.ttf`: AnalyzeScript's runs and script numbers, AnalyzeBidi's explicit and resolved levels (with marks, embeddings, overrides, an isolate and paired brackets: #818), AnalyzeLineBreakpoints' conditions (of a whole text and a part of one), AnalyzeNumberSubstitution's sink calls, GetGlyphs' clusters, glyphs and shaping properties, the advances of GetGlyphPlacements and GetGdiCompatibleGlyphPlacements, GetScriptProperties, GetTextComplexity (#439) | inline, in `crates/otw-win32-dwrite/src/win32/dwrite/analyzer.rs`'s tests |
| `oemfit.py` (Python, ctypes; no build) | WideCharToMultiByte of every BMP code point in code pages 437, 850, 852 and 866, with best fit and with WC_NO_BEST_FIT_CHARS (bytes, lpUsedDefaultChar), MultiByteToWideChar of every byte (plain, MB_USEGLYPHCHARS, MB_ERR_INVALID_CHARS), CharToOemA/W and OemToCharA/W, and each unit through a console screen buffer (WriteConsoleOutputCharacterW, ReadConsoleOutputCharacterA); `console-wide.txt`: what a double-width character takes of a screen buffer (the W and A reads of its cells, their attributes, ReadConsoleOutput, the cursor after WriteConsoleW, fills, the last column, writing over a half; #827; then, in a console of its own, halves that do not pair up in WriteConsoleOutputW, surrogate pairs, escape sequences and ScrollConsoleScreenBuffer cutting a character in half, the A functions' bytes outside ASCII in code page 65001, the double-byte code pages 932, 936, 949 and 950 (two bytes in one call and in two, the counts the A functions give, reads that end inside a character), and a row that does not wrap; #836, #837, #934; a scroll's clip rectangle, ScrollConsoleScreenBufferA's fill byte, a surrogate pair in two calls, WriteConsoleInputA's bytes by input code page; #935; `OEMFIT_ONLY=console-wide` runs that alone, `OEMFIT_ONLY=planes` the count of cells of every character of planes 2 and 3, `console-planes.txt`; its S, C, R, H, A, D, W, K and L lines are kept as `crates/otw-win32-core/src/win32/console/testdata/console-cells-windows.txt`, which `windows_console_measurements` replays, its N lines as `console-input-windows.txt` there, which `console_input_in_the_input_code_page` replays, its M lines (ReadConsoleInputA, PeekConsoleInputA, ReadConsoleA and ReadFile with room for part of a character's bytes, #951) as `console-input-cuts-windows.txt`, which `console_input_cut_short` replays; `OEMFIT_GROUPS=input_cuts` runs one group of the console lines alone); with code pages named (`oemfit.py OUT 932 936 949 950 1253`), `cpNNN.txt` of each, a double-byte one's every lead byte with every second byte too; `meta.txt` names the Windows build and the run (#781) | not kept: `scripts/gen-oem-bestfit.py --dir out/oemfit` generates `crates/otw-win32-core/src/win32/unicode/oem_bestfit.rs` from it, after checking the plain mappings against `oem.rs`; `scripts/gen-dbcs.py --dir out/oemfit --single 1253` generates `unicode/dbcs_tables.rs` (#934, #915), after checking every measured line against the tables |
| `compose.py` (Python, ctypes; no build) | `compose.txt`: which UTF-16 units WideCharToMultiByte's WC_COMPOSITECHECK takes for nonspacing marks, every pair of a base and a mark it composes (and the character, read back from 38 code pages), what each pair becomes in OTW's code pages, MultiByteToWideChar's MB_COMPOSITE decomposition of every character of those code pages, and single calls: chains of marks, the flags together, surrogates, buffers too small (#838; without MB_COMPOSITE and in the double-byte code pages too, and FoldStringW's MAP_PRECOMPOSED of each pair, #935) | `crates/otw-win32-core/src/win32/unicode/testdata/compose-windows.txt`; `scripts/gen-compose.py` generates `unicode/compose.rs` from it and unicode.org's UnicodeData.txt |
| `textanalyzer.cpp`, its `bidi834` part | AnalyzeBidi's explicit and resolved levels for 716 texts in both paragraph directions (#834): LRO, the isolates (matched, unmatched, holding the other direction), unmatched PDFs, embeddings to and past the depth limit, a bracket pair with every kind of text before, inside and after it (across embeddings, nested, crossing, 15 to 600 deep, the canonical equivalents), and 15 parts of a text given with a position, with what the source is asked | `crates/otw-win32-dwrite/src/win32/dwrite/testdata/analyzebidi-windows.txt` (condensed; replayed by the analyzer's tests) |
| `labels890.c`, built twice (comctl32 version 5; `/DLABELS_V6` with the manifest for version 6) | the labels the LABELS guest leaves out (#890), printed with each ink's columns and rows, "AVATAR To office" in `fonts/DejaVuSans.ttf` at 16: TabbedTextOutA/W and GetTabbedTextExtentA/W with seven sets of tab stops, statics (SS_SIMPLE with a prefix, SS_NOPREFIX, disabled), a rebar's bands and headers, the menu bar's and a popup's items (in the menu font and with DejaVu Sans as the menu font), list-mode and small-icon items with their rectangles and every cut of a label with "..."; a list-mode item in columns set to 84 to 112 pixels, a kerned and a plain text, with every cut of each as TextOutW and DrawTextW draw it and DrawTextW's DT_END_ELLIPSIS into 60 to 140 pixels (#921, the lines that start with "narrow") | inline, in the tests of `user::tab_offsets` (`ttfont/tests.rs`), `controls.rs` (SS_SIMPLE), `rebar.rs` and `comctl32.rs` (`list_mode_label`); the "narrow" lines of both versions in `crates/otw-win32-comctl/src/win32/testdata/labels921-windows.txt` |
| `hookmod.c` + `hookdll.c` (its hook DLL) | which module handles SetWindowsHookEx takes: each kind of hook for every thread, the calling thread and another one, with no module, the program's own EXE, a hook DLL, USER32, a DLL loaded as a data file and a handle that is no module's, the procedure in the EXE or in the DLL; which refusal comes first (no procedure, no such thread, no such module, no such kind) (#835) | inline, in `crates/otw-win32-core/src/win32/user.rs`'s `hook_refused` and its test |
| `taskdlg.c` | comctl32 version 6's BCM_GETIDEALSIZE of BS_MULTILINE buttons by the SIZE given, of split buttons, buttons with an image or an image list and command links, in DejaVu Sans 16 and 24 (#908); and task dialogs driven by their own messages and through their accessible objects (the expander and a link are no windows): the dialog's and its children's rectangles, styles and fonts, where its texts are, what its callback is told and what its messages answer (#906, #907) | the `ideal` lines: `crates/otw-win32-core/src/win32/testdata/button-ideal-windows.txt`; the dialogs: `crates/otw-win32-comctl/src/win32/testdata/taskdialog-windows.txt`. Round 959 (parts `9` and `W`): command links, notes, the shield and images of buttons (#959), SysLink alone and a task dialog's hyperlinks (#960), and how wide a task dialog is made (#961) | round 959's `r959 b` and `r959 ink` lines: `button-ideal-windows.txt`; its `r959 l` lines and dialogs 900 to 905: `taskdialog-windows.txt`; dialog 950 and the `r959 w` lines: `crates/otw-win32-comctl/src/win32/testdata/taskdialog-widths-windows.txt`. Round 991 (part `T`): the width of every height (#992), task dialogs too high for the work area, and Tab and Return through SysLinks in a plain dialog and a task dialog (#991) | the `r992 h` lines: `taskdialog-widths-windows.txt`; the `r991` lines: `taskdialog-windows.txt` |
| `taskdlg.c` part `X` (round 1010) | task dialogs too high for the work area: content with hyperlinks (a SysLink) scrolled in its panel and Tab through it, expanded information (TDF_EXPANDED_BY_DEFAULT) too high in the content's and the footer's area, and the series of panels 20 to 49 high (#1010) | `crates/otw-win32-comctl/src/win32/testdata/taskdialog1010-windows.txt` |
| `guests.py` | OTW's own guest programs from `binaries/guests` (WCTOMB, ARGV32, MIRROR, USP, HOOKS, LABELS), each in the folder and with the command line `guests.py` gives it, each with a time limit: exit code and output, to compare with what OTW's unit tests of the same checks hold (#781, #893). USP gets `fonts/DejaVuSans.ttf` and `fonts/Carlito-Regular.ttf` beside it and loads them (AddFontResourceExW), so its glyph numbers are the same fonts' on Windows and OTW (#829). `HOOKS.EXE inject` drives itself there (SendInput works on the runner's session): what a WH_KEYBOARD_LL hook, the window and GetKeyState/GetAsyncKeyState get for 61 KEYBDINPUTs (#840). LABELS and LABELS6 (the same program with a comctl32 version 6 manifest) get `fonts/DejaVuSans.ttf` too: which controls draw and measure their text as DrawText does, kerned, and which as TextOut (#866) | not kept: differences are filed as issues; the lines are in the tests of `crates/otw-win32-core/src/win32/inputhook.rs` and `llhook.rs`; LABELS' checks in `LABELS_CHECKS` of `crates/otw-win32-comctl/src/win32/comctl32.rs`'s tests and the tests that cite its run |
| `uspprobe.c` | Uniscribe and GDI's complex text, printed for a few fonts (Tahoma, Segoe UI, the System font, and OTW's DejaVu Sans, Carlito, Caladea and Liberation Sans loaded from `fonts/`): ScriptItemize(OpenType)'s items through bidi controls, ScriptShape/Place(OpenType) with tags and feature ranges, the SCRIPT_STATE flags, ScriptBreak of Thai, digit substitution, ScriptJustify and SSA_FIT, SSA_HOTKEY's edges and underline, the edges and hits inside clusters, kashida; TextOutW of bidi controls, ETO_RTLREADING/TA_RTLREADING/DT_RTLREADING of Latin text, ETO_PDY, DrawTextW's prefix underline and kerning, and GetCharacterPlacementW with each GCP_ flag, on a raster font too; ScriptJustify of made-up classes and advances (`sj` lines: thousands of them), a letter and its mark on a raster font, ScriptItemize with fNumericOverride drawn, and of letters with combining marks (`uspprobe.exe FONTS fourth` runs that round alone); ScriptShape with SCRIPT_STATE's fGcpClusters beside GetCharacterPlacementW, and more marks' items (`fifth`); the state each item carries, and every mark's items after a letter, a digit, a space and alone (`sixth`); the kashida rule's rounds (`seventh`, `eighth`: more `sj` lines, with fDiacritic and fZeroWidth in child processes, SSA_FIT and GCP_KASHIDA by every width, every Arabic letter's class in each form, ScriptTextOut's kashidas) (#829, #816, #817, #833, #853, #850, #852, #851, #849, #865, #869, #867, #868, #812, #889, #911, #912, #913) | inline, in the tests of `crates/otw-win32-dwrite/src/win32/usp10*` and `crates/otw-win32-core/src/win32/{lpk,misc}.rs`, each citing its run; the fifth and sixth rounds' lines in `crates/otw-win32-dwrite/src/win32/usp10/testdata/` (`marks-windows.txt`, `state-windows.txt`) and the ninth's (`tags911-windows.txt`, `circle913-windows.txt`, `joiners912-windows.txt`), replayed by `usp10/tests.rs`, `state_tests.rs` and `gdi_tests.rs`; the kashida rounds' lines in `crates/otw-win32-core/src/win32/testdata/{justify849,kashida833}-windows.txt` and `crates/otw-win32-dwrite/src/win32/usp10/testdata/letter849-windows.txt` |
| `sendmsg.c` | messages between threads: SendMessageTimeout's return value, last error, result and when it comes back, with each SMTO flag, to a thread that is idle, does not look for messages (in its loop, in a procedure, begun on the message), is not responding, leaves or destroys its window; what becomes of a message whose sender gave up; InSendMessage, InSendMessageEx and ReplyMessage inside each kind of message (SendMessage, SendMessageTimeout, SendNotifyMessage, SendMessageCallback, PostMessage; same thread, another thread, another process), before and after a reply, and in messages nested in a sent one (#846, #847) | `crates/otw-win32-core/src/win32/testdata/sendmsg-windows.txt`, compared line by line in `user/sendmsg_tests.rs` |
| `sendmsg.c` run as `sendmsg.exe process` | the same to a window of another process, more of it (#857): SendMessageTimeout's flags to a receiver that does not look, is not responding, has begun the message, sends back; the receiver's thread or whole process ending (a third process, `sendmsg.exe victim`) with the message begun or not; wParam, lParam and results wider than 32 bits with each way of sending; a window that is no more | `crates/otw-win32-core/src/win32/testdata/sendmsg-process-windows.txt` (compared in `user/sendmsg_tests.rs`) |
| `sendmsg.c` run as `sendmsg.exe process 513` | the "not responding" part of the same again, to a receiving process whose first thread has made a window that is shown and waited for a message (#871; the other numbers are the variants that did not matter, listed at `child2`) | `crates/otw-win32-core/src/win32/testdata/sendmsg-process-started-windows.txt` (compared in `user/sendmsg_tests.rs`) |
| `sendmsg.c` run as `sendmsg.exe process N` for 23 N | what ends a process's start, one thing at a time (#880): the receiving process does nothing, waits in GetMessage, shows a window without activating it, activates one (shown or hidden, of its first thread or another), or is asked 11 s to 36 s after it was made; and WaitForInputIdle on it | `crates/otw-win32-core/src/win32/testdata/sendmsg-process-starting-windows.txt` (each variant's first lines compared in `user/sendmsg_tests.rs`) |
| `sendmsg.c` run as `sendmsg.exe broadcast` | messages to HWND_BROADCAST and (HWND)-1 (#871), a registered message of its own, on a desktop of its own (`broadcast shared`: the desktop it was started on): which of 17 windows of two processes and four threads get it (shown or not, disabled, owned popup, tool window, child, message-only), how often, on which thread and as what (InSendMessageEx), for SendMessage, SendMessageTimeout, SendNotifyMessage, SendMessageCallback (its callbacks too) and PostMessage; return values and last errors; with a thread of either process not looking for messages, and not responding; and SendMessageTimeout to one window of a thread that is not responding, asked by each process about each kind of thread | `crates/otw-win32-core/src/win32/testdata/sendmsg-broadcast-windows.txt`, compared in `user/broadcast_tests.rs` |
| `threadend.c` | what becomes of a thread's windows when it ends (returns, ExitThread, TerminateThread; #856): which are still windows (its own top-level, child, owned and message-only ones; another thread's child and owned popup of its window; its child and owned popup of another thread's window), every WM_DESTROY, WM_NCDESTROY, WM_PARENTNOTIFY, activation, focus and capture message any procedure got and on which thread, what the calls naming such a window or thread answer, the hooks it set and those set for it, and the foreground, active, focus and capture windows afterwards; and what the calls that name a thread answer for one that ended, one that runs but made no USER call, and an id that never was (#873: EnumThreadWindows, GetGUIThreadInfo, PostThreadMessage, AttachThreadInput, GetKeyboardLayout, SetWindowsHookEx, GetThreadDesktop) | `crates/otw-win32-core/src/win32/testdata/threadend-windows.txt` (compared in `user/threadend_tests.rs`) |
| `blt863.c` | which source pixels BitBlt, StretchBlt and StretchDIBits put on each destination pixel: shrinking and growing every size from 1-12 to 1-16 in each SetStretchBltMode (the sources' pixels have one bit clear or set each, so a destination pixel names the pixels ANDed or ORed into it), extents of either sign, both axes, a source rectangle partly outside its bitmap, on mirrored and orientation-preserving DCs too; BitBlt with negative extents between mirrored and unmirrored DCs; a few HALFTONE colours (#863) | `crates/otw-win32-core/src/win32/testdata/blt863-windows.txt` (every fourth line or so), replayed line by line in `gdi/mirror/tests.rs` (`blt863`) |
| `frame883.c` | the frame's system metrics, AdjustWindowRectEx and the real client area of each kind of frame, the caption buttons' places and WM_NCHITTEST along the caption, a menu bar's item rectangles (#883); a list view's and a tree view's own scroll bars: the style bits, the client area, GetScrollInfo and GetScrollBarInfo as rows, columns and the size change (#881); the messages of a destroyed window's children, of a child shown or moved in a hidden window, and of an activation by SetActiveWindow, SetForegroundWindow, SetFocus, BringWindowToTop, SetWindowPos and a click (SendInput; #882) | `crates/otw-win32-core/src/win32/testdata/frame883-windows.txt` |
| `frame896.c` | the frame's metrics, AdjustWindowRectEx of 38 top-level and 10 child kinds of frame, each window's client area, DefWindowProc's WM_NCCALCSIZE, what of it DWM shows (DWMWA_EXTENDED_FRAME_BOUNDS), WM_NCHITTEST at every pixel and one round it, the screen's pixels across each edge over a backdrop, dialogs from templates, maximized windows (place, WM_GETMINMAXINFO, hit tests) and MDI children (#896) | `crates/otw-win32-core/src/win32/testdata/frame896-windows.txt` |
| `fontadv.c` | the widths GDI gives the fonts OTW ships, loaded from `fonts/` (AddFontResourceEx): for 17 faces and 46 LOGFONT heights (an em and a cell, 8 to 48), TEXTMETRIC and GetCharWidth32W of ASCII (U+00A0..U+017F too for three faces), two strings' GetTextExtentPoint32W, and whether GetCharWidthI, GetCharABCWidthsW, GetGlyphOutlineW, GetCharWidthFloatW and each lfQuality say the same (#888) | `crates/otw-win32-core/src/win32/ttfont/testdata/fontadv-windows.txt` (compared by `ttfont/advance_tests.rs`) |
| `crtlocale.c` run as `crtlocale.exe ucrtbase` and `crtlocale.exe msvcrt` | the C run-time's conversions in a `_locale_t` (#796), each DLL's functions looked up with GetProcAddress: which `_l` names it exports, which names `_create_locale` takes and what code page each makes, then `_mbstowcs_l`, `_mbstowcs_s_l`, `_wcstombs_l`, `_wcstombs_s_l`, `_mbtowc_l`, `_mblen_l`, `_wctomb_l`, `_wctomb_s_l`, `_mbstrlen_l`, `_mbstrnlen_l` and the printf family with a locale (`__stdio_common_v*printf`; MSVCRT's `_sprintf_l`, `_snwprintf_l` and their kin) in locales ".1250", ".1252", "C", ".UTF8", LC_NUMERIC and LC_CTYPE ones, NULL and `_get_current_locale`'s, while setlocale's is "C" and ".1250": return values, errno and the whole buffer | `crates/otw-win32-core/src/win32/ucrt/testdata/crtlocale-ucrtbase.txt` and `crtlocale-msvcrt.txt` (replayed line by line in `ucrt/locale_tests.rs`) |
| `crtlocale.c` run as `crtlocale.exe DLL streams PART` (PART: `basic`, `reads`, `u0` to `u12`, each a process of its own) and `crtlocale.exe DLL dbcs`, DLL `ucrtbase` or `msvcrt` | streams: a stream's and a descriptor's text mode (#942): what fputs, fputc, fwrite, fputwc and fputws write in "w", "wt", "wb" and "a", what fgets, fgetc, fread, fgetwc and ftell read of CR LF, lone CRs and Ctrl+Z, _open, _write and _read in text and binary, _setmode's answers, _set_fmode and _get_fmode, _O_U16TEXT, _O_U8TEXT and _O_WTEXT, and fopen's `ccs=` (the BOM written and read); dbcs: the double-byte locales ".932", ".936", ".949" and ".950" and ".1253"'s bytes that are no character in each conversion (#963), setlocale's names for them, fgetwc and fputwc in them | `crates/otw-win32-core/src/win32/ucrt/testdata/crtlocale-streams-ucrtbase.txt`, `crtlocale-streams-msvcrt.txt` (replayed in `ucrt/textmode_tests.rs`), `crtlocale-dbcs-ucrtbase.txt` and `crtlocale-dbcs-msvcrt.txt` (replayed in `ucrt/locale_tests.rs`) |
| `wrap897.c` | a menu bar too narrow for its items (#897): the items' rectangles, the client area and WM_NCHITTEST in windows of ten widths and four frames, a window too low for its rows, what AppendMenu, RemoveMenu, DrawMenuBar and SetMenu tell the window, the keys and the mouse across the rows, MF_MENUBREAK, MF_MENUBARBREAK and MF_HELP; a list view in list, icon and small-icon view (#898): the scroll bar styles, client area and GetScrollInfo item by item, every WM_HSCROLL / WM_VSCROLL code with the bar's nPos and nTrackPos before and after, a thumb dragged with SendInput, LVM_ENSUREVISIBLE, LVM_SCROLL, the wheel, a program's own SetScrollInfo, LVS_NOSCROLL; a tree view with a row wider than it (#899): the same for its horizontal bar, with TVS_NOHSCROLL, TVS_NOSCROLL, lines and full-row selection; a click into a WS_EX_NOACTIVATE window whose procedure is DefWindowProc, or answers WM_MOUSEACTIVATE with each of its four values (#895): every activation, focus, button and key message of the popup and its owner. Run as `wrap897.exe menu`, `lists`, `trees` and `activate` | `crates/otw-win32-core/src/win32/testdata/wrap897-windows.txt` (the four outputs one after the other) |
| `combo861.c` | a combo box's dropped list (#861): a press on the combo's button and its release (who has the capture, when the list is told 0x01AE), the press held and moved into the list, a program taking the capture, the pointer over the list, a press and a release on an item, a press outside (on the desktop, the program's window, the combo's button), F4, the arrows, Enter and Escape sent and as a message loop gives them, WM_GETDLGCODE, the list dropping on the edit's text, an empty list, how high the list drops for the height the combo was made with (CBS_NOINTEGRALHEIGHT too) and where at the foot of the screen, an owner-drawn combo's list style, WM_MEASUREITEM and WM_DRAWITEM, and LB_SETCARETINDEX of a single-selection list box | `crates/otw-win32-core/src/win32/testdata/combo861-drop-windows.txt` (Server 2022; Server 2025's lines are the same), replayed step by step in `controls/combo_tests.rs` |
| `trackbar916.c` | the trackbar, msctls_trackbar32 (#916): every TBM_ message's answer and the state after it, the thumb's and channel's rectangles for 19 styles and every height from 0 to 40, the keys in ten styles and extended styles, the wheel, presses at every pixel along and across, a held press, the thumb dragged pixel by pixel, buddies, the tooltip, NM_CUSTOMDRAW and pictures of the control; built twice, plain (comctl32 5) and with `/DTRACK_V6` (the version 6 manifest) | `crates/otw-win32-comctl/src/win32/testdata/trackbar916-windows.txt` (version 5) and `trackbar916v6-windows.txt` (version 6) |
| `track982.c` (and built with `/DTRACK_V6`) | the trackbar past trackbar916.c (#982): TBS_TOOLTIPS' tool (its flags and text) and every message and notification between the tooltip, the trackbar and its parent while the thumb is dragged (both subclassed), the parent writing its own TTN_GETDISPINFOW text; which NM_CUSTOMDRAW items a whole repaint announces after each of 40 changes (and whether the change invalidated the control); the wheel with TBS_NOTIFYBEFOREMOVE | `crates/otw-win32-comctl/src/win32/testdata/track982-windows.txt` and `track982v6-windows.txt` (replayed by the tests of `trackbar.rs`) |
| `track1004.c` (and built with `/DTRACK_V6`) | how the trackbar paints (#1004): the parent's messages during a paint with and without TBS_TRANSPARENTBKGND and the pixels it gets, the thumb in five states for seven styles, WM_PRINTCLIENT and WM_PAINT with a memory DC, and the tooltip's NM_CUSTOMDRAW as the trackbar and its parent get it | `crates/otw-win32-comctl/src/win32/testdata/track1004-windows.txt` and `track1004v6-windows.txt` (replayed by the tests of `trackbar.rs`) |
| `tabs917.c` | a tab control whose tabs do not fit in one row (#917): when its up-down comes and goes, its place, style, id and range, the tabs' rectangles after a click on its buttons (and what the control and its parent are told), TCM_SETCURSEL, the keys, a click on a tab it cuts off, TCM_SETCURFOCUS, WM_HSCROLL from the program, tabs deleted and the control resized while scrolled, TCM_HITTEST along the tabs; and the hit tests and places of #918: HDM_HITTEST along headers of eleven sets of widths, a tree view's label rectangles and TVM_HITTEST along its rows with eleven sets of styles and image lists of several sizes, TB_HITTEST over ten toolbars, tracking tooltips' windows, where a date picker's calendar drops (DTS_RIGHTALIGN, borders); all in an unmirrored and a WS_EX_LAYOUTRTL window | `crates/otw-win32-comctl/src/win32/testdata/tabs917-windows.txt` (replayed by the tests of `tabs.rs`, `header.rs`, `treeview.rs`, `commctrl.rs`, `datetime.rs` and `tooltips.rs` there) |
| `tabs968.c` (and built with `/DTABS_V6`) | a tab control's default tab sizes (#968): tabs labelled from 8 to 128 pixels wide in the default font, under TCM_SETMINTABWIDTH and TCM_SETPADDING (after and before the tabs), WM_SETFONT of six fonts, image lists of four sizes, TCS_BUTTONS, TCS_FLATBUTTONS, TCS_BOTTOM, TCS_FIXEDWIDTH and TCS_FORCELABELLEFT, with TCM_HITTEST along them (an image's TCHT_ONITEMICON, #969); TCM_SETMINTABWIDTH's answers; and a tracking balloon tooltip's size by its text, title and margin, TTM_ADJUSTRECT, put past the screen's bottom (#971) | `crates/otw-win32-comctl/src/win32/testdata/tabs968-windows.txt` and `tabs968v6-windows.txt` (replayed by the tests of `tabs.rs` and `tooltips.rs` there) |
| `tabs980.c` (and built with `/DTABS_V6`) | what tabs968.c left open: a tab control's tabs under TCM_SETPADDING (#980) sent after the tabs (alone, after TCM_SETMINTABWIDTH, then a tab inserted, a label changed, a resize, WM_SETFONT, an image list) and before them (twenty paddings, then WM_SETFONT of three fonts, with an image list, TCS_BUTTONS, TCS_FIXEDWIDTH and owner-drawn tabs), with TCM_HITTEST along them; and a tracking balloon tooltip's size (#981) by its lines, its font, a title with and without an icon and TTM_SETMARGIN, beside the text's DT_CALCRECT and the title's extent in bold, and in version 6 the TOOLTIP theme's parts' fonts and content margins | `crates/otw-win32-comctl/src/win32/testdata/tabs980-windows.txt` and `tabs980v6-windows.txt` (replayed by the tests of `tabs.rs` and `tooltips.rs` there) |
| `tips1003.c` (and built with `/DTIPS_V6`) | what a tooltip does that #981 and #985 left open: every DrawText, DrawTextEx, DrawThemeText(Ex) and GetThemeTextExtent comctl32 calls while it sizes and paints balloon and standard tips at fourteen TTM_SETMAXTIPWIDTHs (its import tables patched), with the words' widths (#1003); where a tip shows from the pointer under system cursors and made ones, with their hot spots and rows (#1009); a tree view's NM_CUSTOMDRAW for eleven sets of answers, items, selections and styles and a one-row repaint, with the labels' colours (#1007) | `crates/otw-win32-comctl/src/win32/testdata/tips1003-windows.txt` and `tips1003v6-windows.txt` (replayed by the tests of `tooltips.rs` and `treeview.rs`) |
| `draw1013.c` (and built with `/DDRAW_V6`) | NM_CUSTOMDRAW that #1013 and #1020 left open: a tooltip's NMTTCUSTOMDRAW to its tool's window for tracking and pointer tips, answered CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NEWFONT (a font and a colour put in the DC), CDRF_SKIPDEFAULT at measuring or drawing, with the DC's font and colours, the tip's size and the colours it is left in ("tip", #1013); what TVM_SETITEM of a tree view's texts, states, image, lParam and cChildren invalidates (GetUpdateRgn) and the NM_CUSTOMDRAW sent during it and in the paint after it, for seven sets of answers, with the labels' rectangles ("tree", #1020) | `crates/otw-win32-comctl/src/win32/testdata/draw1013-windows.txt` and `draw1013v6-windows.txt` (replayed by the tests of `tooltips.rs` and `treeview.rs`) |
| `tip1041.c` (and built with `/DTIP_V6` as `tip1041v6.exe`) | where a balloon tooltip draws its title and text and the rectangles its NM_CUSTOMDRAW tells its tool's window (#1041): tracked TTS_BALLOON tips with TTF_ABSOLUTE and without, at points in the middle, at the top and at the bottom of the screen (the stem at the top or the bottom), of one, two and four lines, with a title (no icon, TTI_INFO, TTI_INFO_LARGE), with TTM_SETMARGIN; the window's size and its region's first and last rows, CDDS_PREPAINT and CDDS_POSTPAINT, every DrawText comctl32 calls (its import tables patched, as `tips1003.c`), TTM_ADJUSTRECT | `crates/otw-win32-comctl/src/win32/testdata/tip1041-windows.txt` and `tip1041v6-windows.txt`, replayed by `tooltips::tests::a_balloon_places_its_title_and_text_as_windows` |
| `tree984.c` (and built with `/DTREE_V6`) | a TVS_CHECKBOXES tree view's check boxes (#984): when its own state image list is made, its images (pixels, size, count), the items' states after insertion, after a click on a box (posted and SendInput), the space bar, Enter and TVM_SETITEM, what the parent is told (NM_CLICK, NM_TVSTATEIMAGECHANGING, TVN_ITEMCHANGING and TVN_ITEMCHANGED, the selection's) and how its answers change it, TVM_HITTEST along the rows, row 0's pixels unchecked and checked, where the box lies in rows 16 to 40 high, TVS_CHECKBOXES added and taken off with SetWindowLong, a program's state list, and a tree without the style | `crates/otw-win32-comctl/src/win32/testdata/tree984-windows.txt` and `tree984v6-windows.txt` (replayed by the tests of `treeview.rs`) |
| `toast584.cpp` (`cl /EHsc toast584.cpp runtimeobject.lib shell32.lib`; run plain and as `toast584.exe aumid`) with `vtbl584.py` (the vtable order of the WinRT interfaces, from the SDK's C declarations) | WinRT toasts of an unpackaged program (#584): the IIDs of Windows.UI.Notifications' and Windows.Data.Xml.Dom's interfaces and delegates; what each factory and object answers and its runtime class name; `LoadXml` of good and bad XML and `GetXml`; `GetTemplateContent` of the eight legacy templates; `CreateToastNotifier()` with and without an explicit AppUserModelID, `...WithId` of an empty or null id; a notifier's `Setting`; `Show`, `Hide` (again, never shown) and the events they raise, on which thread; a tag too long; a toast of the same tag shown after another; an expired one; the history's methods with and without an id. Runs 50509517109, 50509656945, 50509897042 and 50510075904 (2026-12-19, Server 2025 and 2022, the same but for the 2022 SDK's lack of IToastActivatedEventArgs2; a workflow of its own on branch `ci-584`) | inline, in `crates/otw-win32-com/src/win32/toast/tests.rs` and `toast.rs`'s notes |
| `audio501.cpp` (`cl /nologo /EHsc audio501.cpp ole32.lib winmm.lib advapi32.lib user32.lib`; a workflow of its own installs VB-CABLE with `LABSN/sound-ci-helpers@v1`, which gives two render endpoints and one capture endpoint) | Where sound plays (#501): the endpoints in every state, the defaults by role, waveOut's devices; with an `IMMNotificationClient` registered, the callbacks (in order, on which thread) for `IPolicyConfig::SetDefaultEndpoint` of one role and of each, and for the default endpoint hidden and shown again (`SetEndpointVisibility`, the nearest to unplugging it); meanwhile a shared WASAPI client on the old default and a `waveOut` on `WAVE_MAPPER`. Runs 50550160182 (2026-12-19, Server 2025 and 2022, the same but for `OnPropertyValueChanged`'s keys). The runner has no audio device of its own (no endpoints; both defaults `E_NOTFOUND`). The callbacks come on a thread of Windows' own; setting eConsole moves eMultimedia too (console, then multimedia); when every role changes at once (hidden, shown): `OnDeviceStateChanged` first, then console, multimedia, communications; the client on the endpoint hidden answers `AUDCLNT_E_DEVICE_INVALIDATED` (also once shown again), one on the old default when only the default moved plays on (S_OK); `WAVE_MAPPER` plays on throughout; waveOut's device 0 is the default | `crates/otw-win32-audio/src/win32/audio/testdata/audio501-windows.txt` (Server 2025), replayed by `wasapi::tests::windows_order_and_answers_replayed` |
| `dom1014.cpp` (`cl /EHsc dom1014.cpp runtimeobject.lib`) with `vtbl1014.py` (as `vtbl584.py`, for the headers named: `windows.foundation.h`'s `IPropertyValue`) | Windows.Data.Xml.Dom's DOM as toast programs fill a template in (#1014): the IIDs of IXmlNode, IXmlElement, IXmlAttribute, IXmlText, IXmlCharacterData, IXmlNodeList, IXmlNamedNodeMap, IXmlNodeSelector and the `IVectorView`/`IIterable`/`IIterator` of IXmlNode; what each kind of node and collection answers to and its runtime class name; `GetTemplateContent` filled in as the C++ sample does (texts appended, the image's `src` through its attribute map), as the C# one does (`NodeValue` of a boxed string) and with `SetAttribute`, `GetXml` after each; a node's name, type and boxed value by kind; `Item`/`GetAt` past the end; a live node list; `AppendChild` of a moved, foreign or null node, `RemoveChild` of a non-child; `GetElementsByTagName` case and `*`; `SelectSingleNode`/`SelectNodes`. Runs 50516028656 (vtables of windows.data.xml.dom.h; the probe did not build) and 50516260284 (2026-12-19, Windows Server 2025, a workflow of its own on branch `ci-1014`) | inline, in `crates/otw-win32-com/src/win32/toast/tests.rs` and `toast/dom.rs`'s notes |
| `pic1015.cpp` (`cl /EHsc pic1015.cpp runtimeobject.lib shell32.lib ole32.lib propsys.lib user32.lib gdi32.lib`) | Pictures on WinRT toasts (#1015): a program that registers its AppUserModelID with a Start-menu shortcut shows one toast per `<image>` source (`file:///` URI, a full path, hero, a BMP, `hint-crop="circle"`, inline, a file not there, not a picture, a relative path, `ms-appx:`, `ms-appdata:`, `https:`, empty), counts its picture's red and blue pixels on the screen 2 s later, hides it and prints the events; the history afterwards. Runs 50516009463 and 50516224948 (2026-12-19, a workflow of its own on branch `ci-1015pic`). Only Server 2022 draws toasts on the runner's screen (2025 times each out at once, `Dismissed` 2): there the URI and the full path show the 64-pixel logo at 60, a circle smaller, a square hero its top half across the card, an inline picture whole at 200; every other source shows the toast without a picture, no `Failed` | inline, in `src/shell/notifications.rs`' tests and notes |
| `exp1016.cpp` (`cl /EHsc exp1016.cpp runtimeobject.lib shell32.lib ole32.lib propsys.lib`; registers its AppUserModelID with a Start-menu shortcut as `pic1015.cpp` does) with `vtbl1014.py` over `windows.ui.notifications.h` | A toast's `ExpirationTime` ahead and scheduled toasts (#1016): the events and the history's tags before and after the expiry (it leaves the history then, no event; `Hide` afterwards still S_OK with `Dismissed` ApplicationHidden); `CreateScheduledToastNotification` due ahead and in the past (`E_INVALIDARG`), its class name, `Id`; `AddToSchedule` twice (on the schedule twice), the schedule's count before and after the delivery, the history after it; `RemoveFromSchedule` (again: S_OK); the IIDs and vtables of the scheduled toast's interfaces, `IToastNotification4`, `IToastActivatedEventArgs2` and `INotificationData`. Run 50517790055 (2026-12-19, Server 2022 and 2025, the same; a workflow of its own on branch `ci-1016exp`) | inline, in `crates/otw-win32-com/src/win32/toast/tests.rs`, `src/shell/tests.rs` and `toast.rs`'s notes |
| `lvicon927.c` | a list view's icon views past wrap897.c (#918, #927), comctl32 version 5, the system font: large and small icons with no image list and with images of 16, 32 and 48 (LVM_GETITEMSPACING, each item's LVM_GETITEMRECT parts, the scroll bars, LVM_GETVIEWRECT, a line and a page of each bar, the wheel), LVM_SETICONSPACING with nine spacings before and after the items, labels wider than a cell (with LVS_NOLABELWRAP too), LVS_ALIGNLEFT item by item, a resize with and without LVS_AUTOARRANGE (an item added, one deleted, LVM_ARRANGE, report view and back), a list view's columns with LVM_SETCOLUMNWIDTH and LVS_NOSCROLL, and the list's codes after a program's own SetScrollInfo | `crates/otw-win32-comctl/src/win32/testdata/lvicon927-windows.txt` |
| `lv977.c` | a list view's icon views past lvicon927.c (#977, #975, #978), comctl32 version 5, the system font: when items added take their places (a batch, one at a time after LVM_GETITEMRECT, LVM_GETITEMCOUNT, LVM_GETVIEWRECT, LVM_GETORIGIN, UpdateWindow or the message loop), LVM_GETITEMPOSITION in each view by image list, LVM_SETITEMPOSITION and LVM_SETITEMPOSITION32 in six styles and LVM_ARRANGE after them, items added after one was moved, large icons' labels that break into lines at three spacings (focused and not, with LVS_NOLABELWRAP), and LVM_ENSUREVISIBLE | `crates/otw-win32-comctl/src/win32/testdata/lv977-windows.txt` |
| `bars985.c` | what the MIRROR guest's "leftovers" left unexplained (#985), comctl32 version 5: the font a toolbar, a status bar and a rebar have before WM_SETFONT and its metrics, TBSTYLE_LIST and other toolbars' TB_GETITEMRECT and TB_GETBUTTONSIZE without and with images and DEFAULT_GUI_FONT, status bars' heights and SB_GETRECT in several parents and fonts, RB_HITTEST along every row of rebars with and without grippers, labels, RBBS_CHILDEDGE and RBS_BANDBORDERS (and RB_GETBANDBORDERS, the children's places), the WM_MEASUREITEM owner-drawn list boxes send, SendInput's absolute moves | `crates/otw-win32-comctl/src/win32/testdata/bars985-windows.txt` (the rebar lines replayed in `rebar.rs`; the others in the tests of `commctrl.rs` and `crates/otw-win32-core/src/win32/controls.rs` that cite its run) |
| `bars1008.c` | what bars985.c left open (#1008), comctl32 version 5: a toolbar's TB_GETBUTTONSIZE as made, after TB_SETBITMAPSIZE (0 x 0, 1 x 1, 16 x 15, 16 x 16, 20 x 10, 20 x 30), after the standard small images (and their image list's size) and after labelled or unlabelled buttons, list and not; status bars' SB_GETRECT and style in parents with and without WS_THICKFRAME, CCS_TOP, CCS_NOPARENTALIGN, a parent made sizable afterwards | `crates/otw-win32-comctl/src/win32/testdata/bars1008-windows.txt` (replayed in the tests of `commctrl.rs` that cite its run) |
| `nc1018.c` (and built with `/DNC_V6`) | what DefWindowProc's WM_NCCALCSIZE leaves of a child window narrower or lower than its frame (#1018): thirteen styles (borders, edges, frames, captions, scroll bars, WS_EX_LEFTSCROLLBAR) 0 to 40 wide and high, GetClientRect, where the client area starts and WM_NCCALCSIZE (wParam 0); a toolbar's divider (#1027): toolbars with and without CCS_NODIVIDER, TBSTYLE_FLAT, TBSTYLE_LIST, WS_BORDER, CCS_BOTTOM and of a size given, the window, client area, a button and the screen's colours down it before and after TB_AUTOSIZE and CCS_NODIVIDER toggled; a toolbar's TB_GETBUTTONSIZE without labels (#1028): as made, after TB_SETBITMAPSIZE of several sizes, WM_SETFONT, TB_SETPADDING, TB_SETBUTTONSIZE, TB_SETBUTTONWIDTH, TB_SETSTYLE, TB_SETEXTENDEDSTYLE, TB_SETMAXTEXTROWS, TB_ADDSTRING and buttons with and without labels | `crates/otw-win32-core/src/win32/testdata/nc1018-windows.txt` (the nc rows), `crates/otw-win32-comctl/src/win32/testdata/nc1018-windows.txt` and `nc1018v6-windows.txt` (the toolbars) |
| `nc1038.c` | WS_EX_LEFTSCROLLBAR (#1038): child windows (WS_VSCROLL, with WS_HSCROLL, with a sizing frame, with WS_BORDER) and a top-level WS_OVERLAPPEDWINDOW with WS_EX_LEFTSCROLLBAR alone and with WS_EX_LAYOUTRTL, WS_EX_RIGHT, WS_EX_RTLREADING and WS_EX_CLIENTEDGE: the window, the client area and where it starts, WM_NCCALCSIZE, GetScrollBarInfo's bars, WM_NCHITTEST and the screen's colour across the window and at its bottom corners; the style set and taken with SetWindowLong; an EDIT and a LISTBOX in a WS_EX_LAYOUTRTL parent | `crates/otw-win32-core/src/win32/testdata/nc1038-windows.txt`, replayed by `user::frame_tests::ws_ex_leftscrollbar_puts_the_vertical_bar_at_the_left_as_on_windows` |
| `lv989.c` | a list view's icons left of or above 0 (#989), past lv977.c: LVM_GETORIGIN, the bars and LVM_GETVIEWRECT as LVM_SETITEMPOSITION32 puts an item at negative points and back (large and small icons, two sizes, LVS_NOLABELWRAP's wide label), LVM_ARRANGE with the origin left of 0 in views of four widths, and LVM_ARRANGE(LVA_SNAPTOGRID) of items moved off their cells (large icons, LVS_ALIGNLEFT, small icons, LVS_AUTOARRANGE) | `crates/otw-win32-comctl/src/win32/testdata/lv989-windows.txt` |
| `lv1058.c` (and built with `/DLV_V6` as `lv1058v6.exe`) | a small-icon list view as WinForms makes one (#1058): LVS_SMALLICON, LVS_AUTOARRANGE, LVS_SHAREIMAGELISTS, a 3D border, a 16 x 16 image list, three items, seven widths from 140 to 360, the system font and Segoe UI 9, with and without the Explorer theme (LVM_GETITEMSPACING, each item's LVM_GETITEMPOSITION and bounds); what Shift+End, Shift+Home, Shift+Down and Shift+Right (WM_KEYDOWN with SetKeyboardState) and a Shift+click (SendInput) select from the selection mark in rows of two and three | `crates/otw-win32-comctl/src/win32/testdata/lv1058-windows.txt` (version 5) and `lv1058v6-windows.txt` (version 6) |
| `lv1066.c` (and built with `/DLV_V6` as `lv1066v6.exe`) | version 6's small icons (#1066): LVS_SMALLICON lists with no images and images of 16 and 32, in the system font and Segoe UI 9, with and without the Explorer theme (LVM_GETITEMSPACING, LVM_GETVIEWRECT, each item's LVM_GETITEMPOSITION and its LVIR_BOUNDS, ICON, LABEL and SELECTBOUNDS); LVM_HITTEST across the first rows; a list too low for its items (SB_VERT, LVM_GETORIGIN, SB_LINEDOWN, LVM_SCROLL, LVM_ENSUREVISIBLE); no LVS_AUTOARRANGE with LVM_SETITEMPOSITION and LVM_ARRANGE; list and report views; round 2: the rows' pitch and bounds in fonts with cells of 12 to 32 and images of 0 to 48 | `crates/otw-win32-comctl/src/win32/testdata/lv1066-windows.txt` (version 5) and `lv1066v6-windows.txt` (version 6) |
| `lv1066.c` run as `lv1066v6.exe lv1087`, `lv1087b` and `lv1087c` (and `lv1066.exe lv1087` for version 5) | why a list's own font gives other small-icon rows than WM_SETFONT of the same font (#1087): the fonts a list could use (SYSTEM_FONT, DEFAULT_GUI_FONT, SPI_GETICONTITLELOGFONT, the message font, GetThemeFont and GetThemeSysFont of ListView) with their metrics; each view, with and without the Explorer theme and images of 16, as made and after WM_SETFONT of each of them and of none (WM_GETFONT, LVM_GETSTRINGWIDTH, LVM_GETITEMSPACING, item 0's bounds); then lists whose theme came or went after their rows were measured, before and after each of 34 messages (WM_SETFONT, LVM_SETIMAGELIST of each kind, style and view changes, extended styles, WM_THEMECHANGED, WM_SETTINGCHANGE of three kinds, sizing, items, paint). Runs 50595958751, 50596318848, 50596489553 and 50596666966 (2026-12-20, Server 2022 and 2025, a workflow of its own on branch `ci-1087lv`; the same but for text widths) | `crates/otw-win32-comctl/src/win32/testdata/lv1087v6-windows.txt` (Server 2025, run 50596666966), replayed by `comctl32::tests::small_icon_rows_are_measured_again_where_windows_measures_them` |
| `tree1037.c` (and built with `/DTREE_V6` as `tree1037v6.exe`) | when a tree view takes its horizontal scroll bar away (#1037): a 150 x 60 tree whose second label is made wider than it and then short again, then one of 25 more steps each in a tree of its own (another label, WM_SIZE, TVM_SETITEMHEIGHT, WM_SETFONT, TVM_SETINDENT, a collapse, an expand, an insert, deletes, TVM_SORTCHILDREN, TVM_ENSUREVISIBLE, TVM_SETIMAGELIST, a paint, TVM_SELECTITEM, scrolling, TVS_NOHSCROLL given and taken off), in the tree's own font and with the parent answering CDRF_NEWFONT with a 30-pixel Arial; a wide child collapsed away; a wide item added and deleted (the style's bars, the client area, SB_HORZ, the second label's rectangle) | `crates/otw-win32-comctl/src/win32/testdata/tree1037-windows.txt` (version 5) and `tree1037v6-windows.txt` (version 6) |
| `tb1040.c` (and built with `/DTB_V6` as `tb1040v6.exe`) | toolbar buttons' sizes (#1040): TB_SETPADDING (20 x 10, 0 x 0, 3 x 2, 7 x 6, -1 x -1) then TB_SETBITMAPSIZE, buttons with and without labels and the standard images, TB_SETBUTTONSIZE, WM_SETFONT; TB_SETIMAGELIST with lists of 24 and 16 and 0 before and after buttons, BTNS_AUTOSIZE or not; the standard images added after TB_SETBITMAPSIZE 20 x 10, 8 x 8, 32 x 32, 16 x 16; where the first row of buttons is in six styles (TB_GETBUTTONSIZE, TB_GETPADDING, TB_GETITEMRECT) | `crates/otw-win32-comctl/src/win32/testdata/tb1040-windows.txt` (version 5) and `tb1040v6-windows.txt` (version 6) |
| `track925.c` | the smallest and largest size of a window (#925): SM_CXMINTRACK and the like, the size after CreateWindowEx, SetWindowPos, MoveWindow, DeferWindowPos and SetWindowPlacement of 10 x 10 and 30000 x 30000 for 44 styles, and the messages (WM_GETMINMAXINFO, WM_WINDOWPOSCHANGING before and after DefWindowProc, HCBT_CREATEWND) under eight window procedures; MenuItemFromPoint over an open popup menu, a menu bar and menus that are not there (#922) | `crates/otw-win32-core/src/win32/testdata/track925-windows.txt` |
| `user940.c` (built twice: plain, and with `/DV6` for comctl32 6's manifest as `user940v6.exe`, run as `user940v6.exe combo`) | who is told the mouse capture moved (#940): SetCapture of another window, of the same one and of none, ReleaseCapture, a hidden or disabled window's capture, a popup menu, the keyboard and mouse move/size loops and scroll bars held (SendInput); a list box's caret in single- and multiple-selection lists and a combo's list (#939); how high a combo box's list drops for the height it was made with, CB_GETMINVISIBLE and CB_SETMINVISIBLE (#938), the list window's parent and owner, an owner-drawn combo's WM_MEASUREITEM, the wheel sent and typed to a closed and a dropped combo (#941); the styles CreateWindowEx and SetWindowLong add (#953); WM_GETMINMAXINFO in a sizing drag, the keyboard Size and maximizing with seven answers (#954) | `crates/otw-win32-core/src/win32/testdata/user940-windows.txt` and `user940-v6-windows.txt` (Server 2025) |
| `auth651.c` with `auth651i.c` (`cl auth651.c auth651i.c winhttp.lib wininet.lib ws2_32.lib advapi32.lib`; run plain and as `auth651.exe second`) | WinHTTP's and WinINet's NTLM, Negotiate and Digest against a server on its own thread that prints every request (#651): WinHttpQueryAuthSchemes of challenges in one header and in several; the messages of NTLM with WinHttpSetCredentials, with the USERNAME/PASSWORD options and with default credentials under each WINHTTP_OPTION_AUTOLOGON_POLICY to localhost, 127.0.0.1, the runner's address and its dotted name; Negotiate with no Kerberos; Digest of MD5, MD5-sess, SHA-256, `auth-int` and no `qop`; the scheme chosen among several; names without a domain and user principal names; a challenge without a timestamp; a proxy's 407 for http and CONNECT; WinINet's InternetConnect credentials and INTERNET_OPTION_USERNAME. Runs 50504222517 and 50504752242 (Server 2025, build 26100) | two rounds' messages in `crates/otw-win32-net/src/win32/inet/testdata/ntlm-windows.txt` (replayed by `inet/ntlm_tests.rs`); the Digest headers, the schemes and the policy's answers inline in `inet/digest.rs`, `inet/handshake_tests.rs` and `nt6/winhttp_requests/tests.rs` |
| `auth1005.cpp` with `auth1005h.c` (`cl /EHsc auth1005.cpp auth1005h.c winhttp.lib wininet.lib ws2_32.lib advapi32.lib urlmon.lib ole32.lib oleaut32.lib netapi32.lib user32.lib gdi32.lib uuid.lib`; run plain, as `auth1005.exe second` and `auth1005.exe third`) | WinINet's and WinHTTP's credentials for a 401 and a 407 (#1005, #1006): the zone of localhost, 127.0.0.1, the runner's address, its name and dotted name; the default-credential NTLM and Negotiate (SPNEGO) messages to a server and to a proxy, also from a child run as a local user with a known password (CreateProcessWithLogonW) to check the mechListMIC; a SPNEGO server answering with a raw CHALLENGE or without a MIC; INTERNET_OPTION_PROXY_USERNAME/PASSWORD on the session, connect and request handles; the per-process credential cache (each round in its own process); a request sent again after its 401/407; InternetErrorDlg's return values for each flag and status, and its dialog (the broker's window: UI Automation tree, rectangles, OK with typed credentials and Cancel). Runs 50510075663, 50510747951 and 50511136641 (Server 2025, build 26100) | the SPNEGO tokens in `crates/otw-win32-net/src/win32/inet/testdata/spnego-windows.txt` (replayed by `inet/spnego_tests.rs`); the rest inline in `inet/handshake_tests.rs`, `nt6/inet/credentials_tests.rs`, `nt6/inet/dialog_tests.rs` and `nt6/inet.rs`'s server tests |
| `auth1005.cpp` with `auth1005h.c` and `auth1021t.c` (`cl /EHsc auth1005.cpp auth1005h.c auth1021t.c winhttp.lib wininet.lib ws2_32.lib advapi32.lib urlmon.lib ole32.lib oleaut32.lib netapi32.lib user32.lib gdi32.lib uuid.lib secur32.lib crypt32.lib bcrypt.lib`; run as `auth1005.exe w86`, and `auth1005.exe w86 all` for the first run's rounds) | The follow-ups of #1005 (#1021, #1022, #1023, #1024), against the probe's server and an SChannel TLS server on loopback with self-signed and expired certificates made on the runner (`auth1021t.c`): InternetErrorDlg for every other error code, with and without flags, on a 200, after a failed TLS handshake and with a NULL request, Yes and Escape, each dialog's windows and controls (#1021); what the credential dialog's Remember check box leaves in the Credential Manager, whether it is checked at first, and what a later process sends and fills in (#1022); WinINet's CONNECT through a proxy whose 407s say Keep-Alive or not, and one that takes NTLM only on the connection it challenged (#1023); NTLM's MsvAvSingleHost and channel bindings over https, as a medium and an elevated user, and a server's right and wrong SPNEGO mechListMIC (#1024) | `crates/otw-win32-net/src/win32/inet/testdata/ntlm-https-windows.txt` and `spnego-mic-windows.txt` (runs 50516904481, 50518538358); the alerts in `crates/otw-win32-net/src/win32/nt6/inet/alert.rs`, the CONNECT in `inet/client.rs` and the Remember box in `nt6/inet/dialog.rs` |
| `smb479.c` (`cl smb479.c mpr.lib netapi32.lib advapi32.lib`) and `smb479.py` (`python smb479.py cmd PASSWORD`, `python smb479.py wire PASSWORD`), run by `smb479.yml` on a branch of its own | Network shares (#479): the workflow shares C:\smb479share as `\\localhost\smb479` to a throwaway local account `smb479u` (password `Smb479-Throwaway-Pw1!`). `smb479.c`: GetDriveType of UNC roots and mapped drives; WNetAddConnection2, WNetGetConnection (A and W, buffer sizes), WNetCancelConnection2 (open files, force) and their error codes; GetLogicalDrives; GetVolumeInformation and free space; GetFileAttributes(Ex), FindFirstFile, CreateFile, ReadFile, writes, renames, deletes, directories and the current directory over UNC and over a mapped drive. `smb479.py cmd`: CMD's pushd/popd to UNC paths (the drive letter taken) and `net use`, byte for byte with each ERRORLEVEL. `smb479.py wire`: a real SMB2 exchange with the runner's own server, from a minimal client written from [MS-SMB2], [MS-NLMP] and [MS-SPNG] with fixed random numbers (SMB 2.1 with HMAC-SHA256 signatures and 3.0.2 with AES-CMAC: negotiate, NTLM logon in SPNEGO, tree connects, create, query directory, query info, read, write, rename, delete, close; anonymous, guest and wrong-password logons), every message in hex and every server signature checked. Runs 50527269788 (no share: the account was not made), 50527426518 and 50527619026 (2026-12-19, Windows Server 2025 10.0.26100.34034, image win25-vs2026 20261213.340.1; the last one's output kept) | `crates/otw-win32-net/src/win32/smb/testdata/` |
| `cred1053.c` (`cl /nologo /W3 cred1053.c advapi32.lib crypt32.lib netapi32.lib`, built x86 and x64; run plain, and as `cred1053.exe names`) | The Credential Manager and DPAPI as programs see them (#1053): CREDENTIAL's and CREDENTIAL_ATTRIBUTE's layouts; CredGetSessionTypes; CredWrite/CredRead/CredEnumerate/CredDelete, W and A, with every field read back, a write over an entry in other case, CRED_PRESERVE_CREDENTIAL_BLOB, the error for each bad input and limit (types, persistences, flags, string lengths, the secret, attributes, a domain password's user, secret and target name, `names`: a dotted domain name's longest), what CredEnumerate's filter matches and its order; CryptProtectData/CryptUnprotectData with and without description and entropy, the blob's head and size, each byte changed, cut, empty, bad flags and pointers, CRYPTPROTECT_LOCAL_MACHINE, a prompt with UI forbidden; CryptProtectMemory's sizes and scopes; what a second process of the user and a process of another local user (CreateProcessWithLogonW) read of all that. Runs 50532726110, 50533706534 and 50533915774 (2026-12-19, Windows Server 2025 10.0.26100, a workflow of its own on branch `ci-1053cred`; 32- and 64-bit the same but for the layouts; changing the blob's flags at byte 40 makes CryptUnprotectData wait for ever, so the probe leaves it) | `crates/otw-win32-core/src/win32/security/testdata/cred1053-windows.txt`, replayed by `security::credman`'s, `security::dpapi`'s and `crates/otw-win32-crypto`'s `nt6::credman` and `nt6::dpapi` tests |
| `user940.c 994` (and `user940v6.exe 995`, the comctl32 6 build) | the move/size loop's messages (#994): WM_ENTERSIZEMOVE, WM_MOVING and WM_SIZING for each step of a caption, edge and corner drag, the keyboard's Move and Size and a cancelled drag, with SPI_GETDRAGFULLWINDOWS 0 and 1 and a window that changes the rectangles; the wheel typed while a window has the capture (#998); a child window of six styles maximized, its parent resized, restored and maximized again (#996); a drop-down combo's list window: parent, owner, ancestors, styles, EnumWindows, WindowFromPoint, closed and dropped (#995); a variable owner-drawn combo's and list box's item heights and rectangles (#997) | `crates/otw-win32-core/src/win32/testdata/user940-994-windows.txt` and `user940-995-v6-windows.txt` (Server 2025) |
| `fontink.c` | where GDI puts the ink of the same fonts (#904), loaded from `fonts/`: for 17 faces and 16 LOGFONT heights GetGlyphOutlineW(GGO_METRICS)'s origin and black box of ASCII in every lfQuality, GetCharABCWidthsW against them, the first and last inked column of TextOutW's and DrawTextW's two lines in each lfQuality, GGO_BITMAP's rows for three faces at three heights, and CLEARTYPE_NATURAL_QUALITY's widths at 46 heights (#903); run as `fontink.exe FONTS outlines` it prints, for every face and those heights, GGO_NATIVE's contours in 64ths of a pixel (lfQuality 3, and 4 where they differ: nowhere), GGO_BITMAP, GGO_GRAY4_BITMAP's and GGO_GRAY8_BITMAP's levels in lfQuality 4, and TextOutW's pixels of single characters. What it showed: the glyphs are drawn from the outline the font's instructions leave (the one the widths come from); without smoothing a pixel is on when its centre is in or on that outline, with the dropout rule SCANCTRL and SCANTYPE asked for (stubs: the H's stem ends between two columns stay empty; rule 0 for a font without programs), in a box of the pixels whose centres the outline's extent holds, cut off at the font's ascent and descent; with standard smoothing the same conversion runs four times as large (eight for GGO_GRAY8_BITMAP) on the outline fitted with GETINFO saying "smoothed" (Liberation Sans rounds its stems to quarter pixels then), a pixel's level being its parts that are on, and TextOutW darkens by about `1 - (1 - level/16)^(1/2.3)`; a font is smoothed only at the sizes its `gasp` table has GASP_DOGRAY for (Liberation Sans from 9 to 17 pixels per em is black and white in ANTIALIASED_QUALITY), while GASP_GRIDFIT changes nothing; the interpreter scales with halves rounded up, and a component's writes to the control values reach the components after it (Carlito's full stop). The default lfQuality there is ClearType, whose boxes and ink are wider (not drawn by OTW; in the raw output only). CLEARTYPE_NATURAL_QUALITY's widths (#903) are the design widths scaled to 64ths of a pixel and rounded up from 30 64ths by a font with instructions, from 32 by one without (Selawik), at a whole number of pixels per em also where the other qualities measure Selawik's cell heights at a fraction of one: all 74290 but DejaVu Sans' X at 24 pixels, 17 for its 16.44 | `crates/otw-win32-core/src/win32/ttfont/testdata/fontnatural-windows.txt` (the `n` lines, an `n = w` written out from `fontadv-windows.txt`), compared by `ttfont/advance_tests.rs`; `crates/otw-win32-core/src/win32/ttfont/testdata/fontink-windows.txt` (the boxes without smoothing and with standard smoothing, the lines' ink in both, the bitmaps: `scripts/windows-oracle/fontink.c`'s output through the filter described in `ttfont/ink_tests.rs`) and `fontoutline-windows.txt` (the outlines and the smoothed levels of three faces at three heights), compared by `ttfont/ink_tests.rs` |
| `dwgdi.cpp` | the advances DirectWrite's GDI-compatible measuring gives the same fonts (#905): IDWriteFontFace::GetGdiCompatibleGlyphMetrics of ASCII for 17 font files at 31 sizes (whole, 10.5, 12.4, 12.5, 12.6, and 1.25, 1.5 and 2 pixels per DIP), GDI_CLASSIC and GDI_NATURAL, with GetGdiCompatibleMetrics and, at 16, the side bearings. What it showed: GDI_CLASSIC's advance is GDI's width (the one the font's instructions leave, `fontadv.c`) at the whole number of pixels per em nearest the size (12.5: 13), given back in design units of that whole size (so not whole pixels at a size that is not whole): all 50065 values; GDI_NATURAL's is GDI's CLEARTYPE_NATURAL_QUALITY width the same way (`fontink.c`'s `n` lines; all but Selawik's, a font without instructions, where 130 differ) | `crates/otw-win32-dwrite/src/win32/dwrite/testdata/dwgdi-windows.txt` (the `font`, `size` and `c` lines), compared by `dwrite::tests::gdi_classic_advances_are_windows` |
| `edit884.c` | where an edit control puts its characters (#884): EM_POSFROMCHAR, EM_CHARFROMPOS along the line, GetCaretPos with the selection at each place and the selection's highlighted columns, for single-line (with and without WS_BORDER, ES_CENTER, ES_RIGHT, 90 wide), and multiline edits in DejaVu Sans at 16, 11 and 24 with five texts (kerned, unkerned, ligatures, a combining mark), beside GetTextExtentPoint32W, DT_CALCRECT and ScriptStringCPtoX of the same text. What it showed: the edit's places are Uniscribe's (ScriptStringCPtoX's trailing edge of the character before, from the formatting rectangle's left: "AVATAR To office" 0 10 20 30 38 ... 119 where the extents are 0 11 22 33 42 ... 127), a ligature's characters each a share of it, a combining mark with no place of its own; EM_CHARFROMPOS is ScriptStringXtoCP's; ES_CENTER and ES_RIGHT place the kerned width; the highlight runs from the first character's leading edge to the last one's trailing edge and a pixel on; a single-line edit's caret stays 3 inside the rectangle's right edge; "Ty." is 2 narrower in the edit and by DT_CALCRECT than by ScriptStringAnalyse (#964); the 90 wide edit scrolls its caret to two thirds of the rectangle (#965). Its `ink` and `drawn` lines caught the border and say nothing | `crates/otw-win32-dwrite/src/win32/usp10/testdata/edit884-windows.txt` (all but the `ext`, `calc`, `ssak`, `ink` and `drawn` lines), replayed by `usp10::gdi_tests::an_edits_text_is_placed_as_uniscribe_places_it` |
| `text964.c` | what DrawText and an edit control do with a line that plain ScriptStringAnalyse does not (#964), and how a single-line edit scrolls sideways and a multiline one wraps (#965), DejaVu Sans at 16: ScriptItemize's items of 33 short texts with punctuation after letters, with no SCRIPT_CONTROL and with fMergeNeutralItems, ScriptStringCPtoX after ScriptStringAnalyse with 21 sets of flags and SCRIPT_CONTROL bits, DT_CALCRECT, GetCharacterPlacementW(GCP_USEKERNING) and an edit's places of the same; single-line edits 24 to 200 wide (with and without a border, ES_RIGHT, ES_CENTER) with the selection moved along with EM_SETSEL each way and to and fro: where the text starts and the caret; multiline edits 40 to 319 wide: their lines. What it showed: without SCRIPT_CONTROL a full stop or other punctuation after a letter is an item of its own ("Ty." `[0 Latin] [2]`) and is not kerned to it; DrawText's and the edit's lines are ScriptStringAnalyse's with fMergeNeutralItems, which makes a left-to-right line one item ("Ty." 19 wide, 21 without; U+2019 stays apart either way, #983), and no other flag or bit changes it; a single-line edit scrolls a caret past its rectangle's right edge to three quarters of the rectangle's width from the client area's left and one past its left edge to a quarter, never further than the text's end at the right edge; a multiline edit wraps by the kerned widths | `crates/otw-win32-dwrite/src/win32/usp10/testdata/text964-windows.txt`, replayed by `usp10::gdi_tests::drawtext_shapes_its_line_with_neutrals_merged`, `a_single_line_edit_scrolls_sideways_as_windows_does_*` (five parts) and `a_multiline_edit_wraps_its_kerned_lines_as_windows_does` |
| `margin987.c` | when a narrow single-line edit keeps its TrueType font's margins (#986): edits 2 to 90 wide with no border, WS_BORDER and WS_EX_CLIENTEDGE, in DejaVu Sans, Arial, Courier New, Consolas, Georgia, Tahoma, Segoe UI, Times New Roman and Verdana at 11, 13, 16, 20, 24 and 32 pixels, given the font by WM_SETFONT, then EC_USEFONTINFO, and EC_USEFONTINFO after being made narrow: the client area, EM_GETRECT and EM_GETMARGINS at each width, with each font's GetCharWidthInfo, tmAveCharWidth and the width of a-z and A-Z. What it showed: the margins come where the room between the borders is at least the two margins and twice the average character width (the width of a-z and A-Z over 52, rounded; not "'**'", which only Arial at 16 matched), and in a control whose client area is empty; narrower, a control keeps the margins it had. All 43254 places agree with that rule. EM_GETRECT (#1000): the border's inset and the margins in from the client area's sides where the client area is wider than the two margins, else the client area inside the inset alone (left past right where the margins fit but the inset leaves less: WS_BORDER 7 wide, margins 3 and 3, 5 to 2); a client area of nothing keeps the width the edit last had (296 shrunk from 300, 80 made 4 wide with WS_EX_CLIENTEDGE) | `crates/otw-win32-core/src/win32/testdata/margin987-windows.txt`, replayed by `controls::tests::a_narrow_edit_keeps_its_fonts_margins_as_on_windows` and `a_narrow_edits_formatting_rectangle_is_windows` |
| `caps1032.c` (`line`, `blit`) | `line` (#1032): the pixels of single lines drawn with pens 2 to 6 wide (CreatePen, and ExtCreatePen with round, square and flat caps) in eight directions, in MM_TEXT and in mappings that scale a 1-wide pen, each beside WidenPath + FillPath of the same line and the outline WidenPath made, in pixels and in sixteenths (GetPath through a 16 to 1 mapping); `blit` (#1035): where PatBlt, BitBlt, StretchBlt, MaskBlt, PlgBlt, TransparentBlt, AlphaBlend, StretchDIBits, SetDIBitsToDevice and OffsetClipRgn land in MM_ANISOTROPIC mappings of different, fractional and flipped scales on the destination, the source or both, and which source pixels they take | `crates/otw-win32-core/src/win32/testdata/caps1032-blit-windows.txt` (`blit`) and `caps1032-line-windows.txt` (`line`, all of it), replayed by `gdi::scaled::tests` and `gdipen::fixed::tests::all_measured_wide_lines_are_windows_outline_and_pixels` |
| `caps1032.c` round `caps1081` (`nib1081`, `world1081`) | `nib1081` (#1081): the outline WidenPath makes (GetPath in sixteenths) of a round-capped line right and down from 100,100 with CreatePen 41 to 300 wide, with a pen of 16 under world scales of R/128 for R = 40 to 330 (radii of R sixteenths), under ten anisotropic ones, and with flat caps every seventh R; Ellipse of boxes 1 to 80 pixels round 100,100 under a 1/16 world transform, its Béziers and FlattenPath's points; `world1081` (#1079): WidenPath of the `caps1032b` world round's polyline and line with pens 1 to 3 under its 11 world transforms, and the pixels of one-pixel lines (nine lines and a polyline) under world scales 1, 0.75, 1.25 and 1.5 moved by fractions of 0 to 15/16 | `crates/otw-win32-core/src/win32/testdata/caps1081-nib-windows.txt` (all), replayed by `gdipen::fixed::tests` (`round_caps_of_any_radius_are_windows`, `flat_caps_of_fractional_widths`, `flatten_path_of_an_ellipse_is_windows`); `caps1081-world-windows.txt` (all), replayed by `gdipen::fixed::tests::one_pixel_lines_between_fractional_points` and `world_round_outlines_are_windows` |
| `caps1032.c` round `caps1032b` (`nib`, `join`, `world`, `frame`, `plg`, `fan`) | `nib` (#1032): the outline WidenPath makes (GetPath in sixteenths) of a line from 100,100 in four directions with CreatePen 1 to 40 wide in MM_TEXT, 1 to 6 wide in eleven mappings and six world transforms; `join`: Polyline corners of 14 turns with pens 2 to 8 wide (CreatePen, and ExtCreatePen with flat caps and mitre, bevel and round joins, square caps and mitre), and Polygon, Rectangle, Ellipse and RoundRect with them and PS_INSIDEFRAME, each drawn beside FillPath of WidenPath; `fan`: the outline of lines in 81 directions (40,k and k,40) with flat, square and round caps 1 to 12, 16, 20 and 40 wide, and in two anisotropic mappings; `world` (#1036): rectangles, ellipses and FillRect with the null pen, and pens 0 to 3, under 11 scaling world transforms and 6 mappings; `frame` (#1039): the screen's sizes and the header (bounds, frame, device, millimetres, micrometres) of enhanced metafiles recorded without a frame, of 11 rectangles and 100 more, drawn as a rectangle and as pixels; `plg` (#1045): which source pixels PlgBlt, TransparentBlt and StretchBlt take in seven mappings (flips and fractional scales) for sources 3 to 8 wide onto 1 to 24 | `crates/otw-win32-core/src/win32/testdata/caps1032b-join-windows.txt` (`join`: the Polyline, Polygon and diamond outlines), `caps1032b-fan-windows.txt` (`fan` in MM_TEXT: every flat cap, square caps every fourth direction, round caps every eighth, one line each), replayed by `gdipen::fixed::tests`; `caps1032b-frame-windows.txt` (`frame`), replayed by `emfdc::tests::a_frameless_metafiles_header_is_windows`; `caps1032b-world-windows.txt` (`world`: the `rect` and `fillrect` lines and the `pen` grids), replayed by `gdi::scaled::world_tests`; `caps1032b-plg-windows.txt` (`plg`), replayed by `gdi::scaled::tests::plg_blits_take_windows_source_pixels` and its two siblings (`transparent_`, `stretch_`) |
| `ac575-winget.ps1` (`-Round upgrade`, `inuse`, `byhand`; PowerShell, no build) | (#575) what winget 1.11 leaves for a portable package and what `winget upgrade` changes: for jq (a single portable exe) and ripgrep (a zip with a nested portable), the uninstall key's values, the files of the package folder (with hashes), the Links folder's links and their targets, the user's PATH, after installing the second-newest version, after `winget upgrade` and after `winget uninstall`; the upgrade while the old version runs, and whether a running exe and its folder can be renamed or deleted; ripgrep updated by hand as the App Center does it (new archive unpacked over the folder, winget's `.db` left, link repointed, `DisplayVersion` set) and what `winget list`, `upgrade` and `uninstall` then do. What it showed (run 50526863101 and 50527113118, Windows Server 2025): see `apps/app-center/src/portable.rs`'s module comment; a running program blocks winget's upgrade ("Access is denied" deleting it) and nothing changes, though Windows lets a running exe and its folder be renamed; after the update by hand winget lists the new version and offers no upgrade, but refuses to uninstall ("it has been modified") until `--force` | not kept (winget's output); pinned by `portable::tests` and `installed_programs`' `a_winget_portable_entry_tells_its_folder_and_kind` |
| `probe999.c` | `probe999.exe crt DLL` (ucrtbase or msvcrt, looked up with GetProcAddress): a stream's buffer (#999): files of 10000 bytes with a Ctrl+Z at 100, 4095, 4096, 5000 or 9000 read with fgetc in r, rb and r+, ftell and the descriptor's position at five places, at the end and after fseek(0, SEEK_CUR); fread of 5000 and 3000; what reaches the disk as fputc fills a stream, with setvbuf's sizes and modes, setbuf, fseek, _flushall and fflush(NULL); a child process's buffered stream and stdout after exit, _exit, ExitProcess, TerminateProcess, FreeLibrary, ExitThread and a return from main. `probe999.exe outline` (#1011): the move/size loop with SPI_GETDRAGFULLWINDOWS 0, the screen's pixels at each WM_MOVING and WM_SIZING. What it showed (both run-times the same, but for the UCRT's invalid-parameter handler): a stream on a file buffers 4096 bytes as the program gave them and writes them, translated by the descriptor's mode then, when it is full and another byte comes, at fflush, fclose, fseek, setvbuf, _flushall and fflush(NULL), and at exit, _exit and ExitProcess (not TerminateProcess); setvbuf's size is rounded down to an even one, under 2 is EINVAL; a fill reads 4096 raw bytes (512 first after fseek of a stream for reading alone); a Ctrl+Z ends a fill's text and the descriptor's reads until it is positioned, which ftell does, so the next fill goes on past it; ftell works the fill's raw size out from the file's end, else takes it to be the buffer's (512 for a fill of 512 or less), wrong after a Ctrl+Z as Windows is. The outline is the window's edge as shown, four wide, every pixel XORed with white, drawn first after the step whose rectangle differs from the window's, moved at each change and gone before WM_CAPTURECHANGED | `crates/otw-win32-core/src/win32/testdata/probe999-outline-windows.txt` (the `outline` output through the filter its header describes), replayed by `user::movesize_tests::the_outline_moves_with_each_step_as_on_windows`; `crates/otw-win32-core/src/win32/ucrt/testdata/probe999-crt-ucrtbase.txt` and `probe999-crt-msvcrt.txt`, replayed by `ucrt::streambuf_tests` |
| `probe999.c` round 1019 (`probe999.exe std1019 DLL`) | the standard streams' buffers (#1019): child processes whose stdout or stderr is a file, a pipe or a console of their own, with no setvbuf, `_IONBF`, `_IOFBF` 100 and `_IOLBF` 100: `_isatty`, and how much had reached the target after fputc, fputs, an fwrite of 5000, a WriteFile on the same handle, fflush; stdin on a file and a pipe of 5000 bytes, where the handle is after fgetc and fgets; a stream on a file and stdout after FreeLibrary of the run-time and TerminateProcess, ExitThread of the first thread with a worker ending last, a worker's ExitThread before TerminateProcess, and before ExitProcess. What it showed (run 50516063300, Windows Server 2025 and 2022 the same): stdout on a file or a pipe has the run-time's 4096 bytes, stderr none in the UCRT but its full buffer in MSVCRT, the console gets each call's text (`_isatty` 64; 0 for a file or a pipe); setvbuf's buffer holds on all of them, the console too; stdin on a file or a pipe fills 4096 bytes (2 with `_IONBF`); the last thread's ExitThread writes the buffers, a worker's does not; FreeLibrary writes them only when the DLL goes (MSVCRT loaded by the probe alone: written; ucrtbase.dll stays loaded: not) | `crates/otw-win32-core/src/win32/ucrt/testdata/probe1019-std-ucrtbase.txt` and `probe1019-std-msvcrt.txt`, replayed by `ucrt::streambuf_tests` |
| `items979.c` | ScriptItemize's items of "a", each BMP character but the surrogates, "b" with no SCRIPT_CONTROL and with fMergeNeutralItems (`q979` lines: Windows' script 88, the symbols, general punctuation to dingbats, is an item of its own either way, #983), and of a variation selector or U+0301 after tabs, line ends, C0 controls, LRM, RLM, ALM, the paragraph separator and the embedding codes at paragraph levels 0 and 1 (`vs979` lines, #988) | `crates/otw-win32-dwrite/src/win32/usp10/testdata/vs988-windows.txt` (the `vs979` lines) and `symbol983-windows.txt` (the `q979` lines with script 88), replayed by `usp10::tests::a_selector_after_a_control_character_is_itemized_as_on_windows` and `symbols_are_items_of_their_own_with_neutrals_merged_too` |
| `items979.c m1002` and `items979.c e1002` | (#1002) ScriptItemize of every three of 16 characters (letters, digits, punctuation, a space, U+00A9, U+2019, alef, beh, U+0661, U+0301) with no SCRIPT_CONTROL, with fMergeNeutralItems and no SCRIPT_STATE, and with both (`m1002` lines); SCRIPT_PROPERTIES of scripts 0, 5, 23, 88, 93 and 195 and ScriptItemizeOpenType's items and tags of "a", an emoji, an unassigned code point, an invisible operator or a Latin-1 symbol, "b" (`e1002` lines) | `crates/otw-win32-dwrite/src/win32/usp10/testdata/merge1002-windows.txt` (the `m1002` lines) and `items1002-windows.txt` (`q979` lines of U+0020 to U+02FF, U+2000 to U+2BFF and every BMP character of scripts 0, 23 and 195), replayed by `usp10::tests::neutral_items_merge_and_marks_as_on_windows` (all three columns of every line since #1012) and `items_between_letters_are_windows_plain_and_merged` |
| `circle1002.py` with `uspprobe.c` round `r1002` | (#949) Tahoma, Arial, Segoe UI, DejaVu Sans and Liberation Sans each with one thing changed (no GSUB, GPOS, GDEF, kern or DSIG; no U+25CC; no `hebr` or `DFLT` script in GSUB or GPOS; the Hebrew code page bits on or off; the Hebrew points' GDEF classes 0, 1 or 3; another vendor; the ligatures that start with U+25CC taken out, or one of the circle and each point into the point added to `hebr` `ccmp`) and renamed, shaped as `fonts945` shapes the Windows fonts; the fonts' tables, OS/2 fields, scripts and point classes as `info1002` lines | not kept (Microsoft fonts' data); the rule is pinned by `usp10::opentype_tests::a_hebrew_point_is_put_on_a_circle_the_fonts_gsub_may_take_out` |
| `uspprobe.c` rounds `sj1002`, `sj1002b`, `sj1002c` | (#943) ScriptJustify (iDx 89 or 34, iMinKashida 1 or 7) with two diacritics before a KASHIDA, SEEN or SEEN_M glyph and another word's point right before them, whose taker is the first diacritic too: every class of the point, the diacritics and the letter, the glyphs before, and words after the letter with and without a point; each line in a child process as `sj945` | `crates/otw-win32-core/src/win32/testdata/justify1002-windows.txt` (the 8274 lines in which two points share a taker), replayed by `lpk::tests::two_points_with_one_taker_are_windows` |
| `tthint966.py` (Python with fontTools, ctypes; no build) | the TrueType interpreter's arithmetic (#966): a font it builds, one glyph per probe whose program measures one thing (GETINFO's answers; SPVTL, SFVTL, SDPVTL and SPVFS's vectors; GC and MD along slanted vectors; MSIRP, SHPIX, MDRP, MIRP and ALIGNRP along a slanted freedom vector; IUP and IP at sizes where a unit is not a whole 64th; SHP, SHC and SHZ by a reference point's move; the halves of each rounding; ALIGNPTS, ISECT, twilight points, MIAP and the super roundings), and GGO_NATIVE's points of each. What it showed: a unit vector from two points is rounded to the nearest 2.14 and SPVFS's is taken as given; a projection rounds each product on its own, halves up; a move along a freedom vector divides by its product with the projection vector, x biased by half the product before a cut-off division, y to the nearest, SHP's to the nearest; where that product is one (SFVTPV, an axis on itself, a product under 1/16 made one) the distance is multiplied instead; IUP interpolates in font units with one rounded division; ALIGNPTS gives the first point the half rounded down; GETINFO's version is 42. A fourth round (#1034) rounds 72 distances in one glyph for each period and phase of S45ROUND, 50 for each threshold of it and of SROUND and 40 for the reserved period of both, and crosses lines whose crossing is known with ISECT: the phase and the threshold are whole 64ths, parts of the period's nearest whole 64th with halves up; S45ROUND's period is 0x2D47 of 2.14 pixels kept to 256ths of a 64th (its half cut off) and the result goes to the nearest 64th; the reserved period is 999, 64ths masked as a power of two would be for SROUND and 256ths of a 64th for S45ROUND; a distance of zero is not brought back to the phase; ISECT puts the point in the middle of the four (cut off) only for parallel lines, crosses nearly parallel ones, and loses a 64th or two in ways not found. A fifth round (#1034, `round_1034b`: `I` and `T`) crosses lines along one number at a time and makes twilight points along other freedom vectors: a twilight point MIAP, MIRP or MSIRP makes goes along the projection vector whatever the freedom vector, MIRP's cut-in holds between the zones, ISECT's parallel lines are those where A's direction crossed with B's 2.14 unit vector (each product to the nearest 64th) is nothing, and then the point goes to the middle of the two lines' middles (each halved rounding down); the crossing is exact for B steep enough (slopes k/148 through 37 units) and loses up to 10 64ths for a short A, its error turning with A's direction and length but not with where B's ends are. A sixth and a seventh round (#1034, `round_1034c`: `J`, 4272 crossings, sixteen to a glyph, with one line along an axis and one number swept: A's length, B's slope, both, A from the origin each way, B along an axis; `round_1034d`: `K`, 1128 crossings to check the rule read from `J`: random lines short, long and far, B at 45 degrees, nearly parallel, tiny, and lines of no length) gave ISECT's routine whole, 0 of 5835 crossings off: with e from A's start to B's start, B along x (or of no length) meets an upright A (or one of no length) at (A's x, B's y) and otherwise N = -e.y, D = -dA.y; B along y meets an A along x at (B's x, A's y) and otherwise N = e.x, D = dA.x; a B wider than tall has N = round(e.x dB.y / dB.x) - e.y and D = round(dA.x dB.y / dB.x) - dA.y, a taller one N = e.x - round(e.y dB.x / dB.y) and D = dA.x - round(dA.y dB.x / dB.y); the point is A's start + round(dA N / D), each division in one step to the nearest, halves away from zero; D = 0 is the parallel case (the middle of the lines' middles), which replaces the fifth round's test by B's unit vector | `crates/otw-win32-core/src/win32/tthint/testdata/tthint966-windows.txt`, replayed by `tthint::windows_tests` |
| `selawik966.py` (Python, ctypes; no build) | `fonts/selawk.ttf`, a font without instructions, at the heights where OTW's boxes were a pixel off (cells of 16 and 20, ems of 24, 10, 12 and 9) in lfQuality 3 and 4: TEXTMETRIC, GGO_METRICS, GGO_NATIVE and GGO_BITMAP of U+0021..U+007E (#966). What it showed: the outline is drawn at the em rounded to a whole pixel (12 for the cell of 16, whose widths are at 12.03), each point to the nearest 64th, halves up, a composite's components each scaled on their own before their transform and offset (a mirrored `)` is not `(`'s points mirrored and then rounded); lfQuality 4 gives the same outlines | `crates/otw-win32-core/src/win32/ttfont/testdata/selawik966-windows.txt` (the `font`, `m`, `b` lines and lfQuality 3's `o` lines in 64ths), compared by `ttfont/ink_tests.rs` |
| `ttscan1033.py` (Python with fontTools, ctypes; no build; `ttscan1033-data.json`: the outlines OTW fits of six glyphs of the shipped fonts whose pixels differed, and 48 curves passing near a centre) | the TrueType scan conversion (#1033): four fonts it builds at 32 pixels per em, a font unit a 64th of a pixel, whose 2601 glyphs each put one thing on or beside a pixel centre (an edge, a corner or a flat stretch each way round, a curve through a centre at its middle and its quarters, curves a hair from one, the point between two control points, strokes between two centres under each dropout rule, the stub rules, two dropouts in one column, shipped glyphs moved by a 64th), and GGO_BITMAP's and GGO_GRAY2/4/8_BITMAP's rows of each. What it showed: a crossing that goes up starts ink at the first centre at or after it and one that goes down ends it at the last centre at or before it, so a contour with its ink on its left loses the centres on its edges; a flat stretch on a scan line counts where the contour turns right into and out of it; the point between two control points is their middle with the half rounded up, taken after the scaling for the levels; a curve is cut at its extremes into whole 64ths (each new point so far along from the one before, to the nearest) and followed exactly between; a centre exactly on a curve is on the chord's side; the smart rules take the middle of the two crossings as whole 64ths (a line's to the nearest); the columns' dropouts go from the top down and a dropout is skipped when its other pixel is on; the levels are the same conversion with the same dropout rule 2, 4 or 8 times as large; a glyph's own SCANCTRL and SCANTYPE are honoured, SCANTYPE 2, 3, 6 and 7 are no dropout control, and a font without programs gets rule 0. Not settled here: the whole 64th the smart rules take a curve's crossing for (the `e-amp` probes; `scan1033.py` below) | `crates/otw-win32-core/src/win32/ttscan/testdata/ttscan1033-windows.txt` (each probe's effective rule, contours, bitmap and 17 levels on one line; the 5 and 65 levels and the raw output are not kept), replayed by `ttscan::windows_tests` |
| `scan1033.py` (Python with fontTools, ctypes; no build; uses `ttscan1033.py`'s fonts and output format) | the two glyphs `ttscan1033.py` left (#1033), 3854 made-up glyphs. `s-` (767): a sliver between a curve and a flat edge that passes between two centres of a column (or a row), the flat edge moved a 64th at a time, for ten curves, either edge, either sweep: where the pixel the smart dropout turns on changes gives the whole 64th the rasteriser takes the curve's crossing for. What it showed: not the crossing rounded, but where halving the curve in whole 64ths ends: the new point is `(p + 2 q + r + 1) >> 2`, the new control points `(p + q) >> 1` and `(q + r) >> 1`, the half the scan line is in is kept, until a new point is on the scan line; the same for either edge, either sweep and wherever the curve is (Carlito's & at 13 pixels: curves crossing at 94.67 and 35.65 are taken for 94 and 34). `q-` (615): a curve exactly through a centre at 19 fractions of the way along, bending either way, on each side, both directions; `h-` (2472): curves up to 20 parts in 64516 of a 64th either side of a centre. What they showed, not settled: at a half, a quarter, three eighths and their mirrors the centre is on the chord's side, as kept; elsewhere Windows has the curve a hair to the outside of its bend in 400 of 480 `q-` probes (not at 5/12 and 7/12, and half of those at 1/6, 5/6, 3/7 and 4/7) and in 2387 of 2472 `h-` probes, whichever side the curve really passes, so its crossing is off by more than 0.0003 of a 64th there; the outcome changes with the curve's slope at the same place along it, so it is rounding inside the rasteriser, and no arithmetic tried reproduces it (below) | `crates/otw-win32-core/src/win32/ttscan/testdata/scan1033-windows.txt` (as `ttscan1033-windows.txt`; the `h-` probes' bitmaps alone), replayed by `ttscan::windows_tests::the_second_round_is_windows`, which holds how many `q-` and `h-` probes differ |
| `theme552.c` | the light and dark themes as programs see them (#552): the values under `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` (names, types, data), what a Unicode and an ANSI top-level window get after a program writes `AppsUseLightTheme` and `SystemUsesLightTheme` and when `WM_SETTINGCHANGE` "ImmersiveColorSet" is broadcast with SendMessageTimeoutW, SendMessageTimeoutA and SendNotifyMessageW, and uxtheme's ShouldAppsUseDarkMode (ordinal 132) before and after | `crates/otw-win32-core/src/win32/testdata/theme552-windows.txt` (Server 2022), replayed by `theme::tests::the_values_and_the_message_are_windows` |
| `uspprobe.c` round `sj1012` (`uspprobe.exe FONTS sj1012`) | (#943) ScriptJustify with no kashida used (iMinKashida 0 or 200) of 6000 random lines in which a diacritic with a blank's (even lines, no characters) or a character's class (odd lines), one or two before a KASHIDA, SEEN or SEEN_M, takes that letter's kashida; iDx 1 to 400; each line in a child process as `sj945` | `crates/otw-win32-core/src/win32/testdata/justify1012-windows.txt` (all 6000, and `sj60` lines 1006, 1908 and 2369), replayed by `lpk::tests::a_lost_diacritic_past_the_limit_is_windows` |
| `theme488.c` (`cl /nologo /W3 theme488.c uxtheme.lib user32.lib gdi32.lib advapi32.lib dwmapi.lib`) | the visual style as programs measure it (#488): which classes OpenThemeData opens, and for each part IsThemePartDefined has, GetThemePartSize (TS_MIN, TS_TRUE, TS_DRAW in 100x40), GetThemeMargins (sizing, content), GetThemeFont, the text, fill, border and glyph colours, TMT_BORDERSIZE and TMT_BGTYPE by state; uxtheme's dark mode ordinals (#1029: which exist, by name or not, SetPreferredAppMode's answers, ShouldAppsUseDarkMode, ShouldSystemUseDarkMode and IsDarkModeAllowedForApp for each app mode and value, AllowDarkModeForWindow and IsDarkModeAllowedForWindow on windows, NULL, the desktop and a destroyed window in each app mode); DwmGetColorizationColor, the DWM and accent values and WM_DWMCOLORIZATIONCOLORCHANGED's parameters (#1030). Runs 50517951040 and 50518402270 (2026-12-19, Server 2022 10.0.20348 and Server 2025 10.0.26100, a workflow of its own on branch `ci-488`; Server 2025 sends no WM_SETTINGCHANGE on the writes and keeps ShouldAppsUseDarkMode's answer until RefreshImmersiveColorPolicyState) | `crates/otw-win32-core/src/win32/testdata/theme488-windows.txt` (Server 2022) and `theme488-windows2025.txt`, replayed by `uxtheme::tests` and `theme::tests::the_colorization_colour_follows_the_settings_change`; `theme488-metrics.py` makes `uxtheme/metrics.rs` (the parts' sizes, margins and fonts) from the first |
| `theme488b.c` (`cl /nologo /W3 theme488b.c uxtheme.lib user32.lib gdi32.lib dwmapi.lib`, run once per part: `theme488b.exe settheme`, `buffered`, `textex`, `subapps`, `hc`, `props`) | the rest of the visual style (#1046, #488, #1047, #1051): SetWindowTheme's answer and the messages a window and its child get for each kind of call; BeginBufferedPaint/EndBufferedPaint on a DIB target (the buffer's DC, origin, bitmap, first contents, what End copies, clipping, the paint bits, clear, alpha); DrawThemeTextEx's options (the ink, its box and alpha); every property id GetThemeString/Filename/Position/Rect/IntList/Bitmap/Stream and GetThemeSysString/SysInt answer; for sub-application names x classes whether the parts (sizes, margins, fonts, colours, and the colours a drawn part shows) differ from the base class's; IsThemeActive, IsAppThemed, OpenThemeData, GetThemeSysColor and the messages with high contrast on and off | `crates/otw-win32-core/src/win32/testdata/theme488b-*-windows.txt` (Server 2022; the `subapps` of Server 2025 too), replayed by `uxtheme::tests` |
| `theme1080.c` (`cl /nologo /W3 theme1080.c uxtheme.lib user32.lib gdi32.lib`, and with `/DV6 /Fetheme1080m.exe` for comctl32 6 in the manifest) | the visual style for a program whose manifest names no comctl32 6, as LibreOffice's soffice.bin (#1080): IsThemeActive (1), IsAppThemed (0 before any window), GetThemeAppProperties (3); OpenThemeData with and without a window for 21 class lists (all open, `NoSuchClass` not), GetThemeColor's answers through them (many properties fail with E_PROP_ID_UNSUPPORTED, the COLORREF left as it was); GetThemeColor with a NULL handle (E_HANDLE, untouched); GetCurrentThemeName. The same with comctl32 6. Runs 50545333779 and 50545726470 (2026-12-19, Server 2022 and 2025, a workflow of its own on branch `ci-1080spin`; the same but for DarkMode_Explorer::Button's checked text on 2025) | `crates/otw-win32-core/src/win32/testdata/theme1080-windows.txt` (Server 2022), replayed by `uxtheme::tests::a_program_without_comctl32_6_still_opens_theme_data` |
| `theme1080b.c` (`cl /nologo /W3 theme1080b.c uxtheme.lib user32.lib gdi32.lib`, and with `/DV6`) | SetWindowTheme on a shown top-level window of a program without comctl32 6 (#1080): IsAppThemed before (0) and after (1) its first window; for a sub-application, the same again, `CFD`, NULL and empty names the messages it gets: WM_THEMECHANGED (-1, 0x80000001), WM_WINDOWPOSCHANGING, WM_NCCALCSIZE, WM_NCPAINT, WM_ERASEBKGND, WM_WINDOWPOSCHANGED and no WM_SIZE, nothing posted after (no WM_PAINT); empty names WM_THEMECHANGED alone. The same with comctl32 6. Run 50548238963 (2026-12-19, Server 2022 and 2025, branch `ci-1080spin`) | inline, in `user::tests::a_frame_change_that_leaves_the_client_area_sends_no_size_and_no_paint` |
| `theme1082.c` (`cl /nologo /W3 theme1082.c uxtheme.lib user32.lib gdi32.lib`, and `/DV6 /Fetheme1082m.exe`, `/Fetheme1082w.exe ... /link /SUBSYSTEM:WINDOWS /ENTRY:mainCRTStartup`, both; run as `theme1082.exe run EXE`, which starts EXE once per mode) | What makes IsAppThemed 1 (#1082), each step in a fresh process: nothing (not time: 400 ms asked every ms, or first asked after 300 ms, stays 0), PeekMessage, GetDC(NULL), RegisterClass, GetThemeAppProperties, SetThemeAppProperties(3) and LoadLibrary(comctl32) (all 0 after); IsThemeActive (also on another thread), IsCompositionActive, DwmIsCompositionEnabled, OpenThemeData(NULL) and the first window (message-only, hidden, popup, STATIC, on another thread; 1 already in its WM_NCCREATE) (all 1 after, and it stays: the window destroyed, SetThemeAppProperties(0)); SetThemeAppProperties(0) before the first window keeps it 0 through the window and a later SetThemeAppProperties(3), (1), (2). The same with and without comctl32 6, console and GUI. Rounds 1 and 2 printed IsThemeActive in the same printf: MSVC evaluates the arguments right to left, so IsThemeActive itself flipped the later lines (and theme1080b's "after a window"); round 3 asks IsAppThemed alone. Runs 50555706298, 50555901655 and 50556098035 (2026-12-20, Server 2022 and 2025, the same; a workflow of its own on branch `ci-1082`) | `crates/otw-win32-core/src/win32/testdata/theme1082-windows.txt` (round 3, Server 2022), replayed by `uxtheme::tests::is_app_themed_says_whether_the_theme_is_loaded_as_on_windows` |
| `spin1080.c` (`cl /nologo /W3 spin1080.c uxtheme.lib user32.lib gdi32.lib comctl32.lib`) | an up-down's arrows in the visual style (#1080's wave, the themed up-down of #488): SPIN's SPNP_UP, DOWN, UPHORZ, DOWNHORZ in each state drawn into 16 x 11 and 17 x 12, every pixel; a themed msctls_updown32 beside an edit through WM_PRINTCLIENT, enabled and disabled. Server 2022: solid triangles of nine pixels, black in normal, hot and pressed, #6D6D6D disabled; Server 2025: the same triangles in #1A1A1A, smoothed. Run 50544012917 (2026-12-19, branch `ci-1080spin`) | `crates/otw-win32-core/src/win32/testdata/spin1080-windows.txt` (Server 2022), replayed by `uxtheme::draw::tests::an_up_downs_arrows_are_windows_triangles` |
| `access553.c` | the accessibility settings as programs see them (#553): SystemParametersInfo's SPI_GET/SETHIGHCONTRAST, SPI_GET/SETSTICKYKEYS, SPI_GET/SETCLIENTAREAANIMATION and SPI_GET/SETMESSAGEDURATION (defaults, a wrong cbSize or uiParam, a NULL buffer), what a Unicode and an ANSI top-level window get when each is set with SPIF_UPDATEINIFILE \| SPIF_SENDCHANGE, the values under `HKCU\Control Panel\Accessibility` (and its `HighContrast`, `StickyKeys`) and `Control Panel\Desktop` `UserPreferencesMask` before and after, an unsaved set and a program's write of `MessageDuration` alone, GetSysColor with high contrast on, `TextScaleFactor` written alone, and keys typed with SendInput while sticky keys are on | `crates/otw-win32-core/src/win32/testdata/access553-windows.txt` (Server 2022), replayed by `access::tests` |
| `oleaut624.c` | oleaut32 on the paths a script host, an event sink, a library importing another and an old automation server take (#624), on libraries it makes with ICreateTypeLib2: CreateDispTypeInfo's description through DispGetIDsOfNames and DispInvoke (named and positional arguments, counts, kinds) and its GetTypeComp; ITypeComp::Bind and BindType of a library and a pure dispinterface, with LHashValOfNameSys' hash and with 0; ITypeInfo::Invoke, DispInvoke and CreateStdDispatch's Invoke of a pure dispinterface's member; GetRefTypeInfo of an imported type with its library registered, unregistered and deleted; DispGetParam. What it showed: a pure dispinterface's member is DISP_E_MEMBERNOTFOUND and the object is asked nothing (Wine calls its IDispatch); fewer arguments than the parameters that are not optional, or more than all, is DISP_E_BADPARAMCOUNT before any named DISPID is looked at; CreateDispTypeInfo's coclass and interface have no ITypeComp (E_NOTIMPL); Bind's mismatch is TYPE_E_TYPEMISMATCH 0x80028CA0 and the hash may be 0; an import whose library is not registered is TYPE_E_CANTLOADLIBRARY even with its file there; DispGetParam takes a named argument before a positional one. 32- and 64-bit the same but for cbSizeVft | `crates/otw-win32-core/src/win32/nt6/testdata/oleaut624-windows.txt` (64-bit), pinned by `nt6::typecomp::tests` (`a_script_host_binds_names_and_invokes_with_named_arguments`, `create_disp_type_info_answers_dispatch_calls_as_windows_does`, `disp_get_param_finds_named_then_positional_arguments_and_converts_them`, `a_registered_library_importing_another_finds_its_types_there`, `an_event_sink_is_advised_on_the_controls_connection_point_and_fired_with_invoke`) and `nt6::typeinfo::tests::invoke_of_a_pure_dispinterface_finds_no_member_and_asks_the_object_nothing` |
| `clip658.c` | a metafile picture on the clipboard (#658): a 32 x 24 picture recorded into a metafile DC (its own MM_ANISOTROPIC window, a PatBlt, a rectangle with no outline, a line, a StretchDIBits) put there as CF_METAFILEPICT with HIMETRIC extents and with none, and drawn into an enhanced metafile with a frame and without one put there as CF_ENHMETAFILE: the formats listed and available, GetClipboardData's METAFILEPICT (mode, extents, handle) and enhanced metafile (frame, records), each played into a 64 x 48 DIB section at other sizes as an OLE container draws it (the pixels), and OleGetClipboard's data object: EnumFormatEtc's media, QueryGetData and GetData for each format in each medium; text and a DIB for the same questions. What it showed: either metafile format makes the other and nothing else (no DIB, bitmap or palette); the METAFILEPICT given comes back as it is, its metafile the same handle; the one made of an enhanced metafile is MM_ANISOTROPIC with the frame's size as its extents and GetWinMetaFileBits' metafile; the enhanced metafile made of a METAFILEPICT has the extents as its frame and the metafile in a GDICOMMENT_WINDOWS_METAFILE; OLE lists a METAFILEPICT as TYMED_MFPICT and an enhanced metafile as TYMED_ENHMF and gives them only in those (DV_E_TYMED else), while QueryGetData looks at the format only (S_OK for any medium, DV_E_CLIPFORMAT for a format not there, where GetData says DV_E_FORMATETC); memory formats are listed as TYMED_HGLOBAL with TYMED_ISTREAM. x86 and x64 the same but the METAFILEPICT's size (16, 24) | `crates/otw-win32-core/src/win32/testdata/clip658-windows.txt` (x64), replayed by `clipboard::tests::a_metafile_picture_on_the_clipboard_is_read_back_as_given_and_draws_at_any_size`, `a_metafile_picture_without_extents_still_draws_where_it_is_asked_to`, `wordpads_paste_reads_the_picture_through_ole_as_a_metafilepict`, `an_enhanced_metafile_on_the_clipboard_is_also_a_metafilepict_of_its_frame`, `query_get_data_asks_only_for_the_format_not_the_medium` and `a_recorded_picture_played_with_no_mapping_draws_at_its_window_size`, and `gdi::tests::a_logical_point_maps_to_the_nearest_pixel` (its pixels also showed that LPtoDP rounds to the nearest pixel, that StretchDIBits' height scales by y, #1035, and where OTW still differs: a 2-pixel pen's start, #1032, and PlayEnhMetaFile at twice the size, #1036) |
| `doh526.ps1` with `doh526.c` (`cl /nologo /W3 doh526.c iphlpapi.lib ole32.lib`; workflow `doh526.yml`, rounds `netsh`, `lookups`, `cards`) | DNS over HTTPS (#526): the shipped DohWellKnownServers list; what `netsh dns add/set/delete/show encryption` and `add/show global` print, exit with and write (each command's registry change); lookups through Resolve-DnsName and GetHostAddresses with the adapter's server at 1.1.1.1 and each switch (upgrade, fallback, a template of another name, a 404 path, `{?dns}`, the global switch), whether TCP 443 was used and how long it took; what SetInterfaceDnsSettings writes for each DohFlags and how lookups follow it. Runs 50550111322, 50551535611 and 50552651920 (Server 2025, build 26100; Server 2022's lookups round does not finish) | `crates/otw-win32-core/src/win32/netcfg/doh/testdata/doh526-windows.txt` (replayed by `netcfg/doh/netsh_tests.rs` and `netcfg/doh/tests.rs`) |
| `susp642.c` (`cl /nologo /W3 susp642.c`) | SuspendThread, ResumeThread, GetThreadContext and SetThreadContext on threads of the program itself (#642): suspend counts to MAXIMUM_SUSPEND_COUNT and past it, ResumeThread at the limit and of a thread not suspended, a spinning thread's context read twice while suspended, which fields GetThreadContext writes for each ContextFlags part, SetThreadContext with CONTEXT_INTEGER, no parts and CONTEXT_CONTROL (moved to another function, which then runs), both on a running thread, a thread that ended, bad handles, an event and the process pseudo handle, a thread created suspended, one suspending itself, one suspended in a wait on an auto-reset event, TerminateThread of a suspended thread, two threads suspending one at once | `crates/otw-win32-core/src/win32/testdata/susp642-windows.txt` (Server 2025 x64 whole, x86's differences), replayed by `nt6::minidump::tests` and `sync::tests` |
| `crypt431.c`, `oid431.c`, `ini431.c` (32-bit; workflow `crypt431.yml`) | what IE5's CryptoAPI DLLs ask of CRYPT32 (#431): CryptFindOIDInfo by OID, name, ALG_ID (each group) and signature key, CryptEnumOIDInfo's groups, CertOIDToAlgId and CertAlgIdToOID; the LRU cache's callbacks in order (which entry a full cache lets go, what a flush with flag 4 and a free with flags 0 tell), I_CryptGetDefaultCryptProv by ALG_ID; OID function sets (the same handle per name, which encodings and OIDs find an installed function, `#n`), CryptGetDefaultOIDDllList's sizes and ERROR_MORE_DATA, CryptEnumOIDFunction's values, CryptSIPRetrieveSubjectGuid of a PE, a cabinet, MZ alone, a Java class and text, CryptSIPLoad; and WritePrivateProfileSection with lines without `=` (written as given, not keys). Runs 50564645323, 50564722802 and 50565164113 (Server 2022 and 2025, the same answers) | inline, in the tests of `crates/otw-win32-crypto/src/win32/crypt32_oid.rs`, `crypt32_oidfunc_tests.rs`, `crypt32_private_tests.rs` (`the_cache_does_what_windows_did`) and `crates/otw-win32-core/src/win32/profile.rs` (`a_written_section_keeps_its_lines_as_given`) |
| `crypt431.c`, `oid431.c`, `ini431.c`, `adv431.c` (32-bit; workflow `crypt431.yml`, one program a run) | what IE5's CryptoAPI DLLs ask of CRYPT32 (#431): CryptFindOIDInfo by OID, name, ALG_ID (each group) and signature key, CryptEnumOIDInfo's groups, CertOIDToAlgId and CertAlgIdToOID; the LRU cache's callbacks in order (which entry a full cache lets go, what a flush with flag 4 and a free with flags 0 tell), I_CryptGetDefaultCryptProv by ALG_ID; OID function sets (the same handle per name, which encodings and OIDs find an installed function, `#n`), CryptGetDefaultOIDDllList's sizes and ERROR_MORE_DATA, CryptEnumOIDFunction's values, CryptSIPRetrieveSubjectGuid of a PE, a cabinet, MZ alone, a Java class and text, CryptSIPLoad; WritePrivateProfileSection with lines without `=` (written as given, not keys); ADVPACK's CustomDestination of a registry value ending in `;`, `\;` or `\` (cut off; a `;` inside kept), of a folder that is not there (flags 1 and 5: the default; 0x10: the value). Runs 50564645323, 50564722802, 50565164113 and 50566569985 (Server 2022 and 2025, the same answers) | inline, in the tests of `crates/otw-win32-crypto/src/win32/crypt32_oid.rs`, `crypt32_oidfunc_tests.rs`, `crypt32_private_tests.rs` (`the_cache_does_what_windows_did`) and `crates/otw-win32-core/src/win32/profile.rs` (`a_written_section_keeps_its_lines_as_given`), `crates/otw-win32-msi/src/win32/inf.rs` (`copy_lists_their_destinations_and_command_sections`) |
| `lock1110.c` (`cl /nologo /W3 lock1110.c advapi32.lib`; a workflow of its own on branch `ci-1110`) | byte-range locks and the names of a file (#1110): an exclusive and a shared lock on bytes 0-15 taken through `C:\Lock1110Dir\LockTargetFile1110.data`, then LockFile, ReadFile and WriteFile in the range and beside it through the same path, another case, the 8.3 name, `\\?\`, a SUBST drive, a hard link, a relative path and a file of the same name in another folder, from a second handle of the process and from a second process; a rename of the open, locked file; a duplicate of the locking handle closed or used to unlock; a process that ends holding a lock; a handle duplicated into another process. What it showed: every name of the file, the hard link included, meets the lock, from either process (LockFile, ReadFile and WriteFile in the range: ERROR_LOCK_VIOLATION 33; beside it free), and the same name in another folder does not; an exclusive lock keeps every other handle from reading and writing the range, a shared one from writing it, its own handle too; the lock goes with the file through a rename and a new file under the old name is free; a lock belongs to the open file and process, not the handle: a duplicate in the same process may unlock it, and closing the locking handle while a duplicate is open keeps it; in another process a duplicated handle is not the owner (its reads and writes 33, UnlockFile 158), its own locks go when it closes the handle or ends, and the lock of the process that duplicated it stays; a process that ends gives up its locks. Runs 50596300561 (2026-12-20, Server 2025 10.0.26100 and Server 2022 10.0.20348, the same output) | `crates/otw-win32-core/src/win32/testdata/lock1110-windows.txt` (Server 2025), replayed by `locks::tests::a_lock_meets_every_name_of_its_file_as_on_windows` (all but the hard link), `a_locked_files_rename_takes_its_locks_along_as_on_windows` and `a_process_that_ends_gives_up_its_locks_as_on_windows`; not yet in OTW: hard links, ReadFile and WriteFile in a locked range, a lock owned by the open file rather than the handle |

Runs 50471923468 (2026-12-19, Windows Server 2025 and 2022, branch
`ci-904`; the same on both but one pixel of DejaVu Sans' `v` at 16) and
50474580775 (Server 2025, `fontink.exe FONTS outlines`): #904, with
`dwgdi.cpp` (#905), the natural widths (#903) and `edit884.c` (#884) in
the first.

Runs 50497184524 and 50496470681 (2026-12-19, Windows Server 2025 and 2022,
a trimmed copy of this workflow on branch `ci-964`): `text964.c` (#964,
#965), and `fontink.exe FONTS cleartype` with `dwgdi.exe FONTS boxes`
(#966, #967: GGO_NATIVE in CLEARTYPE_QUALITY is lfQuality 3's for all
846 outlines; DirectWrite's GDI-compatible side bearings at every size,
in sixths of a pixel across). Server 2025's `box` lines are kept in
`crates/otw-win32-dwrite/src/win32/dwrite/testdata/dwgdi-boxes-windows.txt`
and replayed by `dwrite::tests::gdi_boxes_are_windows` (#967): across,
the unfitted outline at the whole em in 64ths, from the first sixth
whose middle is at or right of its left edge to one past the last
whose middle is at or left of its right edge; down, GDI's black-and-white
rows from the typographic ascent, and a descent of what ascent and
descent together round to less the ascent (16.16 scale rounded, each
product cut down to a 64th). Fonts that fit x (DejaVu, Liberation) are
fitted across by a ClearType rule OTW does not have.

Runs 50512136039 and 50512458710 (2026-12-19, Windows Server 2025
10.0.26100, a trimmed copy of this workflow on branch `ci-658`, built
with `cl clip658.c user32.lib gdi32.lib ole32.lib` for x64 and x86):
`clip658.c` (#658); the second added section 6.

Run 50504227192 (2026-12-19, a trimmed copy of this workflow on branch
`ci-987`): `margin987.c` (#986) on Windows Server 2025 10.0.26100 and
Server 2022 10.0.20348 (the same output), and `crtlocale.c` built for x86
(`ilammy/msvc-dev-cmd` with `arch: x86`) run as `crtlocale.exe DLL streams
PART` for `msvcrt` and `ucrtbase`, the parts as for #942 (#987): every
line but the export list the same as x64's, so
`crtlocale-streams-msvcrt.txt` is replayed for 32-bit MSVCRT.DLL as well.

Runs 50509416699, 50512456700, 50513248522 and 50514062005 (2026-12-19,
Windows Server 2025 10.0.26100, a trimmed copy of this workflow on branch
`ci-966`): `tthint966.py`'s three rounds of probes and `selawik966.py`
(#966).

Runs 50516154052, 50517932342 and 50519012390 (2026-12-19, Windows Server
2025 10.0.26100 and Server 2022 10.0.20348, the same output on both, a
workflow of its own on branch `ci-1032`: `cl /nologo /W3 caps1032.c
user32.lib gdi32.lib msimg32.lib`, run as `caps1032.exe line` and
`caps1032.exe blit`; the later runs added the outlines): #1032 and
#1035. What it settled:

* (`blit`) A point is mapped to the nearest pixel, halves up; a blit's
  extents are its far corner's device point less its first's, each axis
  by its own scale, negative where the mapping flips it, and placed as
  StretchBlt places extents of either sign. BitBlt and MaskBlt map the
  source's size in the source DC and stretch when the two differ.
  SetDIBitsToDevice maps its point only (and counts ySrc from the
  bottom of a top-down DIB too). TransparentBlt and AlphaBlend fail on
  a flipped source and take the pixel under each destination pixel's
  centre. OffsetClipRgn scales its offset per axis, signed, rounded.
  PlgBlt's points are not rounded: a pixel is in when its top left
  corner is. What is left is #1045.
* (`line`) Every one of the 240 lines a wide pen draws is, pixel for
  pixel, FillPath of WidenPath of the same line. The path is kept in
  sixteenths of a pixel, and a pixel is filled when its top left corner
  (the integer point) is inside the outline: a 2-wide round-capped line
  from 20,30 to 32,30 is the outline 20.5,29 19.5625,29.0625
  19.0625,30 19.5,31 31.5,31 32.4375,30.9375 32.9375,30 32.5,29, which
  fills 21..32 of row 29 and 20..32 of row 30. OTW makes that outline
  since #1032 (next paragraph).

Runs 50537681171 (`nib`, `join`, `world`, `frame`, `plg`) and 50538646530
(`fan`) (2026-12-19, Windows Server 2025 and Server 2022, the same output
on both, branch `ci-1032b`, round `caps1032b`): #1032, #1036, #1039 and
#1045. What it settled:

* (`nib`, `fan`, `join`) A wide pen is a convex, centrally symmetric
  polygon in sixteenths of a pixel: a diamond (0,±8) (±8,0) for 1 pixel,
  (±8,±16) (±16,0) for 2 (not the same turned a quarter), up to 16
  vertices for 6; from 7 a circle-like polygon of 8 vertices, 16 from 12
  (12 has some 45-degree halves split), the axis vertices at the radius.
  In a mapping the device width rounded half up picks the polygon
  (1.5 → 2); an anisotropic one gets an ellipse's polygon (2 by 3: 16 by
  24 with (11,17) at 45 degrees; 3 by 2: a diamond 24 by 16). A round
  cap is the polygon's vertex furthest to the line's left (ties to the
  largest x, then y) snapped to the nearest half pixel (ties away from
  zero), the vertices round the back each a sixteenth nearer the end
  point, and the opposite vertex snapped: all 1215 round caps of the fan
  and all 160 nib lines. A flat cap's side points are half-pixel points
  on a staircase that turns with the line (2 wide: (0,-1) pixels to 18
  degrees, (0.5,-1) to 51, (0.5,-0.5) to 66, (1,-0.5) to 77, (1,0)); no
  rule found reproduces all 1215, so OTW keeps the measured table. A
  square cap is the flat one moved out by round(r·d/|d|). Joins: the
  inner side goes in to the corner and out (three points); the outer
  side of a round join runs over the polygon's vertices between the two
  sides, a bevel goes straight across, a mitre adds the sides' meeting
  point rounded, within the mitre limit. Every Polyline corner of
  CreatePen, mitre, bevel and square pens is that to the sixteenth;
  ExtCreatePen's flat caps with round joins also go round the inner
  side, differently (81 of 84 the same pixels). Polygons are two
  figures, the right side's corners from the second point and the left
  side's back from the first. Wide-pen Polyline, Polygon, Ellipse and
  RoundRect draw what FillPath of WidenPath fills; Rectangle does not
  (its corners are square).
* (`frame`) A 1024 x 768 screen at 96 DPI is HORZSIZE 271 and VERTSIZE
  203 millimetres (270.93 and 203.2, rounded), and an enhanced
  metafile's header says 270933 x 203200 micrometres (cut down). A
  metafile recorded without a frame gets its bounds in 0.01 mm of the
  whole millimetres, rounded: (0,0,31,23) is (0,0,820,608), all 222
  headers (#1039).
* (`world`) Rectangle with the null pen: in GM_ADVANCED its corners
  are transformed without rounding and filled as a path is, a pixel in
  when its top left corner is (no pixel off the right and bottom, even
  under the identity); in GM_COMPATIBLE in a mapping each side is taken
  in sixteenths, the right and bottom a pixel in, then rounded halves up
  (31 x 23 onto 48 x 24: (2,2,15,11) is 3..21 by 2..10); a played
  enhanced metafile's rectangle is the GM_ADVANCED one of (l, t, r - 1,
  b - 1). FillRect rounds each corner from sixteenths, halves up. A pen
  is its width times the world transform's and the mapping's scale,
  rounded halves up (2.5 times 1 is 3, 1.25 times 1 is 1), a width of 0
  always one pixel; stock pens are width 0. In GM_ADVANCED the points
  are widened where the transform puts them, fractions kept; GM_COMPATIBLE
  rounds them to pixels first. All 204 rectangles and FillRects, 49 of
  68 pens (#1036; the rest is #1079).
* (`plg`, and the #1035 `blit` round again) PlgBlt takes its points
  in sixteenths of a pixel, the mapping's scale and its offset each
  rounded and then added (4/3 from window origin 1 to viewport origin
  5: 3 is 4 + 3.6875). A parallelogram that is a rectangle with whole
  pixel corners on the device is StretchBlt's, to the pixel (all of
  MM_TEXT and of the mappings that only flip; from a mapped source the
  same, its BLACKONWHITE ANDing too). Any other rectangle covers the
  pixels whose top left corner is in it and gives pixel X the source
  pixel floor((X - near) n / length), its mirror image on an axis that
  runs back: all 2016 PlgBlt, TransparentBlt and StretchBlt cases.
  TransparentBlt into a mapping that flips it goes the same way on both
  axes, the flipped one's pixels the rounded corners' one further on
  and taken at X - 1. A BitBlt between two DCs that both flip it is not
  stretched when their extents differ by one: as wide as the
  destination's, from the source's start rounded down back (3..14 at
  -1.5 from 190 is 169..186 from 41..57); a MaskBlt is stretched (#1045).

Run 50554610809 (2026-12-20, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, the same output on both, a workflow of its own on
branch `ci-1081`: `caps1032.exe nib1081` and `caps1032.exe world1081`,
round `caps1081`): #1081 and #1079. What it settled:

* (`nib1081`, `flat`) FlattenPath halves a Bézier (exactly, in
  sixteenths) until each part's second differences are at most two
  thirds of a pixel (3|d| <= 32 sixteenths; the largest kept is 10.5625,
  the smallest halved 10.671875), each part's end rounded to the nearest
  sixteenth: all 80 Ellipses' Béziers and points.
* (`nib1081`) A wide pen's polygon from 7 pixels is that flattened
  Ellipse of its radii (half of it from +x round through -y, the rest
  mirrored), not a table: the measured nibs of 7 to 40, the 2-by-3 and
  3-by-2 ellipses, widths 41 to 300, radii 52 to 330 sixteenths and ten
  anisotropic pens, all 658 round caps to the sixteenth. Up to 6.5
  pixels the width rounded half up picks the measured polygon (5.5 → 6).
  A cap's vertices are pulled a sixteenth towards a point only when the
  point is on a pixel corner; round an end at 139.875 or 139.5 pixels
  they are not. Flat caps of a width that is not whole: 80 of 84 (the
  rest are halves across a line going down).
* (`world1081`) One-pixel lines between fractional points are the
  diamond rule: a pixel is lit when a segment leaves the diamond
  |dx| + |dy| <= 1/2 round its centre (its top left edge out, and a
  segment along its top right edge out), after the start or from the
  start on the diamond's right or bottom corner, by the end: 959 of
  960. LineTo under a transform that only moves drops the move's
  fraction; Polyline keeps it. The pens' outlines are where the
  transform's floats multiplied out in double precision put the points
  (48/31 by 24/23), 25 of 26 to the sixteenth (the last has radii of
  12.4 and 8.35 sixteenths, added to unrounded points); every pen of
  the `caps1032b` world round now draws as on Windows.

## Running it

The workflow is not on master (it would run on every push). Put it on a
branch of its own and push that branch:

    git switch -c ci-oracle
    mkdir -p .github/workflows
    cp scripts/windows-oracle/windows-oracle.yml .github/workflows/
    sed -i 's/ci-418/ci-oracle/' .github/workflows/windows-oracle.yml
    git add .github && git commit -m "ci(windows-oracle): run" && git push origin ci-oracle
    gh run watch "$(gh run list --branch ci-oracle --limit 1 --json databaseId --jq '.[0].databaseId')"
    gh run download RUN_ID -D /tmp/oracle

then copy the files over (`sed 's/\r$//'`: the runner writes CRLF) and
delete the branch (`git push origin --delete ci-oracle`).

Runs so far: 49495676928 (2026-12-15, Windows 10.0.26100, fxc 10.1);
49509647624 (2026-12-15, Windows 10.0.26100: the PS_INSIDEFRAME shapes and
U-turns of #429); 49557973666 and 49560667425 (2026-12-15, named-object
security, #438: built with `cl namedsec.c advapi32.lib netapi32.lib`, run
as `namedsec.exe`; the runner is an interactive session of the built-in
Administrator, elevated, with UAC on, which can make a second local
administrator and log it on to get a real filtered token). Run 49557254426
tried child processes on the filtered tokens instead (CreateProcessWithTokenW
from the runner): they never started, so the program acts as each token on
its own thread instead. Run 49565180254 (2026-12-15, #441 and #442) added
the Low and sandbox tokens and the pipes; its output replaced the file.
Run 49566864246 (2026-12-15, `cl deadqueue.c user32.lib`, from
`ci.yml` on a branch of its own run with `gh workflow run ci.yml --ref
ci-445`): the messages of a destroyed window, #445.
Run 49575084331 (2026-12-15, `cl namedsec.c advapi32.lib netapi32.lib
userenv.lib`, run as `namedsec.exe appcontainer`, from `ci.yml` on branch
`ci-447`): AppContainer processes and named pipes, #447. The program
copies itself to `C:\otw447` (a folder ALL APPLICATION PACKAGES and ALL
RESTRICTED APPLICATION PACKAGES may read) and starts the copies in the
AppContainer `otw447.appcontainer`, from a UAC-filtered Medium token of
its own (CreateProcessAsUser needs no privilege for a token filtered from
the caller's) and from its elevated one; an LPAC one with
PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY. They print to the
inherited stdout and wait on inherited events while the parent opens
their pipes. DeriveCapabilitySidsFromName is looked up in kernelbase.dll
(kernel32.lib has no import for it). SendInput works on
the runner (its session is interactive).
Runs 49581384320 and 49582076446 (2026-12-15, `namedsec.exe
appcontainer-objects`, built as for #447, from `ci.yml` on branch
`ci-449`; the second's output is kept): AppContainer processes and named
objects, files and keys, #449. The package is `otw449.appcontainer`, the
files are under `C:\otw449`, the keys under `HKCU\Software\otw449`
(opened by their full `\REGISTRY\USER\<SID>\…` name with NtOpenKey, not
through HKEY_CURRENT_USER's handle). The parent makes the objects in the
AppContainer's directory while a child runs (the directory is there only
then), and prints each handle's kernel name (NtQueryObject).
Run 49663294862 (2026-12-15, `cl netfx443.c version.lib advapi32.lib
bcrypt.lib`, from `ci.yml` on branch `ci-443`): #443. The runner's
clr.dll, ntdll.dll and kernelbase.dll have no such pieces (the .NET
Framework 4.8 offline installer's clr.dll of 2019 has them), so the
program makes a table of its own with RtlAddFunctionTable.

Run 49656817041 (2026-12-15, Windows 10.0.26100, `cl /EHsc textanalyzer.cpp
dwrite.lib`, run as `textanalyzer.exe PATH\fonts\LiberationSans-Regular.ttf`,
from `ci.yml` on branch `ci-439`): DirectWrite's text analyzer, #439.
Run 49669199699 (2026-12-15, Windows 10.0.26100, `cl /EHsc wpfuser.cpp
user32.lib uiautomationcore.lib ole32.lib uuid.lib`, run as `wpfuser.exe`,
from `ci.yml` on branch `ci-461`): #457, #460, #461.
Runs 49674982807 (did not build) and 49675123409 (2026-12-15, Windows
10.0.26100, `cl /EHsc objctx.cpp ole32.lib uuid.lib`, run as `objctx.exe`,
from `ci.yml` on branch `ci-466`): COM's object contexts, #466.
Run 50305170450 (2026-12-18, Windows Server 2025 10.0.26100.34034, image
win25-vs2026 20261213.340.1, this workflow on branch `ci-781`): #781's
steps, `oemfit.py` and `guests.py` (Python 3.12 from actions/setup-python,
no build), and `textanalyzer.cpp` with #808/#813's AnalyzeBidi strings
(#818: its `bidi` lines are in the analyzer's tests; OTW already answered every one of them). `scripts/gen-oem-bestfit.py` made `oem_bestfit.rs` from it. Runs
50303745427 and 50304306890 (2026-12-18, Windows Server 2022
10.0.20348.6019, the same two scripts from a workflow of their own before
they moved here) measured the very same conversions; their guests' output
was the same but for USP's widths of one line and its count of scripts.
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
Runs 50307884638 and 50309333321 (2026-12-18, Windows Server 2025
10.0.26100.34034, the Python steps alone on branch `ci-823`): WCTOMB with
more cases, to settle #823 (WC_COMPOSITECHECK with each way of treating
what it cannot compose, the flags code pages and UTF-8 refuse), #825
(which hooks SetWindowsHookEx refuses, a message's text along a hook
chain in either order, the hooks' wParam for another thread's message)
and #826 (OemToCharA/W and MB_USEGLYPHCHARS; MultiByteToWideChar's flags),
and `oemfit.py`'s `console-wide.txt` (#827). `wctomb_guest_lines_conversions`
(crates/otw-win32-core/src/win32/unicode.rs) holds what the second printed. In the first, SetWindowsHookExA for every thread
with the program's own module (`GetModuleHandleA(0)`) failed with
ERROR_HOOK_NEEDS_HMOD for every kind but the low-level ones; that check
is no longer in the program (#835).
Runs 50318464717 and 50319092095 (2026-12-18, Windows Server 2025
10.0.26100.34034, `cl /LD hookdll.c user32.lib`, `cl hookmod.c user32.lib`
and the same again with `/link /FIXED /DYNAMICBASE:NO`, `hookdll.dll`
copied to `hookdata.dll`, run as `hookmod.exe`, for x64 and x86
(`ilammy/msvc-dev-cmd` with each `arch`), from a workflow of its own on
branch `ci-835`): #835. A hook for every thread is refused with the
program's own EXE as its module as with none (ERROR_HOOK_NEEDS_HMOD, but
the low-level kinds), however the EXE is linked, and made with any loaded
DLL (the hook DLL, USER32) wherever its procedure is; a handle that is no
loaded module's (a data file's, a number) gives ERROR_MOD_NOT_FOUND
before anything else; 64-bit and 32-bit the same.
Runs 50312675457, 50315332375, 50325078160, 50328168861 and 50331373638
(2026-12-18, Windows Server 2025 10.0.26100, this workflow on branch
`ci-829`, `cl uspprobe.c usp10.lib gdi32.lib user32.lib`, run as
`uspprobe.exe PATH\fonts`): #829, #816, #817 and #833. The first ran the
USP guest as it was (256 checks, 28 failed on Windows); the last ran it
with its checks changed to what Windows does (USP and USP32: 267 checks,
0 failed).
Run 50322233212 (2026-12-18, Windows Server 2025 10.0.26100.34034, image
windows-2025-vs2026 20261213.340.1, `guests.py` alone from a workflow on
branch `ci-840` made from master with the new HOOKS binaries): `HOOKS.EXE
inject` and `HOOKS32.EXE inject` (#840), the same lines from both. The
window was the foreground one and SendInput typed every key. What it
settled: a hook's scanCode is wScan as given (0 stays 0) and
LLKHF_EXTENDED is KEYEVENTF_EXTENDEDKEY, but the right Shift is always
extended; VK_CONTROL and VK_MENU with the flag are the right key, VK_SHIFT
stays the left one (the right one only by scan code 0x36); a side named
stays (VK_RCONTROL without the flag: the right Ctrl for the hook and
GetAsyncKeyState, not extended, and the left one for GetKeyState, which
goes by the message's extended bit); the Alt let go is WM_KEYUP for the
hook; KEYEVENTF_SCANCODE ignores wVk and gives 0xFF for a scan code
without a key; the window's lParam has wScan and the flag too (#848).
Runs 50329635506, 50330637900 and 50331415695 (2026-12-18, Windows Server
2025 10.0.26100.34034, `cl /nologo /W3 sendmsg.c user32.lib`, run as
`sendmsg.exe > sendmsg.txt 2> ms.txt` for x64 and x86
(`ilammy/msvc-dev-cmd` with each `arch`), from a workflow of its own on
branch `ci-846`): #846 and #847. The third's 64-bit output is kept; the
32-bit one is the same but for the high halves of the results (the first
two had races of the program's own: two processes' lines mixed, a stale
event). stdout says when each call came back as what it was close to ("at
once", "at the timeout", "when the receiver was free", "after about 5 s"),
stderr the milliseconds. What it settled: a SendMessageTimeout whose time
passes gives 0 and ERROR_TIMEOUT, and its message is taken back (a
receiver that looks later never gets it; one that had begun it finishes,
seeing ISMEX_REPLIED); a timeout of 0 is no limit; SMTO_ABORTIFHUNG gives
0 at once without touching the last error, and only asks as the message
is sent; SMTO_NOTIMEOUTIFNOTHUNG waits past the limit until the thread has
not looked for 5 s (an answer after the limit comes with ERROR_TIMEOUT
left behind); a thread waiting in GetMessage is never "not responding";
when the window or its thread goes meanwhile SendMessage gives 0,
SendMessageTimeout 1 with a result of 0, and with SMTO_ERRORONEXIT 0 and
ERROR_INVALID_WINDOW_HANDLE; InSendMessage stays TRUE after ReplyMessage;
ReplyMessage in a SendNotifyMessage message says TRUE every time and sets
no ISMEX_REPLIED; plain SendMessage waited 7 s for a thread that did not
look (OTW keeps its own rule there, see `send_across_threads`).
Runs 50334625634, 50341476912 and 50343763129 (2026-12-18, Windows Server
2025 10.0.26100.34034, this workflow on branch `ci-853`, built and run
as above): #853, #850, #852, #851, #849 and #833. `uspprobe.c`'s third
round: DrawTextW against TextOutW and ScriptStringOut for Latin text
(`kern`), prefixes inside kerned pairs, ligatures and marked clusters
(`prefix`), ScriptCPtoX, ScriptXtoCP and the logical widths inside
clusters (`edges`), GetCharacterPlacementW on the System font (`gcp
System`, and `gcp System justify`: GCP_JUSTIFY by 1, 7, 13, 40 and 100),
ScriptItemize around digits with fDigitSubstitute and fNumericOverride
(`items3`), and kashida: each Arabic letter's uJustification in every
position (`letter`), ScriptJustify, SSA_FIT and GCP_KASHIDA of 60 words
(`kashida`; not yet used: #849, #833). The last run's USP and USP32:
470 checks, 0 failed.
look (so does OTW since #858).
Runs 50343613390, 50344331842 and 50344909612 (2026-12-18, Windows Server
2025 10.0.26100.34034, `cl /nologo /W3 threadend.c user32.lib` and
`cl /nologo /W3 sendmsg.c user32.lib`, run as `threadend.exe > threadend.txt`
and `sendmsg.exe process > sendmsg-process.txt 2> ms.txt` for x64 and x86
(`ilammy/msvc-dev-cmd` with each `arch`), from a workflow of its own on
branch `ci-856`): #856 and #857. The third's 64-bit output is kept; the
32-bit one is the same but for the high halves. threadend.txt was the
same in all three. In the first, sendmsg.c's sender waited for the
receiver after each call of the "not responding" section (its lines were
of a receiver that was free again); in the second the receiving process's
first thread had no window and looked for no messages, in the third it
did, as in the other mode: the same lines. What it settled: a thread's
windows are destroyed when it ends, however it ends, without a message to
any of them; another thread's child of one gets WM_NCDESTROY alone when
its thread next looks, another thread's owned popup stays; the thread's
hooks go; another thread's window is activated when it looks. To another
process's window SendMessageTimeout's time limit, SMTO_BLOCK and
SMTO_ERRORONEXIT work as between threads, but a thread that is not
responding (IsHungAppWindow TRUE) counted as responding for
SMTO_ABORTIFHUNG (which waited its whole time: ERROR_TIMEOUT) and
SMTO_NOTIMEOUTIFNOTHUNG (which waited until the thread looked again),
unlike for a window of the sender's own process (run 50331415695).
(Runs 50366713917 to 50370876049 below found why: the receiving process
was one Windows still took for starting.)
Runs 50362653570, 50364251870, 50365398055, 50366713917, 50368246826,
50369621985 and 50370876049 (2026-12-18, Windows Server 2025
10.0.26100.34034, `cl /nologo /W3` of threadend.c and sendmsg.c, run as
`threadend.exe`, `sendmsg.exe broadcast`, `sendmsg.exe broadcast shared`,
`sendmsg.exe process` and `sendmsg.exe process N` for x64 and x86, from a
workflow of its own on branch `ci-871`): #871 and #873. The last run's
64-bit output is kept (threadend.txt, `broadcast`, `process` unchanged
from run 50344909612, and `process 513`); the 32-bit one is the same but
for the high halves, and the runs agree but for the order of the windows
and the times. The first run broadcast on the runner's desktop only:
every broadcast left ERROR_ACCESS_DENIED behind, from a window of class
`Dwm` that refuses the message; hence the desktop of the program's own.
What it settled. A broadcast goes to every top-level window, shown or
not, enabled or not, owned or not, but not to child and message-only
windows; each procedure runs on its window's thread, once; SendMessage
and SendMessageTimeout wait for one window after another (in z-order),
the time limit and flags anew for each (nine windows of a thread that
does not look, two of them the IME's, with 300 ms: 2.7 s), and return 1
with a last error of 0 whoever answered, `*lpdwResult` being the last
window's answer; a window that ran out of time never gets the message;
SMTO_ABORTIFHUNG passes over a thread that is not responding at once;
SendNotifyMessage and SendMessageCallback return 1 at once, the calling
thread's own windows having had the message; PostMessage passes over
owned popups and leaves the last error alone; (HWND)-1 is HWND_BROADCAST.
And for one window: a thread that has not looked for 5 s is "not
responding" for SMTO_ABORTIFHUNG (0 at once, last error untouched) and
SMTO_NOTIMEOUTIFNOTHUNG (the time limit holds) from another process as
from its own, whichever thread of whichever process it is, *once its
process's first thread has made a window that is shown at once, brought
it to the front and waited in GetMessage* (`process 513`). Until then
Windows takes every thread of the process for responding, though
IsHungAppWindow says TRUE: what runs 50343613390 to 50344909612 saw.
Showing the first thread's window with SW_SHOWNA (8), a GetMessage for
WM_TIMER alone (128), showing the receiver's window (256), a window and a
message loop in the asking process (16), a registered message (2), the
time limit (4) and what was sent before (32, 64) changed nothing. For a
thread that ended, a thread that made no USER call and an id that never
was, alike: EnumThreadWindows TRUE with ERROR_INVALID_PARAMETER and no
window, GetGUIThreadInfo, AttachThreadInput and SetWindowsHookEx FALSE
with ERROR_INVALID_PARAMETER, PostThreadMessage FALSE with
ERROR_INVALID_THREAD_ID, GetKeyboardLayout and GetThreadDesktop NULL
with the last error untouched.
Runs 50362900312, 50367668728, 50375119556 and 50375896949 (2026-12-18,
Windows Server 2025 10.0.26100.34034, this workflow on branch `ci-866`):
#866, #865, #869, #867, #868. `uspprobe.c`'s fourth round (run
50362900312): ScriptJustify of made-up SCRIPT_VISATTRs and advances
(`sj` lines: named lines by every width, 6000 random lines, 30600 with
Arabic classes), GetCharacterPlacementW of letters with marks on the
System font (`gcp System marks`), fNumericOverride's items and how they
are drawn (`numeric`), the items of letters with combining marks
(`markitems`), and SSA_FIT by every width (`sweep`).
LABELS and LABELS6 (run 50367668728, then the last two with their final
checks): "AVATAR To office" in DejaVu Sans 16 is 128 wide by DT_CALCRECT
and 136 by GetTextExtentPoint32W, and each control's ink and item
rectangles say which it used. Run 50375119556 showed two things the
probe's lines had not: the blanks' limit is three times the average of
the glyphs that have a class (the USP guest's 400 made-up lines, 32 of
them otherwise wrong), and ScriptJustify answers S_FALSE when no glyph
takes the width. The last run (50375896949): USP and USP32 494 checks,
0 failed; LABELS 34 and LABELS6 35, 0 failed; MIRROR and MIRROR32 164,
0 failed. Kashida is still not used: the rule fitted to the `sj` lines
explains all but 26 of the 6000 random ones (#849, #833).
Runs 50468767157 and 50470916569 (2026-12-19, Windows Server 2025
10.0.26100, a trimmed copy of this workflow on branch `ci-849`, run as
`uspprobe.exe PATH\fonts fifth` and `... sixth`; the two rounds are
named `seventh` and `eighth` in `uspprobe.c` now, #812's being its fifth
and sixth): #849 and #833, the kashida rule. The fifth round (`sj v5`: 2000 class patterns with each
glyph in turn twice as wide; `sj r5`: 14000 random lines) showed what the
26 were: where no kashida is used (iMinKashida 0, less than a kashida to
share, or no kashida point) the blanks' limit is three times the average
advance of the blanks, the characters and the kashida points' takers, not
of every glyph with a class. Its last section (glyphs with fDiacritic and
fZeroWidth) never ended and the run was cancelled: Windows' ScriptJustify
does not return for a blank that is a diacritic before a KASHIDA or SEEN
glyph when no kashida is used (`c 513 14 0 a 17 16 17 dx 89 min 0`). The
sixth round runs those lines in child processes it ends after 20 s
(`sj6`, ` HANG`: 20 of 10000), narrower lines (`sj n6`), SSA_FIT and
GCP_KASHIDA of eight lines 1 to 120 wider in three fonts (`sweep5`, `gcp
sweep5`), every letter of the Arabic blocks alone, first, in the middle
and last (`letter6`), marks, joiners, punctuation and ligatures
(`classes6`), and ScriptTextOut with piJustify against the same glyphs
with kashida glyphs before the widened one (`drawn6`). What they settled
is in `lpk::kashida_points`, `lpk::justified_kashida`,
`lpk::insert_kashidas`, `usp10::with_kashidas` and
`usp10/arabic.rs`'s `justification`; kept:
`crates/otw-win32-core/src/win32/testdata/justify849-windows.txt` (2500
`sj` lines of rounds four to six), `kashida833-windows.txt` (336 joined
`sweep5` lines) and
`crates/otw-win32-dwrite/src/win32/usp10/testdata/letter849-windows.txt`
(254 `letter6` lines). Not explained: 261 of the 6517 `sj6` lines where
a glyph with fDiacritic has a class of its own (ScriptShape gives a mark
none), and ScriptTextOut's picture in DejaVu Sans with three kashidas or
more whose first is narrower (15, 16, 23, 30 wider; Tahoma's pictures
are the candidate's at every width).
Run 50474751730 (the same day and image, `guests.py REPO OUT USP USP32`
from a workflow of its own on the same branch): the USP guest with its
kashida checks (`issue849`), 519 checks, 0 failed, 32- and 64-bit.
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
Run 50361996015 (2026-12-18, Windows Server 2025 10.0.26100.34034 and
Server 2022 10.0.20348.6019, `cl /nologo /W3 blt863.c gdi32.lib
user32.lib`, run as `blt863.exe > blt863.txt` for x64 and x86, from a
workflow of its own on branch `ci-863`): #863. The four outputs are the
same (8176 lines). What it settled: growing takes the source pixel under
each destination pixel's centre; shrinking sends source pixel k to
destination pixel (2km + n - 1) / 2n and drops what lands past the end
(3 to 1 is the first two pixels, 12 to 1 the first seven); extents that
differ by one go pixel for pixel in StretchBlt when the picture is not
reflected (not in StretchDIBits); BLACKONWHITE ANDs and WHITEONBLACK ORs
the pixels of a group, COLORONCOLOR keeps the last, on both axes at once;
a source rectangle partly outside its bitmap is clipped first and the
part inside is reflected where it lay; a destination pixel whose last
source pixel is outside is left alone; BitBlt with a negative width
copies [x + w, x) from [sx + w, sx), and between a mirrored and an
unmirrored DC goes as StretchBlt does with a source as wide as the
destination. HALFTONE averages with weights of its own (2 to 1 of red and
green is 7f7f00, 4 to 2 of red, green, blue, black 9f9f00 00009f): not
implemented. The program reads the wrong column for the `y` lines on an
orientation-preserving DC (it prints "nothing" there); those lines are
not kept.
Runs 50393033639 and 50393678413 (2026-12-18, Windows Server 2025
10.0.26100.34034 and Server 2022 10.0.20348.6019, `cl /nologo /W3
frame883.c user32.lib gdi32.lib comctl32.lib`, run as `frame883.exe >
frame883.txt`, x64, no manifest (comctl32 version 5), from a workflow of
its own on branch `ci-883`): #883, #881 and #882. The first run never
ended: its click on a caption sent the press and waited to send the
release, and DefWindowProc's WM_NCLBUTTONDOWN waits in a loop of its own
for that release; the program now sends the two in one SendInput and has
a watchdog thread. The second's Server 2025 output is kept; Server 2022's
differs in the height of the taskbar (40 against 48: SM_CYFULLSCREEN,
SM_CYMAXIMIZED) and by a pixel in three text widths. What it settled:
SM_CYCAPTION 23, SM_CYMENU 20, SM_CXSIZE 36 x SM_CYSIZE 22, the small
caption the same height with buttons 22 x 22, SM_CXMENUSIZE 19,
SM_CXMENUCHECK 15, SM_CXSIZEFRAME 4 and SM_CXPADDEDBORDER 4; every
captioned window, sizable or not, a tool window too, has a frame of 8 and
its client area at 8,31 (51 with a menu bar), a WS_THICKFRAME popup 7, a
dialog frame 3; a menu bar's items are 19 high and their text and 14
wide, and a bar too narrow wraps into rows of 19. A report list view sets
WS_VSCROLL when its rows no longer fit (5 rows of 16 under a header of 19
in 96) and WS_HSCROLL when its columns are wider than its client area,
clears them when they do, clears the ones it was made with, and has none
with LVS_NOSCROLL; SB_VERT counts rows, SB_HORZ pixels (a line 6); a
program's own SetScrollInfo moves the bar and not the list; WM_VSCROLL
SB_THUMBTRACK takes the position from the bar, not from the message (a
tree view takes the message's). LVS_LIST scrolls sideways by columns,
LVS_ICON and LVS_SMALLICON down by pixels. A tree view the same with rows
of 18 and a horizontal bar in pixels (a line 5). DestroyWindow sends
WM_DESTROY to the window and then to every window inside it, parents
first and the child made last first, then WM_NCDESTROY children first,
with nothing else for the windows inside and no WM_PARENTNOTIFY; an owned
popup goes whole before its owner's WM_DESTROY; a child in a hidden
window gets WM_SHOWWINDOW alone; a window nobody sees is moved with
SWP_NOREDRAW added (001c). Every activation sends the window
WM_WINDOWPOSCHANGING 0003 after the other window's WM_NCACTIVATE and
WM_ACTIVATE 0, and WM_WINDOWPOSCHANGED 1803 when it came above another
window; a click sends WM_PARENTNOTIFY to the parent, then
WM_MOUSEACTIVATE (in the active window too), and WM_ACTIVATE 2.
Run 50521084241 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, `cl /nologo /W3 frame896.c user32.lib gdi32.lib
dwmapi.lib`, run as `frame896.exe > frame896.txt`, x64, no manifest, from
a workflow of its own on branch `ci-896`): #896. The Server 2025 output is
kept; Server 2022's differs in the work area (728 against 720 high) and
the frame line's colours only. What it settled: a captioned window's
frame is SM_CXSIZEFRAME 4 + SM_CXPADDEDBORDER 4 = 8, an uncaptioned
WS_THICKFRAME one 7 (8 with WS_BORDER, WS_DLGFRAME or
WS_EX_DLGMODALFRAME), WS_DLGFRAME 3, WS_BORDER 1, WS_EX_CLIENTEDGE 2 more,
WS_EX_STATICEDGE 1 more but not round a wide frame (AdjustWindowRectEx
says one less there). Of a top-level window with a wide frame DWM shows
the frame's top and, at the left, right and bottom, the one pixel next to
the client area (7 0 193 93 of a WS_OVERLAPPEDWINDOW 200 x 100); the rest
is an invisible border the backdrop shows through and WM_NCHITTEST still
sizes by. Maximized, it hangs its frame over the work area's edges
(-8,-8 to 1032,728) and none of the frame shows. WM_NCHITTEST: the
caption's corners 19 (18 at the top row) wide, the bottom's 18 and 17, a
tool window's 15 and 14 with a sizing band of 3 at the top; a frame that
does not size is HTCAPTION at the top and sides and HTBORDER below; the
caption buttons are the close 35 wide, maximize and minimize 33 with a gap
of 2, a help button 34 (HTHELP), a tool window's close 21; the icon 19
wide, none for WS_EX_DLGMODALFRAME without an icon of its own; a child
with a frame the same but its frame shows whole.
Runs 50387567272, 50388724177 and 50389644797 (2026-12-18, Windows Server
2025 10.0.26100.34034, `cl /nologo /W3 sendmsg.c user32.lib`, run as
`sendmsg.exe process N > sendmsg-process-N.txt 2> ms-N.txt` for x64, from
a workflow of its own on branch `ci-880`): #880, which of `process 513`'s
three ingredients ends a process's start. 23 variants are kept, each
under a line that says what the receiving process did. What it settled:
the start ends when a window of the process is activated (a window made
with WS_VISIBLE, or SetActiveWindow on a hidden one; of its first thread
or another), or by itself between 30.4 s and 31.4 s after the process
was made, whether the process took messages meanwhile or not. A window
shown without being activated (SW_SHOWNA; WS_EX_NOACTIVATE with
SW_SHOWNOACTIVATE), waiting in GetMessage (for WM_TIMER alone or any
message) and SetForegroundWindow besides do not matter.
WaitForInputIdle(the receiving process, 0) was WAIT_FAILED with
ERROR_NOT_GUI_PROCESS (1471) in every variant: it does not tell of this
state.
Runs 50387996624, 50391862712, 50394543470, 50402897363, 50404809600 and
50410055111 (2026-12-18, Windows Server 2025, this workflow on branch `ci-888`):
#888, #885, #886, #887. `fontadv.c` (the first two; the second's output
is kept, and the last run printed the same): GDI's widths are what each
glyph's TrueType program leaves between its phantom points, not the
design widths scaled and rounded (DejaVu Sans 16: `T` 9 for 9.77, `i` 3
for 4.45, `m` 15 for 15.59); GetCharWidth32W, GetCharWidthI,
GetTextExtentPoint32W, GetCharABCWidthsW's sums, GetGlyphOutlineW's cell
increment and GetCharWidthFloatW agree, and so does every lfQuality but
CLEARTYPE_NATURAL_QUALITY. DejaVu Sans Oblique showed how Windows reads
DELTAP and DELTAC: pairs sorted by size, searched by halves and then one
by one until a pair for a larger size (`tthint.rs`).
LABELS and LABELS6 (from the third on, the third and fourth built on the
runner with `cl` to try checks out): a status bar's and a tool tip's
font, heights and margins, TTM_ADJUSTRECT, BCM_GETIDEALSIZE of every
kind of button in two fonts, LVSCW_AUTOSIZE and LVSCW_AUTOSIZE_USEHEADER
with and without a border, a list toolbar's buttons with and without
images, and the task dialog (its windows, what TaskDialog and
TaskDialogIndirect return, its callback's notifications in order). The
last two runs, with the binaries built by
`scripts/build-labels-guest.sh`: LABELS 106 checks and LABELS6 151, 0
failed; USP and USP32 494, 0 failed; MIRROR and MIRROR32 164, 0 failed.
Runs 50481522207, 50482149726, 50482453464 and 50482772179 (2026-12-19,
Windows Server 2025 10.0.26100.34034, image win25-vs2026 20261213.340.1,
the two Python scripts alone on branch `ci-934`; the last run's output is
kept): `oemfit.py` for code pages 932, 936, 949, 950 and 1253 and its
console lines for #934 and #935, `compose.py`'s lines for #935. The
first two runs ended in the console step with exit code 1 and no
message, the third with 0xC0000005 after its last line: not the console,
but the probe, which read 22 cells into ctypes buffers made for 16
(`read_w`, `read_attrs`), and the heap went wrong some calls later. A
ctypes probe that dies without a traceback has most likely written past
a buffer of its own: look there before suspecting Windows. What the runs
say, beyond the lines the tests replay:
- every character of planes 2 and 3 takes two cells, U+2FFFE, U+2FFFF,
  U+3FFFE and U+3FFFF one (`console-planes.txt`);
- FoldStringW(MAP_PRECOMPOSED) composes by Unicode's table, not
  WC_COMPOSITECHECK's (it leaves pairs alone that WC_COMPOSITECHECK
  composes, and the other way round), so it does not say what the 22
  pairs become that no code page has;
- SetConsoleOutputCP and SetConsoleCP take 932, 936, 949 and 950 on an
  English Windows.
Runs 50469959640, 50470889578, 50471533257 and 50471739821 (2026-12-19,
Windows Server 2025 10.0.26100.34034, image win25-vs2026 20261213.340.1,
the two Python scripts alone on branch `ci-838`): `compose.py` (#838; the
last run's output is kept) and `oemfit.py`'s console lines for #836 and
#837 (the third run's are kept). A GitHub runner's step has a console
(GetConsoleOutputCP answers), and AllocConsole after FreeConsole gives
the probe one of its own, 110 x 30 cells. Runs 50468674883 and
50469211181 before them were cancelled after ten minutes in the console
step: with ENABLE_WRAP_AT_EOL_OUTPUT off and no virtual-terminal
processing (output mode 1), WriteConsoleW of a double-width character
with the cursor in the last column does not return. The first two of
the four runs above reached the same call again (their other lines are
complete): the probe's watchdog found the main thread still in it after
90 and 60 seconds; in the first of them the step then lasted until its
five-minute limit although the watchdog had called os._exit, in the
second it ended at once. The probe now leaves that call out, writes each
line to a progress file as it goes and stops itself after a minute; the
workflow's step has a time limit as well.
Runs 50468562487, 50469340782 and 50469593390 (2026-12-19, Windows Server
2025 10.0.26100.34034, a trimmed copy of this workflow on branch `ci-834`:
`cl /nologo /EHsc textanalyzer.cpp dwrite.lib`, and `cl /nologo /W3
labels890.c user32.lib gdi32.lib comctl32.lib` with and without
`/DLABELS_V6`, run with the full path of `fonts\DejaVuSans.ttf`): #834
and #890. AnalyzeBidi (each run added texts; the third has all 716):
DirectWrite's bidi is Unicode's of before the isolates. LRI, RLI, FSI and
PDI are left out as the embedding codes are and take the level before
them; the deepest embedding is 61; brackets pair across the embeddings
between them, however deep, the embedded text counting as strong text of
its embedding's direction, and a pair takes the other direction when
strong text of it is inside and before or after the pair, or on both
sides of a pair with none inside (Arabic digits strong, European ones
not); U+2329/232A do not pair with U+3008/3009; a part of a text is
resolved alone, the source asked GetParagraphReadingDirection,
GetTextAtPosition and GetLocaleName and never GetTextBeforePosition. The
labels (the second and third run printed the same): the tabbed functions
are DrawText's line in A and W (128 returned, 127 of ink; TextOut's is
136 and 135), their default tabs eight letter averages apart (80, where
8 x tmAveCharWidth is 64), a single stop repeating, several followed by
the default ones, a negative stop where the piece ends. SS_SIMPLE is
TextOut's line with the "&" drawn in version 6 and, with SS_NOPREFIX, in
version 5, which without it draws DrawText's line with the prefix
underlined. A rebar band's label in version 5 is TextOut's line in
WM_SETFONT's font with the "&" drawn and the header its extent and 13
(8 without a gripper); in version 6 DrawText's line in the theme's font
(Segoe UI 9, not WM_SETFONT's) with the prefix underlined. Menu bar and
popup items are DrawText's lines (a bar item DT_CALCRECT and 14; a popup
item's width DT_CALCRECT and 98 in DejaVu Sans 16, 92 in Segoe UI 9, the
text from column 35). A version 5 list-mode label is TextOut's line cut
with "..." to DT_CALCRECT's width (the label rectangle is that and 12),
one character kept at least, in a column however wide; version 6 draws
DrawText's line whole; a small-icon item's is DrawText's in both.
Runs 50468559694 and 50469329291 (2026-12-19, Windows Server 2025
10.0.26100.34034, a trimmed copy of this workflow on branch `ci-812`,
`cl /nologo /W3 uspprobe.c usp10.lib gdi32.lib user32.lib`, run as
`uspprobe.exe ..\..\fonts fifth` and `... sixth`): #812 and #889.
`uspprobe.c`'s fifth round (`gcpshape`, `gcp clusters`, `marks5`): each
item of Hebrew with points and Arabic with lam-alef and harakat shaped
with SCRIPT_STATE's fGcpClusters off and on, in visual and logical order,
by ScriptShape and ScriptShapeOpenType, in DejaVu Sans, Tahoma,
Liberation Sans and on the System font: glyphs, clusters, SCRIPT_VISATTRs,
ScriptPlace's advances and offsets and ScriptCPtoX are the same with the
flag as without (450 pairs), and they are not GetCharacterPlacementW's
lpOrder (lam, fatha, alef: clusters 1 1 1, GCP_REORDER's lpOrder 1 0 0).
The sixth round (`stateitems`, `markclass`, `marks6`): ScriptItemize
copies each flag of the state into its items when the text has levels and
drops all but fDigitSubstitute from text that is all left to right at
level 0; fGcpClusters changes no item. The marks: U+0300 to U+036F,
U+0485, U+0486, U+1AB0 to U+1ACE, U+1DC0 to U+1DFF, U+20D0 to U+20F0 and
U+FE20 to U+FE2D join the letter, digit or punctuation before them in an
item of script 73, left to right unless a right-to-left letter is before
it; after a space they are Latin letters, the space with them; the titlo
and its like (U+0483, U+0484, U+0487 to U+0489, U+2DE0 to U+2DFF, U+A66F
to U+A67D but U+A673, U+A69E, U+A69F, U+FE2F) are Latin characters;
Arabic marks join a letter of another script as U+0301 does, Hebrew
points never. ScriptItemizeOpenType makes no item of script 73 for a
letter and its mark (`tags5` lines of the first run, not kept).

Runs 50481308491 and 50482272516 (2026-12-19, Windows Server 2025
10.0.26100.34034, a workflow with the one step on branch `ci-usp60`,
built as above, run as `uspprobe.exe ..\..\fonts ninth`): #911, #913 and
#912. The second run's output is kept (it has the first's lines and
more). `uspprobe.c`'s ninth round:
- `tags9`: ScriptItemizeOpenType's items (position, script, level, fRTL,
  tag) of the marks' texts of the fifth round and of joiners before
  marks, at paragraph level 0 and 1. A mark is of the item of the
  character before it and makes no item of script 73, a mark after a
  space is a space, and only marks with nothing before them are script
  73; a digits', a "."'s, a space's and script 73's item have no tag.
- `marks9`: ScriptItemize's items of the joiner texts. A mark after a
  joiner is the reverse in the two functions: "a", ZWJ, U+0301, "b" is
  one Latin item to ScriptItemize and [a ZWJ U+0301: 73] [b] to
  ScriptItemizeOpenType. A joiner is of the item and the level of the
  character after it (alone: a Latin item, level 2 in a right-to-left
  paragraph).
- `circle9`, `scripts9`: each item of marks with and without letters
  shaped by ScriptShape in DejaVu Sans, Tahoma and Liberation Sans, in
  visual and logical order, and the scripts ScriptGetFontScriptTags
  lists for each font. An Arabic mark with nothing but such marks before
  it in its item is two glyphs, the dotted circle (U+25CC's glyph, a
  cluster start of no class) and the mark, each such mark with a circle
  of its own; a Hebrew point not on a Hebrew letter likewise in DejaVu
  Sans and Liberation Sans, after a space, a no-break space, the maqaf
  and a dotted circle of the text too. Tahoma's Hebrew is shaped another
  way though the font lists `hebr`: no circle under a point alone, and
  the dotted circle's glyph in place of a space before a point.
  A joiner's blank glyph is no space to GSUB (DejaVu Sans makes a space
  and a fatha one glyph, a joiner and a fatha two). A glyph of GDEF
  class 3 is fDiacritic and fZeroWidth as a cluster start too. A font
  with no Arabic gives USP_E_SCRIPT_NOT_IN_FONT for an Arabic item of
  marks, spaces or punctuation alone. Thai's mai han-akat alone stands
  on a circle too (not OTW's yet), and a dagesh is put before its
  letter's vowel point (not OTW's yet).

Runs 50468585178, 50468735445 and 50469138429 (2026-12-19, Windows Server
2025 10.0.26100.34034, `cl /nologo /W3 crtlocale.c`, run as `crtlocale.exe
ucrtbase` and `crtlocale.exe msvcrt` for x64 and x86, from a workflow of
its own on branch `ci-796`): #796. The third's 64-bit output is kept; the
32-bit one is the same but for its first line. The first run ended in
ucrtbase itself (c0000005): `%.1hs` in wide output with a ".UTF8" locale,
the precision ending inside a UTF-8 character; the program no longer asks
that. What it settled: a `_locale_t` converts as its LC_CTYPE says
whatever setlocale's locale is then or later (`_get_current_locale`'s is
a copy too), NULL is setlocale's, a locale of another category converts
as "C", `_free_locale(NULL)` does nothing. `_create_locale` gives NULL
for a category outside 0-5, no name and a name it does not know;
MSVCRT.DLL knows no UTF-8, no "pl-PL" names and no language without its
country before a code page ("Polish.1250", "Polish.OCP"). Both DLLs
convert alike but for two things. MSVCRT's wcstombs in "C" with no
destination counts without looking at the characters. And MSVCRT's
narrow printf functions with a locale (`_sprintf_l`, `_snprintf_l`...)
convert `%ls` and `%lc` in setlocale's locale, not in the one given;
its wide ones (`_snwprintf_l`...) read `%hs` and `%hc` in the one given,
as the UCRT does both ways. `_vswprintf_l` takes no count in MSVCRT.
Details that are the same in every locale: wcstombs with a destination
fails only for a character among those it writes, in a code page after
writing all of them with '?'; mbtowc and mblen give -1 without touching
errno for the start of a UTF-8 character cut short, the UCRT's mbtowc
(not its mblen) fails with EILSEQ for any UTF-8 character of more than
one byte when given exactly 2 bytes, and gives U+FFFD for one past
U+FFFF; a wide character narrow output cannot say ends `%ls` (-1) but
is left out of `%lc` (errno alone tells).
Run 50481356412 (2026-12-19, the same Windows, a trimmed copy of this
workflow on branch `ci-915` running the same two commands for x64): #915.
Its output replaced the two files: the same lines, and the stream
printers once more with the file opened "wb" (`mode=wb`) and one more
format, `w_ls_fit` (`[%ls]\n` of U+00B3, ł, ж and x). Wide output to a
stream opened "wb" is the UTF-16 units in both DLLs. To one opened "w"
it is bytes, the count still the units': the UCRT converts in the locale
given as WideCharToMultiByte does, best fits and `?` (in "C" `?` past
U+00FF), and leaves errno alone; MSVCRT converts in setlocale's locale
whatever the one given is, takes best fits too (U+00B3 is `3` in 1250)
and leaves out a character with none, errno EILSEQ. Both write a line
feed as CR LF there.
Run 50496540369 (2026-12-19, Windows Server 2025 10.0.26100.34034,
image win25-vs2026 20261213.340.1, x64, on branch `ci-942`): #942, #963
and #951, `crtlocale.exe DLL streams PART` and `crtlocale.exe DLL dbcs`
for both DLLs and `oemfit.py`'s M lines; all output kept. What it
settled beyond the kept lines:
- the two DLLs translate alike. MSVCRT reports no invalid parameters,
  its `_get_fmode` gives 0 until `_set_fmode` (the UCRT's `_O_TEXT`), and
  its `_setmode` gives `_O_WTEXT` back for a descriptor in `_O_U8TEXT`;
- `_write` in text mode returns the caller's count, not the bytes with
  CRs; `_read` in text mode returns the bytes it kept and leaves what it
  dropped in the buffer behind them; a stream's buffered text written
  after `_setmode(_O_BINARY)` is still translated at fclose (not
  replayed: OTW's streams have no buffer); Ctrl+Z ends a text stream,
  and ftell after it is the whole file, the buffer's reach (not
  replayed);
- `ccs=UTF-8` writes the BOM EF BB BF, `ccs=UTF-16LE` and `ccs=UNICODE`
  FF FE; reading, a BOM wins over the `ccs=` given; `ccs=ANSI` is no
  mode (fopen NULL, EINVAL); `wb, ccs=UTF-8` is plain "wb";
- in ".932" mbtowc of a byte that is no character writes
  MultiByteToWideChar's private-use unit (0xFF: U+F8F3) before it fails,
  as ".1253" does of 0xAA, 0xD2 and 0xFF (U+F8F9, U+F8FA, U+F8FB); mblen
  gives -1 without EILSEQ for them and for a lead byte cut short;
  wcstombs with room for one byte of a two-byte character writes none of
  it, wcstombs_s with `_TRUNCATE` and room for 2 leaves the lead byte;
  wctomb_s with a size of 0 only counts;
- fgetwc of a lead byte and a line feed is the code page's default
  character (".932": U+30FB, ".936": `?`) and takes the line feed with
  it; a lead byte at the end of the file is WEOF, errno 0;
- conhost keeps the bytes a narrow input read had no room for and gives
  them to the next narrow read or peek first; a wide read, ReadConsoleA,
  ReadFile and FlushConsoleInputBuffer do not see them (the first three
  drop them, the flush leaves them), nor does
  GetNumberOfConsoleInputEvents. ReadConsoleA and ReadFile give a line's
  bytes up to the count asked, cutting a character, the rest at the next
  read.

Run 50468784227 (2026-12-19, Windows Server 2025 10.0.26100.34034 and
Server 2022 10.0.20348.6019, `cl /nologo /W3 wrap897.c user32.lib
gdi32.lib comctl32.lib`, run as `wrap897.exe menu`, `lists`, `trees` and
`activate`, x64, no manifest (comctl32 version 5), from a workflow of its
own on branch `ci-897`): #897, #898, #899 and #895. Server 2025's output
is kept, the four parts in one file; Server 2022's differs by a pixel in
some label widths. (The kept file's "(SetActiveWindow(P) gives A)" lines
said the window's handle in that run; the program now prints its name.)
What it settled:

* A menu bar lays its items out left to right and starts a new row with
  the item that would end past the bar's right edge, and with one that
  has MF_MENUBREAK or MF_MENUBARBREAK; rows are 19 (SM_CYMENUSIZE), the
  bar its rows and one line, the client area under it (never less than
  0 high: the window's bottom frame cuts the bar). The first MF_HELP
  item and those after it that are in the last row are at the bar's
  right. WM_NCHITTEST says HTMENU over all of it, between the frames.
  The rows are laid out when the window's size changes, at SetMenu and
  at DrawMenuBar (WM_NCCALCSIZE, WM_WINDOWPOSCHANGED 0x0037, WM_SIZE):
  after AppendMenu alone GetMenuItemRect already says the new row and
  the client area has not moved. Right and Left go through the items in
  their order across the rows, then the system menu; a popup opens at
  its item's left, under its item's row. AdjustWindowRectEx counts one
  row.
* A list view in list view has no vertical bar; its columns are as many
  rows as fit above where the horizontal bar goes, whether it is there
  or not (4 of 16 in 96), and WS_HSCROLL comes with the first column
  that does not fit whole: SB_HORZ counts columns, a page the columns
  that fit whole. Large and small icons have WS_VSCROLL once an item
  ends below the client area: SB_VERT counts pixels to one past the
  last item's bottom (2 under its label), a page the client's height, a
  line 21 (half the icon spacing of 43) in both, a notch of the wheel 3
  lines or as many as a page has less one. In every view the list view
  takes the thumb's place from the bar (GetScrollInfo's nTrackPos, which
  is nPos while nobody drags), not from the message, and moves by what
  the bar's position changes by: after a program's own SetScrollInfo the
  two are apart and stay so. While a thumb is dragged nTrackPos goes
  with the pointer and nPos stays what the window last set.
  LVM_ENSUREVISIBLE scrolls the least; LVM_SCROLL takes pixels (a part
  of a column or row for a whole one in list and report view).
  LVS_NOSCROLL: no bar.
* A tree view has WS_HSCROLL while a row of those expanded into view, in
  sight or not, ends right of its client area: SB_HORZ 0 to the widest
  row's end less one, a page the client's width, a line 5 pixels, a
  page the client's width less 5; it takes the thumb's place from the
  message; it keeps its own position whatever a program's SetScrollInfo
  said; scrolling down keeps the place across; TVM_ENSUREVISIBLE brings
  a label that starts left of the client area back into it.
  TVS_NOHSCROLL: no horizontal bar (the WS_HSCROLL it was made with
  goes) and no scrolling sideways.
* WS_EX_NOACTIVATE makes no difference to a click: DefWindowProc
  answers WM_MOUSEACTIVATE with MA_ACTIVATE and the window is activated
  (WM_NCACTIVATE 0 and WM_ACTIVATE 0 to the active one, WM_NCACTIVATE 1
  and WM_ACTIVATE 2 to it, the focus, then the button), owned or not, a
  tool window or not, topmost, with a caption, clicked on a child. The
  style keeps it from being activated when it is shown by SW_SHOWNA and
  the like, and SW_SHOW activates it all the same. A window's own
  answer decides: 1 activates, 2 activates and keeps the press from it,
  3 does not activate (the keys stay with the active window), 4 neither.
  A press on the active top-level window itself sends no
  WM_MOUSEACTIVATE; one on a child of it does.
Runs 50480684908, 50481261240 and 50482663237 (2026-12-19, Windows Server 2025
10.0.26100.34034, a workflow of its own on branch `ci-906`: `cl /nologo /W3
taskdlg.c comctl32.lib user32.lib gdi32.lib uxtheme.lib oleacc.lib ole32.lib
oleaut32.lib`, run as `taskdlg.exe ..\..\fonts`): #906, #907, #908. The
second run added the "ideal more" lines and the dialogs numbered 100 and
up, and printed the first run's lines again unchanged; the third added
the dialogs from 115 (no main instruction, the parts together, buttons 12
apart in width) and printed the rest again unchanged: the second's `ideal`
lines and the third's dialogs are kept (of the accessible objects, the
ones shown and not deeper than the dialog's parts).
A BS_MULTILINE button given a width breaks its label as DrawText does with
DT_WORDBREAK | DT_EDITCONTROL and answers the widest line and the lines,
not the width given; a command link's ideal size is not explained yet (its
title is not measured in the font the button was given).
A task dialog's client area is 350 wide at 96 dpi, or 2 pixels for each
unit of cxWidth, or what its row of buttons needs; a button is its label
and 36 wide, 68 at least, and as wide as the widest button that needs no
more than 12 above it; the dialog is in the middle of the work area less
its frame's left and top, whether it has an owner or not. What is not
explained: the width with TDF_SIZE_TO_CONTENT (556 for the probe's long
content), with command links (540, 531, 410) and of dialog 118 (383).

Runs 50496667160 and 50497380981 (2026-12-19, Windows Server 2025
10.0.26100, a workflow of its own on branch `ci-959`, built as above; run
as `taskdlg.exe ..\..\fonts 9` and `taskdlg.exe ..\..\fonts W`): round
959, #959, #960, #961.
A command link measures its title in "Segoe UI" 16 pixels and its note in
"Segoe UI" 12 whatever font it was given (the theme's BP_COMMANDLINK:
content margins 7 7 10 10, the arrow 20 x 20, the title #0078D7). Given
a width more than 40 (36 with the shield) its texts break into what is
left, a word too wide whole on a line but the text's last one cut to the
letters that fit, and it answers the wider of them and 40, no more than
the width given; given less, the width given. Its height is 10, the
title's lines of 21, a pixel and the note's lines of 15, 10; 41 at
least. The shield makes a push or split button 16 wider and answers
BCM_SETSHIELD with whether it was shown; BCM_SETNOTE is a command link's
only (others: 0, ERROR_NOT_SUPPORTED); BCM_GETNOTE copies what fits and
says the size needed (ERROR_INSUFFICIENT_BUFFER); BM_SETIMAGE answers
the image before.
A SysLink keeps its markup as its text, draws its links #0066CC and
underlined, sends NM_CLICK when a link is pressed and let go on it (not
on a press alone, a double click or a release elsewhere), NM_RETURN for
Return on its focused link; Tab moves through its links and answers 1
past the last. A task dialog's content and footer are SysLinks
(0x50000001) with TDF_ENABLE_HYPERLINKS, and its callback hears
TDN_HYPERLINK_CLICKED with the link's href ("" without one).
A task dialog without cxWidth is laid out 556 wide first, then made as
wide as its height there asks (about the square root of 576.8 times the
height less 4, and 4: a pixel off in one dialog of five) and laid out
again; TDF_SIZE_TO_CONTENT makes it as wide as its text, 20 and where
the text begins, up to 556; command links as wide as the widest link's
ideal width, and no dialog with them is wider than 540. Navigating to a
page with a default radio button tells the callback nothing of it; both
progress bar flags make a marquee; a progress bar is 10 above command
links.

Run 50504412777 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, a workflow of its own on branch `ci-991` with both
images, built as above; run as `taskdlg.exe ..\..\fonts T`): round 991,
#991 and #992. The width a task dialog's height asks is
⌊5 ⌊√(210 h)⌋ / 3⌋ pixels, exactly, for each of the 455 heights from 191
to 681 that one to three lines of the main instruction, lines of the
content and radio buttons make, on both images (the Server 2025 lines
are kept); a dialog too high for the work area takes the width of the
height it would have had.
Run 50505114731 (the same, again, without the heights) is the #991 part
kept in `taskdialog-windows.txt`. No task dialog's window is higher than
the work area (client 681 in 720, 689 in 728); content higher than what
is too much scrolls in a panel of its own, its text 17 narrower and a
scroll bar beside it, the rest moved up; otherwise the whole client area
scrolls, laid out 17 narrower, the bar along its right edge. The arrows
scroll 10, a page the bar's page. In a plain dialog a SysLink answers
WM_GETDLGCODE with DLGC_STATIC, and with a Tab's MSG DLGC_WANTTAB too
while it has a link to go on to (Shift held: backwards), with a Return's
DLGC_WANTMESSAGE, so Tab walks its links and Return tells NM_RETURN; a
SysLink without WS_TABSTOP is passed over. A task dialog's Tab goes OK,
Cancel, the footer's link, the content's links, OK; Shift+Tab goes into
the content's first link and out again; Return on a link tells
TDN_HYPERLINK_CLICKED.

Runs 50509448493 and 50509623542 (2026-12-19, Windows Server 2025
10.0.26100 and Server 2022 10.0.20348, built as above, run as
`taskdlg.exe ..\..\fonts X`, from a workflow of its own on branch
`ci-1010` with both images): round 1010, #1010. The second run's
Server 2025 output is kept, without the accessible objects of the
caption, the scroll bars' parts and the radio buttons R1 to R21; Server
2022's differs by its client area (689, so its panels are 8 higher). A
SysLink content (TDF_ENABLE_HYPERLINKS) scrolls in its panel as plain
content does: its window (in a CtrlNotifySink as high as it) moves by
the position, cut by the panel; Tab to a link out of sight does not
scroll. Expanded information shown in the content's area scrolls with
the content in one panel from the content's top (its place, 10 above
the information, without content) to the information's end; in the
footer's area (TDF_EXPAND_FOOTER_AREA) the whole client area scrolls. A
panel lower than 40 is none: with 40 or more the content scrolls in it,
with 39 or less the whole client area scrolls (the series: content of
40 and of 4 lines alike).

Runs 50481584825, 50482317302 and 50483337421 (2026-12-19, Windows
Server 2025 10.0.26100.34034 and Server 2022 10.0.20348.6019, `cl /nologo
/W3 trackbar916.c user32.lib gdi32.lib comctl32.lib` and the same with
`/DTRACK_V6 /Fetrackbar916v6.exe`, x64, from a workflow of its own on
branch `ci-916`): #916, the trackbar. The last run's Server 2025 output
of the plain build is kept, and of the TRACK_V6 build as
`trackbar916v6-windows.txt` (#972, from the same run's artifact; the
earlier two found the probe's own mistakes and printed more sizes); Server 2022's differs in the times of
a held press and in which of the tooltip's notifications arrive.
`crates/otw-win32-comctl/src/win32/trackbar.rs` says what it settled and
its tests replay the file. Beyond that:

* The thumb's rectangle is the one of the last layout: TBM_SETPOS and
  the TBM_SETRANGE family with wParam FALSE leave it, and so does
  TBM_SETSEL. The control lays out on a redrawing message,
  TBM_SETTHUMBLENGTH, WM_SIZE and a change of style.
* TBM_GETTIC with index -1 reads before the array (a different number
  each run).
* A press on the channel pages again by a 500 ms timer and at each
  WM_MOUSEMOVE, and looks at where the pointer really is
  (GetCursorPos), not at the message: sent presses with the pointer
  elsewhere page once.
* With TBS_TOOLTIPS the tooltip's tool has uFlags 0x63 and the parent
  of the trackbar gets the tooltip's TTN_ notifications (-530, -521,
  -522) as the tip is shown and hidden.
* Version 6 (themed) lays out differently: the thumb is 19 long (22
  with TBS_BOTH), proportionally smaller in a low control,
  and the channel's rectangle follows it; a press on the thumb says no
  TB_THUMBTRACK until it moves; TBS_NOTIFYBEFOREMOVE sends
  TRBN_THUMBPOSCHANGING before each move by a key, a page or the thumb,
  and a nonzero answer keeps the position (the WM_HSCROLL of a key
  still follows). Everything else measured is the same as version 5.

Run 50482346371 (2026-12-19, Windows Server 2025 10.0.26100.34034 and
Server 2022 10.0.20348.6019, a trimmed copy of this workflow on branch
`ci-917`: `cl /nologo /W3 tabs917.c user32.lib gdi32.lib comctl32.lib`,
`tabs917.exe > out\tabs917.txt`): #917 and #918, comctl32 version 5; the
two images printed the same. Run 50481482239 before it hung at the first
date picker (DTM_CLOSEMONTHCAL from a timer does not end the picker's own
loop while its calendar is down; Escape from SendInput does) and was
cancelled. What Windows does:

* A tab control without TCS_MULTILINE or TCS_BUTTONS whose last tab ends
  at or past its client area's right edge makes an `msctls_updown32`
  child (WS_CHILD | WS_VISIBLE | UDS_HORZ, id 1), 40 x 20 at its client
  right, its bottom 2 above the tabs' bottom; when the tabs fit again it
  is hidden where it was, not destroyed. Its range is 0 to the first tab
  from which the last one ends left of the up-down; its position is the
  first tab shown, which starts at x 2. Its UDN_DELTAPOS reaches the
  control's parent (idFrom and wParam 1); the control scrolls on the
  WM_HSCROLL (SB_THUMBPOSITION) that follows, the up-down's or a
  program's own (lParam 0 too). A tab selected (TCM_SETCURSEL, a key, a
  click, TCM_SETCURFOCUS, which selects with TCN_SELCHANGING and
  TCN_SELCHANGE) that starts before the first one shown becomes the
  first; one that ends right of the up-down's left scrolls the tabs on by
  as few as show it whole. A click at or right of the up-down's left
  selects nothing. After tabs past the new range are deleted, or the
  control is made wider, while scrolled, the tabs' rectangles and the
  up-down's position disagree until the next change: the tabs stay laid
  out from the tab shown first before (from the start when it is gone)
  while the position is brought into the new range (#969). Made wide
  enough for all, the tabs go back to the start and the position to 0;
  deleted until they fit, the position stays, and the tabs scroll from
  it again when they no longer fit. TCS_BOTTOM: the tabs end 2 above
  the client area's bottom, the up-down 2 under their top.
* TCM_HITTEST: TCHT_ONITEMLABEL (4) from one past the label's start for
  its text's width less one, the tab's whole height; TCHT_ONITEM (6) on
  the rest of the tab. A TCS_FIXEDWIDTH tab's label is in its middle.
* A header's divider is grabbed in the last quarter of the item it ends
  and the first quarter of the next item (or of the empty rest of the
  header), 8 pixels at most each; after an item of no width it is
  HHT_ONDIVOPEN but for its first pixel (HHT_ONDIVIDER).
* A tree view's row: the button's column ends where the item's parts
  start; a state image takes its list's width, an image its list's and
  3; the label rectangle is the text and 4, and TVM_HITTEST answers
  TVHT_ONITEMLABEL to one past it. The indent is at least the images'
  width and 3. Left of the parts is TVHT_ONITEMBUTTON for the whole
  button column of an item with a button, else TVHT_ONITEMINDENT.
* TB_HITTEST: a button's index (a disabled one's too); the negative of
  one more than a separator's index; off the buttons the negative of two
  more than the index of the last button of the row beside the point
  (below all rows: of the last); above the first row the count (and in
  the row of pixels under a TBSTYLE_FLAT toolbar's buttons).
* A tracking tooltip's window (not its client area) is at
  TTM_TRACKPOSITION's point, with and without TTF_ABSOLUTE; with
  TTF_CENTERTIP half the window's size up and left of it. A balloon's is
  at the point (TTF_ABSOLUTE), 16 left of it (without), half its width
  left (TTF_CENTERTIP).
* A date picker's calendar drops 1 under its client area, 2 in from its
  left; with DTS_RIGHTALIGN its right edge is 18 left of the client
  area's right. In a WS_EX_LAYOUTRTL window the picker's sides are the
  other way round on the screen and the calendar is not mirrored.

Runs 50496198507 and 50496630221 (2026-12-19, Windows Server 2025
10.0.26100.34034 and Server 2022 10.0.20348.6019, a workflow of its own
on branch `ci-968`: `cl /nologo /W3 tabs968.c user32.lib gdi32.lib
comctl32.lib` and the same with `/DTABS_V6 /Fetabs968v6.exe`): #968,
#969 and #971. The second run added the fonts' average widths, padding
set before the tabs and the balloons; its Server 2025 output of both
builds is kept (Server 2022's differs in one balloon's text width). What
it settled:

* A tab is its label's width and twice the horizontal padding (6), an
  image's width and one more padding, but never narrower than a minimum
  that follows the font: six of its average character widths and the
  padding twice (54 in the default font, 7 wide; 42 in
  DEFAULT_GUI_FONT and Tahoma 8, 5 wide; 36, 78 and 120 for 4, 11 and
  18). TCM_SETMINTABWIDTH answers that minimum at first (54 before any
  WM_SETFONT) and the last one set after; -1 brings the font's back,
  version 5 then answering the one set before, version 6 the font's.
* A tab is the font's height and 5 high, an image's and 3 when that is
  more (21 in the default font, 16 high; 35 with images 32 high). A
  TCS_FIXEDWIDTH tab with no TCM_SETITEMSIZE width is 96 wide in every
  font measured. TCS_BUTTONS buttons start at the top, are 3 higher and
  3 apart (TCS_FLATBUTTONS: 10).
* TCM_HITTEST says TCHT_ONITEMICON (2) on a tab's image, from one past
  its start for its width less one, as on the label.
* TCM_SETPADDING does not act as its arguments say (every value gave
  the same tabs; set after the tabs version 5 dropped the padding from
  the widths and version 6 changed nothing): left as it was (#980).
* A tracking balloon (version 5) is 26 wider than its line and 18
  higher and its stem; TTM_ADJUSTRECT puts 12, 9, 11 and 8 round a text
  rectangle; put with TTF_ABSOLUTE past the screen's bottom it stays
  there. Version 6's balloon is one smaller each way; two and three
  lines, a title and TTM_SETMARGIN make it higher than that rule says
  (#981).

Run 50504366329 (2026-12-19, Windows Server 2022 and 2025, a workflow of
its own on branch `ci-985`: `cl /nologo /W3 bars985.c user32.lib
gdi32.lib comctl32.lib`; the two the same but for what 2022 leaves in
WM_MEASUREITEM's itemID): #985. What it settled:

* A toolbar, a status bar and a rebar answer WM_GETFONT with "Segoe UI"
  -12 (the icon title and status font; tmHeight 15) before WM_SETFONT,
  and size themselves by it: a TBSTYLE_LIST toolbar with bitmaps of
  0 x 0 has buttons 21 high, "First" (22) 33 wide; a status bar is a
  line and 7 high, 22 (20 in DEFAULT_GUI_FONT, 23 in the System font).
* A toolbar's first row is 2 down, a TBSTYLE_FLAT one's at 0, with
  CCS_NODIVIDER or without (the divider is then non-client: a client
  area 2 lower).
* RB_HITTEST: a band's rectangle counts its right and bottom edges, the
  gripper's part reaches the gripper's right edge (0-5), the caption's
  the header's end (6-9), the chevron is its last 12 columns, not along
  the bottom edge.
* An LBS_OWNERDRAWFIXED list box sends WM_MEASUREITEM (ODT_LISTBOX, its
  id, item 0, width 0, height 16) as it is made, before CreateWindowEx
  returns, and keeps the answer; an LBS_OWNERDRAWVARIABLE one asks of
  each item as it is added.
* SendInput's absolute moves land where `x * 65536 / cx` rounded up
  says (348,381 and 350,381 exactly, 65535 and 65536 the last pixel).

Left unexplained or not done (noted in #985): a toolbar's button 1
wider than OTW's sum for a button that is not BTNS_AUTOSIZE with
bitmaps of 0 x 0 (51 for "Second" where OTW has 50), a non-list
toolbar's and a list toolbar with images' buttons 1 higher (38 and 22);
a status bar's SB_GETRECT keeping 18 for the grip in a sizable parent
even without SBARS_SIZEGRIP; a band without RBBS_CHILDEDGE as high as
its child (20, not 24), its child's right edge 4 before the band's end
or its chevron.

Run 50509578644 (2026-12-19, Windows Server 2025 and 2022, a workflow of
its own on branch `ci-1008`: `cl /nologo /W3 bars1008.c user32.lib
gdi32.lib comctl32.lib`; both printed the same): #1008, with the rows of
bars985.c above. What it settled:

* A toolbar's bitmaps are 16 x 16 until TB_SETBITMAPSIZE (the
  documentation's 16 x 15 is not what it lays out by: labelled buttons
  are 38 high, 37 after TB_SETBITMAPSIZE 16 x 15); the standard small
  images' list is 16 x 16 too. TB_SETBITMAPSIZE makes a side of 0 1,
  and before there are labels sets the buttons to the bitmaps and 7, 6,
  smaller too (0 x 0 and 1 x 1: 8 x 7; 20 x 10: 27 x 16). That 1 is the
  "1 wider" bars985.c saw: a TBSTYLE_LIST button size of 2 x 2, the
  bitmap's 1, the label and 7.
* Under the image (not TBSTYLE_LIST) a BTNS_AUTOSIZE button is the
  padding, 2 x 2 and its label wide, with an image or without.
* A status bar's last part ends 18 short of its right with
  SBARS_SIZEGRIP, and without it when its parent had WS_THICKFRAME as
  it was made (not under CCS_TOP; not a grandparent's; WS_THICKFRAME
  given later does not count); the style is not changed.
* (bars985.c's rows) A rebar band is its child and 2 x 2 high with
  RBBS_CHILDEDGE, its child's height without, the child at its top;
  the child ends 4 before the band's end or its chevron;
  RB_GETBANDBORDERS without RBS_BANDBORDERS is the header's width and
  0, 0, 0.

Not explained: a TBSTYLE_LIST toolbar's button size before it has
labels (27 x 22 as made, the bitmap's width and 27 after
TB_SETBITMAPSIZE).

Run 50546922838 (2026-12-19, Windows Server 2025 and Server 2022, a
workflow of its own on branch `ci-1038nc`, `cl /nologo /W3 nc1038.c user32.lib gdi32.lib`; both
the same but for three pixels' colours; Server 2025's kept): #1038. A window with WS_EX_LEFTSCROLLBAR (alone, with WS_EX_RIGHT,
WS_EX_RTLREADING or WS_EX_CLIENTEDGE, top-level or child) has its vertical
bar, the client area starting 17 further right and the size box (HTBOTTOMLEFT or
HTBOTTOMRIGHT in a sizing frame, HTSIZE in another) on the same side; together
with WS_EX_LAYOUTRTL it is at the right again, as with neither. An EDIT in a mirrored
parent is not mirrored but has WS_EX_LEFTSCROLLBAR (ex 0x7200), which puts
the edit's own bar at the left, as WS_EX_LEFTSCROLLBAR puts it.

Runs 50516106991, 50516485587 and 50517496642 (2026-12-19, Windows
Server 2025 10.0.26100 and Server 2022 10.0.20348, a workflow of its own
on branch `ci-1018`: `cl /nologo /W3 nc1018.c user32.lib gdi32.lib
comctl32.lib` and the same with `/DNC_V6 /Fenc1018v6.exe`; each run
added rows, the last one's output is kept, split into the nc rows and the
toolbars'; both images printed the same but for the colours of a WS_BORDER
toolbar's border): #1018, #1027 and #1028. What it settled:

* DefWindowProc's WM_NCCALCSIZE always takes the frame, the caption, the
  menu bar and a static edge, the right and bottom then put back to the
  left and top where they would pass them (GetClientRect 0, the client
  area at the frame's inside corner). The client edge is taken only when
  what the frame leaves is 4 x 4 or more, else not at all: a
  WS_EX_CLIENTEDGE window 2 or 3 wide is all client area, 4 wide 0. The
  vertical scroll bar is taken only when what is left is 17 or more wide,
  the horizontal one only when it is more than 17 high, both judged before
  either is taken, and neither when the frame leaves nothing. A child
  window's WS_THICKFRAME is 7 wide, its WS_CAPTION's frame 8; a child with
  WS_CAPTION | WS_THICKFRAME is kept at least 136 x 39.
  WS_EX_LEFTSCROLLBAR puts the vertical bar at the left (#1038).
* A toolbar without CCS_NODIVIDER takes 2 from its client area's top
  after DefWindowProc (a WS_BORDER one's client area starts 3 down), even
  when that leaves the rectangle upside down; it draws a line in
  COLOR_3DSHADOW over one in COLOR_3DHILIGHT there, in both versions. Its
  buttons are 2 down in the client area, a TBSTYLE_FLAT one's at 0
  (version 6: every one's at 0); TB_AUTOSIZE makes the client area the
  rows and 4, flat or not. CCS_NODIVIDER given or taken with
  SWP_FRAMECHANGED moves the client area and sizes the toolbar again.
* A TBSTYLE_LIST toolbar's buttons are 27 x 22 as made (not when the
  style comes later). TB_SETBITMAPSIZE of a new size makes the buttons
  the bitmap and 7 across, a TBSTYLE_LIST toolbar's the old bitmap's
  width and 4 more (labels or none), as high as the labels and bitmaps
  make them; the same size again changes nothing. WM_SETFONT,
  TB_SETMAXTEXTROWS, TB_SETEXTENDEDSTYLE, TB_ADDSTRING and
  TB_SETBUTTONWIDTH with new limits measure a toolbar without labels
  again: the bitmap and its padding, a TBSTYLE_LIST one's as if its
  label were as wide as the bitmap (twice the bitmap, 4 and 7), what
  TB_SETBUTTONSIZE gave gone and TB_SETBUTTONWIDTH's limits not applied;
  unlabelled buttons added measure nothing. TB_SETIMAGELIST(0) makes the
  bitmaps 1 x 1 (28 x 7 for a TBSTYLE_LIST toolbar from 16), and
  TB_SETPADDING's padding is the one TB_SETBITMAPSIZE adds: neither is
  modelled (#1040).

Run 50504499585 (2026-12-19, Windows Server 2025 and 2022, a workflow
of its own on branch `ci-989`: `cl /nologo /W3 lv989.c user32.lib
gdi32.lib comctl32.lib`; both printed the same): #989. What it settled:

* Large and small icons' view rectangle is their items' bounds (to 2
  past the right and bottom) and the origin's point, taken when the
  items, the window's size or the view change, not when the view
  scrolls; the bars count from its left and top. A bar is shown while
  the view is wider (higher) than the client area, or as wide and
  reaching past it; one that fits but reaches past the client area is
  given the view's range with a page of all of it, not shown, and the
  origin goes to the view's left (an item at -20,2 among large icons of
  75, bounds from -28: SB_HORZ 0..165 page 166, LVM_GETORIGIN -28,0).
  Each bar's position is the origin's place in the view, as far as the
  bar goes (the view from -68, a page of 169 of 206: position 37, the
  origin -31). The origin stays when the items come back; both bars
  going at once leave the window none (GetScrollInfo fails).
* LVM_ARRANGE skips each cell that overlaps the item placed before it
  where that one shows, scrolled by the origin: with the origin at -28
  large icons of 75 go to every other cell (21, 171, 321 in a row of
  five; one to a row of two, the "unexplained" arrangement of lv977.c),
  at -13 to every cell; a label of 111 with LVS_NOLABELWRAP sends the
  next item to the next row.
* LVA_SNAPTOGRID moves each item to its nearest cell (from its point
  less the cell's offset, half a cell or more away from 0), in the order
  LVM_ARRANGE takes them; one that finds the one before it in its row
  there or further on goes to the cell after it, past the client area
  too; with LVS_ALIGNLEFT the order is by columns but the push still
  across, so two may share a cell; LVS_AUTOARRANGE changes nothing.

Run 50504304986 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, a workflow of its own on branch `ci-980`: `cl /nologo
/W3 tabs980.c user32.lib gdi32.lib comctl32.lib` and the same with
`/DTABS_V6 /Fetabs980v6.exe`): #980 and #981. Its Server 2025 output of
both builds is kept (Server 2022's differs in one wrapped balloon's text
width). What it settled:

* TCM_SETPADDING only keeps the padding. Inserting (or deleting) a tab
  lays the tabs out again with its horizontal padding, each its label
  and twice the padding (an image and one more padding), but leaves the
  least width and the height; a new label (TCM_SETITEM), font (not the
  one it has: WM_SETFONT of SYSTEM_FONT to a control in it changes
  nothing) or image list works both out again too: six average widths
  and twice the padding, and the font's height and twice the vertical
  padding less 1 (no less than 2: 16 in DEFAULT_GUI_FONT for 0, 1 or
  2, 36 for 12), an image's and twice it less 3. TCM_SETMINTABWIDTH
  does so as well, at once in version 6, in version 5 when the tabs are
  next asked for (so tabs968's TCM_SETMINTABWIDTH -1 then
  TCM_SETPADDING 0, 0 left tabs without padding, 42 wide, 19 high). The
  label (and image) starts the padding in, no less than 2. Version 5 and
  6 agree but for TCM_SETMINTABWIDTH. Owner-drawn tabs are sized the
  same; TCM_HITTEST says TCHT_ONITEM all over them.

Run 50505513634 (the same images and branch, the probe with more titles
and, in the version 6 build, the TOOLTIP theme's fonts and margins) for
#981; its output replaced the first run's (the tabs' lines are the
same). What it settled:

* A balloon's text, title row and the margins above and below make a
  room `c` high; the window is `c` and 26 + ceil(c / 3) high, no more
  than `c` and 40 (a line of 15: 46, two 66, three 85, then 15 a line;
  in Tahoma 8, 10 high: 40, 53, 66, 80). It is 26 wider than the text
  or the title, the title's icon and the left and right margins.
  Version 5's title row is the font's height (16 with an icon of any
  size, when more) and 6, its title in the bold of the tip's font, the
  icon and 8 before title and text.
* Version 6's balloon is 25 + floor((c + 1) / 3) higher than its room,
  no more than 39, and 25 wider; its title is in the theme's
  TTP_BALLOONTITLE font, Segoe UI -16 (21 high, "Title" 29 wide), on a
  row 22 high whatever the tip's font, the icon 16 and 5 (TTI_*_LARGE:
  32 and 5) before title and text; TTM_SETMARGIN changes neither its size
  nor TTM_ADJUSTRECT. It broke one text at TTM_SETMAXTIPWIDTH 100 into
  lines 96 wide at most where DrawText's are 99.

Run 50504414120 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022, a workflow of its own on branch `ci-982`: `cl /nologo /W3
track982.c user32.lib gdi32.lib comctl32.lib` and the same with
`/DTRACK_V6 /Fetrack982v6.exe`): #982. The Server 2025 output of both
builds is kept (Server 2022's differs only in TTN_GETDISPINFOW's lParam
and a press's timing). What it settled:

* TBS_TOOLTIPS' tool has flags 63 (TTF_IDISHWND | TTF_CENTERTIP |
  TTF_TRACK | 0x40) and LPSTR_TEXTCALLBACK. The tooltip's notifications
  go to the trackbar: it writes the position in TTN_GETDISPINFOW's
  szText and passes it on to its parent (the same block, wParam its
  own handle), whose own text then shows; TTN_SHOW and TTN_POP are
  passed on too. It sends TTM_TRACKACTIVATE at the press (then, in
  version 5, TB_THUMBTRACK), and TTM_TRACKPOSITION at the middle of the
  thumb's edge a pixel outside the control; the tip's window ends up
  centred there, its edge at the control's.
* NM_CUSTOMDRAW: a paint announces only the items drawn anew since the
  last one, none when nothing changed; TBM_SETPOS, TBM_SETRANGE,
  TBM_SETSEL and TBM_CLEARTICS with a redraw, TBM_SETTICFREQ, the keys
  and the thumb dragged draw at once (the control is valid afterwards);
  the same without a redraw leave all three items for the next paint;
  TBM_SETTIC, WM_ENABLE (channel and thumb in version 5, all in 6), the
  focus, a new size or style, WM_SYSCOLORCHANGE and WM_SETTINGCHANGE
  invalidate it (version 6 also WM_THEMECHANGED and the thumb pressed,
  which it says CDIS_SELECTED). CDDS_POSTPAINT has the thumb's item when
  the thumb was drawn anew, else item 0.
* The wheel never sends TRBN_THUMBPOSCHANGING, in either version, and a
  parent that would refuse changes nothing.
* (From trackbar916's pictures, read again: a WS_EX_LAYOUTRTL trackbar's
  pixels read through its mirrored DC are the plain picture's; there is
  no tick a pixel off.)

Run 50509676969 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, a workflow of its own on branch `ci-1004`: `cl /nologo
/W3 track1004.c user32.lib gdi32.lib comctl32.lib` and the same with
`/DTRACK_V6 /Fetrack1004v6.exe`): #1004. Server 2025's output of both
builds is kept (Server 2022's is the same but for COLOR_HIGHLIGHT and
the tooltip's uninitialised uItemState). What it settled:

* Every paint sends the parent WM_CTLCOLORSTATIC (wParam a DC, lParam
  the trackbar) before NM_CUSTOMDRAW's CDDS_PREPAINT, in both versions;
  the brush it answers is not used (the background stays COLOR_BTNFACE).
* Version 6's TBS_TRANSPARENTBKGND asks the parent for its background
  after that: WM_ERASEBKGND (lParam 0), then WM_PRINTCLIENT (PRF_CLIENT),
  the DC's viewport origin moved by the control's place in the parent
  (-10,-10 for a control at 10,10); version 5 ignores the style.
* WM_PRINTCLIENT and WM_PAINT with a memory DC's handle draw the same
  pixels as the screen's, the parent asked as for a paint (with a DC of
  the control's own, not the one given); WM_PAINT with a DC leaves the
  window invalid.
* The tooltip's NM_CUSTOMDRAW (CDDS_PREPAINT, uDrawFlags 420 when it
  measures, 20 when it draws) goes to the trackbar, which passes it on to
  its parent (wParam and idFrom the trackbar) and answers 0 whatever the
  parent answered.
* Version 6's thumb: TUS_HOT under the pointer, TUS_PRESSED held,
  TUS_DISABLED, drawn as normal with the focus; the pointed parts are 11
  x 19, their last five lines 11, 9, 7, 5, 3 wide with end pixels half
  the thumb's colour and half what is under them; TBS_BOTH's block a
  pixel narrower and shorter than the thumb's rectangle; each centred in
  the rectangle. The channel and ticks do not change with the state. The
  focus rectangle is DrawFocusRect's (the edge's pixels with x + y odd
  inverted) in both versions.

Runs 50505602664, 50506224320 and 50507401205 (2026-12-19, Windows Server
2025 10.0.26100 and Server 2022 10.0.20348, a workflow of its own on
branch `ci-984`: `cl /nologo /W3 tree984.c user32.lib gdi32.lib
comctl32.lib` and the same with `/DTREE_V6 /Fetree984v6.exe`): #984.
The last run's Server 2025 output of both builds is kept (Server 2022's
is the same but for version 6's pictures, its theme's shades). What it
settled:

* A TVS_CHECKBOXES tree makes a state image list of its own (three
  images: none, unchecked, checked; 16 x 16 in version 5, 13 x 13 in
  version 6) at its first paint, or when SetWindowLong adds the style;
  not when it is made or filled. A program's list set before stays;
  set to none, the next paint makes another.
* An item inserted without a state image gets state image 1, and so
  does every item without one when the style is added; taken off, the
  states stay.
* A click on a box tells NM_CLICK and then, unless that was answered
  with nonzero, toggles the box (1 to 2, 2 to 1, 3 to 2; none stays
  none) without selecting the item; the space bar toggles the selected
  item's after TVN_KEYDOWN. Version 6 first tells
  NM_TVSTATEIMAGECHANGING (nonzero: no toggle), and tells
  TVN_ITEMCHANGING and TVN_ITEMCHANGED round every state change (the
  toggle, TVM_SETITEM, the two items of a selection, in any tree;
  TVN_ITEMCHANGING answered nonzero keeps the state, but the selection
  goes on). A real click on a label tells NM_CLICK before
  TVN_SELCHANGING. Enter tells NM_RETURN after TVN_KEYDOWN.
* Version 5 draws a state image at the bottom of its row, version 6 in
  its middle, 3 into the 16 pixels a check box keeps; version 6's hit
  test of a check box tree runs 3 to the right left of the image.

Run 50547136013 (2026-12-19, Windows Server 2022 and 2025, a workflow
of its own on branch `ci-1066w107`, each probe built as `cl /nologo /W3
NAME.c user32.lib gdi32.lib comctl32.lib uxtheme.lib` and again with its
version 6 define; Server 2022 the same but for a few text widths a pixel
apart, Server 2025's output kept; run 50548981909 the same with
`lv1066.c`'s round 2): `tree1037.c` for #1037. What it settled:

* A tree's horizontal bar goes by the widest row it has measured, not
  the widest it shows: a label made wider than the tree and short again,
  deleted, or the rows under a collapsed item leave the bar and its range
  (SB_HORZ 0..206) as they were. The widest row is taken again from the
  rows shown after WM_SETFONT, TVM_SETINDENT (the same indent too),
  TVM_SETIMAGELIST and TVS_NOHSCROLL taken off, and when the row deleted
  or collapsed away is the widest (a wide item added and deleted: no bar).
  TVS_NOHSCROLL given leaves the bar.
* Version 5 measures a label TVM_SETITEM changes but shows or hides the
  horizontal bar only at a change that sizes the tree (WM_SIZE,
  TVM_SETITEMHEIGHT, an expand or collapse, an insert or delete): a label
  made wider than the tree brings no bar until then, nor do a paint,
  TVM_SELECTITEM, TVM_ENSUREVISIBLE, TVM_SORTCHILDREN or the scroll
  messages. Version 6 shows it at once.

The same run and run 50548981909 (its round 2), `lv1066.c` for #1066
(Server 2022 the same but for text widths):

* Version 6's small icons are in rows of the font's cell (tmHeight) and
  4, or the images and 1 where that is more: 19 for Segoe UI 9 (15) with
  images of 16 or none, 33 with images of 32, 17 for Tahoma 8 (13) with
  images of 16. Their bounds are 2 under the point and a row high; with
  the Explorer theme they are the images alone where the images and 1
  are at least the cell and 4, else the cell and 4, and the rows a pixel
  more (Segoe UI 9: 20 apart, bounds 19, with images of 16; 19 and 18
  with images of 18). The Explorer theme's image rectangle is 4 wider,
  the label after it, though LVM_HITTEST finds the image and label as
  without it, down to the next row; without images (and no Explorer)
  everything is 2 right of the point. Version 5's rows are the cell or
  the images, and 1.
* The view reaches 4 past the bounds (LVM_GETVIEWRECT 0 0 160 44 for two
  rows ending at 40; version 5 answers the client area while the items
  fit); LVM_GETORIGIN is 2 above SB_VERT's position (0,-2 as made); a
  line down is 21 pixels (version 5: 29); LVM_ENSUREVISIBLE puts the
  item's bounds' bottom on the client's. List and report views keep
  their rows of 17 and 19.

Runs 50595958751 to 50596666966 (2026-12-20, Server 2022 and 2025, the
same but for text widths), `lv1066.c`'s rounds `lv1087`, `lv1087b` and
`lv1087c` for #1087:

* A list with no font set uses the icon title font (Segoe UI 9, cell
  15; WM_GETFONT answers its handle, and WM_SETFONT of 0 goes back to
  it); the theme names no font for ListView (GetThemeFont
  ERROR_NOT_FOUND). WM_SETFONT of the handle WM_GETFONT gave draws in
  the system font: the list deletes its own font as it takes another.
* So the rows of 19 and bounds of 18 in the list's own font with the
  Explorer theme are not another font but another moment: version 6
  measures the small icons' rows when the list is made (without the
  theme, which SetWindowTheme gives only afterwards) and again at
  WM_SETFONT (of any font or none), LVM_SETIMAGELIST of small images
  of another height (not another list of the same height, not none) or
  of another state list, LVS_EX_CHECKBOXES turned on (and
  WM_THEMECHANGED while they are on), a change of view, and
  WM_SETTINGCHANGE of SPI_SETICONTITLELOGFONT or of nothing named while
  the list has its own font, each time with the theme as it is then;
  not at SetWindowTheme or WM_THEMECHANGED otherwise, nor at sizing,
  items, LVM_ARRANGE, LVM_SETICONSPACING, other extended styles or
  paint. The bounds follow the theme at once: with it a pixel less than
  the rows (rows of 20 and bounds of 20 after the theme is taken away).
* Small images set to none keep the old images' room (LVM_GETITEMSPACING
  112 wide, the image rectangle 16 or 20 wide). The other views do not
  change with the theme. Version 5 is the same with and without it.

The same run, `tb1040.c` for #1040 (Server 2022 and 2025 the same):

* TB_SETPADDING answers the old padding (7 x 6 at first), and a side of
  -1 keeps it; the buttons keep their size until something sizes them,
  and then the padding takes 7 x 6's place everywhere: TB_SETBITMAPSIZE
  20 x 10 makes buttons 40 x 20 with a padding of 20 x 10 (a TBSTYLE_LIST
  toolbar's 60 x 20, the old images' 16 and 4 more), TB_SETBUTTONSIZE 5 x
  5 36 x 26, labelled buttons 13 wider and 4 higher than with 7 x 6.
* TB_SETIMAGELIST does what TB_SETBITMAPSIZE of the list's images does,
  and of 1 x 1 for no list: 8 x 7 buttons (8 x 23 with a line of labels,
  a TBSTYLE_LIST toolbar's 36 x 7 after a list of 24); BTNS_AUTOSIZE
  buttons keep the widths they had. The standard small images added
  after TB_SETBITMAPSIZE make the images 16 x 16 again (23 x 22, a
  TBSTYLE_LIST toolbar's the old width and 4 more across), and
  TB_GETIMAGELIST gives the list they went into.
* Version 6 puts the first row at 0 in every style (version 5: 2, a
  TBSTYLE_FLAT toolbar 0); otherwise the two versions agree but for
  WM_SETFONT, after which version 6's labelled buttons keep their width.

Run 50529942212 (2026-12-19, Windows Server 2025 10.0.26100, a workflow
of its own on branch `ci-1058`: `cl /nologo /W3 lv1058.c user32.lib
gdi32.lib comctl32.lib uxtheme.lib` and the same with `/DLV_V6
/Felv1058v6.exe`; run 50529455405 before it printed the same without
round 2): #1058. What it settled:

* Small icons with images of 16 are cells of 112 in both versions, with
  either font, themed or not, whatever the labels: WinForms' list of 140
  x 80 (136 inside) lays its three items one to a row, two go across
  from 230, three at 360. Version 5's rows are 17 apart; version 6's 19
  (20 with the Explorer theme), the bounds 2 under the position.
* Shift with End, Home, an arrow or a click selects from the selection
  mark: in version 5's icon views the rectangle of the grid's cells the
  mark and the item span (rows of two, mark 1, Shift+End to the last of
  six: 1 3 5), in version 6 every item between them by index (1 to 5).

Run 50496805347 (2026-12-19, Windows Server 2025, a workflow of its own
on branch `ci-977`: `cl /nologo /W3 lv977.c user32.lib gdi32.lib
comctl32.lib`): #977, #975 and #978. What it settled:

* Items added take their places only when the list is next asked where
  they are (LVM_GETITEMRECT, LVM_GETITEMPOSITION, the paint), not on
  LVM_GETITEMCOUNT, LVM_GETVIEWRECT, LVM_GETORIGIN or UpdateWindow; each
  takes the first cell no item overlaps from the one after the last
  taken, or from the first after an item was moved.
* LVM_GETITEMPOSITION is a large icon's image's corner (21,2 in a cell
  of 43 at 0,0), a small icon's or list-mode item's cell's corner, a
  report row's image's (2 and the row's top). LVM_SETITEMPOSITION(32)
  answers TRUE in large and small icons and in report view (where it
  changes nothing), FALSE in a list and for no such item; -1,-1 is a
  point like the others.
* LVM_ARRANGE (FALSE in a list and in report view) and LVS_AUTOARRANGE
  take the items in the order of their points: y divided by the cells'
  height rounded toward 0, then x (LVS_ALIGNLEFT: x by the width, then
  y).
* A large icon's label stays on one line, its text and 4 wide, while
  its text is no wider than the spacing less 4; wider, it breaks into
  lines of that room, as wide as its widest line and 4, on 2 lines at
  most unless its item has the focus, and a single word wider than the
  room stays on one line (cut) unless focused. Lines are 15 apart, a
  label of n lines n * 15 + 2 high, one of LVS_NOLABELWRAP 15.

Run 50481418143 (2026-12-19, Windows Server 2025 10.0.26100.34034 and
Server 2022 10.0.20348.6019, a workflow of its own on branch `ci-921`:
`cl /nologo /W3 lvicon927.c user32.lib gdi32.lib comctl32.lib`, and
labels890.c built both ways as above): #918's list view lines, #921 and
#927. Both images printed the same lvicon927 output and the same
"narrow" lines. What it settled:

* A list-mode label has the room of its rectangle less 4 in both
  versions of comctl32 (#921): version 5 keeps the longest start of the
  text whose GetTextExtentPoint32W width with "..." is that at most and
  draws it with TextOut ("AVATAR T...", 93, in columns of 97 to 106);
  version 6 draws what DrawText's DT_END_ELLIPSIS makes of the text in
  that room, which keeps the longest start whose own kerned line and
  the dots' width fit ("AVATAR T..." from a column of 93: 74 and 15,
  though the cut text's DT_CALCRECT is 87, the T and the dot kerning).
* Large icons are their image list's images and 43 apart each way (43
  with no image list, 59, 75 and 91 with images of 16, 32 and 48), or
  LVM_SETICONSPACING's spacing (it answers the one before; -1 is the
  default again, 0 x 0 changes nothing). The icon rectangle is the image
  and 8 either side, 2 above and below, in the middle of the cell's
  top; the label its text and 4 wide, a row and a pixel high, 2 under
  it; LVIR_BOUNDS and LVIR_SELECTBOUNDS both. A list view's item is its
  whole cell, its icon the image list's width (nothing without one) and
  its label the rest; its columns are 96 and the image wide for narrow
  labels, or LVM_SETCOLUMNWIDTH's width (column 0, over 0; anything
  else, and large or small icons, answer 0); with LVS_NOSCROLL each
  column has one item.
* Large and small icons are as many to a row as their cells fit in the
  client area without its vertical bar (with LVS_ALIGNLEFT: to a column
  of its height without the horizontal bar), so the last of a row may
  end under the bar: the view is to 2 past the furthest item's right
  and bottom, and each bar is there while that is past the client area
  (SB_HORZ 0..130 page 129 for 30 large icons in 150 x 100). A line of
  either bar is half the large icons' spacing that way, in both views.
* Every item has a place of its own: nothing moves when the view is
  resized or the spacing changes, but with LVS_AUTOARRANGE or at
  LVM_ARRANGE; an item added later goes to a free place (not the next
  cell), and LVS_ALIGNLEFT filled item by item puts the items after the
  bar came one to a column. OTW keeps the number of items to a line
  from when they were first shown, not each place.
* The view moves by what its bar moves, from where it is: after a
  program's own SetScrollInfo(SB_VERT, 50), SB_LINEUP leaves the bar at
  29 and LVM_GETORIGIN at 0,-21. A bar that is not shown still scrolls
  (WM_HSCROLL SB_RIGHT goes 100 across with no horizontal bar: its
  range is the default 0..100), which OTW does not do.
* Not modelled: labels that break into lines (a label wider than the
  cell less 1 wraps at spaces, 2 lines of 16; one word is cut to the
  cell), LVS_NOLABELWRAP's labels and their negative origin, small
  icons' cells (96 and the image wide, an item's icon at its cell's
  left with no margin; OTW's are as wide as their labels and, in rows,
  still fill the client area again whenever it changes, with no
  horizontal bar), a list view's column measured again after a
  change of view (51 for a label of 39), LVM_GETTOPINDEX of icons
  scrolled out of their items, the 2 pixels LVM_ENSUREVISIBLE goes
  across for the last item.

Runs 50481279292, 50481463548, 50481603954 and 50481905052 (2026-12-19,
Windows Server 2025 10.0.26100.34034 and Server 2022 10.0.20348.6019,
`cl /nologo /W3 track925.c user32.lib gdi32.lib`, run as `track925.exe`,
x64, from a workflow of its own on branch `ci-925` with both runners in
a matrix): #925 and #922. The last run's Server 2025 output is kept;
Server 2022's differs in the work area's height and in a popup menu's
widths and its separator's height. What it settled:

* A window's size is held when it has WS_THICKFRAME or is neither
  WS_POPUP nor WS_CHILD; a WS_POPUP or WS_CHILD window without a sizing
  frame, captioned or not, a tool window or not, takes any size and is
  sent no WM_GETMINMAXINFO.
* DefWindowProc's WM_WINDOWPOSCHANGING does it, for a placement without
  SWP_NOSIZE (also one that asks for the size the window has): it sends
  WM_GETMINMAXINFO and writes the held size into the WINDOWPOS. A
  window that answers WM_WINDOWPOSCHANGING itself, and
  SWP_NOSENDCHANGING, get the size asked for. MoveWindow,
  DeferWindowPos and SetWindowPlacement are held like SetWindowPos.
* WM_GETMINMAXINFO comes filled in: ptMaxSize the screen (a child's: its
  parent's client area) and the window's two frames, ptMaxPosition
  minus a frame, ptMinTrackSize SM_CXMINTRACK x SM_CYMINTRACK (136 x 39:
  a caption over a client area 120 wide) for a captioned window, the two
  frames for a tool window (16 x 16) and an uncaptioned one (14 x 14: a
  sizing frame without a caption is 7), ptMaxTrackSize SM_CXMAXTRACK x
  SM_CYMAXTRACK (the screen, two frames and 4: 1044 x 788).
  DefWindowProc changes nothing in it.
* The held size is no more than ptMaxTrackSize and no less than
  ptMinTrackSize, the smallest winning (at least 500 x 400 and at most
  150 x 120: 500 x 400), nor less than a floor the window cannot lower:
  136 x 39 for a window with either bit of WS_CAPTION (WS_POPUP |
  WS_THICKFRAME | WS_BORDER too), 42 x 39 for a tool window with a
  system menu and 20 x 39 without, 14 x 14 without a caption.
* CreateWindowEx sends WM_GETMINMAXINFO to the same windows, after
  HCBT_CREATEWND and before WM_NCCREATE (whose CREATESTRUCT still says
  the size asked for), and holds the size between what the window left
  there, with the two frames as the only floor: a window that says 20 x
  20 is made 20 x 20 and held to 136 x 39 at its first SetWindowPos; a
  tool window is made 16 x 16.
* MenuItemFromPoint: the item whose rectangle (GetMenuItemRect's) holds
  the point; an open popup menu's whatever the window given (its owner,
  none, the popup's own, the desktop), a separator and a grayed item
  like any other, -1 on the popup's edge; a menu bar's only for the
  window that has it; -1 for a popup menu that is not open, for no menu
  and for what is no menu.

Runs 50481723269 and 50483223736 (2026-12-19, Windows Server 2025
10.0.26100.34034, a trimmed copy of this workflow on branch `ci-929`,
`cl /nologo /W3 uspprobe.c usp10.lib gdi32.lib user32.lib`, run as
`uspprobe.exe ..\..\fonts justify60` and `... narrow60`): #929, #930 and
#931. `zero60`: the uJustification ScriptShape gives zero-width
characters (a joiner in a Latin, Cyrillic, Greek, digit or punctuation
item: none, fZeroWidth, a cluster of its own; every glyph of a control
item: SCRIPT_JUSTIFY_BLANK; a Hebrew item's joiner differs from font to
font: DejaVu Sans keeps a glyph in the letter's cluster, Tahoma and
Segoe UI drop it). `sj60`: 2400 ScriptJustify lines with a blank or a
character that is a diacritic before a KASHIDA, SEEN or SEEN_M, each in
a child process ended after a second without progress (215 never
returned: those where that blank is the only taker); 1000 narrower
lines with fDiacritic and fZeroWidth. `drawn60`: ScriptTextOut with
piJustify against every layout of kashida glyphs: the narrower kashida
is the last but one, and a space of an Arabic item gets none.
`nokashida60`: none of 42 faces on the runner has Arabic letters and no
kashida glyph, so what SSA_FIT and GCP_KASHIDA do with such a font
stays unmeasured. Kept in
`crates/otw-win32-core/src/win32/testdata/justify{929,930}-windows.txt` and
`crates/otw-win32-dwrite/src/win32/usp10/testdata/{zero60,drawn60}-windows.txt`.

`uspprobe.exe FONTS bidi60`, `bidi60b` and `bidi60c` (#914, #920; runs
50481309882, 50482740003 and 50484299033, each from a throwaway branch
with only that step) print ScriptItemize's items for numbers under
fDigitSubstitute and fOverrideDirection in five languages (`state60`
lines), and for texts with embedding codes and brackets written as
patterns (`bidi60` lines; `decode60` in uspprobe.c names the letters):
the 716 texts #834 gave DirectWrite, every sequence of up to five
embedding codes and PDFs with a letter pair after each, nests of 1 to
130 embeddings and of up to 600 brackets, neutrals and numbers beside
each code. Uniscribe embeds to level 29 at most, ignores a code that
repeats the one before it and a PDF after a PDF, pairs brackets only
when all of them nest properly and at most 100 deep, and has European
digits at level 2 with fDigitSubstitute whatever the language. The
lines are kept in `crates/otw-win32-dwrite/src/win32/usp10/testdata/`
as `state60-windows.txt` and `bidi60*-windows.txt` (of `bidi60b`: the
sequences of up to three codes, and four of the nests).

`uspprobe.exe FONTS r945 NOKASHIDA.ttf` (run 50498365137, 2026-12-19,
Windows Server 2025 10.0.26100, from a throwaway branch with only that
step; `nokashida945.py` makes the font, DejaVu Sans with U+0640 out of
its cmap) and `uspprobe.exe FONTS r949 "FAMILY=PATH"...` (run
50501749961; `rlig949.py` makes DejaVu Sans with a `rlig`, `dlig` or
`zzzz` feature added to its Hebrew script) print: bet with every one, two
and three of 23 Hebrew points and accents (`marks945`, #948), the Hebrew
fonts' tables, feature tags and points with no letter (`fonts945`, #949:
Windows draws no dotted circles in Tahoma, Arial, Times New Roman,
Segoe UI, Courier New, Microsoft Sans Serif and Calibri, and does in
DejaVu Sans, Liberation Sans, Lucida Sans Unicode and the three modified
DejaVu Sans, so a `rlig` feature is not what decides it),
SCRIPT_PROPERTIES of every script and the items of variation selectors
(`props945`, `vs945`, #950), bracket pairs two and three embeddings deep
(`bidi60`, #974), GCP_KASHIDA and SSA_FIT in the font with no kashida
(`kashida`, `sweep5`, #946) and ScriptJustify with two diacritics before
a kashida letter (`sj945`, #943; 13203 lines, none hung). Kept in
`crates/otw-win32-dwrite/src/win32/usp10/testdata/` as
`hebrew948-windows.txt`, `vs950-windows.txt` and
`bidi60d-windows.txt`, and in
`crates/otw-win32-core/src/win32/testdata/` as
`nokashida946-windows.txt` and `justify943-windows.txt`.

Run 50496517569 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, `user940.c` built both ways, from a workflow of its own
on branch `ci-940` with both runners in a matrix): #938, #939, #940,
#941, #953 and #954. Server 2025's output is kept; Server 2022's differs
in the work area's height (728) and in the uninitialised item number an
owner-drawn fixed combo's second WM_MEASUREITEM carries. What it settled:

* SetCapture tells the window that had the mouse WM_CAPTURECHANGED with
  the new holder in lParam, after the capture moved; a window that takes
  it again is told too (lParam itself); SetCapture(0) is ReleaseCapture.
  A hidden window keeps it; a disabled one gets WM_CANCELMODE, whose
  DefWindowProc lets it go.
* A popup menu's owner has the capture from after WM_ENTERMENULOOP to
  before WM_EXITMENULOOP (the old holder told, lParam the owner; the
  owner told at the end, lParam 0). The move/size loop leaves GetCapture
  at none but tells the window WM_CAPTURECHANGED (lParam 0) at its end
  (and a caption drag once before it starts); SC_MOVE from the keyboard
  did nothing while a child of the window had the capture (why was not
  measured). A window's own
  scroll bar has the window hold the capture while it is pressed, a
  scroll bar control holds it itself; both let it go before SB_ENDSCROLL.
* A single-selection list box's LB_SETCARETINDEX moves the caret only
  while nothing is selected (0), else answers LB_ERR; LB_SETCURSEL -1
  leaves the caret where the selection was. A list of several selected
  moves the caret (and LB_GETCURSEL with it), LB_SETCURSEL answers
  LB_ERR there.
* Without comctl32 6 a combo made no higher than its field drops a list
  of no row, CB_GETMINVISIBLE and CB_SETMINVISIBLE answer 0; with it
  CB_GETMINVISIBLE is 30 and a list with items drops as many rows as it
  has, up to that (CB_SETMINVISIBLE changes it), whatever height the
  combo was made with; an empty one, and CBS_NOINTEGRALHEIGHT, as
  without it.
* The wheel turned over a closed combo is its Down or Up key (one item a
  notch); a dropped combo hands it to its list, which does nothing with
  it. An owner-drawn combo asks WM_MEASUREITEM for its field (item -1)
  as it is made, then once for its rows (fixed) or for each item added
  (variable). The dropped list is a WS_CHILD of the desktop, no owner.
* CreateWindowEx gives a window that is neither WS_POPUP nor WS_CHILD
  WS_CAPTION and WS_CLIPSIBLINGS, a WS_POPUP one WS_CLIPSIBLINGS, before
  WM_NCCREATE (whose CREATESTRUCT still says what was asked);
  WS_EX_WINDOWEDGE is there exactly when the style has WS_DLGFRAME or
  WS_THICKFRAME or the ex style WS_EX_DLGMODALFRAME, already in
  HCBT_CREATEWND's CREATESTRUCT (a top-level window without either gets
  it with its caption). SetWindowLong(GWL_STYLE) keeps WS_CLIPSIBLINGS
  on a top-level window; SetWindowLong(GWL_EXSTYLE) puts
  WS_EX_WINDOWEDGE by the same rule.
* The sizing drag and the keyboard Size send WM_GETMINMAXINFO once,
  after WM_SYSCOMMAND and before WM_ENTERSIZEMOVE, and hold the edge
  being dragged so the window stays between ptMinTrackSize and
  ptMaxTrackSize (the far edge stays). Maximizing sends WM_GETMINMAXINFO
  (every window, a WS_POPUP one too) and places the window at
  ptMaxPosition, ptMaxSize, held at WM_WINDOWPOSCHANGING like any
  placement; a top-level window that is not WS_POPUP and whose held
  rectangle starts at or above the screen's corner and is at least as
  large as the screen ends up over the work area with its frame outside
  it instead.

Run 50504287109 (2026-12-19, Windows Server 2025 10.0.26100.34034 and
Server 2022 10.0.20348, `cl /nologo /W3 items979.c usp10.lib`, from a
workflow of its own on a throwaway branch): #983 and #988. The two
images' `vs979` lines are the same; of the `q979` lines 172 differ
(newer characters Server 2022 has no script for, and U+2B1B, script 88
on Server 2022 only); Server 2025's are kept.

Run 50504955567 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, `user940.c` built both ways and run as `user940.exe 994`
and `user940v6.exe 995`, from a workflow of its own on branch `ci-994`):
#994 to #998. Server 2025's output is kept; Server 2022's differs in the
work area, in the window above a dropped list, in an extra
WM_WINDOWPOSCHANGING (SWP_FRAMECHANGED) as a drag is cancelled with the
outline, and it has no 0x80000 in the flags of the placements during a
full drag. What it settled:

* The move/size loop: WM_SYSCOMMAND (SC_MOVE | HTCAPTION, SC_SIZE | the
  WMSZ edge), for a caption WM_CAPTURECHANGED, then WM_GETMINMAXINFO (a
  move too) and WM_ENTERSIZEMOVE; a WM_MOVING or WM_SIZING (wParam the
  WMSZ edge) with the window's rectangle on the screen for each pointer
  move, two for each key of the keyboard's Move and Size (11 pixels a
  key at 1024 x 768; a Size's first key picks the edge and moves
  nothing); the window may change the rectangle, and a move goes on
  from what it left by as far as the pointer moved, a size from where
  the loop began. With SPI_GETDRAGFULLWINDOWS the window is placed there
  at once (SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER) when it
  differs from where it is; at the end WM_CAPTURECHANGED (lParam 0),
  one more placement (SWP_NOZORDER | SWP_NOOWNERZORDER, SWP_NOSIZE too
  for a full drag's move; where the loop began after Escape) whether or
  not anything changed, and WM_EXITSIZEMOVE.
* The wheel goes to the window under the pointer whoever has the
  capture (a child, the window itself), and DefWindowProc passes it to
  the parent; over the desktop none of the program's windows gets it.
* A child maximized is asked WM_GETMINMAXINFO with its parent's client
  area grown by its frame (WS_BORDER 1, WS_THICKFRAME 7, a caption 8;
  none: the client area at 0,0, a least track size of 2 x 2) and placed
  so (SWP_FRAMECHANGED | SWP_STATECHANGED), WS_MAXIMIZE, show state 3;
  it stays so when the parent is resized, SetWindowPos changes its size
  and leaves it maximized, and SW_RESTORE puts it back where it was.
* A drop-down combo's list is a WS_CHILD of the desktop with no owner
  (GetParent and GA_PARENT the desktop, GA_ROOT itself, GA_ROOTOWNER the
  desktop, GWLP_HWNDPARENT 0), found by EnumWindows and not by
  EnumChildWindows of the combo's parent, WS_EX_TOOLWINDOW, made
  WS_EX_TOPMOST while dropped; comctl32 6's the same. A CBS_SIMPLE
  combo's is a child of the combo.
* A variable owner-drawn combo (and list box) keeps each item's height
  as its parent answered WM_MEASUREITEM when the item was added
  (CB_INSERTSTRING asks with the item's new number); CB_GETITEMHEIGHT
  and LB_GETITEMHEIGHT answer it, LB_ERR past the last item;
  CB_SETITEMHEIGHT changes one item's; LB_GETITEMRECT stacks the items
  from the top item (negative above it), LB_ITEMFROMPOINT below the last
  row answers the last item the client area shows, with HIWORD 1.

Runs 50509428693 and 50510770440 (2026-12-19, Windows Server 2025
10.0.26100.34034, `items979.exe`, `items979.exe m1002`, `items979.exe
e1002` and `uspprobe.exe FONTS r1002 LIST` with `circle1002.py`'s fonts,
from a workflow of its own on the throwaway branch `ci-1002`): #1002 and
#949. What they settled:

* ScriptItemize with fMergeNeutralItems and no SCRIPT_STATE merges by
  script alone: punctuation (scripts 2 and 3) and European digits (4)
  take the script of what is before them unless that is right to left
  (Hebrew, Arabic, an Arabic-Indic number), else of the first other
  character after them; "a.b", "a1b" one Latin item, alef "." alef three
  items. The Latin-1 and spacing-modifier symbols and U+202F are Latin,
  U+2061 to U+2064 and U+206A to U+206F of the control script (23), the
  unassigned code points of script 0, the emoji of script 195 (its
  SCRIPT_PROPERTIES and `latn` tag as script 88's).
* Uniscribe puts a dotted circle under a Hebrew point with no letter in
  every font whose GSUB and GPOS both list `hebr`, and in no other;
  Tahoma's, Arial's and Segoe UI's GSUB take it out again with
  ligatures of the circle and a point: without those ligatures Tahoma
  shows the circle, and DejaVu Sans with one added does not.

Runs 50510770440, 50511538084 and 50511844354 (2026-12-19, Windows
Server 2025 10.0.26100.34034, `uspprobe.exe FONTS sj1002`, `sj1002b`
and `sj1002c`, from a workflow of its own on the throwaway branch
`ci-1002`; 26424 lines, none hung): #943. Two kashida points with one
taker (the first diacritic before a KASHIDA, SEEN or SEEN_M, that the
word before them gives its width to as well): the second is no point
at all when it is in the line's last word, and a point whose share is
lost when another word follows.

Run 50517668098 (2026-12-19, Windows Server 2025 10.0.26100.34034,
`uspprobe.exe FONTS sj1012`, from a workflow of its own on the throwaway
branch `ci-1012`; 6000 lines, none hung): #943. With no kashida used, a
diacritic with a blank's class that takes the kashida of the letter after
it: past the blanks' limit with no character, every blank has the limit
and the diacritic's goes with the rest to the other blanks; one with a
character's class counts among the characters for the rest's quarter
though it takes nothing. 291 of the lines differed from the rule before.

Runs 50509662092, 50510136646 and 50510467198 (2026-12-19, Windows
Server 2025 10.0.26100 and Server 2022 10.0.20348, a workflow of its own
on branch `ci-1003`: `cl /nologo /W3 tips1003.c user32.lib gdi32.lib
comctl32.lib uxtheme.lib` and the same with `/DTIPS_V6
/Fetips1003v6.exe`): #1003, #1009 and #1007. The first run's version 5
tips never showed (a TTTOOLINFOW of Windows 10's size; the probe uses
TTTOOLINFOW_V1_SIZE since); the third added the sizing cursors. Server
2025's output of the third is kept; Server 2022's differs only in Segoe
UI's widths (one wider for "maximum"). What it settled:

* comctl32 6 does not break a tip's lines with DrawText's DT_WORDBREAK.
  It measures the whole rest of the text on one line (DT_CALCRECT |
  DT_SINGLELINE | DT_NOPREFIX | DT_EXTERNALLEADING | DT_EXPANDTABS) and,
  while that is wider than TTM_SETMAXTIPWIDTH, drops its last word, and
  when one word is left its last character, one at a time; the next line
  starts after the space it broke at (or inside the word). Balloon and
  standard tips alike. The window is sized for those lines; as it paints
  it cuts them again the same way at the widest line and 2, so a tip may
  draw fewer lines than it is high for ("fence" and "again" at 60 drawn
  as "fence again"). Version 5 makes one DrawText DT_WORDBREAK call.
* A tip shown for the pointer has its window's corner at the pointer's
  x and as far below it as the cursor reaches below its hot spot (the
  lowest row its AND or XOR mask draws, less the hot spot's y): IDC_ARROW
  +18, IDC_IBEAM +8, IDC_HAND +23, IDC_SIZEWE +5; versions 5 and 6 alike.
  (IDC_CROSS, IDC_WAIT and IDC_HELP come out one lower than their masks
  say, made cursors of 16 x 16 one lower and of 64 x 64 at +31; a cursor
  reaching no lower than its hot spot gives +1 in version 6, while in
  version 5 the tip shows at +0 or hides.) A balloon shows above the
  pointer, its window's bottom at it and its left 16 to its left.
* A tree view sends its parent NM_CUSTOMDRAW (an NMTVCUSTOMDRAW):
  CDDS_PREPAINT with the part being painted; with CDRF_NOTIFYITEMDRAW
  CDDS_ITEMPREPAINT for each row from the top one to the last that
  starts above that part's bottom (the row's rectangle the client's
  width, dwItemSpec the HTREEITEM, CDIS_SELECTED | CDIS_FOCUS for a
  selection shown in a focused tree, CDIS_SELECTED unfocused with
  TVS_SHOWSELALWAYS, lItemlParam, the label's text and background
  colours, iLevel its depth); CDRF_SKIPDEFAULT there leaves the row out
  (at CDDS_PREPAINT everything, no CDDS_POSTPAINT either), the colours
  the parent leaves are the label's (CDRF_NEWFONT too), and
  CDRF_NOTIFYPOSTPAINT asks CDDS_ITEMPOSTPAINT and CDDS_POSTPAINT. The
  fields the stages without an item do not set hold what was there
  before. Version 6 sends the same, and when an item's text changes it
  first sends a series with an empty rectangle for that item (to measure
  it) before painting.

`theme552.c` (run 50509463777, 2026-12-19, Windows Server 2022 and
Server 2025, a workflow of its own on branch `ci-552`, `cl /nologo /W3
theme552.c user32.lib advapi32.lib`): #552. The Server 2022 output is
kept. What it settled:

* `AppsUseLightTheme` and `SystemUsesLightTheme` are REG_DWORDs (1
  light, 0 dark) beside `ColorPrevalence` and `EnableTransparency`; the
  runners have apps light and the system dark (2022) or both light
  (2025).
* On Server 2022 a program's write of either value alone is followed
  within the 3 s waited by WM_SETTINGCHANGE (wParam 0, lParam
  "ImmersiveColorSet", two or three times) and
  WM_DWMCOLORIZATIONCOLORCHANGED to every top-level window, and
  ShouldAppsUseDarkMode answers the new value. Server 2025's runner
  (no shell watching the key) sends nothing on a write.
* A broadcast of the message reaches a Unicode and an ANSI window alike
  with the text (converted for the ANSI one), from SendMessageTimeoutW,
  SendMessageTimeoutA and SendNotifyMessageW.

`theme488b.c` (run 50533952270, 2026-12-19, Windows Server 2022
10.0.20348 and Server 2025 10.0.26100, a workflow of its own on branch
`ci-488b`, each part a step of its own): #1046, #488, #1047, #1051. What
it settled:

* SetWindowTheme sends the window (not its children) WM_THEMECHANGED,
  wParam -1, lParam 0x80000001, at once, for every call, the same one
  twice too; a top-level window that stays themed then has its frame
  calculated again (WM_WINDOWPOSCHANGING, WM_NCCALCSIZE wParam 1,
  WM_WINDOWPOSCHANGED). An empty sub-id list turns the theme off whatever
  the sub-application (`(NULL, "")` too; `("", NULL)` does not); a sub-id
  list stands for any class list the window opens; GetWindowTheme answers
  NULL after the call. NULL or a destroyed window: E_HANDLE, nothing
  sent; the desktop: S_OK.
* BeginBufferedPaint gives a memory DC with a bitmap of the rectangle's
  size (32 bits; 1 bit, 128 wide, for BPBF_TOPDOWNMONODIB), its window
  origin the rectangle's corner and its clip the rectangle, the target's
  font and brush selected (not its text colour), all zero at first;
  EndBufferedPaint(TRUE) copies the whole rectangle, undrawn pixels and
  alpha too, within the target's clip (BPPF_NOCLIP or not), FALSE copies
  nothing. GetBufferedPaintBits fails (E_FAIL) for a compatible bitmap and
  gives the row width for the DIBs; BufferedPaintClear zeroes,
  BufferedPaintSetAlpha sets the alpha byte. An empty rectangle or a NULL
  DC gives no buffer; EndBufferedPaint(NULL) is E_INVALIDARG.
* DrawThemeTextEx: DTT_TEXTCOLOR, an outline in DTT_BORDERCOLOR as wide
  as DTT_BORDERSIZE (the ink's box a pixel larger each side for 2), a
  single shadow at the offset (continuous: none), DTT_COMPOSITED (alpha
  255 on the ink), a part with a font of its own (TEXTSTYLE) drawing in
  it; DTT_CALCRECT draws as without it and leaves the rectangle as it was
  (DT_CALCRECT draws nothing and leaves it too); DTT_GLOWSIZE (without
  composition), DTT_STATEID, DTT_CALLBACK (not called), DTT_APPLYOVERLAY
  and DrawThemeText's DTT_GRAYED change nothing; a wrong dwSize is E_FAIL.
* The typed getters do not look at a property's type (a string read of
  an integer property answers its bytes); what is typed right:
  GetThemePosition's TMT_MINSIZE (3403) and TMT_MINSIZE1-3 of the scroll
  bar's arrows, TMT_TRANSITIONDURATIONS lists, DIB images; a property a
  part lacks fails with HRESULT_FROM_WIN32(ERROR_NOT_FOUND), GetThemeBitmap
  with E_INVALIDARG. GetThemeSysInt(TMT_MINCOLORDEPTH) is 15,
  GetThemeSysString answers 1401-1404. IsCompositionActive is 1.
* Sub-applications: which variants differ from their base class (Server
  2022: Explorer's EDIT, LISTVIEW and TREEVIEW; DarkMode_Explorer's
  BUTTON, EDIT, SCROLLBAR, TREEVIEW and TOOLTIP; DarkMode_CFD's EDIT and
  COMBOBOX; ItemsView and DarkMode_ItemsView's HEADER and LISTVIEW; ...;
  Server 2025 adds DarkMode_DarkTheme's sixteen and more of
  DarkMode_Explorer's), and SetWindowTheme(hwnd, app, NULL) then
  OpenThemeData(hwnd, class) opens the same as `app::class`.
* High contrast on: IsThemeActive and IsAppThemed answer 0, OpenThemeData
  fails, GetThemeSysColor is GetSysColor (the scheme's), a handle opened
  before still answers; top-level windows get WM_THEMECHANGED (wParam's
  low word 3 on, 4 off; lParam 1) after the setting's messages.

`access553.c` (runs 50518424306 and 50519064609, 2026-12-19, Windows
Server 2022 and Server 2025, a workflow of its own on branch `ci-553`,
`cl /nologo /W3 access553.c user32.lib advapi32.lib`, run under a
four-minute limit; the first run's Alt test hung in the menu loop and was
dropped, the second's Server 2022 output is kept): #553. What it settled:

* SPI_GETHIGHCONTRAST and SPI_GETSTICKYKEYS look at the structure's
  `cbSize` (wrong: 0, no error code) and not at uiParam. The runners
  start with flags 0x7E and 0x1FE (`Flags` "126" and "510", REG_SZ) and a
  scheme of "" (a string, not NULL). SPI_GETCLIENTAREAANIMATION and
  SPI_GETMESSAGEDURATION with a NULL buffer fail with ERROR_NOACCESS.
  SPI_SETMESSAGEDURATION takes 0 and 100000 alike.
* Each SET with SPIF_SENDCHANGE sends WM_SETTINGCHANGE with wParam the
  SET action (0x43, 0x3B, 0x1043, 0x2017) and lParam "" to the Unicode
  and the ANSI window. SPIF_UPDATEINIFILE writes `Flags`, `MessageDuration`
  (REG_DWORD) and bit 1 of byte 4 of `UserPreferencesMask` (client-area
  animation; the Server runners keep it off). A set without the flags is
  answered but not kept; a program's write of `MessageDuration` alone is
  not followed.
* High contrast on: `Flags` "127", `High Contrast Scheme` "High Contrast
  Black" (kept after it is turned off), WM_SYSCOLORCHANGE right after the
  setting's message, then from the theme service WM_SETTINGCHANGE 0x43
  with lParam NULL, "ImmersiveColorSet", WM_THEMECHANGED,
  "WindowsThemeElement". GetSysColor's table is the scheme's; Server 2022's
  is the classic one (cyan highlight, green grey text), Server 2025's a
  newer dark grey one.
* Keys a program types with SendInput pass sticky keys by: a Shift tapped
  went up at once and the next `a` typed "a"; holding Shift with another
  key did not turn sticky keys off.
* `TextScaleFactor` (HKCU\Software\Microsoft\Accessibility, absent on
  the runners) written alone sends nothing and changes no font.

Runs 50512535032 (did not build: `bind` is winsock's), 50512631796 and
50512760828 (2026-12-19, Windows Server 2025 10.0.26100, image
windows-2025-vs2026 20261213.340.1, a trimmed copy of this workflow on
branch `ci-624` building `oleaut624.c` for x64 and x86): #624. The second
run's DispGetParam lines are wrong (its result VARIANT had a bad type, so
every conversion failed with DISP_E_BADVARTYPE); the third's output is kept.

Run 50546953512 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, a workflow of its own on branch `ci-1041tip`: `cl /nologo
/W3 tip1041.c user32.lib gdi32.lib comctl32.lib` and the same with
`/DTIP_V6 /Fetip1041v6.exe`): #1041. Server 2025's output of both builds
is kept; Server 2022's is the same but for some of version 6's text
widths (a pixel wider). What it settled: a balloon's text rectangle is
TTM_ADJUSTRECT's 12, 9, 11 and 8 in from the window's sides, and
TTM_SETMARGIN's margins inside that (version 5; version 6 has none); with
the stem at the top (below its point) the whole rectangle is moved down
so that its top is the window's height less the text, its title row and
the margins, and 11 (version 6: 10), so it reaches past the window's
bottom ("A tip" in 51 x 46: 12 20 39 48; two lines in 176 x 66: 12 25 165
74); with the stem at the bottom it is not moved (12 9 39 37). CDDS_POSTPAINT
tells that rectangle and CDDS_PREPAINT one a pixel shorter both ways;
version 5's one line without a title (drawn without DrawText) the shorter
one both times. The title is drawn at its top, 16 + 8 right of its left
with an icon (version 6: 16 + 5, TTI_*_LARGE 32 + 5), the text under the
title row (version 5: the font's height or 16 with an icon, and 6;
version 6: 22); version 6's text in line with the title, version 5's at
the left. (The probe's "three lines" case breaks into two.)

Run 50516098386 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, a workflow of its own on branch `ci-1013`: `cl /nologo
/W3 draw1013.c user32.lib gdi32.lib comctl32.lib` and the same with
`/DDRAW_V6 /Fedraw1013v6.exe`): #1020 and #1013. Server 2025's output of
both builds is kept; Server 2022's is the same but for the fields
NMTTCUSTOMDRAW leaves unset (dwItemSpec, uItemState, lItemlParam hold
whatever was there; Server 2025's are 0). What it settled for the tree
view (#1020):

* TVM_SETITEM invalidates the item's row alone, the client area's
  width (133 beside the vertical bar), cut at the bottom ("0,54..133,60"
  for a row 54..72 in a tree 60 high): for a text (the same one too, or
  LPSTR_TEXTCALLBACK), an image, an lParam, cChildren, or a state that
  changes; nothing for an unchanged state or an item in a collapsed
  branch. Both versions.
* The paint after it notifies each row that touches the part to paint,
  the one ending at its top included ("the child's text", 36..54,
  notifies the rows 18..36 and 36..54), and the row the bottom cuts.
* Version 6 measures the item during TVM_SETITEM of its text or of a
  TVIS_BOLD that changes (not of TVIS_CUT, an image, an lParam,
  cChildren, nor a hidden item's): NM_CUSTOMDRAW in a DC with
  SYSTEM_FONT, every rectangle empty: CDDS_PREPAINT without an item;
  with CDRF_NOTIFYITEMDRAW CDDS_ITEMPREPAINT of the item in the tree's
  font (uItemState 0 though it is selected, its lParam, clrText
  CLR_NONE, clrTextBk the background, iLevel its depth), and
  CDDS_ITEMPOSTPAINT if that answers CDRF_NOTIFYPOSTPAINT; with
  CDRF_NOTIFYPOSTPAINT at the first a CDDS_POSTPAINT carrying the item;
  CDRF_SKIPDEFAULT at the first ends it. A CDRF_NEWFONT answer with a
  font put in the DC makes the label that font's width ("Second,
  longer" in a 30-pixel Arial: 22..226), kept until it is measured
  again; version 5 measures in the tree's font.
* A label grown past the client area does not bring the horizontal bar
  during TVM_SETITEM (its row alone is invalid); the bar is there by the
  next change, and stays after the label shrinks (#1037).

What it settled for the tooltip (#1013), in both versions unless said:

* A tip sends NM_CUSTOMDRAW (an NMTTCUSTOMDRAW, hwndFrom the tip,
  idFrom the tool's id) to the tool's window, tracking or shown for the
  pointer: CDDS_PREPAINT as it measures its text, before TTN_SHOW, in a
  DC holding its font, rc the text's size in that font ("0 0 25 15" for
  "A tip"), uDrawFlags DT_CALCRECT | DT_SINGLELINE (0x420), with
  TTS_NOPREFIX DT_NOPREFIX too (0xc20), with TTM_SETMAXTIPWIDTH
  DT_CALCRECT | DT_WORDBREAK | DT_EXPANDTABS | DT_EXTERNALLEADING
  (0x650); then CDDS_PREPAINT as it paints, the same flags without
  DT_CALCRECT, in the paint DC holding its font and text colour, rc
  the text's rectangle (version 5: "2 1 27 16" in a client area of 29 x
  17; version 6, whose tip has no border: "6 2 32 18" in 38 x 20). Each
  time it shows or moves it measures again.
* CDRF_NOTIFYPOSTPAINT brings CDDS_POSTPAINT with the same rectangle
  after each (version 6's while painting a pixel longer: "6 2 33 19");
  not with CDRF_SKIPDEFAULT. CDRF_NOTIFYITEMDRAW brings nothing more.
* CDRF_SKIPDEFAULT does not stop the text being drawn. Version 6's
  window is 2 smaller each way after it at measuring (36 x 18).
* CDRF_NEWFONT at measuring: version 5 measures in the font the DC then
  holds (a 30-pixel Arial: 63 x 39), version 6 in its own. At painting,
  both draw in the DC's font; the DC's text colour is drawn with even
  without CDRF_NEWFONT (red put there shows red).
* A balloon's rectangles: version 5 "12 20 39 48" in 51 x 46, version 6
  "12 20 38 47" and "12 20 39 48" in 50 x 45 (not matched by OTW yet,
  #1041).

Run 50541743363 (2026-12-19, Windows 10.0.26100.34034, a trimmed copy of
this workflow on branch `ci-1033`: `python ttscan1033.py OUT.txt`):
`ttscan1033.py`'s first round (#1033).

Run 50545315424 (2026-12-19, Windows 10.0.26100.34034, the same trimmed
workflow on branch `ci-1033`: `python tthint966.py OUT.txt`):
`tthint966.py` with its fourth round (#1034); the 1064 earlier probes
came out as kept.

Runs 50556560737 and 50557164001 (2026-12-20, Windows Server 2025
10.0.26100 and 2022 10.0.20348, x64 and x86, a throwaway workflow on
branch `ci-642susp`): `susp642.c` (#642). The first round hung at its
"wait" part (a probe bug: SetThreadContext moved a thread still in the
loader's start); the second has every part. All four runs the same but
GetThreadContext and SetThreadContext of a thread that ended:
ERROR_GEN_FAILURE (31) for x64 and x86 GetThreadContext on Server
2025, ERROR_ACCESS_DENIED (5) for x86 SetThreadContext, and for x86
GetThreadContext on Server 2022.

Run 50561276312 (2026-12-20, Windows 10.0.26100.34034, a trimmed
workflow on branch `ci-1034w115`: `python tthint966.py OUT.txt`):
`tthint966.py` with its fifth round, `round_1034b` (#1034); the earlier
probes came out as kept.

Runs 50577969716, 50578563692 and 50578706023 (2026-12-20, Windows
10.0.26100.34034, a trimmed workflow on branch `ci-1034w124`: `python
tthint966.py OUT.txt`): `tthint966.py` with its sixth round
(`round_1034c`, `J`), then its seventh (`round_1034d`, `K`), then the
seventh's lines of no length against each kind of line (`Kg`); the
earlier probes came out as kept each time (#1034).

Runs 50579900284 and 50580705058 (2026-12-20, Windows 10.0.26100.34034,
the same throwaway workflow on branch `ci-1034w124`:
`python scan1033.py OUT.txt`): `scan1033.py` (#1033), the `s-` and `q-`
probes, then those and the `h-` probes; the first run's lines came out
the same in the second. Tried for a centre on or a hair from a curve,
against the 1236 `h-` probes of the right and left sides (and the `q-`
probes), none with fewer wrong than "the outside of the bend always"
(41 of 1236): the curve halved in whole numbers on a grid 1 to 2^24
times as fine until a middle is on the scan line (3 roundings of the
middle, 2 of the control points); the same halved 0 to 14 times and
then crossed exactly, by its chord, or by its control points' lines;
the same in exact arithmetic to an even depth of 0 to 13; x = x0 + B t
+ A t^2, x0 + t (B + A t) and the weights' form, with t and t^2 (or
A t) cut off, floored or rounded at 12 to 30 bits; and, for each place
along the curve, any error that is a fixed multiple of the curve's two
coefficients (no such pair fits 11 of the 89 places).
