/* What a toolbar's own tooltip shows for its buttons (#1211).
 *
 * Toolbars with TBSTYLE_TOOLTIPS, with and without TBSTYLE_LIST and
 * TBSTYLE_EX_MIXEDBUTTONS, each with seven buttons: labels given as text
 * and as a string's number, with and without BTNS_SHOWTEXT, one without
 * a label, and two with I_IMAGENONE. The parent says nothing, or answers
 * TTN_GETDISPINFO with a text of its own. For each button, without a
 * mouse: TTM_GETTEXTW to the toolbar's tooltip, then TTN_GETDISPINFOW
 * sent to the toolbar (flags 0 and lpszText NULL; flags 0x40, the ones
 * version 6's tooltip sends, with lpszText its szText or NULL) and
 * TTN_GETDISPINFOA;
 * each with the notifications the parent got (and the text in them as
 * they came) and the text that came back.
 *
 *   cl /nologo /W3 tip1211.c user32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetip1211v6.exe tip1211.c user32.lib comctl32.lib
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

static HWND top;
static HIMAGELIST small;
static int answers;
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

static void ansi_into(char *out, size_t size, const char *text, int length) {
    size_t at = 0;
    out[0] = 0;
    for (int i = 0; i < length && text[i] && at + 8 < size; i++)
        at += snprintf(out + at, size - at, (unsigned char)text[i] < 0x80 ? "%c" : "\\x%02x", (unsigned char)text[i]);
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lp;
        char text[256];
        switch ((int)h->code) {
        case NM_TOOLTIPSCREATED:
            note(" NM_TOOLTIPSCREATED");
            return 0;
        case TBN_GETINFOTIPW: {
            NMTBGETINFOTIPW *i = (NMTBGETINFOTIPW *)lp;
            wide_into(text, sizeof text, i->pszText ? i->pszText : L"", 80);
            note(" TBN_GETINFOTIPW(%d, %d, \"%s\")", i->iItem, i->cchTextMax, text);
            return 0;
        }
        case TBN_GETINFOTIPA: {
            NMTBGETINFOTIPA *i = (NMTBGETINFOTIPA *)lp;
            ansi_into(text, sizeof text, i->pszText ? i->pszText : "", 80);
            note(" TBN_GETINFOTIPA(%d, %d, \"%s\")", i->iItem, i->cchTextMax, text);
            return 0;
        }
        case TTN_GETDISPINFOW: {
            NMTTDISPINFOW *d = (NMTTDISPINFOW *)lp;
            const WCHAR *in = d->lpszText && !IS_INTRESOURCE(d->lpszText) && d->lpszText != LPSTR_TEXTCALLBACKW ? d->lpszText : L"";
            wide_into(text, sizeof text, in, 80);
            const char *kind = !d->lpszText ? "null" : d->lpszText == LPSTR_TEXTCALLBACKW ? "callback" : IS_INTRESOURCE(d->lpszText) ? "id" : d->lpszText == d->szText ? "szText" : "other";
            note(" TTN_GETDISPINFOW(%d, %s, flags %x, \"%s\")", (int)h->idFrom, kind, d->uFlags, text);
            if (answers)
                d->lpszText = L"ParentW";
            return 0;
        }
        case TTN_GETDISPINFOA: {
            NMTTDISPINFOA *d = (NMTTDISPINFOA *)lp;
            const char *in = d->lpszText && !IS_INTRESOURCE(d->lpszText) && d->lpszText != LPSTR_TEXTCALLBACKA ? d->lpszText : "";
            ansi_into(text, sizeof text, in, 80);
            note(" TTN_GETDISPINFOA(%d, flags %x, \"%s\")", (int)h->idFrom, d->uFlags, text);
            if (answers)
                d->lpszText = "ParentA";
            return 0;
        }
        default:
            note(" notify %d", (int)h->code);
            return 0;
        }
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

static HIMAGELIST images(int size) {
    HIMAGELIST list = ImageList_Create(size, size, ILC_COLOR32, 3, 1);
    HDC screen = GetDC(0);
    for (int i = 0; i < 3; i++) {
        HBITMAP bmp = CreateCompatibleBitmap(screen, size, size);
        ImageList_Add(list, bmp, 0);
        DeleteObject(bmp);
    }
    ReleaseDC(0, screen);
    return list;
}

static void one_button(TBBUTTON *b, int image, int command, int style, INT_PTR string) {
    memset(b, 0, sizeof *b);
    b->iBitmap = image;
    b->idCommand = command;
    b->fsState = TBSTATE_ENABLED;
    b->fsStyle = (BYTE)style;
    b->iString = string;
}

/* Commands 1 to 7: "Text"; "Shown" BTNS_SHOWTEXT; string 0
 * ("Numbered"); string 1 ("Number shown") BTNS_SHOWTEXT; no label
 * (iString -1); I_IMAGENONE "None"; I_IMAGENONE "None shown"
 * BTNS_SHOWTEXT. */
static void add_buttons(HWND tb) {
    TBBUTTON b[7];
    one_button(&b[0], 0, 1, BTNS_BUTTON, (INT_PTR)L"Text");
    one_button(&b[1], 1, 2, BTNS_BUTTON | BTNS_SHOWTEXT, (INT_PTR)L"Shown");
    one_button(&b[2], 2, 3, BTNS_BUTTON, 0);
    one_button(&b[3], 0, 4, BTNS_BUTTON | BTNS_SHOWTEXT, 1);
    one_button(&b[4], 1, 5, BTNS_BUTTON, -1);
    one_button(&b[5], I_IMAGENONE, 6, BTNS_BUTTON, (INT_PTR)L"None");
    one_button(&b[6], I_IMAGENONE, 7, BTNS_BUTTON | BTNS_SHOWTEXT, (INT_PTR)L"None shown");
    SendMessageW(tb, TB_ADDBUTTONSW, 7, (LPARAM)b);
}

static void print_w(const char *what, LRESULT result, const NMTTDISPINFOW *d) {
    char text[256];
    const WCHAR *p = d->lpszText;
    const char *where;
    if (!p)
        where = "null", p = L"";
    else if (p == LPSTR_TEXTCALLBACKW)
        where = "callback", p = L"";
    else if (IS_INTRESOURCE(p))
        where = "id", p = L"";
    else if (p == d->szText)
        where = "szText";
    else
        where = "other";
    wide_into(text, sizeof text, p, 80);
    printf("; %s -> %d%s; %s \"%s\"", what, (int)result, notes, where, text);
    if (IS_INTRESOURCE(d->lpszText) && d->lpszText)
        printf(" %d", (int)(INT_PTR)d->lpszText);
    wide_into(text, sizeof text, d->szText, 80);
    printf(" szText \"%s\"", text);
}

static void tips(HWND tb, int button, int command) {
    HWND tip = (HWND)SendMessageW(tb, TB_GETTOOLTIPS, 0, 0);
    WCHAR buf[100];
    char text[256];
    TOOLINFOW ti;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V2_SIZE;
    ti.hwnd = tb;
    ti.uId = command;
    int found = (int)SendMessageW(tip, TTM_GETTOOLINFOW, 0, (LPARAM)&ti);
    printf("    button %d: tool %d %s", button, found, ti.lpszText == LPSTR_TEXTCALLBACKW ? "callback" : ti.lpszText ? "text" : "null");

    notes[0] = 0;
    memset(buf, 0, sizeof buf);
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V2_SIZE;
    ti.hwnd = tb;
    ti.uId = command;
    ti.lpszText = buf;
    SendMessageW(tip, TTM_GETTEXTW, 100, (LPARAM)&ti);
    wide_into(text, sizeof text, buf, 100);
    printf("; TTM_GETTEXTW%s; \"%s\"", notes, text);

    NMTTDISPINFOW w;
    memset(&w, 0, sizeof w);
    w.hdr.hwndFrom = tip;
    w.hdr.idFrom = command;
    w.hdr.code = TTN_GETDISPINFOW;
    notes[0] = 0;
    LRESULT r = SendMessageW(tb, WM_NOTIFY, command, (LPARAM)&w);
    print_w("TTN_GETDISPINFOW", r, &w);

    /* As the tooltip asks: flags 0x40, lpszText its szText. */
    memset(&w, 0, sizeof w);
    w.hdr.hwndFrom = tip;
    w.hdr.idFrom = command;
    w.hdr.code = TTN_GETDISPINFOW;
    w.uFlags = 0x40;
    w.lpszText = w.szText;
    notes[0] = 0;
    r = SendMessageW(tb, WM_NOTIFY, command, (LPARAM)&w);
    print_w("TTN_GETDISPINFOW flags 40 szText", r, &w);

    memset(&w, 0, sizeof w);
    w.hdr.hwndFrom = tip;
    w.hdr.idFrom = command;
    w.hdr.code = TTN_GETDISPINFOW;
    w.uFlags = 0x40;
    notes[0] = 0;
    r = SendMessageW(tb, WM_NOTIFY, command, (LPARAM)&w);
    print_w("TTN_GETDISPINFOW flags 40 null", r, &w);

    NMTTDISPINFOA a;
    memset(&a, 0, sizeof a);
    a.hdr.hwndFrom = tip;
    a.hdr.idFrom = command;
    a.hdr.code = TTN_GETDISPINFOA;
    notes[0] = 0;
    r = SendMessageW(tb, WM_NOTIFY, command, (LPARAM)&a);
    const char *where = !a.lpszText ? "null" : IS_INTRESOURCE(a.lpszText) ? "id" : a.lpszText == a.szText ? "szText" : "other";
    ansi_into(text, sizeof text, a.lpszText && !IS_INTRESOURCE(a.lpszText) ? a.lpszText : "", 80);
    printf("; TTN_GETDISPINFOA -> %d%s; %s \"%s\"\n", (int)r, notes, where, text);
}

int wmain(void) {
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Tip1211";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Tip1211", L"Tip1211", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 800, 340, 0, 0, 0, 0);
    small = images(16);
    printf("tip1211: comctl32 %s\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5");
    fflush(stdout);
    for (int list = 0; list < 2; list++)
        for (int mixed = 0; mixed < 2; mixed++)
            for (answers = 0; answers < 2; answers++) {
                notes[0] = 0;
                HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_TOOLTIPS | (list ? TBSTYLE_LIST : 0), 10, 150, 700, 90, top, (HMENU)102, 0, 0);
                SendMessageW(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
                SendMessageW(tb, TB_SETIMAGELIST, 0, (LPARAM)small);
                if (mixed)
                    SendMessageW(tb, TB_SETEXTENDEDSTYLE, 0, TBSTYLE_EX_MIXEDBUTTONS);
                int first = (int)SendMessageW(tb, TB_ADDSTRINGW, 0, (LPARAM)L"Numbered\0Number shown\0");
                add_buttons(tb);
                HWND tip = (HWND)SendMessageW(tb, TB_GETTOOLTIPS, 0, 0);
                printf("  %s, %s, parent %s: TB_ADDSTRING -> %d; tooltip %s, %d tools;%s\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", mixed ? "TBSTYLE_EX_MIXEDBUTTONS" : "no extended style", answers ? "answers" : "silent", first, tip ? "yes" : "no", tip ? (int)SendMessageW(tip, TTM_GETTOOLCOUNT, 0, 0) : 0, notes);
                if (tip)
                    for (int i = 0; i < 7; i++)
                        tips(tb, i, i + 1);
                fflush(stdout);
                DestroyWindow(tb);
            }
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
