/* lbhscroll2736.c: when a list box shows its horizontal scroll bar (#2736).
 *
 * Measures on Windows (comctl32 6 with manifest, comctl32 5 with
 * -DNOMANIFEST, x64 and x86):
 *   1. Creation trace (plain LISTBOX and a Delphi-style superclass over
 *      LISTBOX): GWL_STYLE, GetClientRect, GetScrollInfo and
 *      GetScrollBarInfo at WM_NCCREATE, WM_NCCALCSIZE, WM_CREATE and
 *      WM_SIZE, with/without WS_HSCROLL, WS_VSCROLL, LBS_DISABLENOSCROLL,
 *      WS_BORDER, WS_EX_CLIENTEDGE, LBS_OWNERDRAWFIXED,
 *      LBS_OWNERDRAWVARIABLE and LBS_MULTICOLUMN.
 *   2. LB_ADDSTRING of narrow and wide strings, and WM_MEASUREITEM setting
 *      itemWidth=500: whether LB_GETHORIZONTALEXTENT or WS_HSCROLL changes
 *      without LB_SETHORIZONTALEXTENT.
 *   3. LB_SETHORIZONTALEXTENT and LB_GETHORIZONTALEXTENT across styles and
 *      thresholds (0, < client_w, client_w - 1, client_w, client_w + 1,
 *      500, back down to client_w, client_w - 1, 0, negative).
 *   4. Mutual cascade between WS_HSCROLL and WS_VSCROLL when showing one
 *      shrinks the client area enough to require the other, LB_DELETESTRING,
 *      LB_RESETCONTENT and MoveWindow.
 *   5. WM_HSCROLL codes (line, page, thumbposition, thumbtrack, left,
 *      right), LB_GETITEMRECT and WM_DRAWITEM (rcItem, WindowOrg,
 *      ViewportOrg, ClipBox) when scrolled horizontally.
 *   6. LBS_MULTICOLUMN with WS_HSCROLL and LB_SETCOLUMNWIDTH.
 *   7. ShowScrollBar, EnableScrollBar and SetWindowLong(GWL_STYLE) on a
 *      list box.
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifndef NOMANIFEST
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#ifndef STATE_SYSTEM_INVISIBLE
#define STATE_SYSTEM_INVISIBLE 0x00008000
#endif

static HWND top;
static WNDPROC orig_lb_proc;
static int trace_create;
static int measure_h = 18;
static int measure_w = 0;
static int log_draw;

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(90000);
    printf("WATCHDOG TIMEOUT\n");
    fflush(stdout);
    ExitProcess(3);
}

static void print_bar(HWND hwnd, int bar) {
    SCROLLINFO si;
    ZeroMemory(&si, sizeof si);
    si.cbSize = sizeof si;
    si.fMask = SIF_ALL;
    SetLastError(0xdeadbeef);
    BOOL ok = GetScrollInfo(hwnd, bar, &si);
    DWORD err = GetLastError();
    printf(" | %s ", bar == SB_HORZ ? "H" : "V");
    if (ok) {
        printf("%d..%d p%u pos=%d trk=%d", si.nMin, si.nMax, si.nPage, si.nPos, si.nTrackPos);
    } else {
        printf("none(%lu)", err);
    }
    SCROLLBARINFO sbi;
    ZeroMemory(&sbi, sizeof sbi);
    sbi.cbSize = sizeof sbi;
    if (GetScrollBarInfo(hwnd, bar == SB_HORZ ? OBJID_HSCROLL : OBJID_VSCROLL, &sbi)) {
        printf(" st=%lx,%lx,%lx,%lx,%lx,%lx",
               sbi.rgstate[0], sbi.rgstate[1], sbi.rgstate[2],
               sbi.rgstate[3], sbi.rgstate[4], sbi.rgstate[5]);
        if (!(sbi.rgstate[0] & STATE_SYSTEM_INVISIBLE)) {
            printf(" th=%d..%d btn=%d", sbi.xyThumbTop, sbi.xyThumbBottom, sbi.dxyLineButton);
        }
    } else {
        printf(" sbi=fail(%lu)", GetLastError());
    }
}

static void dump(const char *what, HWND hwnd) {
    LONG style = GetWindowLongW(hwnd, GWL_STYLE);
    RECT rc = {0, 0, 0, 0};
    GetClientRect(hwnd, &rc);
    LRESULT ext = SendMessageW(hwnd, LB_GETHORIZONTALEXTENT, 0, 0);
    LRESULT top_idx = SendMessageW(hwnd, LB_GETTOPINDEX, 0, 0);
    printf("  %s: style=%c%c(%08lx) client=%ldx%ld ext=%ld top=%ld",
           what,
           (style & WS_HSCROLL) ? 'H' : '-',
           (style & WS_VSCROLL) ? 'V' : '-',
           (unsigned long)(DWORD)style,
           rc.right - rc.left, rc.bottom - rc.top,
           (long)ext, (long)top_idx);
    print_bar(hwnd, SB_HORZ);
    print_bar(hwnd, SB_VERT);
    printf("\n");
}

static void dump_brief(const char *what, HWND hwnd) {
    LONG style = GetWindowLongW(hwnd, GWL_STYLE);
    RECT rc = {0, 0, 0, 0};
    GetClientRect(hwnd, &rc);
    printf("    %s: style=%c%c(%08lx) client=%ldx%ld",
           what,
           (style & WS_HSCROLL) ? 'H' : '-',
           (style & WS_VSCROLL) ? 'V' : '-',
           (unsigned long)(DWORD)style,
           rc.right - rc.left, rc.bottom - rc.top);
    print_bar(hwnd, SB_HORZ);
    print_bar(hwnd, SB_VERT);
    printf("\n");
}

static LRESULT CALLBACK super_lb_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (!trace_create) {
        return CallWindowProcW(orig_lb_proc, hwnd, msg, wp, lp);
    }
    const char *mname = NULL;
    switch (msg) {
    case WM_NCCREATE: mname = "WM_NCCREATE"; break;
    case WM_NCCALCSIZE: mname = "WM_NCCALCSIZE"; break;
    case WM_CREATE: mname = "WM_CREATE"; break;
    case WM_SIZE: mname = "WM_SIZE"; break;
    case WM_STYLECHANGING: mname = "WM_STYLECHANGING"; break;
    case WM_STYLECHANGED: mname = "WM_STYLECHANGED"; break;
    }
    if (mname) {
        char buf[64];
        snprintf(buf, sizeof buf, "before %s(wp=%llx)", mname, (unsigned long long)wp);
        dump_brief(buf, hwnd);
    }
    LRESULT r = CallWindowProcW(orig_lb_proc, hwnd, msg, wp, lp);
    if (mname) {
        char buf[64];
        snprintf(buf, sizeof buf, "after  %s -> %lld", mname, (long long)r);
        dump_brief(buf, hwnd);
    }
    return r;
}

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_MEASUREITEM) {
        MEASUREITEMSTRUCT *mis = (MEASUREITEMSTRUCT *)lp;
        if (trace_create) {
            printf("    parent WM_MEASUREITEM id=%u item=%u w=%u h=%u\n",
                   mis->CtlID, mis->itemID, mis->itemWidth, mis->itemHeight);
        }
        if (measure_h > 0) mis->itemHeight = (UINT)measure_h;
        if (measure_w > 0) mis->itemWidth = (UINT)measure_w;
        return TRUE;
    }
    if (msg == WM_DRAWITEM && log_draw) {
        DRAWITEMSTRUCT *dis = (DRAWITEMSTRUCT *)lp;
        POINT worg = {0, 0}, vorg = {0, 0};
        RECT clip = {0, 0, 0, 0};
        GetWindowOrgEx(dis->hDC, &worg);
        GetViewportOrgEx(dis->hDC, &vorg);
        int ck = GetClipBox(dis->hDC, &clip);
        printf("    WM_DRAWITEM item=%u act=%x st=%x rc=(%ld,%ld,%ld,%ld) worg=(%ld,%ld) vorg=(%ld,%ld) clip=%d(%ld,%ld,%ld,%ld)\n",
               dis->itemID, dis->itemAction, dis->itemState,
               dis->rcItem.left, dis->rcItem.top, dis->rcItem.right, dis->rcItem.bottom,
               worg.x, worg.y, vorg.x, vorg.y,
               ck, clip.left, clip.top, clip.right, clip.bottom);
        return TRUE;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void part1_creation(void) {
    static const struct {
        const char *name;
        const WCHAR *cls;
        DWORD ex;
        DWORD style;
    } cases[] = {
        {"plain_none", L"LISTBOX", 0, 0},
        {"plain_H", L"LISTBOX", 0, WS_HSCROLL},
        {"plain_V", L"LISTBOX", 0, WS_VSCROLL},
        {"plain_HV", L"LISTBOX", 0, WS_HSCROLL | WS_VSCROLL},
        {"plain_H_dis", L"LISTBOX", 0, WS_HSCROLL | LBS_DISABLENOSCROLL},
        {"plain_V_dis", L"LISTBOX", 0, WS_VSCROLL | LBS_DISABLENOSCROLL},
        {"plain_HV_dis", L"LISTBOX", 0, WS_HSCROLL | WS_VSCROLL | LBS_DISABLENOSCROLL},
        {"super_HV", L"TNewCheckListBox", 0, WS_HSCROLL | WS_VSCROLL},
        {"super_HV_dis", L"TNewCheckListBox", 0, WS_HSCROLL | WS_VSCROLL | LBS_DISABLENOSCROLL},
        {"super_inno", L"TNewCheckListBox", WS_EX_CLIENTEDGE,
         WS_HSCROLL | WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT},
        {"super_odfix", L"TNewCheckListBox", WS_EX_CLIENTEDGE,
         WS_HSCROLL | WS_VSCROLL | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOTIFY},
        {"super_multicol_H", L"TNewCheckListBox", 0, WS_HSCROLL | LBS_MULTICOLUMN},
        {"super_multicol_HV", L"TNewCheckListBox", 0, WS_HSCROLL | WS_VSCROLL | LBS_MULTICOLUMN},
        {"super_multicol_H_dis", L"TNewCheckListBox", 0, WS_HSCROLL | LBS_MULTICOLUMN | LBS_DISABLENOSCROLL},
    };
    printf("=== PART 1: CREATION ===\n");
    measure_h = 18;
    measure_w = 0;
    for (int i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        printf("create %s\n", cases[i].name);
        trace_create = 1;
        HWND lb = CreateWindowExW(cases[i].ex, cases[i].cls, L"",
                                  WS_CHILD | WS_VISIBLE | cases[i].style,
                                  10, 10, 200, 96, top, (HMENU)(INT_PTR)101, 0, 0);
        trace_create = 0;
        dump("created", lb);
        DestroyWindow(lb);
    }
}

static void part2_strings_and_measure(void) {
    printf("=== PART 2: STRINGS AND MEASURE ===\n");
    WCHAR wide400[401];
    for (int i = 0; i < 400; i++) wide400[i] = L'W';
    wide400[400] = 0;

    static const struct {
        const char *name;
        DWORD style;
        int mw;
    } cases[] = {
        {"plain_HV", WS_HSCROLL | WS_VSCROLL | LBS_HASSTRINGS, 0},
        {"odfix_HV", WS_HSCROLL | WS_VSCROLL | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS, 500},
        {"odvar_HV_str", WS_HSCROLL | WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS, 500},
        {"odvar_HV_nostr", WS_HSCROLL | WS_VSCROLL | LBS_OWNERDRAWVARIABLE, 500},
    };
    for (int i = 0; i < 4; i++) {
        printf("strings %s\n", cases[i].name);
        measure_h = 18;
        measure_w = cases[i].mw;
        HWND lb = CreateWindowExW(0, L"TNewCheckListBox", L"",
                                  WS_CHILD | WS_VISIBLE | cases[i].style,
                                  10, 10, 200, 96, top, (HMENU)(INT_PTR)102, 0, 0);
        dump("made", lb);
        SendMessageW(lb, LB_ADDSTRING, 0, (cases[i].style & LBS_HASSTRINGS) || !(cases[i].style & (LBS_OWNERDRAWFIXED | LBS_OWNERDRAWVARIABLE)) ? (LPARAM)L"short" : 111);
        dump("add_short", lb);
        SendMessageW(lb, LB_ADDSTRING, 0, (cases[i].style & LBS_HASSTRINGS) || !(cases[i].style & (LBS_OWNERDRAWFIXED | LBS_OWNERDRAWVARIABLE)) ? (LPARAM)wide400 : 222);
        dump("add_wide400", lb);
        DestroyWindow(lb);
    }
    measure_w = 0;
}

static void part3_extent(void) {
    printf("=== PART 3: EXTENT ===\n");
    static const struct {
        const char *name;
        DWORD ex;
        DWORD style;
        int items;
    } cases[] = {
        {"no_bars", 0, LBS_NOINTEGRALHEIGHT, 2},
        {"V_only", 0, WS_VSCROLL | LBS_NOINTEGRALHEIGHT, 2},
        {"H", 0, WS_HSCROLL | LBS_NOINTEGRALHEIGHT, 0},
        {"HV_empty", 0, WS_HSCROLL | WS_VSCROLL | LBS_NOINTEGRALHEIGHT, 0},
        {"HV_2items", 0, WS_HSCROLL | WS_VSCROLL | LBS_NOINTEGRALHEIGHT, 2},
        {"H_dis", 0, WS_HSCROLL | LBS_DISABLENOSCROLL | LBS_NOINTEGRALHEIGHT, 2},
        {"HV_dis", 0, WS_HSCROLL | WS_VSCROLL | LBS_DISABLENOSCROLL | LBS_NOINTEGRALHEIGHT, 2},
        {"HV_odfix", 0, WS_HSCROLL | WS_VSCROLL | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT, 2},
        {"HV_odvar", 0, WS_HSCROLL | WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT, 2},
        {"HV_inno_edge", WS_EX_CLIENTEDGE,
         WS_HSCROLL | WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT, 2},
    };
    measure_h = 18;
    for (int i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        printf("extent %s\n", cases[i].name);
        HWND lb = CreateWindowExW(cases[i].ex, L"TNewCheckListBox", L"",
                                  WS_CHILD | WS_VISIBLE | cases[i].style,
                                  10, 10, 200, 96, top, (HMENU)(INT_PTR)103, 0, 0);
        for (int k = 0; k < cases[i].items; k++) {
            SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"Create a desktop icon");
        }
        RECT rc;
        GetClientRect(lb, &rc);
        int cw = rc.right - rc.left;
        dump("init", lb);
        int steps[] = {0, 1, 100, cw - 1, cw, cw + 1, 500, cw + 1, cw, cw - 1, 0, -5};
        for (int s = 0; s < (int)(sizeof steps / sizeof steps[0]); s++) {
            LRESULT ret = SendMessageW(lb, LB_SETHORIZONTALEXTENT, (WPARAM)steps[s], 0);
            char label[64];
            snprintf(label, sizeof label, "set(%d)->%lld", steps[s], (long long)ret);
            dump(label, lb);
        }
        DestroyWindow(lb);
    }
}

static void part4_cascade_and_resize(void) {
    printf("=== PART 4: CASCADE AND RESIZE ===\n");
    measure_h = 16;

    /* 4a: 200x64, 4 items of 16px = 64px fit vertically when H hidden,
       do NOT fit in 47px when H shown! */
    printf("cascade h_triggers_v\n");
    HWND lb = CreateWindowExW(0, L"TNewCheckListBox", L"",
                              WS_CHILD | WS_VISIBLE | WS_HSCROLL | WS_VSCROLL |
                              LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT,
                              10, 10, 200, 64, top, (HMENU)(INT_PTR)104, 0, 0);
    for (int i = 0; i < 4; i++) SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"row");
    dump("4_rows_fit", lb);
    int exts_a[] = {200, 201, 200, 190, 184, 183, 201, 183};
    for (int i = 0; i < (int)(sizeof exts_a / sizeof exts_a[0]); i++) {
        SendMessageW(lb, LB_SETHORIZONTALEXTENT, (WPARAM)exts_a[i], 0);
        char label[32];
        snprintf(label, sizeof label, "ext_%d", exts_a[i]);
        dump(label, lb);
    }
    DestroyWindow(lb);

    /* 4b: extent=190 fits in 200, then 5th item triggers V (cw->183),
       so 190 > 183 triggers H! Then delete items one by one, then reset. */
    printf("cascade v_triggers_h\n");
    lb = CreateWindowExW(0, L"TNewCheckListBox", L"",
                         WS_CHILD | WS_VISIBLE | WS_HSCROLL | WS_VSCROLL |
                         LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT,
                         10, 10, 200, 64, top, (HMENU)(INT_PTR)105, 0, 0);
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 190, 0);
    dump("ext_190_empty", lb);
    for (int i = 0; i < 6; i++) {
        SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"row");
        char label[32];
        snprintf(label, sizeof label, "add_%d", i + 1);
        dump(label, lb);
    }
    for (int rem = 5; rem >= 0; rem--) {
        SendMessageW(lb, LB_DELETESTRING, (WPARAM)rem, 0);
        char label[32];
        snprintf(label, sizeof label, "del_to_%d", rem);
        dump(label, lb);
    }
    /* Re-populate, scroll both ways, then LB_RESETCONTENT */
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 300, 0);
    for (int i = 0; i < 6; i++) SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"row");
    SendMessageW(lb, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 45), 0);
    SendMessageW(lb, LB_SETTOPINDEX, 2, 0);
    dump("before_reset", lb);
    SendMessageW(lb, LB_RESETCONTENT, 0, 0);
    dump("after_reset", lb);
    DestroyWindow(lb);

    /* 4c: MoveWindow resizing */
    printf("cascade resize\n");
    lb = CreateWindowExW(0, L"TNewCheckListBox", L"",
                         WS_CHILD | WS_VISIBLE | WS_HSCROLL | WS_VSCROLL |
                         LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT,
                         10, 10, 200, 64, top, (HMENU)(INT_PTR)106, 0, 0);
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 250, 0);
    for (int i = 0; i < 5; i++) SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"row");
    SendMessageW(lb, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 60), 0);
    SendMessageW(lb, LB_SETTOPINDEX, 2, 0);
    dump("init_200x64", lb);
    static const SIZE sizes[] = {
        {240, 64}, {266, 64}, {267, 64}, {300, 64},
        {300, 79}, {300, 80}, {250, 80}, {249, 80}, {200, 64}
    };
    for (int i = 0; i < (int)(sizeof sizes / sizeof sizes[0]); i++) {
        MoveWindow(lb, 10, 10, sizes[i].cx, sizes[i].cy, TRUE);
        char label[32];
        snprintf(label, sizeof label, "move_%ldx%ld", sizes[i].cx, sizes[i].cy);
        dump(label, lb);
    }
    DestroyWindow(lb);
}

static void part5_hscroll_and_paint(void) {
    printf("=== PART 5: HSCROLL AND PAINT ===\n");
    HWND lb = CreateWindowExW(0, L"LISTBOX", L"",
                              WS_CHILD | WS_VISIBLE | WS_HSCROLL | WS_VSCROLL | LBS_NOINTEGRALHEIGHT,
                              10, 10, 200, 80, top, (HMENU)(INT_PTR)107, 0, 0);
    HDC dc = GetDC(lb);
    HFONT font = (HFONT)SendMessageW(lb, WM_GETFONT, 0, 0);
    HGDIOBJ old = font ? SelectObject(dc, font) : 0;
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    if (old) SelectObject(dc, old);
    ReleaseDC(lb, dc);
    printf("plain font tmHeight=%ld tmAveCharWidth=%ld tmMaxCharWidth=%ld\n",
           tm.tmHeight, tm.tmAveCharWidth, tm.tmMaxCharWidth);

    SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"First wide item text");
    SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"Second item");
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 500, 0);
    dump("ext500", lb);

    static const struct { const char *name; WPARAM wp; } cmds[] = {
        {"LINERIGHT_1", SB_LINERIGHT},
        {"LINERIGHT_2", SB_LINERIGHT},
        {"LINELEFT_1", SB_LINELEFT},
        {"PAGERIGHT_1", SB_PAGERIGHT},
        {"PAGELEFT_1", SB_PAGELEFT},
        {"THUMBPOS_123", MAKEWPARAM(SB_THUMBPOSITION, 123)},
        {"THUMBTRACK_210", MAKEWPARAM(SB_THUMBTRACK, 210)},
        {"ENDSCROLL", SB_ENDSCROLL},
        {"THUMBPOS_490", MAKEWPARAM(SB_THUMBPOSITION, 490)},
        {"RIGHT", SB_RIGHT},
        {"LINERIGHT_AT_END", SB_LINERIGHT},
        {"LEFT", SB_LEFT},
        {"LINELEFT_AT_START", SB_LINELEFT},
    };
    for (int i = 0; i < (int)(sizeof cmds / sizeof cmds[0]); i++) {
        SendMessageW(lb, WM_HSCROLL, cmds[i].wp, 0);
        RECT irc = {0, 0, 0, 0};
        SendMessageW(lb, LB_GETITEMRECT, 0, (LPARAM)&irc);
        char label[64];
        snprintf(label, sizeof label, "%s itemrc=(%ld,%ld,%ld,%ld)", cmds[i].name, irc.left, irc.top, irc.right, irc.bottom);
        dump(label, lb);
    }
    /* Plain string pixel shift when horizontally scrolled */
    for (int p = 0; p <= 6; p += 3) {
        SendMessageW(lb, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, p), 0);
        BITMAPINFO bmi;
        ZeroMemory(&bmi, sizeof bmi);
        bmi.bmiHeader.biSize = sizeof bmi.bmiHeader;
        bmi.bmiHeader.biWidth = 60;
        bmi.bmiHeader.biHeight = -20;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        DWORD *px = NULL;
        HDC mdc = CreateCompatibleDC(0);
        HBITMAP bmp = CreateDIBSection(mdc, &bmi, DIB_RGB_COLORS, (void **)&px, 0, 0);
        HGDIOBJ ob = SelectObject(mdc, bmp);
        for (int k = 0; k < 60 * 20; k++) px[k] = 0xFFFFFF;
        SendMessageW(lb, WM_PRINTCLIENT, (WPARAM)mdc, PRF_CLIENT | PRF_ERASEBKGND);
        GdiFlush();
        int first_x = -1;
        for (int x = 0; x < 60 && first_x < 0; x++)
            for (int y = 0; y < 20; y++)
                if ((px[y * 60 + x] & 0xFFFFFF) != 0xFFFFFF) { first_x = x; break; }
        SelectObject(mdc, ob);
        DeleteObject(bmp);
        DeleteDC(mdc);
        printf("  plain_printclient pos=%d first_ink_x=%d\n", p, first_x);
    }
    /* Shrink extent while scrolled past new max */
    SendMessageW(lb, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 250), 0);
    dump("at_250", lb);
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 300, 0);
    dump("shrink_ext_300", lb);
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 150, 0);
    dump("shrink_ext_150_hides", lb);
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 500, 0);
    dump("grow_ext_500_again", lb);
    DestroyWindow(lb);

    /* Owner-drawn WM_DRAWITEM geometry when scrolled horizontally */
    printf("owner_draw_hscroll\n");
    measure_h = 20;
    lb = CreateWindowExW(0, L"TNewCheckListBox", L"",
                         WS_CHILD | WS_VISIBLE | WS_HSCROLL | WS_VSCROLL |
                         LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT,
                         10, 10, 200, 80, top, (HMENU)(INT_PTR)108, 0, 0);
    SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"Alpha");
    SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"Beta");
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 500, 0);
    UpdateWindow(top);
    UpdateWindow(lb);
    log_draw = 1;
    printf("  paint at pos=0:\n");
    InvalidateRect(lb, NULL, TRUE);
    UpdateWindow(lb);
    printf("  scroll to 35:\n");
    SendMessageW(lb, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 35), 0);
    UpdateWindow(lb);
    RECT irc = {0, 0, 0, 0};
    SendMessageW(lb, LB_GETITEMRECT, 0, (LPARAM)&irc);
    printf("  at pos=35 itemrc=(%ld,%ld,%ld,%ld)\n", irc.left, irc.top, irc.right, irc.bottom);
    printf("  full repaint at pos=35:\n");
    InvalidateRect(lb, NULL, TRUE);
    UpdateWindow(lb);
    log_draw = 0;
    DestroyWindow(lb);
}

static void part6_multicolumn(void) {
    printf("=== PART 6: MULTICOLUMN ===\n");
    for (int dis = 0; dis < 2; dis++) {
        printf("multicol dis=%d\n", dis);
        DWORD st = WS_CHILD | WS_VISIBLE | WS_HSCROLL | LBS_MULTICOLUMN | LBS_NOINTEGRALHEIGHT |
                   (dis ? LBS_DISABLENOSCROLL : 0);
        HWND lb = CreateWindowExW(0, L"LISTBOX", L"", st, 10, 10, 200, 64, top, (HMENU)(INT_PTR)109, 0, 0);
        dump("empty", lb);
        SendMessageW(lb, LB_SETCOLUMNWIDTH, 80, 0);
        dump("colw_80_empty", lb);
        for (int i = 0; i < 3; i++) SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"c");
        dump("3_items_1col", lb);
        for (int i = 0; i < 6; i++) SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"c");
        dump("9_items_3cols", lb);
        SendMessageW(lb, LB_RESETCONTENT, 0, 0);
        dump("reset", lb);
        DestroyWindow(lb);
    }
}

static void part7_api_interactions(void) {
    printf("=== PART 7: API INTERACTIONS ===\n");
    HWND lb = CreateWindowExW(0, L"TNewCheckListBox", L"",
                              WS_CHILD | WS_VISIBLE | WS_HSCROLL | WS_VSCROLL | LBS_NOINTEGRALHEIGHT,
                              10, 10, 200, 80, top, (HMENU)(INT_PTR)110, 0, 0);
    dump("made_HV", lb);
    ShowScrollBar(lb, SB_HORZ, TRUE);
    dump("after_ShowScrollBar_H_TRUE", lb);
    EnableScrollBar(lb, SB_HORZ, ESB_DISABLE_BOTH);
    dump("after_EnableScrollBar_DISABLE", lb);
    SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"item");
    dump("after_add_item", lb);
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 100, 0);
    dump("after_ext_100", lb);
    DestroyWindow(lb);

    /* Made without WS_HSCROLL, then GWL_STYLE given WS_HSCROLL */
    lb = CreateWindowExW(0, L"TNewCheckListBox", L"",
                         WS_CHILD | WS_VISIBLE | LBS_NOINTEGRALHEIGHT,
                         10, 10, 200, 80, top, (HMENU)(INT_PTR)111, 0, 0);
    dump("made_no_H", lb);
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 500, 0);
    dump("ext_500_without_WS_HSCROLL", lb);
    LONG st = GetWindowLongW(lb, GWL_STYLE);
    SetWindowLongW(lb, GWL_STYLE, st | WS_HSCROLL);
    dump("after_SetWindowLong_WS_HSCROLL", lb);
    SendMessageW(lb, LB_SETHORIZONTALEXTENT, 501, 0);
    dump("after_ext_501", lb);
    DestroyWindow(lb);
}

int main(void) {
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&icc);

    WNDCLASSW wc;
    ZeroMemory(&wc, sizeof wc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Top2736";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);

    WNDCLASSW lbc;
    ZeroMemory(&lbc, sizeof lbc);
    GetClassInfoW(0, L"LISTBOX", &lbc);
    orig_lb_proc = lbc.lpfnWndProc;
    lbc.hInstance = GetModuleHandleW(0);
    lbc.lpszClassName = L"TNewCheckListBox";
    lbc.lpfnWndProc = super_lb_proc;
    RegisterClassW(&lbc);

    top = CreateWindowExW(0, L"Top2736", L"Top", WS_POPUP | WS_VISIBLE,
                          50, 50, 500, 400, 0, 0, GetModuleHandleW(0), 0);

    part1_creation();
    part2_strings_and_measure();
    part3_extent();
    part4_cascade_and_resize();
    part5_hscroll_and_paint();
    part6_multicolumn();
    part7_api_interactions();

    DestroyWindow(top);
    printf("DONE\n");
    return 0;
}
