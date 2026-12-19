/* The labels the LABELS guest (scripts/guests/labels.c, #866) left out
 * (#890): which of them Windows lays out as DrawTextW does (Uniscribe's
 * line, kerned) and which as TextOutW does. Every text is "AVATAR To
 * office" in DejaVu Sans 16 (fonts/DejaVuSans.ttf, given as the first
 * argument: it kerns AV, VA, AT and To, so the two lines differ by
 * several pixels), and a width worked out from a label is taken for it
 * and for "nnnnn mm nnnnnn", which no pair of kerns.
 *
 *  - TabbedTextOutA/W and GetTabbedTextExtentA/W, with and without tabs;
 *  - a static with SS_SIMPLE and a prefix ("AVATAR &To office"): the
 *    line, and whether the T is underlined;
 *  - a rebar band's text and the header it makes for it;
 *  - a popup menu's items and the menu bar's, in the menu font as it is
 *    and with DejaVu Sans as the menu font (SPI_SETNONCLIENTMETRICS, put
 *    back afterwards);
 *  - a list-mode list view item (comctl32 version 5 cut it at 122 pixels
 *    in LABELS): its rectangles, column width and ink, column by column;
 *  - the same item in columns set to 84 to 112 pixels, a kerned and a
 *    plain text (#921), with every cut of each text and DrawTextW's own
 *    ellipsis into each width.
 *
 * Nothing is checked: it prints, with each ink the columns' counts of
 * dark pixels ("cols": '.' none, 1-9a-z) so that a line can be told
 * from another, and the rows' ("rows": dark pixels and the longest run,
 * which shows an underline).
 *
 * Build: cl /nologo /W3 labels890.c user32.lib gdi32.lib comctl32.lib
 *        cl /nologo /W3 /DLABELS_V6 /Felabels890v6.exe labels890.c ...
 *        (the second with a manifest asking for comctl32 version 6)
 * Run:   labels890.exe PATH\fonts\DejaVuSans.ttf */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef LABELS_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static const WCHAR KERNED[] = L"AVATAR To office";
static const WCHAR PLAIN[] = L"nnnnn mm nnnnnn";
static const WCHAR PREFIXED[] = L"AVATAR &To office";
static HFONT font;
static HWND top;
static HINSTANCE inst;

static void spin(DWORD ms) {
    DWORD start = GetTickCount();
    MSG m;
    for (;;) {
        while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if (GetTickCount() - start >= ms)
            break;
        Sleep(10);
    }
}

static int dark(DWORD c) {
    int r = (c >> 16) & 0xFF, g = (c >> 8) & 0xFF, b = c & 0xFF;
    return (r * 2 + g * 5 + b) / 8 < 0x70;
}

static HDC dib(int w, int h, DWORD **bits, HBITMAP *bmp) {
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    HDC dc = CreateCompatibleDC(0);
    *bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)bits, 0, 0);
    SelectObject(dc, *bmp);
    return dc;
}

/* The ink of a rectangle of 32-bit pixels, printed: its first and last
 * dark column, its width, and the columns' and rows' profiles. Returns
 * the width. */
static int ink(const char *what, const DWORD *bits, int w, int x0, int y0, int x1, int y1) {
    int left = -1, right = -1, topy = -1, bottom = -1;
    for (int y = y0; y < y1; y++)
        for (int x = x0; x < x1; x++)
            if (dark(bits[y * w + x])) {
                if (left < 0 || x < left)
                    left = x;
                if (x > right)
                    right = x;
                if (topy < 0)
                    topy = y;
                bottom = y;
            }
    if (left < 0) {
        printf("%s: no ink\n", what);
        return 0;
    }
    printf("%s: ink %d wide (columns %d to %d of %d to %d, rows %d to %d of %d to %d)\n", what, right - left + 1, left - x0, right - x0, 0, x1 - x0, topy - y0, bottom - y0, 0, y1 - y0);
    printf("  cols ");
    for (int x = left; x <= right; x++) {
        int n = 0;
        for (int y = y0; y < y1; y++)
            n += dark(bits[y * w + x]);
        putchar(n == 0 ? '.' : n < 10 ? '0' + n : n < 36 ? 'a' + n - 10 : '#');
    }
    printf("\n  rows");
    for (int y = topy; y <= bottom; y++) {
        int n = 0, run = 0, longest = 0;
        for (int x = x0; x < x1; x++) {
            if (dark(bits[y * w + x])) {
                n++;
                run++;
                if (run > longest)
                    longest = run;
            } else {
                run = 0;
            }
        }
        printf(" %d/%d", n, longest);
    }
    printf("\n");
    return right - left + 1;
}

/* What a text is in a font, printed: DT_CALCRECT's width,
 * GetTextExtentPoint32W's, and the ink of DrawTextW (with and without
 * prefixes) and of TextOutW. */
static void measure(const char *what, HFONT f, const WCHAR *s) {
    DWORD *bits;
    HBITMAP bmp;
    HDC dc = dib(600, 60, &bits, &bmp);
    int n = lstrlenW(s);
    RECT rc = {0, 0, 0, 0}, rp = {0, 0, 0, 0};
    SIZE e = {0, 0};
    char line[200];
    SelectObject(dc, f);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, 0);
    DrawTextW(dc, s, n, &rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    DrawTextW(dc, s, n, &rp, DT_CALCRECT | DT_SINGLELINE);
    GetTextExtentPoint32W(dc, s, n, &e);
    printf("%s \"%ls\": DT_CALCRECT %ld (with prefixes %ld), GetTextExtentPoint32W %ld, height %ld\n", what, s, rc.right, rp.right, e.cx, e.cy);
    PatBlt(dc, 0, 0, 600, 60, WHITENESS);
    SetRect(&rc, 10, 10, 600, 60);
    DrawTextW(dc, s, n, &rc, DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP);
    GdiFlush();
    sprintf(line, "%s: DrawTextW(DT_NOPREFIX)", what);
    ink(line, bits, 600, 0, 0, 600, 60);
    PatBlt(dc, 0, 0, 600, 60, WHITENESS);
    DrawTextW(dc, s, n, &rc, DT_SINGLELINE | DT_NOCLIP);
    GdiFlush();
    sprintf(line, "%s: DrawTextW (prefixes)", what);
    ink(line, bits, 600, 0, 0, 600, 60);
    PatBlt(dc, 0, 0, 600, 60, WHITENESS);
    TextOutW(dc, 10, 10, s, n);
    GdiFlush();
    sprintf(line, "%s: TextOutW", what);
    ink(line, bits, 600, 0, 0, 600, 60);
    DeleteDC(dc);
    DeleteObject(bmp);
}

/* The ink of a rectangle of the screen. */
static int screen_ink(const char *what, RECT r) {
    int w = r.right - r.left, h = r.bottom - r.top, got;
    if (w <= 0 || h <= 0) {
        printf("%s: empty rectangle\n", what);
        return 0;
    }
    DWORD *bits;
    HBITMAP bmp;
    HDC sdc = GetDC(0), dc = dib(w, h, &bits, &bmp);
    BitBlt(dc, 0, 0, w, h, sdc, r.left, r.top, SRCCOPY);
    GdiFlush();
    got = ink(what, bits, w, 0, 0, w, h);
    DeleteDC(dc);
    DeleteObject(bmp);
    ReleaseDC(0, sdc);
    return got;
}

/* The ink of a window's client area as it is on the screen, in the
 * rectangle given (right/bottom 0 or less: from that edge). */
static int window_ink(const char *what, HWND hwnd, int x0, int y0, int x1, int y1) {
    RECT rc;
    GetClientRect(hwnd, &rc);
    int w = rc.right, h = rc.bottom, got;
    if (w <= 0 || h <= 0) {
        printf("%s: no client area\n", what);
        return 0;
    }
    DWORD *bits;
    HBITMAP bmp;
    HDC wdc = GetDC(hwnd), dc = dib(w, h, &bits, &bmp);
    BitBlt(dc, 0, 0, w, h, wdc, 0, 0, SRCCOPY);
    GdiFlush();
    if (x1 <= 0)
        x1 += w;
    if (y1 <= 0)
        y1 += h;
    if (x1 > w)
        x1 = w;
    if (y1 > h)
        y1 = h;
    got = ink(what, bits, w, x0, y0, x1, y1);
    DeleteDC(dc);
    DeleteObject(bmp);
    ReleaseDC(hwnd, wdc);
    return got;
}

static HWND child(const WCHAR *cls, const WCHAR *text, DWORD style, int x, int y, int w, int h) {
    HWND c = CreateWindowExW(0, cls, text, WS_CHILD | WS_VISIBLE | style, x, y, w, h, top, 0, inst, 0);
    if (c)
        SendMessageW(c, WM_SETFONT, (WPARAM)font, TRUE);
    return c;
}

/* --- TabbedTextOut and GetTabbedTextExtent ----------------------------- */

static void tabbed(void) {
    static const WCHAR *const texts[] = {L"AVATAR To office", L"AVATAR\tTo office", L"AV\tAVATAR To\toffice", L"nnnnn mm nnnnnn", L"nnnnn\tmm nnnnnn"};
    static const int stops[][3] = {{0, 0, 0}, {1, 40, 0}, {2, 70, 200}, {1, -90, 0}, {2, 30, 50}, {2, 70, -200}, {1, 0, 0}};
    DWORD *bits;
    HBITMAP bmp;
    HDC dc = dib(600, 60, &bits, &bmp);
    SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, 0);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    {
        /* The average the dialog units are made of: half of what the 52
         * letters are wide by 26, rounded. */
        SIZE letters = {0, 0};
        GetTextExtentPoint32W(dc, L"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz", 52, &letters);
        printf("tabbed: the font's average character width %ld, height %ld; its 52 letters %ld wide (%ld a letter)\n", tm.tmAveCharWidth, tm.tmHeight, letters.cx, (letters.cx / 26 + 1) / 2);
    }
    for (int t = 0; t < 5; t++) {
        char ansi[64], line[200];
        int n = lstrlenW(texts[t]);
        WideCharToMultiByte(CP_ACP, 0, texts[t], -1, ansi, sizeof ansi, 0, 0);
        for (int s = 0; s < 7; s++) {
            INT tabs[2] = {stops[s][1], stops[s][2]};
            int count = stops[s][0];
            for (int wide = 0; wide < 2; wide++) {
                LONG out;
                DWORD ext;
                PatBlt(dc, 0, 0, 600, 60, WHITENESS);
                if (wide) {
                    out = TabbedTextOutW(dc, 10, 10, texts[t], n, count, count ? tabs : 0, 10);
                    ext = GetTabbedTextExtentW(dc, texts[t], n, count, count ? tabs : 0);
                } else {
                    out = TabbedTextOutA(dc, 10, 10, ansi, n, count, count ? tabs : 0, 10);
                    ext = GetTabbedTextExtentA(dc, ansi, n, count, count ? tabs : 0);
                }
                GdiFlush();
                sprintf(line, "tabbed %c text %d stops %d (%d %d): returned %d x %d, extent %d x %d", wide ? 'W' : 'A', t, count, tabs[0], tabs[1], (int)LOWORD(out), (int)HIWORD(out), (int)LOWORD(ext), (int)HIWORD(ext));
                ink(line, bits, 600, 0, 0, 600, 60);
            }
        }
        /* The pieces between tabs, for the sums. */
        const WCHAR *p = texts[t];
        while (*p) {
            const WCHAR *e = p;
            RECT rc = {0, 0, 0, 0};
            SIZE sz = {0, 0};
            while (*e && *e != L'\t')
                e++;
            DrawTextW(dc, p, (int)(e - p), &rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            GetTextExtentPoint32W(dc, p, (int)(e - p), &sz);
            printf("tabbed text %d piece of %d: DT_CALCRECT %ld, GetTextExtentPoint32W %ld\n", t, (int)(e - p), rc.right, sz.cx);
            p = *e ? e + 1 : e;
        }
        {
            /* The A calls of DrawText and TextOut. */
            RECT rc = {0, 0, 0, 0};
            SIZE sz = {0, 0};
            DrawTextA(dc, ansi, n, &rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            GetTextExtentPoint32A(dc, ansi, n, &sz);
            printf("tabbed text %d: DrawTextA's DT_CALCRECT %ld, GetTextExtentPoint32A %ld\n", t, rc.right, sz.cx);
            PatBlt(dc, 0, 0, 600, 60, WHITENESS);
            TextOutA(dc, 10, 10, ansi, n);
            GdiFlush();
            sprintf(line, "tabbed text %d: TextOutA", t);
            ink(line, bits, 600, 0, 0, 600, 60);
            PatBlt(dc, 0, 0, 600, 60, WHITENESS);
            SetRect(&rc, 10, 10, 600, 60);
            DrawTextA(dc, ansi, n, &rc, DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP);
            GdiFlush();
            sprintf(line, "tabbed text %d: DrawTextA", t);
            ink(line, bits, 600, 0, 0, 600, 60);
            PatBlt(dc, 0, 0, 600, 60, WHITENESS);
            DrawTextA(dc, ansi, n, &rc, DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP | DT_EXPANDTABS);
            GdiFlush();
            sprintf(line, "tabbed text %d: DrawTextA(DT_EXPANDTABS)", t);
            ink(line, bits, 600, 0, 0, 600, 60);
        }
    }
    DeleteDC(dc);
    DeleteObject(bmp);
}

/* --- Statics with a prefix --------------------------------------------- */

static void statics(void) {
    static const struct { const char *name; DWORD style; } kinds[] = {
        {"SS_SIMPLE", SS_SIMPLE},
        {"SS_SIMPLE | SS_NOPREFIX", SS_SIMPLE | SS_NOPREFIX},
        {"SS_LEFT", SS_LEFT},
        {"SS_LEFT | SS_NOPREFIX", SS_LEFT | SS_NOPREFIX},
        {"SS_LEFTNOWORDWRAP", SS_LEFTNOWORDWRAP},
    };
    HWND made[5][2];
    for (int k = 0; k < 5; k++) {
        made[k][0] = child(L"STATIC", PREFIXED, kinds[k].style, 10, 10 + k * 50, 300, 22);
        made[k][1] = child(L"STATIC", KERNED, kinds[k].style, 10, 34 + k * 50, 300, 22);
    }
    HWND disabled = child(L"STATIC", PREFIXED, SS_SIMPLE | WS_DISABLED, 10, 270, 300, 22);
    UpdateWindow(top);
    spin(500);
    for (int k = 0; k < 5; k++) {
        char line[120];
        sprintf(line, "a static (%s) \"AVATAR &To office\"", kinds[k].name);
        window_ink(line, made[k][0], 0, 0, 0, 0);
        sprintf(line, "a static (%s) \"AVATAR To office\"", kinds[k].name);
        window_ink(line, made[k][1], 0, 0, 0, 0);
    }
    window_ink("a disabled static (SS_SIMPLE) \"AVATAR &To office\"", disabled, 0, 0, 0, 0);
    for (int k = 0; k < 5; k++) {
        DestroyWindow(made[k][0]);
        DestroyWindow(made[k][1]);
    }
    DestroyWindow(disabled);
}

/* --- A rebar's bands ---------------------------------------------------- */

static void rebar(void) {
    HWND bar = CreateWindowExW(0, REBARCLASSNAMEW, 0, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | RBS_VARHEIGHT | CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE, 10, 300, 600, 140, top, 0, inst, 0);
    if (!bar) {
        printf("a rebar: not made (%lu)\n", GetLastError());
        return;
    }
    SendMessageW(bar, WM_SETFONT, (WPARAM)font, TRUE);
    static const struct { const WCHAR *text; UINT style; const char *name; } bands[] = {
        {KERNED, RBBS_BREAK | RBBS_CHILDEDGE, "kerned"},
        {PLAIN, RBBS_BREAK | RBBS_CHILDEDGE, "plain"},
        {KERNED, RBBS_BREAK | RBBS_NOGRIPPER, "kerned, no gripper"},
        {PLAIN, RBBS_BREAK | RBBS_NOGRIPPER, "plain, no gripper"},
        {PREFIXED, RBBS_BREAK | RBBS_NOGRIPPER, "prefixed, no gripper"},
    };
    for (int k = 0; k < 5; k++) {
        REBARBANDINFOW bi;
        memset(&bi, 0, sizeof bi);
        bi.cbSize = REBARBANDINFOW_V6_SIZE;
        bi.fMask = RBBIM_TEXT | RBBIM_STYLE | RBBIM_CHILD | RBBIM_CHILDSIZE | RBBIM_SIZE;
        bi.fStyle = bands[k].style;
        bi.lpText = (WCHAR *)bands[k].text;
        bi.hwndChild = CreateWindowExW(0, L"STATIC", L"", WS_CHILD | WS_VISIBLE, 0, 0, 50, 20, bar, 0, inst, 0);
        bi.cxMinChild = 50;
        bi.cyMinChild = 22;
        bi.cx = 500;
        LRESULT ok = SendMessageW(bar, RB_INSERTBANDW, (WPARAM)-1, (LPARAM)&bi);
        if (!ok)
            printf("a rebar band (%s): not inserted\n", bands[k].name);
    }
    UpdateWindow(top);
    spin(500);
    HFONT f = (HFONT)SendMessageW(bar, WM_GETFONT, 0, 0);
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    if (f)
        GetObjectW(f, sizeof lf, &lf);
    printf("a rebar: WM_GETFONT %s \"%ls\" height %ld, %d bands, %d rows, height %d\n", f == font ? "the font it was given" : f ? "another font" : "none", lf.lfFaceName, lf.lfHeight, (int)SendMessageW(bar, RB_GETBANDCOUNT, 0, 0),
           (int)SendMessageW(bar, RB_GETROWCOUNT, 0, 0), (int)SendMessageW(bar, RB_GETBARHEIGHT, 0, 0));
    for (int k = 0; k < 5; k++) {
        RECT r = {0, 0, 0, 0}, borders = {0, 0, 0, 0}, cr = {0, 0, 0, 0};
        REBARBANDINFOW bi;
        char line[120];
        memset(&bi, 0, sizeof bi);
        bi.cbSize = REBARBANDINFOW_V6_SIZE;
        bi.fMask = RBBIM_HEADERSIZE | RBBIM_CHILD | RBBIM_SIZE;
        SendMessageW(bar, RB_GETBANDINFOW, k, (LPARAM)&bi);
        SendMessageW(bar, RB_GETRECT, k, (LPARAM)&r);
        SendMessageW(bar, RB_GETBANDBORDERS, k, (LPARAM)&borders);
        if (bi.hwndChild) {
            GetWindowRect(bi.hwndChild, &cr);
            MapWindowPoints(0, bar, (POINT *)&cr, 2);
        }
        printf("a rebar band (%s): rectangle %ld,%ld-%ld,%ld, header %u, cx %u, borders %ld %ld %ld %ld, child at %ld,%ld-%ld,%ld\n", bands[k].name, r.left, r.top, r.right, r.bottom, bi.cxHeader, bi.cx, borders.left, borders.top,
               borders.right, borders.bottom, cr.left, cr.top, cr.right, cr.bottom);
        sprintf(line, "a rebar band's text (%s)", bands[k].name);
        /* Its header, past where a gripper is (9 wide at most). */
        window_ink(line, bar, r.left + (k < 2 ? 9 : 0), r.top + 1, r.left + (int)bi.cxHeader, r.bottom - 1);
        sprintf(line, "a rebar band's whole header (%s)", bands[k].name);
        window_ink(line, bar, r.left, r.top, r.left + (int)bi.cxHeader, r.bottom);
    }
    DestroyWindow(bar);
}

/* --- Menus --------------------------------------------------------------- */

static HMENU tracked;
static const char *tracked_name;
static int tracked_items;

static void popup_seen(void) {
    HWND menu = FindWindowW(L"#32768", 0);
    RECT wr = {0, 0, 0, 0};
    if (!menu) {
        printf("%s: no menu window\n", tracked_name);
        return;
    }
    GetWindowRect(menu, &wr);
    printf("%s: window %ld wide, %ld high\n", tracked_name, wr.right - wr.left, wr.bottom - wr.top);
    for (int i = 0; i < tracked_items; i++) {
        RECT r = {0, 0, 0, 0};
        char line[160];
        if (!GetMenuItemRect(0, tracked, i, &r)) {
            printf("%s item %d: no rectangle (%lu)\n", tracked_name, i, GetLastError());
            continue;
        }
        printf("%s item %d: rectangle %ld wide, %ld high, %ld from the window's left, %ld from its top\n", tracked_name, i, r.right - r.left, r.bottom - r.top, r.left - wr.left, r.top - wr.top);
        sprintf(line, "%s item %d's text", tracked_name, i);
        screen_ink(line, r);
    }
}

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_ERASEBKGND) {
        RECT rc;
        GetClientRect(hwnd, &rc);
        FillRect((HDC)wp, &rc, (HBRUSH)GetStockObject(WHITE_BRUSH));
        return 1;
    }
    if (msg == WM_TIMER && wp == 7) {
        KillTimer(hwnd, 7);
        popup_seen();
        EndMenu();
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void popup(const char *name, const WCHAR *const *texts, int n) {
    HMENU menu = CreatePopupMenu();
    RECT wr;
    for (int i = 0; i < n; i++)
        AppendMenuW(menu, MF_STRING, 100 + i, texts[i]);
    tracked = menu;
    tracked_name = name;
    tracked_items = n;
    GetWindowRect(top, &wr);
    SetForegroundWindow(top);
    SetTimer(top, 7, 700, 0);
    TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_TOPALIGN | TPM_NONOTIFY | TPM_RETURNCMD, wr.left + 60, wr.top + 120, 0, top, 0);
    KillTimer(top, 7);
    DestroyMenu(menu);
    spin(200);
}

static void menus(const char *which, HFONT menu_font, const WCHAR *kerned_text, const WCHAR *plain_text) {
    char name[120];
    sprintf(name, "%s", which);
    measure(name, menu_font, kerned_text);
    measure(name, menu_font, plain_text);
    /* The bar. */
    HMENU bar = CreateMenu();
    AppendMenuW(bar, MF_STRING, 1, kerned_text);
    AppendMenuW(bar, MF_STRING, 2, plain_text);
    AppendMenuW(bar, MF_STRING, 3, PREFIXED);
    SetMenu(top, bar);
    DrawMenuBar(top);
    UpdateWindow(top);
    spin(500);
    for (int i = 0; i < 3; i++) {
        RECT r = {0, 0, 0, 0};
        char line[160];
        GetMenuItemRect(top, bar, i, &r);
        printf("%s: menu bar item %d: %ld wide, %ld high\n", which, i, r.right - r.left, r.bottom - r.top);
        sprintf(line, "%s: menu bar item %d's text", which, i);
        screen_ink(line, r);
    }
    SetMenu(top, 0);
    DestroyMenu(bar);
    DrawMenuBar(top);
    /* Popups: one item each (the popup is as wide as its widest), then
     * some with a tab. */
    const WCHAR *one[1];
    one[0] = kerned_text;
    sprintf(name, "%s: a popup of the kerned text", which);
    popup(name, one, 1);
    one[0] = plain_text;
    sprintf(name, "%s: a popup of the plain text", which);
    popup(name, one, 1);
    static const WCHAR *const more[] = {L"AVATAR To office", L"nnnnn mm nnnnnn", L"AVATAR &To office", L"AVATAR\tTo office", L"nnnnn\tmm nnnnnn"};
    sprintf(name, "%s: a popup of five", which);
    popup(name, more, 5);
    one[0] = L"AVATAR\tTo office";
    sprintf(name, "%s: a popup of the kerned text with a tab", which);
    popup(name, one, 1);
    one[0] = L"nnnnn\tmm nnnnnn";
    sprintf(name, "%s: a popup of the plain text with a tab", which);
    popup(name, one, 1);
}

static void all_menus(void) {
    NONCLIENTMETRICSW ncm, changed;
    memset(&ncm, 0, sizeof ncm);
    ncm.cbSize = sizeof ncm;
    if (!SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0)) {
        printf("menus: no SPI_GETNONCLIENTMETRICS (%lu)\n", GetLastError());
        return;
    }
    BOOL animation = FALSE, fade = FALSE;
    SystemParametersInfoW(SPI_GETMENUANIMATION, 0, &animation, 0);
    SystemParametersInfoW(SPI_GETMENUFADE, 0, &fade, 0);
    SystemParametersInfoW(SPI_SETMENUANIMATION, 0, (PVOID)FALSE, 0);
    printf("menus: the menu font \"%ls\" height %ld weight %ld quality %d; menu animation %d, fade %d; SM_CXMENUCHECK %d, SM_CYMENU %d\n", ncm.lfMenuFont.lfFaceName, ncm.lfMenuFont.lfHeight, ncm.lfMenuFont.lfWeight,
           ncm.lfMenuFont.lfQuality, animation, fade, GetSystemMetrics(SM_CXMENUCHECK), GetSystemMetrics(SM_CYMENU));
    HFONT menu_font = CreateFontIndirectW(&ncm.lfMenuFont);
    menus("the menu font", menu_font, L"AVAVAVAVAVAV To To To To", L"nnnnnnnnnnnn mm mm mm mm");
    DeleteObject(menu_font);
    changed = ncm;
    memset(&changed.lfMenuFont, 0, sizeof changed.lfMenuFont);
    changed.lfMenuFont.lfHeight = -16;
    changed.lfMenuFont.lfWeight = FW_NORMAL;
    changed.lfMenuFont.lfQuality = NONANTIALIASED_QUALITY;
    wcscpy(changed.lfMenuFont.lfFaceName, L"DejaVu Sans");
    if (!SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof changed, &changed, 0)) {
        printf("menus: no SPI_SETNONCLIENTMETRICS (%lu)\n", GetLastError());
    } else {
        NONCLIENTMETRICSW now;
        memset(&now, 0, sizeof now);
        now.cbSize = sizeof now;
        SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof now, &now, 0);
        printf("menus: the menu font is now \"%ls\" height %ld quality %d\n", now.lfMenuFont.lfFaceName, now.lfMenuFont.lfHeight, now.lfMenuFont.lfQuality);
        spin(300);
        menus("DejaVu Sans as the menu font", font, KERNED, PLAIN);
        SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
    }
    SystemParametersInfoW(SPI_SETMENUANIMATION, 0, (PVOID)(INT_PTR)animation, 0);
}

/* --- A list view in list mode ------------------------------------------- */

static void list_rect(const char *what, HWND lv, int code, const char *name) {
    RECT r = {0, 0, 0, 0};
    r.left = code;
    SendMessageW(lv, LVM_GETITEMRECT, 0, (LPARAM)&r);
    printf("%s: %s %ld,%ld-%ld,%ld (%ld wide)\n", what, name, r.left, r.top, r.right, r.bottom, r.right - r.left);
}

static void list_mode(void) {
    static const struct { const char *name; DWORD style; const WCHAR *text; int width; int column; } lists[] = {
        {"a list-mode item of \"AVATAR To offi\"", LVS_LIST, L"AVATAR To offi", 420, 0},
        {"a list-mode item of \"AVA\"", LVS_LIST, L"AVA", 420, 0},
        {"a list-mode item of \"AV\"", LVS_LIST, L"AV", 420, 0},
        {"a list-mode item of \"To\"", LVS_LIST, L"To", 420, 0},
        {"a list-mode item of \"Tofu To you\"", LVS_LIST, L"Tofu To you", 420, 0},
        {"a list-mode item of \"WAVE.AVI\"", LVS_LIST, L"WAVE.AVI", 420, 0},
        {"a list-mode item of \"LTV VAT 11\"", LVS_LIST, L"LTV VAT 11", 420, 0},
        {"a list-mode item of \"nnAVnn\"", LVS_LIST, L"nnAVnn", 420, 0},
        {"a list-mode item (205 wide)", LVS_LIST, KERNED, 205, 0},
        {"a plain list-mode item (205 wide)", LVS_LIST, PLAIN, 205, 0},
        {"a list-mode item (420 wide)", LVS_LIST, KERNED, 420, 0},
        {"a list-mode item (column set to 300)", LVS_LIST, KERNED, 420, 300},
        {"a plain list-mode item (column set to 300)", LVS_LIST, PLAIN, 420, 300},
        {"a list-mode item (column set to 100)", LVS_LIST, KERNED, 420, 100},
        {"a small-icon item", LVS_SMALLICON, KERNED, 420, 0},
        {"a plain small-icon item", LVS_SMALLICON, PLAIN, 420, 0},
        {"a list-mode item of \"AVATAR To offic\"", LVS_LIST, L"AVATAR To offic", 420, 0},
        {"a list-mode item of \"AVATAR\"", LVS_LIST, L"AVATAR", 420, 0},
    };
    HWND made[18];
    for (int k = 0; k < 18; k++) {
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.mask = LVIF_TEXT;
        item.pszText = (WCHAR *)lists[k].text;
        made[k] = child(WC_LISTVIEWW, 0, lists[k].style | WS_BORDER, 10 + (k % 2) * 430, 10 + (k / 2) * 45, lists[k].width, 40);
        SendMessageW(made[k], LVM_INSERTITEMW, 0, (LPARAM)&item);
        if (lists[k].column)
            SendMessageW(made[k], LVM_SETCOLUMNWIDTH, 0, lists[k].column);
    }
    UpdateWindow(top);
    spin(500);
    for (int k = 0; k < 18; k++) {
        const char *n = lists[k].name;
        printf("%s: column width %d, LVM_GETSTRINGWIDTHW %d\n", n, (int)SendMessageW(made[k], LVM_GETCOLUMNWIDTH, 0, 0), (int)SendMessageW(made[k], LVM_GETSTRINGWIDTHW, 0, (LPARAM)lists[k].text));
        list_rect(n, made[k], LVIR_BOUNDS, "LVIR_BOUNDS");
        list_rect(n, made[k], LVIR_ICON, "LVIR_ICON");
        list_rect(n, made[k], LVIR_LABEL, "LVIR_LABEL");
        list_rect(n, made[k], LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
        window_ink(n, made[k], 0, 0, 0, 0);
    }
    for (int k = 0; k < 18; k++)
        DestroyWindow(made[k]);
    /* Each text measured, and every start of it with "..." after it as
     * TextOutW draws it: which of them a cut item is. */
    {
        DWORD *bits;
        HBITMAP bmp;
        HDC dc = dib(600, 60, &bits, &bmp);
        SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, 0);
        for (int k = 0; k < 18; k++) {
            const WCHAR *t = lists[k].text;
            int n = lstrlenW(t);
            RECT rc = {0, 0, 0, 0};
            SIZE e = {0, 0}, dots = {0, 0};
            if (lists[k].style != LVS_LIST || (k >= 9 && k <= 13))
                continue;
            DrawTextW(dc, t, n, &rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            GetTextExtentPoint32W(dc, t, n, &e);
            GetTextExtentPoint32W(dc, L"...", 3, &dots);
            printf("cut \"%ls\": DT_CALCRECT %ld, GetTextExtentPoint32W %ld, \"...\" %ld\n", t, rc.right, e.cx, dots.cx);
            for (int kept = n; kept >= 0; kept--) {
                WCHAR cut[64];
                char line[160];
                SIZE ce = {0, 0};
                memcpy(cut, t, kept * sizeof(WCHAR));
                wcscpy(cut + kept, kept < n ? L"..." : L"");
                GetTextExtentPoint32W(dc, cut, lstrlenW(cut), &ce);
                PatBlt(dc, 0, 0, 600, 60, WHITENESS);
                TextOutW(dc, 10, 10, cut, lstrlenW(cut));
                GdiFlush();
                sprintf(line, "cut \"%ls\" to %d: \"%ls\" GetTextExtentPoint32W %ld", t, kept, cut, ce.cx);
                ink(line, bits, 600, 0, 0, 600, 60);
            }
        }
        DeleteDC(dc);
        DeleteObject(bmp);
    }
    /* What a cut text would be: DrawTextW with each ellipsis into the
     * widths about the label's. */
    {
        DWORD *bits;
        HBITMAP bmp;
        HDC dc = dib(600, 60, &bits, &bmp);
        static const struct { const char *name; UINT format; } cuts[] = {
            {"DT_END_ELLIPSIS", DT_END_ELLIPSIS},
            {"DT_WORD_ELLIPSIS", DT_WORD_ELLIPSIS},
            {"clipped", 0},
        };
        SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, 0);
        for (int c = 0; c < 3; c++)
            for (int w = 120; w <= 140; w++) {
                RECT rc;
                char line[120];
                SetRect(&rc, 10, 10, 10 + w, 40);
                PatBlt(dc, 0, 0, 600, 60, WHITENESS);
                DrawTextW(dc, KERNED, -1, &rc, DT_SINGLELINE | DT_NOPREFIX | cuts[c].format);
                GdiFlush();
                sprintf(line, "DrawTextW into %d (%s)", w, cuts[c].name);
                ink(line, bits, 600, 0, 0, 600, 60);
            }
        DeleteDC(dc);
        DeleteObject(bmp);
    }
}

/* --- A list-mode label in a column narrower than it (#921) --------------- */

static void list_columns(void) {
    static const WCHAR *const texts[2] = {KERNED, PLAIN};
    for (int t = 0; t < 2; t++)
        for (int w = 84; w <= 112; w++) {
            LVITEMW item;
            char n[120];
            memset(&item, 0, sizeof item);
            item.mask = LVIF_TEXT;
            item.pszText = (WCHAR *)texts[t];
            HWND lv = child(WC_LISTVIEWW, 0, LVS_LIST | WS_BORDER, 10, 10, 420, 40);
            SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&item);
            SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, w);
            UpdateWindow(top);
            spin(60);
            sprintf(n, "narrow column %d of \"%ls\"", w, texts[t]);
            printf("%s: column width %d\n", n, (int)SendMessageW(lv, LVM_GETCOLUMNWIDTH, 0, 0));
            list_rect(n, lv, LVIR_BOUNDS, "LVIR_BOUNDS");
            list_rect(n, lv, LVIR_LABEL, "LVIR_LABEL");
            window_ink(n, lv, 0, 0, 0, 0);
            DestroyWindow(lv);
        }
    /* Every start of each text with "..." after it, as TextOutW and as
     * DrawTextW draw it, and DrawTextW's own ellipsis into each width. */
    {
        DWORD *bits;
        HBITMAP bmp;
        HDC dc = dib(600, 60, &bits, &bmp);
        SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, 0);
        for (int t = 0; t < 2; t++) {
            int n = lstrlenW(texts[t]);
            for (int kept = n; kept >= 0; kept--) {
                WCHAR cut[64];
                char line[200];
                SIZE ce = {0, 0};
                RECT rc = {0, 0, 0, 0}, at = {10, 10, 590, 50};
                memcpy(cut, texts[t], kept * sizeof(WCHAR));
                wcscpy(cut + kept, kept < n ? L"..." : L"");
                GetTextExtentPoint32W(dc, cut, lstrlenW(cut), &ce);
                DrawTextW(dc, cut, -1, &rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                PatBlt(dc, 0, 0, 600, 60, WHITENESS);
                TextOutW(dc, 10, 10, cut, lstrlenW(cut));
                GdiFlush();
                sprintf(line, "narrow cut \"%ls\" to %d: \"%ls\" GetTextExtentPoint32W %ld, DT_CALCRECT %ld, TextOutW", texts[t], kept, cut, ce.cx, rc.right);
                ink(line, bits, 600, 0, 0, 600, 60);
                PatBlt(dc, 0, 0, 600, 60, WHITENESS);
                DrawTextW(dc, cut, -1, &at, DT_SINGLELINE | DT_NOPREFIX);
                GdiFlush();
                sprintf(line, "narrow cut \"%ls\" to %d: DrawTextW", texts[t], kept);
                ink(line, bits, 600, 0, 0, 600, 60);
            }
            for (int w = 60; w <= 140; w++) {
                WCHAR copy[64];
                RECT rc;
                char line[200];
                wcscpy(copy, texts[t]);
                SetRect(&rc, 10, 10, 10 + w, 40);
                PatBlt(dc, 0, 0, 600, 60, WHITENESS);
                DrawTextW(dc, copy, -1, &rc, DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | DT_MODIFYSTRING);
                GdiFlush();
                sprintf(line, "narrow DrawTextW(DT_END_ELLIPSIS) of \"%ls\" into %d: \"%ls\"", texts[t], w, copy);
                ink(line, bits, 600, 0, 0, 600, 60);
            }
        }
        DeleteDC(dc);
        DeleteObject(bmp);
    }
}

/* A probe that hangs says so: the output is unbuffered and this ends it. */
static DWORD WINAPI watchdog(void *arg) {
    (void)arg;
    Sleep(120000);
    printf("the probe did not finish in 120 s\n");
    ExitProcess(99);
    return 0;
}

int wmain(int argc, WCHAR **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    inst = GetModuleHandleW(0);
    /* For the whole session, not this process alone: the menus' font is
     * the system's. */
    int added = argc > 1 ? AddFontResourceW(argv[1]) : 0;
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_BAR_CLASSES | ICC_LISTVIEW_CLASSES | ICC_COOL_CLASSES | ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&icc);
    HMODULE comctl = GetModuleHandleW(L"comctl32.dll");
    OSVERSIONINFOW os;
    memset(&os, 0, sizeof os);
    os.dwOSVersionInfoSize = sizeof os;
#pragma warning(suppress : 4996)
    GetVersionExW(&os);
    printf("labels890: pointer size %d, fonts added %d, comctl32 with TaskDialog (version 6): %d, GetVersionEx %lu.%lu.%lu\n", (int)sizeof(void *), added, comctl && GetProcAddress(comctl, "TaskDialog") != 0, os.dwMajorVersion,
           os.dwMinorVersion, os.dwBuildNumber);
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    lf.lfHeight = -16;
    lf.lfWeight = FW_NORMAL;
    lf.lfQuality = NONANTIALIASED_QUALITY;
    wcscpy(lf.lfFaceName, L"DejaVu Sans");
    font = CreateFontIndirectW(&lf);
    measure("DejaVu Sans 16", font, KERNED);
    measure("DejaVu Sans 16", font, PLAIN);
    measure("DejaVu Sans 16", font, PREFIXED);
    {
        /* The fonts a themed control may take instead: the message font
         * and Segoe UI 9. */
        NONCLIENTMETRICSW ncm;
        LOGFONTW ui;
        memset(&ncm, 0, sizeof ncm);
        ncm.cbSize = sizeof ncm;
        SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
        printf("the message font \"%ls\" height %ld weight %ld; the caption font \"%ls\" height %ld; the status font \"%ls\" height %ld\n", ncm.lfMessageFont.lfFaceName, ncm.lfMessageFont.lfHeight, ncm.lfMessageFont.lfWeight,
               ncm.lfCaptionFont.lfFaceName, ncm.lfCaptionFont.lfHeight, ncm.lfStatusFont.lfFaceName, ncm.lfStatusFont.lfHeight);
        HFONT message = CreateFontIndirectW(&ncm.lfMessageFont);
        measure("the message font", message, KERNED);
        measure("the message font", message, PLAIN);
        measure("the message font", message, PREFIXED);
        DeleteObject(message);
        memset(&ui, 0, sizeof ui);
        ui.lfHeight = -12;
        ui.lfWeight = FW_NORMAL;
        ui.lfQuality = NONANTIALIASED_QUALITY;
        wcscpy(ui.lfFaceName, L"Segoe UI");
        HFONT segoe = CreateFontIndirectW(&ui);
        measure("Segoe UI -12, not antialiased", segoe, KERNED);
        measure("Segoe UI -12, not antialiased", segoe, PLAIN);
        DeleteObject(segoe);
    }
    tabbed();

    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"Labels890Top";
    wc.hCursor = LoadCursorW(0, (LPCWSTR)IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Labels890Top", L"Labels890", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 20, 20, 900, 560, 0, 0, inst, 0);
    ShowWindow(top, SW_SHOW);
    UpdateWindow(top);
    SetForegroundWindow(top);
    spin(500);
    statics();
    rebar();
    list_mode();
    list_columns();
    all_menus();
    DestroyWindow(top);
    if (argc > 1)
        RemoveFontResourceW(argv[1]);
    printf("labels890: done\n");
    return 0;
}
