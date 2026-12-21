/* How a toolbar's own tooltip finds the button under the pointer (#1266).
 *
 * tip1229.c found every button's tool on a TBSTYLE_TOOLTIPS toolbar's
 * tooltip with an empty rect. This moves the pointer (SetCursorPos, the
 * messages it brings pumped) over the buttons of such a toolbar, between
 * them, past them and off the toolbar, and clicks one, with the tooltip
 * and the toolbar subclassed: every TTM_* the tooltip gets (with its
 * TOOLINFO, MSG or TTHITTESTINFO and its answer), every message the
 * toolbar gets but the mouse's and the paint's, and the parent's
 * notifications. After each move and after the tip had time to show:
 * whether it shows, TTM_GETCURRENTTOOLW, TTM_HITTESTW at the pointer and
 * every tool's rect (TTM_ENUMTOOLSW).
 *
 * Part 2: a WH_CALLWNDPROC hook prints every TTM_* sent to a tooltip
 * that adds, deletes or moves a tool, and each tool's rect after each
 * step, for a toolbar whose tooltip is asked for before its buttons are
 * added and one asked for after: buttons added, TB_AUTOSIZE,
 * UpdateWindow, messages pumped, TB_SETBUTTONSIZE, TB_DELETEBUTTON,
 * TB_HIDEBUTTON.
 *
 *   cl /nologo /W3 tip1266.c user32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetip1266v6.exe tip1266.c user32.lib comctl32.lib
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

static HWND top, bar, tipwnd;
static WNDPROC tip_old, bar_old;
static int logging, depth;

static const char *who(HWND h) {
    if (!h) return "0";
    if (h == top) return "parent";
    if (h == bar) return "toolbar";
    if (h == tipwnd) return "tip";
    return "other";
}

static void id_into(char *out, size_t size, UINT_PTR id) {
    HWND h = (HWND)id;
    if (id && (h == top || h == bar || h == tipwnd))
        snprintf(out, size, "%s", who(h));
    else if (id > 0xFFFF)
        snprintf(out, size, "big");
    else
        snprintf(out, size, "%u", (unsigned)id);
}

static void indent(void) {
    printf("    ");
    for (int i = 0; i < depth; i++) printf("  ");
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

static void print_ti(const TTTOOLINFOW *ti) {
    char id[32];
    if (!ti) {
        printf(" (null)");
        return;
    }
    id_into(id, sizeof id, ti->uId);
    const char *kind = ti->lpszText == LPSTR_TEXTCALLBACKW ? "callback" : !ti->lpszText ? "null" : IS_INTRESOURCE(ti->lpszText) ? "id" : "text";
    printf(" {size %u, flags %x, hwnd %s, id %s, rect (%d, %d, %d, %d), %s}", ti->cbSize, ti->uFlags, who(ti->hwnd), id,
           (int)ti->rect.left, (int)ti->rect.top, (int)ti->rect.right, (int)ti->rect.bottom, kind);
}

static const char *ttm_name(UINT msg) {
    switch (msg) {
    case TTM_ACTIVATE: return "TTM_ACTIVATE";
    case TTM_SETDELAYTIME: return "TTM_SETDELAYTIME";
    case TTM_ADDTOOLA: return "TTM_ADDTOOLA";
    case TTM_ADDTOOLW: return "TTM_ADDTOOLW";
    case TTM_DELTOOLA: return "TTM_DELTOOLA";
    case TTM_DELTOOLW: return "TTM_DELTOOLW";
    case TTM_NEWTOOLRECTA: return "TTM_NEWTOOLRECTA";
    case TTM_NEWTOOLRECTW: return "TTM_NEWTOOLRECTW";
    case TTM_RELAYEVENT: return "TTM_RELAYEVENT";
    case TTM_GETTOOLINFOA: return "TTM_GETTOOLINFOA";
    case TTM_GETTOOLINFOW: return "TTM_GETTOOLINFOW";
    case TTM_SETTOOLINFOA: return "TTM_SETTOOLINFOA";
    case TTM_SETTOOLINFOW: return "TTM_SETTOOLINFOW";
    case TTM_HITTESTA: return "TTM_HITTESTA";
    case TTM_HITTESTW: return "TTM_HITTESTW";
    case TTM_GETTEXTA: return "TTM_GETTEXTA";
    case TTM_GETTEXTW: return "TTM_GETTEXTW";
    case TTM_UPDATETIPTEXTA: return "TTM_UPDATETIPTEXTA";
    case TTM_UPDATETIPTEXTW: return "TTM_UPDATETIPTEXTW";
    case TTM_GETTOOLCOUNT: return "TTM_GETTOOLCOUNT";
    case TTM_ENUMTOOLSA: return "TTM_ENUMTOOLSA";
    case TTM_ENUMTOOLSW: return "TTM_ENUMTOOLSW";
    case TTM_GETCURRENTTOOLA: return "TTM_GETCURRENTTOOLA";
    case TTM_GETCURRENTTOOLW: return "TTM_GETCURRENTTOOLW";
    case TTM_WINDOWFROMPOINT: return "TTM_WINDOWFROMPOINT";
    case TTM_TRACKACTIVATE: return "TTM_TRACKACTIVATE";
    case TTM_TRACKPOSITION: return "TTM_TRACKPOSITION";
    case TTM_SETTIPBKCOLOR: return "TTM_SETTIPBKCOLOR";
    case TTM_SETTIPTEXTCOLOR: return "TTM_SETTIPTEXTCOLOR";
    case TTM_GETDELAYTIME: return "TTM_GETDELAYTIME";
    case TTM_SETMAXTIPWIDTH: return "TTM_SETMAXTIPWIDTH";
    case TTM_GETMAXTIPWIDTH: return "TTM_GETMAXTIPWIDTH";
    case TTM_SETMARGIN: return "TTM_SETMARGIN";
    case TTM_POP: return "TTM_POP";
    case TTM_UPDATE: return "TTM_UPDATE";
    case TTM_GETBUBBLESIZE: return "TTM_GETBUBBLESIZE";
    case TTM_ADJUSTRECT: return "TTM_ADJUSTRECT";
    case TTM_SETTITLEW: return "TTM_SETTITLEW";
    case TTM_POPUP: return "TTM_POPUP";
    default: return 0;
    }
}

static int has_ti(UINT msg) {
    switch (msg) {
    case TTM_ADDTOOLW: case TTM_DELTOOLW: case TTM_NEWTOOLRECTW: case TTM_GETTOOLINFOW: case TTM_SETTOOLINFOW:
    case TTM_GETTEXTW: case TTM_UPDATETIPTEXTW: case TTM_ENUMTOOLSW: case TTM_GETCURRENTTOOLW:
    case TTM_ADDTOOLA: case TTM_DELTOOLA: case TTM_NEWTOOLRECTA: case TTM_GETTOOLINFOA: case TTM_SETTOOLINFOA:
    case TTM_GETTEXTA: case TTM_UPDATETIPTEXTA: case TTM_ENUMTOOLSA: case TTM_GETCURRENTTOOLA:
        return 1;
    }
    return 0;
}

static LRESULT CALLBACK tip_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *name = ttm_name(msg);
    int show = logging && (name || (msg >= WM_USER && msg < WM_USER + 0x200));
    if (show) {
        indent();
        if (name) printf("tip %s(%d)", name, (int)wp);
        else printf("tip message %#x(%#llx, %#llx)", msg, (unsigned long long)wp, (unsigned long long)lp);
        if (msg == TTM_RELAYEVENT && lp) {
            MSG *m = (MSG *)lp;
            printf(" {msg %#x, hwnd %s, wParam %#llx, at (%d, %d)}", m->message, who(m->hwnd), (unsigned long long)m->wParam, (short)LOWORD(m->lParam), (short)HIWORD(m->lParam));
        } else if (has_ti(msg) && lp) {
            print_ti((TTTOOLINFOW *)lp);
        } else if ((msg == TTM_HITTESTW || msg == TTM_HITTESTA) && lp) {
            TTHITTESTINFOW *h = (TTHITTESTINFOW *)lp;
            printf(" {hwnd %s, at (%d, %d)}", who(h->hwnd), (int)h->pt.x, (int)h->pt.y);
        } else if (msg == TTM_WINDOWFROMPOINT && lp) {
            POINT *p = (POINT *)lp;
            printf(" {(%d, %d)}", (int)p->x, (int)p->y);
        } else if (name) {
            printf(" lParam %s", lp ? "set" : "0");
        }
        printf("\n");
        fflush(stdout);
    }
    depth++;
    LRESULT r = CallWindowProcW(tip_old, hwnd, msg, wp, lp);
    depth--;
    if (show && (has_ti(msg) || msg == TTM_HITTESTW || msg == TTM_HITTESTA || msg == TTM_GETCURRENTTOOLW || msg == TTM_WINDOWFROMPOINT)) {
        indent();
        if (msg == TTM_WINDOWFROMPOINT)
            printf("  -> %s", who((HWND)r));
        else
            printf("  -> %lld", (long long)r);
        if (has_ti(msg) && lp) print_ti((TTTOOLINFOW *)lp);
        if ((msg == TTM_HITTESTW || msg == TTM_HITTESTA) && lp) print_ti((TTTOOLINFOW *)&((TTHITTESTINFOW *)lp)->ti);
        printf("\n");
        fflush(stdout);
    }
    return r;
}

static LRESULT CALLBACK bar_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (logging) {
        switch (msg) {
        case WM_PAINT: case WM_ERASEBKGND: case WM_NCPAINT: case WM_NCHITTEST: case WM_SETCURSOR:
        case WM_GETOBJECT: case WM_PRINTCLIENT: case WM_CTLCOLORSTATIC: case 0x0128 /* WM_UPDATEUISTATE */:
            break;
        case WM_MOUSEMOVE:
            indent();
            printf("toolbar WM_MOUSEMOVE (%d, %d)\n", (short)LOWORD(lp), (short)HIWORD(lp));
            break;
        case WM_NOTIFY: {
            NMHDR *h = (NMHDR *)lp;
            char id[32];
            id_into(id, sizeof id, h->idFrom);
            indent();
            printf("toolbar WM_NOTIFY %d from %s, id %s", (int)h->code, who(h->hwndFrom), id);
            if ((int)h->code == TTN_GETDISPINFOW)
                printf(" (TTN_GETDISPINFOW, flags %x)", ((NMTTDISPINFOW *)lp)->uFlags);
            printf("\n");
            break;
        }
        default:
            indent();
            printf("toolbar message %#x(%#llx, %#llx)\n", msg, (unsigned long long)wp, (unsigned long long)lp);
        }
        fflush(stdout);
    }
    depth++;
    LRESULT r = CallWindowProcW(bar_old, hwnd, msg, wp, lp);
    depth--;
    return r;
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY && logging) {
        NMHDR *h = (NMHDR *)lp;
        char id[32];
        id_into(id, sizeof id, h->idFrom);
        switch ((int)h->code) {
        case TTN_GETDISPINFOW: {
            NMTTDISPINFOW *d = (NMTTDISPINFOW *)lp;
            indent();
            printf("parent TTN_GETDISPINFOW(from %s, id %s, flags %x)\n", who(h->hwndFrom), id, d->uFlags);
            wsprintfW(d->szText, L"Tip %s", id);
            d->lpszText = d->szText;
            fflush(stdout);
            return 0;
        }
        case TTN_SHOW:
            indent();
            printf("parent TTN_SHOW(from %s, id %s)\n", who(h->hwndFrom), id);
            fflush(stdout);
            return 0;
        case TTN_POP:
            indent();
            printf("parent TTN_POP(from %s, id %s)\n", who(h->hwndFrom), id);
            fflush(stdout);
            return 0;
        case TBN_HOTITEMCHANGE: {
            NMTBHOTITEM *n = (NMTBHOTITEM *)lp;
            indent();
            printf("parent TBN_HOTITEMCHANGE(%d -> %d, flags %x)\n", n->idOld, n->idNew, n->dwFlags);
            fflush(stdout);
            return 0;
        }
        case NM_CUSTOMDRAW:
            return 0;
        default:
            indent();
            printf("parent notify %d from %s, id %s\n", (int)h->code, who(h->hwndFrom), id);
            fflush(stdout);
            return 0;
        }
    }
    if (msg == WM_COMMAND && logging) {
        indent();
        printf("parent WM_COMMAND %d\n", (int)LOWORD(wp));
        fflush(stdout);
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(120000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

/* What the tooltip says now (nothing logged on the way). */
static void state(const char *when, POINT at) {
    int was = logging;
    WCHAR buf[100];
    TTTOOLINFOW ti;
    TTHITTESTINFOW h;
    logging = 0;
    printf("  %s: tip %s", when, IsWindowVisible(tipwnd) ? "shown" : "hidden");
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V2_SIZE;
    ti.lpszText = buf;
    LRESULT current = SendMessageW(tipwnd, TTM_GETCURRENTTOOLW, 0, (LPARAM)&ti);
    printf("; current %d", (int)current);
    if (current) print_ti(&ti);
    memset(&h, 0, sizeof h);
    h.hwnd = bar;
    h.pt = at;
    h.ti.cbSize = TTTOOLINFOW_V2_SIZE;
    h.ti.lpszText = buf;
    LRESULT hit = SendMessageW(tipwnd, TTM_HITTESTW, 0, (LPARAM)&h);
    printf("; hit test (%d, %d) %d", (int)at.x, (int)at.y, (int)hit);
    if (hit) print_ti(&h.ti);
    printf("\n   ");
    int count = (int)SendMessageW(tipwnd, TTM_GETTOOLCOUNT, 0, 0);
    for (int i = 0; i < count; i++) {
        char id[32];
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        ti.lpszText = buf;
        SendMessageW(tipwnd, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
        id_into(id, sizeof id, ti.uId);
        printf(" tool %s (%d, %d, %d, %d)", id, (int)ti.rect.left, (int)ti.rect.top, (int)ti.rect.right, (int)ti.rect.bottom);
    }
    printf("\n");
    fflush(stdout);
    logging = was;
}

/* The pointer to (x, y) of the toolbar's client area. */
static void move(const char *what, int x, int y, int wait) {
    POINT p = {x, y}, s = p;
    ClientToScreen(bar, &s);
    printf(" %s: pointer to (%d, %d)\n", what, x, y);
    fflush(stdout);
    logging = 1;
    SetCursorPos(s.x, s.y);
    spin(40);
    logging = 0;
    state("after the move", p);
    if (wait) {
        logging = 1;
        spin(wait);
        logging = 0;
        state("after the wait", p);
    }
}

static void click(const char *what, int x, int y) {
    POINT p = {x, y};
    printf(" %s: click at (%d, %d)\n", what, x, y);
    fflush(stdout);
    logging = 1;
    mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
    spin(40);
    mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    spin(40);
    logging = 0;
    state("after the click", p);
    logging = 1;
    spin(700);
    logging = 0;
    state("after the wait", p);
}

/* Part 2: every TTM_* sent to a tooltip, from the toolbar's creation on
 * (a WH_CALLWNDPROC hook; only the ones that name or move tools). */
static int hooking;
static LRESULT CALLBACK sent(int code, WPARAM wp, LPARAM lp) {
    CWPSTRUCT *c = (CWPSTRUCT *)lp;
    WCHAR cls[64];
    if (code == HC_ACTION && hooking && c->message >= WM_USER && c->message < WM_USER + 0x60 && GetClassNameW(c->hwnd, cls, 64) && !lstrcmpiW(cls, TOOLTIPS_CLASSW)) {
        const char *name = ttm_name(c->message);
        switch (c->message) {
        case TTM_RELAYEVENT: case TTM_WINDOWFROMPOINT: case TTM_GETTOOLCOUNT: case TTM_ENUMTOOLSW:
        case TTM_GETDELAYTIME:
            break;
        default:
            printf("    %s %s(%d)", c->hwnd == tipwnd ? "tip" : "a tooltip", name ? name : "?", (int)c->wParam);
            if (has_ti(c->message) && c->lParam) print_ti((TTTOOLINFOW *)c->lParam);
            else if (!name) printf(" message %#x", c->message);
            printf("\n");
            fflush(stdout);
        }
    }
    return CallNextHookEx(0, code, wp, lp);
}

static void tool_rects(const char *when) {
    WCHAR buf[100];
    int was = hooking;
    hooking = 0;
    int count = (int)SendMessageW(tipwnd, TTM_GETTOOLCOUNT, 0, 0);
    printf("  %s:", when);
    for (int i = 0; i < count; i++) {
        char id[32];
        TTTOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        ti.lpszText = buf;
        SendMessageW(tipwnd, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
        id_into(id, sizeof id, ti.uId);
        printf(" tool %s (%d, %d, %d, %d)", id, (int)ti.rect.left, (int)ti.rect.top, (int)ti.rect.right, (int)ti.rect.bottom);
    }
    printf("\n");
    fflush(stdout);
    hooking = was;
}

static void add_buttons(HWND to, int first, int count) {
    TBBUTTON b[4];
    memset(b, 0, sizeof b);
    for (int i = 0; i < count; i++) {
        b[i].idCommand = first + i;
        b[i].fsState = TBSTATE_ENABLED;
        b[i].iString = -1;
    }
    SendMessageW(to, TB_ADDBUTTONSW, count, (LPARAM)b);
}

/* When a toolbar's tooltip's tools get their rects. */
static void part2(int tip_first) {
    printf("part 2, %s:\n", tip_first ? "TB_GETTOOLTIPS first" : "buttons first");
    hooking = 1;
    printf("  create\n");
    bar = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_TOOLTIPS, 10, 150, 500, 40, top, (HMENU)103, 0, 0);
    SendMessageW(bar, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    if (tip_first) {
        printf("  TB_GETTOOLTIPS\n");
        tipwnd = (HWND)SendMessageW(bar, TB_GETTOOLTIPS, 0, 0);
        tool_rects("tools");
    }
    printf("  TB_ADDBUTTONSW 201, 202\n");
    add_buttons(bar, 201, 2);
    if (!tip_first) {
        printf("  TB_GETTOOLTIPS\n");
        tipwnd = (HWND)SendMessageW(bar, TB_GETTOOLTIPS, 0, 0);
    }
    tool_rects("tools");
    printf("  TB_AUTOSIZE\n");
    SendMessageW(bar, TB_AUTOSIZE, 0, 0);
    tool_rects("tools");
    printf("  UpdateWindow\n");
    UpdateWindow(bar);
    tool_rects("tools");
    printf("  messages pumped\n");
    spin(200);
    tool_rects("tools");
    printf("  TB_ADDBUTTONSW 203\n");
    add_buttons(bar, 203, 1);
    tool_rects("tools");
    printf("  messages pumped\n");
    spin(200);
    tool_rects("tools");
    printf("  TB_SETBUTTONSIZE 40x30, TB_AUTOSIZE\n");
    SendMessageW(bar, TB_SETBUTTONSIZE, 0, MAKELPARAM(40, 30));
    SendMessageW(bar, TB_AUTOSIZE, 0, 0);
    tool_rects("tools");
    printf("  messages pumped\n");
    spin(200);
    tool_rects("tools");
    printf("  TB_DELETEBUTTON 0\n");
    SendMessageW(bar, TB_DELETEBUTTON, 0, 0);
    tool_rects("tools");
    printf("  messages pumped\n");
    spin(200);
    tool_rects("tools");
    printf("  TB_HIDEBUTTON 202\n");
    SendMessageW(bar, TB_HIDEBUTTON, 202, TRUE);
    tool_rects("tools");
    printf("  messages pumped\n");
    spin(200);
    tool_rects("tools");
    hooking = 0;
    DestroyWindow(bar);
}

int wmain(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    WNDCLASSW wc = {0};
    TBBUTTON b[5];
    RECT r[5];
    int x[5], y;
    CreateThread(0, 0, watchdog, 0, 0, 0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"Tip1266";
    RegisterClassW(&wc);
    top = CreateWindowExW(WS_EX_TOPMOST, L"Tip1266", L"Tip1266", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 600, 300, 0, 0, 0, 0);
    SetForegroundWindow(top);
    bar = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_TOOLTIPS, 10, 50, 500, 40, top, (HMENU)102, 0, 0);
    SendMessageW(bar, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    memset(b, 0, sizeof b);
    for (int i = 0; i < 5; i++) {
        b[i].iBitmap = 0;
        b[i].idCommand = i == 2 ? 0 : 101 + i;
        b[i].fsState = TBSTATE_ENABLED;
        b[i].fsStyle = i == 2 ? BTNS_SEP : BTNS_BUTTON;
        b[i].iString = -1;
    }
    SendMessageW(bar, TB_ADDBUTTONSW, 5, (LPARAM)b);
    tipwnd = (HWND)SendMessageW(bar, TB_GETTOOLTIPS, 0, 0);
    LONG_PTR style = GetWindowLongPtrW(tipwnd, GWL_STYLE);
    printf("comctl32 %s; tip style %llx, ex style %llx; initial %d, reshow %d, autopop %d\n",
#ifdef TB_V6
           "6",
#else
           "5",
#endif
           (unsigned long long)style, (unsigned long long)GetWindowLongPtrW(tipwnd, GWL_EXSTYLE),
           (int)SendMessageW(tipwnd, TTM_GETDELAYTIME, TTDT_INITIAL, 0), (int)SendMessageW(tipwnd, TTM_GETDELAYTIME, TTDT_RESHOW, 0), (int)SendMessageW(tipwnd, TTM_GETDELAYTIME, TTDT_AUTOPOP, 0));
    printf("buttons:");
    for (int i = 0; i < 5; i++) {
        SendMessageW(bar, TB_GETITEMRECT, i, (LPARAM)&r[i]);
        x[i] = (r[i].left + r[i].right) / 2;
        printf(" %d (%d, %d, %d, %d)", b[i].idCommand, (int)r[i].left, (int)r[i].top, (int)r[i].right, (int)r[i].bottom);
    }
    y = (r[0].top + r[0].bottom) / 2;
    printf("\n");
    tip_old = (WNDPROC)SetWindowLongPtrW(tipwnd, GWLP_WNDPROC, (LONG_PTR)tip_proc);
    bar_old = (WNDPROC)SetWindowLongPtrW(bar, GWLP_WNDPROC, (LONG_PTR)bar_proc);
    SetCursorPos(5, 5);
    spin(300);
    POINT none = {-1, -1};
    state("start", none);
    move("over button 101", x[0], y, 900);
    move("within button 101", x[0] + 2, y + 1, 0);
    move("over button 102", x[1], y, 900);
    move("over the separator", x[2], y, 900);
    move("over button 104", x[3], y, 900);
    move("past the buttons", r[4].right + 40, y, 900);
    move("over button 105", x[4], y, 900);
    click("button 105", x[4], y);
    move("over button 101 again", x[0], y, 900);
    POINT off = {x[0], -30};
    move("off the toolbar", off.x, off.y, 900);
    SetCursorPos(5, 5);
    spin(300);
    SetWindowsHookExW(WH_CALLWNDPROC, sent, 0, GetCurrentThreadId());
    part2(1);
    part2(0);
    printf("done\n");
    return 0;
}
