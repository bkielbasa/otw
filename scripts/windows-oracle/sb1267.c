/* The tools of a status bar's own tooltip (#1267).
 *
 * A status bar with SBARS_TOOLTIPS (SBT_TOOLTIPS) makes a tooltip; it
 * has no message that gives it, so it is found among the thread's
 * tooltips_class32 windows by its owner. This lists the tooltip's tools
 * (TTM_ENUMTOOLSW: uFlags, hwnd, uId, rect, hinst, lpszText, lParam,
 * with what TTM_GETTEXTW asked the parent) after the bar is made, after
 * SB_SETPARTS, SB_SETTEXTW, SB_SETTIPTEXTW/A, SB_SETICON, SB_SIMPLE on
 * and off, fewer and more parts and a resize; what SB_GETTIPTEXTA/W
 * answer; what the bar answers a TTN_GETDISPINFOW/A sent to it for
 * each part (a text that fits, one cut off, an icon alone, nothing; a
 * tip set or not; the parent silent or answering), with the
 * notifications the parent got; then the pointer put on each part's
 * middle (SetCursorPos) and the tooltip watched for 1.5 s.
 *
 *   cl /nologo /W3 sb1267.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fesb1267v6.exe sb1267.c user32.lib gdi32.lib comctl32.lib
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

static HWND top, bar, tipwnd;
static char notes[4096];
static int parent_answers;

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

static const char *who(HWND h) {
    if (!h) return "0";
    if (h == top) return "parent";
    if (h == bar) return "bar";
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

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lp;
        char text[256], id[32];
        id_into(id, sizeof id, h->idFrom);
        switch ((int)h->code) {
        case NM_TOOLTIPSCREATED: {
            NMTOOLTIPSCREATED *c = (NMTOOLTIPSCREATED *)lp;
            note(" NM_TOOLTIPSCREATED(from %s, id %s, tip %s)", who(h->hwndFrom), id, c->hwndToolTips ? "given" : "0");
            return 0;
        }
        case TTN_GETDISPINFOW: {
            NMTTDISPINFOW *d = (NMTTDISPINFOW *)lp;
            const WCHAR *in = d->lpszText && !IS_INTRESOURCE(d->lpszText) && d->lpszText != LPSTR_TEXTCALLBACKW ? d->lpszText : L"";
            wide_into(text, sizeof text, in, 80);
            note(" TTN_GETDISPINFOW(from %s, id %s, flags %x, lpszText %s \"%s\")", who(h->hwndFrom), id, d->uFlags,
                 !d->lpszText ? "null" : d->lpszText == d->szText ? "szText" : "other", text);
            if (parent_answers)
                d->lpszText = L"from the parent";
            return 0;
        }
        case TTN_GETDISPINFOA: {
            NMTTDISPINFOA *d = (NMTTDISPINFOA *)lp;
            note(" TTN_GETDISPINFOA(from %s, id %s, flags %x)", who(h->hwndFrom), id, d->uFlags);
            if (parent_answers)
                d->lpszText = "from the parent A";
            return 0;
        }
        case TTN_SHOW:
            note(" TTN_SHOW(id %s)", id);
            return 0;
        case TTN_POP:
            note(" TTN_POP(id %s)", id);
            return 0;
        default:
            note(" notify %d from %s id %s", (int)h->code, who(h->hwndFrom), id);
            return 0;
        }
    }
    if (msg == WM_SIZE && bar)
        SendMessageW(bar, WM_SIZE, wp, lp);
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(150000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

/* A crash: its code, and where (module and offset). */
static LONG WINAPI crashed(EXCEPTION_POINTERS *e) {
    void *pc = e->ExceptionRecord->ExceptionAddress;
    HMODULE module = 0;
    char name[MAX_PATH] = "?";
    GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCSTR)pc, &module);
    if (module)
        GetModuleFileNameA(module, name, MAX_PATH);
    printf("\ncrashed: %lx at %s+%llx, notes:%s\n", (unsigned long)e->ExceptionRecord->ExceptionCode, strrchr(name, '\\') ? strrchr(name, '\\') + 1 : name,
           (unsigned long long)((char *)pc - (char *)module), notes);
    ExitProcess(4);
}

static HWND found[16];
static int nfound;

static BOOL CALLBACK each_window(HWND h, LPARAM lp) {
    (void)lp;
    WCHAR cls[64];
    GetClassNameW(h, cls, 64);
    if (!lstrcmpiW(cls, TOOLTIPS_CLASSW) && nfound < 16)
        found[nfound++] = h;
    return TRUE;
}

/* The thread's tooltips, which of them the bar owns. */
static HWND bars_tip(const char *when) {
    nfound = 0;
    EnumThreadWindows(GetCurrentThreadId(), each_window, 0);
    HWND mine = 0;
    printf("  %s: %d tooltips:", when, nfound);
    for (int i = 0; i < nfound; i++) {
        HWND owner = GetWindow(found[i], GW_OWNER);
        printf(" owner %s parent %s style %lx exstyle %lx;", owner == bar ? "bar" : owner == top ? "parent" : owner ? "other" : "0",
               GetParent(found[i]) == bar ? "bar" : GetParent(found[i]) ? "other" : "0",
               (unsigned long)GetWindowLongW(found[i], GWL_STYLE), (unsigned long)GetWindowLongW(found[i], GWL_EXSTYLE));
        /* (Owned by the bar's parent, the window a popup can have as
         * owner; the probe makes no tooltip of its own.) */
        mine = found[i];
    }
    printf("\n");
    return mine;
}

static void tools(const char *when) {
    tipwnd = bars_tip(when);
    if (!tipwnd) {
        printf("  %s: no tooltip\n", when);
        return;
    }
    int count = (int)SendMessageW(tipwnd, TTM_GETTOOLCOUNT, 0, 0);
    printf("  %s: %d tools\n", when, count);
    for (int i = 0; i < count; i++) {
        TOOLINFOW ti;
        WCHAR buf[100];
        char text[256], id[32];
        memset(&ti, 0, sizeof ti);
        memset(buf, 0, sizeof buf);
        ti.cbSize = TTTOOLINFOW_V2_SIZE;
        ti.lpszText = buf;
        LRESULT ok = SendMessageW(tipwnd, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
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
        SendMessageW(tipwnd, TTM_GETTEXTW, 100, (LPARAM)&q);
        wide_into(text, sizeof text, buf, 100);
        printf("; TTM_GETTEXTW%s; \"%s\"\n", notes, text);
    }
    fflush(stdout);
}

static void part_rects(void) {
    int count = (int)SendMessageW(bar, SB_GETPARTS, 0, 0);
    RECT c;
    GetClientRect(bar, &c);
    printf("  client (%d, %d), %d parts:", (int)c.right, (int)c.bottom, count);
    for (int i = 0; i < count; i++) {
        RECT r;
        SendMessageW(bar, SB_GETRECT, i, (LPARAM)&r);
        printf(" (%d, %d, %d, %d)", (int)r.left, (int)r.top, (int)r.right, (int)r.bottom);
    }
    printf("\n");
}

static void set_parts(int n, const int *edges) {
    SendMessageW(bar, SB_SETPARTS, n, (LPARAM)edges);
}

/* SB_GETTIPTEXT of each part; version 5 only of the parts in `v5_safe`:
 * it crashes (comctl32 5.82, c0000005) on a part with no tip. */
static void get_tips(int v5_safe) {
    int v6 = GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") != 0;
    for (int part = 0; part < 6; part++) {
        if (!v6 && !(v5_safe & (1 << part))) {
            printf("  SB_GETTIPTEXT part %d: not asked (version 5)\n", part);
            continue;
        }
        WCHAR w[64];
        char a[64], text[256], atext[256];
        for (int i = 0; i < 64; i++) { w[i] = L'#'; a[i] = '#'; }
        notes[0] = 0;
        LRESULT rw = SendMessageW(bar, SB_GETTIPTEXTW, MAKEWPARAM(part, 64), (LPARAM)w);
        LRESULT ra = SendMessageW(bar, SB_GETTIPTEXTA, MAKEWPARAM(part, 64), (LPARAM)a);
        w[63] = 0;
        a[63] = 0;
        wide_into(text, sizeof text, w, 64);
        snprintf(atext, sizeof atext, "%s", a);
        WCHAR s[8];
        char small[64];
        for (int i = 0; i < 8; i++) s[i] = L'#';
        LRESULT rs = SendMessageW(bar, SB_GETTIPTEXTW, MAKEWPARAM(part, 4), (LPARAM)s);
        int at = 0;
        for (int i = 0; i < 8; i++)
            at += snprintf(small + at, sizeof small - at, "%s%x", i ? " " : "", s[i]);
        char as[8];
        for (int i = 0; i < 8; i++) as[i] = '#';
        SendMessageW(bar, SB_GETTIPTEXTA, MAKEWPARAM(part, 4), (LPARAM)as);
        for (int i = 0; i < 8; i++)
            at += snprintf(small + at, sizeof small - at, "%s%x", i ? " " : "; A in 4: ", (unsigned char)as[i]);
        printf("  SB_GETTIPTEXT part %d: W -> %d \"%s\"; A -> %d \"%s\"; W in 4 -> %d \"%s\"%s\n", part, (int)rw, text, (int)ra, atext, (int)rs, small, notes);
    }
    fflush(stdout);
}

/* TTN_GETDISPINFOW (and A) sent to the bar for `part` as its tooltip
 * sends it: what lpszText is after, with the parent's notifications. */
static void ask(int part) {
    NMTTDISPINFOW d;
    char text[256];
    memset(&d, 0, sizeof d);
    d.hdr.hwndFrom = tipwnd;
    d.hdr.idFrom = part;
    d.hdr.code = TTN_GETDISPINFOW;
    d.uFlags = 0x40;
    d.lpszText = d.szText;
    notes[0] = 0;
    LRESULT r = SendMessageW(bar, WM_NOTIFY, part, (LPARAM)&d);
    const WCHAR *in = d.lpszText && !IS_INTRESOURCE(d.lpszText) && d.lpszText != LPSTR_TEXTCALLBACKW ? d.lpszText : L"";
    wide_into(text, sizeof text, in, 80);
    printf("    part %d: W -> %d, lpszText %s \"%s\", flags %x, hinst %s;%s", part, (int)r,
           !d.lpszText ? "null" : d.lpszText == d.szText ? "szText" : IS_INTRESOURCE(d.lpszText) ? "id" : "other", text, d.uFlags,
           d.hinst ? "set" : "0", notes);
    NMTTDISPINFOA da;
    memset(&da, 0, sizeof da);
    da.hdr.hwndFrom = tipwnd;
    da.hdr.idFrom = part;
    da.hdr.code = TTN_GETDISPINFOA;
    da.lpszText = da.szText;
    notes[0] = 0;
    r = SendMessageW(bar, WM_NOTIFY, part, (LPARAM)&da);
    printf(" A -> %d, lpszText %s \"%s\";%s\n", (int)r,
           !da.lpszText ? "null" : da.lpszText == da.szText ? "szText" : IS_INTRESOURCE(da.lpszText) ? "id" : "other",
           da.lpszText && !IS_INTRESOURCE(da.lpszText) ? da.lpszText : "", notes);
    fflush(stdout);
}

static void pump(int ms) {
    DWORD until = GetTickCount() + ms;
    while ((int)(until - GetTickCount()) > 0) {
        MSG m;
        while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        Sleep(10);
    }
}

/* The pointer resting on `part`'s middle for 1.5 s: is the tooltip
 * shown, with what text. */
static void hover(int part) {
    RECT r;
    SendMessageW(bar, SB_GETRECT, part, (LPARAM)&r);
    MapWindowPoints(bar, 0, (POINT *)&r, 2);
    SetCursorPos(5, 5);
    pump(300);
    SendMessageW(tipwnd, TTM_POP, 0, 0);
    notes[0] = 0;
    POINT p = {(r.left + r.right) / 2, (r.top + r.bottom) / 2};
    BOOL moved = SetCursorPos(p.x, p.y);
    pump(50);
    SetCursorPos(p.x + 1, p.y);
    pump(1000);
    POINT at;
    GetCursorPos(&at);
    WCHAR buf[100];
    char text[256];
    memset(buf, 0, sizeof buf);
    HWND tip = bars_tip("after 1 s");
    if (tip)
        tipwnd = tip;
    GetWindowTextW(tip, buf, 100);
    wide_into(text, sizeof text, buf, 100);
    printf("    part %d: pointer %s (%s), tooltip %s \"%s\";%s\n", part, moved ? "set" : "not set",
           at.x == p.x + 1 && at.y == p.y ? "there" : "elsewhere", tip && IsWindowVisible(tip) ? "shown" : "hidden", text, notes);
    notes[0] = 0;
    pump(500);
    printf("      0.5 s more:%s\n", notes);
    fflush(stdout);
}

int wmain(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    SetUnhandledExceptionFilter(crashed);
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Sb1267";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(WS_EX_TOPMOST, L"Sb1267", L"Sb1267", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 800, 300, 0, 0, 0, 0);
    SetForegroundWindow(top);
    printf("sb1267: comctl32 %s\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5");
    fflush(stdout);

    notes[0] = 0;
    bar = CreateWindowExW(0, STATUSCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | SBARS_SIZEGRIP | SBARS_TOOLTIPS, 0, 0, 0, 0, top, (HMENU)103, 0, 0);
    printf("SBARS_TOOLTIPS bar: created;%s\n", notes);
    tipwnd = bars_tip("made");
    part_rects();
    tools("made");

    int edges[4] = {150, 300, 450, -1};
    set_parts(4, edges);
    part_rects();
    tools("SB_SETPARTS 150, 300, 450, -1");

    SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)L"Fits");
    SendMessageW(bar, SB_SETTEXTW, 1, (LPARAM)L"A long part's text that cannot fit in its part at all");
    tools("SB_SETTEXTW 0 fits, 1 cut off");

    SendMessageW(bar, SB_SETTIPTEXTW, 0, (LPARAM)L"Tip zero");
    SendMessageW(bar, SB_SETTIPTEXTW, 1, (LPARAM)L"Tip one \x0142");
    SendMessageW(bar, SB_SETTIPTEXTA, 2, (LPARAM)"Tip two A");
    SendMessageW(bar, SB_SETTIPTEXTW, 5, (LPARAM)L"Tip five");
    tools("SB_SETTIPTEXTW 0, 1, A 2, W 5 (no such part)");
    get_tips(0x7);

    HICON icon = LoadIcon(0, IDI_APPLICATION);
    LRESULT ri = SendMessageW(bar, SB_SETICON, 2, (LPARAM)icon);
    printf("  SB_SETICON 2 -> %d\n", (int)ri);
    tools("SB_SETICON 2");

    printf("  TTN_GETDISPINFO sent to the bar, parent silent:\n");
    for (int part = 0; part < 6; part++)
        ask(part);
    parent_answers = 1;
    printf("  TTN_GETDISPINFO sent to the bar, parent answering:\n");
    for (int part = 0; part < 6; part++)
        ask(part);
    parent_answers = 0;

    notes[0] = 0;
    SendMessageW(bar, WM_MOUSEMOVE, 0, MAKELPARAM(20, 10));
    printf("  WM_MOUSEMOVE sent to the bar;%s\n", notes);
    tools("WM_MOUSEMOVE sent to the bar");
    printf("  pointer resting, tips set, parent silent:\n");
    for (int part = 0; part < 4; part++)
        hover(part);
    tools("after the pointer rested");

    /* The tips taken off again. */
    SendMessageW(bar, SB_SETTIPTEXTW, 0, (LPARAM)L"");
    SendMessageW(bar, SB_SETTIPTEXTW, 1, (LPARAM)0);
    SendMessageW(bar, SB_SETTIPTEXTW, 2, (LPARAM)L"");
    tools("SB_SETTIPTEXTW 0 \"\", 1 NULL, 2 \"\"");
    get_tips(0x5);
    printf("  TTN_GETDISPINFO sent to the bar, no tips, parent silent:\n");
    for (int part = 0; part < 4; part++)
        ask(part);
    parent_answers = 1;
    printf("  TTN_GETDISPINFO sent to the bar, no tips, parent answering:\n");
    for (int part = 0; part < 4; part++)
        ask(part);
    printf("  pointer resting, no tips, parent answering:\n");
    for (int part = 0; part < 4; part++)
        hover(part);
    parent_answers = 0;
    SetCursorPos(5, 5);
    pump(200);

    SendMessageW(bar, SB_SETTIPTEXTW, 1, (LPARAM)L"Tip one again");
    int two[2] = {200, -1};
    set_parts(2, two);
    part_rects();
    tools("SB_SETPARTS 200, -1");
    get_tips(0x2);
    int five[5] = {100, 200, 300, 400, -1};
    set_parts(5, five);
    part_rects();
    tools("SB_SETPARTS 100, 200, 300, 400, -1");

    SendMessageW(bar, SB_SIMPLE, TRUE, 0);
    SendMessageW(bar, SB_SETTEXTW, SB_SIMPLEID, (LPARAM)L"A simple text that is long enough to be cut off in a narrow bar, very long indeed, yes");
    part_rects();
    tools("SB_SIMPLE TRUE");
    printf("  TTN_GETDISPINFO sent to the bar, simple:\n");
    ask(0);
    ask(255);
    SendMessageW(bar, SB_SIMPLE, FALSE, 0);
    tools("SB_SIMPLE FALSE");

    SetWindowPos(top, 0, 0, 0, 400, 300, SWP_NOMOVE | SWP_NOZORDER);
    pump(100);
    part_rects();
    tools("parent resized to 400");

    notes[0] = 0;
    DestroyWindow(bar);
    printf("destroyed;%s still a window: %s\n", notes, IsWindow(tipwnd) ? "yes" : "no");
    bar = 0;

    /* When "cut off" is decided: part 0's text (about 280 pixels) in a
     * part 400 wide and 100 wide, asked before and after the bar is
     * painted (UpdateWindow), the text set again; an icon with a text
     * that fits, and with none. */
    bar = CreateWindowExW(0, STATUSCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | SBARS_TOOLTIPS, 0, 0, 0, 0, top, (HMENU)105, 0, 0);
    UpdateWindow(bar);
    {
        static const WCHAR *long_text = L"A long part's text that cannot fit in its part at all";
        int wide[2] = {400, -1}, narrow[2] = {100, -1};
        SIZE size;
        HDC dc = GetDC(bar);
        HGDIOBJ old = SelectObject(dc, (HFONT)SendMessageW(bar, WM_GETFONT, 0, 0));
        GetTextExtentPoint32W(dc, long_text, lstrlenW(long_text), &size);
        SelectObject(dc, old);
        ReleaseDC(bar, dc);
        printf("when cut off is decided: the text is %d wide\n", (int)size.cx);
        set_parts(2, wide);
        SendMessageW(bar, SB_SETTIPTEXTW, 0, (LPARAM)L"T");
        SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)long_text);
        printf("  400 wide, set, not painted:\n");
        ask(0);
        UpdateWindow(bar);
        printf("  painted:\n");
        ask(0);
        set_parts(2, narrow);
        printf("  100 wide, not painted:\n");
        ask(0);
        UpdateWindow(bar);
        printf("  painted:\n");
        ask(0);
        set_parts(2, wide);
        printf("  400 wide, not painted:\n");
        ask(0);
        UpdateWindow(bar);
        printf("  painted:\n");
        ask(0);
        set_parts(2, narrow);
        SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)long_text);
        printf("  100 wide, the text set again, not painted:\n");
        ask(0);
        UpdateWindow(bar);
        set_parts(2, wide);
        SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)long_text);
        printf("  painted at 100, then 400 wide and the text set again, not painted:\n");
        ask(0);
        UpdateWindow(bar);
        SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)L"Fits");
        SendMessageW(bar, SB_SETICON, 0, (LPARAM)LoadIcon(0, IDI_APPLICATION));
        UpdateWindow(bar);
        printf("  an icon and a text that fits, painted:\n");
        ask(0);
        SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)L"");
        printf("  an icon and no text, not painted:\n");
        ask(0);
        UpdateWindow(bar);
        printf("  painted:\n");
        ask(0);
        SendMessageW(bar, SB_SETICON, 0, 0);
        UpdateWindow(bar);
        printf("  the icon taken off, painted:\n");
        ask(0);
    }
    DestroyWindow(bar);

    /* Without SBARS_TOOLTIPS: is there a tooltip, what SB_SETTIPTEXT and
     * SB_GETTIPTEXT do. */
    notes[0] = 0;
    bar = CreateWindowExW(0, STATUSCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, top, (HMENU)104, 0, 0);
    printf("plain bar: created;%s\n", notes);
    tipwnd = bars_tip("made");
    set_parts(2, two);
    SendMessageW(bar, SB_SETTIPTEXTW, 0, (LPARAM)L"Tip zero");
    get_tips(0x1);
    DestroyWindow(bar);
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
