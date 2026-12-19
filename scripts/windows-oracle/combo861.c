/* What a combo box's dropped list does with the pointer and the keys
 * (#861), printed for OTW's unit tests to replay
 * (crates/otw-win32-core/src/win32/controls/combo_tests.rs). The MIRROR
 * guest's probe_combos (scripts/guests/mirror.c) holds the windows and
 * the messages of CB_SHOWDROPDOWN; this adds what it left out: a press
 * on the combo's button, a program that takes the capture around it (as
 * WinForms does), the pointer over the list, a press and a release on
 * an item, a press outside, the keys, an empty list, a combo made no
 * higher than its field, one at the foot of the screen, an owner-drawn
 * one, and LB_SETCARETINDEX of a plain list box.
 *
 * The pointer's messages are sent (SendMessage), not typed: the lines
 * say what each window's procedure does with the message.
 *
 *   cl /nologo /W3 combo861.c user32.lib gdi32.lib
 *   combo861.exe > combo861.txt
 */
#define WIN32_LEAN_AND_MEAN
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>

static HWND top, the_combo, the_edit, the_list;
static WNDPROC edit_proc, list_proc, combo_proc;
static int logging;

static void spin(DWORD ms) {
    DWORD start = GetTickCount();
    MSG m;
    for (;;) {
        while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if (GetTickCount() - start >= ms)
            break;
        Sleep(10);
    }
}

static const char *message_name(UINT msg) {
    static char other[16];
    switch (msg) {
    case WM_SETTEXT: return "WM_SETTEXT";
    case WM_SETFOCUS: return "WM_SETFOCUS";
    case WM_KILLFOCUS: return "WM_KILLFOCUS";
    case WM_CHAR: return "WM_CHAR";
    case WM_KEYDOWN: return "WM_KEYDOWN";
    case WM_KEYUP: return "WM_KEYUP";
    case WM_LBUTTONDOWN: return "WM_LBUTTONDOWN";
    case WM_LBUTTONUP: return "WM_LBUTTONUP";
    case WM_MOUSEMOVE: return "WM_MOUSEMOVE";
    case WM_SHOWWINDOW: return "WM_SHOWWINDOW";
    case WM_CAPTURECHANGED: return "WM_CAPTURECHANGED";
    case EM_SETSEL: return "EM_SETSEL";
    case LB_SETCURSEL: return "LB_SETCURSEL";
    case LB_SETCARETINDEX: return "LB_SETCARETINDEX";
    case LB_SETTOPINDEX: return "LB_SETTOPINDEX";
    case LB_FINDSTRING: return "LB_FINDSTRING";
    case LB_GETITEMHEIGHT: return "LB_GETITEMHEIGHT";
    case LB_GETCOUNT: return "LB_GETCOUNT";
    case 0x01AE: return "01ae";
    case 0x01AF: return "01af";
    case 0x01A3: return "01a3";
    }
    (void)other;
    return 0;
}

static LRESULT CALLBACK edit_sub(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *name = message_name(msg);
    if (logging && name)
        printf("    the edit: %s %lx\n", name, (unsigned long)wp);
    return CallWindowProcW(edit_proc, hwnd, msg, wp, lp);
}

static LRESULT CALLBACK list_sub(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *name = message_name(msg);
    if (logging && name)
        printf("    the list: %s %lx\n", name, (unsigned long)wp);
    return CallWindowProcW(list_proc, hwnd, msg, wp, lp);
}

static LRESULT CALLBACK combo_sub(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (logging && (msg == WM_LBUTTONDOWN || msg == WM_LBUTTONUP || msg == WM_MOUSEMOVE || msg == WM_CAPTURECHANGED || msg == WM_KEYDOWN || msg == WM_CHAR))
        printf("    the combo box: %s %lx\n", message_name(msg), (unsigned long)wp);
    if (logging && msg == WM_COMMAND)
        printf("    the combo box: WM_COMMAND id %d code %d\n", LOWORD(wp), HIWORD(wp));
    return CallWindowProcW(combo_proc, hwnd, msg, wp, lp);
}

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (logging && msg == WM_COMMAND)
        printf("  the window: WM_COMMAND id %d code %d\n", LOWORD(wp), HIWORD(wp));
    if (logging && (msg == WM_LBUTTONDOWN || msg == WM_LBUTTONUP))
        printf("  the window: %s %lx\n", message_name(msg), (unsigned long)wp);
    if (msg == WM_MEASUREITEM) {
        MEASUREITEMSTRUCT *mi = (MEASUREITEMSTRUCT *)lp;
        if (logging)
            printf("  the window: WM_MEASUREITEM type %u id %u item %d, height %u\n", mi->CtlType, mi->CtlID, (int)mi->itemID, mi->itemHeight);
        mi->itemHeight = 20;
        return TRUE;
    }
    if (msg == WM_DRAWITEM) {
        DRAWITEMSTRUCT *di = (DRAWITEMSTRUCT *)lp;
        if (logging)
            printf("  the window: WM_DRAWITEM type %u id %u item %d action %x state %x, hwndItem is the combo box %d, the list %d, at %ld %ld %ld %ld\n", di->CtlType, di->CtlID, (int)di->itemID, di->itemAction,
                   di->itemState, di->hwndItem == the_combo, di->hwndItem == the_list, di->rcItem.left, di->rcItem.top, di->rcItem.right, di->rcItem.bottom);
        return TRUE;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static const char *who(HWND hwnd) {
    if (!hwnd)
        return "none";
    if (hwnd == the_combo)
        return "the combo box";
    if (hwnd == the_list)
        return "the list";
    if (hwnd == the_edit)
        return "the edit";
    if (hwnd == top)
        return "the window";
    return "another";
}

/* The state after a step: no message of these is printed. */
static void state(void) {
    int was = logging;
    logging = 0;
    WCHAR text[32] = {0};
    RECT wr = {0}, br = {0};
    GetWindowTextW(the_combo, text, 32);
    GetWindowRect(the_list, &wr);
    GetWindowRect(the_combo, &br);
    printf("   so: dropped %d, the capture is %s, the focus is %s, CB_GETCURSEL %d, LB_GETCURSEL %d, LB_GETCARETINDEX %d, LB_GETTOPINDEX %d, the text \"%ls\", the list visible %d at %ld %ld %ld %ld of the combo box\n",
           (int)SendMessageW(the_combo, CB_GETDROPPEDSTATE, 0, 0), who(GetCapture()), who(GetFocus()), (int)SendMessageW(the_combo, CB_GETCURSEL, 0, 0), (int)SendMessageW(the_list, LB_GETCURSEL, 0, 0),
           (int)SendMessageW(the_list, LB_GETCARETINDEX, 0, 0), (int)SendMessageW(the_list, LB_GETTOPINDEX, 0, 0), text, IsWindowVisible(the_list), wr.left - br.left, wr.top - br.top, wr.right - br.left,
           wr.bottom - br.top);
    logging = was;
}

/* The mouse messages left in the queue (a press passed on?). */
static void queued(void) {
    MSG m;
    int any = 0;
    while (PeekMessageW(&m, 0, WM_MOUSEFIRST, WM_MOUSELAST, PM_REMOVE)) {
        printf("   in the queue: %04x for %s\n", m.message, who(m.hwnd));
        any = 1;
    }
    while (PeekMessageW(&m, 0, WM_NCMOUSEMOVE, WM_NCMBUTTONDBLCLK, PM_REMOVE)) {
        printf("   in the queue: %04x for %s\n", m.message, who(m.hwnd));
        any = 1;
    }
    if (!any)
        printf("   in the queue: no mouse message\n");
}

static HWND make(DWORD style, int height, int id) {
    HINSTANCE inst = GetModuleHandleW(0);
    the_combo = CreateWindowExW(0, L"COMBOBOX", L"", WS_CHILD | WS_VISIBLE | style, 10, 150, 150, height, top, (HMENU)(INT_PTR)id, inst, 0);
    COMBOBOXINFO info = {0};
    info.cbSize = sizeof info;
    GetComboBoxInfo(the_combo, &info);
    the_edit = info.hwndItem;
    the_list = info.hwndList;
    edit_proc = the_edit ? (WNDPROC)SetWindowLongPtrW(the_edit, GWLP_WNDPROC, (LONG_PTR)edit_sub) : 0;
    list_proc = (WNDPROC)SetWindowLongPtrW(the_list, GWLP_WNDPROC, (LONG_PTR)list_sub);
    combo_proc = (WNDPROC)SetWindowLongPtrW(the_combo, GWLP_WNDPROC, (LONG_PTR)combo_sub);
    return the_combo;
}

static void three(void) {
    SendMessageW(the_combo, CB_ADDSTRING, 0, (LPARAM)L"first");
    SendMessageW(the_combo, CB_ADDSTRING, 0, (LPARAM)L"second");
    SendMessageW(the_combo, CB_ADDSTRING, 0, (LPARAM)L"third");
}

static void step(const char *what) {
    printf("   %s:\n", what);
    logging = 1;
}

static void drops(const char *what, DWORD style) {
    printf(" %s:\n", what);
    make(style, 120, 40);
    three();
    SendMessageW(the_combo, CB_SETCURSEL, 0, 0);
    SetFocus(the_combo);
    spin(50);
    int h = (int)SendMessageW(the_list, LB_GETITEMHEIGHT, 0, 0);
    printf("  rows of %d\n", h);

    step("WM_LBUTTONDOWN at 140,10 sent to the combo box");
    SendMessageW(the_combo, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(140, 10));
    state();
    HWND capture = GetCapture();
    step("WM_LBUTTONUP there sent to the window with the capture");
    if (capture) {
        POINT p = {140, 10};
        MapWindowPoints(the_combo, capture, &p, 1);
        SendMessageW(capture, WM_LBUTTONUP, 0, MAKELPARAM(p.x, p.y));
    }
    state();
    step("WM_MOUSEMOVE over the third item sent to the list");
    SendMessageW(the_list, WM_MOUSEMOVE, 0, MAKELPARAM(20, 2 * h + 3));
    state();
    step("WM_MOUSEMOVE over the second item sent to the list");
    SendMessageW(the_list, WM_MOUSEMOVE, 0, MAKELPARAM(20, h + 3));
    state();
    step("WM_LBUTTONDOWN on the second item sent to the list");
    SendMessageW(the_list, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(20, h + 3));
    state();
    step("WM_LBUTTONUP on the second item sent to the list");
    SendMessageW(the_list, WM_LBUTTONUP, 0, MAKELPARAM(20, h + 3));
    state();
    spin(50);

    /* As WinForms does around a press: the capture taken after the
     * combo's own procedure had the press, let go after the release. */
    step("WM_LBUTTONDOWN at 140,10 sent to the combo box, then SetCapture(the combo box)");
    SendMessageW(the_combo, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(140, 10));
    SetCapture(the_combo);
    state();
    step("WM_LBUTTONUP there sent to the combo box, then ReleaseCapture");
    SendMessageW(the_combo, WM_LBUTTONUP, 0, MAKELPARAM(140, 10));
    state();
    ReleaseCapture();
    state();
    step("WM_MOUSEMOVE over the third item sent to the list");
    SendMessageW(the_list, WM_MOUSEMOVE, 0, MAKELPARAM(20, 2 * h + 3));
    state();
    step("WM_LBUTTONDOWN outside (60 left of the list, 90 above) sent to the list");
    SendMessageW(the_list, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(-60, -90));
    state();
    logging = 0;
    queued();
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    ReleaseCapture();
    spin(50);

    step("CB_SHOWDROPDOWN TRUE, then WM_LBUTTONUP on the third item sent to the list (no press before it)");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    SendMessageW(the_list, WM_LBUTTONUP, 0, MAKELPARAM(20, 2 * h + 3));
    state();
    step("CB_SHOWDROPDOWN TRUE, WM_MOUSEMOVE over the first item, then WM_LBUTTONDOWN outside sent to the list");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    SendMessageW(the_list, WM_MOUSEMOVE, 0, MAKELPARAM(20, 3));
    SendMessageW(the_list, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(-60, -90));
    state();
    logging = 0;
    queued();
    step("WM_LBUTTONUP outside sent to the window with the capture");
    if (GetCapture())
        SendMessageW(GetCapture(), WM_LBUTTONUP, 0, MAKELPARAM(-60, -90));
    state();
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    spin(50);

    step("CB_SHOWDROPDOWN TRUE, then SetCapture(the window)");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    SetCapture(top);
    state();
    ReleaseCapture();
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    spin(50);

    HWND keys = the_edit ? the_edit : the_combo;
    step("WM_KEYDOWN VK_F4 sent to the focus window");
    SendMessageW(keys, WM_KEYDOWN, VK_F4, 0);
    state();
    step("WM_KEYDOWN VK_DOWN");
    SendMessageW(keys, WM_KEYDOWN, VK_DOWN, 0);
    state();
    logging = 0;
    printf("   WM_GETDLGCODE of the focus window: %lx; with a WM_KEYDOWN VK_ESCAPE message: %lx; VK_RETURN: %lx\n", (unsigned long)SendMessageW(keys, WM_GETDLGCODE, 0, 0),
           (unsigned long)SendMessageW(keys, WM_GETDLGCODE, VK_ESCAPE, (LPARAM) & (MSG){keys, WM_KEYDOWN, VK_ESCAPE, 0}), (unsigned long)SendMessageW(keys, WM_GETDLGCODE, VK_RETURN, (LPARAM) & (MSG){keys, WM_KEYDOWN, VK_RETURN, 0}));
    step("WM_KEYDOWN VK_ESCAPE");
    SendMessageW(keys, WM_KEYDOWN, VK_ESCAPE, 0);
    state();
    step("WM_KEYDOWN VK_F4, VK_DOWN");
    SendMessageW(keys, WM_KEYDOWN, VK_F4, 0);
    SendMessageW(keys, WM_KEYDOWN, VK_DOWN, 0);
    state();
    step("WM_KEYDOWN VK_RETURN");
    SendMessageW(keys, WM_KEYDOWN, VK_RETURN, 0);
    state();
    step("WM_KEYDOWN VK_F4, VK_UP");
    SendMessageW(keys, WM_KEYDOWN, VK_F4, 0);
    SendMessageW(keys, WM_KEYDOWN, VK_UP, 0);
    state();
    step("WM_KEYDOWN VK_F4 again");
    SendMessageW(keys, WM_KEYDOWN, VK_F4, 0);
    state();
    step("WM_KEYDOWN VK_DOWN, the list not dropped");
    SendMessageW(keys, WM_KEYDOWN, VK_DOWN, 0);
    state();
    logging = 0;
    printf("   WM_GETDLGCODE of the focus window, not dropped, with a WM_KEYDOWN VK_ESCAPE message: %lx; VK_RETURN: %lx\n", (unsigned long)SendMessageW(keys, WM_GETDLGCODE, VK_ESCAPE, (LPARAM) & (MSG){keys, WM_KEYDOWN, VK_ESCAPE, 0}),
           (unsigned long)SendMessageW(keys, WM_GETDLGCODE, VK_RETURN, (LPARAM) & (MSG){keys, WM_KEYDOWN, VK_RETURN, 0}));

    if (the_edit) {
        step("the edit's text \"se\", then CB_SHOWDROPDOWN TRUE");
        SetWindowTextW(the_edit, L"se");
        SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
        state();
        step("CB_SHOWDROPDOWN FALSE");
        SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
        state();
        step("the edit's text \"\", then CB_SHOWDROPDOWN TRUE");
        SetWindowTextW(the_edit, L"");
        SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
        state();
        SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    }

    step("SetFocus(the window) with the list dropped");
    SetFocus(the_combo);
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    printf("   (dropped)\n");
    SetFocus(top);
    state();

    step("CB_RESETCONTENT, then CB_SHOWDROPDOWN TRUE");
    SendMessageW(the_combo, CB_RESETCONTENT, 0, 0);
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    state();
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    logging = 0;
    DestroyWindow(the_combo);
    spin(20);
}

/* A mouse message at the point `x`,`y` of `from`'s client area, sent to
 * `hwnd` (none: nothing). */
static void at(HWND hwnd, UINT msg, WPARAM wp, HWND from, int x, int y) {
    POINT p = {x, y};
    if (!hwnd)
        return;
    MapWindowPoints(from, hwnd, &p, 1);
    SendMessageW(hwnd, msg, wp, MAKELPARAM(p.x, p.y));
}

/* The press held and moved from the combo box into its list; presses
 * outside the list on the program's own windows; the keys as a message
 * loop gives them (TranslateMessage's WM_CHAR after them). */
static void more(const char *what, DWORD style) {
    printf(" %s, more:\n", what);
    make(style, 120, 40);
    three();
    SendMessageW(the_combo, CB_SETCURSEL, 0, 0);
    SetFocus(the_combo);
    spin(50);
    int h = (int)SendMessageW(the_list, LB_GETITEMHEIGHT, 0, 0);
    HWND keys = the_edit ? the_edit : the_combo;

    step("WM_LBUTTONDOWN at 140,10 sent to the combo box, then WM_MOUSEMOVE at 140,20 with the button");
    SendMessageW(the_combo, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(140, 10));
    SendMessageW(the_combo, WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(140, 20));
    state();
    step("WM_MOUSEMOVE over the third item sent to the combo box, with the button");
    at(the_combo, WM_MOUSEMOVE, MK_LBUTTON, the_list, 20, 2 * h + 3);
    state();
    step("WM_MOUSEMOVE over the second item sent to the window with the capture, with the button");
    at(GetCapture(), WM_MOUSEMOVE, MK_LBUTTON, the_list, 20, h + 3);
    state();
    step("WM_LBUTTONUP there sent to the window with the capture");
    at(GetCapture(), WM_LBUTTONUP, 0, the_list, 20, h + 3);
    state();
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    ReleaseCapture();
    spin(50);

    step("CB_SHOWDROPDOWN TRUE, then WM_LBUTTONDOWN at 300,100 of the window sent to the list");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    at(the_list, WM_LBUTTONDOWN, MK_LBUTTON, top, 300, 100);
    state();
    logging = 0;
    queued();
    step("WM_LBUTTONUP there sent to the window with the capture");
    at(GetCapture(), WM_LBUTTONUP, 0, top, 300, 100);
    state();
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    ReleaseCapture();
    spin(50);

    step("CB_SHOWDROPDOWN TRUE, then WM_LBUTTONDOWN at 140,10 of the combo box sent to the list");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    at(the_list, WM_LBUTTONDOWN, MK_LBUTTON, the_combo, 140, 10);
    state();
    logging = 0;
    queued();
    step("WM_LBUTTONUP there sent to the window with the capture, else the combo box");
    at(GetCapture() ? GetCapture() : the_combo, WM_LBUTTONUP, 0, the_combo, 140, 10);
    state();
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    ReleaseCapture();
    spin(50);

    step("WM_LBUTTONDOWN at 140,10 sent to the combo box, WM_LBUTTONUP, then WM_LBUTTONDOWN there sent to the combo box again");
    SendMessageW(the_combo, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(140, 10));
    at(GetCapture(), WM_LBUTTONUP, 0, the_combo, 140, 10);
    SendMessageW(the_combo, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(140, 10));
    state();
    at(GetCapture() ? GetCapture() : the_combo, WM_LBUTTONUP, 0, the_combo, 140, 10);
    state();
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    ReleaseCapture();
    spin(50);

    step("CB_SHOWDROPDOWN TRUE, WM_MOUSEMOVE over the third item, then WM_KEYDOWN VK_RETURN posted to the focus window, translated and dispatched");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    SendMessageW(the_list, WM_MOUSEMOVE, 0, MAKELPARAM(20, 2 * h + 3));
    PostMessageW(keys, WM_KEYDOWN, VK_RETURN, 0x001C0001);
    spin(100);
    state();
    step("CB_SHOWDROPDOWN TRUE, then WM_KEYDOWN VK_UP posted");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    PostMessageW(keys, WM_KEYDOWN, VK_UP, 0x01480001);
    spin(100);
    state();
    step("WM_KEYDOWN VK_ESCAPE posted");
    PostMessageW(keys, WM_KEYDOWN, VK_ESCAPE, 0x00010001);
    spin(100);
    state();
    step("CB_SHOWDROPDOWN TRUE, then WM_CHAR 0x1b sent to the focus window");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    SendMessageW(keys, WM_CHAR, 0x1b, 0x00010001);
    state();
    step("CB_SHOWDROPDOWN TRUE, then WM_CHAR 0x0d sent to the focus window");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    SendMessageW(keys, WM_CHAR, 0x0d, 0x001C0001);
    state();
    step("CB_SHOWDROPDOWN TRUE, WM_MOUSEMOVE over the first item, then WM_KEYDOWN VK_ESCAPE posted");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    SendMessageW(the_list, WM_MOUSEMOVE, 0, MAKELPARAM(20, 3));
    PostMessageW(keys, WM_KEYDOWN, VK_ESCAPE, 0x00010001);
    spin(100);
    state();
    step("CB_SHOWDROPDOWN TRUE, then ReleaseCapture");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    SendMessageW(the_list, WM_MOUSEMOVE, 0, MAKELPARAM(20, 2 * h + 3));
    ReleaseCapture();
    state();
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    logging = 0;
    DestroyWindow(the_combo);
    spin(20);
}

/* Where the list drops: a combo box made `height` high with `count`
 * items, the window at the screen's `where`. */
static void sizes(const char *what, DWORD style, int height, int count) {
    make(style, height, 41);
    for (int i = 0; i < count; i++)
        SendMessageW(the_combo, CB_ADDSTRING, 0, (LPARAM)L"item");
    RECT br;
    GetWindowRect(the_combo, &br);
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    RECT wr, cr;
    GetWindowRect(the_list, &wr);
    GetClientRect(the_list, &cr);
    printf("  %s, made %d high (%ld now), %d items: the list at %ld %ld %ld %ld of the combo box, client %ld x %ld, style %08lx, rows of %d, the combo box's top at %ld of a screen %d high\n", what, height,
           br.bottom - br.top, count, wr.left - br.left, wr.top - br.top, wr.right - br.left, wr.bottom - br.top, cr.right, cr.bottom, (DWORD)GetWindowLongW(the_list, GWL_STYLE),
           (int)SendMessageW(the_list, LB_GETITEMHEIGHT, 0, 0), br.top, GetSystemMetrics(SM_CYSCREEN));
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    DestroyWindow(the_combo);
    spin(20);
}

static void owner_drawn(const char *what, DWORD style) {
    printf(" %s:\n", what);
    logging = 1;
    make(style, 120, 42);
    printf("  the list's style %08lx, the combo box's %08lx\n", (DWORD)GetWindowLongW(the_list, GWL_STYLE), (DWORD)GetWindowLongW(the_combo, GWL_STYLE));
    step("CB_ADDSTRING twice, CB_SETCURSEL 1");
    SendMessageW(the_combo, CB_ADDSTRING, 0, (LPARAM)L"first");
    SendMessageW(the_combo, CB_ADDSTRING, 0, (LPARAM)L"second");
    SendMessageW(the_combo, CB_SETCURSEL, 1, 0);
    UpdateWindow(the_combo);
    step("CB_SHOWDROPDOWN TRUE and the list painted");
    SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
    UpdateWindow(the_list);
    spin(100);
    RECT wr, br;
    GetWindowRect(the_list, &wr);
    GetWindowRect(the_combo, &br);
    logging = 0;
    printf("   so: the list at %ld %ld %ld %ld of the combo box, LB_GETITEMHEIGHT %d, CB_GETITEMHEIGHT 0 %d, -1 %d\n", wr.left - br.left, wr.top - br.top, wr.right - br.left, wr.bottom - br.top,
           (int)SendMessageW(the_list, LB_GETITEMHEIGHT, 0, 0), (int)SendMessageW(the_combo, CB_GETITEMHEIGHT, 0, 0), (int)SendMessageW(the_combo, CB_GETITEMHEIGHT, (WPARAM)-1, 0));
    SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    DestroyWindow(the_combo);
    spin(20);
}

int main(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"Combo861";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    printf("combo861: a combo box 150 x 120 at 10,150 of a frameless window at 100,100, 400 x 300 (pointer size %d, screen %d x %d)\n", (int)sizeof(void *), GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    top = CreateWindowExW(0, L"Combo861", L"the window", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 400, 300, 0, 0, inst, 0);
    SetForegroundWindow(top);
    spin(200);
    printf("the foreground window is the window %d\n", GetForegroundWindow() == top);
    drops("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST);
    drops("CBS_DROPDOWN", CBS_DROPDOWN);
    more("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST);
    more("CBS_DROPDOWN", CBS_DROPDOWN);
    printf(" where the list drops:\n");
    sizes("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, 120, 3);
    sizes("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, 24, 3);
    sizes("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, 24, 40);
    sizes("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, 30, 3);
    sizes("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, 45, 3);
    sizes("CBS_DROPDOWNLIST | WS_VSCROLL", CBS_DROPDOWNLIST | WS_VSCROLL, 24, 40);
    sizes("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, 120, 40);
    sizes("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, 120, 0);
    sizes("CBS_DROPDOWN", CBS_DROPDOWN, 24, 3);
    sizes("CBS_DROPDOWNLIST | CBS_NOINTEGRALHEIGHT", CBS_DROPDOWNLIST | CBS_NOINTEGRALHEIGHT, 120, 3);
    sizes("CBS_DROPDOWNLIST | CBS_NOINTEGRALHEIGHT", CBS_DROPDOWNLIST | CBS_NOINTEGRALHEIGHT, 120, 40);
    /* The window at the foot of the screen: the list has no room under
     * the combo box. */
    int screen = GetSystemMetrics(SM_CYSCREEN);
    SetWindowPos(top, 0, 100, screen - 200, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
    spin(50);
    printf(" the window at 100,%d:\n", screen - 200);
    sizes("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, 120, 3);
    sizes("CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, 120, 40);
    SetWindowPos(top, 0, 100, 100, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
    spin(50);
    owner_drawn("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS);
    owner_drawn("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED", CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED);
    owner_drawn("CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS", CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS);
    owner_drawn("CBS_DROPDOWN | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", CBS_DROPDOWN | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS);

    printf(" a list box (LBS_NOTIFY, single selection):\n");
    HWND box = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | LBS_NOTIFY, 200, 10, 100, 100, top, (HMENU)50, inst, 0);
    for (int i = 0; i < 4; i++)
        SendMessageW(box, LB_ADDSTRING, 0, (LPARAM)L"item");
    SendMessageW(box, LB_SETCURSEL, 1, 0);
    printf("  LB_SETCURSEL 1: LB_GETCURSEL %d, LB_GETCARETINDEX %d\n", (int)SendMessageW(box, LB_GETCURSEL, 0, 0), (int)SendMessageW(box, LB_GETCARETINDEX, 0, 0));
    int r = (int)SendMessageW(box, LB_SETCARETINDEX, 2, 0);
    printf("  LB_SETCARETINDEX 2 returns %d: LB_GETCURSEL %d, LB_GETCARETINDEX %d\n", r, (int)SendMessageW(box, LB_GETCURSEL, 0, 0), (int)SendMessageW(box, LB_GETCARETINDEX, 0, 0));
    SendMessageW(box, LB_SETCURSEL, (WPARAM)-1, 0);
    printf("  LB_SETCURSEL -1: LB_GETCURSEL %d, LB_GETCARETINDEX %d\n", (int)SendMessageW(box, LB_GETCURSEL, 0, 0), (int)SendMessageW(box, LB_GETCARETINDEX, 0, 0));
    DestroyWindow(top);
    return 0;
}
