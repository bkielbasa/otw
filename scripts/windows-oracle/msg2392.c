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
    else return 2;
    fflush(stdout);
    return 0;
}
