/* What Windows answers for #917 (a tab control whose tabs do not fit in
 * one row scrolls them with an up-down child) and for the hit tests and
 * places of #918 (a header's dividers, a tree view's row, TB_HITTEST, a
 * tracking tooltip, a date picker's dropped calendar).
 *
 *   cl /nologo /W3 tabs917.c user32.lib gdi32.lib comctl32.lib
 *   tabs917.exe > tabs917.txt
 *
 * No manifest: comctl32 version 5, the classic controls. Clicks and keys
 * are messages sent to the control, but for the date picker's button
 * (SendInput: it waits in a loop of its own while its calendar is down). */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

static HINSTANCE inst;
static HWND top;
static int quiet;

static void spin(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if ((int)(end - GetTickCount()) <= 0)
            break;
        Sleep(5);
    }
}

static void class_of(HWND hwnd, char *out) {
    WCHAR cls[64] = {0};
    GetClassNameW(hwnd, cls, 64);
    WideCharToMultiByte(CP_ACP, 0, cls, -1, out, 64, 0, 0);
}

static HWND dropped;

static void mouse(int x, int y, DWORD flags) {
    int cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_MOUSE;
    in.mi.dx = (x * 65536 + cx - 1) / cx;
    in.mi.dy = (y * 65536 + cy - 1) / cy;
    in.mi.dwFlags = flags | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_MOVE;
    SendInput(1, &in, sizeof in);
}

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_NOTIFY: {
        NMHDR *hdr = (NMHDR *)lp;
        char cls[64];
        class_of(hdr->hwndFrom, cls);
        if (hdr->code == (UINT)UDN_DELTAPOS) {
            NMUPDOWN *ud = (NMUPDOWN *)lp;
            if (!quiet)
                printf("      the parent: WM_NOTIFY UDN_DELTAPOS from %s (id %d, wParam %d): position %d, delta %d\n", cls, (int)hdr->idFrom, (int)wp, ud->iPos, ud->iDelta);
        } else if (hdr->code == (UINT)TCN_SELCHANGE || hdr->code == (UINT)TCN_SELCHANGING) {
            if (!quiet)
                printf("      the parent: %s\n", hdr->code == (UINT)TCN_SELCHANGE ? "TCN_SELCHANGE" : "TCN_SELCHANGING");
        } else if (hdr->code == (UINT)DTN_DROPDOWN) {
            HWND cal = (HWND)SendMessageW(hdr->hwndFrom, DTM_GETMONTHCAL, 0, 0);
            RECT cr = {0}, dr;
            GetWindowRect(hdr->hwndFrom, &dr);
            if (cal)
                GetWindowRect(cal, &cr);
            printf("      DTN_DROPDOWN: the calendar at %ld..%ld, %ld..%ld of the date picker's 0..%ld, 0..%ld on the screen (the picker at %ld,%ld); its style %08lx, ex style %08lx\n", cr.left - dr.left, cr.right - dr.left,
                   cr.top - dr.top, cr.bottom - dr.top, dr.right - dr.left, dr.bottom - dr.top, dr.left, dr.top, cal ? (long)GetWindowLongW(cal, GWL_STYLE) : 0, cal ? (long)GetWindowLongW(cal, GWL_EXSTYLE) : 0);
            dropped = hdr->hwndFrom;
            SetTimer(hwnd, 80, 300, 0);
        } else if (hdr->code == (UINT)DTN_CLOSEUP) {
            KillTimer(hwnd, 81);
            dropped = 0;
        }
        return 0;
    }
    case WM_TIMER:
        if (wp == 80) {
            /* Escape closes the calendar and ends the date picker's loop. */
            INPUT in[2];
            KillTimer(hwnd, 80);
            memset(in, 0, sizeof in);
            in[0].type = in[1].type = INPUT_KEYBOARD;
            in[0].ki.wVk = in[1].ki.wVk = VK_ESCAPE;
            in[1].ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(2, in, sizeof in[0]);
            SetTimer(hwnd, 81, 1500, 0);
        }
        if (wp == 81) {
            KillTimer(hwnd, 81);
            if (dropped && SendMessageW(dropped, DTM_GETMONTHCAL, 0, 0)) {
                RECT wr;
                GetWindowRect(hwnd, &wr);
                printf("      (still down after Escape)\n");
                SendMessageW(dropped, 0x100D /* DTM_CLOSEMONTHCAL */, 0, 0);
                mouse(wr.left + 5, wr.bottom - 30, MOUSEEVENTF_LEFTDOWN);
                mouse(wr.left + 5, wr.bottom - 30, MOUSEEVENTF_LEFTUP);
            }
        }
        return 0;
    case WM_HSCROLL:
    case WM_VSCROLL:
        if (!quiet) {
            char cls[64] = "";
            if (lp)
                class_of((HWND)lp, cls);
            printf("      the parent: %s code %d, position %d from %s\n", msg == WM_HSCROLL ? "WM_HSCROLL" : "WM_VSCROLL", LOWORD(wp), HIWORD(wp), cls);
        }
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

/* ── the tab control ──────────────────────────────────────────────────── */

static WNDPROC tab_old;

static LRESULT CALLBACK tab_sub(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (!quiet) {
        if (msg == WM_HSCROLL || msg == WM_VSCROLL) {
            char cls[64] = "";
            if (lp)
                class_of((HWND)lp, cls);
            printf("      the tab control: %s code %d, position %d from %s\n", msg == WM_HSCROLL ? "WM_HSCROLL" : "WM_VSCROLL", LOWORD(wp), (short)HIWORD(wp), cls);
        }
        if (msg == WM_NOTIFY && ((NMHDR *)lp)->code == (UINT)UDN_DELTAPOS) {
            NMUPDOWN *ud = (NMUPDOWN *)lp;
            LRESULT r = CallWindowProcW(tab_old, hwnd, msg, wp, lp);
            printf("      the tab control: UDN_DELTAPOS position %d, delta %d: answered %d\n", ud->iPos, ud->iDelta, (int)r);
            return r;
        }
    }
    return CallWindowProcW(tab_old, hwnd, msg, wp, lp);
}

static HWND make_tabs(DWORD ex, DWORD style, int w, int h, int count, int fixed_w, int fixed_h) {
    HWND tabs = CreateWindowExW(ex, WC_TABCONTROLW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, w, h, top, (HMENU)64, inst, 0);
    tab_old = (WNDPROC)SetWindowLongPtrW(tabs, GWLP_WNDPROC, (LONG_PTR)tab_sub);
    if (fixed_w || fixed_h)
        SendMessageW(tabs, TCM_SETITEMSIZE, 0, MAKELPARAM(fixed_w, fixed_h));
    for (int i = 0; i < count; i++) {
        WCHAR text[16];
        TCITEMW ti = {0};
        wsprintfW(text, L"Tab %d", i);
        ti.mask = TCIF_TEXT;
        ti.pszText = text;
        SendMessageW(tabs, TCM_INSERTITEMW, i, (LPARAM)&ti);
    }
    UpdateWindow(top);
    spin(30);
    return tabs;
}

static HWND spinner_of(HWND tabs) { return FindWindowExW(tabs, 0, L"msctls_updown32", 0); }

/* The tabs' places and the up-down's. */
static void dump_tabs(const char *what, HWND tabs) {
    int count = (int)SendMessageW(tabs, TCM_GETITEMCOUNT, 0, 0);
    RECT cr;
    GetClientRect(tabs, &cr);
    UpdateWindow(tabs);
    printf("    %s: client %ld x %ld, selected %d, focus %d, rows %d; tabs", what, cr.right, cr.bottom, (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0), (int)SendMessageW(tabs, TCM_GETCURFOCUS, 0, 0),
           (int)SendMessageW(tabs, TCM_GETROWCOUNT, 0, 0));
    for (int i = 0; i < count; i++) {
        RECT r = {0};
        SendMessageW(tabs, TCM_GETITEMRECT, i, (LPARAM)&r);
        printf(" %ld,%ld..%ld,%ld", r.left, r.top, r.right, r.bottom);
    }
    HWND ud = spinner_of(tabs);
    if (!ud) {
        printf("; no up-down\n");
        return;
    }
    RECT ur;
    int lo = 0, hi = 0;
    GetWindowRect(ud, &ur);
    MapWindowPoints(0, tabs, (POINT *)&ur, 2);
    SendMessageW(ud, UDM_GETRANGE32, (WPARAM)&lo, (LPARAM)&hi);
    printf("; up-down %s at %ld,%ld..%ld,%ld style %08lx ex %08lx id %d range %d..%d position %d\n", IsWindowVisible(ud) ? "shown" : "hidden", ur.left, ur.top, ur.right, ur.bottom,
           (long)GetWindowLongW(ud, GWL_STYLE), (long)GetWindowLongW(ud, GWL_EXSTYLE), (int)GetDlgCtrlID(ud), lo, hi, (int)SendMessageW(ud, UDM_GETPOS32, 0, 0));
}

/* A click on the up-down's client x (from its left when >= 0, else from
 * its right). */
static void click_spinner(HWND tabs, int x) {
    HWND ud = spinner_of(tabs);
    RECT r;
    if (!ud) {
        printf("      (no up-down to click)\n");
        return;
    }
    GetClientRect(ud, &r);
    if (x < 0)
        x += r.right;
    SendMessageW(ud, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, r.bottom / 2));
    SendMessageW(ud, WM_LBUTTONUP, 0, MAKELPARAM(x, r.bottom / 2));
    spin(20);
}

static void hits_along(HWND tabs, int y) {
    RECT cr;
    int last_item = -9;
    UINT last_flags = 0xFFFF;
    GetClientRect(tabs, &cr);
    printf("    TCM_HITTEST along x at y %d (item, flags):", y);
    for (int x = 0; x < cr.right; x++) {
        TCHITTESTINFO ht = {{x, y}, 0};
        int item = (int)SendMessageW(tabs, TCM_HITTEST, 0, (LPARAM)&ht);
        if (item != last_item || ht.flags != last_flags) {
            printf(" %d:%d,%x", x, item, ht.flags);
            last_item = item, last_flags = ht.flags;
        }
    }
    printf("\n");
}

static void tab_checks(DWORD ex) {
    char what[96];
    HWND tabs;
    printf("  the tab control%s\n", ex ? " in a WS_EX_LAYOUTRTL window" : "");

    /* When the up-down comes: tabs 50 wide, one more at a time. */
    printf("   TCS_FIXEDWIDTH tabs 50 x 20 in a control 220 x 28, one more at a time:\n");
    tabs = make_tabs(0, TCS_FIXEDWIDTH, 220, 28, 0, 50, 20);
    for (int i = 0; i < 6; i++) {
        WCHAR text[16];
        TCITEMW ti = {0};
        wsprintfW(text, L"Tab %d", i);
        ti.mask = TCIF_TEXT;
        ti.pszText = text;
        SendMessageW(tabs, TCM_INSERTITEMW, i, (LPARAM)&ti);
        sprintf(what, "%d tabs", i + 1);
        dump_tabs(what, tabs);
    }
    hits_along(tabs, 12);
    hits_along(tabs, 1);
    hits_along(tabs, 23);
    printf("   the last deleted, one at a time:\n");
    for (int i = 5; i >= 3; i--) {
        SendMessageW(tabs, TCM_DELETEITEM, i, 0);
        sprintf(what, "%d tabs", i);
        dump_tabs(what, tabs);
    }
    DestroyWindow(tabs);
    printf("   3 tabs 50 wide (their end at 152), a new control's width changing:\n");
    tabs = make_tabs(0, TCS_FIXEDWIDTH, 220, 28, 3, 50, 20);
    for (int w = 158; w >= 146; w--) {
        SetWindowPos(tabs, 0, 0, 0, w, 28, SWP_NOMOVE | SWP_NOZORDER);
        sprintf(what, "%d wide", w);
        dump_tabs(what, tabs);
    }
    for (int w = 147; w <= 158; w++) {
        SetWindowPos(tabs, 0, 0, 0, w, 28, SWP_NOMOVE | SWP_NOZORDER);
        sprintf(what, "back to %d wide", w);
        dump_tabs(what, tabs);
    }
    DestroyWindow(tabs);
    printf("   new controls 28 high with 3 tabs 50 wide:\n");
    for (int w = 150; w <= 154; w++) {
        tabs = make_tabs(0, TCS_FIXEDWIDTH, w, 28, 3, 50, 20);
        sprintf(what, "%d wide", w);
        dump_tabs(what, tabs);
        DestroyWindow(tabs);
    }
    printf("   which tab a selection scrolls to, six TCS_FIXEDWIDTH tabs 54 x 20:\n");
    static const int wide[] = {200, 250, 300};
    for (int k = 0; k < 3; k++) {
        static const int sel[] = {1, 2, 3, 4, 5, 4, 3, 2, 1, 0, 5, 2, 0, 3, 0, 4};
        tabs = make_tabs(0, TCS_FIXEDWIDTH, wide[k], 28, 6, 54, 20);
        sprintf(what, "%d wide, at first", wide[k]);
        dump_tabs(what, tabs);
        for (int i = 0; i < (int)(sizeof sel / sizeof sel[0]); i++) {
            SendMessageW(tabs, TCM_SETCURSEL, sel[i], 0);
            sprintf(what, "%d wide, TCM_SETCURSEL %d", wide[k], sel[i]);
            dump_tabs(what, tabs);
        }
        SendMessageW(tabs, TCM_SETCURSEL, 0, 0);
        quiet = 1;
        for (int x = wide[k] - 45; x <= wide[k] - 35; x += 10) {
            SendMessageW(tabs, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, 12));
            SendMessageW(tabs, WM_LBUTTONUP, 0, MAKELPARAM(x, 12));
            sprintf(what, "%d wide, from 0 a click at %d,12", wide[k], x);
            dump_tabs(what, tabs);
            SendMessageW(tabs, TCM_SETCURSEL, 0, 0);
        }
        SendMessageW(tabs, WM_KEYDOWN, VK_END, 0);
        sprintf(what, "%d wide, End", wide[k]);
        dump_tabs(what, tabs);
        SendMessageW(tabs, WM_KEYDOWN, VK_LEFT, 0);
        SendMessageW(tabs, WM_KEYDOWN, VK_LEFT, 0);
        sprintf(what, "%d wide, Left twice", wide[k]);
        dump_tabs(what, tabs);
        quiet = 0;
        DestroyWindow(tabs);
    }

    /* The up-down's size by the tabs' height and the control's. */
    printf("   the up-down's place, six TCS_FIXEDWIDTH tabs 54 wide:\n");
    static const int sizes[][3] = {{120, 28, 0}, {120, 28, 16}, {120, 28, 21}, {120, 28, 30}, {120, 60, 30}, {120, 60, 40}, {120, 60, 0}, {200, 28, 0}, {200, 100, 12}, {200, 100, 60}};
    for (int i = 0; i < (int)(sizeof sizes / sizeof sizes[0]); i++) {
        tabs = make_tabs(0, TCS_FIXEDWIDTH, sizes[i][0], sizes[i][1], 6, 54, sizes[i][2]);
        sprintf(what, "control %d x %d, item height %d", sizes[i][0], sizes[i][1], sizes[i][2]);
        dump_tabs(what, tabs);
        DestroyWindow(tabs);
    }
    tabs = make_tabs(0, 0, 120, 28, 6, 0, 0);
    dump_tabs("labels \"Tab N\" in the default font, 120 x 28", tabs);
    DestroyWindow(tabs);
    tabs = make_tabs(0, 0, 380, 28, 6, 0, 0);
    {
        HDC dc = GetDC(tabs);
        SIZE size = {0};
        HFONT font = (HFONT)SendMessageW(tabs, WM_GETFONT, 0, 0), old = font ? (HFONT)SelectObject(dc, font) : 0;
        TEXTMETRICW tm;
        GetTextExtentPoint32W(dc, L"Tab 0", 5, &size);
        GetTextMetricsW(dc, &tm);
        printf("    labels \"Tab N\", 380 x 28: WM_GETFONT %s, \"Tab 0\" is %ld x %ld by GetTextExtentPoint32W, the font %ld high\n", font ? "a font" : "0", size.cx, size.cy, tm.tmHeight);
        if (old)
            SelectObject(dc, old);
        ReleaseDC(tabs, dc);
    }
    dump_tabs("labels \"Tab N\" in the default font, 380 x 28", tabs);
    hits_along(tabs, 12);
    for (int k = 0; k < 2; k++) {
        int last_item = -9, x = k ? 70 : 20;
        UINT last_flags = 0xFFFF;
        printf("    TCM_HITTEST along y at x %d (item, flags):", x);
        for (int y = -1; y < 28; y++) {
            TCHITTESTINFO ht = {{x, y}, 0};
            int item = (int)SendMessageW(tabs, TCM_HITTEST, 0, (LPARAM)&ht);
            if (item != last_item || ht.flags != last_flags) {
                printf(" %d:%d,%x", y, item, ht.flags);
                last_item = item, last_flags = ht.flags;
            }
        }
        printf("\n");
    }
    DestroyWindow(tabs);
    tabs = make_tabs(WS_EX_CLIENTEDGE, TCS_FIXEDWIDTH | WS_BORDER, 120, 40, 6, 54, 0);
    dump_tabs("WS_BORDER and WS_EX_CLIENTEDGE, 120 x 40", tabs);
    DestroyWindow(tabs);
    tabs = make_tabs(0, TCS_FIXEDWIDTH | TCS_MULTILINE, 120, 60, 6, 54, 0);
    dump_tabs("TCS_MULTILINE, 120 x 60", tabs);
    DestroyWindow(tabs);
    tabs = make_tabs(0, TCS_FIXEDWIDTH | TCS_BUTTONS, 120, 28, 6, 54, 0);
    dump_tabs("TCS_BUTTONS, 120 x 28", tabs);
    DestroyWindow(tabs);
    tabs = make_tabs(0, TCS_FIXEDWIDTH | TCS_BOTTOM, 120, 60, 6, 54, 0);
    dump_tabs("TCS_BOTTOM, 120 x 60", tabs);
    DestroyWindow(tabs);

    /* Scrolling with the buttons. */
    printf("   six TCS_FIXEDWIDTH tabs 54 x 20 in a control 120 x 28, the up-down's buttons:\n");
    tabs = make_tabs(0, TCS_FIXEDWIDTH, 120, 28, 6, 54, 20);
    dump_tabs("at first", tabs);
    hits_along(tabs, 12);
    for (int i = 0; i < 7; i++) {
        printf("     a click 5 inside the up-down's client right:\n");
        click_spinner(tabs, -5);
        dump_tabs("then", tabs);
    }
    hits_along(tabs, 12);
    for (int i = 0; i < 7; i++) {
        printf("     a click 5 inside the up-down's client left:\n");
        click_spinner(tabs, 5);
        dump_tabs("then", tabs);
    }

    /* The selection brought into view. */
    printf("   TCM_SETCURSEL:\n");
    static const int order[] = {1, 2, 3, 4, 5, 4, 3, 2, 1, 0, 5, 0, 3};
    for (int i = 0; i < (int)(sizeof order / sizeof order[0]); i++) {
        SendMessageW(tabs, TCM_SETCURSEL, order[i], 0);
        sprintf(what, "TCM_SETCURSEL %d", order[i]);
        dump_tabs(what, tabs);
    }
    printf("   scrolled to the end with tab 3 selected, then to the start:\n");
    for (int i = 0; i < 6; i++)
        click_spinner(tabs, -5);
    dump_tabs("at the end", tabs);
    for (int i = 0; i < 6; i++)
        click_spinner(tabs, 5);
    dump_tabs("at the start", tabs);
    SendMessageW(tabs, TCM_SETCURSEL, 3, 0);
    dump_tabs("TCM_SETCURSEL 3 again (already selected)", tabs);
    SendMessageW(tabs, TCM_SETCURFOCUS, 5, 0);
    dump_tabs("TCM_SETCURFOCUS 5", tabs);
    SendMessageW(tabs, TCM_SETCURSEL, 0, 0);
    dump_tabs("TCM_SETCURSEL 0", tabs);
    printf("   the keys, from tab 0:\n");
    static const struct { WPARAM vk; const char *name; } keys[] = {{VK_RIGHT, "Right"}, {VK_RIGHT, "Right"}, {VK_RIGHT, "Right"}, {VK_RIGHT, "Right"}, {VK_RIGHT, "Right"}, {VK_LEFT, "Left"}, {VK_LEFT, "Left"},
                                                                 {VK_LEFT, "Left"},   {VK_LEFT, "Left"},   {VK_LEFT, "Left"},   {VK_END, "End"},     {VK_HOME, "Home"}};
    SetFocus(tabs);
    for (int i = 0; i < (int)(sizeof keys / sizeof keys[0]); i++) {
        SendMessageW(tabs, WM_KEYDOWN, keys[i].vk, 0);
        SendMessageW(tabs, WM_KEYUP, keys[i].vk, 0);
        dump_tabs(keys[i].name, tabs);
    }
    printf("   a click on the tab cut off by the up-down (client 70,12), then again:\n");
    for (int i = 0; i < 3; i++) {
        SendMessageW(tabs, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(70, 12));
        SendMessageW(tabs, WM_LBUTTONUP, 0, MAKELPARAM(70, 12));
        dump_tabs("then", tabs);
    }
    printf("   WM_HSCROLL sent by the program:\n");
    SendMessageW(tabs, TCM_SETCURSEL, 0, 0);
    dump_tabs("TCM_SETCURSEL 0", tabs);
    SendMessageW(tabs, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 3), 0);
    dump_tabs("SB_THUMBPOSITION 3, lParam 0", tabs);
    SendMessageW(tabs, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 1), (LPARAM)spinner_of(tabs));
    dump_tabs("SB_THUMBPOSITION 1 from the up-down", tabs);
    SendMessageW(tabs, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 9), (LPARAM)spinner_of(tabs));
    dump_tabs("SB_THUMBPOSITION 9 from the up-down", tabs);
    SendMessageW(tabs, WM_HSCROLL, MAKEWPARAM(SB_LINERIGHT, 0), (LPARAM)spinner_of(tabs));
    dump_tabs("SB_LINERIGHT from the up-down", tabs);
    SendMessageW(tabs, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 0), (LPARAM)spinner_of(tabs));
    dump_tabs("SB_THUMBPOSITION 0 from the up-down", tabs);
    if (spinner_of(tabs)) {
        SendMessageW(spinner_of(tabs), UDM_SETPOS32, 0, 2);
        dump_tabs("UDM_SETPOS32 2 on the up-down", tabs);
        SendMessageW(spinner_of(tabs), UDM_SETPOS32, 0, 0);
    }
    printf("   scrolled by 3, then tabs deleted from the end, then the control made wider:\n");
    SendMessageW(tabs, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 3), (LPARAM)spinner_of(tabs));
    dump_tabs("scrolled to 3", tabs);
    for (int i = 5; i >= 2; i--) {
        SendMessageW(tabs, TCM_DELETEITEM, i, 0);
        sprintf(what, "tab %d deleted", i);
        dump_tabs(what, tabs);
    }
    for (int i = 2; i < 6; i++) {
        WCHAR text[16];
        TCITEMW ti = {0};
        wsprintfW(text, L"Tab %d", i);
        ti.mask = TCIF_TEXT;
        ti.pszText = text;
        SendMessageW(tabs, TCM_INSERTITEMW, i, (LPARAM)&ti);
    }
    dump_tabs("six tabs again", tabs);
    SendMessageW(tabs, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 3), (LPARAM)spinner_of(tabs));
    dump_tabs("scrolled to 3", tabs);
    static const int widths[] = {200, 280, 330, 400, 120};
    for (int i = 0; i < 5; i++) {
        SetWindowPos(tabs, 0, 0, 0, widths[i], 28, SWP_NOMOVE | SWP_NOZORDER);
        sprintf(what, "%d wide", widths[i]);
        dump_tabs(what, tabs);
    }
    SendMessageW(tabs, TCM_DELETEALLITEMS, 0, 0);
    dump_tabs("TCM_DELETEALLITEMS", tabs);
    DestroyWindow(tabs);

    /* A mirrored control. */
    if (ex) {
        printf("   a WS_EX_LAYOUTRTL control (its parent's), six TCS_FIXEDWIDTH tabs 54 x 20 in 120 x 28:\n");
        tabs = make_tabs(0, TCS_FIXEDWIDTH, 120, 28, 6, 54, 20);
        RECT tr, ur = {0};
        GetWindowRect(tabs, &tr);
        if (spinner_of(tabs))
            GetWindowRect(spinner_of(tabs), &ur);
        printf("    the control's ex style %08lx; the up-down on the screen at %ld..%ld of the control's 0..%ld\n", (long)GetWindowLongW(tabs, GWL_EXSTYLE), ur.left - tr.left, ur.right - tr.left, tr.right - tr.left);
        dump_tabs("at first", tabs);
        for (int i = 0; i < 2; i++) {
            printf("     a click 5 inside the up-down's client right:\n");
            click_spinner(tabs, -5);
            dump_tabs("then", tabs);
        }
        printf("     a click 5 inside the up-down's client left:\n");
        click_spinner(tabs, 5);
        dump_tabs("then", tabs);
        SendMessageW(tabs, TCM_SETCURSEL, 5, 0);
        dump_tabs("TCM_SETCURSEL 5", tabs);
        DestroyWindow(tabs);
    }
}

/* ── a header's dividers ──────────────────────────────────────────────── */

static void header_case(const int *widths, int count, DWORD style) {
    HWND head = CreateWindowExW(0, WC_HEADERW, L"", WS_CHILD | WS_VISIBLE | HDS_HORZ | style, 10, 10, 360, 20, top, (HMENU)62, inst, 0);
    printf("    items");
    for (int i = 0; i < count; i++) {
        HDITEMW hi = {0};
        hi.mask = HDI_TEXT | HDI_WIDTH;
        hi.cxy = widths[i];
        hi.pszText = (WCHAR *)L"One";
        SendMessageW(head, HDM_INSERTITEMW, i, (LPARAM)&hi);
        printf(" %d", widths[i]);
    }
    printf("%s (flags, item):", style ? ", HDS_BUTTONS" : "");
    UINT last_flags = 0xFFFF;
    int last_item = -9;
    for (int x = 0; x < 360; x++) {
        HDHITTESTINFO ht = {{x, 10}, 0, 0};
        SendMessageW(head, HDM_HITTEST, 0, (LPARAM)&ht);
        if (ht.flags != last_flags || ht.iItem != last_item) {
            printf(" %d:%x,%d", x, ht.flags, ht.iItem);
            last_flags = ht.flags, last_item = ht.iItem;
        }
    }
    printf("\n");
    DestroyWindow(head);
}

static void header_checks(void) {
    printf("  a header 360 wide, HDM_HITTEST along x at y 10\n");
    static const int a[] = {60, 80}, b[] = {60, 0, 80}, c[] = {60, 10, 80}, d[] = {60, 16, 17, 18, 80}, e[] = {5, 5, 60}, f[] = {60, 0, 0, 40}, g[] = {0, 60}, h[] = {300, 60}, i[] = {300, 52}, j[] = {20, 24, 30};
    header_case(a, 2, 0);
    header_case(a, 2, HDS_BUTTONS);
    header_case(b, 3, 0);
    header_case(c, 3, 0);
    header_case(d, 5, 0);
    header_case(e, 3, 0);
    header_case(f, 4, 0);
    header_case(g, 2, 0);
    header_case(h, 2, 0);
    header_case(i, 2, 0);
    header_case(j, 3, 0);
}

/* ── a tree view's row ────────────────────────────────────────────────── */

static HIMAGELIST images_of(int size) {
    HIMAGELIST list = ImageList_Create(size, size, ILC_COLOR24, 2, 2);
    HDC screen = GetDC(0);
    HBITMAP bmp = CreateCompatibleBitmap(screen, size * 3, size);
    ReleaseDC(0, screen);
    ImageList_Add(list, bmp, 0);
    DeleteObject(bmp);
    return list;
}

static void tree_case(const char *what, DWORD style, int normal, int state, int indent) {
    HWND tree = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | style, 10, 40, 300, 80, top, (HMENU)63, inst, 0);
    HIMAGELIST nl = normal ? images_of(normal) : 0, sl = state ? images_of(state) : 0;
    if (nl)
        SendMessageW(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)nl);
    if (sl)
        SendMessageW(tree, TVM_SETIMAGELIST, TVSIL_STATE, (LPARAM)sl);
    if (indent)
        SendMessageW(tree, TVM_SETINDENT, indent, 0);
    TVINSERTSTRUCTW tv = {0};
    tv.hInsertAfter = TVI_LAST;
    tv.item.mask = TVIF_TEXT | TVIF_STATE;
    tv.item.pszText = (WCHAR *)L"Root";
    tv.item.state = sl ? INDEXTOSTATEIMAGEMASK(1) : 0;
    tv.item.stateMask = TVIS_STATEIMAGEMASK;
    HTREEITEM root = (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&tv);
    tv.hParent = root;
    tv.item.pszText = (WCHAR *)L"Leaf";
    HTREEITEM leaf = (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&tv);
    SendMessageW(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    UpdateWindow(tree);
    printf("    %s: indent %d, item height %d\n", what, (int)SendMessageW(tree, TVM_GETINDENT, 0, 0), (int)SendMessageW(tree, TVM_GETITEMHEIGHT, 0, 0));
    HTREEITEM items[2] = {root, leaf};
    for (int row = 0; row < 2; row++) {
        RECT text, whole;
        *(HTREEITEM *)&text = items[row];
        SendMessageW(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&text);
        *(HTREEITEM *)&whole = items[row];
        SendMessageW(tree, TVM_GETITEMRECT, FALSE, (LPARAM)&whole);
        printf("     row %d: text rectangle %ld %ld %ld %ld, row %ld %ld %ld %ld; TVM_HITTEST along x (flags):", row, text.left, text.top, text.right, text.bottom, whole.left, whole.top, whole.right, whole.bottom);
        UINT last_flags = 0xFFFF;
        for (int x = 0; x < 296; x++) {
            TVHITTESTINFO ht = {{x, (text.top + text.bottom) / 2}, 0, 0};
            SendMessageW(tree, TVM_HITTEST, 0, (LPARAM)&ht);
            if (ht.flags != last_flags) {
                printf(" %d:%x", x, ht.flags);
                last_flags = ht.flags;
            }
        }
        printf("\n");
    }
    DestroyWindow(tree);
    if (nl)
        ImageList_Destroy(nl);
    if (sl)
        ImageList_Destroy(sl);
}

static void tree_checks(void) {
    printf("  a tree view 300 x 80 with WS_EX_CLIENTEDGE, \"Root\" and under it \"Leaf\"\n");
    static const struct { const char *name; DWORD style; } styles[] = {
        {"no style", 0},
        {"TVS_HASLINES", TVS_HASLINES},
        {"TVS_HASBUTTONS", TVS_HASBUTTONS},
        {"TVS_LINESATROOT", TVS_LINESATROOT},
        {"TVS_HASLINES | TVS_LINESATROOT", TVS_HASLINES | TVS_LINESATROOT},
        {"TVS_HASBUTTONS | TVS_LINESATROOT", TVS_HASBUTTONS | TVS_LINESATROOT},
        {"TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS", TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS},
        {"TVS_HASLINES | TVS_HASBUTTONS", TVS_HASLINES | TVS_HASBUTTONS},
        {"TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | TVS_FULLROWSELECT", TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | TVS_FULLROWSELECT},
        {"TVS_FULLROWSELECT", TVS_FULLROWSELECT},
        {"TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | TVS_CHECKBOXES", TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | TVS_CHECKBOXES},
    };
    char what[160];
    for (int i = 0; i < (int)(sizeof styles / sizeof styles[0]); i++)
        tree_case(styles[i].name, styles[i].style, 0, 0, 0);
    static const int lists[][2] = {{16, 0}, {0, 16}, {16, 16}, {32, 0}, {24, 16}, {16, 13}};
    for (int i = 0; i < (int)(sizeof lists / sizeof lists[0]); i++) {
        sprintf(what, "TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, images %d, state images %d", lists[i][0], lists[i][1]);
        tree_case(what, TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, lists[i][0], lists[i][1], 0);
        sprintf(what, "no style, images %d, state images %d", lists[i][0], lists[i][1]);
        tree_case(what, 0, lists[i][0], lists[i][1], 0);
    }
    tree_case("TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, TVM_SETINDENT 30", TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, 0, 0, 30);
    tree_case("TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, TVM_SETINDENT 30, images 16", TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, 16, 0, 30);
}

/* ── TB_HITTEST ───────────────────────────────────────────────────────── */

static void toolbar_case(const char *what, DWORD style, const BYTE *kinds, int count) {
    HWND tool = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NORESIZE | CCS_NOPARENTALIGN | CCS_NODIVIDER | style, 10, 120, 300, 60, top, (HMENU)75, inst, 0);
    TBBUTTON buttons[8];
    RECT r;
    SendMessageW(tool, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    memset(buttons, 0, sizeof buttons);
    for (int i = 0; i < count; i++) {
        buttons[i].iBitmap = kinds[i] == 1 ? 8 : I_IMAGENONE;
        buttons[i].idCommand = 800 + i;
        buttons[i].fsState = (BYTE)(kinds[i] == 2 ? TBSTATE_HIDDEN : kinds[i] == 3 ? 0 : kinds[i] == 4 ? TBSTATE_ENABLED | TBSTATE_WRAP : TBSTATE_ENABLED);
        buttons[i].fsStyle = (BYTE)(kinds[i] == 1 ? BTNS_SEP : BTNS_BUTTON);
    }
    SendMessageW(tool, TB_ADDBUTTONSW, count, (LPARAM)buttons);
    UpdateWindow(tool);
    printf("    %s; TB_GETITEMRECT", what);
    for (int i = 0; i < count; i++) {
        memset(&r, 0, sizeof r);
        int ok = (int)SendMessageW(tool, TB_GETITEMRECT, i, (LPARAM)&r);
        printf(" %d:%ld,%ld..%ld,%ld%s", i, r.left, r.top, r.right, r.bottom, ok ? "" : "(0)");
    }
    printf("\n");
    static const int ys[] = {-1, 0, 1, 10, 21, 22, 23, 30, 45, 59, 60};
    for (int k = 0; k < (int)(sizeof ys / sizeof ys[0]); k++) {
        int last = -99;
        printf("     TB_HITTEST along x at y %d:", ys[k]);
        for (int x = -3; x < 303; x++) {
            POINT pt = {x, ys[k]};
            int hit = (int)SendMessageW(tool, TB_HITTEST, 0, (LPARAM)&pt);
            if (hit != last) {
                printf(" %d:%d", x, hit);
                last = hit;
            }
        }
        printf("\n");
    }
    DestroyWindow(tool);
}

static void toolbar_checks(void) {
    printf("  a toolbar 300 x 60 (CCS_NORESIZE | CCS_NOPARENTALIGN | CCS_NODIVIDER), buttons without images\n");
    static const BYTE two[] = {0, 0}, sep[] = {0, 1, 0, 0}, hidden[] = {0, 2, 0}, disabled[] = {0, 3, 0}, wrap[] = {0, 4, 0, 0}, seps[] = {1, 0, 1, 1, 0, 1}, one[] = {0};
    toolbar_case("two buttons", 0, two, 2);
    toolbar_case("two buttons, TBSTYLE_FLAT", TBSTYLE_FLAT, two, 2);
    toolbar_case("two buttons, TBSTYLE_LIST", TBSTYLE_LIST, two, 2);
    toolbar_case("a button, a separator 8 wide, two buttons", 0, sep, 4);
    toolbar_case("a button, a hidden one, a button", 0, hidden, 3);
    toolbar_case("a button, a disabled one, a button", 0, disabled, 3);
    toolbar_case("a button, one with TBSTATE_WRAP, two buttons", 0, wrap, 4);
    toolbar_case("separator, button, two separators, button, separator", 0, seps, 6);
    toolbar_case("one button", 0, one, 1);
    toolbar_case("no buttons", 0, one, 0);
}

/* ── a tracking tooltip ───────────────────────────────────────────────── */

static void tip_case(const char *what, DWORD style, UINT flags, int x, int y) {
    HWND tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, L"", WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP | style, 0, 0, 0, 0, top, 0, inst, 0);
    TOOLINFOW ti;
    RECT wr, cr;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V1_SIZE;
    ti.uFlags = flags;
    ti.hwnd = top;
    ti.uId = 1;
    ti.lpszText = (WCHAR *)L"A tip";
    SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(x, y));
    SendMessageW(tip, TTM_TRACKACTIVATE, TRUE, (LPARAM)&ti);
    spin(150);
    GetWindowRect(tip, &wr);
    GetClientRect(tip, &cr);
    MapWindowPoints(tip, 0, (POINT *)&cr, 2);
    printf("    %s, TTM_TRACKPOSITION %d,%d: window %ld,%ld..%ld,%ld, client %ld,%ld..%ld,%ld, style %08lx, visible %d\n", what, x, y, wr.left, wr.top, wr.right, wr.bottom, cr.left, cr.top, cr.right, cr.bottom,
           (long)GetWindowLongW(tip, GWL_STYLE), IsWindowVisible(tip) != 0);
    SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(x + 37, y + 11));
    spin(50);
    GetWindowRect(tip, &wr);
    printf("     then TTM_TRACKPOSITION %d,%d: window %ld,%ld..%ld,%ld\n", x + 37, y + 11, wr.left, wr.top, wr.right, wr.bottom);
    DestroyWindow(tip);
}

static void tip_checks(void) {
    RECT wr;
    GetWindowRect(top, &wr);
    printf("  tracking tooltips \"A tip\" of a window at %ld,%ld..%ld,%ld (the screen %d x %d)\n", wr.left, wr.top, wr.right, wr.bottom, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    tip_case("TTF_TRACK | TTF_ABSOLUTE", 0, TTF_TRACK | TTF_ABSOLUTE, 300, 250);
    tip_case("TTF_TRACK", 0, TTF_TRACK, 300, 250);
    tip_case("TTF_TRACK, off the window", 0, TTF_TRACK, 600, 450);
    tip_case("TTF_TRACK | TTF_ABSOLUTE, off the window", 0, TTF_TRACK | TTF_ABSOLUTE, 600, 450);
    tip_case("TTF_TRACK | TTF_ABSOLUTE | TTF_CENTERTIP", 0, TTF_TRACK | TTF_ABSOLUTE | TTF_CENTERTIP, 300, 250);
    tip_case("TTF_TRACK | TTF_CENTERTIP, off the window", 0, TTF_TRACK | TTF_CENTERTIP, 600, 450);
    tip_case("TTS_BALLOON, TTF_TRACK | TTF_ABSOLUTE", TTS_BALLOON, TTF_TRACK | TTF_ABSOLUTE, 300, 250);
    tip_case("TTS_BALLOON, TTF_TRACK, off the window", TTS_BALLOON, TTF_TRACK, 600, 450);
    tip_case("TTS_BALLOON, TTF_TRACK | TTF_ABSOLUTE | TTF_CENTERTIP", TTS_BALLOON, TTF_TRACK | TTF_ABSOLUTE | TTF_CENTERTIP, 300, 250);
}

/* ── a date picker's dropped calendar ─────────────────────────────────── */

static void picker_case(DWORD ex, DWORD style, int x, int y, int w, int h) {
    HWND dtp = CreateWindowExW(ex, DATETIMEPICK_CLASSW, L"", WS_CHILD | WS_VISIBLE | style, x, y, w, h, top, (HMENU)76, inst, 0);
    SYSTEMTIME st = {2020, 5, 5, 15, 0, 0, 0, 0};
    RECT wr, cr;
    SendMessageW(dtp, DTM_SETFORMATW, 0, (LPARAM)L"dd/MM/yyyy");
    SendMessageW(dtp, DTM_SETSYSTEMTIME, GDT_VALID, (LPARAM)&st);
    UpdateWindow(top);
    spin(50);
    GetWindowRect(dtp, &wr);
    GetClientRect(dtp, &cr);
    printf("    a date picker %d x %d at the parent's %d,%d, style %04lx, ex style %lx (client %ld x %ld):\n", w, h, x, y, (long)style, (long)ex, cr.right, cr.bottom);
    /* Its button: 8 inside its client right, wherever that is on the screen. */
    POINT pt = {cr.right - 8, cr.bottom / 2};
    ClientToScreen(dtp, &pt);
    mouse(pt.x, pt.y, 0);
    spin(50);
    mouse(pt.x, pt.y, MOUSEEVENTF_LEFTDOWN);
    mouse(pt.x, pt.y, MOUSEEVENTF_LEFTUP);
    spin(600);
    DestroyWindow(dtp);
    spin(50);
}

static void picker_checks(DWORD ex) {
    RECT wr;
    GetWindowRect(top, &wr);
    printf("  date pickers in a%s window at %ld,%ld..%ld,%ld\n", ex ? " WS_EX_LAYOUTRTL" : "n unmirrored", wr.left, wr.top, wr.right, wr.bottom);
    picker_case(0, 0, 10, 150, 150, 24);
    picker_case(0, 0, 200, 150, 150, 24);
    picker_case(0, 0, 10, 150, 250, 24);
    picker_case(0, 0, 10, 150, 100, 30);
    picker_case(0, DTS_RIGHTALIGN, 10, 150, 150, 24);
    picker_case(0, DTS_RIGHTALIGN, 100, 150, 250, 24);
    picker_case(0, DTS_RIGHTALIGN, 200, 150, 150, 24);
    picker_case(WS_EX_CLIENTEDGE, 0, 10, 150, 150, 24);
    picker_case(0, WS_BORDER, 10, 150, 150, 24);
    picker_case(0, 0, 10, 20, 150, 24);
}

static HWND make_top(DWORD ex) {
    HWND hwnd = CreateWindowExW(ex, L"Tabs917", L"tabs917", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 400, 300, 0, 0, inst, 0);
    SetForegroundWindow(hwnd);
    SetFocus(hwnd);
    UpdateWindow(hwnd);
    spin(100);
    return hwnd;
}

int main(void) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_DATE_CLASSES | ICC_BAR_CLASSES | ICC_TAB_CLASSES | ICC_TREEVIEW_CLASSES | ICC_UPDOWN_CLASS};
    OSVERSIONINFOW ver = {sizeof ver};
    setvbuf(stdout, 0, _IONBF, 0);
    inst = GetModuleHandleW(0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.lpszClassName = L"Tabs917";
    RegisterClassW(&wc);
#pragma warning(suppress : 4996)
    GetVersionExW(&ver);
    printf("tabs917: Windows %lu.%lu.%lu, SM_CXHSCROLL %d, SM_CXVSCROLL %d, SM_CYHSCROLL %d, SM_CXEDGE %d, SM_CXBORDER %d\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber, GetSystemMetrics(SM_CXHSCROLL),
           GetSystemMetrics(SM_CXVSCROLL), GetSystemMetrics(SM_CYHSCROLL), GetSystemMetrics(SM_CXEDGE), GetSystemMetrics(SM_CXBORDER));
    for (int mirrored = 0; mirrored < 2; mirrored++) {
        top = make_top(mirrored ? WS_EX_LAYOUTRTL : 0);
        printf("%s window at 100,100, 400 x 300\n", mirrored ? "a WS_EX_LAYOUTRTL" : "an unmirrored");
        tab_checks(mirrored ? WS_EX_LAYOUTRTL : 0);
        if (!mirrored) {
            header_checks();
            tree_checks();
            toolbar_checks();
            tip_checks();
        }
        picker_checks(mirrored ? WS_EX_LAYOUTRTL : 0);
        DestroyWindow(top);
    }
    printf("done\n");
    return 0;
}
