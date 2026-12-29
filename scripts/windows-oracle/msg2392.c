/* What Windows does where Wine's user32 conformance tests `msg` and `win`
 * stopped on OTW (#2392, #2393):
 *
 *   scrollctl   the scroll bar functions with SB_CTL (and SB_HORZ, for
 *               comparison) on a window that is no scroll bar and on a
 *               subclassed SCROLLBAR: the messages the window is sent,
 *               what each function answers and leaves in its outs when the
 *               window's procedure answers 0 or 77.
 *   hide        the active window hidden by SetWindowPos(SWP_HIDEWINDOW)
 *               with other flags, by DeferWindowPos and by ShowWindow, with
 *               and without another window on show, with an owner: which
 *               window is active, has the focus and is the foreground one
 *               right after, after the waiting messages, and when it is
 *               shown again; the messages both windows get.
 *   layered     SetLayeredWindowAttributes, GetLayeredWindowAttributes,
 *               UpdateLayeredWindow and UpdateLayeredWindowIndirect of a
 *               window without WS_EX_LAYERED, with it, given attributes,
 *               given a picture, and with the style cleared and set again:
 *               answers, last errors, and the WM_ERASEBKGND and WM_PAINT
 *               that follow.
 *   info        GetWindowInfo and the layered functions of what is no
 *               window.
 *   threads     DestroyWindow, DefWindowProc(WM_CLOSE), CallWindowProc and
 *               DispatchMessage of another thread's windows, and a WM_QUIT
 *               posted to one.
 *   shell       SetShellWindow, SetShellWindowEx and GetShellWindow on a
 *               desktop of the probe's own, and where it is in the Z order.
 *   timers      the ids SetTimer gives without a window, and an exception
 *               in a timer's procedure that DispatchMessage called.
 *
 * Each line is `section case: values`. Handles are printed as names.
 *
 * cl /nologo /W3 /MT msg2392.c   (x64 and x86); msg2392 SECTION
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")

#define UNTOUCHED 0x5a5a5a5a
#define MARK 0x1234

static HWND win_a, win_b;
static char trail[8192];
static LRESULT scroll_answer;
static int scroll_own;
static WNDPROC old_scroll;

static const char *name_of(HWND w)
{
    if (!w) return "none";
    if (w == win_a) return "A";
    if (w == win_b) return "B";
    return "other";
}

static void note(const char *text)
{
    if (strlen(trail) + strlen(text) + 2 < sizeof trail) { strcat(trail, " "); strcat(trail, text); }
}

static void note_message(HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    char t[120];
    switch (m) {
    case WM_WINDOWPOSCHANGING: case WM_WINDOWPOSCHANGED:
        sprintf(t, "%s:%04x[%08x]", name_of(w), m, ((WINDOWPOS *)lp)->flags); break;
    case WM_ACTIVATE:
        sprintf(t, "%s:%04x(%x,%s)", name_of(w), m, (unsigned)wp, name_of((HWND)lp)); break;
    case WM_SETFOCUS: case WM_KILLFOCUS:
        sprintf(t, "%s:%04x(%s)", name_of(w), m, name_of((HWND)wp)); break;
    case WM_NCACTIVATE: case WM_ACTIVATEAPP: case WM_SHOWWINDOW:
        sprintf(t, "%s:%04x(%x)", name_of(w), m, (unsigned)wp); break;
    default:
        return;
    }
    note(t);
}

static LRESULT CALLBACK plain_proc(HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    note_message(w, m, wp, lp);
    return DefWindowProcA(w, m, wp, lp);
}

static void pump(DWORD ms)
{
    DWORD start = GetTickCount();
    MSG m;
    do {
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) { TranslateMessage(&m); DispatchMessageA(&m); }
        Sleep(10);
    } while (GetTickCount() - start < ms);
}

static void register_class(const char *name, WNDPROC proc)
{
    WNDCLASSA c;
    memset(&c, 0, sizeof c);
    c.lpfnWndProc = proc;
    c.hInstance = GetModuleHandleA(NULL);
    c.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    c.hCursor = LoadCursorA(NULL, (LPCSTR)IDC_ARROW);
    c.lpszClassName = name;
    RegisterClassA(&c);
}

/* ---- scrollctl ---- */

static void scroll_note(UINT m, WPARAM wp, LPARAM lp)
{
    char t[160];
    if (m < 0x00E0 || m > 0x00EF) return;
    if (m == SBM_GETRANGE)
        sprintf(t, "%04x(outs %d %d)", m, wp != 0, lp != 0);
    else if (m == SBM_SETSCROLLINFO || m == SBM_GETSCROLLINFO) {
        SCROLLINFO *i = (SCROLLINFO *)lp;
        sprintf(t, "%04x(%x,size %u mask %x min %d max %d page %u pos %d)", m, (unsigned)wp, i->cbSize, i->fMask, i->nMin, i->nMax, i->nPage, i->nPos);
    } else
        sprintf(t, "%04x(%x,%x)", m, (unsigned)wp, (unsigned)lp);
    note(t);
}

static LRESULT CALLBACK scroll_proc(HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    scroll_note(m, wp, lp);
    if (scroll_own && m >= 0x00E0 && m <= 0x00EF) return scroll_answer;
    return old_scroll ? CallWindowProcA(old_scroll, w, m, wp, lp) : DefWindowProcA(w, m, wp, lp);
}

static void scroll_line(const char *what, const char *call, LONG_PTR ret, DWORD err)
{
    printf("scrollctl %s %s: ret %d err %lu sent%s\n", what, call, (int)ret, (unsigned long)err, trail[0] ? trail : " none");
}

static void scroll_calls(const char *what, HWND w, int bar)
{
    int low = UNTOUCHED, high = UNTOUCHED;
    LONG_PTR ret;
    SCROLLINFO i;
    char head[80];
    sprintf(head, "%s bar%d", what, bar);
#define START() (trail[0] = 0, SetLastError(MARK))
    START(); ret = SetScrollRange(w, bar, 3, 40, FALSE); scroll_line(head, "SetScrollRange(3,40,FALSE)", ret, GetLastError());
    START(); ret = SetScrollRange(w, bar, 3, 40, TRUE); scroll_line(head, "SetScrollRange(3,40,TRUE)", ret, GetLastError());
    START(); ret = SetScrollPos(w, bar, 9, TRUE); scroll_line(head, "SetScrollPos(9,TRUE)", ret, GetLastError());
    START(); ret = SetScrollPos(w, bar, 11, FALSE); scroll_line(head, "SetScrollPos(11,FALSE)", ret, GetLastError());
    START(); ret = GetScrollPos(w, bar); scroll_line(head, "GetScrollPos", ret, GetLastError());
    START(); ret = GetScrollRange(w, bar, &low, &high); scroll_line(head, "GetScrollRange", ret, GetLastError());
    printf("scrollctl %s GetScrollRange outs: %d %d\n", head, low, high);
    memset(&i, 0, sizeof i);
    i.cbSize = sizeof i; i.fMask = SIF_ALL; i.nMin = 1; i.nMax = 50; i.nPage = 5; i.nPos = 7;
    START(); ret = SetScrollInfo(w, bar, &i, TRUE); scroll_line(head, "SetScrollInfo(TRUE)", ret, GetLastError());
    i.nPos = 8;
    START(); ret = SetScrollInfo(w, bar, &i, FALSE); scroll_line(head, "SetScrollInfo(FALSE)", ret, GetLastError());
    memset(&i, 0x5a, sizeof i);
    i.cbSize = sizeof i; i.fMask = SIF_ALL;
    START(); ret = GetScrollInfo(w, bar, &i); scroll_line(head, "GetScrollInfo", ret, GetLastError());
    printf("scrollctl %s GetScrollInfo outs: %d %d %u %d %d\n", head, i.nMin, i.nMax, i.nPage, i.nPos, i.nTrackPos);
    START(); ret = EnableScrollBar(w, bar, ESB_DISABLE_BOTH); scroll_line(head, "EnableScrollBar(3)", ret, GetLastError());
    START(); ret = EnableScrollBar(w, bar, ESB_ENABLE_BOTH); scroll_line(head, "EnableScrollBar(0)", ret, GetLastError());
#undef START
}

static void scrollctl(void)
{
    HWND w, bar;
    register_class("msg2392_scroll", scroll_proc);
    old_scroll = NULL;
    w = CreateWindowExA(0, "msg2392_scroll", "", WS_OVERLAPPEDWINDOW, 10, 10, 300, 200, NULL, NULL, NULL, NULL);
    scroll_own = 0;
    scroll_calls("plain-default", w, SB_CTL);
    scroll_own = 1; scroll_answer = 77;
    scroll_calls("plain-answers77", w, SB_CTL);
    scroll_own = 1; scroll_answer = 0;
    scroll_calls("plain-answers0", w, SB_CTL);
    scroll_own = 0;
    DestroyWindow(w);
    w = CreateWindowExA(0, "msg2392_scroll", "", WS_OVERLAPPEDWINDOW, 10, 10, 300, 200, NULL, NULL, NULL, NULL);
    bar = CreateWindowExA(0, "SCROLLBAR", "", WS_CHILD | SBS_HORZ, 0, 0, 200, 20, w, (HMENU)5, NULL, NULL);
    old_scroll = (WNDPROC)SetWindowLongPtrA(bar, GWLP_WNDPROC, (LONG_PTR)scroll_proc);
    scroll_calls("scrollbar", bar, SB_CTL);
    scroll_own = 1; scroll_answer = 77;
    scroll_calls("scrollbar-answers77", bar, SB_CTL);
    scroll_own = 0;
    old_scroll = NULL;
    SetWindowLongPtrA(bar, GWLP_WNDPROC, (LONG_PTR)DefWindowProcA);
    DestroyWindow(w);
    scroll_calls("no-window", (HWND)(ULONG_PTR)0xdeadbe, SB_CTL);
}

/* ---- hide ---- */

static void state(const char *what, const char *step)
{
    printf("hide %s %s: active %s focus %s foreground %s visible %d%d\n", what, step, name_of(GetActiveWindow()), name_of(GetFocus()),
           name_of(GetForegroundWindow()), win_a ? IsWindowVisible(win_a) != 0 : 0, win_b ? IsWindowVisible(win_b) != 0 : 0);
}

enum { BY_POS, BY_DEFER, BY_SHOW };

static void hide_one(const char *what, int by, UINT flags, int other, int owned, DWORD style)
{
    BOOL ret;
    win_a = win_b = NULL;
    if (other) {
        win_b = CreateWindowExA(0, "msg2392_plain", "B", WS_OVERLAPPEDWINDOW, 300, 100, 200, 200, NULL, NULL, NULL, NULL);
        ShowWindow(win_b, SW_SHOW);
        pump(60);
    }
    win_a = CreateWindowExA(0, "msg2392_plain", "A", style, 100, 100, 200, 200, owned ? win_b : NULL, NULL, NULL, NULL);
    ShowWindow(win_a, SW_SHOW);
    SetForegroundWindow(win_a);
    pump(150);
    state(what, "before");
    trail[0] = 0;
    SetLastError(MARK);
    if (by == BY_POS)
        ret = SetWindowPos(win_a, 0, 0, 0, 0, 0, flags);
    else if (by == BY_DEFER) {
        HDWP d = BeginDeferWindowPos(1);
        d = DeferWindowPos(d, win_a, 0, 0, 0, 0, 0, flags);
        ret = EndDeferWindowPos(d);
    } else
        ret = ShowWindow(win_a, SW_HIDE) != 0;
    printf("hide %s call: ret %d messages%s\n", what, ret, trail[0] ? trail : " none");
    state(what, "after");
    trail[0] = 0;
    pump(150);
    printf("hide %s pumped: messages%s\n", what, trail[0] ? trail : " none");
    state(what, "pumped");
    trail[0] = 0;
    if (by == BY_SHOW)
        ShowWindow(win_a, SW_SHOW);
    else
        SetWindowPos(win_a, 0, 0, 0, 0, 0, (flags & ~SWP_HIDEWINDOW) | SWP_SHOWWINDOW);
    printf("hide %s shown again: messages%s\n", what, trail[0] ? trail : " none");
    state(what, "shown");
    if (by == BY_SHOW) ShowWindow(win_a, SW_HIDE);
    else SetWindowPos(win_a, 0, 0, 0, 0, 0, flags);
    trail[0] = 0;
    DestroyWindow(win_a);
    win_a = NULL;
    printf("hide %s destroyed hidden: messages%s\n", what, trail[0] ? trail : " none");
    state(what, "destroyed");
    if (win_b) DestroyWindow(win_b);
    win_b = NULL;
    pump(60);
}

static void hide(void)
{
    const UINT keep = SWP_NOMOVE | SWP_NOSIZE;
    const DWORD over = WS_OVERLAPPEDWINDOW;
    int other;
    register_class("msg2392_plain", plain_proc);
    for (other = 0; other < 2; other++) {
        char what[80];
#define CASE(text) (sprintf(what, "%s-%s", other ? "two" : "alone", text), what)
        hide_one(CASE("pos"), BY_POS, SWP_HIDEWINDOW | keep, other, 0, over);
        hide_one(CASE("pos-nozorder"), BY_POS, SWP_HIDEWINDOW | keep | SWP_NOZORDER, other, 0, over);
        hide_one(CASE("pos-noactivate"), BY_POS, SWP_HIDEWINDOW | keep | SWP_NOACTIVATE, other, 0, over);
        hide_one(CASE("pos-both"), BY_POS, SWP_HIDEWINDOW | keep | SWP_NOACTIVATE | SWP_NOZORDER, other, 0, over);
        hide_one(CASE("defer"), BY_DEFER, SWP_HIDEWINDOW | keep, other, 0, over);
        hide_one(CASE("defer-both"), BY_DEFER, SWP_HIDEWINDOW | keep | SWP_NOACTIVATE | SWP_NOZORDER, other, 0, over);
        hide_one(CASE("show"), BY_SHOW, 0, other, 0, over);
        hide_one(CASE("popup-pos"), BY_POS, SWP_HIDEWINDOW | keep, other, 0, WS_POPUP);
        hide_one(CASE("popup-pos-both"), BY_POS, SWP_HIDEWINDOW | keep | SWP_NOACTIVATE | SWP_NOZORDER, other, 0, WS_POPUP);
#undef CASE
    }
    hide_one("owned-pos", BY_POS, SWP_HIDEWINDOW | keep, 1, 1, WS_POPUP | WS_CAPTION);
    hide_one("owned-pos-nozorder", BY_POS, SWP_HIDEWINDOW | keep | SWP_NOZORDER, 1, 1, WS_POPUP | WS_CAPTION);
    hide_one("owned-pos-both", BY_POS, SWP_HIDEWINDOW | keep | SWP_NOACTIVATE | SWP_NOZORDER, 1, 1, WS_POPUP | WS_CAPTION);
    hide_one("owned-show", BY_SHOW, 0, 1, 1, WS_POPUP | WS_CAPTION);
}

/* ---- layered ---- */

static int erases, paints;

static LRESULT CALLBACK layered_proc(HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    if (m == WM_ERASEBKGND) erases++;
    if (m == WM_PAINT) paints++;
    return DefWindowProcA(w, m, wp, lp);
}

static HDC picture_dc;

static void glwa(const char *what, HWND w)
{
    COLORREF key = UNTOUCHED;
    BYTE alpha = 0x5a;
    DWORD flags = UNTOUCHED;
    BOOL ret;
    SetLastError(MARK);
    ret = GetLayeredWindowAttributes(w, &key, &alpha, &flags);
    printf("layered %s GLWA: ret %d err %lu key %08lx alpha %u flags %08lx\n", what, ret, (unsigned long)GetLastError(), (unsigned long)key, alpha, (unsigned long)flags);
}

static void after(const char *what, const char *call, HWND w, BOOL ret, DWORD err)
{
    pump(80);
    printf("layered %s %s: ret %d err %lu erases %d paints %d\n", what, call, ret, (unsigned long)err, erases, paints);
    erases = paints = 0;
    glwa(what, w);
}

static void slwa(const char *what, HWND w, COLORREF key, BYTE alpha, DWORD flags)
{
    char call[80];
    BOOL ret;
    sprintf(call, "SLWA(%lx,%u,%lx)", (unsigned long)key, alpha, (unsigned long)flags);
    SetLastError(MARK);
    ret = SetLayeredWindowAttributes(w, key, alpha, flags);
    after(what, call, w, ret, GetLastError());
}

static void ulw(const char *what, HWND w, int source, int cx, int cy, DWORD flags)
{
    char call[80];
    BOOL ret;
    SIZE size;
    POINT from = { 0, 0 };
    BLENDFUNCTION blend = { AC_SRC_OVER, 0, 255, 0 };
    size.cx = cx; size.cy = cy;
    sprintf(call, "ULW(%s,%dx%d,%lx)", source ? "dc" : "none", cx, cy, (unsigned long)flags);
    SetLastError(MARK);
    ret = UpdateLayeredWindow(w, 0, NULL, cx >= 0 ? &size : NULL, source ? picture_dc : NULL, source ? &from : NULL, 0, flags & ULW_ALPHA ? &blend : NULL, flags);
    after(what, call, w, ret, GetLastError());
}

static void ulwi(const char *what, HWND w, int short_by, int cx, int cy, DWORD flags)
{
    char call[80];
    BOOL ret;
    SIZE size;
    POINT from = { 0, 0 };
    UPDATELAYEREDWINDOWINFO info;
    size.cx = cx; size.cy = cy;
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info - short_by;
    info.psize = cx >= 0 ? &size : NULL;
    info.hdcSrc = picture_dc;
    info.pptSrc = &from;
    info.dwFlags = flags;
    sprintf(call, "ULWI(size-%d,%dx%d,%lx)", short_by, cx, cy, (unsigned long)flags);
    SetLastError(MARK);
    ret = UpdateLayeredWindowIndirect(w, &info);
    after(what, call, w, ret, GetLastError());
}

static void restyle(const char *what, HWND w, int on, const char *call)
{
    LONG style = GetWindowLongA(w, GWL_EXSTYLE);
    SetWindowLongA(w, GWL_EXSTYLE, on ? style | WS_EX_LAYERED : style & ~WS_EX_LAYERED);
    after(what, call, w, TRUE, 0);
}

static HWND layered_window(DWORD ex, int shown)
{
    HWND w = CreateWindowExA(ex, "msg2392_layered", "", WS_POPUP, 100, 100, 200, 160, NULL, NULL, NULL, NULL);
    if (shown) ShowWindow(w, SW_SHOWNOACTIVATE);
    pump(80);
    erases = paints = 0;
    return w;
}

static void layered(void)
{
    HWND w, child;
    HDC screen = GetDC(NULL);
    HBITMAP bitmap;
    register_class("msg2392_layered", layered_proc);
    picture_dc = CreateCompatibleDC(screen);
    bitmap = CreateCompatibleBitmap(screen, 400, 400);
    SelectObject(picture_dc, bitmap);

    w = layered_window(0, 1);
    glwa("plain", w);
    slwa("plain", w, 0, 128, LWA_ALPHA);
    ulw("plain", w, 1, 200, 160, ULW_OPAQUE);
    ulwi("plain", w, 0, 200, 160, ULW_OPAQUE);
    DestroyWindow(w);

    w = layered_window(WS_EX_LAYERED, 1);
    glwa("attributes", w);
    slwa("attributes", w, 0x123456, 44, 0);
    slwa("attributes", w, 0x123456, 44, LWA_ALPHA);
    slwa("attributes", w, 0x654321, 22, LWA_COLORKEY);
    slwa("attributes", w, 0x111111, 33, LWA_COLORKEY | LWA_ALPHA);
    slwa("attributes", w, 0x222222, 55, 0);
    slwa("attributes", w, 0x01222222, 55, LWA_COLORKEY);
    slwa("attributes", w, 0, 66, 4);
    slwa("attributes", w, 0, 66, 8 | LWA_ALPHA);
    ulw("attributes", w, 1, 200, 160, ULW_OPAQUE);
    ulw("attributes", w, 1, 200, 160, ULW_ALPHA);
    ulwi("attributes", w, 0, 200, 160, ULW_OPAQUE);
    restyle("attributes", w, 0, "clear");
    ulw("attributes-cleared", w, 1, 200, 160, ULW_OPAQUE);
    slwa("attributes-cleared", w, 0, 128, LWA_ALPHA);
    restyle("attributes-cleared", w, 1, "set");
    ulw("attributes-set-again", w, 1, 200, 160, ULW_OPAQUE);
    slwa("attributes-picture", w, 0, 255, LWA_ALPHA);
    ulw("attributes-picture-attributes", w, 1, 200, 160, ULW_OPAQUE);
    DestroyWindow(w);

    w = layered_window(WS_EX_LAYERED, 1);
    ulw("picture", w, 1, 200, 160, ULW_OPAQUE);
    ulw("picture", w, 1, 100, 80, ULW_ALPHA);
    ulw("picture", w, 1, -1, -1, ULW_OPAQUE);
    ulw("picture", w, 0, -1, -1, ULW_OPAQUE);
    ulw("picture", w, 0, 90, 70, ULW_OPAQUE);
    ulw("picture", w, 0, -1, -1, 0);
    ulw("picture", w, 1, 0, 0, ULW_OPAQUE);
    ulw("picture", w, 1, 0, 80, ULW_OPAQUE);
    ulw("picture", w, 1, 100, -80, ULW_OPAQUE);
    ulw("picture", w, 1, 100, 80, 0);
    ulw("picture", w, 1, 100, 80, ULW_OPAQUE | ULW_EX_NORESIZE);
    ulw("picture", w, 1, 100, 80, ULW_OPAQUE | 0x10);
    ulw("picture", w, 1, 100, 80, ULW_OPAQUE | ULW_ALPHA);
    ulw("picture", w, 1, 100, 80, ULW_OPAQUE | ULW_COLORKEY);
    ulw("picture", w, 1, 100, 80, ULW_ALPHA | ULW_COLORKEY);
    ulwi("picture", w, 0, 100, 80, ULW_OPAQUE);
    ulwi("picture", w, 0, 100, 80, ULW_OPAQUE | ULW_EX_NORESIZE);
    ulwi("picture", w, 0, 120, 90, ULW_OPAQUE | ULW_EX_NORESIZE);
    ulwi("picture", w, 0, -1, -1, ULW_OPAQUE | ULW_EX_NORESIZE);
    ulwi("picture", w, 0, 100, 80, ULW_OPAQUE | 0x10);
    ulwi("picture", w, 0, 0, 0, ULW_OPAQUE);
    ulwi("picture", w, 1, 100, 80, ULW_OPAQUE);
    ulwi("picture", w, (int)sizeof(void *), 100, 80, ULW_OPAQUE);
    ulwi("picture", w, -1, 100, 80, ULW_OPAQUE);
    slwa("picture", w, 0, 255, LWA_ALPHA);
    slwa("picture-attributes", w, 0, 200, LWA_ALPHA);
    ulw("picture-attributes", w, 1, 100, 80, ULW_OPAQUE);
    restyle("picture-attributes", w, 0, "clear");
    restyle("picture-attributes", w, 1, "set");
    slwa("picture-attributes-set-again", w, 0, 201, LWA_ALPHA);
    DestroyWindow(w);

    w = layered_window(WS_EX_LAYERED, 0);
    slwa("hidden", w, 0, 210, LWA_ALPHA);
    ulw("hidden", w, 1, 100, 80, ULW_OPAQUE);
    restyle("hidden", w, 0, "clear");
    restyle("hidden", w, 1, "set");
    ulw("hidden-set-again", w, 1, 100, 80, ULW_OPAQUE);
    slwa("hidden-picture", w, 0, 211, LWA_ALPHA);
    ShowWindow(w, SW_SHOWNOACTIVATE);
    after("hidden-picture", "show", w, TRUE, 0);
    DestroyWindow(w);

    w = layered_window(0, 1);
    restyle("later", w, 1, "set");
    ulw("later", w, 1, 200, 160, ULW_OPAQUE);
    slwa("later", w, 0, 212, LWA_ALPHA);
    restyle("later", w, 1, "set the same");
    ulw("later", w, 1, 200, 160, ULW_OPAQUE);
    DestroyWindow(w);

    w = layered_window(0, 1);
    child = CreateWindowExA(0, "msg2392_layered", "", WS_CHILD | WS_VISIBLE, 0, 0, 50, 50, w, NULL, NULL, NULL);
    slwa("child-plain", child, 0, 213, LWA_ALPHA);
    ulw("child-plain", child, 1, 50, 50, ULW_OPAQUE);
    DestroyWindow(w);
    ReleaseDC(NULL, screen);
}

/* ---- info ---- */

static void info(void)
{
    WINDOWINFO i;
    ULONG_PTR handles[] = { 0, 1, 0xdeadbe, 0xffff, (ULONG_PTR)-1, 0 };
    const char *names[] = { "null", "1", "deadbe", "ffff", "-1", "destroyed" };
    int n;
    BOOL ret;
    HWND w;
    register_class("msg2392_info", DefWindowProcA);
    w = CreateWindowExA(0, "msg2392_info", "", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    DestroyWindow(w);
    handles[5] = (ULONG_PTR)w;
    for (n = 0; n < 6; n++) {
        HWND h = (HWND)handles[n];
        memset(&i, 0x5a, sizeof i);
        i.cbSize = sizeof i;
        SetLastError(MARK);
        ret = GetWindowInfo(h, &i);
        printf("info %s GetWindowInfo: ret %d err %lu size %lu style %08lx\n", names[n], ret, (unsigned long)GetLastError(), (unsigned long)i.cbSize, (unsigned long)i.dwStyle);
        i.cbSize = 0;
        SetLastError(MARK);
        ret = GetWindowInfo(h, &i);
        printf("info %s GetWindowInfo size 0: ret %d err %lu\n", names[n], ret, (unsigned long)GetLastError());
        SetLastError(MARK);
        ret = SetLayeredWindowAttributes(h, 0, 1, LWA_ALPHA);
        printf("info %s SLWA: ret %d err %lu\n", names[n], ret, (unsigned long)GetLastError());
        SetLastError(MARK);
        ret = GetLayeredWindowAttributes(h, NULL, NULL, NULL);
        printf("info %s GLWA: ret %d err %lu\n", names[n], ret, (unsigned long)GetLastError());
        SetLastError(MARK);
        ret = UpdateLayeredWindow(h, 0, NULL, NULL, NULL, NULL, 0, NULL, ULW_OPAQUE);
        printf("info %s ULW: ret %d err %lu\n", names[n], ret, (unsigned long)GetLastError());
    }
}

/* ---- threads ---- */

#define WM_ASK (WM_USER + 7)

static DWORD main_thread;
static HWND its_top, its_child, its_popup, its_control;
static HANDLE made;
static HHOOK cbt;
static int hooked;

static LRESULT CALLBACK threads_proc(HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    char t[80];
    if (m == WM_DESTROY || m == WM_NCDESTROY || m == WM_CLOSE || m == WM_ASK || m == WM_GETTEXT || m == WM_TIMER) {
        sprintf(t, "%04x@%s", m, GetCurrentThreadId() == main_thread ? "main" : "other");
        note(t);
    }
    if (m == WM_ASK) return 77;
    return DefWindowProcA(w, m, wp, lp);
}

static LRESULT CALLBACK cbt_proc(int code, WPARAM wp, LPARAM lp)
{
    if (code == HCBT_DESTROYWND) hooked++;
    return CallNextHookEx(cbt, code, wp, lp);
}

static DWORD WINAPI window_thread(void *p)
{
    MSG msg;
    BOOL got;
    (void)p;
    its_top = CreateWindowExA(0, "msg2392_threads", "its title", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, NULL, NULL, NULL, NULL);
    its_child = CreateWindowExA(0, "msg2392_threads", "c", WS_CHILD, 0, 0, 10, 10, its_top, NULL, NULL, NULL);
    its_popup = CreateWindowExA(0, "msg2392_threads", "p", WS_POPUP, 0, 0, 10, 10, win_a, NULL, NULL, NULL);
    its_control = CreateWindowExA(0, "msg2392_threads", "k", WS_CHILD, 0, 0, 10, 10, win_a, NULL, NULL, NULL);
    SetEvent(made);
    while ((got = GetMessageA(&msg, NULL, 0, 0)) > 0) DispatchMessageA(&msg);
    printf("threads loop ended: got %d message %04x top %d\n", got, msg.message, msg.hwnd == its_top);
    fflush(stdout);
    return 0;
}

static void destroy_case(const char *what, HWND w)
{
    BOOL ret;
    trail[0] = 0;
    hooked = 0;
    SetLastError(MARK);
    ret = DestroyWindow(w);
    printf("threads DestroyWindow %s: ret %d err %lu window %d hooked %d msgs%s\n", what, ret, (unsigned long)GetLastError(), IsWindow(w), hooked, trail);
}

static void dispatch_case(const char *what, HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    MSG msg;
    LRESULT ret;
    int wide;
    memset(&msg, 0, sizeof msg);
    msg.hwnd = w; msg.message = m; msg.wParam = wp; msg.lParam = lp;
    for (wide = 0; wide < 2; wide++) {
        trail[0] = 0;
        SetLastError(MARK);
        ret = wide ? DispatchMessageW(&msg) : DispatchMessageA(&msg);
        printf("threads DispatchMessage%c %s: ret %ld err %lu msgs%s\n", wide ? 'W' : 'A', what, (long)ret, (unsigned long)GetLastError(), trail);
    }
}

static void threads(void)
{
    HANDLE t;
    HWND gone;
    WNDPROC proc;
    LRESULT ret;
    MSG msg;
    char text[64];
    main_thread = GetCurrentThreadId();
    register_class("msg2392_threads", threads_proc);
    win_a = CreateWindowExA(0, "msg2392_threads", "A", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, NULL, NULL, NULL, NULL);
    gone = CreateWindowExA(0, "msg2392_threads", "G", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    DestroyWindow(gone);
    made = CreateEventA(NULL, FALSE, FALSE, NULL);
    t = CreateThread(NULL, 0, window_thread, NULL, 0, NULL);
    while (MsgWaitForMultipleObjects(1, &made, FALSE, INFINITE, QS_ALLINPUT) != WAIT_OBJECT_0)
        while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageA(&msg);
    cbt = SetWindowsHookExA(WH_CBT, cbt_proc, NULL, main_thread);
    destroy_case("its top", its_top);
    destroy_case("its child", its_child);
    destroy_case("its popup I own", its_popup);
    destroy_case("its child in mine", its_control);
    destroy_case("desktop", GetDesktopWindow());
    destroy_case("gone", gone);
    UnhookWindowsHookEx(cbt);

    trail[0] = 0;
    SetLastError(MARK);
    ret = DefWindowProcA(its_top, WM_CLOSE, 0, 0);
    printf("threads DefWindowProcA WM_CLOSE: ret %ld err %lu window %d msgs%s\n", (long)ret, (unsigned long)GetLastError(), IsWindow(its_top), trail);

    SetLastError(MARK);
    proc = (WNDPROC)GetWindowLongPtrA(its_top, GWLP_WNDPROC);
    printf("threads GetWindowLongPtrA WNDPROC: own %d err %lu\n", proc == threads_proc, (unsigned long)GetLastError());
    trail[0] = 0;
    memset(text, 0, sizeof text);
    SetLastError(MARK);
    ret = CallWindowProcA(proc, its_top, WM_GETTEXT, sizeof text, (LPARAM)text);
    printf("threads CallWindowProcA WM_GETTEXT: ret %ld err %lu text '%s' msgs%s\n", (long)ret, (unsigned long)GetLastError(), text, trail);
    trail[0] = 0;
    SetLastError(MARK);
    ret = CallWindowProcA(proc, its_top, WM_ASK, 0, 0);
    printf("threads CallWindowProcA WM_ASK: ret %ld err %lu msgs%s\n", (long)ret, (unsigned long)GetLastError(), trail);

    memset(text, 0, sizeof text);
    dispatch_case("its WM_GETTEXT", its_top, WM_GETTEXT, sizeof text, (LPARAM)text);
    printf("threads text after '%s'\n", text);
    dispatch_case("its WM_ASK", its_top, WM_ASK, 0, 0);
    dispatch_case("its child in mine WM_ASK", its_control, WM_ASK, 0, 0);
    dispatch_case("its WM_TIMER", its_top, WM_TIMER, 1, 0);
    dispatch_case("my WM_ASK", win_a, WM_ASK, 0, 0);
    dispatch_case("gone WM_ASK", gone, WM_ASK, 0, 0);
    dispatch_case("null WM_ASK", NULL, WM_ASK, 0, 0);

    SetLastError(MARK);
    ret = PostMessageA(its_top, WM_QUIT, 0, 0);
    printf("threads PostMessageA WM_QUIT: ret %ld err %lu\n", (long)ret, (unsigned long)GetLastError());
    fflush(stdout);
    printf("threads ended %d\n", WaitForSingleObject(t, 10000) == WAIT_OBJECT_0);
    printf("threads windows after: top %d child in mine %d\n", IsWindow(its_top), IsWindow(its_control));
}

/* ---- shell ---- */

static BOOL (WINAPI *set_shell)(HWND);
static BOOL (WINAPI *set_shell_ex)(HWND, HWND);

static HWND shell_window(DWORD style, DWORD ex, HWND parent)
{
    return CreateWindowExA(ex, "msg2392_shell", "", style, 0, 0, 50, 50, parent, NULL, NULL, NULL);
}

static void shell_case(const char *what, HWND w)
{
    BOOL ret;
    HWND now;
    SetLastError(MARK);
    ret = set_shell(w);
    printf("shell SetShellWindow %s: ret %d err %lu", what, ret, (unsigned long)GetLastError());
    SetLastError(MARK);
    now = GetShellWindow();
    printf(" now %s err %lu ex %08lx\n", !now ? "none" : now == w ? "it" : "another", (unsigned long)GetLastError(), (unsigned long)GetWindowLongA(w, GWL_EXSTYLE));
}

static DWORD WINAPI shell_thread(void *desk)
{
    HWND a, b, c;
    BOOL ret;
    printf("shell SetThreadDesktop: %d\n", SetThreadDesktop((HDESK)desk));
    printf("shell new desktop: %s\n", GetShellWindow() ? "one" : "none");
    a = shell_window(WS_OVERLAPPEDWINDOW, 0, NULL);
    b = shell_window(WS_OVERLAPPEDWINDOW, 0, NULL);
    c = shell_window(WS_CHILD, 0, a);
    shell_case("null", NULL);
    shell_case("no window", (HWND)0xdeadbe);
    shell_case("a child", c);
    printf("shell the child's desktop has %s\n", GetShellWindow() ? "one" : "none");
    DestroyWindow(c);
    c = shell_window(WS_POPUP, WS_EX_TOPMOST, NULL);
    shell_case("a topmost", c);
    DestroyWindow(c);
    printf("shell after the topmost is destroyed: %s\n", GetShellWindow() ? "one" : "none");
    shell_case("a", a);
    shell_case("a again", a);
    shell_case("b while a is", b);
    SetLastError(MARK);
    ret = SetWindowPos(a, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    printf("shell a made topmost: ret %d err %lu ex %08lx\n", ret, (unsigned long)GetLastError(), (unsigned long)GetWindowLongA(a, GWL_EXSTYLE));
    printf("shell last in order: a %d\n", GetWindow(b, GW_HWNDLAST) == a);
    DestroyWindow(a);
    printf("shell after a is destroyed: %s\n", GetShellWindow() ? "one" : "none");
    shell_case("b", b);
    DestroyWindow(b);
    printf("shell after b is destroyed: %s\n", GetShellWindow() ? "one" : "none");
    a = shell_window(WS_OVERLAPPEDWINDOW, 0, NULL);
    b = shell_window(WS_CHILD, 0, a);
    if (set_shell_ex) {
        SetLastError(MARK);
        ret = set_shell_ex(a, b);
        printf("shell SetShellWindowEx a, its child: ret %d err %lu now %s\n", ret, (unsigned long)GetLastError(), GetShellWindow() == a ? "a" : GetShellWindow() ? "another" : "none");
    }
    DestroyWindow(a);
    a = shell_window(WS_OVERLAPPEDWINDOW, 0, NULL);
    b = shell_window(WS_OVERLAPPEDWINDOW, 0, NULL);
    printf("shell order b over a: b last %d\n", GetWindow(b, GW_HWNDNEXT) == NULL);
    shell_case("b over a", b);
    printf("shell order after: b last %d\n", GetWindow(b, GW_HWNDNEXT) == NULL);
    ret = SetWindowPos(b, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    printf("shell b placed at the top: ret %d b last %d\n", ret, GetWindow(b, GW_HWNDNEXT) == NULL);
    c = shell_window(WS_OVERLAPPEDWINDOW, 0, NULL);
    ret = SetWindowPos(b, c, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    printf("shell b placed after the top one: ret %d b last %d\n", ret, GetWindow(b, GW_HWNDNEXT) == NULL);
    ret = SetWindowPos(a, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    printf("shell a placed at the bottom: ret %d b last %d\n", ret, GetWindow(b, GW_HWNDNEXT) == NULL);
    DestroyWindow(a);
    DestroyWindow(b);
    DestroyWindow(c);
    fflush(stdout);
    return 0;
}

/* ---- timers ---- */

static int timer_kind, vectored, finally_ran;

static LONG CALLBACK vectored_proc(EXCEPTION_POINTERS *e)
{
    if (e->ExceptionRecord->ExceptionCode == EXCEPTION_ACCESS_VIOLATION || e->ExceptionRecord->ExceptionCode == 0xE0002392) vectored++;
    return EXCEPTION_CONTINUE_SEARCH;
}

static void CALLBACK timer_proc(HWND w, UINT m, UINT_PTR id, DWORD now)
{
    (void)w; (void)m; (void)id; (void)now;
    __try {
        if (timer_kind) RaiseException(0xE0002392, 0, 0, NULL);
        else RaiseException(EXCEPTION_ACCESS_VIOLATION, 0, 0, NULL);
    } __finally {
        finally_ran++;
    }
}

static void timer_case(const char *what, HWND w, UINT_PTR id)
{
    MSG msg;
    LRESULT ret = -1;
    int caught = 0;
    memset(&msg, 0, sizeof msg);
    msg.hwnd = w; msg.message = WM_TIMER; msg.wParam = id; msg.lParam = (LPARAM)timer_proc;
    for (timer_kind = 0; timer_kind < 2; timer_kind++) {
        vectored = finally_ran = caught = 0;
        ret = -1;
        SetLastError(MARK);
        __try { ret = DispatchMessageA(&msg); } __except (EXCEPTION_EXECUTE_HANDLER) { caught = 1; }
        printf("timers %s raises %s: ret %ld err %lu vectored %d finally %d caught %d\n", what, timer_kind ? "e0002392" : "c0000005", (long)ret, (unsigned long)GetLastError(), vectored, finally_ran, caught);
        fflush(stdout);
    }
}

static void timers(void)
{
    UINT_PTR first, again, other, named;
    BOOL ret, off = FALSE;
    void *handler;
    HWND w;
    first = SetTimer(NULL, 0, 100000, NULL);
    again = SetTimer(NULL, first, 200000, NULL);
    other = SetTimer(NULL, 0, 100000, NULL);
    named = SetTimer(NULL, 0x4321, 100000, NULL);
    printf("timers SetTimer: first %d, its id again the same %d, another the same %d, an id of no timer kept %d\n", first != 0, again == first, other == first, named == 0x4321);
    SetLastError(MARK);
    ret = KillTimer(NULL, first);
    printf("timers KillTimer first: ret %d err %lu\n", ret, (unsigned long)GetLastError());
    SetLastError(MARK);
    ret = KillTimer(NULL, first);
    printf("timers KillTimer first again: ret %d err %lu\n", ret, (unsigned long)GetLastError());
    register_class("msg2392_timers", DefWindowProcA);
    w = CreateWindowExA(0, "msg2392_timers", "", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    handler = AddVectoredExceptionHandler(1, vectored_proc);
    timer_case("no window", NULL, SetTimer(NULL, 0, 100000, timer_proc));
    timer_case("a window", w, SetTimer(w, 5, 100000, timer_proc));
    ret = SetUserObjectInformationW(GetCurrentProcess(), 7 /* UOI_TIMERPROC_EXCEPTION_SUPPRESSION */, &off, sizeof off);
    printf("timers suppression off: ret %d\n", ret);
    timer_case("not suppressed", w, 5);
    RemoveVectoredExceptionHandler(handler);
}

/* ---- shell, on ---- */

static void shell(void)
{
    HMODULE user = GetModuleHandleA("user32.dll");
    HWND own = GetShellWindow(), w;
    HDESK desk;
    HANDLE t;
    char cls[64] = "";
    set_shell = (void *)GetProcAddress(user, "SetShellWindow");
    set_shell_ex = (void *)GetProcAddress(user, "SetShellWindowEx");
    printf("shell exports: SetShellWindow %d SetShellWindowEx %d\n", set_shell != NULL, set_shell_ex != NULL);
    if (own) GetClassNameA(own, cls, sizeof cls);
    printf("shell default desktop: %s class '%s'\n", own ? "one" : "none", cls);
    if (!set_shell) return;
    register_class("msg2392_shell", DefWindowProcA);
    if (own) {
        w = shell_window(WS_OVERLAPPEDWINDOW, 0, NULL);
        shell_case("while the desktop has one", w);
        DestroyWindow(w);
    }
    desk = CreateDesktopA("msg2392_desk", NULL, NULL, 0, GENERIC_ALL, NULL);
    printf("shell CreateDesktopA: %d\n", desk != NULL);
    fflush(stdout);
    t = CreateThread(NULL, 0, shell_thread, desk, 0, NULL);
    WaitForSingleObject(t, 60000);
    printf("shell default desktop after: %s\n", GetShellWindow() == own ? "the same" : "changed");
    CloseDesktop(desk);
}

static DWORD WINAPI watchdog(void *p)
{
    (void)p;
    Sleep(240000);
    printf("watchdog: the probe did not end\n");
    fflush(stdout);
    ExitProcess(3);
}

int main(int argc, char **argv)
{
    const char *s = argc > 1 ? argv[1] : "";
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    if (!strcmp(s, "scrollctl")) scrollctl();
    else if (!strcmp(s, "hide")) hide();
    else if (!strcmp(s, "layered")) layered();
    else if (!strcmp(s, "info")) info();
    else if (!strcmp(s, "threads")) threads();
    else if (!strcmp(s, "shell")) shell();
    else if (!strcmp(s, "timers")) timers();
    else return 2;
    fflush(stdout);
    return 0;
}
