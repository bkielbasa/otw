/* The labels controls draw and measure themselves (#866): which of them
 * Windows lays out as DrawTextW does (Uniscribe's line, with the font's
 * kerning and ligatures) and which as TextOutW does (a character after
 * another). Each control gets "AVATAR To office" in DejaVu Sans, loaded
 * from beside the program (fonts/DejaVuSans.ttf: it kerns AV, VA, AT and
 * To and has an ffi ligature, so the two layouts differ by several
 * pixels), and the ink of its label is compared with the ink of
 * DrawTextW and of TextOutW of the same text in the same font. A width a
 * control works out from its label (a tab, a column fitted to its text,
 * a tree item, a tool tip, a menu bar item, a button's ideal size, a
 * message box's text) is taken for the kerned text and for a text
 * without kerning, "nnnnn mm nnnnnn": what the plain one is wider than
 * its text is the control's padding, and the kerned one less that
 * padding is DT_CALCRECT's width or GetTextExtentPoint32W's.
 *
 * Built twice (scripts/build-labels-guest.sh): LABELS.EXE, and
 * LABELS6.EXE with a manifest asking for comctl32 version 6 (themed
 * controls). Every check is what Windows does (scripts/windows-oracle/
 * guests.py runs both there). Exit code: the number of failed checks.
 * "labels X" as the first argument runs only the parts whose letters
 * are in X (c controls, m menu, b message box, t task dialog). No test
 * runs it under OTW (#893): otw-win32-comctl's
 * the_labels_guests_checks_hold_* unit tests hold its checks. */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

static int checks, failures;

static void check(int ok, const char *what) {
    checks++;
    if (!ok) {
        failures++;
        printf("FAIL: %s\n", what);
    }
}

static const WCHAR KERNED[] = L"AVATAR To office";
static const WCHAR PLAIN[] = L"nnnnn mm nnnnnn";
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

/* The first and last dark column of a rectangle of 32-bit pixels. */
static int ink_of(const DWORD *bits, int w, int x0, int y0, int x1, int y1, int *left, int *right) {
    *left = -1;
    *right = -1;
    for (int y = y0; y < y1; y++)
        for (int x = x0; x < x1; x++)
            if (dark(bits[y * w + x])) {
                if (*left < 0 || x < *left)
                    *left = x;
                if (x > *right)
                    *right = x;
            }
    return *left < 0 ? 0 : *right - *left + 1;
}

static HDC dib(int w, int h, DWORD **bits, HBITMAP *bmp) {
    BITMAPINFO bi = {0};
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

/* What a text is in a font: DT_CALCRECT's width, GetTextExtentPoint32W's,
 * and the ink of DrawTextW and of TextOutW. */
typedef struct { int calc, extent, ink_draw, ink_out; } TEXT;

static TEXT measure(HFONT f, const WCHAR *s) {
    TEXT t = {0};
    DWORD *bits;
    HBITMAP bmp;
    HDC dc = dib(600, 60, &bits, &bmp);
    int n = lstrlenW(s), l, r;
    RECT rc = {0, 0, 0, 0};
    SIZE e = {0, 0};
    SelectObject(dc, f);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, 0);
    DrawTextW(dc, s, n, &rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    t.calc = rc.right;
    GetTextExtentPoint32W(dc, s, n, &e);
    t.extent = e.cx;
    PatBlt(dc, 0, 0, 600, 60, WHITENESS);
    SetRect(&rc, 10, 10, 600, 60);
    DrawTextW(dc, s, n, &rc, DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP);
    GdiFlush();
    t.ink_draw = ink_of(bits, 600, 0, 0, 600, 60, &l, &r);
    PatBlt(dc, 0, 0, 600, 60, WHITENESS);
    TextOutW(dc, 10, 10, s, n);
    GdiFlush();
    t.ink_out = ink_of(bits, 600, 0, 0, 600, 60, &l, &r);
    DeleteDC(dc);
    DeleteObject(bmp);
    return t;
}

static TEXT kerned, plain;

/* The ink of a window's client area as it is on the screen, in the
 * rectangle given (negative right/bottom: from that edge). */
static int window_ink(HWND hwnd, int x0, int y0, int x1, int y1) {
    RECT rc;
    GetClientRect(hwnd, &rc);
    int w = rc.right, h = rc.bottom, l, r, ink;
    if (w <= 0 || h <= 0)
        return 0;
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
    ink = ink_of(bits, w, x0, y0, x1, y1, &l, &r);
    DeleteDC(dc);
    DeleteObject(bmp);
    ReleaseDC(hwnd, wdc);
    return ink;
}

#define DRAW 1
#define TEXTOUT 2

static const char *whose(int ink) {
    return ink == kerned.ink_draw ? "DrawTextW's" : ink == kerned.ink_out ? "TextOutW's" : ink == 0 ? "no ink" : "neither";
}

/* A label's ink: `expect` is what Windows draws (0: printed only). */
static void label(const char *what, int ink, int expect) {
    char line[160];
    printf("%s: ink %d wide, %s\n", what, ink, whose(ink));
    sprintf(line, "%s is drawn as %s", what, expect == DRAW ? "DrawTextW draws it" : "TextOutW draws it");
    if (expect)
        check(ink == (expect == DRAW ? kerned.ink_draw : kerned.ink_out), line);
}

/* A width worked out from a label, of the kerned text and of the plain
 * one, in a font measured as `k` and `p`. */
static void width_in(const char *what, int of_kerned, int of_plain, TEXT k, TEXT p, int expect) {
    char line[160];
    int padding = of_plain - p.extent, text = of_kerned - padding;
    const char *is = text == k.calc && text == k.extent ? "either (the font kerns nothing here)" : text == k.calc ? "DT_CALCRECT's" : text == k.extent ? "GetTextExtentPoint32W's" : "neither";
    printf("%s: %d for the kerned text, %d for the plain one (padding %d): the text %d wide, %s (DT_CALCRECT %d, GetTextExtentPoint32W %d; the plain text %d and %d)\n", what, of_kerned, of_plain, padding, text,
           is, k.calc, k.extent, p.calc, p.extent);
    sprintf(line, "%s measures as %s", what, expect == DRAW ? "DT_CALCRECT" : "GetTextExtentPoint32W");
    if (expect)
        check(text == (expect == DRAW ? k.calc : k.extent), line);
}

static void width(const char *what, int of_kerned, int of_plain, int expect) {
    width_in(what, of_kerned, of_plain, kerned, plain, expect);
}

/* What a control adds to its text: the width it works out for the plain
 * text less that text (the plain text is as wide either way). */
static void padding(const char *what, int of_plain, int expect) {
    char line[160];
    sprintf(line, "%s is its text and %d wide", what, expect);
    check(of_plain - plain.extent == expect, line);
}

static HWND child(const WCHAR *cls, const WCHAR *text, DWORD style, int x, int y, int w, int h) {
    HWND c = CreateWindowExW(0, cls, text, WS_CHILD | WS_VISIBLE | style, x, y, w, h, top, 0, inst, 0);
    if (c)
        SendMessageW(c, WM_SETFONT, (WPARAM)font, TRUE);
    return c;
}

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_ERASEBKGND) {
        RECT rc;
        GetClientRect(hwnd, &rc);
        FillRect((HDC)wp, &rc, (HBRUSH)GetStockObject(WHITE_BRUSH));
        return 1;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static int rect_width(HWND hwnd, UINT msg, WPARAM wp, RECT *rc) {
    if (!SendMessageW(hwnd, msg, wp, (LPARAM)rc))
        return -1;
    return rc->right - rc->left;
}

/* A number a control works out: what Windows gives. */
static void equal(const char *what, int got, int expect) {
    char line[200];
    sprintf(line, "%s is %d (got %d)", what, expect, got);
    check(got == expect, line);
}

/* A font's line height. */
static int line_of(HFONT f) {
    TEXTMETRICW tm;
    HDC dc = GetDC(top);
    HGDIOBJ old = SelectObject(dc, f);
    GetTextMetricsW(dc, &tm);
    SelectObject(dc, old);
    ReleaseDC(top, dc);
    return tm.tmHeight;
}

/* The sizes controls work out from their font and text (#885, #886,
 * #887): printed, and checked against what Windows gives. */
static void probes(HWND status, int v6) {
    TEXTMETRICW tm;
    HDC dc = GetDC(top);
    HGDIOBJ old = SelectObject(dc, font);
    GetTextMetricsW(dc, &tm);
    SelectObject(dc, old);
    ReleaseDC(top, dc);
    printf("the font: height %ld, ascent %ld, average width %ld\n", tm.tmHeight, tm.tmAscent, tm.tmAveCharWidth);
    {
        RECT w, part = {0};
        int borders[3] = {0};
        GetWindowRect(status, &w);
        SendMessageW(status, SB_GETRECT, 0, (LPARAM)&part);
        SendMessageW(status, SB_GETBORDERS, 0, (LPARAM)borders);
        printf("the status bar: %ld high, part 0 (%ld,%ld)-(%ld,%ld), borders %d %d %d\n", w.bottom - w.top, part.left, part.top, part.right, part.bottom, borders[0], borders[1], borders[2]);
        equal("a status bar's height in its font, a line and 7 (4 in version 6)", w.bottom - w.top, tm.tmHeight + (v6 ? 4 : 7));
    }
    /* BCM_GETIDEALSIZE of each kind of button, in two fonts. */
    {
        LOGFONTW lf;
        memset(&lf, 0, sizeof lf);
        lf.lfHeight = -24;
        wcscpy(lf.lfFaceName, L"DejaVu Sans");
        HFONT big = CreateFontIndirectW(&lf);
        TEXT bp = measure(big, PLAIN);
        static const struct { const char *name; DWORD style; } kinds[] = {{"push", BS_PUSHBUTTON}, {"default push", BS_DEFPUSHBUTTON}, {"check box", BS_AUTOCHECKBOX}, {"radio", BS_AUTORADIOBUTTON}, {"3-state", BS_AUTO3STATE},
                                                                         {"group", BS_GROUPBOX},  {"push-like check", BS_AUTOCHECKBOX | BS_PUSHLIKE}, {"multiline push", BS_PUSHBUTTON | BS_MULTILINE}};
        for (unsigned k = 0; k < sizeof kinds / sizeof kinds[0]; k++) {
            HWND b = CreateWindowExW(0, L"BUTTON", PLAIN, WS_CHILD | kinds[k].style, 0, 0, 50, 20, top, 0, inst, 0);
            SIZE s = {-1, -1}, e = {-1, -1}, g = {-1, -1}, w = {60, 0};
            SendMessageW(b, WM_SETFONT, (WPARAM)font, TRUE);
            LRESULT r = SendMessageW(b, BCM_GETIDEALSIZE, 0, (LPARAM)&s);
            SendMessageW(b, WM_SETFONT, (WPARAM)big, TRUE);
            SendMessageW(b, BCM_GETIDEALSIZE, 0, (LPARAM)&g);
            SendMessageW(b, BCM_GETIDEALSIZE, 0, (LPARAM)&w);
            SetWindowTextW(b, L"");
            SendMessageW(b, BCM_GETIDEALSIZE, 0, (LPARAM)&e);
            printf("BCM_GETIDEALSIZE, %s: returned %d; %ld x %ld (text %d); at 24 pixels %ld x %ld (text %d); given cx 60: %ld x %ld; without text %ld x %ld\n", kinds[k].name, (int)r, s.cx, s.cy, plain.calc, g.cx, g.cy,
                   bp.calc, w.cx, w.cy, e.cx, e.cy);
            if (!v6) {
                equal("BCM_GETIDEALSIZE of version 5's button", (int)r, 0);
                check(s.cx == -1 && s.cy == -1, "version 5's button leaves BCM_GETIDEALSIZE's SIZE alone");
            } else {
                /* A push button: its text and 8 each way; a check box or
                 * a radio button: its text and 2, its mark's 13 and half
                 * a "0", a line and 2 high; a push-like one both; a
                 * three-state box and a group box: the size they have. */
                int mark = k == 2 || k == 3 || k == 6, push = k < 2 || k == 6, own = k == 4 || k == 5;
                int zero = measure(font, L"0").extent, big_zero = measure(big, L"0").extent;
                equal("BCM_GETIDEALSIZE of version 6's button", (int)r, 1);
                if (k < 7) {
                    equal(kinds[k].name, s.cx, own ? 50 : plain.calc + (push ? 8 : 2) + (mark ? 13 + zero / 2 : 0));
                    equal(kinds[k].name, s.cy, own ? 20 : tm.tmHeight + (push ? 8 : 2));
                    equal(kinds[k].name, g.cx, own ? 50 : bp.calc + (push ? 8 : 2) + (mark ? 13 + big_zero / 2 : 0));
                    equal(kinds[k].name, g.cy, own ? 20 : line_of(big) + (push ? 8 : 2));
                    check(e.cx == 50 && e.cy == 20, "a button without text: BCM_GETIDEALSIZE is the size it has");
                }
            }
            DestroyWindow(b);
        }
        DeleteObject(big);
    }
    /* A fitted column in lists of two widths, with a border and without. */
    for (int k = 0; k < 4; k++) {
        int wide = k & 1 ? 300 : 205;
        HWND l = CreateWindowExW(0, WC_LISTVIEWW, 0, WS_CHILD | LVS_REPORT | (k & 2 ? WS_BORDER : 0), 0, 0, wide, 60, top, 0, inst, 0);
        SendMessageW(l, WM_SETFONT, (WPARAM)font, TRUE);
        LVCOLUMNW col = {LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM};
        col.pszText = (WCHAR *)PLAIN;
        col.cx = 30;
        SendMessageW(l, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
        LVITEMW item = {LVIF_TEXT};
        item.pszText = (WCHAR *)L"x";
        SendMessageW(l, LVM_INSERTITEMW, 0, (LPARAM)&item);
        if (k == 0) {
            /* How narrow a fitted column gets. */
            static const WCHAR *const texts[] = {L"", L"x", L"nn", L"nnn"};
            for (int t = 0; t < 4; t++) {
                item.pszText = (WCHAR *)texts[t];
                SendMessageW(l, LVM_SETITEMTEXTW, 0, (LPARAM)&item);
                SendMessageW(l, LVM_SETCOLUMNWIDTH, 0, LVSCW_AUTOSIZE);
                int text = (int)SendMessageW(l, LVM_GETSTRINGWIDTHW, 0, (LPARAM)texts[t]), fitted = (int)SendMessageW(l, LVM_GETCOLUMNWIDTH, 0, 0);
                printf("LVSCW_AUTOSIZE of \"%ls\" (%d wide): %d\n", texts[t], text, fitted);
                /* Its text and 8; no narrower than 25 in version 6. */
                equal("a column fitted to a short text", fitted, v6 && text + 8 < 25 ? 25 : text + 8);
            }
            item.pszText = (WCHAR *)L"x";
            SendMessageW(l, LVM_SETITEMTEXTW, 0, (LPARAM)&item);
        }
        RECT rc;
        GetClientRect(l, &rc);
        SendMessageW(l, LVM_SETCOLUMNWIDTH, 0, LVSCW_AUTOSIZE_USEHEADER);
        int only = (int)SendMessageW(l, LVM_GETCOLUMNWIDTH, 0, 0);
        SendMessageW(l, LVM_SETCOLUMNWIDTH, 0, LVSCW_AUTOSIZE);
        int items = (int)SendMessageW(l, LVM_GETCOLUMNWIDTH, 0, 0);
        col.iSubItem = 1;
        col.pszText = (WCHAR *)KERNED;
        SendMessageW(l, LVM_INSERTCOLUMNW, 1, (LPARAM)&col);
        SendMessageW(l, LVM_SETCOLUMNWIDTH, 0, LVSCW_AUTOSIZE_USEHEADER);
        int first = (int)SendMessageW(l, LVM_GETCOLUMNWIDTH, 0, 0);
        SendMessageW(l, LVM_SETCOLUMNWIDTH, 1, LVSCW_AUTOSIZE_USEHEADER);
        int last = (int)SendMessageW(l, LVM_GETCOLUMNWIDTH, 1, 0);
        SendMessageW(l, LVM_SETCOLUMNWIDTH, 1, LVSCW_AUTOSIZE);
        int last_items = (int)SendMessageW(l, LVM_GETCOLUMNWIDTH, 1, 0);
        SendMessageW(l, LVM_SETCOLUMNWIDTH, 0, 40);
        SendMessageW(l, LVM_SETCOLUMNWIDTH, 1, LVSCW_AUTOSIZE_USEHEADER);
        int narrow = (int)SendMessageW(l, LVM_GETCOLUMNWIDTH, 1, 0);
        printf("LVSCW_AUTOSIZE_USEHEADER, a list %d wide (client %ld)%s: its only column %d (LVSCW_AUTOSIZE %d); of two, the first %d (header text %d), then the last %d (LVSCW_AUTOSIZE of an empty subitem %d); "
               "the last after a first 40 wide %d (header text %d)\n",
               wide, rc.right, k & 2 ? " with a border" : "", only, items, first, plain.extent, last, last_items, narrow, kerned.extent);
        /* The only (the last) column: the rest of the list's window, its
         * border included; another: its header's text and 12; the last
         * no narrower than that. An empty subitem column: 12 (25 in
         * version 6). */
        equal("the only column fitted to its header", only, wide);
        equal("a column fitted to its header", first, plain.extent + 12);
        equal("the last column fitted to its header", last, wide - first > kerned.extent + 12 ? wide - first : kerned.extent + 12);
        equal("the last column fitted to its header after one 40 wide", narrow, wide - 40);
        equal("a column fitted to its item \"x\"", items, v6 ? 25 : measure(font, L"x").extent + 8);
        equal("a column fitted to empty subitems", last_items, v6 ? 25 : 12);
        DestroyWindow(l);
    }
    /* A TBSTYLE_LIST toolbar's text buttons with and without images. */
    for (int k = 0; k < 4; k++) {
        HWND bar = CreateWindowExW(0, TOOLBARCLASSNAMEW, 0, WS_CHILD | TBSTYLE_LIST | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER, 0, 0, 600, 40, top, 0, inst, 0);
        SendMessageW(bar, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
        SendMessageW(bar, WM_SETFONT, (WPARAM)font, TRUE);
        HIMAGELIST images = 0;
        if (k & 1) {
            images = ImageList_Create(16, 16, ILC_COLOR32, 1, 1);
            HBITMAP bmp = CreateBitmap(16, 16, 1, 32, 0);
            ImageList_Add(images, bmp, 0);
            DeleteObject(bmp);
            SendMessageW(bar, TB_SETIMAGELIST, 0, (LPARAM)images);
        }
        TBBUTTON buttons[3];
        memset(buttons, 0, sizeof buttons);
        for (int n = 0; n < 3; n++) {
            buttons[n].iBitmap = k & 2 ? 0 : I_IMAGENONE;
            buttons[n].idCommand = 200 + n;
            buttons[n].fsState = TBSTATE_ENABLED;
            buttons[n].fsStyle = BTNS_BUTTON | BTNS_AUTOSIZE | (n < 2 ? BTNS_SHOWTEXT : 0);
            buttons[n].iString = (INT_PTR)(n == 1 ? L"x" : PLAIN);
        }
        SendMessageW(bar, TB_ADDBUTTONSW, 3, (LPARAM)buttons);
        SendMessageW(bar, TB_AUTOSIZE, 0, 0);
        RECT a = {0}, b = {0}, c = {0};
        SIZE x = {0, 0};
        HDC bdc = GetDC(bar);
        HGDIOBJ was = SelectObject(bdc, font);
        GetTextExtentPoint32W(bdc, L"x", 1, &x);
        SelectObject(bdc, was);
        ReleaseDC(bar, bdc);
        SendMessageW(bar, TB_GETITEMRECT, 0, (LPARAM)&a);
        SendMessageW(bar, TB_GETITEMRECT, 1, (LPARAM)&b);
        SendMessageW(bar, TB_GETITEMRECT, 2, (LPARAM)&c);
        DWORD size = (DWORD)SendMessageW(bar, TB_GETBUTTONSIZE, 0, 0), pad = (DWORD)SendMessageW(bar, TB_GETPADDING, 0, 0);
        printf("a list toolbar, %s, its buttons' image %s: a text button %ld x %ld (text %d), \"x\" %ld (text %ld), one without BTNS_SHOWTEXT %ld; TB_GETBUTTONSIZE %d x %d, TB_GETPADDING %d x %d\n",
               k & 1 ? "a 16 x 16 image list" : "no image list", k & 2 ? "0" : "I_IMAGENONE", a.right - a.left, a.bottom - a.top, plain.extent, b.right - b.left, x.cx, c.right - c.left, (int)LOWORD(size), (int)HIWORD(size),
               (int)LOWORD(pad), (int)HIWORD(pad));
        /* A button whose image is I_IMAGENONE: its text and 11; one with
         * an image (an image list or none): 31; TB_GETBUTTONSIZE: 27. */
        equal("a list toolbar's text button", a.right - a.left, plain.extent + (k & 2 ? 31 : 11));
        equal("a list toolbar's button \"x\"", b.right - b.left, x.cx + (k & 2 ? 31 : 11));
        equal("a list toolbar's button height", a.bottom - a.top, tm.tmHeight + 6);
        equal("a list toolbar's TB_GETBUTTONSIZE", (int)LOWORD(size), plain.extent + 27);
        DestroyWindow(bar);
        if (images)
            ImageList_Destroy(images);
    }
}

static void controls(int v6) {
    HWND c;
    RECT rc;
    /* user32's controls. */
    HWND push = child(L"BUTTON", KERNED, BS_PUSHBUTTON, 10, 10, 220, 30);
    HWND checkbox = child(L"BUTTON", KERNED, BS_AUTOCHECKBOX, 10, 45, 220, 24);
    HWND radio = child(L"BUTTON", KERNED, BS_AUTORADIOBUTTON, 10, 72, 220, 24);
    HWND group = child(L"BUTTON", KERNED, BS_GROUPBOX, 10, 100, 220, 44);
    HWND s_left = child(L"STATIC", KERNED, SS_LEFT, 10, 150, 220, 22);
    HWND s_simple = child(L"STATIC", KERNED, SS_SIMPLE, 10, 175, 220, 22);
    HWND s_nowrap = child(L"STATIC", KERNED, SS_LEFTNOWORDWRAP, 10, 200, 220, 22);
    HWND s_center = child(L"STATIC", KERNED, SS_CENTER, 10, 225, 220, 22);
    HWND s_noprefix = child(L"STATIC", KERNED, SS_LEFT | SS_NOPREFIX, 10, 250, 220, 22);
    HWND s_ellipsis = child(L"STATIC", KERNED, SS_LEFT | SS_ENDELLIPSIS, 10, 275, 220, 22);
    HWND list = child(L"LISTBOX", 0, LBS_NOINTEGRALHEIGHT | WS_BORDER, 10, 300, 220, 30);
    SendMessageW(list, LB_ADDSTRING, 0, (LPARAM)KERNED);
    HWND tabbed = child(L"LISTBOX", 0, LBS_NOINTEGRALHEIGHT | LBS_USETABSTOPS | WS_BORDER, 10, 335, 220, 30);
    SendMessageW(tabbed, LB_ADDSTRING, 0, (LPARAM)KERNED);
    HWND combo = child(L"COMBOBOX", 0, CBS_DROPDOWNLIST, 10, 370, 220, 200);
    SendMessageW(combo, CB_ADDSTRING, 0, (LPARAM)KERNED);
    SendMessageW(combo, CB_SETCURSEL, 0, 0);
    HWND simple = child(L"COMBOBOX", 0, CBS_SIMPLE | CBS_NOINTEGRALHEIGHT, 10, 400, 220, 70);
    SendMessageW(simple, CB_ADDSTRING, 0, (LPARAM)KERNED);
    HWND edit = child(L"EDIT", KERNED, WS_BORDER | ES_AUTOHSCROLL, 10, 480, 220, 26);
    HWND multi = child(L"EDIT", KERNED, WS_BORDER | ES_MULTILINE, 10, 510, 220, 26);
    /* comctl32's. */
    HWND tab = child(WC_TABCONTROLW, 0, 0, 250, 10, 420, 40);
    TCITEMW ti = {TCIF_TEXT};
    ti.pszText = (WCHAR *)KERNED;
    SendMessageW(tab, TCM_INSERTITEMW, 0, (LPARAM)&ti);
    ti.pszText = (WCHAR *)PLAIN;
    SendMessageW(tab, TCM_INSERTITEMW, 1, (LPARAM)&ti);
    HWND header = child(WC_HEADERW, 0, HDS_HORZ, 250, 55, 420, 26);
    HDITEMW hi = {HDI_TEXT | HDI_WIDTH | HDI_FORMAT};
    hi.pszText = (WCHAR *)KERNED;
    hi.cxy = 300;
    hi.fmt = HDF_LEFT | HDF_STRING;
    SendMessageW(header, HDM_INSERTITEMW, 0, (LPARAM)&hi);
    HWND status = CreateWindowExW(0, STATUSCLASSNAMEW, 0, WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, top, 0, inst, 0);
    SendMessageW(status, WM_SETFONT, (WPARAM)font, TRUE);
    SendMessageW(status, WM_SIZE, 0, 0);
    SendMessageW(status, SB_SETTEXTW, 0, (LPARAM)KERNED);
    HWND lv = child(WC_LISTVIEWW, 0, LVS_REPORT | WS_BORDER, 250, 90, 420, 70);
    LVCOLUMNW col = {LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM};
    col.pszText = (WCHAR *)KERNED;
    col.cx = 200;
    SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
    col.iSubItem = 1;
    col.pszText = (WCHAR *)L"x";
    SendMessageW(lv, LVM_INSERTCOLUMNW, 1, (LPARAM)&col);
    LVITEMW item = {LVIF_TEXT};
    item.pszText = (WCHAR *)KERNED;
    SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&item);
    item.iSubItem = 1;
    SendMessageW(lv, LVM_SETITEMW, 0, (LPARAM)&item);
    /* A list of plain items and one of kerned ones, for the fitted
     * column and the icon labels. */
    HWND lvs[2], icons[2], smalls[2];
    for (int k = 0; k < 2; k++) {
        const WCHAR *text = k ? PLAIN : KERNED;
        lvs[k] = child(WC_LISTVIEWW, 0, LVS_REPORT | WS_BORDER, 250 + k * 215, 165, 205, 50);
        col.iSubItem = 0;
        col.cx = 30;
        col.pszText = (WCHAR *)text;
        SendMessageW(lvs[k], LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
        item.iSubItem = 0;
        item.pszText = (WCHAR *)text;
        SendMessageW(lvs[k], LVM_INSERTITEMW, 0, (LPARAM)&item);
        icons[k] = child(WC_LISTVIEWW, 0, LVS_LIST | WS_BORDER, 250 + k * 215, 220, 205, 40);
        SendMessageW(icons[k], LVM_INSERTITEMW, 0, (LPARAM)&item);
        smalls[k] = child(WC_LISTVIEWW, 0, LVS_SMALLICON | WS_BORDER, 250 + k * 215, 265, 205, 40);
        SendMessageW(smalls[k], LVM_INSERTITEMW, 0, (LPARAM)&item);
    }
    HWND tree = child(WC_TREEVIEWW, 0, WS_BORDER, 250, 310, 420, 50);
    TVINSERTSTRUCTW tv = {0};
    tv.hInsertAfter = TVI_LAST;
    tv.item.mask = TVIF_TEXT;
    tv.item.pszText = (WCHAR *)KERNED;
    HTREEITEM tk = (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&tv);
    tv.item.pszText = (WCHAR *)PLAIN;
    HTREEITEM tp = (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&tv);
    HWND bar = CreateWindowExW(0, TOOLBARCLASSNAMEW, 0, WS_CHILD | WS_VISIBLE | TBSTYLE_LIST | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER, 250, 365, 420, 34, top, 0, inst, 0);
    SendMessageW(bar, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    SendMessageW(bar, WM_SETFONT, (WPARAM)font, TRUE);
    TBBUTTON buttons[2];
    memset(buttons, 0, sizeof buttons);
    for (int k = 0; k < 2; k++) {
        buttons[k].iBitmap = I_IMAGENONE;
        buttons[k].idCommand = 100 + k;
        buttons[k].fsState = TBSTATE_ENABLED;
        buttons[k].fsStyle = BTNS_BUTTON | BTNS_AUTOSIZE | BTNS_SHOWTEXT;
        buttons[k].iString = (INT_PTR)(k ? PLAIN : KERNED);
    }
    SendMessageW(bar, TB_ADDBUTTONSW, 2, (LPARAM)buttons);
    SendMessageW(bar, TB_AUTOSIZE, 0, 0);
    /* A tool tip shown where it is told to be. */
    HWND tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, 0, WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP, 0, 0, 0, 0, top, 0, inst, 0);
    TOOLINFOW tool;
    memset(&tool, 0, sizeof tool);
    tool.cbSize = TTTOOLINFOW_V1_SIZE;
    tool.uFlags = TTF_TRACK | TTF_ABSOLUTE;
    tool.hwnd = top;
    tool.uId = 1;
    tool.lpszText = (WCHAR *)KERNED;
    SendMessageW(tip, WM_SETFONT, (WPARAM)font, TRUE);
    SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&tool);
    RECT tr;
    GetWindowRect(top, &tr);
    SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(tr.left + 300, tr.top + 470));
    SendMessageW(tip, TTM_TRACKACTIVATE, TRUE, (LPARAM)&tool);

    ShowWindow(top, SW_SHOW);
    UpdateWindow(top);
    SetForegroundWindow(top);
    spin(1500);

    label("a push button", window_ink(push, 5, 4, -5, -4), DRAW);
    label("a check box", window_ink(checkbox, 15, 0, 0, 0), DRAW);
    label("a radio button", window_ink(radio, 15, 0, 0, 0), DRAW);
    label("a group box", window_ink(group, 7, 0, -4, 18), DRAW);
    label("a static (SS_LEFT)", window_ink(s_left, 0, 0, 0, 0), DRAW);
    /* comctl32 version 6 has its own static. */
    label("a static (SS_SIMPLE)", window_ink(s_simple, 0, 0, 0, 0), v6 ? TEXTOUT : DRAW);
    label("a static (SS_LEFTNOWORDWRAP)", window_ink(s_nowrap, 0, 0, 0, 0), DRAW);
    label("a static (SS_CENTER)", window_ink(s_center, 0, 0, 0, 0), DRAW);
    label("a static (SS_NOPREFIX)", window_ink(s_noprefix, 0, 0, 0, 0), DRAW);
    label("a static (SS_ENDELLIPSIS)", window_ink(s_ellipsis, 0, 0, 0, 0), DRAW);
    label("a list box's item", window_ink(list, 0, 0, 0, 0), TEXTOUT);
    label("a list box's item (LBS_USETABSTOPS)", window_ink(tabbed, 0, 0, 0, 0), DRAW);
    label("a drop-down list's field", window_ink(combo, 2, 2, -22, -2), v6 ? DRAW : TEXTOUT);
    {
        COMBOBOXINFO info = {sizeof info};
        if (GetComboBoxInfo(simple, &info) && info.hwndList) {
            label("a simple combo box's list item", window_ink(info.hwndList, 0, 0, 0, 0), 0);
            SetWindowTextW(info.hwndItem, KERNED);
            UpdateWindow(info.hwndItem);
            label("a simple combo box's edit", window_ink(info.hwndItem, 0, 0, 0, 0), 0);
        } else {
            printf("a simple combo box: no GetComboBoxInfo\n");
        }
    }
    label("an edit", window_ink(edit, 0, 0, 0, 0), 0);
    label("a multiline edit", window_ink(multi, 0, 0, 0, 0), 0);
    {
        /* Where the edit puts its characters. */
        SIZE e = {0, 0};
        HDC dc = GetDC(edit);
        HGDIOBJ old = SelectObject(dc, font);
        int n = lstrlenW(KERNED), first = (short)LOWORD(SendMessageW(edit, EM_POSFROMCHAR, 0, 0)), last = (short)LOWORD(SendMessageW(edit, EM_POSFROMCHAR, n - 1, 0));
        GetTextExtentPoint32W(dc, KERNED, n - 1, &e);
        RECT r = {0, 0, 0, 0};
        DrawTextW(dc, KERNED, n - 1, &r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, old);
        ReleaseDC(edit, dc);
        printf("an edit: its last character %d from its first (GetTextExtentPoint32W of the text before it %ld, DT_CALCRECT %ld)\n", last - first, e.cx, r.right);
        first = (short)LOWORD(SendMessageW(multi, EM_POSFROMCHAR, 0, 0));
        last = (short)LOWORD(SendMessageW(multi, EM_POSFROMCHAR, n - 1, 0));
        printf("a multiline edit: its last character %d from its first\n", last - first);
    }
    {
        RECT a = {0}, b = {0};
        SendMessageW(tab, TCM_GETITEMRECT, 0, (LPARAM)&a);
        SendMessageW(tab, TCM_GETITEMRECT, 1, (LPARAM)&b);
        label("a tab", window_ink(tab, a.left + 2, a.top + 2, a.right - 2, a.bottom - 1), v6 ? DRAW : TEXTOUT);
        width("a tab's width", a.right - a.left, b.right - b.left, v6 ? DRAW : TEXTOUT);
    }
    label("a header item", window_ink(header, 2, 2, 298, -2), v6 ? DRAW : TEXTOUT);
    /* (#885) In the font WM_SETFONT gave it. */
    label("a status bar's text", window_ink(status, 2, 2, -24, -1), v6 ? DRAW : TEXTOUT);
    {
        RECT hr = {0}, ir = {0}, sr = {0};
        HWND lh = (HWND)SendMessageW(lv, LVM_GETHEADER, 0, 0);
        GetClientRect(lh, &hr);
        ir.left = LVIR_BOUNDS;
        SendMessageW(lv, LVM_GETITEMRECT, 0, (LPARAM)&ir);
        sr.top = 1;
        sr.left = LVIR_BOUNDS;
        SendMessageW(lv, LVM_GETSUBITEMRECT, 0, (LPARAM)&sr);
        label("a list view's column header", window_ink(lh, 2, 2, 198, -2), v6 ? DRAW : TEXTOUT);
        label("a list view's item", window_ink(lv, 0, ir.top, 199, ir.bottom), v6 ? DRAW : TEXTOUT);
        label("a list view's subitem", window_ink(lv, sr.left + 1, sr.top, sr.right, sr.bottom), v6 ? DRAW : TEXTOUT);
        width("LVM_GETSTRINGWIDTHW", (int)SendMessageW(lv, LVM_GETSTRINGWIDTHW, 0, (LPARAM)KERNED), (int)SendMessageW(lv, LVM_GETSTRINGWIDTHW, 0, (LPARAM)PLAIN), TEXTOUT);
        int fitted[2], with_header[2], list_label[2], small_label[2];
        for (int k = 0; k < 2; k++) {
            RECT lr = {0};
            SendMessageW(lvs[k], LVM_SETCOLUMNWIDTH, 0, LVSCW_AUTOSIZE);
            fitted[k] = (int)SendMessageW(lvs[k], LVM_GETCOLUMNWIDTH, 0, 0);
            SendMessageW(lvs[k], LVM_SETCOLUMNWIDTH, 0, LVSCW_AUTOSIZE_USEHEADER);
            with_header[k] = (int)SendMessageW(lvs[k], LVM_GETCOLUMNWIDTH, 0, 0);
            lr.left = LVIR_LABEL;
            SendMessageW(icons[k], LVM_GETITEMRECT, 0, (LPARAM)&lr);
            list_label[k] = lr.right - lr.left;
            lr.left = LVIR_LABEL;
            SendMessageW(smalls[k], LVM_GETITEMRECT, 0, (LPARAM)&lr);
            small_label[k] = lr.right - lr.left;
        }
        width("a column fitted to its items (LVSCW_AUTOSIZE)", fitted[0], fitted[1], TEXTOUT);
        padding("a column fitted to its items (LVSCW_AUTOSIZE)", fitted[1], 8);
        padding("a list-mode item's label (LVIR_LABEL)", list_label[1], 12);
        padding("a small-icon item's label (LVIR_LABEL)", small_label[1], 4);
        width("a column fitted to its header (LVSCW_AUTOSIZE_USEHEADER)", with_header[0], with_header[1], 0);
        width("a list-mode item's label (LVIR_LABEL)", list_label[0], list_label[1], DRAW);
        width("a small-icon item's label (LVIR_LABEL)", small_label[0], small_label[1], DRAW);
        /* (Version 5 cuts the list-mode label short: 122 pixels of it.) */
        label("a list-mode item", window_ink(icons[0], 0, 0, 0, 0), v6 ? DRAW : 0);
        label("a small-icon item", window_ink(smalls[0], 0, 0, 0, 0), DRAW);
    }
    {
        RECT a, b;
        *(HTREEITEM *)&a = tk;
        *(HTREEITEM *)&b = tp;
        int wa = rect_width(tree, TVM_GETITEMRECT, TRUE, &a), wb = rect_width(tree, TVM_GETITEMRECT, TRUE, &b);
        label("a tree item", window_ink(tree, 0, a.top, 0, a.bottom), TEXTOUT);
        width("a tree item's text rectangle", wa, wb, TEXTOUT);
    }
    {
        RECT a = {0}, b = {0};
        SendMessageW(bar, TB_GETITEMRECT, 0, (LPARAM)&a);
        SendMessageW(bar, TB_GETITEMRECT, 1, (LPARAM)&b);
        label("a toolbar button's text", window_ink(bar, a.left + 2, a.top + 2, a.right - 2, a.bottom - 2), DRAW);
        width("a toolbar button's width", a.right - a.left, b.right - b.left, DRAW);
        /* (#886) A TBSTYLE_LIST button without an image (I_IMAGENONE). */
        padding("a list toolbar's button without an image", b.right - b.left, 11);
    }
    {
        RECT a = {0}, b = {0};
        int ink;
        GetWindowRect(tip, &a);
        UpdateWindow(tip);
        ink = IsWindowVisible(tip) ? window_ink(tip, 2, 2, -2, -2) : 0;
        tool.lpszText = (WCHAR *)PLAIN;
        SendMessageW(tip, TTM_UPDATETIPTEXTW, 0, (LPARAM)&tool);
        spin(300);
        GetWindowRect(tip, &b);
        printf("a tool tip: visible %d\n", IsWindowVisible(tip));
        /* (#885) In the font WM_SETFONT gave it. */
        label("a tool tip's text", ink, v6 ? DRAW : TEXTOUT);
        width("a tool tip's width", a.right - a.left, b.right - b.left, v6 ? DRAW : TEXTOUT);
        padding("a tool tip", b.right - b.left, v6 ? 13 : 6);
        {
            RECT m = {0}, adj = {100, 100, 200, 120};
            DWORD bubble = (DWORD)SendMessageW(tip, TTM_GETBUBBLESIZE, 0, (LPARAM)&tool);
            SendMessageW(tip, TTM_GETMARGIN, 0, (LPARAM)&m);
            SendMessageW(tip, TTM_ADJUSTRECT, TRUE, (LPARAM)&adj);
            printf("a tool tip: %ld high, TTM_GETBUBBLESIZE %d x %d, TTM_GETMARGIN %ld %ld %ld %ld, TTM_ADJUSTRECT of (100,100)-(200,120) (%ld,%ld)-(%ld,%ld)\n", b.bottom - b.top, (int)LOWORD(bubble), (int)HIWORD(bubble), m.left,
                   m.top, m.right, m.bottom, adj.left, adj.top, adj.right, adj.bottom);
            equal("a tool tip's height, a line and 4 (5 in version 6)", b.bottom - b.top, line_of(font) + (v6 ? 5 : 4));
            check(adj.left == (v6 ? 94 : 97) && adj.top == 98 && adj.right == (v6 ? 205 : 202) && adj.bottom == 121, "TTM_ADJUSTRECT of (100,100)-(200,120)");
        }
        SendMessageW(tip, TTM_TRACKACTIVATE, FALSE, (LPARAM)&tool);
    }
    if (v6) {
        /* (#887) */
        SIZE a = {0, 0}, b = {0, 0};
        SendMessageW(push, BCM_GETIDEALSIZE, 0, (LPARAM)&a);
        SetWindowTextW(push, PLAIN);
        SendMessageW(push, BCM_GETIDEALSIZE, 0, (LPARAM)&b);
        width("a push button's ideal size (BCM_GETIDEALSIZE)", a.cx, b.cx, DRAW);
        padding("a push button's ideal size (BCM_GETIDEALSIZE)", b.cx, 8);
        SendMessageW(checkbox, BCM_GETIDEALSIZE, 0, (LPARAM)&a);
        SetWindowTextW(checkbox, PLAIN);
        SendMessageW(checkbox, BCM_GETIDEALSIZE, 0, (LPARAM)&b);
        width("a check box's ideal size (BCM_GETIDEALSIZE)", a.cx, b.cx, DRAW);
        padding("a check box's ideal size (BCM_GETIDEALSIZE)", b.cx, 20);
    }
    probes(status, v6);
    (void)c;
    (void)rc;
}

/* The menu bar: its items' widths in the menu font. */
static void menu_bar(void) {
    NONCLIENTMETRICSW ncm;
    memset(&ncm, 0, sizeof ncm);
    ncm.cbSize = sizeof ncm;
    if (!SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0)) {
        printf("the menu bar: no SPI_GETNONCLIENTMETRICS\n");
        return;
    }
    static const WCHAR kerned_menu[] = L"AVAVAVAVAVAV To To To To", plain_menu[] = L"nnnnnnnnnnnn mm mm mm mm";
    HFONT menu_font = CreateFontIndirectW(&ncm.lfMenuFont);
    TEXT k = measure(menu_font, kerned_menu), p = measure(menu_font, plain_menu);
    HMENU menu = CreateMenu();
    AppendMenuW(menu, MF_STRING, 1, kerned_menu);
    AppendMenuW(menu, MF_STRING, 2, plain_menu);
    SetMenu(top, menu);
    DrawMenuBar(top);
    spin(300);
    RECT a = {0}, b = {0};
    GetMenuItemRect(top, menu, 0, &a);
    GetMenuItemRect(top, menu, 1, &b);
    printf("the menu font: \"%ls\" height %ld weight %ld\n", ncm.lfMenuFont.lfFaceName, ncm.lfMenuFont.lfHeight, ncm.lfMenuFont.lfWeight);
    width_in("a menu bar item's width", a.right - a.left, b.right - b.left, k, p, 0);
    /* A popup's width, by its items' rectangles once it is open: not
     * taken here (a popup needs the mouse or the keyboard). */
    DeleteObject(menu_font);
}

/* A message box's text control: its width in its own font. */
static int box_width[2], box_calc[2], box_extent[2], box_at;
static const WCHAR *const box_text[2] = {L"AVAVAVAVAVAV To To To To", L"nnnnnnnnnnnn mm mm mm mm"};

static int box_seen;

static void CALLBACK box_timer(HWND hwnd, UINT msg, UINT_PTR id, DWORD time) {
    (void)hwnd;
    (void)msg;
    (void)id;
    (void)time;
    HWND box = FindWindowW(0, L"LabelsBox");
    if (!box)
        return;
    if (box_seen++) {
        /* Still there a tick later: close it the other ways. */
        PostMessageW(box, box_seen & 1 ? WM_COMMAND : WM_CLOSE, IDCANCEL, 0);
        return;
    }
    HWND text = GetDlgItem(box, 0xFFFF);
    if (text) {
        RECT r;
        HFONT f = (HFONT)SendMessageW(text, WM_GETFONT, 0, 0);
        TEXT t = measure(f ? f : (HFONT)GetStockObject(SYSTEM_FONT), box_text[box_at]);
        GetClientRect(text, &r);
        box_width[box_at] = r.right;
        box_calc[box_at] = t.calc;
        box_extent[box_at] = t.extent;
        LOGFONTW lf;
        memset(&lf, 0, sizeof lf);
        if (f)
            GetObjectW(f, sizeof lf, &lf);
        printf("a message box's text: \"%ls\" height %ld, %ld wide\n", lf.lfFaceName, lf.lfHeight, r.right);
    }
    PostMessageW(box, WM_COMMAND, IDOK, 0);
}

static void message_box(void) {
    for (box_at = 0; box_at < 2; box_at++) {
        box_seen = 0;
        UINT_PTR id = SetTimer(0, 0, 300, box_timer);
        MessageBoxW(0, box_text[box_at], L"LabelsBox", MB_OK);
        KillTimer(0, id);
    }
    TEXT k = {box_calc[0], box_extent[0], 0, 0}, p = {box_calc[1], box_extent[1], 0, 0};
    if (box_width[0] && box_width[1])
        width_in("a message box's text control", box_width[0], box_width[1], k, p, DRAW);
    else
        printf("a message box's text control: not seen\n");
}

/* The task dialog (#887; comctl32 version 6): what its two calls return
 * for the button pressed, the radio button chosen and the verification
 * box, and what its callback is told. Driven by its own messages
 * (TDM_CLICK_BUTTON and the like) from a timer. */
typedef HRESULT(WINAPI *TASKDIALOG)(HWND, HINSTANCE, PCWSTR, PCWSTR, PCWSTR, TASKDIALOG_COMMON_BUTTON_FLAGS, PCWSTR, int *);
typedef HRESULT(WINAPI *TASKDIALOGINDIRECT)(const TASKDIALOGCONFIG *, int *, int *, BOOL *);

static int task_step, task_ticks, task_refused;
static char task_seen[400];

static BOOL CALLBACK task_child(HWND hwnd, LPARAM lp) {
    WCHAR cls[64], text[64];
    RECT r;
    (void)lp;
    GetClassNameW(hwnd, cls, 64);
    GetWindowTextW(hwnd, text, 64);
    GetWindowRect(hwnd, &r);
    printf("  a child: class \"%ls\", id %d, text \"%ls\", %ld x %ld, style %08lx\n", cls, GetDlgCtrlID(hwnd), text, r.right - r.left, r.bottom - r.top, (long)GetWindowLongW(hwnd, GWL_STYLE));
    return TRUE;
}

static void CALLBACK task_timer(HWND hwnd, UINT msg, UINT_PTR id, DWORD time) {
    (void)hwnd;
    (void)msg;
    (void)id;
    (void)time;
    HWND box = FindWindowW(0, L"LabelsTask");
    if (!box)
        return;
    if (task_ticks++ == 0) {
        WCHAR cls[64];
        RECT r;
        GetClassNameW(box, cls, 64);
        GetWindowRect(box, &r);
        printf("task dialog %d: class \"%ls\", %ld x %ld, style %08lx, ex style %08lx\n", task_step, cls, r.right - r.left, r.bottom - r.top, (long)GetWindowLongW(box, GWL_STYLE), (long)GetWindowLongW(box, GWL_EXSTYLE));
        EnumChildWindows(box, task_child, 0);
    }
    if (task_ticks > 6) {
        /* Still there: end it whatever it is. */
        PostMessageW(box, TDM_CLICK_BUTTON, IDCANCEL, 0);
        PostMessageW(box, TDM_CLICK_BUTTON, IDOK, 0);
        return;
    }
    switch (task_step) {
    case 0:
        PostMessageW(box, TDM_CLICK_BUTTON, IDNO, 0);
        break;
    case 1:
        /* Closed by its title bar; then by its button. */
        PostMessageW(box, task_ticks == 1 ? WM_CLOSE : TDM_CLICK_BUTTON, task_ticks == 1 ? 0 : IDOK, 0);
        break;
    case 2:
        PostMessageW(box, WM_CLOSE, 0, 0);
        break;
    case 3:
        if (task_ticks == 1) {
            SendMessageW(box, TDM_CLICK_VERIFICATION, TRUE, FALSE);
            SendMessageW(box, TDM_CLICK_RADIO_BUTTON, 200, 0);
        }
        /* The second custom button (the callback refuses it once). */
        PostMessageW(box, TDM_CLICK_BUTTON, 101, 0);
        break;
    case 5:
        /* A button that is not there. */
        PostMessageW(box, TDM_CLICK_BUTTON, 555, 0);
        break;
    default:
        PostMessageW(box, TDM_CLICK_BUTTON, IDOK, 0);
    }
}

static HRESULT CALLBACK task_callback(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, LONG_PTR data) {
    char one[40];
    (void)hwnd;
    (void)lp;
    sprintf(one, " %u(%d)", msg, (int)wp);
    if (data == 77 && strlen(task_seen) + strlen(one) < sizeof task_seen && msg != TDN_TIMER)
        strcat(task_seen, one);
    if (msg == TDN_BUTTON_CLICKED && wp == 101 && !task_refused++)
        return S_FALSE;
    return S_OK;
}

static void task_dialog(HMODULE comctl) {
    TASKDIALOG simple = (TASKDIALOG)(void *)GetProcAddress(comctl, "TaskDialog");
    TASKDIALOGINDIRECT indirect = (TASKDIALOGINDIRECT)(void *)GetProcAddress(comctl, "TaskDialogIndirect");
    if (!simple || !indirect) {
        printf("the task dialog: not exported\n");
        return;
    }
    int button = -1, radio = -1;
    BOOL verified = -1;
    HRESULT hr;
    UINT_PTR id = SetTimer(0, 0, 300, task_timer);
    task_step = 0, task_ticks = 0;
    hr = simple(0, 0, L"LabelsTask", L"The main instruction", L"The content of the dialog.", TDCBF_YES_BUTTON | TDCBF_NO_BUTTON, TD_WARNING_ICON, &button);
    printf("TaskDialog, Yes and No, No pressed: %08lx, button %d\n", (long)hr, button);
    if (!task_ticks) {
        /* Where nobody can press a button (OTW's headless runner) the
         * dialog is not shown and answers with its defaults, as a
         * message box there: what needs no dialog is still checked. */
        TASKDIALOGCONFIG none;
        printf("the task dialog: not seen\n");
        KillTimer(0, id);
        check(hr == S_OK && button == IDYES, "a TaskDialog nobody sees answers with its default button");
        memset(&none, 0, sizeof none);
        none.cbSize = sizeof none - 4;
        button = -1;
        hr = indirect(&none, &button, 0, 0);
        check(hr == E_INVALIDARG && button == 0, "TaskDialogIndirect with a wrong cbSize is E_INVALIDARG, its button 0");
        check(indirect(0, &button, 0, 0) == E_INVALIDARG, "TaskDialogIndirect without a configuration is E_INVALIDARG");
        return;
    }
    check(hr == S_OK && button == IDNO, "TaskDialog returns the button pressed (IDNO)");
    task_step = 1, task_ticks = 0, button = -1;
    hr = simple(0, 0, L"LabelsTask", L"The main instruction", 0, 0, 0, &button);
    printf("TaskDialog, no buttons named, closed: %08lx, button %d after %d ticks\n", (long)hr, button, task_ticks);
    check(hr == S_OK && button == IDOK, "a TaskDialog with no buttons named has OK");
    task_step = 2, task_ticks = 0, button = -1;
    hr = simple(0, 0, L"LabelsTask", L"The main instruction", 0, TDCBF_OK_BUTTON | TDCBF_CANCEL_BUTTON, 0, &button);
    printf("TaskDialog, OK and Cancel, closed: %08lx, button %d after %d ticks\n", (long)hr, button, task_ticks);
    check(hr == S_OK && button == IDCANCEL && task_ticks == 1, "closing a TaskDialog with a Cancel button is IDCANCEL");

    static const TASKDIALOG_BUTTON buttons[] = {{100, L"The first"}, {101, L"The second"}}, radios[] = {{200, L"One"}, {201, L"Two"}};
    TASKDIALOGCONFIG config;
    memset(&config, 0, sizeof config);
    config.cbSize = sizeof config;
    config.pszWindowTitle = L"LabelsTask";
    config.pszMainInstruction = L"The main instruction";
    config.pszContent = L"The content of the dialog.";
    config.pszMainIcon = TD_INFORMATION_ICON;
    config.cButtons = 2;
    config.pButtons = buttons;
    config.nDefaultButton = 101;
    config.cRadioButtons = 2;
    config.pRadioButtons = radios;
    config.nDefaultRadioButton = 201;
    config.pszVerificationText = L"Do not ask again";
    config.pfCallback = task_callback;
    config.lpCallbackData = 77;
    task_step = 3, task_ticks = 0, button = -1;
    hr = indirect(&config, &button, &radio, &verified);
    printf("TaskDialogIndirect, two buttons, two radio buttons and a verification box: %08lx, button %d, radio %d, verified %d after %d ticks; the callback saw%s\n", (long)hr, button, radio, verified, task_ticks,
           task_seen);
    check(hr == S_OK && button == 101 && radio == 200 && verified == TRUE, "TaskDialogIndirect returns the button, the radio button and the verification box");
    check(task_ticks == 2, "a callback's S_FALSE to TDN_BUTTON_CLICKED keeps the dialog open");
    /* (Windows tells of the radio button TDM_CLICK_RADIO_BUTTON presses
     * twice, and of the default one as the dialog is made.) */
    check(!strcmp(task_seen, " 7(0) 0(0) 6(201) 8(1) 6(200) 6(200) 2(101) 2(101) 5(0)"), "the callback's notifications in Windows' order");
    check(strstr(task_seen, " 0(0)") != 0, "the callback is told TDN_CREATED");
    check(strstr(task_seen, " 8(1)") != 0 && strstr(task_seen, " 6(200)") != 0 && strstr(task_seen, " 2(101)") != 0, "the callback is told of the verification box, the radio button and the button");
    {
        size_t n = strlen(task_seen);
        check(n >= 5 && !strcmp(task_seen + n - 5, " 5(0)"), "the callback's last word is TDN_DESTROYED");
    }
    /* Without the results asked for; the default radio button. */
    config.pfCallback = 0;
    task_step = 4, task_ticks = 0, radio = -1, verified = -1;
    config.dwFlags = TDF_VERIFICATION_FLAG_CHECKED;
    config.dwCommonButtons = TDCBF_OK_BUTTON;
    hr = indirect(&config, 0, &radio, &verified);
    printf("TaskDialogIndirect, nothing pressed but OK: %08lx, radio %d, verified %d\n", (long)hr, radio, verified);
    check(hr == S_OK && radio == 201 && verified == TRUE, "the default radio button and TDF_VERIFICATION_FLAG_CHECKED are what an untouched dialog returns");
    config.cbSize = sizeof config - 4;
    button = -1;
    hr = indirect(&config, &button, 0, 0);
    printf("TaskDialogIndirect, a wrong cbSize: %08lx, button %d\n", (long)hr, button);
    check(hr == E_INVALIDARG && button == 0, "TaskDialogIndirect with a wrong cbSize is E_INVALIDARG, its button 0");
    hr = indirect(0, &button, 0, 0);
    check(hr == E_INVALIDARG, "TaskDialogIndirect without a configuration is E_INVALIDARG");
    task_step = 5, task_ticks = 0, button = -1;
    hr = simple(0, 0, L"LabelsTask", L"The main instruction", 0, TDCBF_OK_BUTTON, 0, &button);
    printf("TaskDialog, TDM_CLICK_BUTTON of an id no button has: %08lx, button %d after %d ticks\n", (long)hr, button, task_ticks);
    check(hr == S_OK && button == 555 && task_ticks == 1, "TDM_CLICK_BUTTON of an id no button has ends the dialog with that id");
    KillTimer(0, id);
}

/* A guest that hangs says where: the output is unbuffered and this ends it. */
static DWORD WINAPI watchdog(void *arg) {
    (void)arg;
    Sleep(90000);
    printf("FAIL: the guest did not finish in 90 s\n");
    ExitProcess(99);
    return 0;
}

int main(int argc, char **argv) {
    const char *parts = argc > 1 ? argv[1] : "cmbt";
    setvbuf(stdout, NULL, _IONBF, 0);
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    WCHAR path[MAX_PATH];
    inst = GetModuleHandleW(0);
    GetModuleFileNameW(0, path, MAX_PATH);
    WCHAR *slash = wcsrchr(path, L'\\');
    wcscpy(slash ? slash + 1 : path, L"DejaVuSans.ttf");
    int added = AddFontResourceExW(path, FR_PRIVATE, 0);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_BAR_CLASSES | ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES | ICC_TAB_CLASSES | ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&icc);
    HMODULE comctl = GetModuleHandleW(L"comctl32.dll");
    /* LABELS6.EXE is built with -DLABELS_V6 and the manifest that asks
     * for comctl32 version 6; only that one exports TaskDialog. */
#ifdef LABELS_V6
    int v6 = 1;
#else
    int v6 = 0;
#endif
    int task = comctl && GetProcAddress(comctl, "TaskDialog") != 0, indirect = comctl && GetProcAddress(comctl, "TaskDialogIndirect") != 0;
    printf("labels: pointer size %d, fonts added %d, comctl32 version %d (TaskDialog exported: %d, TaskDialogIndirect: %d)\n", (int)sizeof(void *), added, v6 ? 6 : 5, task, indirect);
    /* (#887) Only version 6 has the task dialog. */
    check(task == v6 && indirect == v6, "comctl32 exports TaskDialog and TaskDialogIndirect in version 6 only");
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    lf.lfHeight = -16;
    lf.lfWeight = FW_NORMAL;
    lf.lfQuality = NONANTIALIASED_QUALITY;
    wcscpy(lf.lfFaceName, L"DejaVu Sans");
    font = CreateFontIndirectW(&lf);
    kerned = measure(font, KERNED);
    plain = measure(font, PLAIN);
    printf("\"AVATAR To office\": DT_CALCRECT %d, GetTextExtentPoint32W %d, DrawTextW's ink %d, TextOutW's ink %d\n", kerned.calc, kerned.extent, kerned.ink_draw, kerned.ink_out);
    printf("\"nnnnn mm nnnnnn\": DT_CALCRECT %d, GetTextExtentPoint32W %d, DrawTextW's ink %d, TextOutW's ink %d\n", plain.calc, plain.extent, plain.ink_draw, plain.ink_out);
    {
        /* TabbedTextOutW and GetTabbedTextExtentW: the list box's and the
         * menu's text call. */
        DWORD *bits;
        HBITMAP bmp;
        HDC dc = dib(600, 60, &bits, &bmp);
        int l, r, n = lstrlenW(KERNED);
        SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT);
        PatBlt(dc, 0, 0, 600, 60, WHITENESS);
        LONG out = TabbedTextOutW(dc, 10, 10, KERNED, n, 0, 0, 0);
        GdiFlush();
        int ink = ink_of(bits, 600, 0, 0, 600, 60, &l, &r);
        DWORD ext = GetTabbedTextExtentW(dc, KERNED, n, 0, 0);
        printf("TabbedTextOutW: ink %d, returned width %d; GetTabbedTextExtentW %d\n", ink, (int)LOWORD(out), (int)LOWORD(ext));
        check(ink == kerned.ink_draw && (int)LOWORD(out) == kerned.calc, "TabbedTextOutW draws DrawTextW's line and returns its width");
        check((int)LOWORD(ext) == kerned.calc, "GetTabbedTextExtentW is DT_CALCRECT's width");
        DeleteDC(dc);
        DeleteObject(bmp);
    }
    check(kerned.calc < kerned.extent, "DrawTextW kerns the text (DT_CALCRECT narrower than GetTextExtentPoint32W)");
    check(kerned.ink_draw < kerned.ink_out, "DrawTextW's ink is narrower than TextOutW's");
    check(plain.calc == plain.extent && plain.ink_draw == plain.ink_out, "the plain text is the same either way");

    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"LabelsTop";
    wc.hCursor = LoadCursorW(0, (LPCWSTR)IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"LabelsTop", L"Labels", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 20, 20, 720, 640, 0, 0, inst, 0);
    if (strchr(parts, 'c'))
        controls(v6);
    if (strchr(parts, 'm'))
        menu_bar();
    if (strchr(parts, 'b'))
        message_box();
    if (strchr(parts, 't') && v6)
        task_dialog(comctl);
    DestroyWindow(top);
    printf("%d checks, %d failed\n", checks, failures);
    fflush(stdout);
    return failures;
}
