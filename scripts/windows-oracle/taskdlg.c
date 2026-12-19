/* What Windows' task dialog and comctl32 version 6's button do, for
 * #906, #907 and #908:
 *
 *   cl /nologo /W3 taskdlg.c comctl32.lib user32.lib gdi32.lib uxtheme.lib oleacc.lib ole32.lib oleaut32.lib
 *   taskdlg.exe ..\..\fonts > out\taskdlg.txt
 *
 * Part "ideal": BCM_GETIDEALSIZE of BS_MULTILINE buttons by the width
 * given, of buttons with an image, an image list, a split button and a
 * command link, in DejaVu Sans 16 (fonts/DejaVuSans.ttf).
 * Part "dialogs": task dialogs, each driven from a timer by its own
 * messages and through its accessible objects (the expander and a link
 * are no windows): the dialog's and its children's rectangles, styles
 * and fonts, the accessible objects' places, where the ink is, what the
 * callback is told and what the messages answer. */
#define COBJMACROS
#define UNICODE
#define _UNICODE
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <commctrl.h>
#include <oleacc.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <uxtheme.h>

#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static HINSTANCE inst;
static HWND top;
static HFONT font;

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(hwnd, msg, wp, lp);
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

/* A text's width in a font: one line, as DT_CALCRECT has it. */
static int text_width(HFONT f, const WCHAR *s) {
    HDC dc = GetDC(0);
    HGDIOBJ old = SelectObject(dc, f);
    RECT rc = {0, 0, 0, 0};
    DrawTextW(dc, s, -1, &rc, DT_CALCRECT | DT_SINGLELINE);
    SelectObject(dc, old);
    ReleaseDC(0, dc);
    return rc.right;
}

static void font_line(const char *what, HFONT f) {
    LOGFONTW lf;
    TEXTMETRICW tm;
    HDC dc = GetDC(0);
    HGDIOBJ old = SelectObject(dc, f ? f : GetStockObject(SYSTEM_FONT));
    memset(&lf, 0, sizeof lf);
    GetObjectW(f, sizeof lf, &lf);
    GetTextMetricsW(dc, &tm);
    SelectObject(dc, old);
    ReleaseDC(0, dc);
    printf("%s: font \"%ls\" height %ld weight %ld; line %ld, ascent %ld, average width %ld\n", what, lf.lfFaceName, lf.lfHeight, lf.lfWeight, tm.tmHeight, tm.tmAscent, tm.tmAveCharWidth);
}

/* ---- BCM_GETIDEALSIZE ---- */

static SIZE ideal(HWND b, int cx, int cy, LRESULT *r) {
    SIZE s;
    s.cx = cx, s.cy = cy;
    LRESULT got = SendMessageW(b, BCM_GETIDEALSIZE, 0, (LPARAM)&s);
    if (r)
        *r = got;
    return s;
}

static void ideal_sizes(void) {
    static const struct { const char *name; DWORD style; } kinds[] = {
        {"push", BS_PUSHBUTTON}, {"default push", BS_DEFPUSHBUTTON}, {"check box", BS_AUTOCHECKBOX}, {"radio", BS_AUTORADIOBUTTON}, {"push-like check", BS_AUTOCHECKBOX | BS_PUSHLIKE}};
    static const WCHAR *const labels[] = {L"nnnnn mm nnnnnn", L"nn", L"nnnnn mm nnnnnn nnnnn mm nnnnnn nnnnn", L"one\ntwo", L"nnnnnnnnnnnnnnnnnnnnnnnn", L"&nnnnn mm"};
    static const int widths[] = {0, -1, 1, 8, 9, 20, 40, 50, 56, 57, 58, 60, 70, 80, 100, 107, 108, 109, 110, 120, 150, 157, 158, 159, 160, 170, 171, 172, 200, 400};
    static const WCHAR *const words[] = {L"n", L"nn", L"nnnnn", L"mm", L"nnnnnn", L" ", L"nnnnn mm", L"mm nnnnnn", L"nnnnn mm nnnnnn", L"one", L"two", L"nnnnnnnnnnnnnnnnnnnnnnnn", L"0", L"nnnnnn nnnnn", L"Title", L"A note under it"};
    font_line("ideal", font);
    for (unsigned i = 0; i < sizeof words / sizeof words[0]; i++)
        printf("ideal: \"%ls\" is %d wide\n", words[i], text_width(font, words[i]));
    for (unsigned k = 0; k < sizeof kinds / sizeof kinds[0]; k++) {
        for (unsigned l = 0; l < sizeof labels / sizeof labels[0]; l++) {
            for (int multi = 0; multi < 2; multi++) {
                /* (Without BS_MULTILINE: the first label and the one with a line feed.) */
                if (!multi && l != 0 && l != 3)
                    continue;
                HWND b = CreateWindowExW(0, L"BUTTON", labels[l], WS_CHILD | kinds[k].style | (multi ? BS_MULTILINE : 0), 0, 0, 50, 20, top, 0, inst, 0);
                SendMessageW(b, WM_SETFONT, (WPARAM)font, TRUE);
                printf("ideal %s%s \"%ls\":", kinds[k].name, multi ? " multiline" : "", l == 3 ? L"one\\ntwo" : labels[l]);
                for (unsigned w = 0; w < sizeof widths / sizeof widths[0]; w++) {
                    SIZE s = ideal(b, widths[w], 0, 0);
                    printf(" %d:%ldx%ld", widths[w], s.cx, s.cy);
                }
                {
                    /* Whether the height given, or the button's own size, matters. */
                    SIZE a = ideal(b, 60, 500, 0), z = ideal(b, 0, 500, 0);
                    SetWindowPos(b, 0, 0, 0, 300, 90, SWP_NOMOVE | SWP_NOZORDER);
                    SIZE c = ideal(b, 0, 0, 0), d = ideal(b, 60, 0, 0);
                    printf("; cy 500 given: 60:%ldx%ld 0:%ldx%ld; the button 300 x 90: 0:%ldx%ld 60:%ldx%ld\n", a.cx, a.cy, z.cx, z.cy, c.cx, c.cy, d.cx, d.cy);
                }
                DestroyWindow(b);
            }
        }
    }
    /* A button with an image. */
    {
        HICON icon16 = (HICON)LoadImageW(0, (LPCWSTR)IDI_APPLICATION, IMAGE_ICON, 16, 16, LR_SHARED), icon32 = (HICON)LoadImageW(0, (LPCWSTR)IDI_APPLICATION, IMAGE_ICON, 32, 32, LR_SHARED);
        HDC screen = GetDC(0);
        HBITMAP bmp = CreateCompatibleBitmap(screen, 24, 18);
        ReleaseDC(0, screen);
        static const struct { const char *name; DWORD style; int image; } cases[] = {
            {"push, BM_SETIMAGE icon 16", BS_PUSHBUTTON, 1},         {"push, BM_SETIMAGE icon 32", BS_PUSHBUTTON, 2},         {"push, BM_SETIMAGE bitmap 24 x 18", BS_PUSHBUTTON, 3},
            {"push BS_ICON, icon 16", BS_PUSHBUTTON | BS_ICON, 1},   {"push BS_ICON, icon 32", BS_PUSHBUTTON | BS_ICON, 2},   {"push BS_BITMAP, bitmap 24 x 18", BS_PUSHBUTTON | BS_BITMAP, 3},
            {"push BS_ICON, no image", BS_PUSHBUTTON | BS_ICON, 0},  {"check box, BM_SETIMAGE icon 16", BS_AUTOCHECKBOX, 1},  {"check box BS_ICON, icon 16", BS_AUTOCHECKBOX | BS_ICON, 1},
            {"check box BS_BITMAP, bitmap 24 x 18", BS_AUTOCHECKBOX | BS_BITMAP, 3}};
        for (unsigned c = 0; c < sizeof cases / sizeof cases[0]; c++) {
            for (int labelled = 0; labelled < 2; labelled++) {
                HWND b = CreateWindowExW(0, L"BUTTON", labelled ? L"nnnnn mm nnnnnn" : L"", WS_CHILD | cases[c].style, 0, 0, 50, 20, top, 0, inst, 0);
                SendMessageW(b, WM_SETFONT, (WPARAM)font, TRUE);
                if (cases[c].image == 1 || cases[c].image == 2)
                    SendMessageW(b, BM_SETIMAGE, IMAGE_ICON, (LPARAM)(cases[c].image == 1 ? icon16 : icon32));
                if (cases[c].image == 3)
                    SendMessageW(b, BM_SETIMAGE, IMAGE_BITMAP, (LPARAM)bmp);
                LRESULT r;
                SIZE s = ideal(b, 0, 0, &r), g = ideal(b, 60, 0, 0);
                printf("ideal image: %s, %s: returned %d, %ldx%ld; given cx 60: %ldx%ld\n", cases[c].name, labelled ? "with a label 150 wide" : "no label", (int)r, s.cx, s.cy, g.cx, g.cy);
                DestroyWindow(b);
            }
        }
        /* An image list: its size, its margins and where it is. */
        static const struct { int w, h; RECT margin; UINT align; } lists[] = {
            {16, 16, {0, 0, 0, 0}, BUTTON_IMAGELIST_ALIGN_LEFT},   {16, 16, {1, 2, 3, 4}, BUTTON_IMAGELIST_ALIGN_LEFT},  {16, 16, {1, 2, 3, 4}, BUTTON_IMAGELIST_ALIGN_RIGHT},
            {16, 16, {1, 2, 3, 4}, BUTTON_IMAGELIST_ALIGN_TOP},    {16, 16, {1, 2, 3, 4}, BUTTON_IMAGELIST_ALIGN_BOTTOM}, {16, 16, {1, 2, 3, 4}, BUTTON_IMAGELIST_ALIGN_CENTER},
            {32, 40, {0, 0, 0, 0}, BUTTON_IMAGELIST_ALIGN_LEFT},   {32, 40, {0, 0, 0, 0}, BUTTON_IMAGELIST_ALIGN_TOP},   {32, 40, {5, 5, 5, 5}, BUTTON_IMAGELIST_ALIGN_CENTER}};
        for (unsigned c = 0; c < sizeof lists / sizeof lists[0]; c++) {
            for (int kind = 0; kind < 2; kind++) {
                for (int labelled = 0; labelled < 2; labelled++) {
                    HIMAGELIST il = ImageList_Create(lists[c].w, lists[c].h, ILC_COLOR32, 1, 1);
                    ImageList_ReplaceIcon(il, -1, icon16);
                    HWND b = CreateWindowExW(0, L"BUTTON", labelled ? L"nnnnn mm nnnnnn" : L"", WS_CHILD | (kind ? BS_AUTOCHECKBOX : BS_PUSHBUTTON), 0, 0, 50, 20, top, 0, inst, 0);
                    SendMessageW(b, WM_SETFONT, (WPARAM)font, TRUE);
                    BUTTON_IMAGELIST bil;
                    bil.himl = il, bil.margin = lists[c].margin, bil.uAlign = lists[c].align;
                    LRESULT set = SendMessageW(b, BCM_SETIMAGELIST, 0, (LPARAM)&bil), r;
                    SIZE s = ideal(b, 0, 0, &r), g = ideal(b, 60, 0, 0);
                    printf("ideal image list: %s, images %d x %d, margins %ld %ld %ld %ld, align %u, %s: set %d, returned %d, %ldx%ld; given cx 60: %ldx%ld\n", kind ? "check box" : "push", lists[c].w, lists[c].h,
                           lists[c].margin.left, lists[c].margin.top, lists[c].margin.right, lists[c].margin.bottom, lists[c].align, labelled ? "with a label 150 wide" : "no label", (int)set, (int)r, s.cx, s.cy, g.cx, g.cy);
                    DestroyWindow(b);
                    ImageList_Destroy(il);
                }
            }
        }
        DeleteObject(bmp);
    }
    /* A split button and a command link. */
    {
        static const struct { const char *name; DWORD style; } kinds2[] = {{"split", BS_SPLITBUTTON}, {"default split", BS_DEFSPLITBUTTON}, {"command link", BS_COMMANDLINK}, {"default command link", BS_DEFCOMMANDLINK}};
        static const WCHAR *const labels2[] = {L"nnnnn mm nnnnnn", L"nn", L"", L"Title"};
        static const int given[] = {0, 60, 100, 200, 400};
        for (unsigned k = 0; k < sizeof kinds2 / sizeof kinds2[0]; k++) {
            for (unsigned l = 0; l < sizeof labels2 / sizeof labels2[0]; l++) {
                for (int note = 0; note < (k >= 2 ? 3 : 1); note++) {
                    HWND b = CreateWindowExW(0, L"BUTTON", labels2[l], WS_CHILD | kinds2[k].style, 0, 0, 50, 20, top, 0, inst, 0);
                    SendMessageW(b, WM_SETFONT, (WPARAM)font, TRUE);
                    if (note)
                        SendMessageW(b, BCM_SETNOTE, 0, (LPARAM)(note == 1 ? L"A note under it" : L"nnnnn mm nnnnnn nnnnn mm nnnnnn nnnnn"));
                    printf("ideal %s \"%ls\"%s:", kinds2[k].name, labels2[l], note == 1 ? " with a note 103 wide in the same font" : note == 2 ? " with a long note" : "");
                    for (unsigned w = 0; w < sizeof given / sizeof given[0]; w++) {
                        LRESULT r;
                        SIZE s = ideal(b, given[w], 0, &r);
                        printf(" %d:%ldx%ld(%d)", given[w], s.cx, s.cy, (int)r);
                    }
                    if (k < 2) {
                        BUTTON_SPLITINFO si;
                        memset(&si, 0, sizeof si);
                        si.mask = BCSIF_SIZE | BCSIF_STYLE;
                        LRESULT got = SendMessageW(b, BCM_GETSPLITINFO, 0, (LPARAM)&si);
                        printf("; split info %d: %ld x %ld, style %u", (int)got, si.size.cx, si.size.cy, si.uSplitStyle);
                    } else {
                        DWORD len = 0;
                        LRESULT got = SendMessageW(b, BCM_GETNOTELENGTH, 0, 0);
                        printf("; note length %d", (int)got);
                        (void)len;
                    }
                    printf("\n");
                    DestroyWindow(b);
                }
            }
        }
    }
}


/* More of BCM_GETIDEALSIZE (the second round): what it answers, the
 * widths round where a multi-line button has no room for its label, a
 * height given without a width, and a second font. */
static void ideal_more(void) {
    static const struct { const char *name; DWORD style; } kinds[] = {
        {"push multiline", BS_PUSHBUTTON | BS_MULTILINE}, {"check box multiline", BS_AUTOCHECKBOX | BS_MULTILINE}, {"push-like check multiline", BS_AUTOCHECKBOX | BS_PUSHLIKE | BS_MULTILINE},
        {"split", BS_SPLITBUTTON}, {"push", BS_PUSHBUTTON}, {"check box", BS_AUTOCHECKBOX}, {"split multiline", BS_SPLITBUTTON | BS_MULTILINE}, {"3-state multiline", BS_AUTO3STATE | BS_MULTILINE},
        {"group multiline", BS_GROUPBOX | BS_MULTILINE}};
    static const struct { int cx, cy; } given[] = {{0, 0},  {0, 1},  {0, 500}, {-1, 0}, {-1, 500}, {-50, 0}, {1, 0},  {7, 0},  {8, 0},  {8, 500}, {9, 0},  {10, 0}, {19, 0}, {20, 0}, {21, 0}, {22, 0}, {23, 0},
                                                  {24, 0}, {25, 0}, {26, 0},  {27, 0}, {28, 0},   {29, 0},  {30, 0}, {32, 0}, {33, 0}, {34, 0},   {35, 0}, {36, 0}, {40, 0}, {41, 0}, {60, 0}, {100, 0}, {200, 0}};
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    lf.lfHeight = -24;
    wcscpy(lf.lfFaceName, L"DejaVu Sans");
    HFONT big = CreateFontIndirectW(&lf);
    font_line("ideal more, the second font", big);
    printf("ideal more: in the second font \"nnnnn mm nnnnnn\" is %d wide, \"n\" %d, \"m\" %d, \" \" %d, \"0\" %d\n", text_width(big, L"nnnnn mm nnnnnn"), text_width(big, L"n"), text_width(big, L"m"), text_width(big, L" "),
           text_width(big, L"0"));
    for (unsigned k = 0; k < sizeof kinds / sizeof kinds[0]; k++) {
        for (int f = 0; f < 2; f++) {
            HWND b = CreateWindowExW(0, L"BUTTON", L"nnnnn mm nnnnnn", WS_CHILD | kinds[k].style, 0, 0, 50, 20, top, 0, inst, 0);
            SendMessageW(b, WM_SETFONT, (WPARAM)(f ? big : font), TRUE);
            printf("ideal more %s, %s:", kinds[k].name, f ? "24 pixels" : "16 pixels");
            for (unsigned g = 0; g < sizeof given / sizeof given[0]; g++) {
                LRESULT r;
                SIZE s = ideal(b, given[g].cx, given[g].cy, &r);
                printf(" %d,%d:%ldx%ld(%d)", given[g].cx, given[g].cy, s.cx, s.cy, (int)r);
            }
            printf("\n");
            DestroyWindow(b);
        }
    }
    DeleteObject(big);
    {
        NONCLIENTMETRICSW ncm;
        static const WCHAR *const texts[] = {L"Do not ask again", L"See details", L"Hide details", L"Open it", L"Shut it", L"One", L"OK", L"Cancel", L"0"};
        memset(&ncm, 0, sizeof ncm);
        ncm.cbSize = sizeof ncm;
        SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
        HFONT message = CreateFontIndirectW(&ncm.lfMessageFont);
        font_line("the message font", message);
        for (unsigned i = 0; i < sizeof texts / sizeof texts[0]; i++)
            printf("the message font: \"%ls\" is %d wide\n", texts[i], text_width(message, texts[i]));
        DeleteObject(message);
    }
}

/* ---- the task dialog ---- */

static HWND box;          /* the open dialog */
static int scenario, ticks;
static char seen[2000];
static int timer_seen, timer_reset_at;
static const TASKDIALOGCONFIG *page_two;

static void note(const char *fmt, ...) {
    char one[300];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(one, sizeof one, fmt, ap);
    va_end(ap);
    if (strlen(seen) + strlen(one) < sizeof seen)
        strcat(seen, one);
}

static void to_client(HWND of, RECT *r) {
    POINT p = {0, 0};
    ClientToScreen(of, &p);
    OffsetRect(r, -p.x, -p.y);
}

static BOOL CALLBACK child_line(HWND hwnd, LPARAM lp) {
    WCHAR cls[64], parent[64], text[80];
    RECT r;
    (void)lp;
    GetClassNameW(hwnd, cls, 64);
    GetClassNameW(GetParent(hwnd), parent, 64);
    text[0] = 0;
    GetWindowTextW(hwnd, text, 80);
    for (WCHAR *c = text; *c; c++)
        if (*c == L'\n')
            *c = L'|';
    GetWindowRect(hwnd, &r);
    to_client(box, &r);
    printf("  child \"%ls\" in \"%ls\", id %d, text \"%ls\", (%ld,%ld)-(%ld,%ld) %ld x %ld, style %08lx, ex style %08lx%s%s", cls, parent, GetDlgCtrlID(hwnd), text, r.left, r.top, r.right, r.bottom, r.right - r.left,
           r.bottom - r.top, (long)GetWindowLongW(hwnd, GWL_STYLE), (long)GetWindowLongW(hwnd, GWL_EXSTYLE), IsWindowVisible(hwnd) ? "" : ", hidden", IsWindowEnabled(hwnd) ? "" : ", disabled");
    if (!lstrcmpiW(cls, L"Button")) {
        HFONT f = (HFONT)SendMessageW(hwnd, WM_GETFONT, 0, 0);
        WCHAR full[200];
        GetWindowTextW(hwnd, full, 200);
        SIZE s = ideal(hwnd, 0, 0, 0);
        LOGFONTW lf;
        memset(&lf, 0, sizeof lf);
        GetObjectW(f, sizeof lf, &lf);
        printf("; label %d wide in \"%ls\" %ld, ideal %ldx%ld, check %d", text_width(f, full), lf.lfFaceName, lf.lfHeight, s.cx, s.cy, (int)SendMessageW(hwnd, BM_GETCHECK, 0, 0));
    }
    if (!lstrcmpiW(cls, L"msctls_progress32")) {
        PBRANGE range = {0, 0};
        SendMessageW(hwnd, PBM_GETRANGE, 0, (LPARAM)&range);
        printf("; range %d..%d, position %d, state %d", range.iLow, range.iHigh, (int)SendMessageW(hwnd, PBM_GETPOS, 0, 0), (int)SendMessageW(hwnd, PBM_GETSTATE, 0, 0));
    }
    printf("\n");
    return TRUE;
}

/* The accessible objects under `acc`: role, name, state and place (in
 * the dialog's client area). With `press` set: the first whose name is
 * that does its default action. */
static const WCHAR *press;
static int pressed;

static void acc_line(IAccessible *acc, VARIANT child, int depth) {
    VARIANT role, state;
    BSTR name = 0, action = 0;
    long l = 0, t = 0, w = 0, h = 0;
    VariantInit(&role);
    VariantInit(&state);
    IAccessible_get_accRole(acc, child, &role);
    IAccessible_get_accState(acc, child, &state);
    IAccessible_get_accName(acc, child, &name);
    IAccessible_get_accDefaultAction(acc, child, &action);
    HRESULT at = IAccessible_accLocation(acc, &l, &t, &w, &h, child);
    RECT r = {l, t, l + w, t + h};
    to_client(box, &r);
    if (!press) {
        WCHAR shown[120];
        lstrcpynW(shown, name ? name : L"", 120);
        for (WCHAR *c = shown; *c; c++)
            if (*c == L'\n' || *c == L'\r')
                *c = L'|';
        printf("  acc %*srole %ld, state %lx, \"%ls\"", depth * 2, "", role.vt == VT_I4 ? role.lVal : -1, state.vt == VT_I4 ? state.lVal : 0, shown);
        if (at == S_OK)
            printf(", (%ld,%ld)-(%ld,%ld) %ld x %ld", r.left, r.top, r.right, r.bottom, w, h);
        if (action)
            printf(", action \"%ls\"", action);
        printf("\n");
    } else if (!pressed && name && !lstrcmpW(name, press)) {
        HRESULT hr = IAccessible_accDoDefaultAction(acc, child);
        pressed = 1;
        printf("  pressed \"%ls\" (role %ld) through its accessible object: %08lx\n", press, role.vt == VT_I4 ? role.lVal : -1, (long)hr);
    }
    SysFreeString(name);
    SysFreeString(action);
}

static void acc_walk(IAccessible *acc, int depth) {
    long count = 0, got = 0;
    if (depth > 14 || FAILED(IAccessible_get_accChildCount(acc, &count)) || count <= 0 || count > 200)
        return;
    VARIANT *kids = (VARIANT *)calloc(count, sizeof(VARIANT));
    if (FAILED(AccessibleChildren(acc, 0, count, kids, &got)))
        got = 0;
    for (long i = 0; i < got; i++) {
        if (kids[i].vt == VT_DISPATCH && kids[i].pdispVal) {
            IAccessible *kid = 0;
            if (SUCCEEDED(IDispatch_QueryInterface(kids[i].pdispVal, &IID_IAccessible, (void **)&kid)) && kid) {
                VARIANT self;
                self.vt = VT_I4, self.lVal = CHILDID_SELF;
                acc_line(kid, self, depth);
                acc_walk(kid, depth + 1);
                IAccessible_Release(kid);
            }
        } else if (kids[i].vt == VT_I4) {
            acc_line(acc, kids[i], depth);
        }
        VariantClear(&kids[i]);
    }
    free(kids);
}

static void accessible(const WCHAR *to_press) {
    IAccessible *acc = 0;
    press = to_press, pressed = 0;
    if (SUCCEEDED(AccessibleObjectFromWindow(box, (DWORD)OBJID_CLIENT, &IID_IAccessible, (void **)&acc)) && acc) {
        acc_walk(acc, 0);
        IAccessible_Release(acc);
    }
    if (to_press && !pressed)
        printf("  nothing named \"%ls\" to press\n", to_press);
    press = 0;
}

/* Where the dialog's client area has ink: its panels (runs of rows by
 * the colour of their second pixel) and the bands of rows with pixels
 * far from that colour. */
static void ink(void) {
    RECT rc;
    GetClientRect(box, &rc);
    int w = rc.right, h = rc.bottom;
    if (w <= 0 || h <= 0)
        return;
    DWORD *bits;
    HBITMAP bmp;
    HDC dc = dib(w, h, &bits, &bmp);
    BOOL ok = PrintWindow(box, dc, PW_CLIENTONLY | 2 /* PW_RENDERFULLCONTENT */);
    GdiFlush();
    printf("  ink (PrintWindow %d): panels", ok);
    for (int y = 0, from = 0; y <= h; y++) {
        if (y == h || (bits[y * w + 1] & 0xFFFFFF) != (bits[from * w + 1] & 0xFFFFFF)) {
            printf(" %d-%d:%06lx", from, y, (unsigned long)(bits[from * w + 1] & 0xFFFFFF));
            from = y;
        }
    }
    printf("\n");
    int from = -1, left = w, right = 0;
    for (int y = 0; y <= h; y++) {
        int l = w, r = -1;
        if (y < h) {
            DWORD back = bits[y * w + 1];
            for (int x = 0; x < w; x++) {
                DWORD c = bits[y * w + x];
                int d = abs((int)(c & 0xFF) - (int)(back & 0xFF)) + abs((int)(c >> 8 & 0xFF) - (int)(back >> 8 & 0xFF)) + abs((int)(c >> 16 & 0xFF) - (int)(back >> 16 & 0xFF));
                if (d > 120) {
                    if (x < l)
                        l = x;
                    r = x;
                }
            }
        }
        if (r >= 0) {
            if (from < 0)
                from = y, left = w, right = 0;
            if (l < left)
                left = l;
            if (r > right)
                right = r;
        } else if (from >= 0) {
            printf("  ink rows %d-%d, columns %d-%d\n", from, y, left, right + 1);
            from = -1;
        }
    }
    DeleteDC(dc);
    DeleteObject(bmp);
}

static int brief;

static void dump(const char *when) {
    RECT w, c, work, owner = {0, 0, 0, 0};
    WCHAR cls[64], title[80];
    GetWindowRect(box, &w);
    GetClientRect(box, &c);
    GetClassNameW(box, cls, 64);
    GetWindowTextW(box, title, 80);
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    HWND own = GetWindow(box, GW_OWNER);
    if (own)
        GetWindowRect(own, &owner);
    printf(" %s: class \"%ls\", title \"%ls\", window %ld x %ld at (%ld,%ld), client %ld x %ld, style %08lx, ex style %08lx; work area (%ld,%ld)-(%ld,%ld), owner (%ld,%ld)-(%ld,%ld); focus in ", when, cls, title,
           w.right - w.left, w.bottom - w.top, w.left, w.top, c.right, c.bottom, (long)GetWindowLongW(box, GWL_STYLE), (long)GetWindowLongW(box, GWL_EXSTYLE), work.left, work.top, work.right, work.bottom, owner.left, owner.top,
           owner.right, owner.bottom);
    {
        HWND f = GetFocus();
        WCHAR fc[64] = L"", ft[64] = L"";
        if (f) {
            GetClassNameW(f, fc, 64);
            GetWindowTextW(f, ft, 64);
        }
        printf("\"%ls\" \"%ls\"\n", fc, ft);
    }
    EnumChildWindows(box, child_line, 0);
    if (!brief) {
        accessible(0);
        ink();
    }
}

static HRESULT CALLBACK callback(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, LONG_PTR data) {
    (void)data;
    if (msg == TDN_TIMER) {
        if (timer_seen < 14)
            note(" T(%d)", (int)wp);
        timer_seen++;
        if (timer_reset_at && timer_seen == timer_reset_at)
            return S_FALSE;
        return S_OK;
    }
    if (msg == TDN_HYPERLINK_CLICKED)
        note(" 3(\"%ls\")", (const WCHAR *)lp);
    else
        note(" %u(%d)", msg, (int)wp);
    if (msg == TDN_CREATED || msg == TDN_DIALOG_CONSTRUCTED || msg == TDN_NAVIGATED)
        box = hwnd;
    if (msg == TDN_DESTROYED)
        box = 0;
    return S_OK;
}

static HWND child_of_class(const WCHAR *cls) {
    HWND found = 0, at = 0;
    /* (Any depth.) */
    HWND stack[64];
    int n = 0;
    stack[n++] = box;
    while (n && !found) {
        HWND parent = stack[--n];
        for (at = GetWindow(parent, GW_CHILD); at; at = GetWindow(at, GW_HWNDNEXT)) {
            WCHAR c[64];
            GetClassNameW(at, c, 64);
            if (!lstrcmpiW(c, cls)) {
                found = at;
                break;
            }
            if (n < 64)
                stack[n++] = at;
        }
    }
    return found;
}

enum {
    S_PLAIN, S_CONTENT, S_LONG, S_ICON, S_ICON_LONG, S_BUTTONS, S_COMMON, S_RADIOS, S_RADIOS_OK, S_VERIFY, S_FOOTER, S_FOOTER_ICON, S_WIDE, S_SIZE_TO_CONTENT, S_EXPAND, S_EXPAND_FOOTER, S_EXPANDED,
    S_EXPAND_TEXTS, S_EXPAND_VERIFY, S_PROGRESS, S_MARQUEE, S_LINKS, S_TIMER, S_COMMAND_LINKS, S_COMMAND_LINKS_NO_ICON, S_COMMAND_LINKS_COMMON, S_NAVIGATE, S_RTL, S_MINIMIZE, S_OWNER, S_RELATIVE, S_SHIELD,
    S_HELP, S_COUNT
};

static const WCHAR LONG_TEXT[] =
    L"The content of the dialog, which goes on for a while so that it has to be put on several lines of the dialog: one, two, three, four, five, six, seven, eight, nine, ten, eleven, twelve, thirteen and more words.";
static const WCHAR EXPANDED_TEXT[] = L"The expanded information, which is shown when the button is pressed and goes on for a line or two of the dialog at least, one hopes.";

/* The second round's dialogs (100 and up); how many ticks each takes. */
static int tick_more(void) {
    switch (scenario) {
    case 110:
    case 114:
        if (ticks == 2)
            SetWindowPos(box, 0, 100, 100, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        if (ticks == 3)
            accessible(scenario == 110 ? L"Hide details" : L"See details");
        if (ticks == 4)
            dump("moved to (100,100), then the expander pressed");
        if (ticks == 5)
            accessible(scenario == 110 ? L"See details" : L"Hide details");
        if (ticks == 6)
            dump("the expander pressed again");
        return 7;
    case 111:
        if (ticks == 2) {
            SetWindowPos(box, 0, 100, 100, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            LRESULT a = SendMessageW(box, TDM_SET_ELEMENT_TEXT, TDE_CONTENT, (LPARAM)LONG_TEXT);
            printf(" TDM_SET_ELEMENT_TEXT answered %ld\n", (long)a);
        }
        if (ticks == 3) {
            dump("moved to (100,100), then TDM_SET_ELEMENT_TEXT of long content");
            LRESULT a = SendMessageW(box, TDM_UPDATE_ELEMENT_TEXT, TDE_CONTENT, (LPARAM)L"Short again."), b = SendMessageW(box, TDM_SET_ELEMENT_TEXT, TDE_MAIN_INSTRUCTION, (LPARAM)L"Another main instruction"),
                    c = SendMessageW(box, TDM_SET_ELEMENT_TEXT, 7, (LPARAM)L"No such element");
            printf(" TDM_UPDATE_ELEMENT_TEXT answered %ld, TDM_SET_ELEMENT_TEXT of the main instruction %ld, of element 7 %ld\n", (long)a, (long)b, (long)c);
        }
        if (ticks == 4) {
            brief = 0;
            dump("after TDM_UPDATE_ELEMENT_TEXT of short content");
            brief = 1;
        }
        return 5;
    case 113:
        if (ticks == 2)
            accessible(L"one without a target");
        return 3;
    default:
        return 2;
    }
}

static void CALLBACK tick(HWND hwnd, UINT msg, UINT_PTR id, DWORD time) {
    (void)hwnd;
    (void)msg;
    (void)id;
    (void)time;
    if (!box)
        return;
    ticks++;
    if (ticks == 1)
        dump("opened");
    int done = 2;
    if (scenario >= 100)
        done = tick_more();
    switch (scenario) {
    case S_EXPAND:
    case S_EXPAND_FOOTER:
    case S_EXPANDED:
    case S_EXPAND_TEXTS:
    case S_EXPAND_VERIFY:
        done = 6;
        if (ticks == 2)
            accessible(scenario == S_EXPAND_TEXTS ? L"Open it" : scenario == S_EXPANDED ? L"Hide details" : L"See details");
        if (ticks == 3)
            dump("after the expander was pressed");
        if (ticks == 4)
            accessible(scenario == S_EXPAND_TEXTS ? L"Shut it" : scenario == S_EXPANDED ? L"See details" : L"Hide details");
        if (ticks == 5)
            dump("after the expander was pressed again");
        break;
    case S_PROGRESS:
        done = 5;
        if (ticks == 2) {
            LRESULT a = SendMessageW(box, TDM_SET_PROGRESS_BAR_RANGE, 0, MAKELPARAM(10, 60)), b = SendMessageW(box, TDM_SET_PROGRESS_BAR_POS, 35, 0), c = SendMessageW(box, TDM_SET_PROGRESS_BAR_POS, 20, 0);
            printf(" TDM_SET_PROGRESS_BAR_RANGE 10..60 answered %08lx, TDM_SET_PROGRESS_BAR_POS 35 %ld, then 20 %ld\n", (long)a, (long)b, (long)c);
            EnumChildWindows(box, child_line, 0);
            LRESULT d = SendMessageW(box, TDM_SET_PROGRESS_BAR_STATE, PBST_ERROR, 0), e = SendMessageW(box, TDM_SET_PROGRESS_BAR_STATE, PBST_PAUSED, 0);
            printf(" TDM_SET_PROGRESS_BAR_STATE error answered %ld, paused %ld\n", (long)d, (long)e);
            EnumChildWindows(box, child_line, 0);
        }
        if (ticks == 3) {
            LRESULT a = SendMessageW(box, TDM_SET_MARQUEE_PROGRESS_BAR, TRUE, 0), b = SendMessageW(box, TDM_SET_PROGRESS_BAR_MARQUEE, TRUE, 30);
            printf(" TDM_SET_MARQUEE_PROGRESS_BAR on answered %ld, TDM_SET_PROGRESS_BAR_MARQUEE %ld\n", (long)a, (long)b);
            EnumChildWindows(box, child_line, 0);
            a = SendMessageW(box, TDM_SET_MARQUEE_PROGRESS_BAR, FALSE, 0);
            b = SendMessageW(box, TDM_SET_PROGRESS_BAR_POS, 50, 0);
            printf(" TDM_SET_MARQUEE_PROGRESS_BAR off answered %ld, TDM_SET_PROGRESS_BAR_POS 50 %ld\n", (long)a, (long)b);
            EnumChildWindows(box, child_line, 0);
            a = SendMessageW(box, TDM_SET_PROGRESS_BAR_RANGE, 0, MAKELPARAM(0, 200));
            printf(" TDM_SET_PROGRESS_BAR_RANGE 0..200 answered %08lx\n", (long)a);
            EnumChildWindows(box, child_line, 0);
        }
        break;
    case S_MARQUEE:
        done = 4;
        if (ticks == 2) {
            LRESULT a = SendMessageW(box, TDM_SET_PROGRESS_BAR_POS, 35, 0), b = SendMessageW(box, TDM_SET_PROGRESS_BAR_MARQUEE, TRUE, 0);
            printf(" a marquee bar: TDM_SET_PROGRESS_BAR_POS 35 answered %ld, TDM_SET_PROGRESS_BAR_MARQUEE on %ld\n", (long)a, (long)b);
            EnumChildWindows(box, child_line, 0);
        }
        if (ticks == 3) {
            LRESULT a = SendMessageW(box, TDM_SET_MARQUEE_PROGRESS_BAR, FALSE, 0), b = SendMessageW(box, TDM_SET_PROGRESS_BAR_POS, 35, 0);
            printf(" TDM_SET_MARQUEE_PROGRESS_BAR off answered %ld, TDM_SET_PROGRESS_BAR_POS 35 %ld\n", (long)a, (long)b);
            EnumChildWindows(box, child_line, 0);
        }
        break;
    case S_LINKS:
        done = 6;
        if (ticks == 2)
            accessible(L"the first link");
        if (ticks == 3)
            accessible(L"a footer link");
        if (ticks == 4) {
            /* Enter in the link control, if it is a window. */
            HWND link = child_of_class(L"SysLink");
            printf(" a SysLink window: %s\n", link ? "yes" : "no");
            if (link) {
                SetFocus(link);
                SendMessageW(link, WM_KEYDOWN, VK_RETURN, 0);
                SendMessageW(link, WM_KEYUP, VK_RETURN, 0);
            }
            SendMessageW(box, TDM_SET_ELEMENT_TEXT, TDE_CONTENT, (LPARAM)L"Changed, with <a href=\"new\">a new link</a>.");
        }
        if (ticks == 5) {
            dump("after TDM_SET_ELEMENT_TEXT of the content");
            accessible(L"a new link");
        }
        break;
    case S_TIMER:
        done = 14;
        break;
    case S_NAVIGATE:
        done = 5;
        if (ticks == 2) {
            LRESULT a = SendMessageW(box, TDM_NAVIGATE_PAGE, 0, (LPARAM)page_two);
            printf(" TDM_NAVIGATE_PAGE answered %08lx; the callback so far:%s\n", (long)a, seen);
        }
        if (ticks == 3)
            dump("after TDM_NAVIGATE_PAGE");
        if (ticks == 4) {
            SendMessageW(box, TDM_CLICK_BUTTON, IDCLOSE, 0);
            return;
        }
        break;
    case S_SHIELD:
        done = 4;
        if (ticks == 2) {
            LRESULT a = SendMessageW(box, TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE, 100, TRUE), b = SendMessageW(box, TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE, IDOK, TRUE),
                    c = SendMessageW(box, TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE, 999, TRUE);
            LRESULT d = SendMessageW(box, TDM_UPDATE_ICON, TDIE_ICON_MAIN, (LPARAM)TD_ERROR_ICON), e = SendMessageW(box, TDM_UPDATE_ICON, TDIE_ICON_FOOTER, (LPARAM)TD_WARNING_ICON);
            printf(" TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE of a button of its own answered %ld, of OK %ld, of no button %ld; TDM_UPDATE_ICON main %ld, footer %ld\n", (long)a, (long)b, (long)c, (long)d, (long)e);
        }
        if (ticks == 3)
            dump("after the shields and the icons");
        break;
    case S_HELP:
        done = 5;
        if (ticks == 2) {
            HWND f = GetFocus();
            PostMessageW(f ? f : box, WM_KEYDOWN, VK_F1, 0x003B0001);
            PostMessageW(f ? f : box, WM_KEYUP, VK_F1, 0xC03B0001);
        }
        if (ticks == 3) {
            HELPINFO hi;
            memset(&hi, 0, sizeof hi);
            hi.cbSize = sizeof hi;
            hi.iContextType = HELPINFO_WINDOW;
            hi.hItemHandle = box;
            printf(" the callback after F1:%s\n", seen);
            LRESULT a = SendMessageW(box, WM_HELP, 0, (LPARAM)&hi);
            printf(" WM_HELP answered %ld; the callback:%s\n", (long)a, seen);
        }
        if (ticks == 4) {
            /* What a disabled button and a click of one do. */
            LRESULT a = SendMessageW(box, TDM_ENABLE_BUTTON, IDOK, FALSE);
            LRESULT b = SendMessageW(box, TDM_CLICK_BUTTON, IDOK, 0);
            printf(" TDM_ENABLE_BUTTON off answered %ld, TDM_CLICK_BUTTON of it %ld; the callback:%s\n", (long)a, (long)b, seen);
            SendMessageW(box, TDM_ENABLE_BUTTON, IDOK, TRUE);
        }
        break;
    case S_MINIMIZE:
        done = 4;
        if (ticks == 2)
            ShowWindow(box, SW_MINIMIZE);
        if (ticks == 3) {
            printf(" minimized: %d\n", IsIconic(box));
            ShowWindow(box, SW_RESTORE);
        }
        break;
    default:
        break;
    }
    if (ticks >= done && box) {
        if (ticks > done + 3)
            PostMessageW(box, TDM_CLICK_BUTTON, IDCANCEL, 0);
        PostMessageW(box, TDM_CLICK_BUTTON, IDOK, 0);
    }
}


static void theme_lines(void) {
    HTHEME text = OpenThemeData(0, L"TEXTSTYLE"), dialog = OpenThemeData(0, L"TASKDIALOG"), style = OpenThemeData(0, L"TASKDIALOGSTYLE");
    HDC dc = GetDC(0);
    printf("themes: TEXTSTYLE %s, TASKDIALOG %s, TASKDIALOGSTYLE %s; dpi %d\n", text ? "open" : "none", dialog ? "open" : "none", style ? "open" : "none", GetDeviceCaps(dc, LOGPIXELSY));
    for (int part = 1; part <= 9 && text; part++) {
        LOGFONTW lf;
        COLORREF colour = 0;
        memset(&lf, 0, sizeof lf);
        HRESULT a = GetThemeFont(text, dc, part, 0, 210 /* TMT_FONT */, &lf), b = GetThemeColor(text, part, 0, 3803 /* TMT_TEXTCOLOR */, &colour);
        printf("theme TEXTSTYLE part %d: font %08lx \"%ls\" height %ld weight %ld; colour %08lx %06lx\n", part, (long)a, lf.lfFaceName, lf.lfHeight, lf.lfWeight, (long)b, (unsigned long)colour);
    }
    for (int pass = 0; pass < 2; pass++) {
        HTHEME t = pass ? style : dialog;
        for (int part = 1; part <= 24 && t; part++) {
            MARGINS content = {0, 0, 0, 0}, sizing = {0, 0, 0, 0};
            SIZE size = {0, 0};
            LOGFONTW lf;
            memset(&lf, 0, sizeof lf);
            HRESULT a = GetThemeMargins(t, dc, part, 0, 3602 /* TMT_CONTENTMARGINS */, 0, &content), b = GetThemeMargins(t, dc, part, 0, 3601 /* TMT_SIZINGMARGINS */, 0, &sizing), c = GetThemePartSize(t, dc, part, 0, 0, TS_TRUE, &size),
                    d = GetThemeFont(t, dc, part, 0, 210, &lf);
            printf("theme %s part %d: content margins %08lx %d %d %d %d; sizing margins %08lx %d %d %d %d; size %08lx %ld x %ld; font %08lx \"%ls\" %ld\n", pass ? "TASKDIALOGSTYLE" : "TASKDIALOG", part, (long)a, content.cxLeftWidth,
                   content.cxRightWidth, content.cyTopHeight, content.cyBottomHeight, (long)b, sizing.cxLeftWidth, sizing.cxRightWidth, sizing.cyTopHeight, sizing.cyBottomHeight, (long)c, size.cx, size.cy, (long)d, lf.lfFaceName,
                   lf.lfHeight);
        }
    }
    ReleaseDC(0, dc);
    {
        NONCLIENTMETRICSW ncm;
        memset(&ncm, 0, sizeof ncm);
        ncm.cbSize = sizeof ncm;
        SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
        printf("the message font: \"%ls\" height %ld weight %ld; dialog base units %ld x %ld; caption %d, frame %d x %d, dialog frame %d x %d, padded border %d\n", ncm.lfMessageFont.lfFaceName, ncm.lfMessageFont.lfHeight,
               ncm.lfMessageFont.lfWeight, (long)LOWORD(GetDialogBaseUnits()), (long)HIWORD(GetDialogBaseUnits()), GetSystemMetrics(SM_CYCAPTION), GetSystemMetrics(SM_CXFRAME), GetSystemMetrics(SM_CYFRAME),
               GetSystemMetrics(SM_CXDLGFRAME), GetSystemMetrics(SM_CYDLGFRAME), GetSystemMetrics(SM_CXPADDEDBORDER));
    }
}

static void dialogs(void) {
    static const char *const names[S_COUNT] = {
        "a main instruction alone", "a main instruction and content", "long content", "a warning icon", "an information icon and long content", "four buttons of its own", "the six common buttons",
        "two radio buttons and a verification box", "the same with OK", "a verification box alone", "a footer", "a footer with an icon", "cxWidth 250", "TDF_SIZE_TO_CONTENT", "expanded information",
        "TDF_EXPAND_FOOTER_AREA", "TDF_EXPANDED_BY_DEFAULT", "the expander's own texts", "an expander and a verification box", "a progress bar", "a marquee progress bar", "hyperlinks", "TDF_CALLBACK_TIMER",
        "command links", "command links without icons", "command links and common buttons", "TDM_NAVIGATE_PAGE", "TDF_RTL_LAYOUT", "TDF_CAN_BE_MINIMIZED", "an owner", "TDF_POSITION_RELATIVE_TO_WINDOW",
        "shields and TDM_UPDATE_ICON", "F1"};
    static const TASKDIALOG_BUTTON two[] = {{100, L"The first"}, {101, L"The second"}}, four[] = {{100, L"A"}, {101, L"The first"}, {102, L"The second"}, {103, L"A much longer label of a button"}},
                                   radios[] = {{200, L"One"}, {201, L"Two"}},
                                   links[] = {{100, L"The first\nA note about the first, which is long enough to need more than one line of the dialog, as notes go."}, {101, L"The second"}, {102, L"A third without a note\n"}};
    static TASKDIALOGCONFIG second;
    theme_lines();
    UINT_PTR timer = SetTimer(0, 0, 200, tick);
    for (scenario = 0; scenario < S_COUNT; scenario++) {
        TASKDIALOGCONFIG c;
        int button = -1, radio = -1;
        BOOL verified = -1;
        memset(&c, 0, sizeof c);
        c.cbSize = sizeof c;
        c.pszWindowTitle = L"TaskProbe";
        c.pszMainInstruction = L"The main instruction";
        c.pfCallback = callback;
        switch (scenario) {
        case S_PLAIN:
            break;
        case S_CONTENT:
            c.pszContent = L"The content of the dialog.";
            break;
        case S_LONG:
            c.pszContent = LONG_TEXT;
            c.pszMainInstruction = L"A main instruction that is long enough to be put on two lines of the dialog, or so one hopes";
            break;
        case S_ICON:
            c.pszMainIcon = TD_WARNING_ICON;
            c.pszContent = L"The content of the dialog.";
            break;
        case S_ICON_LONG:
            c.pszMainIcon = TD_INFORMATION_ICON;
            c.pszContent = LONG_TEXT;
            break;
        case S_BUTTONS:
            c.pButtons = four, c.cButtons = 4, c.nDefaultButton = 102;
            break;
        case S_COMMON:
            c.dwCommonButtons = 0x3F;
            c.pszContent = L"The content of the dialog.";
            break;
        case S_RADIOS:
        case S_RADIOS_OK:
            c.pszMainIcon = TD_INFORMATION_ICON;
            c.pszContent = L"The content of the dialog.";
            c.pButtons = two, c.cButtons = 2, c.nDefaultButton = 101;
            c.pRadioButtons = radios, c.cRadioButtons = 2, c.nDefaultRadioButton = 201;
            c.pszVerificationText = L"Do not ask again";
            if (scenario == S_RADIOS_OK)
                c.dwCommonButtons = TDCBF_OK_BUTTON;
            break;
        case S_VERIFY:
            c.pszVerificationText = L"Do not ask again";
            c.dwFlags = TDF_VERIFICATION_FLAG_CHECKED;
            break;
        case S_FOOTER:
            c.pszContent = L"The content of the dialog.";
            c.pszFooter = L"The footer of the dialog.";
            break;
        case S_FOOTER_ICON:
            c.pszContent = L"The content of the dialog.";
            c.pszFooter = LONG_TEXT;
            c.pszFooterIcon = TD_INFORMATION_ICON;
            break;
        case S_WIDE:
            c.cxWidth = 250;
            c.pszContent = LONG_TEXT;
            break;
        case S_SIZE_TO_CONTENT:
            c.dwFlags = TDF_SIZE_TO_CONTENT;
            c.pszContent = LONG_TEXT;
            break;
        case S_EXPAND:
        case S_EXPAND_FOOTER:
        case S_EXPANDED:
        case S_EXPAND_TEXTS:
        case S_EXPAND_VERIFY:
            c.pszContent = L"The content of the dialog.";
            c.pszExpandedInformation = EXPANDED_TEXT;
            if (scenario == S_EXPAND_FOOTER)
                c.dwFlags = TDF_EXPAND_FOOTER_AREA, c.pszFooter = L"The footer of the dialog.";
            if (scenario == S_EXPANDED)
                c.dwFlags = TDF_EXPANDED_BY_DEFAULT;
            if (scenario == S_EXPAND_TEXTS)
                c.pszCollapsedControlText = L"Open it", c.pszExpandedControlText = L"Shut it";
            if (scenario == S_EXPAND_VERIFY)
                c.pszVerificationText = L"Do not ask again", c.dwCommonButtons = TDCBF_OK_BUTTON | TDCBF_CANCEL_BUTTON;
            break;
        case S_PROGRESS:
            c.dwFlags = TDF_SHOW_PROGRESS_BAR;
            c.pszContent = L"The content of the dialog.";
            break;
        case S_MARQUEE:
            c.dwFlags = TDF_SHOW_MARQUEE_PROGRESS_BAR;
            break;
        case S_LINKS:
            c.dwFlags = TDF_ENABLE_HYPERLINKS;
            c.pszContent = L"Content with <a href=\"one\">the first link</a> and <A HREF=\"two\">another</A>, and <a>one without a target</a>.";
            c.pszFooter = L"With <a href=\"foot\">a footer link</a>.";
            break;
        case S_TIMER:
            c.dwFlags = TDF_CALLBACK_TIMER;
            timer_seen = 0, timer_reset_at = 5;
            break;
        case S_COMMAND_LINKS:
        case S_COMMAND_LINKS_NO_ICON:
        case S_COMMAND_LINKS_COMMON:
            c.dwFlags = scenario == S_COMMAND_LINKS_NO_ICON ? TDF_USE_COMMAND_LINKS_NO_ICON : TDF_USE_COMMAND_LINKS;
            c.pButtons = links, c.cButtons = 3;
            c.pszContent = L"The content of the dialog.";
            if (scenario == S_COMMAND_LINKS_COMMON)
                c.dwCommonButtons = TDCBF_CANCEL_BUTTON, c.pszMainIcon = TD_WARNING_ICON, c.nDefaultButton = 101;
            break;
        case S_NAVIGATE:
            c.pszContent = L"The first page.";
            c.pRadioButtons = radios, c.cRadioButtons = 2;
            memset(&second, 0, sizeof second);
            second.cbSize = sizeof second;
            second.pszWindowTitle = L"TaskProbe two";
            second.pszMainInstruction = L"The second page";
            second.pszContent = LONG_TEXT;
            second.dwCommonButtons = TDCBF_CLOSE_BUTTON;
            second.pszVerificationText = L"Do not ask again";
            second.pfCallback = callback;
            page_two = &second;
            break;
        case S_RTL:
            c.dwFlags = TDF_RTL_LAYOUT;
            c.pszMainIcon = TD_WARNING_ICON;
            c.pszContent = L"The content of the dialog.";
            c.pButtons = two, c.cButtons = 2;
            c.pszVerificationText = L"Do not ask again";
            break;
        case S_MINIMIZE:
            c.dwFlags = TDF_CAN_BE_MINIMIZED;
            break;
        case S_OWNER:
        case S_RELATIVE:
            c.hwndParent = top;
            c.dwFlags = scenario == S_RELATIVE ? TDF_POSITION_RELATIVE_TO_WINDOW : 0;
            break;
        case S_SHIELD:
            c.pButtons = two, c.cButtons = 2;
            c.dwCommonButtons = TDCBF_OK_BUTTON;
            c.pszMainIcon = TD_WARNING_ICON;
            c.pszFooter = L"The footer of the dialog.";
            c.pszFooterIcon = TD_SHIELD_ICON;
            break;
        case S_HELP:
            c.dwCommonButtons = TDCBF_OK_BUTTON | TDCBF_CANCEL_BUTTON;
            break;
        }
        printf("dialog %d, %s (flags %08x, common buttons %02x):\n", scenario, names[scenario], (unsigned)c.dwFlags, (unsigned)c.dwCommonButtons);
        seen[0] = 0, ticks = 0, box = 0;
        HRESULT hr = TaskDialogIndirect(&c, &button, &radio, &verified);
        printf(" returned %08lx, button %d, radio %d, verified %d after %d ticks; the callback saw%s\n", (long)hr, button, radio, verified, ticks, seen);
    }
    KillTimer(0, timer);
}

static void dialogs_more(void) {
    static const TASKDIALOG_BUTTON radios[] = {{200, L"One"}, {201, L"Two"}};
    static const int list[] = {100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 114, 111, 112, 113, 115, 116, 117, 118, 119, 120, 121, 122, 123, 124};
    static const TASKDIALOG_BUTTON links[] = {{100, L"The first\nA note about the first."}, {101, L"The second"}};
    UINT_PTR timer = SetTimer(0, 0, 200, tick);
    brief = 1;
    for (unsigned i = 0; i < sizeof list / sizeof list[0]; i++) {
        TASKDIALOGCONFIG c;
        TASKDIALOG_BUTTON buttons[3];
        WCHAR label[40] = L"The first", second[40] = L"The first";
        /* (77: whether the radio button is written at all.) */
        int button = -1, radio = 77;
        BOOL verified = -1;
        scenario = list[i];
        brief = scenario < 115 || scenario == 121 || scenario == 122;
        memset(&c, 0, sizeof c);
        c.cbSize = sizeof c;
        c.pszWindowTitle = L"TaskProbe";
        c.pszMainInstruction = L"The main instruction";
        c.pfCallback = callback;
        if (scenario < 108) {
            /* Two buttons: "A" and one a little wider each time. */
            for (int k = 0; k < scenario - 100; k++)
                wcscat(label, L"i");
            buttons[0].nButtonID = 100, buttons[0].pszButtonText = L"A";
            buttons[1].nButtonID = 101, buttons[1].pszButtonText = label;
            c.pButtons = buttons, c.cButtons = 2;
        } else if (scenario < 110) {
            wcscat(label, scenario == 108 ? L"ii" : L"iii");
            wcscat(second, scenario == 108 ? L"iiiii" : L"iiiiiiiiiiii");
            buttons[0].nButtonID = 100, buttons[0].pszButtonText = L"A";
            buttons[1].nButtonID = 101, buttons[1].pszButtonText = label;
            buttons[2].nButtonID = 102, buttons[2].pszButtonText = second;
            c.pButtons = buttons, c.cButtons = 3;
            c.dwCommonButtons = TDCBF_CANCEL_BUTTON;
        } else if (scenario == 110 || scenario == 114) {
            c.pszContent = L"The content of the dialog.";
            c.pszExpandedInformation = EXPANDED_TEXT;
            c.dwFlags = scenario == 110 ? TDF_EXPANDED_BY_DEFAULT : 0;
        } else if (scenario == 111) {
            c.pszContent = L"The content of the dialog.";
        } else if (scenario == 112) {
            c.pRadioButtons = radios, c.cRadioButtons = 2;
            c.dwFlags = TDF_NO_DEFAULT_RADIO_BUTTON;
        } else if (scenario == 113) {
            c.dwFlags = TDF_ENABLE_HYPERLINKS;
            c.pszContent = L"Content with <a>one without a target</a>.";
        }
        switch (scenario) {
        case 115:
            c.pszMainInstruction = 0;
            c.pszContent = L"The content of the dialog.";
            break;
        case 116:
            c.pszMainInstruction = 0;
            break;
        case 117:
            c.pszMainInstruction = 0;
            c.pszMainIcon = TD_WARNING_ICON;
            c.pszContent = L"The content of the dialog.";
            break;
        case 118:
            c.pszMainIcon = TD_WARNING_ICON;
            c.pszContent = L"The content of the dialog.";
            c.pszExpandedInformation = EXPANDED_TEXT;
            c.dwFlags = TDF_EXPANDED_BY_DEFAULT | TDF_SHOW_PROGRESS_BAR;
            c.pRadioButtons = radios, c.cRadioButtons = 2;
            c.pszVerificationText = L"Do not ask again";
            break;
        case 119:
            c.dwFlags = TDF_SHOW_PROGRESS_BAR;
            c.pRadioButtons = radios, c.cRadioButtons = 2;
            break;
        case 120:
            c.pszMainIcon = TD_WARNING_ICON;
            c.dwFlags = TDF_SHOW_PROGRESS_BAR | TDF_USE_COMMAND_LINKS;
            c.pRadioButtons = radios, c.cRadioButtons = 2;
            c.pButtons = links, c.cButtons = 2;
            c.dwCommonButtons = TDCBF_CANCEL_BUTTON;
            break;
        case 121:
        case 122:
            /* Buttons that need 79 and 91, and 68, 79 and 91. */
            wcscat(label, L"iiii");
            buttons[0].nButtonID = 100, buttons[0].pszButtonText = L"A";
            buttons[1].nButtonID = 101, buttons[1].pszButtonText = L"The first";
            buttons[2].nButtonID = 102, buttons[2].pszButtonText = label;
            c.pButtons = scenario == 121 ? buttons + 1 : buttons, c.cButtons = scenario == 121 ? 2 : 3;
            break;
        case 123:
            c.pszContent = L"The content of the dialog.";
            c.pszExpandedInformation = EXPANDED_TEXT;
            c.dwFlags = TDF_EXPANDED_BY_DEFAULT;
            c.pRadioButtons = radios, c.cRadioButtons = 2;
            break;
        case 124:
            c.pszContent = L"The content of the dialog.";
            c.pszExpandedInformation = EXPANDED_TEXT;
            c.dwFlags = TDF_EXPANDED_BY_DEFAULT | TDF_EXPAND_FOOTER_AREA;
            break;
        }
        printf("dialog %d (flags %08x, common buttons %02x):\n", scenario, (unsigned)c.dwFlags, (unsigned)c.dwCommonButtons);
        seen[0] = 0, ticks = 0, box = 0;
        HRESULT hr = TaskDialogIndirect(&c, &button, &radio, &verified);
        printf(" returned %08lx, button %d, radio %d, verified %d after %d ticks; the callback saw%s\n", (long)hr, button, radio, verified, ticks, seen);
    }
    brief = 0;
    KillTimer(0, timer);
}

static DWORD WINAPI watchdog(void *arg) {
    (void)arg;
    Sleep(240000);
    printf("the probe did not finish in 240 s (dialog %d, tick %d)\n", scenario, ticks);
    fflush(stdout);
    ExitProcess(99);
    return 0;
}

int main(int argc, char **argv) {
    WCHAR path[MAX_PATH];
    setvbuf(stdout, NULL, _IONBF, 0);
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    CoInitialize(0);
    inst = GetModuleHandleW(0);
    MultiByteToWideChar(CP_ACP, 0, argc > 1 ? argv[1] : ".", -1, path, MAX_PATH - 20);
    wcscat(path, L"\\DejaVuSans.ttf");
    int added = AddFontResourceExW(path, FR_PRIVATE, 0);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_STANDARD_CLASSES | ICC_PROGRESS_CLASS | ICC_LINK_CLASS};
    InitCommonControlsEx(&icc);
    OSVERSIONINFOW v;
    memset(&v, 0, sizeof v);
    v.dwOSVersionInfoSize = sizeof v;
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    printf("taskdlg: pointer size %d, fonts added %d, themed %d\n", (int)sizeof(void *), added, IsAppThemed());
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    lf.lfHeight = -16;
    lf.lfWeight = FW_NORMAL;
    lf.lfQuality = NONANTIALIASED_QUALITY;
    wcscpy(lf.lfFaceName, L"DejaVu Sans");
    font = CreateFontIndirectW(&lf);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"TaskProbeTop";
    wc.hCursor = LoadCursorW(0, (LPCWSTR)IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"TaskProbeTop", L"Task probe", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE, 40, 30, 300, 200, 0, 0, inst, 0);
    const char *parts = argc > 2 ? argv[2] : "idIm";
    if (strchr(parts, 'i'))
        ideal_sizes();
    if (strchr(parts, 'd'))
        dialogs();
    if (strchr(parts, 'I'))
        ideal_more();
    if (strchr(parts, 'm'))
        dialogs_more();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
