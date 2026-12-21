/* Whether a tooltip asks for the pointer leaving a tool's window
 * (TrackMouseEvent TME_LEAVE), for which tools and when, and what
 * becomes of the program's own request on the same window (#1293).
 *
 * tip1280.c found version 6's tooltip getting WM_MOUSELEAVE on a
 * TTF_SUBCLASS tool's window ("pane") when the pointer left it, a window
 * relaying by hand none, version 5 none. This asks TrackMouseEvent
 * (TME_QUERY) what is tracked after each mouse message the pane gets
 * (the tooltip has seen it first: the subclass relays before the pane's
 * procedure runs, the relaying pane relays before it asks) and after
 * each step: the flags, the window, the hover time. Tools: rect tools 1
 * and 2 of the pane, and a second window ("pane2") as a TTF_IDISHWND
 * tool of the parent. The pointer moves (SetCursorPos, messages pumped)
 * into the pane off its tools, into tool 1 and off before the tip shows,
 * into 1 and 2 until it shows, into pane2 and off it, into 1 while the
 * tooltip is inactive, then TTM_DELTOOLW of the tool under it.
 *
 * Each with every tool TTF_SUBCLASS, and with the pane relaying
 * (TTM_RELAYEVENT); each with the program asking nothing itself, asking
 * TME_LEAVE at each WM_MOUSEMOVE, and asking TME_LEAVE | TME_HOVER
 * (10 s, so it never comes) at each.
 *
 *   cl /nologo /W3 tip1293.c user32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetip1293v6.exe tip1293.c user32.lib comctl32.lib
 *
 * Without TB_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef TB_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top, pane, pane2, tipwnd;
static int relaying, logging, asks;

static const char *who(HWND h) {
    if (!h) return "0";
    if (h == top) return "parent";
    if (h == pane) return "pane";
    if (h == pane2) return "pane2";
    if (h == tipwnd) return "tip";
    return "other";
}

/* TrackMouseEvent(TME_QUERY): what is tracked now. */
static void tracking(void) {
    TRACKMOUSEEVENT t;
    memset(&t, 0, sizeof t);
    t.cbSize = sizeof t;
    t.dwFlags = TME_QUERY;
    BOOL ok = TrackMouseEvent(&t);
    printf("tracking %d flags %#x hwnd %s hover %u", ok, (unsigned)t.dwFlags, who(t.hwndTrack), (unsigned)t.dwHoverTime);
}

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

static LRESULT CALLBACK top_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY && logging) {
        NMHDR *n = (NMHDR *)lp;
        if (n->hwndFrom == tipwnd && (n->code == TTN_SHOW || n->code == TTN_POP))
            printf("    parent %s id %s\n", n->code == TTN_SHOW ? "TTN_SHOW" : "TTN_POP", who((HWND)n->idFrom));
    }
    if (logging && (msg == WM_MOUSELEAVE || msg == WM_MOUSEHOVER || msg == WM_NCMOUSELEAVE))
        printf("    parent message %#x\n", msg);
    if (msg == WM_DESTROY) PostQuitMessage(0);
    return DefWindowProcW(h, msg, wp, lp);
}

static LRESULT CALLBACK pane_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY && ((NMHDR *)lp)->hwndFrom == tipwnd) {
        int code = (int)((NMHDR *)lp)->code;
        if (logging && (code == TTN_SHOW || code == TTN_POP))
            printf("    %s %s id %d\n", who(h), code == TTN_SHOW ? "TTN_SHOW" : "TTN_POP", (int)((NMHDR *)lp)->idFrom);
        return 0;
    }
    if (relaying && tipwnd && ((msg >= WM_MOUSEFIRST && msg <= WM_MOUSELAST) || msg == WM_MOUSELEAVE)) {
        MSG m = {h, msg, wp, lp};
        SendMessageW(tipwnd, TTM_RELAYEVENT, 0, (LPARAM)&m);
    }
    if (logging && msg == WM_MOUSEMOVE) {
        printf("    %s message 0x200 (%d, %d); ", who(h), (int)(short)LOWORD(lp), (int)(short)HIWORD(lp));
        tracking();
        printf("\n");
    } else if (logging && (msg == WM_MOUSELEAVE || msg == WM_MOUSEHOVER || msg == WM_NCMOUSELEAVE)) {
        printf("    %s message %#x; ", who(h), msg);
        tracking();
        printf("\n");
    }
    if (msg == WM_MOUSEMOVE && asks) {
        TRACKMOUSEEVENT t;
        memset(&t, 0, sizeof t);
        t.cbSize = sizeof t;
        t.dwFlags = asks == 1 ? TME_LEAVE : TME_LEAVE | TME_HOVER;
        t.hwndTrack = h;
        t.dwHoverTime = 10000;
        TrackMouseEvent(&t);
    }
    return DefWindowProcW(h, msg, wp, lp);
}

static void state(const char *when) {
    printf("  %s: tip %s; current %d; ", when, IsWindowVisible(tipwnd) ? "shown" : "hidden", (int)SendMessageW(tipwnd, TTM_GETCURRENTTOOLW, 0, 0));
    tracking();
    printf("\n");
    fflush(stdout);
}

static void move(const char *what, HWND in, int x, int y, int wait) {
    POINT s = {x, y};
    ClientToScreen(in, &s);
    printf(" %s: pointer to (%d, %d) of %s\n", what, x, y, who(in));
    fflush(stdout);
    logging = 1;
    SetCursorPos(s.x, s.y);
    spin(40);
    logging = 0;
    state("after the move");
    if (wait) {
        logging = 1;
        spin(wait);
        logging = 0;
        state("after the wait");
    }
}

static void sent(const char *what, UINT msg, WPARAM wp, LPARAM lp) {
    printf(" %s\n", what);
    fflush(stdout);
    logging = 1;
    LRESULT r = SendMessageW(tipwnd, msg, wp, lp);
    spin(40);
    logging = 0;
    printf("  -> %d\n", (int)r);
    state("after it");
}

static void add(UINT flags, HWND owner, UINT_PTR id, RECT r, const WCHAR *text) {
    TTTOOLINFOW ti;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V2_SIZE;
    ti.uFlags = flags;
    ti.hwnd = owner;
    ti.uId = id;
    ti.rect = r;
    ti.lpszText = (LPWSTR)text;
    printf("  TTM_ADDTOOLW -> %d\n", (int)SendMessageW(tipwnd, TTM_ADDTOOLW, 0, (LPARAM)&ti));
}

static void run(int subclass, int ask) {
    static const char *const asking[] = {"asking nothing", "asking TME_LEAVE", "asking TME_LEAVE | TME_HOVER"};
    UINT sub = subclass ? TTF_SUBCLASS : 0;
    printf("%s, the program %s:\n", subclass ? "every tool TTF_SUBCLASS" : "the panes relay", asking[ask]);
    relaying = !subclass;
    asks = ask;
    SetCursorPos(5, 5);
    spin(200);
    tipwnd = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, 0, WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, top, 0, 0, 0);
    SendMessageW(tipwnd, TTM_SETDELAYTIME, TTDT_INITIAL, 500);
    SendMessageW(tipwnd, TTM_SETDELAYTIME, TTDT_RESHOW, 100);
    SendMessageW(tipwnd, TTM_SETDELAYTIME, TTDT_AUTOPOP, 5000);
    RECT r1 = {10, 10, 60, 40}, r2 = {150, 10, 200, 40}, none = {0, 0, 0, 0};
    add(sub, pane, 1, r1, L"One");
    add(sub, pane, 2, r2, L"Two");
    add(sub | TTF_IDISHWND, top, (UINT_PTR)pane2, none, L"Pane 2");
    state("start");
    move("in the pane alone", pane, 250, 80, 0);
    move("in 1", pane, 20, 15, 0);
    move("off the pane", pane, 20, -30, 900);
    move("in 1", pane, 20, 15, 900);
    move("in 2", pane, 170, 20, 900);
    move("in the pane alone", pane, 250, 80, 900);
    move("in pane2", pane2, 30, 30, 900);
    move("off pane2", pane2, 30, -30, 900);
    sent("TTM_ACTIVATE FALSE", TTM_ACTIVATE, FALSE, 0);
    move("in 1", pane, 20, 15, 900);
    sent("TTM_ACTIVATE TRUE", TTM_ACTIVATE, TRUE, 0);
    move("within 1", pane, 21, 16, 900);
    {
        TTTOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        ti.hwnd = pane;
        ti.uId = 1;
        sent("TTM_DELTOOLW 1", TTM_DELTOOLW, 0, (LPARAM)&ti);
    }
    move("off the pane", pane, 20, -30, 900);
    DestroyWindow(tipwnd);
    tipwnd = 0;
    SetCursorPos(5, 5);
    spin(200);
}

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(300000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

int wmain(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES};
    WNDCLASSW wc = {0};
    CreateThread(0, 0, watchdog, 0, 0, 0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"Tip1293";
    RegisterClassW(&wc);
    wc.lpfnWndProc = pane_proc;
    wc.lpszClassName = L"Tip1293Pane";
    RegisterClassW(&wc);
    top = CreateWindowExW(WS_EX_TOPMOST, L"Tip1293", L"Tip1293", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 600, 300, 0, 0, 0, 0);
    SetForegroundWindow(top);
    pane = CreateWindowExW(0, L"Tip1293Pane", L"", WS_CHILD | WS_VISIBLE, 10, 50, 300, 100, top, (HMENU)7, 0, 0);
    pane2 = CreateWindowExW(0, L"Tip1293Pane", L"", WS_CHILD | WS_VISIBLE, 350, 50, 100, 100, top, (HMENU)8, 0, 0);
    printf("comctl32 %s\n",
#ifdef TB_V6
           "6"
#else
           "5"
#endif
    );
    for (int subclass = 1; subclass >= 0; subclass--)
        for (int ask = 0; ask < 3; ask++)
            run(subclass, ask);
    printf("done\n");
    return 0;
}
