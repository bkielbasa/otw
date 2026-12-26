/* What Windows does where three of Wine's user32 conformance tests stopped
 * on OTW (#2366, #2367, #2368):
 *
 *   getwindow   GetMessage and PeekMessage with a window filter that is no
 *               window (0xFFFF, 2, -2, a destroyed one, another thread's,
 *               the desktop), with a thread message, a window's message or
 *               nothing waiting. GetMessage runs in a thread of its own; a
 *               call that waits is woken by a thread message, a window's
 *               message and WM_QUIT in turn.
 *   range       which waiting messages (posted to a window, posted to the
 *               thread, a posted key, typed input, a timer due, a window to
 *               paint) PeekMessage and GetMessage take with a message range:
 *               min > max, 0xFFFF, 0..0xFFFFFFFF and others; and whether a
 *               message another thread sent is carried out by such a call.
 *   cancelmenu  what a tracked popup menu's window answers to MN_GETHMENU,
 *               and what WM_CANCELMODE posted or sent to the owner, to the
 *               menu's window, to another window of the thread and to the
 *               owner's child does: what the owner hears and when
 *               TrackPopupMenu returns.
 *   winword     GetWindowWord and SetWindowWord with the negative indexes
 *               and with offsets into and past the window's extra bytes.
 *   badproc:MODE:STEP
 *               a window procedure set to 0xdeadbeef (SetWindowLong in a
 *               32-bit program, SetWindowLongPtr in a 64-bit one), then a
 *               message. A vectored exception handler prints each call made
 *               to that address; MODE `return` makes the call return 0,
 *               MODE `search` lets the exception go on. STEP is the one
 *               thing done to the window (send, post, text, show, destroy,
 *               restore) or `all`.
 *
 * Each line is `section case: values`. Handles and pointers are never
 * printed, only whether they are NULL or equal to another.
 *
 * cl /nologo /W3 /MT gui2366.c   (x64 and x86); gui2366 SECTION
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "user32.lib")

#define MARK 0xdeadbeef
#ifndef MN_GETHMENU
#define MN_GETHMENU 0x01E1
#endif

static HWND plain_window(WNDPROC proc, const char *class_name, DWORD style, HWND parent, int extra)
{
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = class_name;
    wc.cbWndExtra = extra;
    wc.hCursor = LoadCursorA(NULL, (LPCSTR)IDC_ARROW);
    RegisterClassA(&wc);
    return CreateWindowExA(0, class_name, "gui2366", style, 0, 0, 200, 100, parent, NULL, wc.hInstance, NULL);
}

static void pump(DWORD ms)
{
    DWORD end = GetTickCount() + ms;
    MSG m;
    while (GetTickCount() < end) {
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageA(&m);
        Sleep(10);
    }
}

static DWORD WINAPI watchdog(void *p)
{
    (void)p;
    Sleep(400000);
    printf("watchdog: the probe did not end\n");
    ExitProcess(3);
}

static const char *message_name(UINT msg, char *buf)
{
    switch (msg) {
    case WM_NULL: return "WM_NULL";
    case WM_CREATE: return "WM_CREATE";
    case WM_DESTROY: return "WM_DESTROY";
    case WM_MOVE: return "WM_MOVE";
    case WM_SIZE: return "WM_SIZE";
    case WM_ACTIVATE: return "WM_ACTIVATE";
    case WM_SETFOCUS: return "WM_SETFOCUS";
    case WM_KILLFOCUS: return "WM_KILLFOCUS";
    case WM_ENABLE: return "WM_ENABLE";
    case WM_SETTEXT: return "WM_SETTEXT";
    case WM_GETTEXT: return "WM_GETTEXT";
    case WM_GETTEXTLENGTH: return "WM_GETTEXTLENGTH";
    case WM_PAINT: return "WM_PAINT";
    case WM_CLOSE: return "WM_CLOSE";
    case WM_QUIT: return "WM_QUIT";
    case WM_ERASEBKGND: return "WM_ERASEBKGND";
    case WM_SHOWWINDOW: return "WM_SHOWWINDOW";
    case WM_ACTIVATEAPP: return "WM_ACTIVATEAPP";
    case WM_CANCELMODE: return "WM_CANCELMODE";
    case WM_SETCURSOR: return "WM_SETCURSOR";
    case WM_MOUSEACTIVATE: return "WM_MOUSEACTIVATE";
    case WM_CHILDACTIVATE: return "WM_CHILDACTIVATE";
    case WM_GETMINMAXINFO: return "WM_GETMINMAXINFO";
    case WM_WINDOWPOSCHANGING: return "WM_WINDOWPOSCHANGING";
    case WM_WINDOWPOSCHANGED: return "WM_WINDOWPOSCHANGED";
    case WM_STYLECHANGING: return "WM_STYLECHANGING";
    case WM_STYLECHANGED: return "WM_STYLECHANGED";
    case WM_GETICON: return "WM_GETICON";
    case WM_NCCREATE: return "WM_NCCREATE";
    case WM_NCDESTROY: return "WM_NCDESTROY";
    case WM_NCCALCSIZE: return "WM_NCCALCSIZE";
    case WM_NCHITTEST: return "WM_NCHITTEST";
    case WM_NCPAINT: return "WM_NCPAINT";
    case WM_NCACTIVATE: return "WM_NCACTIVATE";
    case WM_KEYDOWN: return "WM_KEYDOWN";
    case WM_KEYUP: return "WM_KEYUP";
    case WM_CHAR: return "WM_CHAR";
    case WM_COMMAND: return "WM_COMMAND";
    case WM_SYSCOMMAND: return "WM_SYSCOMMAND";
    case WM_TIMER: return "WM_TIMER";
    case WM_INITMENU: return "WM_INITMENU";
    case WM_INITMENUPOPUP: return "WM_INITMENUPOPUP";
    case WM_MENUSELECT: return "WM_MENUSELECT";
    case WM_ENTERIDLE: return "WM_ENTERIDLE";
    case WM_UNINITMENUPOPUP: return "WM_UNINITMENUPOPUP";
    case WM_MOUSEMOVE: return "WM_MOUSEMOVE";
    case WM_PARENTNOTIFY: return "WM_PARENTNOTIFY";
    case WM_ENTERMENULOOP: return "WM_ENTERMENULOOP";
    case WM_EXITMENULOOP: return "WM_EXITMENULOOP";
    case WM_CAPTURECHANGED: return "WM_CAPTURECHANGED";
    case WM_IME_SETCONTEXT: return "WM_IME_SETCONTEXT";
    case WM_IME_NOTIFY: return "WM_IME_NOTIFY";
    case WM_USER + 5: return "WM_USER+5";
    case WM_APP + 1: return "WM_APP+1";
    case WM_APP + 2: return "WM_APP+2";
    case WM_APP + 3: return "WM_APP+3";
    case WM_APP + 4: return "WM_APP+4";
    case WM_APP + 9: return "WM_APP+9";
    }
    sprintf(buf, "%#x", msg);
    return buf;
}

/* ── getwindow: GetMessage / PeekMessage with a window that is none ── */

#define F_OWN ((INT_PTR)0x7001)
#define F_DEAD ((INT_PTR)0x7002)
#define F_OTHER_THREAD ((INT_PTR)0x7003)
#define F_DESKTOP ((INT_PTR)0x7004)

typedef struct {
    INT_PTR filter;
    UINT min, max;
    int queued;
    HWND own;
    HANDLE ready;
    volatile LONG done;
    int ret;
    UINT message;
    const char *target;
    DWORD err;
} GetCase;

static HWND get_main_window, get_dead_window;

static const char *filter_name(INT_PTR f, char *buf)
{
    if (f == F_OWN) return "its own window";
    if (f == F_DEAD) return "a destroyed window";
    if (f == F_OTHER_THREAD) return "another thread's window";
    if (f == F_DESKTOP) return "the desktop window";
    sprintf(buf, "%#lx", (unsigned long)((ULONG_PTR)f & 0xffffffff));
    return buf;
}

static HWND filter_window(INT_PTR f, HWND own)
{
    if (f == F_OWN) return own;
    if (f == F_DEAD) return get_dead_window;
    if (f == F_OTHER_THREAD) return get_main_window;
    if (f == F_DESKTOP) return GetDesktopWindow();
    return (HWND)f;
}

static const char *queued_name(int queued)
{
    return queued == 3 ? "a thread message and a window's waiting" : queued == 1 ? "a thread message waiting" : queued == 2 ? "a window's message waiting" : "nothing waiting";
}

static DWORD WINAPI get_thread(void *p)
{
    GetCase *c = (GetCase *)p;
    MSG m;
    HWND w = plain_window(DefWindowProcA, "gui2366_get", WS_POPUP, NULL, 0);
    c->own = w;
    while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) { }
    if (c->queued & 1) PostThreadMessageA(GetCurrentThreadId(), WM_APP + 1, 0, 0);
    if (c->queued & 2) PostMessageA(w, WM_APP + 2, 0, 0);
    SetEvent(c->ready);
    memset(&m, 0, sizeof m);
    SetLastError(MARK);
    c->ret = (int)GetMessageA(&m, filter_window(c->filter, w), c->min, c->max);
    c->err = GetLastError();
    c->message = m.message;
    c->target = m.hwnd == NULL ? "NULL" : m.hwnd == w ? "its window" : "other";
    InterlockedExchange(&c->done, 1);
    DestroyWindow(w);
    return 0;
}

static void get_case(const char *section, const char *what, INT_PTR filter, UINT min, UINT max, int queued)
{
    GetCase c;
    HANDLE thread;
    DWORD tid;
    char buf[32];
    const char *woke = NULL;
    memset(&c, 0, sizeof c);
    c.filter = filter;
    c.min = min;
    c.max = max;
    c.queued = queued;
    c.ready = CreateEventA(NULL, TRUE, FALSE, NULL);
    thread = CreateThread(NULL, 0, get_thread, &c, 0, &tid);
    WaitForSingleObject(c.ready, 5000);
    if (WaitForSingleObject(thread, 700) != WAIT_OBJECT_0) {
        woke = "a thread message WM_APP+3";
        PostThreadMessageA(tid, WM_APP + 3, 0, 0);
        if (WaitForSingleObject(thread, 500) != WAIT_OBJECT_0) {
            woke = "a message WM_APP+4 to its window";
            PostMessageA(c.own, WM_APP + 4, 0, 0);
            if (WaitForSingleObject(thread, 500) != WAIT_OBJECT_0) {
                woke = "a posted WM_QUIT";
                PostThreadMessageA(tid, WM_QUIT, 7, 0);
                if (WaitForSingleObject(thread, 500) != WAIT_OBJECT_0) {
                    printf("%s %s, %s: waits, and through a thread message, a window's and WM_QUIT\n", section, what, queued_name(queued));
                    TerminateThread(thread, 0);
                    CloseHandle(thread);
                    CloseHandle(c.ready);
                    return;
                }
            }
        }
    }
    if (woke)
        printf("%s %s, %s: waits; returned after %s: ret=%d message=%s for=%s err=%#lx\n", section, what, queued_name(queued), woke, c.ret, message_name(c.message, buf), c.target, c.err);
    else
        printf("%s %s, %s: returned at once: ret=%d message=%s for=%s err=%#lx\n", section, what, queued_name(queued), c.ret, message_name(c.message, buf), c.target, c.err);
    CloseHandle(thread);
    CloseHandle(c.ready);
}

static void getwindow(void)
{
    static const INT_PTR filters[] = { 0, -1, 1, 2, 0xfffe, 0xffff, -2, -3, 0x00abcde0, F_OWN, F_DEAD, F_OTHER_THREAD, F_DESKTOP };
    static const int queued[] = { 3, 1, 2, 0 };
    int i, q;
    MSG m;
    char buf[32], name[32];
    get_main_window = plain_window(DefWindowProcA, "gui2366_main", WS_POPUP, NULL, 0);
    get_dead_window = plain_window(DefWindowProcA, "gui2366_dead", WS_POPUP, NULL, 0);
    DestroyWindow(get_dead_window);
    pump(50);
    for (i = 0; i < (int)(sizeof filters / sizeof filters[0]); i++) {
        HWND f = filter_window(filters[i], get_main_window);
        if (filters[i] == F_OTHER_THREAD) continue;
        for (q = 0; q < 4; q++) {
            BOOL ok;
            while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) { }
            if (queued[q] & 1) PostThreadMessageA(GetCurrentThreadId(), WM_APP + 1, 0, 0);
            if (queued[q] & 2) PostMessageA(get_main_window, WM_APP + 2, 0, 0);
            memset(&m, 0, sizeof m);
            SetLastError(MARK);
            ok = PeekMessageA(&m, f, 0, 0, PM_REMOVE);
            printf("peekwindow %s, %s: ok=%d message=%s for=%s err=%#lx\n", filter_name(filters[i], name), queued_name(queued[q]), ok,
                   message_name(m.message, buf), m.hwnd == NULL ? "NULL" : m.hwnd == get_main_window ? "its window" : "other", GetLastError());
        }
    }
    while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) { }
    for (i = 0; i < (int)(sizeof filters / sizeof filters[0]); i++)
        for (q = 0; q < 4; q++)
            get_case("getwindow", filter_name(filters[i], name), filters[i], 0, 0, queued[q]);
    DestroyWindow(get_main_window);
}

/* ── range: which waiting messages a message range takes ── */

static int range_sent;

static LRESULT CALLBACK range_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_APP + 9) {
        range_sent++;
        return 9;
    }
    return DefWindowProcA(w, msg, wp, lp);
}

static DWORD range_take(HWND w, UINT min, UINT max, char *line)
{
    MSG m;
    int n;
    DWORD err = MARK;
    char buf[32], one[64];
    line[0] = 0;
    for (n = 0; n < 16; n++) {
        SetLastError(MARK);
        if (!PeekMessageA(&m, NULL, min, max, PM_REMOVE)) {
            err = GetLastError();
            break;
        }
        /* (Another window's of the thread, the input method's timer: not this probe's.) */
        if (m.hwnd != NULL && m.hwnd != w) {
            n--;
            continue;
        }
        if (m.message == WM_TIMER) KillTimer(w, 7);
        if (m.message == WM_PAINT) ValidateRect(w, NULL);
        if (m.message == WM_KEYDOWN || m.message == WM_KEYUP)
            sprintf(one, " %s(%c)", message_name(m.message, buf), (char)m.wParam);
        else
            sprintf(one, " %s%s", m.hwnd == NULL ? "thread:" : "", message_name(m.message, buf));
        strcat(line, one);
    }
    if (n == 0) strcpy(line, " nothing");
    if (n == 16) strcat(line, " ...");
    return err;
}

static void range_case(HWND w, UINT min, UINT max, BOOL input)
{
    MSG m;
    char took[1200], left[1200];
    DWORD err;
    while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) { }
    ValidateRect(w, NULL);
    PostMessageA(w, WM_APP + 1, 0, 0);
    PostThreadMessageA(GetCurrentThreadId(), WM_APP + 2, 0, 0);
    PostMessageA(w, WM_USER + 5, 0, 0);
    PostMessageA(w, WM_KEYDOWN, 'A', 0);
    PostMessageA(w, WM_NULL, 0, 0);
    PostMessageA(w, 0xFFFF, 0, 0);
    PostMessageA(w, 0x18001, 0, 0);
    if (input) {
        keybd_event('B', 0, 0, 0);
        keybd_event('B', 0, KEYEVENTF_KEYUP, 0);
    }
    SetTimer(w, 7, 10, NULL);
    Sleep(80);
    InvalidateRect(w, NULL, TRUE);
    err = range_take(w, min, max, took);
    range_take(w, 0, 0, left);
    KillTimer(w, 7);
    printf("range %s %#x..%#x: took%s (then err=%#lx); left%s\n", input ? "with a key typed" : "posted, timer, paint", min, max, took, err, left);
}

static DWORD WINAPI range_sender(void *p)
{
    DWORD_PTR result = 0;
    SendMessageTimeoutA((HWND)p, WM_APP + 9, 0, 0, SMTO_NORMAL, 3000, &result);
    return (DWORD)result;
}

static void range_sent_case(HWND w, UINT min, UINT max)
{
    MSG m;
    HANDLE thread;
    int before;
    while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) { }
    range_sent = 0;
    thread = CreateThread(NULL, 0, range_sender, w, 0, NULL);
    Sleep(200);
    before = range_sent;
    memset(&m, 0, sizeof m);
    PeekMessageA(&m, NULL, min, max, PM_REMOVE);
    printf("range %#x..%#x, a message another thread sent waiting: carried out before the call=%d by the call=%d\n", min, max, before, range_sent - before);
    WaitForSingleObject(thread, 4000);
    CloseHandle(thread);
}

static void range(void)
{
    static const UINT ranges[][2] = {
        { 0, 0 }, { 0, 0xFFFFFFFF }, { 0xFFFFFFFF, 0 }, { 0xFFFFFFFF, 0xFFFFFFFF }, { 0, 0xFFFF }, { 0xFFFF, 0xFFFF }, { 0xFFFF, 0 }, { 1, 0 },
        { 0x8002, 0x8001 }, { 0x8001, 0x8002 }, { 0x113, 0xF }, { 0xF, 0x113 }, { 0xF, 0xF }, { 0x113, 0x113 }, { 0x100, 0x109 }, { 0x109, 0x100 },
        { 0, 0x10000 }, { 0x10000, 0x1FFFF }, { 0x18001, 0x18001 }, { 0x8001, 0x18001 }, { 0, 0x7FFFFFFF }, { 0, 0x80000000 }, { 1, 0xFFFFFFFF }, { 0x12, 0x12 },
        { 0x8001, 0 }, { 0x8002, 0 }, { 0x10, 0 }, { 0x405, 0 }, { 2, 1 }, { 0x8002, 1 }, { 0x400, 0x3FF }, { 0xFFFFFFFE, 0 }, { 0x80000000, 0 }, { 0x20000, 0 },
        { 0xFFFFFFFF, 1 }, { 0xFFFFFFFF, 0x8001 }, { 0xFFFFFFFE, 0x8001 }, { 0x8001, 0xFFFFFFFF }, { 0x8001, 0xFFFFFFFE }, { 0x18001, 0 }, { 0x18002, 0 },
    };
    static const UINT get_ranges[][2] = { { 0xFFFFFFFF, 0 }, { 0x8005, 0x8001 }, { 0xFFFF, 0xFFFF }, { 0, 0xFFFF }, { 0x8003, 0x8004 }, { 0, 0xFFFFFFFF }, { 0x8004, 0x8003 }, { 1, 0 },
        { 0xFFFFFFFF, 0xFFFFFFFF }, { 0xFFFFFFFF, 1 }, { 0xFFFFFFFE, 0 }, { 0x80000000, 0 }, { 0x20000, 0 }, { 0x10000, 0 }, { 0x1FFFF, 0 }, { 0, 0x20000 }, { 0, 0xFFFFFFFE }, { 0x8001, 0xFFFFFFFF },
        { 0x8001, 0 }, { 0x8002, 0 }, { 0x8003, 0 }, { 0x8004, 0 }, { 0x10000, 0x1FFFF }, { 0x8000, 0x20000 }, { 0x20000, 0x8002 }, { 0x7FFFFFFF, 0 }, { 0, 0x80000000 } };
    HWND w = plain_window(range_proc, "gui2366_range", WS_POPUP | WS_VISIBLE, NULL, 0);
    int i;
    char what[64];
    SetForegroundWindow(w);
    SetFocus(w);
    pump(200);
    printf("range the window is the foreground window=%d has the focus=%d\n", GetForegroundWindow() == w, GetFocus() == w);
    for (i = 0; i < (int)(sizeof ranges / sizeof ranges[0]); i++) range_case(w, ranges[i][0], ranges[i][1], FALSE);
    range_case(w, 0, 0, TRUE);
    range_case(w, 0x101, 0x100, TRUE);
    range_case(w, 0x100, 0x101, TRUE);
    range_case(w, 0x8001, 0x8001, TRUE);
    range_sent_case(w, 0, 0);
    range_sent_case(w, 5, 1);
    range_sent_case(w, 0xFFFF, 0xFFFF);
    range_sent_case(w, 0x8001, 0x8001);
    for (i = 0; i < (int)(sizeof get_ranges / sizeof get_ranges[0]); i++) {
        sprintf(what, "%#x..%#x", get_ranges[i][0], get_ranges[i][1]);
        get_case("getrange", what, 0, get_ranges[i][0], get_ranges[i][1], 3);
    }
    DestroyWindow(w);
}

/* ── cancelmenu: MN_GETHMENU and WM_CANCELMODE with a popup tracked ── */

enum { CM_NOTHING, CM_POST_OWNER, CM_SEND_OWNER, CM_POST_MENU, CM_SEND_MENU, CM_POST_OTHER, CM_SEND_OTHER, CM_POST_CHILD, CM_SEND_CHILD, CM_DEF_OWNER, CM_RELEASE, CM_ENDMENU, CM_POST_THREAD };
enum { CM_AT_TIMER, CM_AT_IDLE, CM_AT_EVERY_IDLE };

static HWND cm_owner, cm_other, cm_child;
static HMENU cm_top, cm_sub, cm_bar;
static int cm_action, cm_where, cm_swallow, cm_open_sub;
static int cm_ticks, cm_acted, cm_ticks_after, cm_idles, cm_idles_after, cm_log, cm_in_loop, cm_ended_by_probe;

static const char *cm_menu_name(HMENU m)
{
    return m == NULL ? "NULL" : m == cm_top ? "top" : m == cm_sub ? "sub" : m == cm_bar ? "bar" : "other";
}

static const char *cm_window_name(HWND w)
{
    return w == NULL ? "NULL" : w == cm_owner ? "owner" : w == cm_other ? "other window" : w == cm_child ? "child" : "another";
}

static void cm_look(const char *when)
{
    HWND mw = NULL;
    int n = 0;
    char line[400] = "", one[80];
    while ((mw = FindWindowExA(NULL, mw, "#32768", NULL)) != NULL && n < 6) {
        HMENU h;
        if (GetWindowThreadProcessId(mw, NULL) != GetCurrentThreadId()) continue;
        h = (HMENU)SendMessageA(mw, MN_GETHMENU, 0, 0);
        sprintf(one, " [MN_GETHMENU=%s visible=%d]", cm_menu_name(h), IsWindowVisible(mw));
        strcat(line, one);
        n++;
    }
    printf("cancelmenu   %s: menu windows of the thread=%d%s capture=%s\n", when, n, line, cm_window_name(GetCapture()));
}

static HWND cm_menu_window(void)
{
    HWND mw = NULL;
    while ((mw = FindWindowExA(NULL, mw, "#32768", NULL)) != NULL) {
        if (GetWindowThreadProcessId(mw, NULL) == GetCurrentThreadId() && IsWindowVisible(mw)) return mw;
    }
    return NULL;
}

static void cm_act(void)
{
    HWND mw = cm_menu_window();
    LRESULT r = 0;
    BOOL ok = TRUE;
    cm_acted++;
    if (cm_acted == 1) {
        cm_look("before");
        SetLastError(MARK);
        r = SendMessageA(cm_owner, MN_GETHMENU, 0, 0);
        printf("cancelmenu   MN_GETHMENU to the owner: zero=%d err=%#lx; to the other window: zero=%d\n", r == 0, GetLastError(), SendMessageA(cm_other, MN_GETHMENU, 0, 0) == 0);
    }
    SetLastError(MARK);
    switch (cm_action) {
    case CM_POST_OWNER: ok = PostMessageA(cm_owner, WM_CANCELMODE, 0, 0); break;
    case CM_SEND_OWNER: r = SendMessageA(cm_owner, WM_CANCELMODE, 0, 0); break;
    case CM_POST_MENU: ok = PostMessageA(mw, WM_CANCELMODE, 0, 0); break;
    case CM_SEND_MENU: r = SendMessageA(mw, WM_CANCELMODE, 0, 0); break;
    case CM_POST_OTHER: ok = PostMessageA(cm_other, WM_CANCELMODE, 0, 0); break;
    case CM_SEND_OTHER: r = SendMessageA(cm_other, WM_CANCELMODE, 0, 0); break;
    case CM_POST_CHILD: ok = PostMessageA(cm_child, WM_CANCELMODE, 0, 0); break;
    case CM_SEND_CHILD: r = SendMessageA(cm_child, WM_CANCELMODE, 0, 0); break;
    case CM_DEF_OWNER: r = DefWindowProcA(cm_owner, WM_CANCELMODE, 0, 0); break;
    case CM_RELEASE: ok = ReleaseCapture(); break;
    case CM_ENDMENU: ok = EndMenu(); break;
    case CM_POST_THREAD: ok = PostThreadMessageA(GetCurrentThreadId(), WM_CANCELMODE, 0, 0); break;
    }
    if (cm_acted == 1) {
        printf("cancelmenu   the action: ok=%d result=%d err=%#lx menu window found=%d\n", ok, (int)r, GetLastError(), mw != NULL);
        cm_look("right after the action");
    }
}

static LRESULT CALLBACK cm_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    char buf[32];
    if (!cm_log) return DefWindowProcA(w, msg, wp, lp);
    if (w != cm_owner) {
        if (msg == WM_CANCELMODE || msg == WM_CAPTURECHANGED) printf("cancelmenu   %s: %s\n", cm_window_name(w), message_name(msg, buf));
        return DefWindowProcA(w, msg, wp, lp);
    }
    switch (msg) {
    case WM_TIMER:
        cm_ticks++;
        if (cm_acted && cm_in_loop) {
            cm_ticks_after++;
            if (cm_ticks_after == 1) cm_look("a timer tick later");
            if (cm_ticks_after == 10) {
                printf("cancelmenu   still tracked 10 ticks later: EndMenu\n");
                cm_ended_by_probe = 1;
                EndMenu();
            }
        }
        if (!cm_acted && cm_in_loop && cm_where == CM_AT_TIMER && cm_ticks >= 4) cm_act();
        return 0;
    case WM_ENTERIDLE:
        if (wp != MSGF_MENU) break;
        cm_idles++;
        if (cm_acted) cm_idles_after++;
        if (cm_idles == 1 && cm_open_sub) {
            PostMessageA(w, WM_KEYDOWN, VK_DOWN, 0);
            PostMessageA(w, WM_KEYDOWN, VK_RIGHT, 0);
        }
        if (cm_where == CM_AT_IDLE && cm_idles == 1) cm_act();
        if (cm_where == CM_AT_EVERY_IDLE && cm_idles < 5) cm_act();
        return 0;
    case WM_CANCELMODE:
        printf("cancelmenu   owner: WM_CANCELMODE%s\n", cm_swallow ? " (not given to DefWindowProc)" : "");
        if (cm_swallow) return 0;
        break;
    case WM_CAPTURECHANGED:
        printf("cancelmenu   owner: WM_CAPTURECHANGED to=%s\n", cm_window_name((HWND)lp));
        break;
    case WM_ENTERMENULOOP:
    case WM_EXITMENULOOP:
        printf("cancelmenu   owner: %s popup=%d\n", message_name(msg, buf), (int)wp);
        break;
    case WM_INITMENUPOPUP:
    case WM_UNINITMENUPOPUP:
        printf("cancelmenu   owner: %s %s\n", message_name(msg, buf), cm_menu_name((HMENU)wp));
        break;
    case WM_MENUSELECT:
        printf("cancelmenu   owner: WM_MENUSELECT item=%#x flags=%#x %s\n", (unsigned)LOWORD(wp), (unsigned)HIWORD(wp), cm_menu_name((HMENU)lp));
        break;
    case WM_COMMAND:
        printf("cancelmenu   owner: WM_COMMAND %#x\n", (unsigned)wp);
        break;
    }
    return DefWindowProcA(w, msg, wp, lp);
}

static void cm_reset(int action, int where, int swallow, int open_sub)
{
    cm_action = action;
    cm_where = where;
    cm_swallow = swallow;
    cm_open_sub = open_sub;
    cm_ticks = cm_acted = cm_ticks_after = cm_idles = cm_idles_after = cm_ended_by_probe = 0;
}

static void cm_case(const char *what, int action, int where, int swallow, int open_sub, UINT flags)
{
    int ret;
    DWORD err;
    cm_reset(action, where, swallow, open_sub);
    cm_top = CreatePopupMenu();
    cm_sub = CreatePopupMenu();
    AppendMenuA(cm_top, MF_POPUP | MF_STRING, (UINT_PTR)cm_sub, "sub");
    AppendMenuA(cm_top, MF_STRING, 0x77, "second");
    AppendMenuA(cm_sub, MF_STRING, 0x4567, "leaf");
    printf("cancelmenu %s:\n", what);
    SetTimer(cm_owner, 1, 50, NULL);
    cm_log = cm_in_loop = 1;
    SetLastError(MARK);
    ret = (int)TrackPopupMenu(cm_top, flags, 100, 100, 0, cm_owner, NULL);
    err = GetLastError();
    cm_in_loop = 0;
    printf("cancelmenu %s: TrackPopupMenu=%d err=%#lx ended by the probe=%d timer ticks after the action=%d actions=%d idles after the first action=%s\n", what, ret, err, cm_ended_by_probe, cm_ticks_after, cm_acted,
           cm_idles_after == 0 ? "none" : cm_idles_after == 1 ? "one" : "more");
    KillTimer(cm_owner, 1);
    pump(120);
    cm_look("afterwards");
    cm_log = 0;
    DestroyMenu(cm_top);
}

static void cm_bar_case(const char *what, int action)
{
    HWND popup_owner = cm_owner, w;
    HMENU file;
    LRESULT r;
    w = plain_window(cm_proc, "gui2366_cm", WS_OVERLAPPEDWINDOW | WS_VISIBLE, NULL, 0);
    cm_bar = CreateMenu();
    file = CreatePopupMenu();
    AppendMenuA(file, MF_STRING, 0x88, "Open");
    AppendMenuA(cm_bar, MF_POPUP | MF_STRING, (UINT_PTR)file, "&File");
    SetMenu(w, cm_bar);
    SetForegroundWindow(w);
    pump(100);
    cm_owner = w;
    cm_top = file;
    cm_sub = NULL;
    cm_reset(action, CM_AT_TIMER, 0, 0);
    printf("cancelmenu %s:\n", what);
    SetTimer(w, 1, 50, NULL);
    cm_log = cm_in_loop = 1;
    r = SendMessageA(w, WM_SYSCOMMAND, SC_KEYMENU, 'f');
    cm_in_loop = 0;
    printf("cancelmenu %s: WM_SYSCOMMAND SC_KEYMENU gave %d ended by the probe=%d timer ticks after the action=%d\n", what, (int)r, cm_ended_by_probe, cm_ticks_after);
    KillTimer(w, 1);
    pump(120);
    cm_look("afterwards");
    cm_log = 0;
    cm_owner = popup_owner;
    DestroyWindow(w);
}

static void cancelmenu(void)
{
    cm_owner = plain_window(cm_proc, "gui2366_cm", WS_POPUP | WS_VISIBLE, NULL, 0);
    cm_other = plain_window(cm_proc, "gui2366_cm", WS_POPUP | WS_VISIBLE, NULL, 0);
    cm_child = plain_window(cm_proc, "gui2366_cm", WS_CHILD | WS_VISIBLE, cm_owner, 0);
    SetForegroundWindow(cm_owner);
    pump(100);
    cm_case("nothing done", CM_NOTHING, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE posted to the owner", CM_POST_OWNER, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE posted to the owner, no TPM_RETURNCMD", CM_POST_OWNER, CM_AT_TIMER, 0, 0, 0);
    cm_case("WM_CANCELMODE posted to the owner, TPM_NONOTIFY", CM_POST_OWNER, CM_AT_TIMER, 0, 0, TPM_RETURNCMD | TPM_NONOTIFY);
    cm_case("WM_CANCELMODE sent to the owner", CM_SEND_OWNER, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE posted to the owner, which keeps it", CM_POST_OWNER, CM_AT_TIMER, 1, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE sent to the owner, which keeps it", CM_SEND_OWNER, CM_AT_TIMER, 1, 0, TPM_RETURNCMD);
    cm_case("DefWindowProc(owner, WM_CANCELMODE) called", CM_DEF_OWNER, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE posted to the menu's window", CM_POST_MENU, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE sent to the menu's window", CM_SEND_MENU, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE posted to another window of the thread", CM_POST_OTHER, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE sent to another window of the thread", CM_SEND_OTHER, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE posted to the owner's child", CM_POST_CHILD, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE sent to the owner's child", CM_SEND_CHILD, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE posted to the thread", CM_POST_THREAD, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("ReleaseCapture", CM_RELEASE, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("EndMenu", CM_ENDMENU, CM_AT_TIMER, 0, 0, TPM_RETURNCMD);
    cm_case("EndMenu, no TPM_RETURNCMD", CM_ENDMENU, CM_AT_TIMER, 0, 0, 0);
    cm_case("WM_CANCELMODE posted to the owner from the first WM_ENTERIDLE", CM_POST_OWNER, CM_AT_IDLE, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE sent to the owner from the first WM_ENTERIDLE", CM_SEND_OWNER, CM_AT_IDLE, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE posted to the owner from every WM_ENTERIDLE", CM_POST_OWNER, CM_AT_EVERY_IDLE, 0, 0, TPM_RETURNCMD);
    cm_case("WM_CANCELMODE posted to the owner from every WM_ENTERIDLE, which keeps it", CM_POST_OWNER, CM_AT_EVERY_IDLE, 1, 0, TPM_RETURNCMD);
    cm_case("the submenu open, WM_CANCELMODE posted to the owner", CM_POST_OWNER, CM_AT_TIMER, 0, 1, TPM_RETURNCMD);
    cm_case("the submenu open, WM_CANCELMODE sent to the menu's window", CM_SEND_MENU, CM_AT_TIMER, 0, 1, TPM_RETURNCMD);
    cm_bar_case("a menu bar's popup, WM_CANCELMODE posted to the owner", CM_POST_OWNER);
    cm_bar_case("a menu bar's popup, WM_CANCELMODE sent to the menu's window", CM_SEND_MENU);
    DestroyWindow(cm_other);
    DestroyWindow(cm_owner);
}

/* ── winword: GetWindowWord / SetWindowWord ── */

static int word_log;
static char word_seen[400];

static LRESULT CALLBACK word_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    char buf[32];
    if (word_log && strlen(word_seen) < 340) {
        strcat(word_seen, " ");
        strcat(word_seen, message_name(msg, buf));
    }
    return DefWindowProcA(w, msg, wp, lp);
}

static void winword(void)
{
    static const int negative[] = { GWLP_WNDPROC, GWLP_HINSTANCE, GWLP_HWNDPARENT, GWLP_ID, GWL_STYLE, GWL_EXSTYLE, GWLP_USERDATA, -1, -2, -3, -5, -7, -10, -14, -18, -19, -22, -24, -30, -32768 };
    static const int offsets[] = { 0, 1, 2, 4, 9, 10, 11, 12, 13, 100 };
    HWND parent = plain_window(DefWindowProcA, "gui2366_wordparent", WS_POPUP, NULL, 0);
    HWND w = plain_window(word_proc, "gui2366_word", WS_CHILD, parent, 12);
    int i;
    SetWindowLongPtrA(w, GWLP_ID, 0x1234);
    SetWindowLongPtrA(w, GWLP_USERDATA, 0x5678abcd);
    for (i = 0; i < (int)(sizeof negative / sizeof negative[0]); i++) {
        int index = negative[i];
        LONG_PTR before, after;
        DWORD before_err, get_err, set_err;
        WORD got, old;
        SetLastError(MARK);
        before = GetWindowLongPtrA(w, index);
        before_err = GetLastError();
        SetLastError(MARK);
        got = GetWindowWord(w, index);
        get_err = GetLastError();
        word_seen[0] = 0;
        word_log = 1;
        SetLastError(MARK);
        old = SetWindowWord(w, index, 0xbeef);
        set_err = GetLastError();
        word_log = 0;
        after = GetWindowLongPtrA(w, index);
        printf("winword %d: GetWindowLongPtr err=%#lx; GetWindowWord is the value's low word=%d zero=%d err=%#lx; SetWindowWord(0xbeef) gave the old low word=%d zero=%d err=%#lx; after: the value changed=%d its low word is 0xbeef=%d the rest changed=%d; messages:%s\n",
               index, before_err, got == (WORD)before, got == 0, get_err, old == (WORD)before, old == 0, set_err, after != before, (WORD)after == 0xbeef,
               (after & ~(LONG_PTR)0xffff) != (before & ~(LONG_PTR)0xffff), word_seen[0] ? word_seen : " none");
        if (after != before) SetWindowLongPtrA(w, index, before);
    }
    for (i = 0; i < (int)(sizeof offsets / sizeof offsets[0]); i++) {
        int index = offsets[i];
        DWORD get_err, set_err;
        WORD got, old;
        SetWindowLongA(w, 0, 0x44332211);
        SetWindowLongA(w, 4, 0x88776655);
        SetWindowLongA(w, 8, 0xccbbaa99);
        SetLastError(MARK);
        got = GetWindowWord(w, index);
        get_err = GetLastError();
        SetLastError(MARK);
        old = SetWindowWord(w, index, 0xbeef);
        set_err = GetLastError();
        printf("winword offset %d of 12 extra bytes 11 22 .. cc: GetWindowWord=%#x err=%#lx; SetWindowWord(0xbeef)=%#x err=%#lx; then the longs at 0, 4, 8: %#lx %#lx %#lx\n", index, got, get_err, old, set_err,
               (unsigned long)GetWindowLongA(w, 0), (unsigned long)GetWindowLongA(w, 4), (unsigned long)GetWindowLongA(w, 8));
    }
    SetLastError(MARK);
    printf("winword no window: GetWindowWord=%#x err=%#lx\n", GetWindowWord((HWND)(INT_PTR)0x00abcde0, 0), GetLastError());
    SetLastError(MARK);
    printf("winword no window: SetWindowWord=%#x err=%#lx\n", SetWindowWord((HWND)(INT_PTR)0x00abcde0, 0, 1), GetLastError());
    DestroyWindow(w);
    DestroyWindow(parent);
}

/* ── badproc: a window procedure that is no code ── */

#define BAD_PROC ((LONG_PTR)0xdeadbeef)

static int bad_return, bad_calls;
static HWND bad_window;

static LONG CALLBACK bad_handler(EXCEPTION_POINTERS *x)
{
    EXCEPTION_RECORD *r = x->ExceptionRecord;
    CONTEXT *c = x->ContextRecord;
    HWND hwnd;
    UINT msg;
    char buf[32];
    if (r->ExceptionCode != EXCEPTION_ACCESS_VIOLATION) return EXCEPTION_CONTINUE_SEARCH;
    if ((ULONG_PTR)r->ExceptionAddress != (ULONG_PTR)0xdeadbeef) {
        printf("badproc   an access violation elsewhere\n");
        return EXCEPTION_CONTINUE_SEARCH;
    }
#ifdef _WIN64
    hwnd = (HWND)c->Rcx;
    msg = (UINT)c->Rdx;
#else
    hwnd = ((HWND *)(ULONG_PTR)c->Esp)[1];
    msg = ((UINT *)(ULONG_PTR)c->Esp)[2];
#endif
    bad_calls++;
    printf("badproc   called at 0xdeadbeef: %s for the window=%d\n", message_name(msg, buf), hwnd == bad_window);
    if (!bad_return) return EXCEPTION_CONTINUE_SEARCH;
#ifdef _WIN64
    c->Rip = *(DWORD64 *)c->Rsp;
    c->Rsp += 8;
    c->Rax = 0;
#else
    c->Eip = *(DWORD *)(ULONG_PTR)c->Esp;
    c->Esp += 4 + 16;
    c->Eax = 0;
#endif
    return EXCEPTION_CONTINUE_EXECUTION;
}

static int bad_filter(DWORD code, const char *what)
{
    printf("badproc %s: exception %#lx reached the caller\n", what, code);
    return EXCEPTION_EXECUTE_HANDLER;
}

static void bad_step(const char *what, const char *step, HWND w)
{
    MSG m;
    LRESULT r = 0;
    DWORD err;
    char label[120];
    int before = bad_calls;
    sprintf(label, "%s, %s", what, step);
    SetLastError(MARK);
    __try {
        if (!strcmp(step, "send")) r = SendMessageA(w, WM_NULL, 0, 0);
        else if (!strcmp(step, "post")) {
            PostMessageA(w, WM_APP + 1, 0, 0);
            if (PeekMessageA(&m, w, WM_APP + 1, WM_APP + 1, PM_REMOVE)) r = DispatchMessageA(&m);
        }
        else if (!strcmp(step, "text")) r = SetWindowTextA(w, "text");
        else if (!strcmp(step, "show")) r = ShowWindow(w, SW_SHOWNA);
        else if (!strcmp(step, "destroy")) r = DestroyWindow(w);
    } __except (bad_filter(GetExceptionCode(), label)) {
        r = -1;
    }
    err = GetLastError();
    printf("badproc %s: result=%d err=%#lx calls=%d; IsWindow=%d\n", label, (int)r, err, bad_calls - before, IsWindow(w));
}

static void bad_window_case(const char *what, const char *step, BOOL wide)
{
    static const char *steps[] = { "send", "post", "text", "show", "destroy" };
    HWND w = plain_window(DefWindowProcA, "gui2366_bad", WS_POPUP, NULL, 0);
    LONG_PTR old, back, good = GetWindowLongPtrA(w, GWLP_WNDPROC);
    DWORD err;
    int i;
    bad_window = w;
    SetLastError(MARK);
#ifdef _WIN64
    old = wide ? SetWindowLongPtrW(w, GWLP_WNDPROC, BAD_PROC) : SetWindowLongPtrA(w, GWLP_WNDPROC, BAD_PROC);
#else
    old = wide ? SetWindowLongW(w, GWLP_WNDPROC, (LONG)BAD_PROC) : SetWindowLongA(w, GWLP_WNDPROC, (LONG)BAD_PROC);
#endif
    err = GetLastError();
    back = wide ? GetWindowLongPtrW(w, GWLP_WNDPROC) : GetWindowLongPtrA(w, GWLP_WNDPROC);
    printf("badproc %s: the set gave the old procedure=%d zero=%d err=%#lx; read back is 0xdeadbeef=%d; IsWindow=%d\n", what, old == good, old == 0, err, (ULONG_PTR)back == (ULONG_PTR)0xdeadbeef, IsWindow(w));
    if (!strcmp(step, "restore")) {
        SetWindowLongPtrA(w, GWLP_WNDPROC, good);
        bad_step(what, "send", w);
        bad_step(what, "destroy", w);
        return;
    }
    for (i = 0; i < 5; i++)
        if (!strcmp(step, "all") || !strcmp(step, steps[i])) bad_step(what, steps[i], w);
    if (IsWindow(w)) {
        SetWindowLongPtrA(w, GWLP_WNDPROC, good);
        DestroyWindow(w);
    }
}

static void badproc(const char *arg)
{
    char mode[16] = "", step[16] = "";
    char what[64];
    sscanf(arg, "badproc:%15[^:]:%15s", mode, step);
    bad_return = !strcmp(mode, "return");
    AddVectoredExceptionHandler(1, bad_handler);
    sprintf(what, "%s %s A", mode, step);
    bad_window_case(what, step, FALSE);
    sprintf(what, "%s %s W", mode, step);
    bad_window_case(what, step, TRUE);
}

int main(int argc, char **argv)
{
    const char *s = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    if (!strcmp(s, "getwindow")) getwindow();
    else if (!strcmp(s, "range")) range();
    else if (!strcmp(s, "cancelmenu")) cancelmenu();
    else if (!strcmp(s, "winword")) winword();
    else if (!strncmp(s, "badproc:", 8)) badproc(s);
    else {
        printf("unknown section\n");
        return 2;
    }
    return 0;
}
