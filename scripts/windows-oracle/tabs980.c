/* What tabs968.c left open (#980, #981).
 *
 * #980: what TCM_SETPADDING does to a tab control's tabs. tabs968 found
 * that the padding acts only partly: sent before the tabs it changes the
 * widths but not the height, and sent after them (in a control that had
 * TCM_SETMINTABWIDTH -1 twice) version 5 dropped the padding while
 * version 6 changed nothing. This prints, in a fresh control for each
 * case, the tabs' rectangles and TCM_HITTEST along them for TCM_SETPADDING
 * after the tabs (alone, after TCM_SETMINTABWIDTH, followed by a new tab,
 * a new label, WM_SETFONT, a resize, an image list), before the tabs for
 * many horizontal and vertical paddings (then WM_SETFONT of three fonts),
 * with images, TCS_BUTTONS and owner-drawn tabs.
 *
 * #981: a tracking balloon tooltip's size by its lines, its font, a
 * title (with and without an icon) and TTM_SETMARGIN, with the text's
 * DT_CALCRECT and the title's extent in the bold font beside it.
 *
 *   cl /nologo /W3 tabs980.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DTABS_V6 /Fetabs980v6.exe tabs980.c user32.lib gdi32.lib comctl32.lib
 *
 * Without TABS_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef TABS_V6
#include <uxtheme.h>
#include <vssym32.h>
#pragma comment(lib, "uxtheme.lib")
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HINSTANCE inst;
static HWND top;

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

static const WCHAR *labels[] = {L"a", L"ab", L"Tab 0", L"Tab 10", L"Medium", L"Longer one", L"A much longer label"};
#define LABELS (int)(sizeof labels / sizeof labels[0])

static HIMAGELIST images_of(int w, int h) {
    HIMAGELIST list = ImageList_Create(w, h, ILC_COLOR24, 2, 2);
    HDC screen = GetDC(0);
    HBITMAP bmp = CreateCompatibleBitmap(screen, w * 3, h);
    ReleaseDC(0, screen);
    ImageList_Add(list, bmp, 0);
    DeleteObject(bmp);
    return list;
}

static HWND make(DWORD style) {
    return CreateWindowExW(0, WC_TABCONTROLW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, 1000, 60, top, (HMENU)64, inst, 0);
}

static void fill(HWND tabs, int image) {
    for (int i = 0; i < LABELS; i++) {
        TCITEMW ti = {0};
        ti.mask = TCIF_TEXT | (image >= 0 ? TCIF_IMAGE : 0);
        ti.pszText = (WCHAR *)labels[i];
        ti.iImage = image;
        SendMessageW(tabs, TCM_INSERTITEMW, i, (LPARAM)&ti);
    }
}

static void dump(const char *what, HWND tabs) {
    HDC dc = GetDC(tabs);
    HFONT font = (HFONT)SendMessageW(tabs, WM_GETFONT, 0, 0), old = font ? (HFONT)SelectObject(dc, font) : 0;
    TEXTMETRICW tm;
    int count = (int)SendMessageW(tabs, TCM_GETITEMCOUNT, 0, 0);
    UpdateWindow(tabs);
    GetTextMetricsW(dc, &tm);
    printf("    %s: font %ld high, %ld average;", what, tm.tmHeight, tm.tmAveCharWidth);
    for (int i = 0; i < count; i++) {
        WCHAR text[64] = L"";
        TCITEMW ti = {0};
        RECT r = {0};
        SIZE size = {0};
        ti.mask = TCIF_TEXT;
        ti.pszText = text;
        ti.cchTextMax = 64;
        SendMessageW(tabs, TCM_GETITEMW, i, (LPARAM)&ti);
        GetTextExtentPoint32W(dc, text, lstrlenW(text), &size);
        SendMessageW(tabs, TCM_GETITEMRECT, i, (LPARAM)&r);
        printf(" [%ld %ld..%ld,%ld text %ld]", r.left, r.top, r.right, r.bottom, size.cx);
    }
    printf("\n");
    if (old)
        SelectObject(dc, old);
    ReleaseDC(tabs, dc);
}

/* TCM_HITTEST along the row: where the item or the flags change. */
static void hits(HWND tabs) {
    int last_item = -9;
    UINT last_flags = 0xFFFF;
    printf("     hits:");
    for (int x = 0; x < 400; x++) {
        TCHITTESTINFO ht = {{x, 12}, 0};
        int item = (int)SendMessageW(tabs, TCM_HITTEST, 0, (LPARAM)&ht);
        if (item != last_item || ht.flags != last_flags) {
            printf(" %d:%d,%x", x, item, ht.flags);
            last_item = item, last_flags = ht.flags;
        }
    }
    printf("\n");
}

static HFONT font_of(int height, const WCHAR *face) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWeight = FW_NORMAL;
    wcscpy(lf.lfFaceName, face);
    return CreateFontIndirectW(&lf);
}

static void pad(HWND tabs, int x, int y) { SendMessageW(tabs, TCM_SETPADDING, 0, MAKELPARAM(x, y)); }

static void padding_after(void) {
    static const int pads[][2] = {{0, 0}, {2, 2}, {6, 3}, {10, 5}, {20, 1}, {16, 0}, {16, 8}};
    char what[160];
    HFONT gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    printf("  TCM_SETPADDING after the tabs, a control each:\n");
    for (int i = 0; i < (int)(sizeof pads / sizeof pads[0]); i++) {
        int x = pads[i][0], y = pads[i][1];
        HWND tabs = make(0);
        HIMAGELIST list;
        fill(tabs, -1);
        pad(tabs, x, y);
        sprintf(what, "%d, %d", x, y);
        dump(what, tabs);
        hits(tabs);
        {
            TCITEMW ti = {0};
            ti.mask = TCIF_TEXT;
            ti.pszText = L"New";
            SendMessageW(tabs, TCM_INSERTITEMW, 0, (LPARAM)&ti);
        }
        sprintf(what, "%d, %d, then a tab inserted first", x, y);
        dump(what, tabs);
        {
            TCITEMW ti = {0};
            ti.mask = TCIF_TEXT;
            ti.pszText = L"Renamed";
            SendMessageW(tabs, TCM_SETITEMW, 1, (LPARAM)&ti);
        }
        sprintf(what, "%d, %d, then tab 1 renamed", x, y);
        dump(what, tabs);
        SetWindowPos(tabs, 0, 0, 0, 900, 70, SWP_NOMOVE | SWP_NOZORDER);
        sprintf(what, "%d, %d, then resized", x, y);
        dump(what, tabs);
        SendMessageW(tabs, WM_SETFONT, (WPARAM)gui, 1);
        sprintf(what, "%d, %d, then WM_SETFONT DEFAULT_GUI_FONT", x, y);
        dump(what, tabs);
        hits(tabs);
        list = images_of(16, 16);
        SendMessageW(tabs, TCM_SETIMAGELIST, 0, (LPARAM)list);
        sprintf(what, "%d, %d, then an image list 16 x 16", x, y);
        dump(what, tabs);
        DestroyWindow(tabs);
        ImageList_Destroy(list);
    }
    printf("  TCM_SETMINTABWIDTH and TCM_SETPADDING after the tabs:\n");
    {
        HWND tabs = make(0);
        fill(tabs, -1);
        SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, -1);
        dump("TCM_SETMINTABWIDTH -1", tabs);
        SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, -1);
        dump("TCM_SETMINTABWIDTH -1 twice", tabs);
        pad(tabs, 10, 5);
        dump("then TCM_SETPADDING 10, 5", tabs);
        DestroyWindow(tabs);
        tabs = make(0);
        fill(tabs, -1);
        SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, 0);
        pad(tabs, 10, 5);
        dump("TCM_SETMINTABWIDTH 0, TCM_SETPADDING 10, 5", tabs);
        SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, -1);
        dump("then TCM_SETMINTABWIDTH -1", tabs);
        hits(tabs);
        DestroyWindow(tabs);
        tabs = make(0);
        fill(tabs, -1);
        pad(tabs, 10, 5);
        SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, 30);
        dump("TCM_SETPADDING 10, 5, TCM_SETMINTABWIDTH 30", tabs);
        SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, -1);
        dump("then TCM_SETMINTABWIDTH -1", tabs);
        DestroyWindow(tabs);
        tabs = make(0);
        fill(tabs, -1);
        SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, -1);
        pad(tabs, 10, 5);
        dump("TCM_SETMINTABWIDTH -1 once, TCM_SETPADDING 10, 5", tabs);
        hits(tabs);
        DestroyWindow(tabs);
    }
}

static void padding_before(void) {
    static const int pads[][2] = {{0, 3}, {1, 3}, {2, 3}, {3, 3}, {4, 3}, {5, 3}, {7, 3}, {8, 3}, {12, 3}, {16, 3}, {6, 0}, {6, 1}, {6, 2}, {6, 4}, {6, 5}, {6, 6}, {6, 8}, {6, 12}, {16, 0}, {0, 0}};
    char what[160];
    HFONT gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT), big = font_of(-24, L"Tahoma"), sys = (HFONT)GetStockObject(SYSTEM_FONT);
    printf("  TCM_SETPADDING before the tabs, a control each:\n");
    for (int i = 0; i < (int)(sizeof pads / sizeof pads[0]); i++) {
        int x = pads[i][0], y = pads[i][1];
        HWND tabs = make(0);
        pad(tabs, x, y);
        fill(tabs, -1);
        sprintf(what, "%d, %d", x, y);
        dump(what, tabs);
        hits(tabs);
        SendMessageW(tabs, WM_SETFONT, (WPARAM)sys, 1);
        sprintf(what, "%d, %d, then WM_SETFONT SYSTEM_FONT", x, y);
        dump(what, tabs);
        hits(tabs);
        SendMessageW(tabs, WM_SETFONT, (WPARAM)gui, 1);
        sprintf(what, "%d, %d, then WM_SETFONT DEFAULT_GUI_FONT", x, y);
        dump(what, tabs);
        SendMessageW(tabs, WM_SETFONT, (WPARAM)big, 1);
        sprintf(what, "%d, %d, then WM_SETFONT Tahoma -24", x, y);
        dump(what, tabs);
        DestroyWindow(tabs);
        /* WM_SETFONT between the padding and the tabs. */
        tabs = make(0);
        pad(tabs, x, y);
        SendMessageW(tabs, WM_SETFONT, (WPARAM)gui, 0);
        fill(tabs, -1);
        sprintf(what, "%d, %d, WM_SETFONT DEFAULT_GUI_FONT, then the tabs", x, y);
        dump(what, tabs);
        DestroyWindow(tabs);
        /* The padding after WM_SETFONT, before the tabs. */
        tabs = make(0);
        SendMessageW(tabs, WM_SETFONT, (WPARAM)gui, 0);
        pad(tabs, x, y);
        fill(tabs, -1);
        sprintf(what, "WM_SETFONT DEFAULT_GUI_FONT, %d, %d, then the tabs", x, y);
        dump(what, tabs);
        hits(tabs);
        DestroyWindow(tabs);
    }
    DeleteObject(big);
}

static void padding_styles(void) {
    static const int pads[][2] = {{0, 0}, {6, 3}, {10, 5}, {16, 0}};
    static const struct {
        const char *name;
        DWORD style;
    } styles[] = {{"TCS_BUTTONS", TCS_BUTTONS}, {"TCS_FLATBUTTONS | TCS_BUTTONS", TCS_FLATBUTTONS | TCS_BUTTONS}, {"TCS_FIXEDWIDTH", TCS_FIXEDWIDTH}, {"TCS_OWNERDRAWFIXED", TCS_OWNERDRAWFIXED}, {"TCS_OWNERDRAWFIXED | TCS_FOCUSNEVER", TCS_OWNERDRAWFIXED | TCS_FOCUSNEVER}};
    char what[200];
    HFONT gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    printf("  TCM_SETPADDING before the tabs, with images and styles:\n");
    for (int i = 0; i < (int)(sizeof pads / sizeof pads[0]); i++) {
        int x = pads[i][0], y = pads[i][1];
        HIMAGELIST list = images_of(16, 16);
        HWND tabs = make(0);
        pad(tabs, x, y);
        SendMessageW(tabs, TCM_SETIMAGELIST, 0, (LPARAM)list);
        fill(tabs, 0);
        sprintf(what, "%d, %d, an image list 16 x 16", x, y);
        dump(what, tabs);
        hits(tabs);
        DestroyWindow(tabs);
        tabs = make(0);
        SendMessageW(tabs, TCM_SETIMAGELIST, 0, (LPARAM)list);
        fill(tabs, 0);
        pad(tabs, x, y);
        sprintf(what, "an image list 16 x 16, the tabs, then %d, %d", x, y);
        dump(what, tabs);
        hits(tabs);
        DestroyWindow(tabs);
        for (int s = 0; s < (int)(sizeof styles / sizeof styles[0]); s++) {
            tabs = make(styles[s].style);
            pad(tabs, x, y);
            fill(tabs, -1);
            sprintf(what, "%d, %d, %s", x, y, styles[s].name);
            dump(what, tabs);
            DestroyWindow(tabs);
        }
        /* Notepad++'s way, roughly: owner-drawn, a font, an image list,
         * the padding, then the tabs. */
        tabs = make(TCS_OWNERDRAWFIXED | TCS_FOCUSNEVER);
        SendMessageW(tabs, WM_SETFONT, (WPARAM)gui, 0);
        SendMessageW(tabs, TCM_SETIMAGELIST, 0, (LPARAM)list);
        pad(tabs, x, y);
        fill(tabs, 0);
        sprintf(what, "TCS_OWNERDRAWFIXED, DEFAULT_GUI_FONT, an image list 16 x 16, %d, %d, then the tabs", x, y);
        dump(what, tabs);
        hits(tabs);
        DestroyWindow(tabs);
        ImageList_Destroy(list);
    }
}

/* #981: a balloon's size, tracked at 300,250 with TTF_ABSOLUTE. */
static void balloon_case(const WCHAR *text, int max_width, HFONT font_in, const WCHAR *title, int icon, const RECT *margin, const char *note) {
    HWND tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, L"", WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP | TTS_BALLOON, 0, 0, 0, 0, top, 0, inst, 0);
    TOOLINFOW ti;
    RECT wr, cr, adj = {100, 100, 200, 120}, calc = {0, 0, max_width ? max_width : 10000, 0}, got = {0};
    SIZE title_size = {0};
    TEXTMETRICW tm, ttm = {0};
    HDC dc;
    HFONT font, old, bold = 0;
    if (font_in)
        SendMessageW(tip, WM_SETFONT, (WPARAM)font_in, 0);
    dc = GetDC(tip);
    font = (HFONT)SendMessageW(tip, WM_GETFONT, 0, 0);
    old = font ? (HFONT)SelectObject(dc, font) : 0;
    GetTextMetricsW(dc, &tm);
    DrawTextW(dc, text, -1, &calc, DT_CALCRECT | DT_NOPREFIX | (max_width ? DT_WORDBREAK : 0));
    if (title) {
        LOGFONTW lf;
        GetObjectW(font ? font : GetStockObject(DEFAULT_GUI_FONT), sizeof lf, &lf);
        lf.lfWeight = FW_BOLD;
        bold = CreateFontIndirectW(&lf);
        SelectObject(dc, bold);
        GetTextExtentPoint32W(dc, title, lstrlenW(title), &title_size);
        GetTextMetricsW(dc, &ttm);
    }
    if (old)
        SelectObject(dc, old);
    ReleaseDC(tip, dc);
    if (bold)
        DeleteObject(bold);
    memset(&ti, 0, sizeof ti);
    ti.cbSize = TTTOOLINFOW_V1_SIZE;
    ti.uFlags = TTF_TRACK | TTF_ABSOLUTE;
    ti.hwnd = top;
    ti.uId = 1;
    ti.lpszText = (WCHAR *)text;
    SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    if (max_width)
        SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, max_width);
    if (title)
        SendMessageW(tip, TTM_SETTITLEW, icon, (LPARAM)title);
    if (margin)
        SendMessageW(tip, TTM_SETMARGIN, 0, (LPARAM)margin);
    SendMessageW(tip, TTM_GETMARGIN, 0, (LPARAM)&got);
    SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(300, 250));
    SendMessageW(tip, TTM_TRACKACTIVATE, TRUE, (LPARAM)&ti);
    spin(80);
    GetWindowRect(tip, &wr);
    GetClientRect(tip, &cr);
    SendMessageW(tip, TTM_ADJUSTRECT, TRUE, (LPARAM)&adj);
    printf("    %s: font %ld high (leading %ld %ld), DT_CALCRECT %ld x %ld", note, tm.tmHeight, tm.tmInternalLeading, tm.tmExternalLeading, calc.right, calc.bottom);
    if (title)
        printf(", title bold %ld x %ld (font %ld high), icon %d", title_size.cx, title_size.cy, ttm.tmHeight, icon);
    printf(", margin %ld %ld %ld %ld; window %ld x %ld at %ld,%ld, client %ld x %ld; TTM_ADJUSTRECT 100,100..200,120: %ld,%ld..%ld,%ld\n", got.left, got.top, got.right, got.bottom, wr.right - wr.left, wr.bottom - wr.top, wr.left, wr.top, cr.right, cr.bottom, adj.left, adj.top, adj.right, adj.bottom);
    DestroyWindow(tip);
}

static void balloons(void) {
    static const WCHAR *lines[] = {L"ab", L"ab\nab", L"ab\nab\nab", L"ab\nab\nab\nab", L"ab\nab\nab\nab\nab", L"ab\nab\nab\nab\nab\nab", L"ab\nab\nab\nab\nab\nab\nab\nab"};
    static const char *line_notes[] = {"1 line ab", "2 lines ab", "3 lines ab", "4 lines ab", "5 lines ab", "6 lines ab", "8 lines ab"};
    static const int margins[][4] = {{1, 1, 1, 1}, {2, 2, 2, 2}, {3, 3, 3, 3}, {5, 5, 5, 5}, {10, 10, 10, 10}, {5, 0, 0, 0}, {0, 5, 0, 0}, {0, 0, 5, 0}, {0, 0, 0, 5}, {0, 7, 0, 0}, {0, 0, 0, 7}};
    HFONT big = font_of(-24, L"Tahoma"), small = font_of(-8, L"Tahoma"), gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    char note[200];
    printf("  balloons (TTS_BALLOON, TTF_TRACK | TTF_ABSOLUTE at 300,250), the screen %d x %d, SM_CXSMICON %d, SM_CXICON %d:\n", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN), GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CXICON));
    for (int i = 0; i < (int)(sizeof lines / sizeof lines[0]); i++)
        balloon_case(lines[i], 200, 0, 0, 0, 0, line_notes[i]);
    for (int i = 0; i < 4; i++) {
        sprintf(note, "%s, Tahoma -24", line_notes[i]);
        balloon_case(lines[i], 300, big, 0, 0, 0, note);
        sprintf(note, "%s, Tahoma -8", line_notes[i]);
        balloon_case(lines[i], 200, small, 0, 0, 0, note);
        sprintf(note, "%s, DEFAULT_GUI_FONT", line_notes[i]);
        balloon_case(lines[i], 200, gui, 0, 0, 0, note);
    }
    balloon_case(L"A long tip that the maximum width breaks into lines between its words", 60, 0, 0, 0, 0, "wrapped at 60");
    balloon_case(L"A long tip that the maximum width breaks into lines between its words", 100, 0, 0, 0, 0, "wrapped at 100");
    balloon_case(L"A long tip that the maximum width breaks into lines between its words", 150, 0, 0, 0, 0, "wrapped at 150");
    balloon_case(L"A long tip that the maximum width breaks into lines between its words", 0, 0, 0, 0, 0, "the long tip, no maximum");
    balloon_case(L"A tip", 0, 0, L"Title", TTI_NONE, 0, "A tip, title Title");
    balloon_case(L"A tip", 0, 0, L"A much longer title", TTI_NONE, 0, "A tip, title A much longer title");
    balloon_case(L"A tip", 0, 0, L"T", TTI_NONE, 0, "A tip, title T");
    balloon_case(L"A", 0, 0, L"W", TTI_NONE, 0, "A, title W");
    balloon_case(L"A", 0, 0, L"Wi", TTI_NONE, 0, "A, title Wi");
    balloon_case(L"A", 0, 0, L"Tip title here", TTI_NONE, 0, "A, title Tip title here");
    balloon_case(L"A", 0, 0, L"Tip title here", TTI_INFO_LARGE, 0, "A, title Tip title here, TTI_INFO_LARGE");
    balloon_case(L"ab\nab\nab", 200, 0, L"Title", TTI_INFO_LARGE, 0, "3 lines ab, title Title, TTI_INFO_LARGE");
    balloon_case(L"A tip", 0, big, L"Title", TTI_INFO_LARGE, 0, "A tip, title Title, TTI_INFO_LARGE, Tahoma -24");
    balloon_case(L"A much longer tip than its title", 0, 0, L"Title", TTI_NONE, 0, "a long tip, title Title");
    balloon_case(L"ab\nab", 200, 0, L"Title", TTI_NONE, 0, "2 lines ab, title Title");
    balloon_case(L"ab\nab\nab", 200, 0, L"Title", TTI_NONE, 0, "3 lines ab, title Title");
    balloon_case(L"A tip", 0, 0, L"Title", TTI_INFO, 0, "A tip, title Title, TTI_INFO");
    balloon_case(L"A tip", 0, 0, L"Title", TTI_WARNING, 0, "A tip, title Title, TTI_WARNING");
    balloon_case(L"A tip", 0, 0, L"Title", TTI_ERROR, 0, "A tip, title Title, TTI_ERROR");
    balloon_case(L"A tip", 0, 0, L"Title", 4 /* TTI_INFO_LARGE */, 0, "A tip, title Title, TTI_INFO_LARGE");
    balloon_case(L"A tip", 0, 0, L"A much longer title", TTI_INFO, 0, "A tip, title A much longer title, TTI_INFO");
    balloon_case(L"ab\nab\nab", 200, 0, L"Title", TTI_INFO, 0, "3 lines ab, title Title, TTI_INFO");
    balloon_case(L"A tip", 0, big, L"Title", TTI_NONE, 0, "A tip, title Title, Tahoma -24");
    balloon_case(L"A tip", 0, big, L"Title", TTI_INFO, 0, "A tip, title Title, TTI_INFO, Tahoma -24");
    balloon_case(L"A tip", 0, small, L"Title", TTI_NONE, 0, "A tip, title Title, Tahoma -8");
    balloon_case(L"A tip", 0, small, L"Title", TTI_INFO, 0, "A tip, title Title, TTI_INFO, Tahoma -8");
    for (int i = 0; i < (int)(sizeof margins / sizeof margins[0]); i++) {
        RECT m = {margins[i][0], margins[i][1], margins[i][2], margins[i][3]};
        sprintf(note, "A tip, TTM_SETMARGIN %d %d %d %d", margins[i][0], margins[i][1], margins[i][2], margins[i][3]);
        balloon_case(L"A tip", 0, 0, 0, 0, &m, note);
        sprintf(note, "3 lines ab, TTM_SETMARGIN %d %d %d %d", margins[i][0], margins[i][1], margins[i][2], margins[i][3]);
        balloon_case(L"ab\nab\nab", 200, 0, 0, 0, &m, note);
    }
    {
        RECT m = {5, 5, 5, 5};
        balloon_case(L"A tip", 0, 0, L"Title", TTI_NONE, &m, "A tip, title Title, TTM_SETMARGIN 5 5 5 5");
    }
    DeleteObject(big);
    DeleteObject(small);
}

#ifdef TABS_V6
/* Version 6's balloon is themed: the fonts and margins of its parts. */
static void theme_of_balloons(void) {
    static const WCHAR *titles[] = {L"Title", L"A much longer title", L"T", L"W", L"Wi", L"Tip title here"};
    HWND tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, L"", WS_POPUP | TTS_BALLOON, 0, 0, 0, 0, top, 0, inst, 0);
    HTHEME theme = OpenThemeData(tip, L"TOOLTIP");
    HDC dc = GetDC(tip);
    static const struct {
        int part;
        const char *name;
    } parts[] = {{TTP_STANDARD, "TTP_STANDARD"}, {TTP_STANDARDTITLE, "TTP_STANDARDTITLE"}, {TTP_BALLOON, "TTP_BALLOON"}, {TTP_BALLOONTITLE, "TTP_BALLOONTITLE"}, {TTP_BALLOONSTEM, "TTP_BALLOONSTEM"}};
    printf("  the TOOLTIP theme: %s\n", theme ? "open" : "none");
    for (int i = 0; theme && i < (int)(sizeof parts / sizeof parts[0]); i++) {
        LOGFONTW lf = {0};
        MARGINS m = {0};
        HRESULT font = GetThemeFont(theme, dc, parts[i].part, 0, TMT_FONT, &lf);
        HRESULT margins = GetThemeMargins(theme, dc, parts[i].part, 0, TMT_CONTENTMARGINS, 0, &m);
        printf("    %s: font %s %ls %ld weight %ld; content margins %s %d %d %d %d\n", parts[i].name, font == S_OK ? "" : "(none)", lf.lfFaceName, lf.lfHeight, lf.lfWeight, margins == S_OK ? "" : "(none)", m.cxLeftWidth, m.cyTopHeight, m.cxRightWidth, m.cyBottomHeight);
        if (font == S_OK && parts[i].part == TTP_BALLOONTITLE) {
            HFONT f = CreateFontIndirectW(&lf), old = (HFONT)SelectObject(dc, f);
            TEXTMETRICW tm;
            GetTextMetricsW(dc, &tm);
            printf("     its metrics: %ld high, %ld average;", tm.tmHeight, tm.tmAveCharWidth);
            for (int t = 0; t < (int)(sizeof titles / sizeof titles[0]); t++) {
                SIZE size = {0};
                RECT r = {0, 0, 1000, 0};
                GetTextExtentPoint32W(dc, titles[t], lstrlenW(titles[t]), &size);
                DrawThemeText(theme, dc, TTP_BALLOONTITLE, 0, titles[t], -1, DT_CALCRECT | DT_SINGLELINE, 0, &r);
                printf(" \"%ls\" %ld x %ld (DT_CALCRECT %ld x %ld)", titles[t], size.cx, size.cy, r.right, r.bottom);
                {
                    RECT ext = {0, 0, 0, 0};
                    GetThemeTextExtent(theme, dc, TTP_BALLOONTITLE, 0, titles[t], -1, DT_SINGLELINE, 0, &ext);
                    printf(" [GetThemeTextExtent %ld x %ld]", ext.right - ext.left, ext.bottom - ext.top);
                }
            }
            printf("\n");
            SelectObject(dc, old);
            DeleteObject(f);
        }
    }
    ReleaseDC(tip, dc);
    if (theme)
        CloseThemeData(theme);
    DestroyWindow(tip);
}
#endif

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DRAWITEM)
        return TRUE;
    return DefWindowProcW(hwnd, msg, wp, lp);
}

int main(void) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_TAB_CLASSES};
    OSVERSIONINFOW ver = {sizeof ver};
    setvbuf(stdout, 0, _IONBF, 0);
    inst = GetModuleHandleW(0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.lpszClassName = L"Tabs980";
    RegisterClassW(&wc);
#pragma warning(suppress : 4996)
    GetVersionExW(&ver);
#ifdef TABS_V6
    printf("tabs980 (comctl32 version 6): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#else
    printf("tabs980 (comctl32 version 5): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#endif
    top = CreateWindowExW(0, L"Tabs980", L"tabs980", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 0, 0, 1100, 300, 0, 0, inst, 0);
    UpdateWindow(top);
    spin(100);
    padding_after();
    padding_before();
    padding_styles();
    balloons();
#ifdef TABS_V6
    theme_of_balloons();
#endif
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
