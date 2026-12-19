/* A tab control's default tab size (#968) and what TCM_HITTEST says of a
 * tab's image (#969), for what tabs917.c left open: tabs917 found tabs
 * labelled "Tab N" (36 wide) 54 wide and 21 high in the default font.
 * This prints, for labels of several widths, each tab's rectangle and
 * the label's GetTextExtentPoint32W width, under TCM_SETMINTABWIDTH,
 * TCM_SETPADDING, WM_SETFONT and an image list; and TCM_HITTEST along a
 * row of tabs with images. And (#971) a tracking balloon tooltip's size
 * for several texts: its window, its client area and the text's extent.
 *
 *   cl /nologo /W3 tabs968.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DTABS_V6 /Fetabs968v6.exe tabs968.c user32.lib gdi32.lib comctl32.lib
 *   tabs968.exe > tabs968.txt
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

static HWND make(DWORD style, int w, int h) {
    HWND tabs = CreateWindowExW(0, WC_TABCONTROLW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, w, h, top, (HMENU)64, inst, 0);
    return tabs;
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

/* Each tab: its rectangle and its label's extent in the control's font. */
static void dump(const char *what, HWND tabs) {
    HDC dc = GetDC(tabs);
    HFONT font = (HFONT)SendMessageW(tabs, WM_GETFONT, 0, 0), old = font ? (HFONT)SelectObject(dc, font) : 0;
    TEXTMETRICW tm;
    int count = (int)SendMessageW(tabs, TCM_GETITEMCOUNT, 0, 0);
    UpdateWindow(tabs);
    GetTextMetricsW(dc, &tm);
    printf("    %s: font %ld high, %ld average (%s), rows %d;", what, tm.tmHeight, tm.tmAveCharWidth, font ? "WM_GETFONT" : "none", (int)SendMessageW(tabs, TCM_GETROWCOUNT, 0, 0));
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

static void hits_along(HWND tabs, int y, int to) {
    int last_item = -9;
    UINT last_flags = 0xFFFF;
    printf("    TCM_HITTEST along x at y %d (item, flags):", y);
    for (int x = 0; x < to; x++) {
        TCHITTESTINFO ht = {{x, y}, 0};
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

static void checks(void) {
    HWND tabs;
    char what[128];
    printf("  labels of several widths in a control 1000 x 60:\n");
    tabs = make(0, 1000, 60);
    fill(tabs, -1);
    dump("the default font", tabs);
    hits_along(tabs, 12, 400);
    printf("    TCM_SETMINTABWIDTH answers (the old one):");
    {
        static const int mins[] = {0, -1, 20, 80, 100, -1, 0};
        int answers[16];
        for (int i = 0; i < (int)(sizeof mins / sizeof mins[0]); i++)
            answers[i] = (int)SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, mins[i]);
        for (int i = 0; i < (int)(sizeof mins / sizeof mins[0]); i++)
            printf(" %d->%d", mins[i], answers[i]);
        printf("\n");
        for (int i = 0; i < (int)(sizeof mins / sizeof mins[0]) - 1; i++) {
            SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, mins[i]);
            sprintf(what, "TCM_SETMINTABWIDTH %d", mins[i]);
            dump(what, tabs);
            if (mins[i] == 0)
                hits_along(tabs, 12, 200);
        }
        SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, -1);
    }
    {
        static const int pads[][2] = {{0, 0}, {2, 2}, {10, 5}, {20, 1}, {6, 3}};
        for (int i = 0; i < (int)(sizeof pads / sizeof pads[0]); i++) {
            SendMessageW(tabs, TCM_SETPADDING, 0, MAKELPARAM(pads[i][0], pads[i][1]));
            sprintf(what, "TCM_SETPADDING %d, %d", pads[i][0], pads[i][1]);
            dump(what, tabs);
            if (i == 2)
                hits_along(tabs, 12, 300);
        }
    }
    DestroyWindow(tabs);

    printf("  fonts (WM_SETFONT before the tabs):\n");
    {
        static const struct {
            int height;
            const WCHAR *face;
        } fonts[] = {{-11, L"Tahoma"}, {-8, L"Tahoma"}, {-16, L"Tahoma"}, {-24, L"Tahoma"}, {-13, L"Segoe UI"}, {-16, L"Arial"}};
        HFONT gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
        tabs = make(0, 1000, 60);
        SendMessageW(tabs, WM_SETFONT, (WPARAM)gui, 0);
        fill(tabs, -1);
        dump("DEFAULT_GUI_FONT", tabs);
        hits_along(tabs, 12, 300);
        SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, 0);
        dump("DEFAULT_GUI_FONT, TCM_SETMINTABWIDTH 0", tabs);
        DestroyWindow(tabs);
        for (int i = 0; i < (int)(sizeof fonts / sizeof fonts[0]); i++) {
            HFONT f = font_of(fonts[i].height, fonts[i].face);
            tabs = make(0, 1000, 60);
            SendMessageW(tabs, WM_SETFONT, (WPARAM)f, 0);
            fill(tabs, -1);
            sprintf(what, "%ls %d", fonts[i].face, fonts[i].height);
            dump(what, tabs);
            DestroyWindow(tabs);
            DeleteObject(f);
        }
        tabs = make(0, 1000, 60);
        fill(tabs, -1);
        SendMessageW(tabs, WM_SETFONT, (WPARAM)gui, 1);
        dump("DEFAULT_GUI_FONT after the tabs", tabs);
        DestroyWindow(tabs);
    }

    printf("  images:\n");
    {
        static const int sizes[][2] = {{16, 16}, {32, 32}, {8, 8}, {16, 30}};
        for (int i = 0; i < (int)(sizeof sizes / sizeof sizes[0]); i++) {
            HIMAGELIST list = images_of(sizes[i][0], sizes[i][1]);
            tabs = make(0, 1000, 60);
            SendMessageW(tabs, TCM_SETIMAGELIST, 0, (LPARAM)list);
            fill(tabs, 0);
            sprintf(what, "an image list %d x %d, every tab image 0", sizes[i][0], sizes[i][1]);
            dump(what, tabs);
            hits_along(tabs, 12, 300);
            if (i == 0) {
                SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, 0);
                dump("TCM_SETMINTABWIDTH 0", tabs);
                hits_along(tabs, 12, 300);
                SendMessageW(tabs, TCM_SETPADDING, 0, MAKELPARAM(10, 5));
                dump("TCM_SETPADDING 10, 5", tabs);
                hits_along(tabs, 12, 300);
            }
            DestroyWindow(tabs);
            ImageList_Destroy(list);
        }
    }

    printf("  styles, the default font:\n");
    {
        static const struct {
            const char *name;
            DWORD style;
        } styles[] = {{"TCS_BUTTONS", TCS_BUTTONS}, {"TCS_FLATBUTTONS | TCS_BUTTONS", TCS_FLATBUTTONS | TCS_BUTTONS}, {"TCS_BOTTOM", TCS_BOTTOM}, {"TCS_FIXEDWIDTH", TCS_FIXEDWIDTH}, {"TCS_FORCELABELLEFT | TCS_FIXEDWIDTH", TCS_FORCELABELLEFT | TCS_FIXEDWIDTH}};
        for (int i = 0; i < (int)(sizeof styles / sizeof styles[0]); i++) {
            tabs = make(styles[i].style, 1000, 60);
            fill(tabs, -1);
            dump(styles[i].name, tabs);
            if (styles[i].style & TCS_FIXEDWIDTH)
                hits_along(tabs, 12, 500);
            DestroyWindow(tabs);
        }
    }

    printf("  TCM_SETPADDING before the tabs:\n");
    {
        static const int pads[][2] = {{0, 0}, {2, 2}, {10, 5}, {20, 1}, {6, 3}};
        for (int i = 0; i < (int)(sizeof pads / sizeof pads[0]); i++) {
            tabs = make(0, 1000, 60);
            SendMessageW(tabs, TCM_SETPADDING, 0, MAKELPARAM(pads[i][0], pads[i][1]));
            fill(tabs, -1);
            sprintf(what, "TCM_SETPADDING %d, %d", pads[i][0], pads[i][1]);
            dump(what, tabs);
            hits_along(tabs, 12, 300);
            SendMessageW(tabs, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), 1);
            sprintf(what, "TCM_SETPADDING %d, %d, then WM_SETFONT DEFAULT_GUI_FONT", pads[i][0], pads[i][1]);
            dump(what, tabs);
            SendMessageW(tabs, TCM_SETPADDING, 0, MAKELPARAM(pads[i][0] + 4, pads[i][1] + 4));
            sprintf(what, "then TCM_SETPADDING %d, %d", pads[i][0] + 4, pads[i][1] + 4);
            dump(what, tabs);
            DestroyWindow(tabs);
        }
    }

    printf("  styles and fonts:\n");
    {
        static const struct {
            const char *name;
            DWORD style;
        } styles[] = {{"TCS_BUTTONS", TCS_BUTTONS}, {"TCS_FLATBUTTONS | TCS_BUTTONS", TCS_FLATBUTTONS | TCS_BUTTONS}, {"TCS_FIXEDWIDTH", TCS_FIXEDWIDTH}};
        static const struct {
            int height;
            const WCHAR *face;
        } fonts[] = {{0, 0}, {-11, L"Tahoma"}, {-24, L"Tahoma"}};
        for (int f = 0; f < 3; f++) {
            for (int i = 0; i < (int)(sizeof styles / sizeof styles[0]); i++) {
                HFONT font = fonts[f].face ? font_of(fonts[f].height, fonts[f].face) : (HFONT)GetStockObject(DEFAULT_GUI_FONT);
                tabs = make(styles[i].style, 1000, 60);
                SendMessageW(tabs, WM_SETFONT, (WPARAM)font, 0);
                fill(tabs, -1);
                sprintf(what, "%s, %ls %d", styles[i].name, fonts[f].face ? fonts[f].face : L"DEFAULT_GUI_FONT", fonts[f].height);
                dump(what, tabs);
                DestroyWindow(tabs);
                if (fonts[f].face)
                    DeleteObject(font);
            }
        }
    }

    printf("  TCM_SETMINTABWIDTH's first answer by the font:\n");
    {
        static const struct {
            int height;
            const WCHAR *face;
        } fonts[] = {{0, 0}, {-8, L"Tahoma"}, {-11, L"Tahoma"}, {-16, L"Tahoma"}, {-24, L"Tahoma"}, {-13, L"Segoe UI"}, {-16, L"Arial"}, {-40, L"Arial"}};
        for (int f = 0; f < (int)(sizeof fonts / sizeof fonts[0]); f++) {
            HFONT font = fonts[f].face ? font_of(fonts[f].height, fonts[f].face) : (HFONT)GetStockObject(DEFAULT_GUI_FONT);
            int before, after;
            tabs = make(0, 1000, 60);
            before = (int)SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, -1);
            SendMessageW(tabs, WM_SETFONT, (WPARAM)font, 0);
            after = (int)SendMessageW(tabs, TCM_SETMINTABWIDTH, 0, -1);
            fill(tabs, -1);
            sprintf(what, "%ls %d: answered %d before WM_SETFONT, %d after", fonts[f].face ? fonts[f].face : L"DEFAULT_GUI_FONT", fonts[f].height, before, after);
            dump(what, tabs);
            DestroyWindow(tabs);
            if (fonts[f].face)
                DeleteObject(font);
        }
    }
}


/* #971: a balloon's size by its text, tracked at 300,250 with
 * TTF_ABSOLUTE. */
static void balloon_case(const WCHAR *text, int max_width, const WCHAR *title, int margin) {
    HWND tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, L"", WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP | TTS_BALLOON, 0, 0, 0, 0, top, 0, inst, 0);
    TOOLINFOW ti;
    RECT wr, cr, adj = {100, 100, 200, 120};
    SIZE size = {0};
    TEXTMETRICW tm;
    HDC dc = GetDC(tip);
    HFONT font = (HFONT)SendMessageW(tip, WM_GETFONT, 0, 0), old = font ? (HFONT)SelectObject(dc, font) : 0;
    const WCHAR *line = text;
    int widest = 0, lines = 0;
    GetTextMetricsW(dc, &tm);
    for (;;) {
        const WCHAR *end = wcschr(line, L'\n');
        int n = end ? (int)(end - line) : lstrlenW(line);
        GetTextExtentPoint32W(dc, line, n, &size);
        if (size.cx > widest)
            widest = size.cx;
        lines++;
        if (!end)
            break;
        line = end + 1;
    }
    if (old)
        SelectObject(dc, old);
    ReleaseDC(tip, dc);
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
        SendMessageW(tip, TTM_SETTITLEW, TTI_NONE, (LPARAM)title);
    if (margin) {
        RECT m = {margin, margin, margin, margin};
        SendMessageW(tip, TTM_SETMARGIN, 0, (LPARAM)&m);
    }
    SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(300, 250));
    SendMessageW(tip, TTM_TRACKACTIVATE, TRUE, (LPARAM)&ti);
    spin(100);
    GetWindowRect(tip, &wr);
    GetClientRect(tip, &cr);
    SendMessageW(tip, TTM_ADJUSTRECT, TRUE, (LPARAM)&adj);
    printf("    \"%ls\"%s%ls%s, max width %d, margin %d: the text %d x %d (%d lines of %ld), window %ld,%ld..%ld,%ld, client %ld x %ld; TTM_ADJUSTRECT 100,100..200,120: %ld,%ld..%ld,%ld\n", text, title ? ", title \"" : "", title ? title : L"", title ? "\"" : "", max_width, margin, widest,
           lines * tm.tmHeight, lines, tm.tmHeight, wr.left, wr.top, wr.right, wr.bottom, cr.right, cr.bottom, adj.left, adj.top, adj.right, adj.bottom);
    SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(300, 740));
    spin(50);
    GetWindowRect(tip, &wr);
    printf("     then TTM_TRACKPOSITION 300,740: window %ld,%ld..%ld,%ld\n", wr.left, wr.top, wr.right, wr.bottom);
    DestroyWindow(tip);
}

static void balloon_checks(void) {
    printf("  balloon tooltips (TTS_BALLOON, TTF_TRACK | TTF_ABSOLUTE at 300,250), the screen %d x %d:\n", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    balloon_case(L"A tip", 0, 0, 0);
    balloon_case(L"A", 0, 0, 0);
    balloon_case(L"W", 0, 0, 0);
    balloon_case(L"A much longer tip than that", 0, 0, 0);
    balloon_case(L"Two\nlines", 200, 0, 0);
    balloon_case(L"Three\nshort\nlines", 200, 0, 0);
    balloon_case(L"A tip", 0, L"Title", 0);
    balloon_case(L"A tip", 0, L"A much longer title", 0);
    balloon_case(L"A tip", 0, 0, 5);
}

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) { return DefWindowProcW(hwnd, msg, wp, lp); }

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
    wc.lpszClassName = L"Tabs968";
    RegisterClassW(&wc);
#pragma warning(suppress : 4996)
    GetVersionExW(&ver);
#ifdef TABS_V6
    printf("tabs968 (comctl32 version 6): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#else
    printf("tabs968 (comctl32 version 5): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#endif
    top = CreateWindowExW(0, L"Tabs968", L"tabs968", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 0, 0, 1100, 300, 0, 0, inst, 0);
    UpdateWindow(top);
    spin(100);
    checks();
    balloon_checks();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
