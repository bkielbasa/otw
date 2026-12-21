/* The tools of a toolbar's own tooltip (#1229).
 *
 * tip1211.c found 8 tools on the tooltip of a TBSTYLE_TOOLTIPS toolbar
 * with seven buttons, and TTN_GETDISPINFOW from it with uFlags 0x40.
 * This lists every tool (TTM_ENUMTOOLSW: uFlags, hwnd, uId, rect,
 * hinst, lpszText, lParam) as the toolbar is made, after buttons and a
 * separator are added, after one is deleted and after the toolbar is
 * resized, then has the tooltip ask each tool's text (TTM_GETTEXTW) with
 * the notifications the parent got. Then tools of the program's own on
 * the same tooltip and on a tooltip of its own, with uFlags 0, 0x40 and
 * TTF_CENTERTIP, to see which uFlags their TTN_GETDISPINFOW carries.
 * Then toolbars made in five orders (the tooltip asked for first or
 * last, an image list or none), with each tool's id and uFlags; and a
 * tooltip of the program's with tools added by TTM_ADDTOOLA and W, on
 * a window of a Unicode and of an ANSI class, then TTM_SETTOOLINFOA/W
 * with uFlags 0.
 *
 *   cl /nologo /W3 tip1229.c user32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetip1229v6.exe tip1229.c user32.lib comctl32.lib
 *
 * Without TB_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

#ifdef TB_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top, bar, tipwnd, ansiwnd;
static char notes[2048];

static void note(const char *format, ...) {
    va_list args;
    va_start(args, format);
    size_t used = strlen(notes);
    vsnprintf(notes + used, sizeof notes - used, format, args);
    va_end(args);
}

static void wide_into(char *out, size_t size, const WCHAR *text, int length) {
    size_t at = 0;
    out[0] = 0;
    for (int i = 0; i < length && text[i] && at + 8 < size; i++)
        at += snprintf(out + at, size - at, text[i] < 0x80 ? "%c" : "\\u%04x", text[i]);
}

/* A window by its part here, else "other". */
static const char *who(HWND h) {
    static char other[32];
    if (!h) return "0";
    if (h == top) return "parent";
    if (h == bar) return "toolbar";
    if (h == tipwnd) return "tip";
    if (h == ansiwnd) return "ansi window";
    snprintf(other, sizeof other, "other");
    return other;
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

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lp;
        char text[256], id[32];
        id_into(id, sizeof id, h->idFrom);
        switch ((int)h->code) {
        case NM_TOOLTIPSCREATED:
            note(" NM_TOOLTIPSCREATED");
            return 0;
        case TBN_GETINFOTIPW: {
            NMTBGETINFOTIPW *i = (NMTBGETINFOTIPW *)lp;
            note(" TBN_GETINFOTIPW(%d)", i->iItem);
            return 0;
        }
        case TBN_GETINFOTIPA:
            note(" TBN_GETINFOTIPA");
            return 0;
        case TTN_GETDISPINFOW: {
            NMTTDISPINFOW *d = (NMTTDISPINFOW *)lp;
            const WCHAR *in = d->lpszText && !IS_INTRESOURCE(d->lpszText) && d->lpszText != LPSTR_TEXTCALLBACKW ? d->lpszText : L"";
            wide_into(text, sizeof text, in, 80);
            note(" TTN_GETDISPINFOW(from %s, id %s, flags %x, lParam %d, \"%s\")", who(h->hwndFrom), id, d->uFlags, (int)d->lParam, text);
            return 0;
        }
        case TTN_GETDISPINFOA: {
            NMTTDISPINFOA *d = (NMTTDISPINFOA *)lp;
            note(" TTN_GETDISPINFOA(from %s, id %s, flags %x, lParam %d)", who(h->hwndFrom), id, d->uFlags, (int)d->lParam);
            return 0;
        }
        case TTN_SHOW:
            note(" TTN_SHOW");
            return 0;
        case TTN_POP:
            note(" TTN_POP");
            return 0;
        default:
            note(" notify %d from %s", (int)h->code, who(h->hwndFrom));
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

/* A window of an ANSI class: what its tooltip asks it. */
static LRESULT CALLBACK ansi_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lp;
        if ((int)h->code == TTN_GETDISPINFOA || (int)h->code == TTN_GETDISPINFOW) {
            UINT flags = (int)h->code == TTN_GETDISPINFOA ? ((NMTTDISPINFOA *)lp)->uFlags : ((NMTTDISPINFOW *)lp)->uFlags;
            note(" ansi window %s(id %u, flags %x)", (int)h->code == TTN_GETDISPINFOA ? "TTN_GETDISPINFOA" : "TTN_GETDISPINFOW", (unsigned)h->idFrom, flags);
        } else {
            note(" ansi window notify %d", (int)h->code);
        }
        return 0;
    }
    if (msg == WM_NOTIFYFORMAT) {
        LRESULT r = DefWindowProcA(hwnd, msg, wp, lp);
        note(" ansi window WM_NOTIFYFORMAT %d -> %d", (int)lp, (int)r);
        return r;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(120000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

/* Every tool of `tip`, each with what TTM_GETTEXTW got and the parent's
 * notifications on the way. */
static void tools(const char *when, HWND tip) {
    int count = (int)SendMessageW(tip, TTM_GETTOOLCOUNT, 0, 0);
    printf("  %s: %d tools\n", when, count);
    for (int i = 0; i < count; i++) {
        TOOLINFOW ti;
        WCHAR buf[100];
        char text[256], id[32];
        memset(&ti, 0, sizeof ti);
        memset(buf, 0, sizeof buf);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        ti.lpszText = buf;
        LRESULT ok = SendMessageW(tip, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
        id_into(id, sizeof id, ti.uId);
        const char *kind = ti.lpszText == LPSTR_TEXTCALLBACKW ? "callback" : !ti.lpszText ? "null" : IS_INTRESOURCE(ti.lpszText) ? "id" : "text";
        wide_into(text, sizeof text, ti.lpszText == buf ? buf : L"", 100);
        printf("    tool %d: %d; flags %x, hwnd %s, id %s, rect (%d, %d, %d, %d), hinst %s, %s \"%s\", lParam %d", i, (int)ok, ti.uFlags, who(ti.hwnd), id,
               (int)ti.rect.left, (int)ti.rect.top, (int)ti.rect.right, (int)ti.rect.bottom,
               !ti.hinst ? "0" : ti.hinst == GetModuleHandleW(0) ? "program" : ti.hinst == GetModuleHandleW(L"comctl32.dll") ? "comctl32" : "other",
               kind, text, (int)ti.lParam);
        TOOLINFOW q;
        memset(&q, 0, sizeof q);
        memset(buf, 0, sizeof buf);
        q.cbSize = TTTOOLINFOW_V2_SIZE;
        q.hwnd = ti.hwnd;
        q.uId = ti.uId;
        q.lpszText = buf;
        notes[0] = 0;
        SendMessageW(tip, TTM_GETTEXTW, 100, (LPARAM)&q);
        wide_into(text, sizeof text, buf, 100);
        printf("; TTM_GETTEXTW%s; \"%s\"\n", notes, text);
    }
}

static void button_rects(void) {
    int count = (int)SendMessageW(bar, TB_BUTTONCOUNT, 0, 0);
    printf("  buttons:");
    for (int i = 0; i < count; i++) {
        RECT r;
        TBBUTTON b;
        SendMessageW(bar, TB_GETITEMRECT, i, (LPARAM)&r);
        SendMessageW(bar, TB_GETBUTTON, i, (LPARAM)&b);
        printf(" %d (%d, %d, %d, %d)", b.idCommand, (int)r.left, (int)r.top, (int)r.right, (int)r.bottom);
    }
    printf("\n");
}

static void one_button(TBBUTTON *b, int image, int command, int style, INT_PTR string) {
    memset(b, 0, sizeof *b);
    b->iBitmap = image;
    b->idCommand = command;
    b->fsState = TBSTATE_ENABLED;
    b->fsStyle = (BYTE)style;
    b->iString = string;
}

static void own_tool(HWND tip, UINT flags, UINT_PTR id, LPARAM lparam) {
    TOOLINFOW ti;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V2_SIZE;
    ti.uFlags = flags;
    ti.hwnd = top;
    ti.uId = id;
    ti.rect.left = 10 * (int)id;
    ti.rect.right = 10 * (int)id + 5;
    ti.rect.bottom = 5;
    ti.lpszText = LPSTR_TEXTCALLBACKW;
    ti.lParam = lparam;
    notes[0] = 0;
    LRESULT r = SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    printf("  TTM_ADDTOOLW flags %x id %u -> %d%s\n", flags, (unsigned)id, (int)r, notes);
}

int wmain(void) {
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Tip1229";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Tip1229", L"Tip1229", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 800, 340, 0, 0, 0, 0);
    printf("tip1229: comctl32 %s\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5");
    fflush(stdout);
    for (int list = 0; list < 2; list++) {
        notes[0] = 0;
        bar = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_TOOLTIPS | (list ? TBSTYLE_LIST : 0), 10, 150, 700, 90, top, (HMENU)102, 0, 0);
        printf("%s: created;%s\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", notes);
        tipwnd = (HWND)SendMessageW(bar, TB_GETTOOLTIPS, 0, 0);
        printf("  tooltip %s, owner %s, parent %s\n", tipwnd ? "yes" : "no", who(GetWindow(tipwnd, GW_OWNER)), who(GetParent(tipwnd)));
        SendMessageW(bar, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
        tools("made", tipwnd);
        TBBUTTON b[4];
        one_button(&b[0], I_IMAGENONE, 1, BTNS_BUTTON | BTNS_SHOWTEXT, (INT_PTR)L"One");
        one_button(&b[1], I_IMAGENONE, 2, BTNS_BUTTON | BTNS_SHOWTEXT, (INT_PTR)L"Two");
        one_button(&b[2], 0, 0, BTNS_SEP, 0);
        one_button(&b[3], I_IMAGENONE, 9, BTNS_BUTTON | BTNS_SHOWTEXT, (INT_PTR)L"Nine");
        SendMessageW(bar, TB_ADDBUTTONSW, 4, (LPARAM)b);
        button_rects();
        tools("two buttons, a separator, a button", tipwnd);
        SendMessageW(bar, TB_DELETEBUTTON, 0, 0);
        button_rects();
        tools("the first deleted", tipwnd);
        SendMessageW(bar, TB_AUTOSIZE, 0, 0);
        SetWindowPos(bar, 0, 0, 0, 300, 50, SWP_NOMOVE | SWP_NOZORDER);
        button_rects();
        tools("resized", tipwnd);
        if (!list) {
            own_tool(tipwnd, 0, 50, 7);
            own_tool(tipwnd, 0x40, 51, 8);
            own_tool(tipwnd, TTF_CENTERTIP, 52, 9);
            tools("with tools of the program's", tipwnd);
            HWND own = CreateWindowExW(0, TOOLTIPS_CLASSW, 0, WS_POPUP, 0, 0, 0, 0, top, 0, 0, 0);
            HWND keep = tipwnd;
            tipwnd = own;
            own_tool(own, 0, 60, 1);
            own_tool(own, 0x40, 61, 2);
            tools("a tooltip of the program's", own);
            DestroyWindow(own);
            tipwnd = keep;
        }
        fflush(stdout);
        DestroyWindow(bar);
    }
    /* The order things are done in: does the toolbar's tooltip get
     * TTF_SUBCLASS on its tools (version 6) for some of them? */
    for (int order = 0; order < 5; order++) {
        static const char *orders[] = {
            "TB_GETTOOLTIPS first",
            "buttons, then TB_GETTOOLTIPS",
            "image list and buttons, then TB_GETTOOLTIPS",
            "TB_BUTTONSTRUCTSIZE, image list, TB_ADDSTRING, buttons, then TB_GETTOOLTIPS",
            "TB_GETTOOLTIPS, then image list and buttons",
        };
        notes[0] = 0;
        bar = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_TOOLTIPS, 10, 150, 700, 90, top, (HMENU)102, 0, 0);
        printf("%s: created;%s", orders[order], notes);
        notes[0] = 0;
        tipwnd = 0;
        if (order == 0 || order == 4)
            tipwnd = (HWND)SendMessageW(bar, TB_GETTOOLTIPS, 0, 0);
        printf("; first steps;%s", notes);
        notes[0] = 0;
        SendMessageW(bar, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
        if (order >= 2)
            SendMessageW(bar, TB_SETIMAGELIST, 0, (LPARAM)ImageList_Create(16, 16, ILC_COLOR32, 3, 1));
        if (order == 3)
            SendMessageW(bar, TB_ADDSTRINGW, 0, (LPARAM)L"Numbered\0");
        if (order != 0) {
            TBBUTTON b[2];
            one_button(&b[0], 0, 1, BTNS_BUTTON, (INT_PTR)L"One");
            one_button(&b[1], 1, 2, BTNS_BUTTON, (INT_PTR)L"Two");
            SendMessageW(bar, TB_ADDBUTTONSW, 2, (LPARAM)b);
        }
        printf("; buttons;%s", notes);
        notes[0] = 0;
        if (!tipwnd)
            tipwnd = (HWND)SendMessageW(bar, TB_GETTOOLTIPS, 0, 0);
        printf("; tooltip;%s\n", notes);
        int count = (int)SendMessageW(tipwnd, TTM_GETTOOLCOUNT, 0, 0);
        printf("   ");
        for (int i = 0; i < count; i++) {
            TOOLINFOW ti;
            char id[32];
            memset(&ti, 0, sizeof ti);
            ti.cbSize = TTTOOLINFOW_V2_SIZE;
            SendMessageW(tipwnd, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
            id_into(id, sizeof id, ti.uId);
            printf(" %s %x", id, ti.uFlags);
        }
        printf("\n");
        fflush(stdout);
        DestroyWindow(bar);
    }
    /* Where a button's tool goes: buttons added one by one, after a
     * tool of the program's, inserted at the front. */
    {
        notes[0] = 0;
        bar = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_TOOLTIPS, 10, 150, 700, 90, top, (HMENU)102, 0, 0);
        SendMessageW(bar, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
        TBBUTTON b[2];
        one_button(&b[0], 0, 1, BTNS_BUTTON, (INT_PTR)L"One");
        one_button(&b[1], 1, 2, BTNS_BUTTON, (INT_PTR)L"Two");
        SendMessageW(bar, TB_ADDBUTTONSW, 2, (LPARAM)b);
        tipwnd = (HWND)SendMessageW(bar, TB_GETTOOLTIPS, 0, 0);
        own_tool(tipwnd, 0, 50, 7);
        static const char *steps[] = {"TB_ADDBUTTONSW 3", "TB_ADDBUTTONSW 4", "TB_INSERTBUTTONW 0 id 5", "TB_ADDBUTTONSW 6 and 7", "TB_DELETEBUTTON 1"};
        for (int step = 0; step < 5; step++) {
            if (step == 0 || step == 1) {
                one_button(&b[0], 0, 3 + step, BTNS_BUTTON, (INT_PTR)L"More");
                SendMessageW(bar, TB_ADDBUTTONSW, 1, (LPARAM)b);
            } else if (step == 2) {
                one_button(&b[0], 0, 5, BTNS_BUTTON, (INT_PTR)L"Front");
                SendMessageW(bar, TB_INSERTBUTTONW, 0, (LPARAM)b);
            } else if (step == 3) {
                one_button(&b[0], 0, 6, BTNS_BUTTON, (INT_PTR)L"Six");
                one_button(&b[1], 0, 7, BTNS_BUTTON, (INT_PTR)L"Seven");
                SendMessageW(bar, TB_ADDBUTTONSW, 2, (LPARAM)b);
            } else {
                SendMessageW(bar, TB_DELETEBUTTON, 1, 0);
            }
            int count = (int)SendMessageW(tipwnd, TTM_GETTOOLCOUNT, 0, 0);
            printf("  %s:", steps[step]);
            for (int i = 0; i < count; i++) {
                TOOLINFOW ti;
                char id[32];
                memset(&ti, 0, sizeof ti);
                ti.cbSize = TTTOOLINFOW_V2_SIZE;
                SendMessageW(tipwnd, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
                id_into(id, sizeof id, ti.uId);
                printf(" %s %x", id, ti.uFlags);
            }
            printf("\n");
        }
        DestroyWindow(bar);
    }
    bar = 0;

    /* 0x40: added by TTM_ADDTOOLA, for a window of an ANSI class, and
     * after TTM_SETTOOLINFOW with uFlags 0. */
    WNDCLASSA wa;
    memset(&wa, 0, sizeof wa);
    wa.lpfnWndProc = ansi_proc;
    wa.hInstance = GetModuleHandleW(0);
    wa.lpszClassName = "Tip1229A";
    RegisterClassA(&wa);
    ansiwnd = CreateWindowExA(0, "Tip1229A", "A", WS_CHILD | WS_VISIBLE, 0, 0, 50, 50, top, 0, 0, 0);
    tipwnd = CreateWindowExW(0, TOOLTIPS_CLASSW, 0, WS_POPUP, 0, 0, 0, 0, top, 0, 0, 0);
    struct { int ansi_add; HWND *window; UINT flags; UINT id; } adds[] = {
        {1, &top, 0, 70}, {0, &ansiwnd, 0, 71}, {1, &ansiwnd, 0, 72}, {1, &top, 0x40, 73}, {0, &top, 0, 74},
        {0, &ansiwnd, 0x40, 75},
    };
    for (int i = 0; i < 6; i++) {
        notes[0] = 0;
        LRESULT r;
        if (adds[i].ansi_add) {
            TTTOOLINFOA ti;
            memset(&ti, 0, sizeof ti);
            ti.cbSize = TTTOOLINFOA_V2_SIZE;
            ti.uFlags = adds[i].flags;
            ti.hwnd = *adds[i].window;
            ti.uId = adds[i].id;
            ti.lpszText = LPSTR_TEXTCALLBACKA;
            r = SendMessageW(tipwnd, TTM_ADDTOOLA, 0, (LPARAM)&ti);
        } else {
            TOOLINFOW ti;
            memset(&ti, 0, sizeof ti);
            ti.cbSize = TTTOOLINFOW_V2_SIZE;
            ti.uFlags = adds[i].flags;
            ti.hwnd = *adds[i].window;
            ti.uId = adds[i].id;
            ti.lpszText = LPSTR_TEXTCALLBACKW;
            r = SendMessageW(tipwnd, TTM_ADDTOOLW, 0, (LPARAM)&ti);
        }
        printf("  %s flags %x on %s id %u -> %d%s\n", adds[i].ansi_add ? "TTM_ADDTOOLA" : "TTM_ADDTOOLW", adds[i].flags, who(*adds[i].window), adds[i].id, (int)r, notes);
    }
    tools("ANSI and Unicode", tipwnd);
    {
        TOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        ti.hwnd = top;
        ti.uId = 74;
        ti.lpszText = LPSTR_TEXTCALLBACKW;
        SendMessageW(tipwnd, TTM_SETTOOLINFOW, 0, (LPARAM)&ti);
        TTTOOLINFOA ta;
        memset(&ta, 0, sizeof ta);
        ta.cbSize = TTTOOLINFOA_V2_SIZE;
        ta.hwnd = top;
        ta.uId = 70;
        ta.lpszText = LPSTR_TEXTCALLBACKA;
        SendMessageW(tipwnd, TTM_SETTOOLINFOA, 0, (LPARAM)&ta);
        ti.hwnd = ansiwnd;
        ti.uId = 71;
        ti.uFlags = 0x40;
        notes[0] = 0;
        SendMessageW(tipwnd, TTM_SETTOOLINFOW, 0, (LPARAM)&ti);
        printf("  TTM_SETTOOLINFOW flags 40 on 71:%s\n", notes);
    }
    tools("TTM_SETTOOLINFOW flags 0 on 74, TTM_SETTOOLINFOA flags 0 on 70, TTM_SETTOOLINFOW flags 40 on 71", tipwnd);
    {
        TOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        ti.hwnd = ansiwnd;
        ti.uId = 71;
        SendMessageW(tipwnd, TTM_DELTOOLW, 0, (LPARAM)&ti);
        int count = (int)SendMessageW(tipwnd, TTM_GETTOOLCOUNT, 0, 0);
        printf("  TTM_DELTOOLW 71:");
        for (int i = 0; i < count; i++) {
            char id[32];
            memset(&ti, 0, sizeof ti);
            ti.cbSize = TTTOOLINFOW_V2_SIZE;
            SendMessageW(tipwnd, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
            id_into(id, sizeof id, ti.uId);
            printf(" %s", id);
        }
        printf("\n");
    }
    DestroyWindow(tipwnd);
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
