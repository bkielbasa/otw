/* Which tool a plain tooltip calls current and which TTM_HITTEST finds
 * (#1280).
 *
 * tip1266.c found a toolbar's tooltip giving TTM_GETCURRENTTOOLW the
 * tool under the pointer before its tip shows and after a click hid it,
 * and TTM_HITTESTW the toolbar's own TTF_IDISHWND tool (the first) at a
 * button unless that button's tip showed. This asks the same of a plain
 * tooltip whose tools overlap: on a child window ("pane"), rect tool 1
 * (added with the whole TTTOOLINFOW), the pane itself (TTF_IDISHWND),
 * rect tool 2 over part of 1, rect tool 3 apart. The pointer moves
 * (SetCursorPos, messages pumped) into each, a click, TTM_POP,
 * TTM_ACTIVATE, a relayed WM_MOUSELEAVE and the pointer leaving the
 * pane. After each: whether the tip shows, TTM_GETCURRENTTOOLW with a
 * TOOLINFO and without (its answer), TTM_HITTESTW at a point in each
 * tool, in two, in the pane alone and off it.
 *
 * Four times: the pane relaying its mouse messages (TTM_RELAYEVENT)
 * itself, then every tool TTF_SUBCLASS and the pane relaying nothing,
 * then (relaying) tool 1 added with a V2 TTTOOLINFOW and a tool 4 with
 * the whole one, then the pane's tool owned by the pane (as a toolbar's
 * own tool is) and added first, then that with the other tools' text a
 * callback, then with their rects given by TTM_NEWTOOLRECTW. Part 2:
 * TTM_HITTESTW on a toolbar's own tooltip and on one of ours given the
 * same tools.
 *
 *   cl /nologo /W3 tip1280.c user32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetip1280v6.exe tip1280.c user32.lib comctl32.lib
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

#ifndef WM_MOUSELEAVE
#define WM_MOUSELEAVE 0x2A3
#endif

static HWND top, pane, tipwnd;
static int relaying, logging;

static const char *who(HWND h) {
    if (!h) return "0";
    if (h == top) return "parent";
    if (h == pane) return "pane";
    if (h == tipwnd) return "tip";
    return "other";
}

static void print_ti(const TTTOOLINFOW *ti) {
    char id[32];
    HWND h = (HWND)ti->uId;
    if (ti->uId && (h == top || h == pane || h == tipwnd))
        snprintf(id, sizeof id, "%s", who(h));
    else
        snprintf(id, sizeof id, "%u", (unsigned)ti->uId);
    printf(" {size %u, flags %x, hwnd %s, id %s, rect (%d, %d, %d, %d)}", ti->cbSize, ti->uFlags, who(ti->hwnd), id,
           (int)ti->rect.left, (int)ti->rect.top, (int)ti->rect.right, (int)ti->rect.bottom);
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

static int answers;

static LRESULT CALLBACK top_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY && answers && ((NMHDR *)lp)->code == TTN_GETDISPINFOW) {
        NMTTDISPINFOW *d = (NMTTDISPINFOW *)lp;
        wsprintfW(d->szText, L"Tip %d", (int)d->hdr.idFrom);
        d->lpszText = d->szText;
        return 0;
    }
    if (msg == WM_NOTIFY && logging) {
        NMHDR *n = (NMHDR *)lp;
        if (n->hwndFrom == tipwnd) {
            const char *name = n->code == TTN_SHOW ? "TTN_SHOW" : n->code == TTN_POP ? "TTN_POP" : 0;
            if (name) printf("    parent %s id %s\n", name, (HWND)n->idFrom == pane ? "pane" : n->idFrom == 1 ? "1" : n->idFrom == 2 ? "2" : n->idFrom == 3 ? "3" : "other");
            else printf("    parent notify %d\n", (int)n->code);
        }
    }
    if (msg == WM_DESTROY) PostQuitMessage(0);
    return DefWindowProcW(h, msg, wp, lp);
}

static LRESULT CALLBACK pane_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    if (logging && ((msg >= WM_MOUSEFIRST && msg <= WM_MOUSELAST) || msg == WM_MOUSELEAVE)) {
        printf("    pane message %#x (%d, %d)\n", msg, (int)(short)LOWORD(lp), (int)(short)HIWORD(lp));
    } else if (logging && msg == WM_NOTIFY && ((NMHDR *)lp)->hwndFrom == tipwnd) {
        int code = (int)((NMHDR *)lp)->code;
        printf("    pane %s id %d\n", code == TTN_SHOW ? "TTN_SHOW" : code == TTN_POP ? "TTN_POP" : "notify", (int)((NMHDR *)lp)->idFrom);
    }
    if (msg == WM_NOTIFY && ((NMHDR *)lp)->code == TTN_GETDISPINFOW) {
        NMTTDISPINFOW *d = (NMTTDISPINFOW *)lp;
        wsprintfW(d->szText, L"Tip %d", (int)d->hdr.idFrom);
        d->lpszText = d->szText;
        return 0;
    }
    if (relaying && tipwnd && ((msg >= WM_MOUSEFIRST && msg <= WM_MOUSELAST) || msg == WM_MOUSELEAVE)) {
        MSG m = {h, msg, wp, lp};
        SendMessageW(tipwnd, TTM_RELAYEVENT, 0, (LPARAM)&m);
    }
    return DefWindowProcW(h, msg, wp, lp);
}

static const struct {
    const char *name;
    HWND *in;
    int x, y;
} points[] = {
    {"1", &pane, 20, 15},
    {"1+2", &pane, 50, 30},
    {"2", &pane, 80, 50},
    {"3", &pane, 170, 20},
    {"4", &pane, 230, 20},
    {"pane", &pane, 250, 80},
    {"off (-1, -1)", &pane, -1, -1},
    {"off (20, -30)", &pane, 20, -30},
    {"parent at 1", &top, 30, 65},
};

static void state(const char *when) {
    WCHAR buf[100];
    TTTOOLINFOW ti;
    TTHITTESTINFOW h;
    printf("  %s: tip %s", when, IsWindowVisible(tipwnd) ? "shown" : "hidden");
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V2_SIZE;
    ti.lpszText = buf;
    LRESULT current = SendMessageW(tipwnd, TTM_GETCURRENTTOOLW, 0, (LPARAM)&ti);
    printf("; current %d", (int)current);
    if (current) print_ti(&ti);
    printf("; without %d\n   ", (int)SendMessageW(tipwnd, TTM_GETCURRENTTOOLW, 0, 0));
    for (size_t i = 0; i < sizeof points / sizeof points[0]; i++) {
        memset(&h, 0, sizeof h);
        h.hwnd = *points[i].in;
        h.pt.x = points[i].x;
        h.pt.y = points[i].y;
        h.ti.cbSize = TTTOOLINFOW_V2_SIZE;
        h.ti.lpszText = buf;
        LRESULT hit = SendMessageW(tipwnd, TTM_HITTESTW, 0, (LPARAM)&h);
        printf(" hit %s %d", points[i].name, (int)hit);
        if (hit) print_ti(&h.ti);
        printf(";");
    }
    printf("\n");
    fflush(stdout);
}

static void move(const char *what, int x, int y, int wait) {
    POINT s = {x, y};
    ClientToScreen(pane, &s);
    printf(" %s: pointer to (%d, %d)\n", what, x, y);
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

static void wait(int ms) {
    logging = 1;
    spin(ms);
    logging = 0;
    state("after the wait");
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

static void add(UINT flags, UINT_PTR id, RECT r, const WCHAR *text, UINT size, HWND owner) {
    TTTOOLINFOW ti;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = size;
    ti.uFlags = flags;
    ti.hwnd = owner;
    ti.uId = id;
    ti.rect = r;
    ti.lpszText = (LPWSTR)text;
    printf("  TTM_ADDTOOLW -> %d\n", (int)SendMessageW(tipwnd, TTM_ADDTOOLW, 0, (LPARAM)&ti));
}

/* 0: every tool TTF_SUBCLASS; 1: the pane relays, the pane's tool its
 * parent's; 2: tool 1 the size of a V2 TTTOOLINFOW, one more (4) the
 * whole one's; 3: the pane's own tool its own and first. */
static void run(int variant) {
    int subclass = variant == 0;
    UINT sub = subclass ? TTF_SUBCLASS : 0;
    WCHAR buf[100];
    static const char *const names[] = {"every tool TTF_SUBCLASS", "the pane relays", "tool 1 V2, tool 4 V3", "the pane's tool its own, first",
        "the pane's tool its own, first; the others' text a callback", "the pane's tool its own, first; the others' rects given by TTM_NEWTOOLRECTW"};
    printf("%s:\n", names[variant]);
    relaying = !subclass;
    SetCursorPos(5, 5);
    spin(200);
    tipwnd = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, 0, WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, top, 0, 0, 0);
    SendMessageW(tipwnd, TTM_SETDELAYTIME, TTDT_INITIAL, 500);
    SendMessageW(tipwnd, TTM_SETDELAYTIME, TTDT_RESHOW, 100);
    SendMessageW(tipwnd, TTM_SETDELAYTIME, TTDT_AUTOPOP, 5000);
    RECT r1 = {10, 10, 60, 40}, r2 = {40, 20, 100, 60}, r3 = {150, 10, 200, 40}, none = {0, 0, 0, 0};
    RECT r4 = {210, 10, 260, 40};
    const WCHAR *t1 = L"One", *t2 = L"Two", *t3 = L"Three";
    if (variant == 4)
        t1 = t2 = t3 = LPSTR_TEXTCALLBACKW;
    if (variant >= 3)
        add(sub | TTF_IDISHWND, (UINT_PTR)pane, none, L"Pane", TTTOOLINFOW_V2_SIZE, pane);
    add(sub, 1, variant == 5 ? none : r1, t1, variant >= 2 ? TTTOOLINFOW_V2_SIZE : sizeof(TTTOOLINFOW), pane);
    if (variant < 3)
        add(sub | TTF_IDISHWND, (UINT_PTR)pane, none, L"Pane", TTTOOLINFOW_V2_SIZE, top);
    add(sub, 2, variant == 5 ? none : r2, t2, TTTOOLINFOW_V2_SIZE, pane);
    add(sub, 3, variant == 5 ? none : r3, t3, TTTOOLINFOW_V2_SIZE, pane);
    if (variant == 5) {
        RECT rs[3] = {r1, r2, r3};
        for (int i = 0; i < 3; i++) {
            TTTOOLINFOW ti;
            memset(&ti, 0, sizeof ti);
            ti.cbSize = TTTOOLINFOW_V2_SIZE;
            ti.hwnd = pane;
            ti.uId = i + 1;
            ti.rect = rs[i];
            SendMessageW(tipwnd, TTM_NEWTOOLRECTW, 0, (LPARAM)&ti);
        }
    }
    if (variant == 2)
        add(sub, 4, r4, L"Four", sizeof(TTTOOLINFOW), pane);
    printf("  tools:");
    int count = (int)SendMessageW(tipwnd, TTM_GETTOOLCOUNT, 0, 0);
    for (int i = 0; i < count; i++) {
        TTTOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        ti.lpszText = buf;
        SendMessageW(tipwnd, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
        print_ti(&ti);
    }
    printf("\n");
    state("start");
    move("in 2", 80, 50, 900);
    move("within 2", 81, 51, 0);
    sent("TTM_POP", TTM_POP, 0, 0);
    wait(900);
    move("in the pane alone", 250, 80, 900);
    move("in 1", 20, 15, 900);
    move("in 1 and 2", 50, 30, 900);
    printf(" click at (50, 30)\n");
    fflush(stdout);
    logging = 1;
    mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
    spin(40);
    mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    spin(40);
    logging = 0;
    state("after the click");
    wait(700);
    move("in 3", 170, 20, 900);
    sent("TTM_ACTIVATE FALSE", TTM_ACTIVATE, FALSE, 0);
    move("in 2", 80, 50, 900);
    sent("TTM_ACTIVATE TRUE", TTM_ACTIVATE, TRUE, 0);
    move("in 1", 20, 15, 900);
    {
        MSG m = {pane, WM_MOUSELEAVE, 0, 0};
        sent("TTM_RELAYEVENT WM_MOUSELEAVE", TTM_RELAYEVENT, 0, (LPARAM)&m);
    }
    wait(900);
    move("in 2", 80, 50, 900);
    move("off the pane", 20, -30, 900);
    move("in 3", 170, 20, 900);
    DestroyWindow(tipwnd);
    tipwnd = 0;
    SetCursorPos(5, 5);
    spin(200);
}

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(180000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

/* Part 2: TTM_HITTESTW on a toolbar's own tooltip (pointer away, no tip
 * shown) at its buttons, past them and off it; again after a rect tool
 * of the toolbar's is added past the buttons; then a tooltip of our own
 * given the same tools (the toolbar's own TTF_IDISHWND first, then each
 * button's rect, texts a callback), asked the same. */
static HWND bar;

static void hits(HWND tip, const char *what) {
    static const POINT at[] = {{11, 11}, {34, 11}, {70, 11}, {140, 11}, {-1, -1}, {11, -30}};
    WCHAR buf[100];
    printf("  %s:", what);
    for (int i = 0; i < 6; i++) {
        TTHITTESTINFOW h;
        memset(&h, 0, sizeof h);
        h.hwnd = bar;
        h.pt = at[i];
        h.ti.cbSize = TTTOOLINFOW_V2_SIZE;
        h.ti.lpszText = buf;
        LRESULT hit = SendMessageW(tip, TTM_HITTESTW, 0, (LPARAM)&h);
        printf(" (%d, %d) %d", (int)at[i].x, (int)at[i].y, (int)hit);
        if (hit) {
            if ((HWND)h.ti.uId == bar) printf(" toolbar");
            else printf(" %u", (unsigned)h.ti.uId);
            printf(" size %u flags %x", h.ti.cbSize, h.ti.uFlags);
        }
        printf(";");
    }
    printf("\n");
    fflush(stdout);
}

static void tools_of(HWND tip) {
    WCHAR buf[100];
    int count = (int)SendMessageW(tip, TTM_GETTOOLCOUNT, 0, 0);
    printf("  tools:");
    for (int i = 0; i < count; i++) {
        TTTOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        ti.lpszText = buf;
        SendMessageW(tip, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
        if ((HWND)ti.uId == bar) printf(" toolbar");
        else printf(" %u", (unsigned)ti.uId);
        printf(" flags %x hwnd %s rect (%d, %d, %d, %d);", ti.uFlags, ti.hwnd == bar ? "toolbar" : "other", (int)ti.rect.left, (int)ti.rect.top, (int)ti.rect.right, (int)ti.rect.bottom);
    }
    printf("\n");
}

static void part2(int answer) {
    TBBUTTON b[2];
    printf("part 2, a toolbar's tooltip, the parent %s:\n", answer ? "giving each tool a text" : "silent");
    answers = answer;
    SetCursorPos(5, 5);
    spin(200);
    bar = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_TOOLTIPS, 10, 180, 500, 40, top, (HMENU)102, 0, 0);
    SendMessageW(bar, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    memset(b, 0, sizeof b);
    for (int i = 0; i < 2; i++) {
        b[i].idCommand = 101 + i;
        b[i].fsState = TBSTATE_ENABLED;
        b[i].iString = -1;
    }
    SendMessageW(bar, TB_ADDBUTTONSW, 2, (LPARAM)b);
    HWND own = (HWND)SendMessageW(bar, TB_GETTOOLTIPS, 0, 0);
    UpdateWindow(bar);
    spin(200);
    tools_of(own);
    hits(own, "the toolbar's");
    TTTOOLINFOW ti;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V2_SIZE;
    ti.hwnd = bar;
    ti.uId = 7;
    SetRect(&ti.rect, 60, 0, 90, 22);
    ti.lpszText = L"Seven";
    printf("  TTM_ADDTOOLW 7 -> %d\n", (int)SendMessageW(own, TTM_ADDTOOLW, 0, (LPARAM)&ti));
    tools_of(own);
    hits(own, "the toolbar's with 7");
    HWND mine = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, 0, WS_POPUP, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, top, 0, 0, 0);
    int count = (int)SendMessageW(own, TTM_GETTOOLCOUNT, 0, 0);
    for (int i = 0; i < count; i++) {
        WCHAR buf[100];
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        ti.lpszText = buf;
        SendMessageW(own, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
        ti.uFlags &= TTF_IDISHWND;
        ti.lpszText = LPSTR_TEXTCALLBACKW;
        SendMessageW(mine, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    }
    tools_of(mine);
    hits(mine, "ours");
    for (int i = 0; i < count; i++) {
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        SendMessageW(mine, TTM_ENUMTOOLSW, 0, (LPARAM)&ti);
        SendMessageW(mine, TTM_DELTOOLW, 0, (LPARAM)&ti);
        ti.lpszText = L"Text";
        SendMessageW(mine, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    }
    tools_of(mine);
    hits(mine, "ours with texts");
    DestroyWindow(mine);
    DestroyWindow(bar);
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
    wc.lpszClassName = L"Tip1280";
    RegisterClassW(&wc);
    wc.lpfnWndProc = pane_proc;
    wc.lpszClassName = L"Tip1280Pane";
    RegisterClassW(&wc);
    top = CreateWindowExW(WS_EX_TOPMOST, L"Tip1280", L"Tip1280", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 600, 300, 0, 0, 0, 0);
    SetForegroundWindow(top);
    pane = CreateWindowExW(0, L"Tip1280Pane", L"", WS_CHILD | WS_VISIBLE, 10, 50, 300, 100, top, (HMENU)7, 0, 0);
    printf("comctl32 %s\n",
#ifdef TB_V6
           "6"
#else
           "5"
#endif
    );
#ifdef ONLY_NEW
    part2(0);
    part2(1);
#else
    run(1);
    run(0);
    run(2);
    run(3);
    run(4);
    run(5);
    part2(0);
    part2(1);
#endif
    printf("done\n");
    return 0;
}
