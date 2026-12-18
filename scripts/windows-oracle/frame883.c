/* What Windows answers for #883 (the frame's metrics and places), #881 (a
 * list view's and a tree view's own scroll bars) and #882 (the messages of
 * an activation by SetActiveWindow, SetForegroundWindow, SetFocus,
 * BringWindowToTop and a click).
 *
 *   cl /nologo /W3 frame883.c user32.lib gdi32.lib comctl32.lib
 *   frame883.exe > frame883.txt
 *
 * No manifest: comctl32 version 5, the classic controls. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifndef SM_CXPADDEDBORDER
#define SM_CXPADDEDBORDER 92
#endif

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

/* ── #883 ─────────────────────────────────────────────────────────────── */

static LRESULT CALLBACK plain_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) { return DefWindowProcW(hwnd, msg, wp, lp); }

static void adjust(const char *what, DWORD style, DWORD ex_style, BOOL menu) {
    RECT r = {0, 0, 100, 100};
    AdjustWindowRectEx(&r, style, menu, ex_style);
    printf(" AdjustWindowRectEx %s (style %08lx, ex style %08lx, menu %d): left %ld top %ld right %ld bottom %ld\n", what, style, ex_style, menu, -r.left, -r.top, r.right - 100, r.bottom - 100);
}

static void hit_runs(HWND hwnd, int horizontal, int at) {
    RECT wr;
    GetWindowRect(hwnd, &wr);
    int length = horizontal ? wr.right - wr.left : wr.bottom - wr.top;
    int start = 0;
    LRESULT last = -100;
    printf("  WM_NCHITTEST along %s %d:", horizontal ? "y =" : "x =", at);
    for (int i = 0; i <= length; i++) {
        LRESULT hit = -100;
        if (i < length) {
            int x = horizontal ? wr.left + i : wr.left + at, y = horizontal ? wr.top + at : wr.top + i;
            hit = SendMessageW(hwnd, WM_NCHITTEST, 0, MAKELPARAM(x, y));
        }
        if (hit != last) {
            if (last != -100)
                printf(" %d..%d=%d", start, i, (int)last);
            last = hit;
            start = i;
        }
    }
    printf("\n");
}

static void frame_of(const char *what, DWORD style, DWORD ex_style, HMENU menu) {
    HWND w = CreateWindowExW(ex_style, L"FramePlain", L"Frame", style, 300, 200, 200, 100, 0, menu, GetModuleHandleW(0), 0);
    if (!w) {
        printf(" %s: not made (%lu)\n", what, GetLastError());
        return;
    }
    ShowWindow(w, SW_SHOWNOACTIVATE);
    spin(100);
    RECT wr, cr;
    POINT origin = {0, 0};
    GetWindowRect(w, &wr);
    GetClientRect(w, &cr);
    ClientToScreen(w, &origin);
    printf(" a window %s 200 x 100 (style %08lx, ex style %08lx): window %ld x %ld, client %ld x %ld at %ld,%ld\n", what, (DWORD)GetWindowLongW(w, GWL_STYLE), (DWORD)GetWindowLongW(w, GWL_EXSTYLE), wr.right - wr.left,
           wr.bottom - wr.top, cr.right, cr.bottom, origin.x - wr.left, origin.y - wr.top);
    TITLEBARINFOEX info;
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    if (SendMessageW(w, WM_GETTITLEBARINFOEX, 0, (LPARAM)&info) || info.rcTitleBar.right) {
        printf("  title bar %ld %ld %ld %ld, states", info.rcTitleBar.left - wr.left, info.rcTitleBar.top - wr.top, info.rcTitleBar.right - wr.left, info.rcTitleBar.bottom - wr.top);
        for (int i = 0; i < 6; i++)
            printf(" %lx", info.rgstate[i]);
        printf("\n");
        static const char *names[6] = {"title bar", "reserved", "minimize", "maximize", "help", "close"};
        for (int i = 2; i < 6; i++)
            printf("  %s button %ld %ld %ld %ld\n", names[i], info.rgrect[i].left - wr.left, info.rgrect[i].top - wr.top, info.rgrect[i].right - wr.left, info.rgrect[i].bottom - wr.top);
    } else {
        printf("  no title bar info\n");
    }
    hit_runs(w, 1, 1);
    hit_runs(w, 1, (int)(origin.y - wr.top) / 2);
    hit_runs(w, 1, (int)(origin.y - wr.top) - 2);
    hit_runs(w, 0, 100);
    hit_runs(w, 0, 1);
    if (menu) {
        MENUBARINFO bar;
        for (int item = 0; item <= GetMenuItemCount(menu); item++) {
            memset(&bar, 0, sizeof bar);
            bar.cbSize = sizeof bar;
            if (GetMenuBarInfo(w, OBJID_MENU, item, &bar))
                printf("  menu bar item %d: %ld %ld %ld %ld\n", item, bar.rcBar.left - wr.left, bar.rcBar.top - wr.top, bar.rcBar.right - wr.left, bar.rcBar.bottom - wr.top);
        }
        memset(&bar, 0, sizeof bar);
        bar.cbSize = sizeof bar;
        if (GetMenuBarInfo(w, OBJID_SYSMENU, 0, &bar))
            printf("  system menu: %ld %ld %ld %ld\n", bar.rcBar.left - wr.left, bar.rcBar.top - wr.top, bar.rcBar.right - wr.left, bar.rcBar.bottom - wr.top);
    }
    DestroyWindow(w);
    spin(50);
}

static HMENU bar_menu(int items) {
    static const WCHAR *names[] = {L"&File", L"&Edit", L"&View", L"&Window", L"&Help", L"&Tools", L"&Options", L"&Language", L"&Settings"};
    HMENU bar = CreateMenu();
    for (int i = 0; i < items; i++) {
        HMENU popup = CreatePopupMenu();
        AppendMenuW(popup, MF_STRING, 100 + i, L"Item");
        AppendMenuW(bar, MF_POPUP, (UINT_PTR)popup, names[i % 9]);
    }
    return bar;
}

static void metrics(void) {
    static const int indices[] = {SM_CYCAPTION, SM_CXBORDER,   SM_CYBORDER,   SM_CXDLGFRAME,   SM_CYDLGFRAME,   SM_CYMENU,      SM_CXSIZE,      SM_CYSIZE,      SM_CXFRAME,       SM_CYFRAME,
                                  SM_CXEDGE,    SM_CYEDGE,     SM_CXSMICON,   SM_CYSMICON,     SM_CYSMCAPTION,  SM_CXSMSIZE,    SM_CYSMSIZE,    SM_CXMENUSIZE,  SM_CYMENUSIZE,    SM_CXMENUCHECK,
                                  SM_CYMENUCHECK, SM_CXPADDEDBORDER, SM_CXMIN, SM_CYMIN,       SM_CXMINTRACK,   SM_CYMINTRACK,  SM_CXICON,      SM_CYICON,      SM_CXMINIMIZED,   SM_CYMINIMIZED,
                                  SM_CXFOCUSBORDER, SM_CYFOCUSBORDER, SM_CXMAXIMIZED, SM_CYMAXIMIZED, SM_CXFULLSCREEN, SM_CYFULLSCREEN, SM_CXSCREEN, SM_CYSCREEN, SM_CYKANJIWINDOW, SM_CXMAXTRACK, SM_CYMAXTRACK};
    printf("the frame's metrics and places (#883):\n system metrics:");
    for (int i = 0; i < (int)(sizeof indices / sizeof *indices); i++)
        printf(" %d=%d", indices[i], GetSystemMetrics(indices[i]));
    printf("\n");
    LONG check = GetMenuCheckMarkDimensions();
    printf(" GetMenuCheckMarkDimensions: %d x %d\n", LOWORD(check), HIWORD(check));
    NONCLIENTMETRICSW ncm;
    memset(&ncm, 0, sizeof ncm);
    ncm.cbSize = sizeof ncm;
    if (SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0))
        printf(" NONCLIENTMETRICS: border %d, scroll %d x %d, caption %d x %d (font %ld %ls), small caption %d x %d (font %ld), menu %d x %d (font %ld %ls), status font %ld, message font %ld, padded border %d\n", ncm.iBorderWidth,
               ncm.iScrollWidth, ncm.iScrollHeight, ncm.iCaptionWidth, ncm.iCaptionHeight, ncm.lfCaptionFont.lfHeight, ncm.lfCaptionFont.lfFaceName, ncm.iSmCaptionWidth, ncm.iSmCaptionHeight, ncm.lfSmCaptionFont.lfHeight,
               ncm.iMenuWidth, ncm.iMenuHeight, ncm.lfMenuFont.lfHeight, ncm.lfMenuFont.lfFaceName, ncm.lfStatusFont.lfHeight, ncm.lfMessageFont.lfHeight, ncm.iPaddedBorderWidth);
    static const struct {
        const char *what;
        DWORD style, ex_style;
    } kinds[] = {{"WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, 0},
                 {"WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU", WS_CAPTION | WS_SYSMENU, 0},
                 {"WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX", WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, 0},
                 {"WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME", WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME},
                 {"WS_POPUP | WS_CAPTION", WS_POPUP | WS_CAPTION, 0},
                 {"WS_POPUP | WS_BORDER", WS_POPUP | WS_BORDER, 0},
                 {"WS_POPUP | WS_DLGFRAME", WS_POPUP | WS_DLGFRAME, 0},
                 {"WS_POPUP | WS_THICKFRAME", WS_POPUP | WS_THICKFRAME, 0},
                 {"WS_POPUP, WS_EX_DLGMODALFRAME", WS_POPUP, WS_EX_DLGMODALFRAME},
                 {"WS_POPUP, WS_EX_CLIENTEDGE", WS_POPUP, WS_EX_CLIENTEDGE},
                 {"WS_POPUP, WS_EX_STATICEDGE", WS_POPUP, WS_EX_STATICEDGE},
                 {"WS_POPUP | WS_BORDER, WS_EX_CLIENTEDGE", WS_POPUP | WS_BORDER, WS_EX_CLIENTEDGE},
                 {"WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE", WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE},
                 {"WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW", WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW},
                 {"WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW", WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW},
                 {"WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, WS_EX_TOOLWINDOW", WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, WS_EX_TOOLWINDOW},
                 {"WS_OVERLAPPEDWINDOW, WS_EX_WINDOWEDGE", WS_OVERLAPPEDWINDOW, WS_EX_WINDOWEDGE},
                 {"WS_POPUP", WS_POPUP, 0}};
    for (int i = 0; i < (int)(sizeof kinds / sizeof *kinds); i++)
        adjust(kinds[i].what, kinds[i].style, kinds[i].ex_style, FALSE);
    adjust("WS_OVERLAPPEDWINDOW with a menu", WS_OVERLAPPEDWINDOW, 0, TRUE);
    adjust("WS_CAPTION | WS_SYSMENU with a menu", WS_CAPTION | WS_SYSMENU, 0, TRUE);
    for (int i = 0; i < (int)(sizeof kinds / sizeof *kinds); i++)
        frame_of(kinds[i].what, kinds[i].style, kinds[i].ex_style, 0);
    frame_of("WS_OVERLAPPEDWINDOW with a menu bar of 2", WS_OVERLAPPEDWINDOW, 0, bar_menu(2));
    frame_of("WS_CAPTION | WS_SYSMENU with a menu bar of 2", WS_CAPTION | WS_SYSMENU, 0, bar_menu(2));
    frame_of("WS_OVERLAPPEDWINDOW with a menu bar of 9 (it wraps)", WS_OVERLAPPEDWINDOW, 0, bar_menu(9));
    /* A menu bar's item places by its font. */
    HWND w = CreateWindowExW(0, L"FramePlain", L"Frame", WS_OVERLAPPEDWINDOW, 300, 200, 400, 200, 0, bar_menu(5), GetModuleHandleW(0), 0);
    ShowWindow(w, SW_SHOWNOACTIVATE);
    spin(100);
    RECT wr;
    GetWindowRect(w, &wr);
    HDC dc = GetDC(w);
    HFONT font = CreateFontIndirectW(&ncm.lfMenuFont);
    HFONT old = (HFONT)SelectObject(dc, font);
    static const WCHAR *names[] = {L"File", L"Edit", L"View", L"Window", L"Help"};
    for (int i = 0; i < 5; i++) {
        RECT r;
        SIZE size;
        GetMenuItemRect(w, GetMenu(w), i, &r);
        GetTextExtentPoint32W(dc, names[i], lstrlenW(names[i]), &size);
        printf(" a 400-wide window's menu bar item %d: %ld %ld %ld %ld, its text %ld x %ld\n", i, r.left - wr.left, r.top - wr.top, r.right - wr.left, r.bottom - wr.top, size.cx, size.cy);
    }
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    printf(" the menu font: height %ld, ascent %ld, external leading %ld, average width %ld\n", tm.tmHeight, tm.tmAscent, tm.tmExternalLeading, tm.tmAveCharWidth);
    SelectObject(dc, old);
    DeleteObject(font);
    ReleaseDC(w, dc);
    DestroyWindow(w);
    spin(50);
}

/* ── #881 ─────────────────────────────────────────────────────────────── */

static void place(const char *what, HWND hwnd) {
    RECT wr, cr;
    POINT origin = {0, 0};
    GetWindowRect(hwnd, &wr);
    GetClientRect(hwnd, &cr);
    ClientToScreen(hwnd, &origin);
    printf("  %s: style %08lx, client %ld x %ld at %ld,%ld", what, (DWORD)GetWindowLongW(hwnd, GWL_STYLE), cr.right, cr.bottom, origin.x - wr.left, origin.y - wr.top);
    for (int bar = 0; bar < 2; bar++) {
        SCROLLINFO si;
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_ALL;
        BOOL ok = GetScrollInfo(hwnd, bar ? SB_VERT : SB_HORZ, &si);
        SCROLLBARINFO info;
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        GetScrollBarInfo(hwnd, bar ? OBJID_VSCROLL : OBJID_HSCROLL, &info);
        printf("; %s %d: %d..%d page %u pos %d, bar %ld x %ld thumb %d..%d state %lx", bar ? "SB_VERT" : "SB_HORZ", ok, si.nMin, si.nMax, si.nPage, si.nPos, info.rcScrollBar.right - info.rcScrollBar.left,
               info.rcScrollBar.bottom - info.rcScrollBar.top, info.xyThumbTop, info.xyThumbBottom, info.rgstate[0]);
    }
    printf("\n");
}

static int lv_log;
static WNDPROC lv_old;
static LRESULT CALLBACK lv_sub(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (lv_log) {
        switch (msg) {
        case WM_NCCALCSIZE: printf("   (WM_NCCALCSIZE %d)\n", (int)wp); break;
        case WM_STYLECHANGING: printf("   (WM_STYLECHANGING %d to %08lx)\n", (int)wp, ((STYLESTRUCT *)lp)->styleNew); break;
        case WM_STYLECHANGED: printf("   (WM_STYLECHANGED %d to %08lx)\n", (int)wp, ((STYLESTRUCT *)lp)->styleNew); break;
        case WM_SIZE: printf("   (WM_SIZE %d x %d)\n", LOWORD(lp), HIWORD(lp)); break;
        case WM_WINDOWPOSCHANGING: printf("   (WM_WINDOWPOSCHANGING flags %04x)\n", ((WINDOWPOS *)lp)->flags & 0xFFFF); break;
        case WM_WINDOWPOSCHANGED: printf("   (WM_WINDOWPOSCHANGED flags %04x)\n", ((WINDOWPOS *)lp)->flags & 0xFFFF); break;
        case WM_VSCROLL: printf("   (WM_VSCROLL %d %d)\n", LOWORD(wp), HIWORD(wp)); break;
        case WM_HSCROLL: printf("   (WM_HSCROLL %d %d)\n", LOWORD(wp), HIWORD(wp)); break;
        }
    }
    return CallWindowProcW(lv_old, hwnd, msg, wp, lp);
}

static void lv_rows(HWND lv, int from, int to) {
    for (int i = from; i < to; i++) {
        WCHAR text[32];
        wsprintfW(text, L"row %d", i);
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.mask = LVIF_TEXT;
        item.iItem = i;
        item.pszText = text;
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&item);
    }
    spin(30);
}

static void lv_facts(const char *what, HWND lv) {
    RECT r = {0};
    r.left = LVIR_BOUNDS;
    SendMessageW(lv, LVM_GETITEMRECT, 0, (LPARAM)&r);
    HWND header = (HWND)SendMessageW(lv, LVM_GETHEADER, 0, 0);
    RECT hr = {0};
    if (header)
        GetWindowRect(header, &hr);
    POINT origin = {0, 0};
    DWORD spacing = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, 0, 0);
    DWORD size = (DWORD)SendMessageW(lv, LVM_APPROXIMATEVIEWRECT, (WPARAM)-1, MAKELPARAM(-1, -1));
    SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&origin);
    printf("  %s: count %d, per page %d, top index %d, item 0 at %ld %ld %ld %ld, header %ld x %ld (visible %d), spacing %d x %d, approximate view %d x %d, origin %ld,%ld\n", what, (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0),
           (int)SendMessageW(lv, LVM_GETCOUNTPERPAGE, 0, 0), (int)SendMessageW(lv, LVM_GETTOPINDEX, 0, 0), r.left, r.top, r.right, r.bottom, hr.right - hr.left, hr.bottom - hr.top, header ? IsWindowVisible(header) : 0, LOWORD(spacing),
           HIWORD(spacing), LOWORD(size), HIWORD(size), origin.x, origin.y);
}

static HWND list_view(HWND top, DWORD style, DWORD ex_style, int column) {
    HWND lv = CreateWindowExW(ex_style, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, 150, 100, top, 0, GetModuleHandleW(0), 0);
    if (column) {
        LVCOLUMNW col;
        memset(&col, 0, sizeof col);
        col.mask = LVCF_TEXT | LVCF_WIDTH;
        col.cx = column;
        col.pszText = (WCHAR *)L"name";
        SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
    }
    return lv;
}

static void tv_items(HWND tv, HTREEITEM parent, int count, const WCHAR *text) {
    for (int i = 0; i < count; i++) {
        TVINSERTSTRUCTW ins;
        memset(&ins, 0, sizeof ins);
        ins.hParent = parent;
        ins.hInsertAfter = TVI_LAST;
        ins.item.mask = TVIF_TEXT;
        ins.item.pszText = (WCHAR *)text;
        SendMessageW(tv, TVM_INSERTITEMW, 0, (LPARAM)&ins);
    }
    spin(30);
}

static void tv_facts(const char *what, HWND tv) {
    HTREEITEM first = (HTREEITEM)SendMessageW(tv, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE, 0), root = (HTREEITEM)SendMessageW(tv, TVM_GETNEXTITEM, TVGN_ROOT, 0);
    RECT r = {0}, rt = {0};
    int index = 0;
    for (HTREEITEM i = root; i && i != first; i = (HTREEITEM)SendMessageW(tv, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE, (LPARAM)i))
        index++;
    if (root) {
        *(HTREEITEM *)&r = root;
        SendMessageW(tv, TVM_GETITEMRECT, FALSE, (LPARAM)&r);
        *(HTREEITEM *)&rt = root;
        SendMessageW(tv, TVM_GETITEMRECT, TRUE, (LPARAM)&rt);
    }
    printf("  %s: count %d, visible count %d, item height %d, indent %d, first visible is row %d, the root at %ld %ld %ld %ld (its text %ld..%ld)\n", what, (int)SendMessageW(tv, TVM_GETCOUNT, 0, 0), (int)SendMessageW(tv, TVM_GETVISIBLECOUNT, 0, 0),
           (int)SendMessageW(tv, TVM_GETITEMHEIGHT, 0, 0), (int)SendMessageW(tv, TVM_GETINDENT, 0, 0), index, r.left, r.top, r.right, r.bottom, rt.left, rt.right);
}

static void own_bars(HWND top) {
    HINSTANCE inst = GetModuleHandleW(0);
    printf("a list view's and a tree view's own scroll bars (#881), each made 150 x 100 with WS_EX_CLIENTEDGE:\n");
    printf(" a report list view, one column 100 wide:\n");
    HWND lv = list_view(top, LVS_REPORT, WS_EX_CLIENTEDGE, 100);
    lv_old = (WNDPROC)SetWindowLongPtrW(lv, GWLP_WNDPROC, (LONG_PTR)lv_sub);
    place("empty", lv);
    lv_facts("empty", lv);
    lv_rows(lv, 0, 3);
    place("3 rows", lv);
    lv_rows(lv, 3, 4);
    place("4 rows", lv);
    lv_rows(lv, 4, 5);
    place("5 rows", lv);
    printf("  (the sixth row is added)\n");
    lv_log = 1;
    lv_rows(lv, 5, 6);
    lv_log = 0;
    place("6 rows", lv);
    lv_rows(lv, 6, 30);
    place("30 rows", lv);
    lv_facts("30 rows", lv);
    printf("  (WM_VSCROLL SB_LINEDOWN is sent)\n");
    SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
    place("after SB_LINEDOWN", lv);
    lv_facts("after SB_LINEDOWN", lv);
    SendMessageW(lv, WM_VSCROLL, SB_PAGEDOWN, 0);
    place("after SB_PAGEDOWN", lv);
    SendMessageW(lv, WM_VSCROLL, MAKEWPARAM(SB_THUMBTRACK, 10), 0);
    place("after SB_THUMBTRACK 10", lv);
    SendMessageW(lv, WM_VSCROLL, SB_BOTTOM, 0);
    place("after SB_BOTTOM", lv);
    lv_facts("after SB_BOTTOM", lv);
    SendMessageW(lv, LVM_ENSUREVISIBLE, 0, FALSE);
    place("after LVM_ENSUREVISIBLE 0", lv);
    SendMessageW(lv, LVM_SCROLL, 0, 40);
    place("after LVM_SCROLL 0,40", lv);
    lv_facts("after LVM_SCROLL 0,40", lv);
    SendMessageW(lv, LVM_ENSUREVISIBLE, 0, FALSE);
    {
        /* What the program itself sets is the control's own state? */
        SCROLLINFO si;
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_POS;
        si.nPos = 7;
        SetScrollInfo(lv, SB_VERT, &si, TRUE);
        place("after SetScrollInfo(SB_VERT, pos 7) by the program", lv);
        lv_facts("after it", lv);
        SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
        place("then SB_LINEDOWN", lv);
        lv_facts("then", lv);
        SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    }
    printf("  (the column is made 300 wide)\n");
    lv_log = 1;
    SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 300);
    spin(30);
    lv_log = 0;
    place("column 300 wide", lv);
    lv_facts("column 300 wide", lv);
    SendMessageW(lv, WM_HSCROLL, SB_LINERIGHT, 0);
    place("after SB_LINERIGHT", lv);
    SendMessageW(lv, WM_HSCROLL, SB_PAGERIGHT, 0);
    place("after SB_PAGERIGHT", lv);
    SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
    SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 129);
    spin(30);
    place("column 129 wide", lv);
    SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 130);
    spin(30);
    place("column 130 wide", lv);
    SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 100);
    spin(30);
    printf("  (it is made 150 x 300)\n");
    lv_log = 1;
    MoveWindow(lv, 10, 10, 150, 300, TRUE);
    spin(30);
    lv_log = 0;
    place("150 x 300", lv);
    MoveWindow(lv, 10, 10, 150, 100, TRUE);
    spin(30);
    place("150 x 100 again", lv);
    printf("  (all rows are deleted)\n");
    lv_log = 1;
    SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
    spin(30);
    lv_log = 0;
    place("no rows", lv);
    DestroyWindow(lv);
    lv = list_view(top, LVS_REPORT | LVS_NOCOLUMNHEADER, WS_EX_CLIENTEDGE, 100);
    lv_rows(lv, 0, 6);
    place("LVS_NOCOLUMNHEADER, 6 rows", lv);
    lv_rows(lv, 6, 7);
    place("LVS_NOCOLUMNHEADER, 7 rows", lv);
    DestroyWindow(lv);
    lv = list_view(top, LVS_REPORT | LVS_NOSCROLL, WS_EX_CLIENTEDGE, 100);
    lv_rows(lv, 0, 30);
    place("LVS_NOSCROLL, 30 rows", lv);
    DestroyWindow(lv);
    lv = list_view(top, LVS_REPORT | WS_VSCROLL | WS_HSCROLL, WS_EX_CLIENTEDGE, 100);
    place("made with WS_VSCROLL | WS_HSCROLL, empty", lv);
    lv_rows(lv, 0, 2);
    place("made with WS_VSCROLL | WS_HSCROLL, 2 rows", lv);
    DestroyWindow(lv);
    lv = list_view(top, LVS_REPORT, 0, 100);
    lv_rows(lv, 0, 30);
    place("without WS_EX_CLIENTEDGE, 30 rows", lv);
    DestroyWindow(lv);
    lv = list_view(top, LVS_REPORT | WS_BORDER, 0, 100);
    lv_rows(lv, 0, 30);
    place("WS_BORDER, 30 rows", lv);
    DestroyWindow(lv);
    lv = list_view(top, LVS_REPORT, WS_EX_CLIENTEDGE, 300);
    lv_rows(lv, 0, 5);
    place("column 300 wide, 5 rows (the horizontal bar takes a row's place)", lv);
    lv_facts("it", lv);
    DestroyWindow(lv);
    printf(" a list view LVS_LIST:\n");
    lv = list_view(top, LVS_LIST, WS_EX_CLIENTEDGE, 0);
    lv_rows(lv, 0, 5);
    place("5 items", lv);
    lv_facts("5 items", lv);
    lv_rows(lv, 5, 30);
    place("30 items", lv);
    lv_facts("30 items", lv);
    SendMessageW(lv, WM_HSCROLL, SB_LINERIGHT, 0);
    place("after SB_LINERIGHT", lv);
    lv_facts("after SB_LINERIGHT", lv);
    DestroyWindow(lv);
    printf(" a list view LVS_ICON:\n");
    lv = list_view(top, LVS_ICON, WS_EX_CLIENTEDGE, 0);
    lv_rows(lv, 0, 2);
    place("2 items", lv);
    lv_facts("2 items", lv);
    lv_rows(lv, 2, 30);
    place("30 items", lv);
    lv_facts("30 items", lv);
    SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
    place("after SB_LINEDOWN", lv);
    SendMessageW(lv, WM_VSCROLL, SB_PAGEDOWN, 0);
    place("after SB_PAGEDOWN", lv);
    lv_facts("after SB_PAGEDOWN", lv);
    DestroyWindow(lv);
    printf(" a list view LVS_SMALLICON:\n");
    lv = list_view(top, LVS_SMALLICON, WS_EX_CLIENTEDGE, 0);
    lv_rows(lv, 0, 30);
    place("30 items", lv);
    lv_facts("30 items", lv);
    DestroyWindow(lv);

    printf(" a tree view:\n");
    HWND tv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT, 10, 10, 150, 100, top, 0, inst, 0);
    lv_old = (WNDPROC)SetWindowLongPtrW(tv, GWLP_WNDPROC, (LONG_PTR)lv_sub);
    place("empty", tv);
    tv_facts("empty", tv);
    tv_items(tv, TVI_ROOT, 5, L"node");
    place("5 items", tv);
    tv_items(tv, TVI_ROOT, 1, L"node");
    place("6 items", tv);
    printf("  (the seventh item is added)\n");
    lv_log = 1;
    tv_items(tv, TVI_ROOT, 1, L"node");
    lv_log = 0;
    place("7 items", tv);
    tv_items(tv, TVI_ROOT, 23, L"node");
    place("30 items", tv);
    tv_facts("30 items", tv);
    SendMessageW(tv, WM_VSCROLL, SB_LINEDOWN, 0);
    place("after SB_LINEDOWN", tv);
    tv_facts("after SB_LINEDOWN", tv);
    SendMessageW(tv, WM_VSCROLL, SB_PAGEDOWN, 0);
    place("after SB_PAGEDOWN", tv);
    SendMessageW(tv, WM_VSCROLL, MAKEWPARAM(SB_THUMBTRACK, 10), 0);
    place("after SB_THUMBTRACK 10", tv);
    SendMessageW(tv, WM_VSCROLL, SB_BOTTOM, 0);
    place("after SB_BOTTOM", tv);
    tv_facts("after SB_BOTTOM", tv);
    SendMessageW(tv, WM_VSCROLL, SB_TOP, 0);
    HTREEITEM root = (HTREEITEM)SendMessageW(tv, TVM_GETNEXTITEM, TVGN_ROOT, 0);
    tv_items(tv, root, 1, L"a child whose text is much wider than the tree view is");
    place("a wide child added to the first item (collapsed)", tv);
    printf("  (the first item is expanded)\n");
    lv_log = 1;
    SendMessageW(tv, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    spin(30);
    lv_log = 0;
    place("expanded", tv);
    tv_facts("expanded", tv);
    SendMessageW(tv, WM_HSCROLL, SB_LINERIGHT, 0);
    place("after SB_LINERIGHT", tv);
    SendMessageW(tv, WM_HSCROLL, SB_PAGERIGHT, 0);
    place("after SB_PAGERIGHT", tv);
    SendMessageW(tv, WM_HSCROLL, SB_LEFT, 0);
    SendMessageW(tv, TVM_EXPAND, TVE_COLLAPSE, (LPARAM)root);
    spin(30);
    place("collapsed again", tv);
    printf("  (all items are deleted)\n");
    lv_log = 1;
    SendMessageW(tv, TVM_DELETEITEM, 0, (LPARAM)TVI_ROOT);
    spin(30);
    lv_log = 0;
    place("no items", tv);
    DestroyWindow(tv);
    tv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | TVS_NOSCROLL, 10, 10, 150, 100, top, 0, inst, 0);
    tv_items(tv, TVI_ROOT, 30, L"node");
    place("TVS_NOSCROLL, 30 items", tv);
    DestroyWindow(tv);
    tv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_HSCROLL, 10, 10, 150, 100, top, 0, inst, 0);
    place("made with WS_VSCROLL | WS_HSCROLL, empty", tv);
    tv_items(tv, TVI_ROOT, 2, L"node");
    place("made with WS_VSCROLL | WS_HSCROLL, 2 items", tv);
    DestroyWindow(tv);
    tv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE, 10, 10, 150, 100, top, 0, inst, 0);
    tv_items(tv, TVI_ROOT, 5, L"an item whose text is much wider than the tree view is");
    place("5 wide items (the horizontal bar takes a row's place)", tv);
    tv_facts("it", tv);
    tv_items(tv, TVI_ROOT, 1, L"node");
    place("6 items, 5 of them wide", tv);
    DestroyWindow(tv);
    tv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD, 10, 10, 150, 100, top, 0, inst, 0);
    tv_items(tv, TVI_ROOT, 30, L"node");
    place("a hidden tree view, 30 items", tv);
    DestroyWindow(tv);
}

/* ── #882 ─────────────────────────────────────────────────────────────── */

static int act_log;

static LRESULT CALLBACK act_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (act_log && msg != WM_GETTEXT && msg != WM_GETTEXTLENGTH) {
        WCHAR n[32] = {0};
        act_log = 0;
        GetWindowTextW(hwnd, n, 32);
        act_log = 1;
        switch (msg) {
        case WM_WINDOWPOSCHANGING: printf("  %ls: WM_WINDOWPOSCHANGING flags %04x\n", n, ((WINDOWPOS *)lp)->flags & 0xFFFF); break;
        case WM_WINDOWPOSCHANGED: printf("  %ls: WM_WINDOWPOSCHANGED flags %04x\n", n, ((WINDOWPOS *)lp)->flags & 0xFFFF); break;
        case WM_ACTIVATEAPP: printf("  %ls: WM_ACTIVATEAPP %d\n", n, (int)wp); break;
        case WM_NCACTIVATE: printf("  %ls: WM_NCACTIVATE %d\n", n, (int)wp); break;
        case WM_ACTIVATE: {
            WCHAR other[32] = {0};
            act_log = 0;
            if (lp)
                GetWindowTextW((HWND)lp, other, 32);
            act_log = 1;
            printf("  %ls: WM_ACTIVATE %d (minimized %d) other \"%ls\"\n", n, LOWORD(wp), HIWORD(wp), other);
            break;
        }
        case WM_SETFOCUS: printf("  %ls: WM_SETFOCUS\n", n); break;
        case WM_KILLFOCUS: printf("  %ls: WM_KILLFOCUS\n", n); break;
        case WM_MOUSEACTIVATE: printf("  %ls: WM_MOUSEACTIVATE hit %d message %04x\n", n, LOWORD(lp), HIWORD(lp)); break;
        case WM_CHILDACTIVATE: printf("  %ls: WM_CHILDACTIVATE\n", n); break;
        case WM_LBUTTONDOWN: printf("  %ls: WM_LBUTTONDOWN\n", n); break;
        case WM_LBUTTONUP: printf("  %ls: WM_LBUTTONUP\n", n); break;
        case WM_NCLBUTTONDOWN: printf("  %ls: WM_NCLBUTTONDOWN hit %d\n", n, (int)wp); break;
        case WM_PARENTNOTIFY: printf("  %ls: WM_PARENTNOTIFY %04x\n", n, LOWORD(wp)); break;
        case WM_QUERYNEWPALETTE: printf("  %ls: WM_QUERYNEWPALETTE\n", n); break;
        case WM_SHOWWINDOW: printf("  %ls: WM_SHOWWINDOW %d\n", n, (int)wp); break;
        case WM_ENABLE: printf("  %ls: WM_ENABLE %d\n", n, (int)wp); break;
        case WM_CANCELMODE: printf("  %ls: WM_CANCELMODE\n", n); break;
        case WM_DESTROY: printf("  %ls: WM_DESTROY\n", n); break;
        case WM_NCDESTROY: printf("  %ls: WM_NCDESTROY\n", n); break;
        case WM_SYSCOMMAND: printf("  %ls: WM_SYSCOMMAND %04x\n", n, (int)(wp & 0xFFF0)); break;
        case WM_CAPTURECHANGED: printf("  %ls: WM_CAPTURECHANGED\n", n); break;
        case WM_ENTERSIZEMOVE: printf("  %ls: WM_ENTERSIZEMOVE\n", n); break;
        case WM_EXITSIZEMOVE: printf("  %ls: WM_EXITSIZEMOVE\n", n); break;
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void click_at(int x, int y) {
    int cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_MOUSE;
    in.mi.dx = (x * 65536 + cx - 1) / cx;
    in.mi.dy = (y * 65536 + cy - 1) / cy;
    in.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
    SendInput(1, &in, sizeof in);
    spin(100);
    in.mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    SendInput(1, &in, sizeof in);
    spin(100);
    in.mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(1, &in, sizeof in);
    spin(200);
}

/* Press and release in one SendInput: DefWindowProc's WM_NCLBUTTONDOWN on a
 * caption waits in a loop of its own for the release. */
static void click_both(int x, int y) {
    int cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
    INPUT in[2];
    memset(in, 0, sizeof in);
    in[0].type = INPUT_MOUSE;
    in[0].mi.dx = (x * 65536 + cx - 1) / cx;
    in[0].mi.dy = (y * 65536 + cy - 1) / cy;
    in[0].mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
    SendInput(1, in, sizeof *in);
    spin(100);
    in[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[1] = in[0];
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(2, in, sizeof *in);
    spin(300);
}

static void who(void) {
    WCHAR a[32] = {0}, f[32] = {0}, g[32] = {0};
    int was = act_log;
    act_log = 0;
    if (GetActiveWindow())
        GetWindowTextW(GetActiveWindow(), a, 32);
    if (GetFocus())
        GetWindowTextW(GetFocus(), f, 32);
    if (GetForegroundWindow())
        GetWindowTextW(GetForegroundWindow(), g, 32);
    act_log = was;
    printf("  (active \"%ls\", focus \"%ls\", foreground \"%ls\")\n", a, f, g);
}

static HWND act_window(const WCHAR *title, DWORD style, int x, int y, int w, int h, HWND parent) {
    return CreateWindowExW(0, L"FrameAct", title, style, x, y, w, h, parent, 0, GetModuleHandleW(0), 0);
}

static void activation(void) {
    printf("the messages of an activation (#882): two WS_OVERLAPPEDWINDOW windows A (at 100,100) and B (at 400,100), 250 x 150, each with a child 80 x 24 at 10,10; A was shown last\n");
    HWND a = act_window(L"A", WS_OVERLAPPEDWINDOW, 100, 100, 250, 150, 0);
    HWND b = act_window(L"B", WS_OVERLAPPEDWINDOW, 400, 100, 250, 150, 0);
    HWND ac = act_window(L"A's child", WS_CHILD | WS_VISIBLE, 10, 10, 80, 24, a);
    HWND bc = act_window(L"B's child", WS_CHILD | WS_VISIBLE, 10, 10, 80, 24, b);
    ShowWindow(b, SW_SHOW);
    ShowWindow(a, SW_SHOW);
    SetForegroundWindow(a);
    spin(200);
    who();
    act_log = 1;
    printf(" SetActiveWindow(B):\n");
    SetActiveWindow(b);
    spin(50);
    who();
    printf(" SetActiveWindow(B) again:\n");
    SetActiveWindow(b);
    spin(50);
    printf(" SetForegroundWindow(A):\n");
    SetForegroundWindow(a);
    spin(50);
    who();
    printf(" SetForegroundWindow(A) again:\n");
    SetForegroundWindow(a);
    spin(50);
    printf(" BringWindowToTop(B):\n");
    BringWindowToTop(b);
    spin(50);
    who();
    printf(" SetWindowPos(A, HWND_TOP, SWP_NOMOVE | SWP_NOSIZE):\n");
    SetWindowPos(a, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    spin(50);
    who();
    printf(" SetWindowPos(B, HWND_TOP, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE):\n");
    SetWindowPos(b, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    spin(50);
    who();
    printf(" SetFocus(B's child):\n");
    SetFocus(bc);
    spin(50);
    who();
    printf(" SetFocus(A):\n");
    SetFocus(a);
    spin(50);
    who();
    printf(" SetFocus(A's child):\n");
    SetFocus(ac);
    spin(50);
    who();
    printf(" SetActiveWindow(B) (the focus was A's child):\n");
    SetActiveWindow(b);
    spin(50);
    who();
    printf(" SetActiveWindow(A) (A's focus was its child):\n");
    SetActiveWindow(a);
    spin(50);
    who();
    RECT r;
    POINT p;
    printf(" a click in B's client area:\n");
    GetClientRect(b, &r);
    p.x = 150;
    p.y = 80;
    ClientToScreen(b, &p);
    click_at(p.x, p.y);
    who();
    printf(" a click in A's child:\n");
    p.x = 20;
    p.y = 10;
    ClientToScreen(ac, &p);
    click_at(p.x, p.y);
    who();
    printf(" a click in A's child again (A is active):\n");
    click_at(p.x, p.y);
    who();
    printf(" a click on B's caption (press and release sent together: the caption's press waits for the release):\n");
    GetWindowRect(b, &r);
    click_both(r.left + 100, r.top + 15);
    who();
    printf(" EnableWindow(A, FALSE), then a click in A's client area:\n");
    EnableWindow(a, FALSE);
    p.x = 150;
    p.y = 80;
    ClientToScreen(a, &p);
    click_at(p.x, p.y);
    who();
    EnableWindow(a, TRUE);
    printf(" ShowWindow(B, SW_HIDE) (B is active):\n");
    ShowWindow(b, SW_HIDE);
    spin(50);
    who();
    printf(" ShowWindow(B, SW_SHOWNA), then SetActiveWindow(B):\n");
    ShowWindow(b, SW_SHOWNA);
    SetActiveWindow(b);
    spin(50);
    who();
    printf(" a WS_POPUP owned by B made visible (P):\n");
    HWND popup = act_window(L"P", WS_POPUP | WS_VISIBLE | WS_BORDER, 450, 300, 100, 50, b);
    spin(50);
    who();
    printf(" a click in B's client area (P is active):\n");
    p.x = 150;
    p.y = 80;
    ClientToScreen(b, &p);
    click_at(p.x, p.y);
    who();
    printf(" DestroyWindow(P) (B is active):\n");
    DestroyWindow(popup);
    spin(50);
    who();
    printf(" DestroyWindow(B) (active):\n");
    DestroyWindow(b);
    spin(50);
    who();
    printf(" DestroyWindow(A):\n");
    DestroyWindow(a);
    spin(50);
    act_log = 0;
}

/* The parts of #882 measured before, again in this program's words, so
 * that one file holds them. */
static void children(void) {
    printf("a destroyed window's children, and a child shown in a hidden parent (#882):\n");
    act_log = 1;
    printf(" a hidden WS_OVERLAPPEDWINDOW (T) made, then a visible child (C), a hidden child (H) and a visible child of C (G):\n");
    HWND t = act_window(L"T", WS_OVERLAPPEDWINDOW, 100, 300, 250, 150, 0);
    HWND c = act_window(L"C", WS_CHILD | WS_VISIBLE, 10, 10, 80, 24, t);
    act_window(L"H", WS_CHILD, 10, 40, 80, 24, t);
    act_window(L"G", WS_CHILD | WS_VISIBLE, 2, 2, 20, 10, c);
    printf(" ShowWindow(T, SW_SHOW):\n");
    ShowWindow(t, SW_SHOW);
    spin(50);
    printf(" a WS_EX_NOPARENTNOTIFY child (N) made in T:\n");
    HWND n = CreateWindowExW(WS_EX_NOPARENTNOTIFY, L"FrameAct", L"N", WS_CHILD | WS_VISIBLE, 100, 10, 80, 24, t, 0, GetModuleHandleW(0), 0);
    printf(" DestroyWindow(N):\n");
    DestroyWindow(n);
    printf(" DestroyWindow(G) (a child of a child):\n");
    DestroyWindow(GetWindow(c, GW_CHILD));
    act_window(L"G", WS_CHILD | WS_VISIBLE, 2, 2, 20, 10, c);
    printf(" (G made again) DestroyWindow(C):\n");
    DestroyWindow(c);
    c = act_window(L"C", WS_CHILD | WS_VISIBLE, 10, 10, 80, 24, t);
    act_window(L"G", WS_CHILD | WS_VISIBLE, 2, 2, 20, 10, c);
    printf(" (C and G made again) a WS_POPUP owned by T (O) made visible, then DestroyWindow(T):\n");
    act_window(L"O", WS_POPUP | WS_VISIBLE | WS_BORDER, 150, 500, 100, 50, t);
    spin(50);
    DestroyWindow(t);
    spin(50);
    printf(" a hidden WS_OVERLAPPEDWINDOW (T), MoveWindow to 110,300, 260 x 150:\n");
    t = act_window(L"T", WS_OVERLAPPEDWINDOW, 100, 300, 250, 150, 0);
    MoveWindow(t, 110, 300, 260, 150, TRUE);
    printf(" SetWindowPos(T, SWP_NOZORDER | SWP_NOACTIVATE) to 100,300, 250 x 150:\n");
    SetWindowPos(t, 0, 100, 300, 250, 150, SWP_NOZORDER | SWP_NOACTIVATE);
    printf(" MoveWindow of a hidden child of it:\n");
    c = act_window(L"C", WS_CHILD, 10, 10, 80, 24, t);
    MoveWindow(c, 12, 10, 90, 24, TRUE);
    printf(" ShowWindow(C, SW_SHOW) in the hidden T:\n");
    ShowWindow(c, SW_SHOW);
    printf(" MoveWindow of the visible child of the hidden T:\n");
    MoveWindow(c, 10, 10, 80, 24, TRUE);
    printf(" ShowWindow(C, SW_HIDE):\n");
    ShowWindow(c, SW_HIDE);
    printf(" DestroyWindow(T) (hidden):\n");
    DestroyWindow(t);
    act_log = 0;
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(90000);
    printf("(stopped by the watchdog after 90 s)\n");
    ExitProcess(3);
}

int main(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = plain_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"FramePlain";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    wc.lpfnWndProc = act_proc;
    wc.lpszClassName = L"FrameAct";
    RegisterClassW(&wc);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    printf("pointer size %d, screen %d x %d\n", (int)sizeof(void *), GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    metrics();
    HWND top = CreateWindowExW(0, L"FramePlain", L"the window", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 400, 350, 0, 0, inst, 0);
    SetForegroundWindow(top);
    spin(200);
    own_bars(top);
    DestroyWindow(top);
    spin(100);
    children();
    activation();
    printf("done\n");
    return 0;
}
