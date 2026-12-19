/* What Windows answers for #925 (the smallest size a window can be given:
 * SM_CXMINTRACK, WM_GETMINMAXINFO and which windows it holds for) and #922
 * (MenuItemFromPoint over an open popup menu).
 *
 *   cl /nologo /W3 track925.c user32.lib gdi32.lib
 *   track925.exe > track925.txt
 *
 * No input is sent: the popup is asked about from WM_ENTERIDLE, inside
 * TrackPopupMenu's own loop. A WH_CBT hook says where HCBT_CREATEWND
 * comes among a new window's first messages. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

/* ── the smallest size ────────────────────────────────────────────────── */

static int log_on;
/* What the window's procedure does: 0 what DefWindowProc does; 1 it sets
 * ptMinTrackSize to 20 x 20; 2 to 300 x 250; 3 it answers
 * WM_WINDOWPOSCHANGING itself (DefWindowProc never sees it); 4 it sets
 * ptMaxTrackSize to 150 x 120; 5 it answers WM_GETMINMAXINFO itself and
 * leaves what it was given; 6 it sets ptMinTrackSize to 500 x 400 and
 * ptMaxTrackSize to 150 x 120; 7 it sets ptMinTrackSize to 5 x 5. */
static int mode;

static LRESULT CALLBACK track_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_GETMINMAXINFO: {
        MINMAXINFO *m = (MINMAXINFO *)lp;
        if (log_on)
            printf("    WM_GETMINMAXINFO given: max size %ld x %ld at %ld,%ld; track %ld x %ld to %ld x %ld\n", m->ptMaxSize.x, m->ptMaxSize.y, m->ptMaxPosition.x, m->ptMaxPosition.y, m->ptMinTrackSize.x, m->ptMinTrackSize.y,
                   m->ptMaxTrackSize.x, m->ptMaxTrackSize.y);
        if (mode == 5)
            return 0;
        LRESULT r = DefWindowProcW(hwnd, msg, wp, lp);
        if (log_on)
            printf("    WM_GETMINMAXINFO after DefWindowProc: max size %ld x %ld at %ld,%ld; track %ld x %ld to %ld x %ld\n", m->ptMaxSize.x, m->ptMaxSize.y, m->ptMaxPosition.x, m->ptMaxPosition.y, m->ptMinTrackSize.x,
                   m->ptMinTrackSize.y, m->ptMaxTrackSize.x, m->ptMaxTrackSize.y);
        if (mode == 1)
            m->ptMinTrackSize.x = m->ptMinTrackSize.y = 20;
        if (mode == 7)
            m->ptMinTrackSize.x = m->ptMinTrackSize.y = 5;
        if (mode == 2) {
            m->ptMinTrackSize.x = 300;
            m->ptMinTrackSize.y = 250;
        }
        if (mode == 6) {
            m->ptMinTrackSize.x = 500;
            m->ptMinTrackSize.y = 400;
        }
        if (mode == 4 || mode == 6) {
            m->ptMaxTrackSize.x = 150;
            m->ptMaxTrackSize.y = 120;
        }
        return r;
    }
    case WM_WINDOWPOSCHANGING: {
        WINDOWPOS *p = (WINDOWPOS *)lp;
        if (log_on)
            printf("    WM_WINDOWPOSCHANGING given %d x %d flags %04x\n", p->cx, p->cy, p->flags);
        if (mode == 3)
            return 0;
        LRESULT r = DefWindowProcW(hwnd, msg, wp, lp);
        if (log_on)
            printf("    WM_WINDOWPOSCHANGING after DefWindowProc %d x %d flags %04x\n", p->cx, p->cy, p->flags);
        return r;
    }
    case WM_WINDOWPOSCHANGED: {
        WINDOWPOS *p = (WINDOWPOS *)lp;
        if (log_on)
            printf("    WM_WINDOWPOSCHANGED %d x %d flags %04x\n", p->cx, p->cy, p->flags);
        break;
    }
    case WM_NCCREATE:
        if (log_on)
            printf("    WM_NCCREATE %d x %d\n", ((CREATESTRUCTW *)lp)->cx, ((CREATESTRUCTW *)lp)->cy);
        break;
    case WM_NCCALCSIZE:
        if (log_on)
            printf("    WM_NCCALCSIZE %d\n", (int)wp);
        break;
    case WM_CREATE:
        if (log_on)
            printf("    WM_CREATE %d x %d\n", ((CREATESTRUCTW *)lp)->cx, ((CREATESTRUCTW *)lp)->cy);
        break;
    case WM_SIZE:
        if (log_on)
            printf("    WM_SIZE %d: %d x %d\n", (int)wp, LOWORD(lp), HIWORD(lp));
        break;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static int compact;

static LRESULT CALLBACK cbt(int code, WPARAM wp, LPARAM lp) {
    if (code == HCBT_CREATEWND && log_on)
        printf("    HCBT_CREATEWND %d x %d\n", ((CBT_CREATEWNDW *)lp)->lpcs->cx, ((CBT_CREATEWNDW *)lp)->lpcs->cy);
    return CallNextHookEx(0, code, wp, lp);
}

static void size_of(const char *what, HWND w) {
    RECT r, c;
    GetWindowRect(w, &r);
    GetClientRect(w, &c);
    if (compact) {
        printf("   %s: %ld x %ld\n", what, r.right - r.left, r.bottom - r.top);
        return;
    }
    printf("   %s: window %ld x %ld, client %ld x %ld, style %08lx ex %08lx\n", what, r.right - r.left, r.bottom - r.top, c.right, c.bottom, (unsigned long)GetWindowLongW(w, GWL_STYLE),
           (unsigned long)GetWindowLongW(w, GWL_EXSTYLE));
}

static HWND parent_window;

static void one(const char *name, DWORD style, DWORD ex, int with_menu, int verbose) {
    HMENU menu = 0;
    if (with_menu) {
        menu = CreateMenu();
        AppendMenuW(menu, MF_STRING, 1, L"File");
        AppendMenuW(menu, MF_STRING, 2, L"Edit");
    }
    printf("  %s (style %08lx ex %08lx%s, mode %d):\n", name, (unsigned long)style, (unsigned long)ex, with_menu ? ", a menu bar of 2" : "", mode);
    log_on = verbose;
    compact = !verbose;
    if (verbose)
        printf("   (CreateWindowEx 10 x 10)\n");
    HWND w = CreateWindowExW(ex, L"Track", L"t", style, 50, 50, 10, 10, style & WS_CHILD ? parent_window : 0, style & WS_CHILD ? 0 : menu, GetModuleHandleW(0), 0);
    if (!w) {
        printf("   CreateWindowEx failed %lu\n", GetLastError());
        return;
    }
    size_of("made 10 x 10", w);
    if (verbose)
        printf("   (SetWindowPos 10 x 10, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE)\n");
    SetWindowPos(w, 0, 0, 0, 10, 10, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    size_of("SetWindowPos 10 x 10", w);
    if (verbose)
        printf("   (SetWindowPos 200 x 150)\n");
    SetWindowPos(w, 0, 0, 0, 200, 150, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    size_of("SetWindowPos 200 x 150", w);
    if (verbose)
        printf("   (MoveWindow 60,60 10 x 10)\n");
    MoveWindow(w, 60, 60, 10, 10, TRUE);
    size_of("MoveWindow 10 x 10", w);
    log_on = 0;
    SetWindowPos(w, 0, 0, 0, 200, 150, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    SetWindowPos(w, 0, 0, 0, 100, 20, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    size_of("SetWindowPos 100 x 20", w);
    SetWindowPos(w, 0, 0, 0, 200, 150, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    SetWindowPos(w, 0, 0, 0, 10, 10, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING);
    size_of("SetWindowPos 10 x 10 SWP_NOSENDCHANGING", w);
    SetWindowPos(w, 0, 0, 0, 200, 150, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    HDWP d = BeginDeferWindowPos(1);
    d = DeferWindowPos(d, w, 0, 0, 0, 10, 10, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    EndDeferWindowPos(d);
    size_of("DeferWindowPos 10 x 10", w);
    SetWindowPos(w, 0, 0, 0, 200, 150, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    WINDOWPLACEMENT wpl;
    memset(&wpl, 0, sizeof wpl);
    wpl.length = sizeof wpl;
    GetWindowPlacement(w, &wpl);
    wpl.rcNormalPosition.right = wpl.rcNormalPosition.left + 10;
    wpl.rcNormalPosition.bottom = wpl.rcNormalPosition.top + 10;
    wpl.showCmd = SW_HIDE;
    SetWindowPlacement(w, &wpl);
    size_of("SetWindowPlacement 10 x 10", w);
    SetWindowPos(w, 0, 0, 0, 200, 150, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    log_on = verbose;
    if (verbose)
        printf("   (SetWindowPos 30000 x 30000)\n");
    SetWindowPos(w, 0, 0, 0, 30000, 30000, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    size_of("SetWindowPos 30000 x 30000", w);
    log_on = 0;
    SetWindowPos(w, 0, 0, 0, 200, 150, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    ShowWindow(w, SW_SHOWNA);
    SetWindowPos(w, 0, 0, 0, 10, 10, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    size_of("shown, SetWindowPos 10 x 10", w);
    /* A window smaller than it may be made (SWP_NOSENDCHANGING), then
     * placed without a size, and with the size it has. */
    SetWindowPos(w, 0, 0, 0, 10, 10, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING);
    log_on = verbose;
    if (verbose)
        printf("   (10 x 10 by SWP_NOSENDCHANGING; SetWindowPos SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED)\n");
    SetWindowPos(w, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    size_of("SWP_FRAMECHANGED alone", w);
    if (verbose)
        printf("   (SetWindowPos to 70,70, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)\n");
    SetWindowPos(w, 0, 70, 70, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    size_of("moved alone", w);
    if (verbose)
        printf("   (SetWindowPos 10 x 10, the size it has)\n");
    SetWindowPos(w, 0, 0, 0, 10, 10, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    size_of("SetWindowPos 10 x 10 again", w);
    log_on = 0;
    DestroyWindow(w);
    if (menu && (style & WS_CHILD))
        DestroyMenu(menu);
}

static void track_sizes(void) {
    static const int metrics[] = {SM_CXMIN, SM_CYMIN, SM_CXMINTRACK, SM_CYMINTRACK, SM_CXMAXTRACK, SM_CYMAXTRACK, SM_CXMAXIMIZED, SM_CYMAXIMIZED, SM_CXFULLSCREEN, SM_CYFULLSCREEN, SM_CXSIZEFRAME, SM_CYSIZEFRAME, SM_CXFIXEDFRAME,
                                  SM_CYFIXEDFRAME, SM_CXPADDEDBORDER, SM_CXBORDER, SM_CXEDGE, SM_CYCAPTION, SM_CYSMCAPTION, SM_CXSIZE, SM_CYSIZE, SM_CXSMSIZE, SM_CYSMSIZE, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_CXMINIMIZED,
                                  SM_CYMINIMIZED};
    static const char *names[] = {"SM_CXMIN", "SM_CYMIN", "SM_CXMINTRACK", "SM_CYMINTRACK", "SM_CXMAXTRACK", "SM_CYMAXTRACK", "SM_CXMAXIMIZED", "SM_CYMAXIMIZED", "SM_CXFULLSCREEN", "SM_CYFULLSCREEN", "SM_CXSIZEFRAME", "SM_CYSIZEFRAME",
                                  "SM_CXFIXEDFRAME", "SM_CYFIXEDFRAME", "SM_CXPADDEDBORDER", "SM_CXBORDER", "SM_CXEDGE", "SM_CYCAPTION", "SM_CYSMCAPTION", "SM_CXSIZE", "SM_CYSIZE", "SM_CXSMSIZE", "SM_CYSMSIZE", "SM_CXVIRTUALSCREEN",
                                  "SM_CYVIRTUALSCREEN", "SM_CXMINIMIZED", "SM_CYMINIMIZED"};
    printf("the smallest size of a window (#925)\n metrics:");
    for (int i = 0; i < (int)(sizeof metrics / sizeof *metrics); i++)
        printf(" %s %d", names[i], GetSystemMetrics(metrics[i]));
    RECT work;
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    printf("\n work area %ld %ld %ld %ld\n", work.left, work.top, work.right, work.bottom);
    parent_window = CreateWindowExW(0, L"Plain", L"parent", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 20, 20, 600, 500, 0, 0, GetModuleHandleW(0), 0);
    static const struct {
        const char *name;
        DWORD style, ex;
        int menu;
    } cases[] = {
        {"WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, 0, 0},
        {"WS_OVERLAPPEDWINDOW with a menu bar", WS_OVERLAPPEDWINDOW, 0, 1},
        {"WS_OVERLAPPED", WS_OVERLAPPED, 0, 0},
        {"WS_CAPTION", WS_CAPTION, 0, 0},
        {"WS_CAPTION | WS_SYSMENU", WS_CAPTION | WS_SYSMENU, 0, 0},
        {"WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX", WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, 0, 0},
        {"WS_BORDER", WS_BORDER, 0, 0},
        {"WS_THICKFRAME", WS_THICKFRAME, 0, 0},
        {"WS_POPUP", WS_POPUP, 0, 0},
        {"WS_POPUP | WS_BORDER", WS_POPUP | WS_BORDER, 0, 0},
        {"WS_POPUP | WS_DLGFRAME", WS_POPUP | WS_DLGFRAME, 0, 0},
        {"WS_POPUP | WS_CAPTION", WS_POPUP | WS_CAPTION, 0, 0},
        {"WS_POPUP | WS_CAPTION | WS_SYSMENU", WS_POPUP | WS_CAPTION | WS_SYSMENU, 0, 0},
        {"WS_POPUP | WS_THICKFRAME", WS_POPUP | WS_THICKFRAME, 0, 0},
        {"WS_POPUP | WS_CAPTION | WS_THICKFRAME", WS_POPUP | WS_CAPTION | WS_THICKFRAME, 0, 0},
        {"WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX", WS_POPUP | WS_OVERLAPPEDWINDOW, 0, 0},
        {"WS_POPUP, WS_EX_DLGMODALFRAME", WS_POPUP, WS_EX_DLGMODALFRAME, 0},
        {"WS_POPUP, WS_EX_TOOLWINDOW", WS_POPUP, WS_EX_TOOLWINDOW, 0},
        {"WS_POPUP | WS_CAPTION, WS_EX_TOOLWINDOW", WS_POPUP | WS_CAPTION, WS_EX_TOOLWINDOW, 0},
        {"WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, WS_EX_TOOLWINDOW", WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, WS_EX_TOOLWINDOW, 0},
        {"WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW", WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW, 0},
        {"WS_CAPTION, WS_EX_TOOLWINDOW", WS_CAPTION, WS_EX_TOOLWINDOW, 0},
        {"WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW", WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW, 0},
        {"WS_POPUP | WS_CAPTION | WS_THICKFRAME, WS_EX_TOOLWINDOW", WS_POPUP | WS_CAPTION | WS_THICKFRAME, WS_EX_TOOLWINDOW, 0},
        {"WS_POPUP | WS_THICKFRAME, WS_EX_TOOLWINDOW", WS_POPUP | WS_THICKFRAME, WS_EX_TOOLWINDOW, 0},
        {"WS_POPUP | WS_THICKFRAME, WS_EX_CLIENTEDGE", WS_POPUP | WS_THICKFRAME, WS_EX_CLIENTEDGE, 0},
        {"WS_POPUP | WS_THICKFRAME | WS_BORDER", WS_POPUP | WS_THICKFRAME | WS_BORDER, 0, 0},
        {"WS_POPUP | WS_THICKFRAME | WS_DLGFRAME", WS_POPUP | WS_THICKFRAME | WS_DLGFRAME, 0, 0},
        {"WS_POPUP | WS_THICKFRAME | WS_SYSMENU", WS_POPUP | WS_THICKFRAME | WS_SYSMENU, 0, 0},
        {"WS_POPUP | WS_THICKFRAME | WS_VSCROLL | WS_HSCROLL", WS_POPUP | WS_THICKFRAME | WS_VSCROLL | WS_HSCROLL, 0, 0},
        {"WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE", WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE, 0},
        {"WS_POPUP, WS_EX_CLIENTEDGE", WS_POPUP, WS_EX_CLIENTEDGE, 0},
        {"WS_POPUP, WS_EX_WINDOWEDGE", WS_POPUP, WS_EX_WINDOWEDGE, 0},
        {"WS_POPUP, WS_EX_STATICEDGE", WS_POPUP, WS_EX_STATICEDGE, 0},
        {"WS_CHILD", WS_CHILD, 0, 0},
        {"WS_CHILD | WS_BORDER", WS_CHILD | WS_BORDER, 0, 0},
        {"WS_CHILD | WS_DLGFRAME", WS_CHILD | WS_DLGFRAME, 0, 0},
        {"WS_CHILD | WS_CAPTION", WS_CHILD | WS_CAPTION, 0, 0},
        {"WS_CHILD | WS_CAPTION | WS_SYSMENU", WS_CHILD | WS_CAPTION | WS_SYSMENU, 0, 0},
        {"WS_CHILD | WS_THICKFRAME", WS_CHILD | WS_THICKFRAME, 0, 0},
        {"WS_CHILD | WS_CAPTION | WS_THICKFRAME", WS_CHILD | WS_CAPTION | WS_THICKFRAME, 0, 0},
        {"WS_CHILD | WS_OVERLAPPEDWINDOW", WS_CHILD | WS_OVERLAPPEDWINDOW, 0, 0},
        {"WS_CHILD | WS_CAPTION, WS_EX_TOOLWINDOW", WS_CHILD | WS_CAPTION, WS_EX_TOOLWINDOW, 0},
    };
    printf(" by style, the procedure DefWindowProc's:\n");
    mode = 0;
    for (int i = 0; i < (int)(sizeof cases / sizeof *cases); i++)
        one(cases[i].name, cases[i].style, cases[i].ex, cases[i].menu, 0);
    printf(" the messages:\n");
    static const DWORD loud[] = {WS_OVERLAPPEDWINDOW, WS_POPUP, WS_POPUP | WS_THICKFRAME, WS_POPUP | WS_CAPTION, WS_CHILD | WS_THICKFRAME, WS_CHILD | WS_CAPTION, WS_CHILD};
    static const char *loud_names[] = {"WS_OVERLAPPEDWINDOW", "WS_POPUP", "WS_POPUP | WS_THICKFRAME", "WS_POPUP | WS_CAPTION", "WS_CHILD | WS_THICKFRAME", "WS_CHILD | WS_CAPTION", "WS_CHILD"};
    for (mode = 0; mode <= 7; mode++) {
        printf(" mode %d (%s):\n", mode,
               mode == 0   ? "DefWindowProc's"
               : mode == 1 ? "WM_GETMINMAXINFO: ptMinTrackSize 20 x 20"
               : mode == 2 ? "WM_GETMINMAXINFO: ptMinTrackSize 300 x 250"
               : mode == 3 ? "WM_WINDOWPOSCHANGING answered without DefWindowProc"
               : mode == 4 ? "WM_GETMINMAXINFO: ptMaxTrackSize 150 x 120"
               : mode == 5 ? "WM_GETMINMAXINFO answered without DefWindowProc"
               : mode == 6 ? "WM_GETMINMAXINFO: ptMinTrackSize 500 x 400, ptMaxTrackSize 150 x 120"
                           : "WM_GETMINMAXINFO: ptMinTrackSize 5 x 5");
        /* (The messages of every one with DefWindowProc's; of two with the others.) */
        for (int i = 0; i < (int)(sizeof loud / sizeof *loud); i++)
            one(loud_names[i], loud[i], 0, 0, mode == 0 || i == 0 || i == 2);
    }
    printf(" a tool window's messages:\n");
    mode = 0;
    one("WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW", WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW, 0, 1);
    mode = 7;
    one("WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW", WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW, 0, 0);
    printf(" made 30000 x 30000:\n");
    static const int big_modes[] = {0, 4, 3};
    static const DWORD big_styles[] = {WS_OVERLAPPEDWINDOW, WS_POPUP | WS_THICKFRAME, WS_CHILD | WS_THICKFRAME, WS_POPUP};
    for (int m = 0; m < 3; m++)
        for (int i = 0; i < 4; i++) {
            mode = big_modes[m];
            compact = 1;
            HWND w = CreateWindowExW(0, L"Track", L"t", big_styles[i], 50, 50, 30000, 30000, big_styles[i] & WS_CHILD ? parent_window : 0, 0, GetModuleHandleW(0), 0);
            printf("  style %08lx, mode %d:\n", (unsigned long)big_styles[i], mode);
            size_of("made 30000 x 30000", w);
            DestroyWindow(w);
        }
    mode = 0;
    mode = 0;
    DestroyWindow(parent_window);
}

/* ── MenuItemFromPoint over a popup ───────────────────────────────────── */

static HMENU the_popup, the_sub, the_bar, other_popup;
static int asked;

static void runs(const char *what, HWND hwnd, HMENU menu, RECT area, int horizontal, int at) {
    int from = horizontal ? area.left - 5 : area.top - 5, to = horizontal ? area.right + 5 : area.bottom + 5;
    int start = from, last = -100;
    printf("   %s along %s = %d:", what, horizontal ? "y" : "x", at);
    for (int i = from; i <= to; i++) {
        int hit = -100;
        if (i < to) {
            POINT p;
            p.x = horizontal ? i : at;
            p.y = horizontal ? at : i;
            hit = MenuItemFromPoint(hwnd, menu, p);
        }
        if (hit != last) {
            if (last != -100)
                printf(" %d..%d=%d", start, i, last);
            last = hit;
            start = i;
        }
    }
    printf("\n");
}

static LRESULT CALLBACK popup_owner(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_ENTERIDLE && wp == MSGF_MENU && !asked) {
        asked = 1;
        HWND pw = (HWND)lp;
        RECT wr;
        GetWindowRect(pw, &wr);
        printf("  the popup's window %ld %ld %ld %ld; items", wr.left, wr.top, wr.right, wr.bottom);
        int n = GetMenuItemCount(the_popup);
        RECT rows[8];
        for (int i = 0; i < n && i < 8; i++) {
            SetRectEmpty(&rows[i]);
            BOOL ok = GetMenuItemRect(hwnd, the_popup, i, &rows[i]);
            printf(" %d: %ld %ld %ld %ld%s", i, rows[i].left, rows[i].top, rows[i].right, rows[i].bottom, ok ? "" : " (failed)");
        }
        printf("\n");
        int mid = (wr.left + wr.right) / 2;
        runs("MenuItemFromPoint(owner, popup)", hwnd, the_popup, wr, 0, mid);
        runs("MenuItemFromPoint(owner, popup)", hwnd, the_popup, wr, 0, wr.left);
        runs("MenuItemFromPoint(owner, popup)", hwnd, the_popup, wr, 0, wr.left + 1);
        runs("MenuItemFromPoint(owner, popup)", hwnd, the_popup, wr, 0, wr.left + 3);
        runs("MenuItemFromPoint(owner, popup)", hwnd, the_popup, wr, 0, wr.right - 1);
        runs("MenuItemFromPoint(owner, popup)", hwnd, the_popup, wr, 0, wr.right - 4);
        for (int i = 0; i < n && i < 8; i++)
            runs("MenuItemFromPoint(owner, popup)", hwnd, the_popup, wr, 1, (rows[i].top + rows[i].bottom) / 2);
        runs("MenuItemFromPoint(0, popup)", 0, the_popup, wr, 0, mid);
        runs("MenuItemFromPoint(0, popup)", 0, the_popup, wr, 1, (rows[0].top + rows[0].bottom) / 2);
        runs("MenuItemFromPoint(the popup's window, popup)", pw, the_popup, wr, 0, mid);
        runs("MenuItemFromPoint(the desktop, popup)", GetDesktopWindow(), the_popup, wr, 0, mid);
        runs("MenuItemFromPoint(owner, a submenu not open)", hwnd, the_sub, wr, 0, mid);
        runs("MenuItemFromPoint(owner, another popup menu, not open)", hwnd, other_popup, wr, 0, mid);
        runs("MenuItemFromPoint(owner, 0)", hwnd, 0, wr, 0, mid);
        runs("MenuItemFromPoint(owner, not a menu)", hwnd, (HMENU)(INT_PTR)0x12345, wr, 0, mid);
        RECT owner;
        GetWindowRect(hwnd, &owner);
        runs("MenuItemFromPoint(owner, its bar) while the popup is open", hwnd, the_bar, owner, 1, owner.top + 40);
        runs("MenuItemFromPoint(owner, popup) over the owner's bar", hwnd, the_popup, owner, 1, owner.top + 40);
        EndMenu();
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void popup_items(void) {
    printf("MenuItemFromPoint over a popup menu (#922): TrackPopupMenu at 300,300 of One, a separator, Two\\tCtrl+T, Three (grayed), More (a submenu), owned by a WS_OVERLAPPEDWINDOW window at 100,100 200 x 200 with a bar of File Edit\n");
    the_bar = CreateMenu();
    AppendMenuW(the_bar, MF_STRING, 10, L"File");
    AppendMenuW(the_bar, MF_STRING, 11, L"Edit");
    HWND owner = CreateWindowExW(0, L"PopupOwner", L"owner", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 200, 200, 0, the_bar, GetModuleHandleW(0), 0);
    SetForegroundWindow(owner);
    the_popup = CreatePopupMenu();
    the_sub = CreatePopupMenu();
    other_popup = CreatePopupMenu();
    AppendMenuW(the_sub, MF_STRING, 20, L"Sub one");
    AppendMenuW(other_popup, MF_STRING, 30, L"Other");
    AppendMenuW(the_popup, MF_STRING, 1, L"One");
    AppendMenuW(the_popup, MF_SEPARATOR, 0, 0);
    AppendMenuW(the_popup, MF_STRING, 2, L"Two\tCtrl+T");
    AppendMenuW(the_popup, MF_STRING | MF_GRAYED, 3, L"Three");
    AppendMenuW(the_popup, MF_POPUP, (UINT_PTR)the_sub, L"More");
    RECT owner_rect;
    GetWindowRect(owner, &owner_rect);
    printf("  before it opens:\n");
    runs("MenuItemFromPoint(owner, popup)", owner, the_popup, owner_rect, 1, 310);
    runs("MenuItemFromPoint(0, popup)", 0, the_popup, owner_rect, 1, 310);
    runs("MenuItemFromPoint(owner, its bar)", owner, the_bar, owner_rect, 1, owner_rect.top + 40);
    runs("MenuItemFromPoint(0, the bar)", 0, the_bar, owner_rect, 1, owner_rect.top + 40);
    runs("MenuItemFromPoint(the desktop, the bar)", GetDesktopWindow(), the_bar, owner_rect, 1, owner_rect.top + 40);
    runs("MenuItemFromPoint(owner, 0)", owner, 0, owner_rect, 1, owner_rect.top + 40);
    runs("MenuItemFromPoint(owner, its bar)", owner, the_bar, owner_rect, 0, owner_rect.left + 20);
    printf("  open:\n");
    asked = 0;
    int cmd = TrackPopupMenu(the_popup, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN | TPM_NOANIMATION, 300, 300, 0, owner, 0);
    printf("  TrackPopupMenu gave %d%s\n", cmd, asked ? "" : " (WM_ENTERIDLE never came)");
    printf("  closed again:\n");
    runs("MenuItemFromPoint(owner, popup)", owner, the_popup, owner_rect, 1, 310);
    DestroyWindow(owner);
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(120000);
    printf("(stopped by the watchdog after 120 s)\n");
    ExitProcess(3);
}

int main(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = inst;
    wc.lpszClassName = L"Plain";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    wc.lpfnWndProc = track_proc;
    wc.lpszClassName = L"Track";
    RegisterClassW(&wc);
    wc.lpfnWndProc = popup_owner;
    wc.lpszClassName = L"PopupOwner";
    RegisterClassW(&wc);
    SetWindowsHookExW(WH_CBT, cbt, 0, GetCurrentThreadId());
    printf("pointer size %d, screen %d x %d\n", (int)sizeof(void *), GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    track_sizes();
    popup_items();
    printf("done\n");
    return 0;
}
