/* WS_EX_LEFTSCROLLBAR (#1038): where a window's vertical scroll bar is
 * with it, alone and with WS_EX_LAYOUTRTL, WS_EX_RIGHT, WS_EX_RTLREADING
 * and WS_EX_CLIENTEDGE, for child windows of several styles and for a
 * top-level WS_OVERLAPPEDWINDOW: the window, where its client area starts
 * and its size, WM_NCCALCSIZE (wParam 0) of the window's rectangle,
 * GetScrollBarInfo's bars in window coordinates, WM_NCHITTEST at points
 * along the window's left and right columns, its bottom row and its two
 * bottom corners, and the screen's colour there. Then WS_EX_LEFTSCROLLBAR
 * given and taken with SetWindowLong and SWP_FRAMECHANGED, and an EDIT and
 * a LISTBOX with WS_VSCROLL in a WS_EX_LAYOUTRTL parent.
 *
 *   cl /nologo /W3 nc1038.c user32.lib gdi32.lib
 *
 * No manifest: comctl32 is not used. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

#ifndef WS_EX_LAYOUTRTL
#define WS_EX_LAYOUTRTL 0x00400000L
#endif

static HWND top;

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

static DWORD WINAPI watchdog(LPVOID unused) {
    (void)unused;
    Sleep(90000);
    printf("watchdog: out of time\n");
    ExitProcess(3);
}

static const char *colour(COLORREF c) {
    static char buf[4][16];
    static int n;
    char *b = buf[n++ & 3];
    if (c == GetSysColor(COLOR_WINDOW))
        strcpy(b, "window");
    else if (c == GetSysColor(COLOR_SCROLLBAR))
        strcpy(b, "scrollbar");
    else if (c == GetSysColor(COLOR_BTNFACE))
        strcpy(b, "face");
    else
        sprintf(b, "%06lx", (unsigned long)(((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff)));
    return b;
}

static const char *hit_name(LRESULT h) {
    static char b[4][16];
    static int n;
    char *s = b[n++ & 3];
    switch (h) {
    case HTCLIENT: return "CLIENT";
    case HTVSCROLL: return "VSCROLL";
    case HTHSCROLL: return "HSCROLL";
    case HTBORDER: return "BORDER";
    case HTLEFT: return "LEFT";
    case HTRIGHT: return "RIGHT";
    case HTBOTTOM: return "BOTTOM";
    case HTBOTTOMLEFT: return "BOTTOMLEFT";
    case HTBOTTOMRIGHT: return "BOTTOMRIGHT";
    case HTSIZE: return "SIZE";
    case HTCAPTION: return "CAPTION";
    case HTNOWHERE: return "NOWHERE";
    default: sprintf(s, "%ld", (long)h); return s;
    }
}

/* Everything said of window `w`, its points in window coordinates
 * (from the window's screen left, whatever its layout). */
static void report(HWND w) {
    RECT wr, cr, calc;
    GetWindowRect(w, &wr);
    GetClientRect(w, &cr);
    POINT o = {0, 0};
    ClientToScreen(w, &o);
    calc = wr;
    OffsetRect(&calc, -wr.left, -wr.top);
    DefWindowProcW(w, WM_NCCALCSIZE, 0, (LPARAM)&calc);
    int W = wr.right - wr.left, H = wr.bottom - wr.top;
    printf("    style %08lx ex %08lx window %d x %d; client %ld x %ld, ClientToScreen(0,0) at %ld,%ld; WM_NCCALCSIZE %ld %ld %ld %ld\n",
           (unsigned long)GetWindowLongW(w, GWL_STYLE), (unsigned long)GetWindowLongW(w, GWL_EXSTYLE), W, H, cr.right, cr.bottom,
           o.x - wr.left, o.y - wr.top, calc.left, calc.top, calc.right, calc.bottom);
    LONG ids[2] = {OBJID_VSCROLL, OBJID_HSCROLL};
    for (int i = 0; i < 2; i++) {
        SCROLLBARINFO sbi;
        memset(&sbi, 0, sizeof sbi);
        sbi.cbSize = sizeof sbi;
        BOOL ok = GetScrollBarInfo(w, ids[i], &sbi);
        printf("    %s: %d bar %ld %ld %ld %ld state %lx\n", i ? "OBJID_HSCROLL" : "OBJID_VSCROLL", ok, sbi.rcScrollBar.left - wr.left, sbi.rcScrollBar.top - wr.top,
               sbi.rcScrollBar.right - wr.left, sbi.rcScrollBar.bottom - wr.top, (unsigned long)sbi.rgstate[0]);
    }
    /* Points: x at 1, 4, 9, 20, W/2, W-21, W-10, W-5, W-2; y at H/3; then
     * the bottom row's middle and the corners 9 in. */
    int xs[] = {1, 4, 9, 20, W / 2, W - 21, W - 10, W - 5, W - 2};
    HDC screen = GetDC(0);
    printf("    across at y %d:", H / 3);
    for (int i = 0; i < 9; i++) {
        LRESULT h = SendMessageW(w, WM_NCHITTEST, 0, MAKELPARAM(wr.left + xs[i], wr.top + H / 3));
        printf(" %d %s %s;", xs[i], hit_name(h), colour(GetPixel(screen, wr.left + xs[i], wr.top + H / 3)));
    }
    printf("\n    bottom:");
    int pts[3][2] = {{W / 2, H - 9}, {9, H - 9}, {W - 9, H - 9}};
    for (int i = 0; i < 3; i++) {
        LRESULT h = SendMessageW(w, WM_NCHITTEST, 0, MAKELPARAM(wr.left + pts[i][0], wr.top + pts[i][1]));
        printf(" %d,%d %s %s;", pts[i][0], pts[i][1], hit_name(h), colour(GetPixel(screen, wr.left + pts[i][0], wr.top + pts[i][1])));
    }
    printf("\n");
    ReleaseDC(0, screen);
}

static void ranges(HWND w) {
    SCROLLINFO si = {sizeof si, SIF_ALL, 0, 100, 20, 0, 0};
    SetScrollInfo(w, SB_VERT, &si, TRUE);
    SetScrollInfo(w, SB_HORZ, &si, TRUE);
}

static void child_case(const char *what, DWORD style, DWORD ex) {
    HWND w = CreateWindowExW(ex, L"Nc1038", L"x", WS_CHILD | WS_VISIBLE | style, 20, 20, 200, 120, top, 0, 0, 0);
    ranges(w);
    spin(60);
    printf("  child, %s:\n", what);
    report(w);
    DestroyWindow(w);
}

static void top_case(const char *what, DWORD style, DWORD ex) {
    HWND w = CreateWindowExW(ex, L"Nc1038", L"x", WS_OVERLAPPEDWINDOW | WS_VISIBLE | style, 600, 100, 300, 200, 0, 0, 0, 0);
    ranges(w);
    spin(100);
    printf("  top level, %s:\n", what);
    report(w);
    DestroyWindow(w);
}

int main(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Nc1038";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    OSVERSIONINFOW v = {sizeof v};
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    printf("nc1038: Windows %lu.%lu.%lu; SM_CXVSCROLL %d SM_CYHSCROLL %d SM_CXEDGE %d SM_CXFRAME %d\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber,
           GetSystemMetrics(SM_CXVSCROLL), GetSystemMetrics(SM_CYHSCROLL), GetSystemMetrics(SM_CXEDGE), GetSystemMetrics(SM_CXFRAME));
    top = CreateWindowExW(0, L"Nc1038", L"nc1038", WS_POPUP | WS_VISIBLE, 0, 0, 500, 400, 0, 0, 0, 0);
    spin(100);

    static const struct { const char *name; DWORD ex; } exs[] = {
        {"ex 0", 0},
        {"WS_EX_LEFTSCROLLBAR", WS_EX_LEFTSCROLLBAR},
        {"WS_EX_LAYOUTRTL", WS_EX_LAYOUTRTL},
        {"WS_EX_LAYOUTRTL | WS_EX_LEFTSCROLLBAR", WS_EX_LAYOUTRTL | WS_EX_LEFTSCROLLBAR},
        {"WS_EX_RIGHT | WS_EX_LEFTSCROLLBAR", WS_EX_RIGHT | WS_EX_LEFTSCROLLBAR},
        {"WS_EX_RTLREADING | WS_EX_LEFTSCROLLBAR", WS_EX_RTLREADING | WS_EX_LEFTSCROLLBAR},
        {"WS_EX_CLIENTEDGE | WS_EX_LEFTSCROLLBAR", WS_EX_CLIENTEDGE | WS_EX_LEFTSCROLLBAR},
        {"WS_EX_LAYOUTRTL | WS_EX_CLIENTEDGE | WS_EX_LEFTSCROLLBAR", WS_EX_LAYOUTRTL | WS_EX_CLIENTEDGE | WS_EX_LEFTSCROLLBAR},
    };
    static const struct { const char *name; DWORD style; } styles[] = {
        {"WS_VSCROLL", WS_VSCROLL},
        {"WS_VSCROLL | WS_HSCROLL", WS_VSCROLL | WS_HSCROLL},
        {"WS_VSCROLL | WS_HSCROLL | WS_THICKFRAME", WS_VSCROLL | WS_HSCROLL | WS_THICKFRAME},
        {"WS_VSCROLL | WS_BORDER", WS_VSCROLL | WS_BORDER},
    };
    char name[200];
    printf("children (200 x 120 in a popup)\n");
    for (int s = 0; s < 4; s++)
        for (int e = 0; e < 8; e++) {
            sprintf(name, "%s, %s", styles[s].name, exs[e].name);
            child_case(name, styles[s].style, exs[e].ex);
        }
    printf("top level (WS_OVERLAPPEDWINDOW 300 x 200)\n");
    for (int e = 0; e < 4; e++) {
        sprintf(name, "WS_VSCROLL | WS_HSCROLL, %s", exs[e].name);
        top_case(name, WS_VSCROLL | WS_HSCROLL, exs[e].ex);
    }

    printf("toggled\n");
    {
        HWND w = CreateWindowExW(0, L"Nc1038", L"x", WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_HSCROLL, 20, 20, 200, 120, top, 0, 0, 0);
        ranges(w);
        spin(50);
        printf("  as made:\n");
        report(w);
        SetWindowLongW(w, GWL_EXSTYLE, GetWindowLongW(w, GWL_EXSTYLE) | WS_EX_LEFTSCROLLBAR);
        spin(50);
        printf("  WS_EX_LEFTSCROLLBAR by SetWindowLong, no SWP_FRAMECHANGED:\n");
        report(w);
        SetWindowPos(w, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
        spin(50);
        printf("  then SWP_FRAMECHANGED:\n");
        report(w);
        SetWindowLongW(w, GWL_EXSTYLE, GetWindowLongW(w, GWL_EXSTYLE) & ~WS_EX_LEFTSCROLLBAR);
        SetWindowPos(w, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
        spin(50);
        printf("  taken away, SWP_FRAMECHANGED:\n");
        report(w);
        DestroyWindow(w);
    }

    printf("controls in a WS_EX_LAYOUTRTL parent\n");
    {
        HWND rtl = CreateWindowExW(WS_EX_LAYOUTRTL, L"Nc1038", L"rtl", WS_POPUP | WS_VISIBLE, 0, 0, 500, 400, 0, 0, 0, 0);
        HWND edit = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng\r\nh\r\ni\r\nj", WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE, 20, 20, 200, 80, rtl, 0, 0, 0);
        HWND list = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_BORDER, 20, 150, 200, 80, rtl, 0, 0, 0);
        for (int i = 0; i < 20; i++)
            SendMessageW(list, LB_ADDSTRING, 0, (LPARAM)L"item");
        spin(100);
        printf("  EDIT, WS_EX_CLIENTEDGE, WS_VSCROLL | ES_MULTILINE:\n");
        report(edit);
        printf("  LISTBOX, WS_VSCROLL | WS_BORDER, 20 items:\n");
        report(list);
        DestroyWindow(rtl);
    }
    printf("done\n");
    return 0;
}
