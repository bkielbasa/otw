/* What a toolbar answers a tooltip that is not its own (#1296).
 *
 * tip1280.c found a tooltip of the program's own given a toolbar's tools
 * (callbacks) marking them TTF_UNICODE and finding the buttons' tools
 * only when the parent answered TTN_GETDISPINFOW. This asks the toolbar
 * directly. A Unicode parent (class and toolbar made with W) and an ANSI
 * one (with A); a toolbar TBSTYLE_LIST with TBSTYLE_EX_MIXEDBUTTONS and
 * five buttons (1 "Text", 2 string 0 "Numbered", 3 no label, 4
 * I_IMAGENONE "None", 5 "Shown" BTNS_SHOWTEXT), with TBSTYLE_TOOLTIPS,
 * without, and with it given our tooltip by TB_SETTOOLTIPS; the parent
 * silent, answering TTN_GETDISPINFO with a text, or answering
 * TBN_GETINFOTIP. The parent logs every WM_NOTIFY and WM_NOTIFYFORMAT
 * it gets (code, idFrom, who sent it, the NMTTDISPINFO fields as they
 * came); the toolbar (subclassed) logs what a tooltip sends it.
 *
 * Per case: WM_NOTIFYFORMAT sent to the toolbar from our tooltip, its
 * own, the parent and none (NF_QUERY), then from ours NF_REQUERY;
 * TTN_GETDISPINFOW (flags 0x40, lpszText at szText, lParam 0x55) and
 * TTN_GETDISPINFOA (flags 0, lpszText at szText) sent to the toolbar from
 * our tooltip and from its own, for buttons 1 to 5, an id 7 that is no
 * button and the toolbar's own id (TTF_IDISHWND); then our tooltip given
 * callback tools (the toolbar TTF_IDISHWND, each button, 7) with their
 * flags, and TTM_GETTEXTW of each; then a plain child window ("pane",
 * DefWindowProc) with a callback tool 9 and its own TTF_IDISHWND tool on
 * our tooltip, TTM_GETTEXTW of each, the pane writing down what the
 * tooltip sends it.
 *
 *   cl /nologo /W3 tb1296.c user32.lib comctl32.lib gdi32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetb1296v6.exe tb1296.c user32.lib comctl32.lib gdi32.lib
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

static HWND top, bar, own, ours, pane;
static int answers, bar_logging;
static WNDPROC bar_old;
static char notes[4096];

static void note(const char *format, ...) {
    va_list args;
    va_start(args, format);
    size_t used = strlen(notes);
    vsnprintf(notes + used, sizeof notes - used, format, args);
    va_end(args);
}

static const char *who(HWND h) {
    static char name[64];
    if (!h) return "0";
    if (h == top) return "parent";
    if (h == bar) return "bar";
    if (h == ours) return "ours";
    if (h == own) return "own";
    if (h == pane) return "pane";
    GetClassNameA(h, name, sizeof name);
    return name;
}

static const char *id_of(UINT_PTR id) {
    static char text[32];
    if (id && (HWND)id == bar) return "bar";
    if (id && (HWND)id == pane) return "pane";
    snprintf(text, sizeof text, "%d", (int)id);
    return text;
}

static void wide_into(char *out, size_t size, const WCHAR *text, int length) {
    size_t at = 0;
    out[0] = 0;
    for (int i = 0; i < length && text[i] && at + 8 < size; i++)
        at += snprintf(out + at, size - at, text[i] < 0x80 ? "%c" : "\\u%04x", text[i]);
}

static void ansi_into(char *out, size_t size, const char *text, int length) {
    size_t at = 0;
    out[0] = 0;
    for (int i = 0; i < length && text[i] && at + 8 < size; i++)
        at += snprintf(out + at, size - at, (unsigned char)text[i] < 0x80 ? "%c" : "\\x%02x", (unsigned char)text[i]);
}

/* Where lpszText points: null, callback, id N, szText, other. */
static const char *place(const void *p, const void *sz) {
    static char text[32];
    if (!p) return "null";
    if (p == (void *)LPSTR_TEXTCALLBACKW) return "callback";
    if (IS_INTRESOURCE(p)) {
        snprintf(text, sizeof text, "id %d", (int)(INT_PTR)p);
        return text;
    }
    return p == sz ? "szText" : "other";
}

static int is_text(const void *p) {
    return p && p != (void *)LPSTR_TEXTCALLBACKW && !IS_INTRESOURCE(p);
}

/* An NMTTDISPINFO as it is: where lpszText points, its text, flags,
 * lParam, hinst set or 0. */
static void dispinfo_note(const char *tag, LPARAM lp) {
    NMHDR *h = (NMHDR *)lp;
    char text[256];
    if (h->code == TTN_GETDISPINFOW) {
        NMTTDISPINFOW *d = (NMTTDISPINFOW *)lp;
        wide_into(text, sizeof text, is_text(d->lpszText) ? d->lpszText : L"", 80);
        note(" %sTTN_GETDISPINFOW(from %s, id %s, %s \"%s\", flags %x, lParam %x, hinst %s)", tag, who(h->hwndFrom), id_of(h->idFrom), place(d->lpszText, d->szText), text, d->uFlags, (unsigned)d->lParam, d->hinst ? "set" : "0");
    } else {
        NMTTDISPINFOA *d = (NMTTDISPINFOA *)lp;
        ansi_into(text, sizeof text, is_text(d->lpszText) ? d->lpszText : "", 80);
        note(" %sTTN_GETDISPINFOA(from %s, id %s, %s \"%s\", flags %x, lParam %x, hinst %s)", tag, who(h->hwndFrom), id_of(h->idFrom), place(d->lpszText, d->szText), text, d->uFlags, (unsigned)d->lParam, d->hinst ? "set" : "0");
    }
}

static LRESULT parent_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, int wide) {
    if (msg == WM_NOTIFYFORMAT) {
        LRESULT r = wide ? DefWindowProcW(hwnd, msg, wp, lp) : DefWindowProcA(hwnd, msg, wp, lp);
        note(" parent WM_NOTIFYFORMAT(from %s, %s) -> %d", who((HWND)wp), lp == NF_QUERY ? "NF_QUERY" : lp == NF_REQUERY ? "NF_REQUERY" : "other", (int)r);
        return r;
    }
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lp;
        char text[256];
        switch ((int)h->code) {
        case TBN_GETINFOTIPW: {
            NMTBGETINFOTIPW *i = (NMTBGETINFOTIPW *)lp;
            wide_into(text, sizeof text, i->pszText ? i->pszText : L"", 80);
            note(" parent TBN_GETINFOTIPW(from %s, item %d, %d, \"%s\")", who(h->hwndFrom), i->iItem, i->cchTextMax, text);
            if (answers == 2 && i->pszText) lstrcpynW(i->pszText, L"InfoW", i->cchTextMax);
            return 0;
        }
        case TBN_GETINFOTIPA: {
            NMTBGETINFOTIPA *i = (NMTBGETINFOTIPA *)lp;
            ansi_into(text, sizeof text, i->pszText ? i->pszText : "", 80);
            note(" parent TBN_GETINFOTIPA(from %s, item %d, %d, \"%s\")", who(h->hwndFrom), i->iItem, i->cchTextMax, text);
            if (answers == 2 && i->pszText) lstrcpynA(i->pszText, "InfoA", i->cchTextMax);
            return 0;
        }
        case TTN_GETDISPINFOW:
            dispinfo_note("parent ", lp);
            if (answers == 1) ((NMTTDISPINFOW *)lp)->lpszText = L"ParentW";
            return 0;
        case TTN_GETDISPINFOA:
            dispinfo_note("parent ", lp);
            if (answers == 1) ((NMTTDISPINFOA *)lp)->lpszText = "ParentA";
            return 0;
        default:
            note(" parent notify %d(from %s, id %s)", (int)h->code, who(h->hwndFrom), id_of(h->idFrom));
            return 0;
        }
    }
    return wide ? DefWindowProcW(hwnd, msg, wp, lp) : DefWindowProcA(hwnd, msg, wp, lp);
}

static LRESULT CALLBACK proc_w(HWND h, UINT m, WPARAM w, LPARAM l) { return parent_proc(h, m, w, l, 1); }
static LRESULT CALLBACK proc_a(HWND h, UINT m, WPARAM w, LPARAM l) { return parent_proc(h, m, w, l, 0); }

/* The toolbar subclassed: what a tooltip sends it, and its answer. */
static LRESULT CALLBACK bar_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    int log = bar_logging && ((msg == WM_NOTIFYFORMAT) || (msg == WM_NOTIFY && (((NMHDR *)lp)->code == TTN_GETDISPINFOW || ((NMHDR *)lp)->code == TTN_GETDISPINFOA)));
    if (log && msg == WM_NOTIFY) dispinfo_note("bar<-", lp);
    LRESULT r = CallWindowProcW(bar_old, h, msg, wp, lp);
    if (log && msg == WM_NOTIFYFORMAT) note(" bar<-WM_NOTIFYFORMAT(from %s, %s) -> %d", who((HWND)wp), lp == NF_QUERY ? "NF_QUERY" : lp == NF_REQUERY ? "NF_REQUERY" : "other", (int)r);
    if (log && msg == WM_NOTIFY) {
        note(" ->");
        dispinfo_note("", lp);
    }
    return r;
}

/* The pane: DefWindowProc, writing down what a tooltip sends it. */
static LRESULT pane_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp, int wide) {
    int log = bar_logging && ((msg == WM_NOTIFYFORMAT) || (msg == WM_NOTIFY && (((NMHDR *)lp)->code == TTN_GETDISPINFOW || ((NMHDR *)lp)->code == TTN_GETDISPINFOA)));
    if (log && msg == WM_NOTIFY) dispinfo_note("pane<-", lp);
    LRESULT r = wide ? DefWindowProcW(h, msg, wp, lp) : DefWindowProcA(h, msg, wp, lp);
    if (log && msg == WM_NOTIFYFORMAT) note(" pane<-WM_NOTIFYFORMAT(from %s, %s) -> %d", who((HWND)wp), lp == NF_QUERY ? "NF_QUERY" : lp == NF_REQUERY ? "NF_REQUERY" : "other", (int)r);
    return r;
}

static LRESULT CALLBACK pane_w(HWND h, UINT m, WPARAM w, LPARAM l) { return pane_proc(h, m, w, l, 1); }
static LRESULT CALLBACK pane_a(HWND h, UINT m, WPARAM w, LPARAM l) { return pane_proc(h, m, w, l, 0); }

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(240000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

static void one_button(TBBUTTON *b, int image, int command, int style, INT_PTR string) {
    memset(b, 0, sizeof *b);
    b->iBitmap = image;
    b->idCommand = command;
    b->fsState = TBSTATE_ENABLED;
    b->fsStyle = (BYTE)style;
    b->iString = string;
}

static void make_bar(int wide, int kind, HIMAGELIST images) {
    DWORD style = WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_LIST | (kind != 1 ? TBSTYLE_TOOLTIPS : 0);
    TBBUTTON b[5];
    if (wide)
        bar = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", style, 10, 150, 700, 40, top, (HMENU)102, 0, 0);
    else
        bar = CreateWindowExA(0, TOOLBARCLASSNAMEA, "", style, 10, 150, 700, 40, top, (HMENU)102, 0, 0);
    SendMessageW(bar, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    SendMessageW(bar, TB_SETIMAGELIST, 0, (LPARAM)images);
    SendMessageW(bar, TB_SETEXTENDEDSTYLE, 0, TBSTYLE_EX_MIXEDBUTTONS);
    if (wide) {
        SendMessageW(bar, TB_ADDSTRINGW, 0, (LPARAM)L"Numbered\0");
        one_button(&b[0], 0, 1, BTNS_BUTTON, (INT_PTR)L"Text");
        one_button(&b[1], 1, 2, BTNS_BUTTON, 0);
        one_button(&b[2], 2, 3, BTNS_BUTTON, -1);
        one_button(&b[3], I_IMAGENONE, 4, BTNS_BUTTON, (INT_PTR)L"None");
        one_button(&b[4], 0, 5, BTNS_BUTTON | BTNS_SHOWTEXT, (INT_PTR)L"Shown");
        SendMessageW(bar, TB_ADDBUTTONSW, 5, (LPARAM)b);
    } else {
        SendMessageA(bar, TB_ADDSTRINGA, 0, (LPARAM) "Numbered\0");
        one_button(&b[0], 0, 1, BTNS_BUTTON, (INT_PTR) "Text");
        one_button(&b[1], 1, 2, BTNS_BUTTON, 0);
        one_button(&b[2], 2, 3, BTNS_BUTTON, -1);
        one_button(&b[3], I_IMAGENONE, 4, BTNS_BUTTON, (INT_PTR) "None");
        one_button(&b[4], 0, 5, BTNS_BUTTON | BTNS_SHOWTEXT, (INT_PTR) "Shown");
        SendMessageA(bar, TB_ADDBUTTONSA, 5, (LPARAM)b);
    }
    UpdateWindow(bar);
}

static void ask(HWND from, UINT_PTR id, int idishwnd) {
    char text[256];
    NMTTDISPINFOW w;
    memset(&w, 0, sizeof w);
    w.hdr.hwndFrom = from;
    w.hdr.idFrom = id;
    w.hdr.code = TTN_GETDISPINFOW;
    w.uFlags = 0x40 | (idishwnd ? TTF_IDISHWND : 0);
    w.lpszText = w.szText;
    w.lParam = 0x55;
    notes[0] = 0;
    LRESULT r = SendMessageW(bar, WM_NOTIFY, id, (LPARAM)&w);
    wide_into(text, sizeof text, is_text(w.lpszText) ? w.lpszText : L"", 80);
    printf("    %s asks %s: W -> %d%s; %s \"%s\" flags %x lParam %x hinst %s", who(from), id_of(id), (int)r, notes, place(w.lpszText, w.szText), text, w.uFlags, (unsigned)w.lParam, w.hinst ? "set" : "0");

    NMTTDISPINFOA a;
    memset(&a, 0, sizeof a);
    a.hdr.hwndFrom = from;
    a.hdr.idFrom = id;
    a.hdr.code = TTN_GETDISPINFOA;
    a.uFlags = idishwnd ? TTF_IDISHWND : 0;
    a.lpszText = a.szText;
    a.lParam = 0x55;
    notes[0] = 0;
    r = SendMessageW(bar, WM_NOTIFY, id, (LPARAM)&a);
    ansi_into(text, sizeof text, is_text(a.lpszText) ? a.lpszText : "", 80);
    printf("; A -> %d%s; %s \"%s\" flags %x lParam %x hinst %s\n", (int)r, notes, place(a.lpszText, a.szText), text, a.uFlags, (unsigned)a.lParam, a.hinst ? "set" : "0");
    fflush(stdout);
}

static void format_from(HWND from, LPARAM how) {
    notes[0] = 0;
    LRESULT r = SendMessageW(bar, WM_NOTIFYFORMAT, (WPARAM)from, how);
    printf(" %s %s -> %d%s;", who(from), how == NF_QUERY ? "NF_QUERY" : "NF_REQUERY", (int)r, notes);
}

static void add_tool(HWND tip, HWND hwnd, UINT_PTR id, UINT flags, RECT rect) {
    TTTOOLINFOW ti;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V2_SIZE;
    ti.uFlags = flags;
    ti.hwnd = hwnd;
    ti.uId = id;
    ti.rect = rect;
    ti.lpszText = LPSTR_TEXTCALLBACKW;
    notes[0] = 0;
    bar_logging = 1;
    LRESULT r = SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    bar_logging = 0;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V2_SIZE;
    ti.hwnd = hwnd;
    ti.uId = id;
    SendMessageW(tip, TTM_GETTOOLINFOW, 0, (LPARAM)&ti);
    printf("    add %s -> %d flags %x%s\n", id_of(id), (int)r, ti.uFlags, notes);
}

static void get_text(HWND tip, HWND hwnd, UINT_PTR id) {
    WCHAR buf[100];
    char text[256];
    TTTOOLINFOW ti;
    memset(buf, 0, sizeof buf);
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V2_SIZE;
    ti.hwnd = hwnd;
    ti.uId = id;
    ti.lpszText = buf;
    notes[0] = 0;
    bar_logging = 1;
    SendMessageW(tip, TTM_GETTEXTW, 100, (LPARAM)&ti);
    bar_logging = 0;
    wide_into(text, sizeof text, buf, 100);
    printf("    text %s:%s; \"%s\"\n", id_of(id), notes, text);
    fflush(stdout);
}

static void one_case(int wide, int kind, HIMAGELIST images) {
    static const char *kinds[] = {"TBSTYLE_TOOLTIPS", "no TBSTYLE_TOOLTIPS", "TB_SETTOOLTIPS ours"};
    static const char *modes[] = {"silent", "answering TTN_GETDISPINFO", "answering TBN_GETINFOTIP"};
    notes[0] = 0;
    make_bar(wide, kind, images);
    own = (HWND)SendMessageW(bar, TB_GETTOOLTIPS, 0, 0);
    if (wide)
        ours = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, 0, WS_POPUP | TTS_ALWAYSTIP, 0, 0, 0, 0, top, 0, 0, 0);
    else
        ours = CreateWindowExA(WS_EX_TOPMOST, TOOLTIPS_CLASSA, 0, WS_POPUP | TTS_ALWAYSTIP, 0, 0, 0, 0, top, 0, 0, 0);
    if (kind == 2)
        SendMessageW(bar, TB_SETTOOLTIPS, (WPARAM)ours, 0);
    printf("  %s parent, %s, parent %s:%s; TB_GETTOOLTIPS %s\n", wide ? "Unicode" : "ANSI", kinds[kind], modes[answers], notes, who((HWND)SendMessageW(bar, TB_GETTOOLTIPS, 0, 0)));
    bar_old = (WNDPROC)SetWindowLongPtrW(bar, GWLP_WNDPROC, (LONG_PTR)bar_proc);
    printf("    WM_NOTIFYFORMAT:");
    format_from(ours, NF_QUERY);
    if (own) format_from(own, NF_QUERY);
    format_from(top, NF_QUERY);
    format_from(0, NF_QUERY);
    printf("\n");
    HWND askers[2] = {ours, own};
    for (int k = 0; k < 2; k++) {
        if (!askers[k]) continue;
        for (int id = 1; id <= 5; id++) ask(askers[k], id, 0);
        ask(askers[k], 7, 0);
        ask(askers[k], (UINT_PTR)bar, 1);
    }
    RECT none = {0, 0, 0, 0};
    add_tool(ours, bar, (UINT_PTR)bar, TTF_IDISHWND, none);
    for (int id = 1; id <= 5; id++) {
        RECT r;
        SendMessageW(bar, TB_GETRECT, id, (LPARAM)&r);
        add_tool(ours, bar, id, 0, r);
    }
    RECT seven = {600, 0, 640, 22};
    add_tool(ours, bar, 7, 0, seven);
    get_text(ours, bar, (UINT_PTR)bar);
    for (int id = 1; id <= 5; id++) get_text(ours, bar, id);
    get_text(ours, bar, 7);
    if (wide)
        pane = CreateWindowExW(0, L"Tb1296Pane", L"", WS_CHILD | WS_VISIBLE, 10, 200, 100, 40, top, (HMENU)103, 0, 0);
    else
        pane = CreateWindowExA(0, "Tb1296PaneA", "", WS_CHILD | WS_VISIBLE, 10, 200, 100, 40, top, (HMENU)103, 0, 0);
    RECT r9 = {0, 0, 50, 40};
    add_tool(ours, pane, 9, 0, r9);
    add_tool(ours, pane, (UINT_PTR)pane, TTF_IDISHWND, none);
    get_text(ours, pane, 9);
    get_text(ours, pane, (UINT_PTR)pane);
    printf("    WM_NOTIFYFORMAT:");
    format_from(ours, NF_REQUERY);
    printf("\n");
    fflush(stdout);
    DestroyWindow(pane);
    pane = 0;
    SetWindowLongPtrW(bar, GWLP_WNDPROC, (LONG_PTR)bar_old);
    DestroyWindow(ours);
    DestroyWindow(bar);
    own = ours = bar = 0;
}

int wmain(void) {
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    HIMAGELIST images = ImageList_Create(16, 16, ILC_COLOR32, 3, 1);
    HDC screen = GetDC(0);
    for (int i = 0; i < 3; i++) {
        HBITMAP bmp = CreateCompatibleBitmap(screen, 16, 16);
        ImageList_Add(images, bmp, 0);
        DeleteObject(bmp);
    }
    ReleaseDC(0, screen);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.hInstance = GetModuleHandleW(0);
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    wc.lpfnWndProc = proc_w;
    wc.lpszClassName = L"Tb1296";
    RegisterClassW(&wc);
    wc.lpfnWndProc = pane_w;
    wc.lpszClassName = L"Tb1296Pane";
    RegisterClassW(&wc);
    WNDCLASSA wa;
    memset(&wa, 0, sizeof wa);
    wa.hInstance = GetModuleHandleW(0);
    wa.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wa.hCursor = LoadCursor(0, IDC_ARROW);
    wa.lpfnWndProc = proc_a;
    wa.lpszClassName = "Tb1296A";
    RegisterClassA(&wa);
    wa.lpfnWndProc = pane_a;
    wa.lpszClassName = "Tb1296PaneA";
    RegisterClassA(&wa);
    printf("tb1296: comctl32 %s, %d-bit\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", (int)sizeof(void *) * 8);
    fflush(stdout);
    for (int wide = 1; wide >= 0; wide--) {
        if (wide)
            top = CreateWindowExW(0, L"Tb1296", L"Tb1296", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 800, 340, 0, 0, 0, 0);
        else
            top = CreateWindowExA(0, "Tb1296A", "Tb1296A", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 800, 340, 0, 0, 0, 0);
        for (int kind = 0; kind < 3; kind++)
            for (answers = 0; answers < 3; answers++)
                one_case(wide, kind, images);
        DestroyWindow(top);
    }
    printf("done\n");
    return 0;
}
