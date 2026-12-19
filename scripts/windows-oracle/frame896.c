/* What Windows answers for #896 (a captioned window's frame is 8: which
 * frames are how wide, where the hit test puts each part, what of the
 * frame shows on the screen, and where a maximized window goes).
 *
 *   cl /nologo /W3 frame896.c user32.lib gdi32.lib dwmapi.lib
 *   frame896.exe > frame896.txt
 *
 * No manifest. For each kind of frame: AdjustWindowRectEx, the window's
 * real client area, DefWindowProc's WM_NCCALCSIZE, the bounds DWM shows
 * (DWMWA_EXTENDED_FRAME_BOUNDS), WM_NCHITTEST at every pixel (rows that
 * are the same as the one above are put together) and the screen's
 * pixels across each edge over a backdrop of one colour; then dialogs made
 * from templates, MDI children, and maximized windows. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <dwmapi.h>
#include <stdio.h>
#include <string.h>

#ifndef SM_CXPADDEDBORDER
#define SM_CXPADDEDBORDER 92
#endif

static HINSTANCE inst;
static HWND parent_window;
static int minmax_seen;
static MINMAXINFO minmax_given;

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

static LRESULT CALLBACK plain_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_GETMINMAXINFO && !minmax_seen) {
        minmax_seen = 1;
        minmax_given = *(MINMAXINFO *)lp;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static LRESULT CALLBACK frame_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_GETMINMAXINFO && !minmax_seen) {
        minmax_seen = 1;
        minmax_given = *(MINMAXINFO *)lp;
    }
    return DefFrameProcW(hwnd, FindWindowExW(hwnd, 0, L"MDICLIENT", 0), msg, wp, lp);
}

static LRESULT CALLBACK child_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_GETMINMAXINFO && !minmax_seen) {
        minmax_seen = 1;
        minmax_given = *(MINMAXINFO *)lp;
    }
    return DefMDIChildProcW(hwnd, msg, wp, lp);
}

static void adjust(const char *what, DWORD style, DWORD ex_style, BOOL menu) {
    RECT r = {0, 0, 100, 100};
    AdjustWindowRectEx(&r, style, menu, ex_style);
    printf(" AdjustWindowRectEx %s (style %08lx, ex style %08lx, menu %d): left %ld top %ld right %ld bottom %ld\n", what, style, ex_style, menu, -r.left, -r.top, r.right - 100, r.bottom - 100);
}

/* WM_NCHITTEST at every pixel of the window (and one around it), as runs
 * per row; a row the same as the one above it is not printed again. */
static void hit_map(HWND hwnd) {
    RECT wr;
    GetWindowRect(hwnd, &wr);
    int w = wr.right - wr.left, h = wr.bottom - wr.top;
    char last[4096] = "", row[4096];
    int from = -1;
    for (int y = -1; y <= h; y++) {
        int at = 0, start = -1;
        LRESULT prev = -100;
        row[0] = 0;
        for (int x = -1; x <= w + 1; x++) {
            LRESULT hit = -100;
            if (x <= w)
                hit = SendMessageW(hwnd, WM_NCHITTEST, 0, MAKELPARAM(wr.left + x, wr.top + y));
            if (hit != prev) {
                if (prev != -100 && at < 4000)
                    at += sprintf(row + at, " %d..%d=%d", start, x, (int)prev);
                prev = hit;
                start = x;
            }
        }
        if (strcmp(row, last)) {
            if (from != -100 && last[0])
                printf("  hits %d..%d:%s\n", from, y, last);
            strcpy(last, row);
            from = y;
        }
    }
    printf("  hits %d..%d:%s\n", from, h + 1, last);
}

static void pixels_across(HWND hwnd, const char *what) {
    RECT wr;
    GetWindowRect(hwnd, &wr);
    int w = wr.right - wr.left, h = wr.bottom - wr.top;
    HDC screen = GetDC(0);
    printf("  screen %s, left edge at y = %d, x -3..12:", what, h / 2);
    for (int x = -3; x < 13; x++)
        printf(" %06lx", GetPixel(screen, wr.left + x, wr.top + h / 2) & 0xFFFFFF);
    printf("\n  screen %s, right edge at y = %d, x w-12..w+3:", what, h / 2);
    for (int x = w - 12; x < w + 3; x++)
        printf(" %06lx", GetPixel(screen, wr.left + x, wr.top + h / 2) & 0xFFFFFF);
    printf("\n  screen %s, top edge at x = %d, y -3..12:", what, w / 3);
    for (int y = -3; y < 13; y++)
        printf(" %06lx", GetPixel(screen, wr.left + w / 3, wr.top + y) & 0xFFFFFF);
    printf("\n  screen %s, bottom edge at x = %d, y h-12..h+3:", what, w / 3);
    for (int y = h - 12; y < h + 3; y++)
        printf(" %06lx", GetPixel(screen, wr.left + w / 3, wr.top + y) & 0xFFFFFF);
    printf("\n");
    ReleaseDC(0, screen);
}

static void describe(HWND w, const char *what, int top_level) {
    RECT wr, cr, ext;
    POINT origin = {0, 0};
    GetWindowRect(w, &wr);
    GetClientRect(w, &cr);
    ClientToScreen(w, &origin);
    printf(" a window %s (style %08lx, ex style %08lx): window %ld x %ld, client %ld x %ld at %ld,%ld\n", what, (DWORD)GetWindowLongW(w, GWL_STYLE), (DWORD)GetWindowLongW(w, GWL_EXSTYLE), wr.right - wr.left, wr.bottom - wr.top, cr.right,
           cr.bottom, origin.x - wr.left, origin.y - wr.top);
    if (top_level && SUCCEEDED(DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &ext, sizeof ext)))
        printf("  shown by DWM: %ld %ld %ld %ld\n", ext.left - wr.left, ext.top - wr.top, ext.right - wr.left, ext.bottom - wr.top);
    /* DefWindowProc's WM_NCCALCSIZE of the window rectangle. */
    RECT calc = wr;
    if (!top_level) {
        MapWindowPoints(0, GetParent(w), (POINT *)&calc, 2);
    }
    DefWindowProcW(w, WM_NCCALCSIZE, FALSE, (LPARAM)&calc);
    RECT base = wr;
    if (!top_level)
        MapWindowPoints(0, GetParent(w), (POINT *)&base, 2);
    printf("  WM_NCCALCSIZE: %ld %ld %ld %ld\n", calc.left - base.left, calc.top - base.top, calc.right - base.left, calc.bottom - base.top);
    hit_map(w);
}

struct kind {
    const char *what;
    DWORD style, ex_style;
    int menu;
};

static HMENU bar_menu(int items) {
    static const WCHAR *names[] = {L"&File", L"&Edit", L"&View"};
    HMENU bar = CreateMenu();
    for (int i = 0; i < items; i++) {
        HMENU popup = CreatePopupMenu();
        AppendMenuW(popup, MF_STRING, 100 + i, L"Item");
        AppendMenuW(bar, MF_POPUP, (UINT_PTR)popup, names[i % 3]);
    }
    return bar;
}

static const struct kind kinds[] = {
    {"WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, 0, 0},
    {"WS_OVERLAPPEDWINDOW with a menu bar", WS_OVERLAPPEDWINDOW, 0, 1},
    {"WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU", WS_CAPTION | WS_SYSMENU, 0, 0},
    {"WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU with a menu bar", WS_CAPTION | WS_SYSMENU, 0, 1},
    {"WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX", WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, 0, 0},
    {"WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MAXIMIZEBOX", WS_CAPTION | WS_SYSMENU | WS_MAXIMIZEBOX, 0, 0},
    {"WS_OVERLAPPED", 0, 0, 0},
    {"WS_OVERLAPPED | WS_CAPTION | WS_THICKFRAME", WS_CAPTION | WS_THICKFRAME, 0, 0},
    {"WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME", WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME, 0},
    {"WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME | WS_EX_CONTEXTHELP", WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME | WS_EX_CONTEXTHELP, 0},
    {"WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, WS_EX_DLGMODALFRAME", WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, WS_EX_DLGMODALFRAME, 0},
    {"WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME", WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, 0, 0},
    {"WS_POPUP | WS_CAPTION", WS_POPUP | WS_CAPTION, 0, 0},
    {"WS_POPUP | WS_BORDER", WS_POPUP | WS_BORDER, 0, 0},
    {"WS_POPUP | WS_DLGFRAME", WS_POPUP | WS_DLGFRAME, 0, 0},
    {"WS_POPUP | WS_THICKFRAME", WS_POPUP | WS_THICKFRAME, 0, 0},
    {"WS_POPUP | WS_THICKFRAME | WS_BORDER", WS_POPUP | WS_THICKFRAME | WS_BORDER, 0, 0},
    {"WS_POPUP | WS_THICKFRAME | WS_DLGFRAME", WS_POPUP | WS_THICKFRAME | WS_DLGFRAME, 0, 0},
    {"WS_POPUP | WS_THICKFRAME, WS_EX_DLGMODALFRAME", WS_POPUP | WS_THICKFRAME, WS_EX_DLGMODALFRAME, 0},
    {"WS_POPUP | WS_THICKFRAME, WS_EX_CLIENTEDGE", WS_POPUP | WS_THICKFRAME, WS_EX_CLIENTEDGE, 0},
    {"WS_POPUP, WS_EX_DLGMODALFRAME", WS_POPUP, WS_EX_DLGMODALFRAME, 0},
    {"WS_POPUP | WS_BORDER, WS_EX_DLGMODALFRAME", WS_POPUP | WS_BORDER, WS_EX_DLGMODALFRAME, 0},
    {"WS_POPUP, WS_EX_CLIENTEDGE", WS_POPUP, WS_EX_CLIENTEDGE, 0},
    {"WS_POPUP, WS_EX_STATICEDGE", WS_POPUP, WS_EX_STATICEDGE, 0},
    {"WS_POPUP, WS_EX_CLIENTEDGE | WS_EX_STATICEDGE", WS_POPUP, WS_EX_CLIENTEDGE | WS_EX_STATICEDGE, 0},
    {"WS_POPUP | WS_BORDER, WS_EX_CLIENTEDGE", WS_POPUP | WS_BORDER, WS_EX_CLIENTEDGE, 0},
    {"WS_POPUP | WS_DLGFRAME, WS_EX_CLIENTEDGE", WS_POPUP | WS_DLGFRAME, WS_EX_CLIENTEDGE, 0},
    {"WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE", WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE, 0},
    {"WS_OVERLAPPEDWINDOW, WS_EX_STATICEDGE", WS_OVERLAPPEDWINDOW, WS_EX_STATICEDGE, 0},
    {"WS_OVERLAPPEDWINDOW, WS_EX_DLGMODALFRAME", WS_OVERLAPPEDWINDOW, WS_EX_DLGMODALFRAME, 0},
    {"WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE with a menu bar", WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE, 1},
    {"WS_OVERLAPPEDWINDOW | WS_VSCROLL | WS_HSCROLL", WS_OVERLAPPEDWINDOW | WS_VSCROLL | WS_HSCROLL, 0, 0},
    {"WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW", WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW, 0},
    {"WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW | WS_EX_CLIENTEDGE", WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW | WS_EX_CLIENTEDGE, 0},
    {"WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW", WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW, 0},
    {"WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, WS_EX_TOOLWINDOW", WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, WS_EX_TOOLWINDOW, 0},
    {"WS_POPUP | WS_CAPTION, WS_EX_TOOLWINDOW", WS_POPUP | WS_CAPTION, WS_EX_TOOLWINDOW, 0},
    {"WS_POPUP | WS_THICKFRAME, WS_EX_TOOLWINDOW", WS_POPUP | WS_THICKFRAME, WS_EX_TOOLWINDOW, 0},
    {"WS_POPUP", WS_POPUP, 0, 0},
};

static const struct kind child_kinds[] = {
    {"WS_CHILD | WS_OVERLAPPEDWINDOW", WS_CHILD | WS_OVERLAPPEDWINDOW, 0, 0},
    {"WS_CHILD | WS_CAPTION | WS_SYSMENU", WS_CHILD | WS_CAPTION | WS_SYSMENU, 0, 0},
    {"WS_CHILD | WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW", WS_CHILD | WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW, 0},
    {"WS_CHILD | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME", WS_CHILD | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME, 0},
    {"WS_CHILD | WS_THICKFRAME", WS_CHILD | WS_THICKFRAME, 0, 0},
    {"WS_CHILD | WS_DLGFRAME", WS_CHILD | WS_DLGFRAME, 0, 0},
    {"WS_CHILD | WS_BORDER", WS_CHILD | WS_BORDER, 0, 0},
    {"WS_CHILD, WS_EX_CLIENTEDGE", WS_CHILD, WS_EX_CLIENTEDGE, 0},
    {"WS_CHILD | WS_BORDER, WS_EX_CLIENTEDGE", WS_CHILD | WS_BORDER, WS_EX_CLIENTEDGE, 0},
    {"WS_CHILD, WS_EX_DLGMODALFRAME", WS_CHILD, WS_EX_DLGMODALFRAME, 0},
};

static HWND backdrop;

static void top_level(const struct kind *k) {
    HWND w = CreateWindowExW(k->ex_style, L"Frame896", L"Frame", k->style, 300, 200, 200, 100, 0, k->menu ? bar_menu(2) : 0, inst, 0);
    if (!w) {
        printf(" a window %s: not made (%lu)\n", k->what, GetLastError());
        return;
    }
    SetWindowPos(w, HWND_TOP, 300, 200, 200, 100, SWP_SHOWWINDOW);
    SetForegroundWindow(w);
    spin(300);
    char what[256];
    sprintf(what, "%s 200 x 100", k->what);
    describe(w, what, 1);
    pixels_across(w, "active");
    SetForegroundWindow(backdrop);
    SetWindowPos(w, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    spin(300);
    pixels_across(w, "inactive");
    DestroyWindow(w);
    spin(50);
}

static void child(const struct kind *k) {
    HWND w = CreateWindowExW(k->ex_style, L"Frame896", L"Child", k->style | WS_VISIBLE, 10, 10, 200, 100, parent_window, (HMENU)7, inst, 0);
    if (!w) {
        printf(" a child %s: not made (%lu)\n", k->what, GetLastError());
        return;
    }
    spin(100);
    char what[256];
    sprintf(what, "%s 200 x 100 at 10,10 in a WS_POPUP", k->what);
    describe(w, what, 0);
    DestroyWindow(w);
    spin(50);
}

/* A dialog from a template of `cx` x `cy` dialog units. */
static INT_PTR CALLBACK dlg_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    (void)hwnd, (void)msg, (void)wp, (void)lp;
    return msg == WM_INITDIALOG;
}

static void dialog(const char *what, DWORD style, DWORD ex_style) {
    WORD buf[256];
    memset(buf, 0, sizeof buf);
    DLGTEMPLATE *t = (DLGTEMPLATE *)buf;
    t->style = style | DS_SETFONT;
    t->dwExtendedStyle = ex_style;
    t->cdit = 0;
    t->x = 10;
    t->y = 10;
    t->cx = 100;
    t->cy = 50;
    WORD *p = (WORD *)(t + 1);
    *p++ = 0; /* menu */
    *p++ = 0; /* class */
    const WCHAR *title = L"Dialog";
    while ((*p++ = *title++))
        ;
    *p++ = 8;
    const WCHAR *face = L"MS Shell Dlg";
    while ((*p++ = *face++))
        ;
    HWND w = CreateDialogIndirectParamW(inst, t, 0, dlg_proc, 0);
    if (!w) {
        printf(" a dialog %s: not made (%lu)\n", what, GetLastError());
        return;
    }
    ShowWindow(w, SW_SHOWNOACTIVATE);
    spin(200);
    RECT units = {0, 0, 100, 50};
    MapDialogRect(w, &units);
    char text[256];
    sprintf(text, "dialog %s, 100 x 50 dialog units (%ld x %ld pixels)", what, units.right, units.bottom);
    describe(w, text, 1);
    DestroyWindow(w);
    spin(50);
}

static void maximized(const char *what, DWORD style, DWORD ex_style, int menu) {
    minmax_seen = 0;
    HWND w = CreateWindowExW(ex_style, L"Frame896", L"Max", style, 300, 200, 200, 100, 0, menu ? bar_menu(2) : 0, inst, 0);
    if (!w) {
        printf(" maximized %s: not made (%lu)\n", what, GetLastError());
        return;
    }
    ShowWindow(w, SW_SHOWNOACTIVATE);
    spin(100);
    minmax_seen = 0;
    ShowWindow(w, SW_MAXIMIZE);
    spin(300);
    char text[256];
    sprintf(text, "%s, maximized", what);
    RECT wr, cr, ext;
    POINT origin = {0, 0};
    GetWindowRect(w, &wr);
    GetClientRect(w, &cr);
    ClientToScreen(w, &origin);
    printf(" a window %s (style %08lx, ex style %08lx): window %ld %ld %ld %ld, client %ld x %ld at %ld,%ld on the screen\n", text, (DWORD)GetWindowLongW(w, GWL_STYLE), (DWORD)GetWindowLongW(w, GWL_EXSTYLE), wr.left, wr.top, wr.right, wr.bottom,
           cr.right, cr.bottom, origin.x, origin.y);
    if (SUCCEEDED(DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &ext, sizeof ext)))
        printf("  shown by DWM: %ld %ld %ld %ld on the screen\n", ext.left, ext.top, ext.right, ext.bottom);
    if (minmax_seen)
        printf("  WM_GETMINMAXINFO given: max size %ld x %ld at %ld,%ld, track %ld x %ld to %ld x %ld\n", minmax_given.ptMaxSize.x, minmax_given.ptMaxSize.y, minmax_given.ptMaxPosition.x, minmax_given.ptMaxPosition.y,
               minmax_given.ptMinTrackSize.x, minmax_given.ptMinTrackSize.y, minmax_given.ptMaxTrackSize.x, minmax_given.ptMaxTrackSize.y);
    RECT calc = wr;
    DefWindowProcW(w, WM_NCCALCSIZE, FALSE, (LPARAM)&calc);
    printf("  WM_NCCALCSIZE: %ld %ld %ld %ld on the screen\n", calc.left, calc.top, calc.right, calc.bottom);
    /* The hit test along the top rows and the left columns, from the
     * window's corner, and through the caption's middle. */
    for (int i = 0; i < 4; i++) {
        int horizontal = i < 2, at = (i % 2) ? 12 : 2;
        int length = horizontal ? wr.right - wr.left : wr.bottom - wr.top;
        int start = 0;
        LRESULT last = -100;
        printf("  WM_NCHITTEST along %s %d:", horizontal ? "y =" : "x =", horizontal ? 8 + at : 8 + at);
        for (int j = 0; j <= length; j++) {
            LRESULT hit = -100;
            if (j < length) {
                int x = horizontal ? wr.left + j : wr.left + 8 + at, y = horizontal ? wr.top + 8 + at : wr.top + j;
                hit = SendMessageW(w, WM_NCHITTEST, 0, MAKELPARAM(x, y));
            }
            if (hit != last) {
                if (last != -100)
                    printf(" %d..%d=%d", start, j, (int)last);
                last = hit;
                start = j;
            }
        }
        printf("\n");
    }
    for (int i = 0; i < 2; i++) {
        int horizontal = i == 0;
        printf("  WM_NCHITTEST along %s 0 from the screen's corner:", horizontal ? "y =" : "x =");
        int start = 0;
        LRESULT last = -100;
        for (int j = 0; j <= 60; j++) {
            LRESULT hit = -100;
            if (j < 60)
                hit = SendMessageW(w, WM_NCHITTEST, 0, MAKELPARAM(horizontal ? j : 0, horizontal ? 0 : j));
            if (hit != last) {
                if (last != -100)
                    printf(" %d..%d=%d", start, j, (int)last);
                last = hit;
                start = j;
            }
        }
        printf("\n");
    }
    DestroyWindow(w);
    spin(50);
}

static void mdi(void) {
    HWND frame = CreateWindowExW(0, L"Frame896Mdi", L"MDI frame", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE, 100, 100, 600, 400, 0, 0, inst, 0);
    CLIENTCREATESTRUCT ccs = {0, 1000};
    HWND client = CreateWindowExW(WS_EX_CLIENTEDGE, L"MDICLIENT", 0, WS_CHILD | WS_CLIPCHILDREN | WS_VISIBLE, 0, 0, 584, 361, frame, (HMENU)1, inst, &ccs);
    spin(100);
    RECT ccr;
    GetClientRect(client, &ccr);
    printf("an MDI frame 600 x 400 (#896), its MDICLIENT's client %ld x %ld:\n", ccr.right, ccr.bottom);
    static const struct kind mk[] = {{"default", 0, 0, 0}, {"WS_CAPTION | WS_SYSMENU", WS_CAPTION | WS_SYSMENU, 0, 0}, {"tool window", 0, WS_EX_TOOLWINDOW, 0}};
    for (int i = 0; i < 3; i++) {
        minmax_seen = 0;
        MDICREATESTRUCTW mc = {L"Frame896Child", L"Child", inst, 10, 10, 200, 100, mk[i].style, 0};
        HWND c = (HWND)SendMessageW(client, WM_MDICREATE, 0, (LPARAM)&mc);
        if (mk[i].ex_style)
            SetWindowLongW(c, GWL_EXSTYLE, GetWindowLongW(c, GWL_EXSTYLE) | mk[i].ex_style), SetWindowPos(c, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
        spin(150);
        char what[256];
        sprintf(what, "MDI child %s 200 x 100 at 10,10", mk[i].what);
        describe(c, what, 0);
        minmax_seen = 0;
        SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)c, 0);
        spin(200);
        RECT wr, cr;
        POINT o = {0, 0};
        GetWindowRect(c, &wr);
        MapWindowPoints(0, client, (POINT *)&wr, 2);
        GetClientRect(c, &cr);
        ClientToScreen(c, &o);
        ScreenToClient(client, &o);
        printf("  maximized: window %ld %ld %ld %ld in the MDICLIENT, client %ld x %ld at %ld,%ld\n", wr.left, wr.top, wr.right, wr.bottom, cr.right, cr.bottom, o.x, o.y);
        if (minmax_seen)
            printf("  WM_GETMINMAXINFO given: max size %ld x %ld at %ld,%ld, track %ld x %ld to %ld x %ld\n", minmax_given.ptMaxSize.x, minmax_given.ptMaxSize.y, minmax_given.ptMaxPosition.x, minmax_given.ptMaxPosition.y,
                   minmax_given.ptMinTrackSize.x, minmax_given.ptMinTrackSize.y, minmax_given.ptMaxTrackSize.x, minmax_given.ptMaxTrackSize.y);
        SendMessageW(client, WM_MDIDESTROY, (WPARAM)c, 0);
        spin(100);
    }
    DestroyWindow(frame);
    spin(100);
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(240000);
    printf("(stopped by the watchdog after 240 s)\n");
    ExitProcess(3);
}

int main(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    inst = GetModuleHandleW(0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = plain_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"Frame896";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    wc.lpfnWndProc = frame_proc;
    wc.lpszClassName = L"Frame896Mdi";
    wc.hbrBackground = (HBRUSH)(COLOR_APPWORKSPACE + 1);
    RegisterClassW(&wc);
    wc.lpfnWndProc = child_proc;
    wc.lpszClassName = L"Frame896Child";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    RegisterClassW(&wc);
    wc.lpfnWndProc = plain_proc;
    wc.lpszClassName = L"Frame896Backdrop";
    wc.hbrBackground = CreateSolidBrush(RGB(0, 128, 255));
    RegisterClassW(&wc);
    RECT work;
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    printf("pointer size %d, screen %d x %d, work area %ld %ld %ld %ld\n", (int)sizeof(void *), GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN), work.left, work.top, work.right, work.bottom);
    printf("the frame's metrics (#896): SM_CXFRAME %d SM_CYFRAME %d SM_CXPADDEDBORDER %d SM_CXDLGFRAME %d SM_CXBORDER %d SM_CXEDGE %d SM_CYCAPTION %d SM_CYSMCAPTION %d SM_CYMENU %d\n", GetSystemMetrics(SM_CXFRAME),
           GetSystemMetrics(SM_CYFRAME), GetSystemMetrics(SM_CXPADDEDBORDER), GetSystemMetrics(SM_CXDLGFRAME), GetSystemMetrics(SM_CXBORDER), GetSystemMetrics(SM_CXEDGE), GetSystemMetrics(SM_CYCAPTION),
           GetSystemMetrics(SM_CYSMCAPTION), GetSystemMetrics(SM_CYMENU));
    int n = sizeof kinds / sizeof *kinds, m = sizeof child_kinds / sizeof *child_kinds;
    for (int i = 0; i < n; i++)
        adjust(kinds[i].what, kinds[i].style, kinds[i].ex_style, kinds[i].menu);
    for (int i = 0; i < m; i++)
        adjust(child_kinds[i].what, child_kinds[i].style, child_kinds[i].ex_style, 0);
    backdrop = CreateWindowExW(0, L"Frame896Backdrop", L"backdrop", WS_POPUP | WS_VISIBLE, 200, 100, 400, 300, 0, 0, inst, 0);
    SetForegroundWindow(backdrop);
    spin(300);
    printf("top-level windows at 300,200 over a backdrop of 0080ff from 200,100 to 600,400 (#896):\n");
    for (int i = 0; i < n; i++)
        top_level(&kinds[i]);
    DestroyWindow(backdrop);
    spin(100);
    parent_window = CreateWindowExW(0, L"Frame896", L"parent", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 600, 400, 0, 0, inst, 0);
    spin(100);
    printf("child windows (#896):\n");
    for (int i = 0; i < m; i++)
        child(&child_kinds[i]);
    DestroyWindow(parent_window);
    spin(100);
    printf("dialogs from templates (#896):\n");
    dialog("DS_MODALFRAME | WS_POPUP | WS_CAPTION | WS_SYSMENU", DS_MODALFRAME | WS_POPUP | WS_CAPTION | WS_SYSMENU, 0);
    dialog("WS_POPUP | WS_CAPTION | WS_SYSMENU", WS_POPUP | WS_CAPTION | WS_SYSMENU, 0);
    dialog("DS_MODALFRAME | WS_POPUP", DS_MODALFRAME | WS_POPUP, 0);
    dialog("WS_POPUP | WS_BORDER", WS_POPUP | WS_BORDER, 0);
    dialog("WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME", WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, 0);
    dialog("DS_MODALFRAME | WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW", DS_MODALFRAME | WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW);
    printf("maximized windows (#896):\n");
    maximized("WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, 0, 0);
    maximized("WS_OVERLAPPEDWINDOW with a menu bar", WS_OVERLAPPEDWINDOW, 0, 1);
    maximized("WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE", WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE, 0);
    maximized("WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MAXIMIZEBOX", WS_CAPTION | WS_SYSMENU | WS_MAXIMIZEBOX, 0, 0);
    maximized("WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, WS_EX_TOOLWINDOW", WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, WS_EX_TOOLWINDOW, 0);
    maximized("WS_POPUP | WS_THICKFRAME", WS_POPUP | WS_THICKFRAME, 0, 0);
    maximized("WS_POPUP | WS_BORDER", WS_POPUP | WS_BORDER, 0, 0);
    maximized("WS_POPUP", WS_POPUP, 0, 0);
    mdi();
    printf("done\n");
    return 0;
}
