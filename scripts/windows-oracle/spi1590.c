/* spi1590: what follows the work area (SPI_SETWORKAREA, an app bar's
 * SHAppBarMessage) and the fonts of SPI_SETNONCLIENTMETRICS (#1590,
 * #1540, #1580).
 *
 * spi1590.exe wa: the metrics, GetMonitorInfo, WM_GETMINMAXINFO, a
 *   CW_USEDEFAULT window, a maximised window and popup menus (tracked,
 *   their submenus, a menu bar's) before and after SPI_SETWORKAREA.
 * spi1590.exe appbar: SHAppBarMessage's answers, the work area and the
 *   messages windows get as app bars come, move and go.
 * spi1590.exe fonts: the heights, SM_CXMIN, SM_CXMENUCHECK and
 *   SM_CXSMICON for the caption, small caption and menu fonts of
 *   Segoe UI, Tahoma, Arial, Courier New and Times New Roman.
 * spi1590.exe display: the work area across a display mode change.
 *
 * The runner's work area, metrics and display mode are set back at the
 * end (and on a crash); every SET is fWinIni 0.
 *
 * cl /nologo /W3 /MT spi1590.c user32.lib gdi32.lib shell32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <shellapi.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

static RECT orig_work;
static NONCLIENTMETRICSW orig_ncm;
static BOOL have_orig;
static HWND bars[2];
static BOOL bar_on[2];
static BOOL mode_changed;
static char log_buf[16384];

static void restore(void)
{
    for (int i = 0; i < 2; i++)
        if (bar_on[i]) {
            APPBARDATA d;
            memset(&d, 0, sizeof d);
            d.cbSize = sizeof d;
            d.hWnd = bars[i];
            SHAppBarMessage(ABM_REMOVE, &d);
            bar_on[i] = FALSE;
        }
    if (mode_changed) {
        ChangeDisplaySettingsW(NULL, 0);
        mode_changed = FALSE;
    }
    if (have_orig) {
        SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof orig_ncm, &orig_ncm, 0);
        SystemParametersInfoW(SPI_SETWORKAREA, 0, &orig_work, 0);
    }
}

static LONG WINAPI crashed(EXCEPTION_POINTERS *e)
{
    printf("crashed %08lx\n", e->ExceptionRecord->ExceptionCode);
    fflush(stdout);
    restore();
    return EXCEPTION_EXECUTE_HANDLER;
}

static void note(const char *fmt, ...)
{
    va_list ap;
    size_t n = strlen(log_buf);
    if (n > sizeof log_buf - 300)
        return;
    va_start(ap, fmt);
    vsnprintf(log_buf + n, sizeof log_buf - n, fmt, ap);
    va_end(ap);
}

static void flush_log(const char *tag)
{
    printf("  %s msgs:%s\n", tag, log_buf);
    log_buf[0] = 0;
    fflush(stdout);
}

static void pump(DWORD ms)
{
    DWORD end = GetTickCount() + ms;
    for (;;) {
        MSG m;
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        DWORD now = GetTickCount();
        if ((int)(end - now) <= 0)
            break;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
    }
}

static void metrics(const char *tag)
{
    RECT w;
    MONITORINFO mi;
    POINT origin = {0, 0};
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &w, 0);
    memset(&mi, 0, sizeof mi);
    mi.cbSize = sizeof mi;
    GetMonitorInfoW(MonitorFromPoint(origin, MONITOR_DEFAULTTOPRIMARY), &mi);
    printf("  %s work=%ld %ld %ld %ld monitor=%ld %ld %ld %ld rcwork=%ld %ld %ld %ld sm 0=%d 1=%d 16=%d 17=%d 59=%d 60=%d 61=%d 62=%d 4=%d 32=%d 92=%d\n", tag,
           w.left, w.top, w.right, w.bottom, mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right, mi.rcMonitor.bottom,
           mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom, GetSystemMetrics(0), GetSystemMetrics(1),
           GetSystemMetrics(16), GetSystemMetrics(17), GetSystemMetrics(59), GetSystemMetrics(60), GetSystemMetrics(61),
           GetSystemMetrics(62), GetSystemMetrics(4), GetSystemMetrics(32), GetSystemMetrics(92));
    fflush(stdout);
}

static BOOL set_work(const char *tag, int l, int t, int r, int b)
{
    RECT w = {l, t, r, b};
    BOOL ok = SystemParametersInfoW(SPI_SETWORKAREA, 0, &w, 0);
    printf("== %s set %d %d %d %d r=%d err=%lu\n", tag, l, t, r, b, ok, ok ? 0 : GetLastError());
    return ok;
}

static void print_rect(const char *tag, HWND h)
{
    RECT r;
    GetWindowRect(h, &r);
    printf("  %s rect=%ld,%ld %ldx%ld zoomed=%d\n", tag, r.left, r.top, r.right - r.left, r.bottom - r.top, IsZoomed(h));
}

static const char *who(HWND h);

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM wp, LPARAM lp)
{
    switch (m) {
    case WM_GETMINMAXINFO: {
        MINMAXINFO *mm = (MINMAXINFO *)lp;
        note(" %s:MINMAX(max %ld,%ld %ldx%ld track %ldx%ld..%ldx%ld)", who(h), mm->ptMaxPosition.x, mm->ptMaxPosition.y,
             mm->ptMaxSize.x, mm->ptMaxSize.y, mm->ptMinTrackSize.x, mm->ptMinTrackSize.y, mm->ptMaxTrackSize.x, mm->ptMaxTrackSize.y);
        break;
    }
    case WM_SETTINGCHANGE:
        if (lp && !IsBadStringPtrW((LPCWSTR)lp, 64))
            note(" %s:SETTINGCHANGE(%#llx \"%ls\")", who(h), (unsigned long long)wp, (LPCWSTR)lp);
        else
            note(" %s:SETTINGCHANGE(%#llx %#llx)", who(h), (unsigned long long)wp, (unsigned long long)lp);
        break;
    case WM_DISPLAYCHANGE:
        note(" %s:DISPLAYCHANGE(%llu %ldx%ld)", who(h), (unsigned long long)wp, (long)LOWORD(lp), (long)HIWORD(lp));
        break;
    case WM_WINDOWPOSCHANGED: {
        WINDOWPOS *p = (WINDOWPOS *)lp;
        note(" %s:POSCHANGED(%d,%d %dx%d f=%#x)", who(h), p->x, p->y, p->cx, p->cy, p->flags);
        break;
    }
    case WM_APP:
        EndMenu();
        return 0;
    case WM_APP + 5:
        note(" %s:CALLBACK(%llu %#llx)", who(h), (unsigned long long)wp, (unsigned long long)lp);
        return 0;
    case WM_ENTERIDLE:
        return 0;
    }
    return DefWindowProcW(h, m, wp, lp);
}

static HWND named[8];
static const char *names[8];
static int nnamed;

static const char *who(HWND h)
{
    for (int i = 0; i < nnamed; i++)
        if (named[i] == h)
            return names[i];
    return "?";
}

static HWND make(const char *name, DWORD ex, DWORD style, int x, int y, int w, int h, HMENU menu)
{
    HWND hwnd = CreateWindowExW(ex, L"spi1590", L"spi1590", style, x, y, w, h, NULL, menu, GetModuleHandleW(NULL), NULL);
    named[nnamed] = hwnd;
    names[nnamed++] = name;
    return hwnd;
}

/* ---- wa: the work area and what follows it ---- */

static HWND owner;
static HMENU plain_menu, deep_menu;
static int key_ops;     /* 0: none, 1: down + right (a submenu), 2: Alt+F */

static BOOL CALLBACK list_menu(HWND h, LPARAM lp)
{
    WCHAR cls[16];
    (void)lp;
    if (GetClassNameW(h, cls, 16) && !wcscmp(cls, L"#32768") && IsWindowVisible(h)) {
        RECT r;
        GetWindowRect(h, &r);
        printf(" popup=%ld,%ld %ldx%ld", r.left, r.top, r.right - r.left, r.bottom - r.top);
    }
    return TRUE;
}

static void key(WORD vk, BOOL alt)
{
    INPUT k[4];
    int n = 0;
    memset(k, 0, sizeof k);
    if (alt) {
        k[n].type = INPUT_KEYBOARD;
        k[n++].ki.wVk = VK_MENU;
    }
    k[n].type = INPUT_KEYBOARD;
    k[n++].ki.wVk = vk;
    k[n].type = INPUT_KEYBOARD;
    k[n].ki.wVk = vk;
    k[n++].ki.dwFlags = KEYEVENTF_KEYUP;
    if (alt) {
        k[n].type = INPUT_KEYBOARD;
        k[n].ki.wVk = VK_MENU;
        k[n++].ki.dwFlags = KEYEVENTF_KEYUP;
    }
    SendInput(n, k, sizeof k[0]);
}

static DWORD WINAPI helper(void *unused)
{
    (void)unused;
    Sleep(300);
    if (key_ops == 1) {
        key(VK_DOWN, FALSE);
        Sleep(150);
        key(VK_RIGHT, FALSE);
        Sleep(400);
    } else if (key_ops == 2) {
        key('F', TRUE);
        Sleep(400);
        key(VK_RIGHT, FALSE);
        Sleep(400);
    }
    printf(" ->");
    EnumWindows(list_menu, 0);
    printf("\n");
    fflush(stdout);
    PostMessageW(owner, WM_APP, 0, 0);
    return 0;
}

static void track(const char *tag, HMENU menu, int x, int y, UINT flags, int keys)
{
    HANDLE t;
    key_ops = keys;
    SetForegroundWindow(owner);
    printf("  track %s at %d,%d flags=%#x", tag, x, y, flags);
    fflush(stdout);
    t = CreateThread(NULL, 0, helper, NULL, 0, NULL);
    TrackPopupMenu(menu, flags, x, y, 0, owner, NULL);
    WaitForSingleObject(t, 5000);
    CloseHandle(t);
    pump(100);
}

static void bar(const char *tag, int y)
{
    HANDLE t;
    HWND w, was = owner;
    HMENU m = CreateMenu();
    AppendMenuW(m, MF_POPUP, (UINT_PTR)plain_menu, L"&File");
    AppendMenuW(m, MF_POPUP, (UINT_PTR)deep_menu, L"&Edit");
    w = make("barw", 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, y, 400, 200, m);
    owner = w;
    SetForegroundWindow(w);
    pump(200);
    print_rect(tag, w);
    printf("  bar %s window at %d", tag, y);
    fflush(stdout);
    key_ops = 2;
    t = CreateThread(NULL, 0, helper, NULL, 0, NULL);
    for (int i = 0; i < 40 && WaitForSingleObject(t, 0) == WAIT_TIMEOUT; i++)
        pump(50);
    WaitForSingleObject(t, 5000);
    CloseHandle(t);
    pump(200);
    RemoveMenu(m, 1, MF_BYPOSITION);
    RemoveMenu(m, 0, MF_BYPOSITION);
    DestroyWindow(w);
    nnamed--;
    owner = was;
}

static void menus(const char *tag, int sw, int sh)
{
    printf("== menus %s\n", tag);
    track("plain mid", plain_menu, 100, 200, 0, 0);
    track("plain 400", plain_menu, 100, 400, 0, 0);
    track("plain 480", plain_menu, 100, 480, 0, 0);
    track("plain 560", plain_menu, 100, 560, 0, 0);
    track("plain 640", plain_menu, 100, 640, 0, 0);
    track("plain bottom", plain_menu, 100, sh - 10, 0, 0);
    track("plain right", plain_menu, sw - 30, 200, 0, 0);
    track("plain left of 200", plain_menu, 50, 200, 0, 0);
    track("plain top 20", plain_menu, 100, 20, 0, 0);
    track("plain bottomalign 100", plain_menu, 100, 100, TPM_BOTTOMALIGN, 0);
    track("plain bottomalign 230", plain_menu, 100, 230, TPM_BOTTOMALIGN, 0);
    track("plain rightalign 120", plain_menu, 120, 200, TPM_RIGHTALIGN, 0);
    track("deep 150", deep_menu, 100, 150, 0, 1);
    track("deep 300", deep_menu, 100, 300, 0, 1);
    track("deep right", deep_menu, sw - 200, 150, 0, 1);
    track("deep at 230 right", deep_menu, sw - 260, 230, 0, 1);
    bar("bar 150", 150);
    bar("bar 380", 380);
    bar("bar 500", 500);
}

static void wa_round(void)
{
    int sw = GetSystemMetrics(0), sh = GetSystemMetrics(1);
    HWND maxw, d1, d2;
    plain_menu = CreatePopupMenu();
    for (int i = 0; i < 8; i++) {
        WCHAR t[16];
        swprintf(t, 16, L"Item %d", i);
        AppendMenuW(plain_menu, MF_STRING, 100 + i, t);
    }
    deep_menu = CreatePopupMenu();
    {
        HMENU sub = CreatePopupMenu();
        for (int i = 0; i < 14; i++) {
            WCHAR t[16];
            swprintf(t, 16, L"Sub item %d", i);
            AppendMenuW(sub, MF_STRING, 200 + i, t);
        }
        AppendMenuW(deep_menu, MF_POPUP, (UINT_PTR)sub, L"&More");
        AppendMenuW(deep_menu, MF_STRING, 300, L"Other");
        AppendMenuW(deep_menu, MF_STRING, 301, L"Third");
    }
    owner = make("own", 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 300, 100, 300, 200, NULL);
    maxw = make("max", 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 50, 50, 300, 200, NULL);
    ShowWindow(maxw, SW_MAXIMIZE);
    pump(300);
    flush_log("made");
    metrics("pre");
    print_rect("pre max", maxw);
    d1 = make("d1", 0, WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, NULL);
    d2 = make("d2", 0, WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, 0, CW_USEDEFAULT, 0, NULL);
    print_rect("pre default", d1);
    print_rect("pre default2", d2);
    flush_log("pre made");
    DestroyWindow(d1);
    DestroyWindow(d2);
    nnamed -= 2;
    menus("pre", sw, sh);
    flush_log("pre menus");

    struct { const char *tag; int l, t, r, b; } areas[] = {
        {"low", 0, 0, sw, 500},
        {"inset", 200, 100, sw - 100, 600},
        {"half", 0, 0, sw / 2, sh},
    };
    for (int a = 0; a < 3; a++) {
        if (!set_work(areas[a].tag, areas[a].l, areas[a].t, areas[a].r, areas[a].b))
            continue;
        pump(300);
        flush_log("set");
        metrics("set");
        print_rect("set max", maxw);
        ShowWindow(maxw, SW_RESTORE);
        pump(100);
        ShowWindow(maxw, SW_MAXIMIZE);
        pump(200);
        print_rect("set remax", maxw);
        flush_log("set remax");
        d1 = make("d1", 0, WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, NULL);
        d2 = make("d2", 0, WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, 0, CW_USEDEFAULT, 0, NULL);
        print_rect("set default", d1);
        print_rect("set default2", d2);
        flush_log("set made");
        DestroyWindow(d1);
        DestroyWindow(d2);
        nnamed -= 2;
        menus(areas[a].tag, sw, sh);
        flush_log("set menus");
    }
    SystemParametersInfoW(SPI_SETWORKAREA, 0, &orig_work, 0);
    pump(200);
    metrics("back");
}

/* ---- appbar ---- */

static void appbar_state(const char *tag)
{
    APPBARDATA d;
    UINT_PTR r;
    memset(&d, 0, sizeof d);
    d.cbSize = sizeof d;
    r = SHAppBarMessage(ABM_GETTASKBARPOS, &d);
    printf("  %s taskbarpos r=%llu edge=%u rc=%ld %ld %ld %ld", tag, (unsigned long long)r, d.uEdge, d.rc.left, d.rc.top, d.rc.right, d.rc.bottom);
    memset(&d, 0, sizeof d);
    d.cbSize = sizeof d;
    r = SHAppBarMessage(ABM_GETSTATE, &d);
    printf(" state=%llu", (unsigned long long)r);
    for (UINT e = 0; e < 4; e++) {
        memset(&d, 0, sizeof d);
        d.cbSize = sizeof d;
        d.uEdge = e;
        r = SHAppBarMessage(ABM_GETAUTOHIDEBAR, &d);
        printf(" autohide%u=%llu", e, (unsigned long long)(r != 0));
    }
    printf("\n");
    metrics(tag);
}

static UINT_PTR abm(const char *tag, DWORD what, int i, UINT edge, int l, int t, int r_, int b, UINT cb)
{
    APPBARDATA d;
    UINT_PTR r;
    memset(&d, 0, sizeof d);
    d.cbSize = cb ? cb : sizeof d;
    d.hWnd = i >= 0 ? bars[i] : (i == -1 ? NULL : owner);
    d.uCallbackMessage = WM_APP + 5;
    d.uEdge = edge;
    d.rc.left = l;
    d.rc.top = t;
    d.rc.right = r_;
    d.rc.bottom = b;
    d.lParam = 1;
    SetLastError(0);
    r = SHAppBarMessage(what, &d);
    printf("  %s r=%llu err=%lu rc=%ld %ld %ld %ld edge=%u\n", tag, (unsigned long long)r, GetLastError(), d.rc.left, d.rc.top, d.rc.right, d.rc.bottom, d.uEdge);
    fflush(stdout);
    if (what == ABM_NEW && r && i >= 0)
        bar_on[i] = TRUE;
    if (what == ABM_REMOVE && i >= 0)
        bar_on[i] = FALSE;
    return r;
}

static void appbar_round(void)
{
    int sw = GetSystemMetrics(0), sh = GetSystemMetrics(1);
    HWND maxw;
    owner = make("plain", 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 300, 300, 300, 200, NULL);
    maxw = make("max", 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 50, 50, 300, 200, NULL);
    ShowWindow(maxw, SW_MAXIMIZE);
    bars[0] = make("bar0", WS_EX_TOOLWINDOW | WS_EX_TOPMOST, WS_POPUP | WS_VISIBLE | WS_BORDER, 0, 0, sw, 60, NULL);
    bars[1] = make("bar1", WS_EX_TOOLWINDOW | WS_EX_TOPMOST, WS_POPUP | WS_VISIBLE | WS_BORDER, 0, 100, 80, 300, NULL);
    pump(300);
    log_buf[0] = 0;
    appbar_state("start");
    print_rect("start max", maxw);
    printf("== unregistered\n");
    abm("querypos unregistered", ABM_QUERYPOS, 0, ABE_TOP, 0, 0, sw, 60, 0);
    abm("setpos unregistered", ABM_SETPOS, 0, ABE_TOP, 0, 0, sw, 60, 0);
    abm("remove unregistered", ABM_REMOVE, 0, 0, 0, 0, 0, 0, 0);
    abm("new null hwnd", ABM_NEW, -1, 0, 0, 0, 0, 0, 0);
    abm("new cb 8", ABM_NEW, 0, 0, 0, 0, 0, 0, 8);
    abm("activate unregistered", ABM_ACTIVATE, 0, 0, 0, 0, 0, 0, 0);
    abm("windowposchanged unregistered", ABM_WINDOWPOSCHANGED, 0, 0, 0, 0, 0, 0, 0);
    pump(300);
    flush_log("unregistered");
    printf("== new\n");
    abm("new", ABM_NEW, 0, 0, 0, 0, 0, 0, 0);
    abm("new again", ABM_NEW, 0, 0, 0, 0, 0, 0, 0);
    pump(300);
    flush_log("new");
    appbar_state("new");
    printf("== querypos\n");
    abm("querypos top", ABM_QUERYPOS, 0, ABE_TOP, 0, 0, sw, 60, 0);
    abm("querypos top inset", ABM_QUERYPOS, 0, ABE_TOP, 100, 20, 500, 80, 0);
    abm("querypos bottom", ABM_QUERYPOS, 0, ABE_BOTTOM, 0, sh - 60, sw, sh, 0);
    abm("querypos left", ABM_QUERYPOS, 0, ABE_LEFT, 0, 0, 80, sh, 0);
    abm("querypos right", ABM_QUERYPOS, 0, ABE_RIGHT, sw - 80, 0, sw, sh, 0);
    abm("querypos edge 7", ABM_QUERYPOS, 0, 7, 0, 0, sw, 60, 0);
    pump(300);
    flush_log("querypos");
    appbar_state("querypos");
    printf("== setpos top\n");
    abm("setpos top", ABM_SETPOS, 0, ABE_TOP, 0, 0, sw, 60, 0);
    pump(800);
    flush_log("setpos top");
    appbar_state("setpos top");
    print_rect("setpos top max", maxw);
    print_rect("setpos top bar0", bars[0]);
    printf("== second bar\n");
    abm("new 1", ABM_NEW, 1, 0, 0, 0, 0, 0, 0);
    abm("querypos 1 top", ABM_QUERYPOS, 1, ABE_TOP, 0, 0, sw, 40, 0);
    abm("querypos 1 left", ABM_QUERYPOS, 1, ABE_LEFT, 0, 0, 80, sh, 0);
    abm("setpos 1 left", ABM_SETPOS, 1, ABE_LEFT, 0, 0, 80, sh, 0);
    pump(800);
    flush_log("setpos 1 left");
    appbar_state("setpos 1 left");
    print_rect("setpos 1 left max", maxw);
    abm("querypos 0 top again", ABM_QUERYPOS, 0, ABE_TOP, 0, 0, sw, 60, 0);
    abm("activate 0", ABM_ACTIVATE, 0, 0, 0, 0, 0, 0, 0);
    abm("windowposchanged 0", ABM_WINDOWPOSCHANGED, 0, 0, 0, 0, 0, 0, 0);
    pump(500);
    flush_log("activate");
    abm("remove 1", ABM_REMOVE, 1, 0, 0, 0, 0, 0, 0);
    pump(800);
    flush_log("remove 1");
    appbar_state("remove 1");
    printf("== setpos 0 bottom\n");
    abm("setpos 0 bottom", ABM_SETPOS, 0, ABE_BOTTOM, 0, sh - 60, sw, sh, 0);
    pump(800);
    flush_log("setpos 0 bottom");
    appbar_state("setpos 0 bottom");
    printf("== setpos 0 right thin\n");
    abm("setpos 0 right", ABM_SETPOS, 0, ABE_RIGHT, sw - 50, 0, sw, sh, 0);
    pump(800);
    flush_log("setpos 0 right");
    appbar_state("setpos 0 right");
    printf("== work area set over a bar\n");
    set_work("over bar", 0, 0, sw, 600);
    pump(500);
    flush_log("work over bar");
    appbar_state("work over bar");
    printf("== remove\n");
    abm("remove 0", ABM_REMOVE, 0, 0, 0, 0, 0, 0, 0);
    pump(800);
    flush_log("remove 0");
    appbar_state("remove 0");
    print_rect("remove 0 max", maxw);
    abm("remove 0 again", ABM_REMOVE, 0, 0, 0, 0, 0, 0, 0);
    SystemParametersInfoW(SPI_SETWORKAREA, 0, &orig_work, 0);
    pump(500);
    flush_log("end");
    appbar_state("end");
}

/* ---- fonts ---- */

static void font_line(HDC dc, const LOGFONTW *lf, int widths)
{
    HFONT f = CreateFontIndirectW(lf);
    HGDIOBJ old = SelectObject(dc, f);
    TEXTMETRICW tm;
    SIZE dots;
    GetTextMetricsW(dc, &tm);
    GetTextExtentPoint32W(dc, L"...", 3, &dots);
    printf(" tm=h%ld,a%ld,il%ld,avg%ld,max%ld dots%ld", tm.tmHeight, tm.tmAscent, tm.tmInternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, dots.cx);
    if (widths) {
        INT w[95];
        GetCharWidth32W(dc, 32, 126, w);
        printf(" w=");
        for (int i = 0; i < 95; i++)
            printf("%d%s", w[i], i < 94 ? "," : "");
    }
    SelectObject(dc, old);
    DeleteObject(f);
}

static void sm_line(void)
{
    printf(" sm 4=%d 15=%d 28=%d 29=%d 30=%d 31=%d 49=%d 50=%d 51=%d 52=%d 53=%d 54=%d 55=%d 71=%d 72=%d 11=%d 12=%d 32=%d 92=%d",
           GetSystemMetrics(4), GetSystemMetrics(15), GetSystemMetrics(28), GetSystemMetrics(29), GetSystemMetrics(30),
           GetSystemMetrics(31), GetSystemMetrics(49), GetSystemMetrics(50), GetSystemMetrics(51), GetSystemMetrics(52),
           GetSystemMetrics(53), GetSystemMetrics(54), GetSystemMetrics(55), GetSystemMetrics(71), GetSystemMetrics(72),
           GetSystemMetrics(11), GetSystemMetrics(12), GetSystemMetrics(32), GetSystemMetrics(92));
}

static void ncm_set(const char *tag, NONCLIENTMETRICSW *n, HDC dc, const LOGFONTW *measure, int widths)
{
    NONCLIENTMETRICSW g;
    BOOL ok = SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof *n, n, 0);
    memset(&g, 0, sizeof g);
    g.cbSize = sizeof g;
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof g, &g, 0);
    printf("%s r=%d ncm caption=%d x %d sm=%d x %d menu=%d x %d", tag, ok, g.iCaptionWidth, g.iCaptionHeight, g.iSmCaptionWidth,
           g.iSmCaptionHeight, g.iMenuWidth, g.iMenuHeight);
    sm_line();
    if (measure)
        font_line(dc, measure, widths);
    printf("\n");
    fflush(stdout);
}

static void fonts_round(void)
{
    static const WCHAR *faces[] = {L"Segoe UI", L"Tahoma", L"Arial", L"Courier New", L"Times New Roman"};
    static const int heights[] = {-9, -11, -12, -13, -15, -16, -20, -24, -32, 16};
    HDC dc = GetDC(NULL);
    NONCLIENTMETRICSW n;
    char tag[96];
    n = orig_ncm;
    ncm_set("== same", &n, dc, &orig_ncm.lfCaptionFont, 1);
    for (int f = 0; f < 5; f++)
        for (int h = 0; h < 10; h++)
            for (int bold = 0; bold < 2; bold++) {
                n = orig_ncm;
                wcscpy(n.lfCaptionFont.lfFaceName, faces[f]);
                n.lfCaptionFont.lfHeight = heights[h];
                n.lfCaptionFont.lfWeight = bold ? 700 : 400;
                snprintf(tag, sizeof tag, "== cap %ls %d %d", faces[f], heights[h], bold ? 700 : 400);
                ncm_set(tag, &n, dc, &n.lfCaptionFont, 1);
            }
    /* The caption font's term with another caption width and height. */
    for (int h = 0; h < 4; h++) {
        static const int cw[] = {20, 50, 36, 36}, ch[] = {22, 22, 40, 17};
        n = orig_ncm;
        n.iCaptionWidth = cw[h];
        n.iCaptionHeight = ch[h];
        n.lfCaptionFont.lfHeight = -16;
        snprintf(tag, sizeof tag, "== cap size %d x %d, Segoe UI -16", cw[h], ch[h]);
        ncm_set(tag, &n, dc, &n.lfCaptionFont, 0);
    }
    for (int f = 0; f < 5; f++)
        for (int h = 0; h < 10; h++) {
            n = orig_ncm;
            wcscpy(n.lfMenuFont.lfFaceName, faces[f]);
            n.lfMenuFont.lfHeight = heights[h];
            snprintf(tag, sizeof tag, "== menu %ls %d", faces[f], heights[h]);
            ncm_set(tag, &n, dc, &n.lfMenuFont, 0);
            n = orig_ncm;
            wcscpy(n.lfSmCaptionFont.lfFaceName, faces[f]);
            n.lfSmCaptionFont.lfHeight = heights[h];
            snprintf(tag, sizeof tag, "== small %ls %d", faces[f], heights[h]);
            ncm_set(tag, &n, dc, &n.lfSmCaptionFont, 0);
        }
    /* SM_CXSMICON: which height decides. */
    {
        static const int hs[] = {17, 18, 19, 20, 21, 22, 24, 26, 30, 40};
        for (int i = 0; i < 10; i++) {
            n = orig_ncm;
            n.iCaptionHeight = hs[i];
            snprintf(tag, sizeof tag, "== icon caption %d", hs[i]);
            ncm_set(tag, &n, dc, NULL, 0);
            n = orig_ncm;
            n.iSmCaptionHeight = hs[i];
            snprintf(tag, sizeof tag, "== icon small %d", hs[i]);
            ncm_set(tag, &n, dc, NULL, 0);
            n = orig_ncm;
            n.iMenuHeight = hs[i];
            snprintf(tag, sizeof tag, "== icon menu %d", hs[i]);
            ncm_set(tag, &n, dc, NULL, 0);
            n = orig_ncm;
            n.iCaptionHeight = n.iSmCaptionHeight = n.iMenuHeight = hs[i];
            snprintf(tag, sizeof tag, "== icon all %d", hs[i]);
            ncm_set(tag, &n, dc, NULL, 0);
        }
    }
    n = orig_ncm;
    ncm_set("== restored", &n, dc, NULL, 0);
    ReleaseDC(NULL, dc);
}

/* ---- display ---- */

static void display_round(void)
{
    DEVMODEW dm;
    LONG r;
    int sw = GetSystemMetrics(0), sh = GetSystemMetrics(1);
    owner = make("plain", 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 300, 200, NULL);
    pump(200);
    log_buf[0] = 0;
    metrics("start");
    set_work("display", 0, 0, sw, sh - 100);
    pump(300);
    flush_log("set");
    metrics("set");
    memset(&dm, 0, sizeof dm);
    dm.dmSize = sizeof dm;
    dm.dmPelsWidth = 800;
    dm.dmPelsHeight = 600;
    dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
    r = ChangeDisplaySettingsW(&dm, 0);
    printf("== change 800x600 r=%ld\n", r);
    mode_changed = r == DISP_CHANGE_SUCCESSFUL;
    pump(1500);
    flush_log("change");
    metrics("changed");
    r = ChangeDisplaySettingsW(NULL, 0);
    mode_changed = FALSE;
    printf("== back r=%ld\n", r);
    pump(1500);
    flush_log("back");
    metrics("back");
    SystemParametersInfoW(SPI_SETWORKAREA, 0, &orig_work, 0);
    pump(300);
    metrics("end");
}

int main(int argc, char **argv)
{
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"spi1590";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &orig_work, 0);
    orig_ncm.cbSize = sizeof orig_ncm;
    have_orig = SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof orig_ncm, &orig_ncm, 0);
    SetUnhandledExceptionFilter(crashed);
    printf("== spi1590 %s screen %d x %d work %ld %ld %ld %ld\n", argc > 1 ? argv[1] : "", GetSystemMetrics(0), GetSystemMetrics(1),
           orig_work.left, orig_work.top, orig_work.right, orig_work.bottom);
    fflush(stdout);
    if (argc > 1 && !strcmp(argv[1], "wa"))
        wa_round();
    else if (argc > 1 && !strcmp(argv[1], "appbar"))
        appbar_round();
    else if (argc > 1 && !strcmp(argv[1], "fonts"))
        fonts_round();
    else if (argc > 1 && !strcmp(argv[1], "display"))
        display_round();
    restore();
    printf("done\n");
    return 0;
}
