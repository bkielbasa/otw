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
 * callback is told and what the messages answer.
 * Part "T" (round 991, #991 and #992): Tab, Shift+Tab and Return through
 * SysLinks in a plain dialog and a task dialog, task dialogs too high
 * for the screen, and the width of every height from 190 to 760.
 * Part "X" (round 1010, #1010): hyperlink content, expanded information
 * and small content panels in dialogs too high for the screen. */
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
    if (brief == 3) {
        /* (Round 992's heights: the size alone.) */
        printf(" client %ld x %ld\n", c.right, c.bottom);
        return;
    }
    if (brief == 2) {
        /* (Round 959's widths: the size and the texts' places.) */
        printf(" client %ld x %ld\n", c.right, c.bottom);
        accessible(0);
        return;
    }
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

static int tick_959(void);
static int tick_991(void);
static int tick_1010(void);

static void tick_body(void);

/* (A tick that pumps messages itself may see the timer again: not
 * run inside itself.) */
static void CALLBACK tick(HWND hwnd, UINT msg, UINT_PTR id, DWORD time) {
    static int busy;
    (void)hwnd;
    (void)msg;
    (void)id;
    (void)time;
    if (busy)
        return;
    busy = 1;
    tick_body();
    busy = 0;
}

static void tick_body(void) {
    if (!box)
        return;
    ticks++;
    if (ticks == 1)
        dump("opened");
    int done = 2;
    if (scenario >= 900)
        done = tick_959();
    else if (scenario >= 100)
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

/* ---- round 959 (#959, #960, #961), run as `taskdlg.exe FONTS 9` ----
 * r959 b: a command link's fonts, theme parts and ideal sizes, the
 *   shield, notes, images; where a button's parts are drawn.
 * r959 l: SysLink on its own: its items, hit tests, ideal sizes, what its
 *   parent is told for presses and keys, where its ink is and its colours.
 * r959 d: task dialogs: hyperlinks pressed with the mouse and keys, a
 *   page's default radio button after TDM_NAVIGATE_PAGE, a progress bar
 *   above command links, both progress flags, and the widths of dialogs
 *   with texts of many lengths, with and without an icon, command links
 *   and TDF_SIZE_TO_CONTENT. */

static HFONT seg16, seg12, message_font;
static char r959_log[4000];

static void r959_note(const char *fmt, ...) {
    char one[600];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(one, sizeof one, fmt, ap);
    va_end(ap);
    if (strlen(r959_log) + strlen(one) < sizeof r959_log)
        strcat(r959_log, one);
}

static int line_of(HFONT f) {
    TEXTMETRICW tm;
    HDC dc = GetDC(0);
    HGDIOBJ old = SelectObject(dc, f);
    GetTextMetricsW(dc, &tm);
    SelectObject(dc, old);
    ReleaseDC(0, dc);
    return tm.tmHeight;
}

/* Where a window's client area has ink: bands of rows, and in each band
 * the runs of columns (split at 3 empty columns) with the darkest and
 * the most common colour of each run. */
static void ink_of(const char *what, HWND hwnd, int threshold) {
    RECT rc;
    GetClientRect(hwnd, &rc);
    int w = rc.right, h = rc.bottom;
    if (w <= 0 || h <= 0)
        return;
    DWORD *bits;
    HBITMAP bmp;
    HDC dc = dib(w, h, &bits, &bmp);
    BOOL ok = PrintWindow(hwnd, dc, PW_CLIENTONLY | 2);
    GdiFlush();
    DWORD back = bits[0] & 0xFFFFFF;
    printf("r959 ink %s (PrintWindow %d, %d x %d, background %06lx):", what, ok, w, h, (unsigned long)back);
    int from = -1;
    for (int y = 0; y <= h; y++) {
        int any = 0;
        if (y < h)
            for (int x = 0; x < w; x++) {
                DWORD c = bits[y * w + x];
                int d = abs((int)(c & 0xFF) - (int)(back & 0xFF)) + abs((int)(c >> 8 & 0xFF) - (int)(back >> 8 & 0xFF)) + abs((int)(c >> 16 & 0xFF) - (int)(back >> 16 & 0xFF));
                if (d > threshold)
                    any = 1;
            }
        if (any && from < 0)
            from = y;
        if (!any && from >= 0) {
            printf(" rows %d-%d [", from, y);
            int run = -1, gap = 0, last = -1;
            DWORD dark = 0xFFFFFF;
            int darkness = 0;
            for (int x = 0; x <= w; x++) {
                int col = 0;
                DWORD worst = 0;
                int wd = 0;
                if (x < w)
                    for (int yy = from; yy < y; yy++) {
                        DWORD c = bits[yy * w + x];
                        int d = abs((int)(c & 0xFF) - (int)(back & 0xFF)) + abs((int)(c >> 8 & 0xFF) - (int)(back >> 8 & 0xFF)) + abs((int)(c >> 16 & 0xFF) - (int)(back >> 16 & 0xFF));
                        if (d > threshold) {
                            col = 1;
                            if (d > wd)
                                wd = d, worst = c & 0xFFFFFF;
                        }
                    }
                if (col) {
                    if (run < 0)
                        run = x, darkness = 0;
                    if (wd > darkness)
                        darkness = wd, dark = worst;
                    last = x, gap = 0;
                } else if (run >= 0 && (++gap >= 3 || x == w)) {
                    printf(" %d-%d:%06lx", run, last + 1, (unsigned long)dark);
                    run = -1;
                }
            }
            printf(" ]");
            from = -1;
        }
    }
    printf("\n");
    DeleteDC(dc);
    DeleteObject(bmp);
}

static void theme_part(HTHEME t, HDC dc, const char *name, int part, int state) {
    LOGFONTW lf;
    MARGINS content = {0, 0, 0, 0};
    SIZE size = {0, 0}, least = {0, 0};
    COLORREF colour = 0;
    memset(&lf, 0, sizeof lf);
    HRESULT a = GetThemeFont(t, dc, part, state, 210, &lf), b = GetThemeMargins(t, dc, part, state, 3602, 0, &content), c = GetThemePartSize(t, dc, part, state, 0, TS_TRUE, &size),
            d = GetThemePartSize(t, dc, part, state, 0, TS_MIN, &least), e = GetThemeColor(t, part, state, 3803, &colour);
    printf("r959 b theme BUTTON %s part %d state %d: font %08lx \"%ls\" %ld weight %ld; content margins %08lx %d %d %d %d; true size %08lx %ld x %ld, min %08lx %ld x %ld; text colour %08lx %06lx\n", name, part, state, (long)a,
           lf.lfFaceName, lf.lfHeight, lf.lfWeight, (long)b, content.cxLeftWidth, content.cxRightWidth, content.cyTopHeight, content.cyBottomHeight, (long)c, size.cx, size.cy, (long)d, least.cx, least.cy, (long)e,
           (unsigned long)colour);
}

static const WCHAR *const R959_WORDS[] = {
    L"nnnnn mm nnnnnn", L"nn", L"Title", L"A note under it", L"nnnnn mm nnnnnn nnnnn mm nnnnnn nnnnn", L"The first", L"The second", L"A third without a note",
    L"A note about the first, which is long enough to need more than one line of the dialog, as notes go.", L"A note about the first.", L"n", L"m", L" ", L"nnnn", L"nnnn ", L"OK", L"Cancel", L"0",
    L"The main instruction", L"The content of the dialog.", L"Content with ", L"the first link", L"another", L"one without a target", L"Content with the first link and another, and one without a target."};

static void r959_buttons(void) {
    HTHEME t = OpenThemeData(top, L"BUTTON");
    HDC dc = GetDC(0);
    font_line("r959 b Segoe UI 16", seg16);
    font_line("r959 b Segoe UI 12", seg12);
    font_line("r959 b the message font", message_font);
    printf("r959 b lines: Segoe UI 16 %d, 12 %d, message %d, DejaVu Sans 16 %d\n", line_of(seg16), line_of(seg12), line_of(message_font), line_of(font));
    for (unsigned i = 0; i < sizeof R959_WORDS / sizeof R959_WORDS[0]; i++)
        printf("r959 b \"%ls\": Segoe UI 16 %d, Segoe UI 12 %d, message %d, DejaVu Sans 16 %d\n", R959_WORDS[i], text_width(seg16, R959_WORDS[i]), text_width(seg12, R959_WORDS[i]), text_width(message_font, R959_WORDS[i]),
               text_width(font, R959_WORDS[i]));
    for (int s = 1; s <= 6 && t; s++)
        theme_part(t, dc, "command link", 6, s);
    for (int s = 1; s <= 6 && t; s++)
        theme_part(t, dc, "command link glyph", 7, s);
    for (int s = 1; s <= 2 && t; s++)
        theme_part(t, dc, "push", 1, s);
    ReleaseDC(0, dc);
    if (t)
        CloseThemeData(t);
    /* Which font a command link's title and note are measured in. */
    {
        LOGFONTW lf;
        memset(&lf, 0, sizeof lf);
        lf.lfHeight = -24;
        wcscpy(lf.lfFaceName, L"DejaVu Sans");
        HFONT big = CreateFontIndirectW(&lf);
        static const char *const fonts[] = {"none", "DejaVu Sans 16", "DejaVu Sans 24", "Segoe UI 12", "Segoe UI 16"};
        HFONT handles[5] = {0, font, big, seg12, seg16};
        static const WCHAR *const titles[] = {L"nn", L"nnnnn mm nnnnnn", L"Title", L""};
        static const WCHAR *const notes[] = {0, L"A note under it", L"nnnnn mm nnnnnn nnnnn mm nnnnnn nnnnn"};
        static const int given[] = {0, 1, 40, 41, 60, 100, 150, 200, 400};
        for (int f = 0; f < 5; f++)
            for (int ti = 0; ti < 4; ti++)
                for (int ni = 0; ni < 3; ni++) {
                    HWND b = CreateWindowExW(0, L"BUTTON", titles[ti], WS_CHILD | BS_COMMANDLINK, 0, 0, 50, 20, top, 0, inst, 0);
                    if (handles[f])
                        SendMessageW(b, WM_SETFONT, (WPARAM)handles[f], TRUE);
                    if (notes[ni])
                        SendMessageW(b, BCM_SETNOTE, 0, (LPARAM)notes[ni]);
                    printf("r959 b command link, font %s, title \"%ls\", note \"%ls\":", fonts[f], titles[ti], notes[ni] ? notes[ni] : L"(none)");
                    for (unsigned g = 0; g < sizeof given / sizeof given[0]; g++) {
                        SIZE s = ideal(b, given[g], 0, 0);
                        printf(" %d:%ldx%ld", given[g], s.cx, s.cy);
                    }
                    printf("\n");
                    DestroyWindow(b);
                }
        DeleteObject(big);
    }
    /* Where a command link's title wraps: every width from 30 to 200. */
    {
        static const WCHAR *const titles[] = {L"nnnnn mm nnnnnn", L"The first", L"nnnnnnnnnnnnnnnnnnnnnnnn"};
        for (int ti = 0; ti < 3; ti++)
            for (int ni = 0; ni < 2; ni++) {
                HWND b = CreateWindowExW(0, L"BUTTON", titles[ti], WS_CHILD | BS_COMMANDLINK, 0, 0, 50, 20, top, 0, inst, 0);
                SendMessageW(b, WM_SETFONT, (WPARAM)message_font, TRUE);
                if (ni)
                    SendMessageW(b, BCM_SETNOTE, 0, (LPARAM)L"A note about the first, which is long enough to need more than one line of the dialog, as notes go.");
                printf("r959 b command link wrapping, title \"%ls\"%s:", titles[ti], ni ? ", the dialog's long note" : "");
                for (int g = 30; g <= 560; g += g < 200 ? 2 : 10) {
                    SIZE s = ideal(b, g, 0, 0);
                    printf(" %d:%ldx%ld", g, s.cx, s.cy);
                }
                printf("\n");
                DestroyWindow(b);
            }
    }
    /* Notes and shields. */
    {
        static const struct { const char *name; DWORD style; const WCHAR *label; } kinds[] = {
            {"push", BS_PUSHBUTTON, L"nnnnn mm nnnnnn"}, {"push, no label", BS_PUSHBUTTON, L""}, {"default push", BS_DEFPUSHBUTTON, L"nn"}, {"push multiline", BS_PUSHBUTTON | BS_MULTILINE, L"nnnnn mm nnnnnn"},
            {"check box", BS_AUTOCHECKBOX, L"nnnnn mm nnnnnn"}, {"split", BS_SPLITBUTTON, L"nnnnn mm nnnnnn"}, {"command link", BS_COMMANDLINK, L"nnnnn mm nnnnnn"}, {"push-like check", BS_AUTOCHECKBOX | BS_PUSHLIKE, L"nn"}};
        for (unsigned k = 0; k < sizeof kinds / sizeof kinds[0]; k++) {
            HWND b = CreateWindowExW(0, L"BUTTON", kinds[k].label, WS_CHILD | WS_VISIBLE | kinds[k].style, 0, 0, 200, 40, top, 0, inst, 0);
            SendMessageW(b, WM_SETFONT, (WPARAM)font, TRUE);
            SIZE a = ideal(b, 0, 0, 0), a100 = ideal(b, 100, 0, 0);
            LRESULT on = SendMessageW(b, BCM_SETSHIELD, 0, TRUE);
            SIZE s = ideal(b, 0, 0, 0), s100 = ideal(b, 100, 0, 0);
            LRESULT again = SendMessageW(b, BCM_SETSHIELD, 0, TRUE), off = SendMessageW(b, BCM_SETSHIELD, 0, FALSE);
            SIZE o = ideal(b, 0, 0, 0);
            LRESULT note = SendMessageW(b, BCM_SETNOTE, 0, (LPARAM)L"A note"), len = SendMessageW(b, BCM_GETNOTELENGTH, 0, 0);
            printf("r959 b shield, %s: ideal %ldx%ld (100: %ldx%ld); BCM_SETSHIELD on %d, ideal %ldx%ld (100: %ldx%ld); on again %d, off %d, ideal %ldx%ld; BCM_SETNOTE %d (error %lu), length %d\n", kinds[k].name, a.cx, a.cy, a100.cx,
                   a100.cy, (int)on, s.cx, s.cy, s100.cx, s100.cy, (int)again, (int)off, o.cx, o.cy, (int)note, GetLastError(), (int)len);
            DestroyWindow(b);
        }
        /* BCM_GETNOTE with buffers of several sizes. */
        HWND b = CreateWindowExW(0, L"BUTTON", L"Title", WS_CHILD | BS_COMMANDLINK, 0, 0, 200, 40, top, 0, inst, 0);
        LRESULT first = SendMessageW(b, BCM_GETNOTELENGTH, 0, 0);
        DWORD size = 0;
        WCHAR buf[40];
        SetLastError(0);
        LRESULT empty = SendMessageW(b, BCM_GETNOTE, (WPARAM)&size, (LPARAM)buf);
        printf("r959 b BCM_GETNOTE without a note: length %d; size 0 answered %d (size %lu, error %lu)\n", (int)first, (int)empty, size, GetLastError());
        SendMessageW(b, BCM_SETNOTE, 0, (LPARAM)L"A note under it");
        static const DWORD sizes[] = {0, 1, 5, 15, 16, 40};
        for (unsigned i = 0; i < 6; i++) {
            size = sizes[i];
            for (int j = 0; j < 40; j++)
                buf[j] = L'#';
            buf[39] = 0;
            SetLastError(0);
            LRESULT got = SendMessageW(b, BCM_GETNOTE, (WPARAM)&size, (LPARAM)buf);
            buf[39] = 0;
            printf("r959 b BCM_GETNOTE size %lu: answered %d, size now %lu, error %lu, buffer \"%ls\"\n", sizes[i], (int)got, size, GetLastError(), buf);
        }
        SendMessageW(b, BCM_SETNOTE, 0, 0);
        printf("r959 b BCM_SETNOTE 0: length %d\n", (int)SendMessageW(b, BCM_GETNOTELENGTH, 0, 0));
        DestroyWindow(b);
    }
    /* BM_SETIMAGE and BM_GETIMAGE's answers, BCM_GETIMAGELIST. */
    {
        HICON icon = (HICON)LoadImageW(0, (LPCWSTR)IDI_APPLICATION, IMAGE_ICON, 32, 32, LR_SHARED), other = (HICON)LoadImageW(0, (LPCWSTR)IDI_WARNING, IMAGE_ICON, 32, 32, LR_SHARED);
        HDC screen = GetDC(0);
        HBITMAP bmp = CreateCompatibleBitmap(screen, 24, 18);
        ReleaseDC(0, screen);
        HWND b = CreateWindowExW(0, L"BUTTON", L"nn", WS_CHILD | BS_PUSHBUTTON, 0, 0, 200, 40, top, 0, inst, 0);
        LRESULT a = SendMessageW(b, BM_SETIMAGE, IMAGE_ICON, (LPARAM)icon), c = SendMessageW(b, BM_SETIMAGE, IMAGE_ICON, (LPARAM)other), d = SendMessageW(b, BM_GETIMAGE, IMAGE_ICON, 0),
                e = SendMessageW(b, BM_GETIMAGE, IMAGE_BITMAP, 0), f = SendMessageW(b, BM_SETIMAGE, IMAGE_BITMAP, (LPARAM)bmp), g = SendMessageW(b, BM_GETIMAGE, IMAGE_ICON, 0), h = SendMessageW(b, BM_GETIMAGE, IMAGE_BITMAP, 0),
                i = SendMessageW(b, BM_SETIMAGE, 7, (LPARAM)icon);
        printf("r959 b BM_SETIMAGE icon: %d; another icon: %s; BM_GETIMAGE icon %s, bitmap %s; BM_SETIMAGE bitmap %s; BM_GETIMAGE icon %s, bitmap %s; BM_SETIMAGE type 7 %s; style %08lx\n", (int)a, c == (LRESULT)icon ? "the first" : "other",
               d == (LRESULT)other ? "the second" : d ? "other" : "0", e ? (e == (LRESULT)other ? "the icon" : "other") : "0", f == (LRESULT)other ? "the icon" : f ? "other" : "0", g ? (g == (LRESULT)other ? "the icon" : "other") : "0",
               h == (LRESULT)bmp ? "the bitmap" : h ? "other" : "0", i ? "nonzero" : "0", (long)GetWindowLongW(b, GWL_STYLE));
        BUTTON_IMAGELIST bil, got;
        memset(&got, 0x55, sizeof got);
        LRESULT none = SendMessageW(b, BCM_GETIMAGELIST, 0, (LPARAM)&got);
        printf("r959 b BCM_GETIMAGELIST before: %d, list %s, align %u\n", (int)none, got.himl ? "nonzero" : "0", got.uAlign);
        HIMAGELIST il = ImageList_Create(16, 16, ILC_COLOR32, 1, 1);
        bil.himl = il, bil.margin.left = 1, bil.margin.top = 2, bil.margin.right = 3, bil.margin.bottom = 4, bil.uAlign = 2;
        LRESULT set = SendMessageW(b, BCM_SETIMAGELIST, 0, (LPARAM)&bil);
        memset(&got, 0, sizeof got);
        LRESULT read = SendMessageW(b, BCM_GETIMAGELIST, 0, (LPARAM)&got);
        SIZE s = ideal(b, 0, 0, 0);
        printf("r959 b BCM_SETIMAGELIST %d; BCM_GETIMAGELIST %d, the list %s, margins %ld %ld %ld %ld, align %u; ideal with both an image and a list %ldx%ld\n", (int)set, (int)read, got.himl == il ? "the same" : "other", got.margin.left,
               got.margin.top, got.margin.right, got.margin.bottom, got.uAlign, s.cx, s.cy);
        DestroyWindow(b);
        ImageList_Destroy(il);
        /* Where an image, a label, a shield and a command link are drawn. */
        static const struct { const char *name; DWORD style; const WCHAR *label; int image; } drawn[] = {
            {"push, icon and label", BS_PUSHBUTTON, L"nnnnn mm", 1}, {"push BS_ICON, icon alone", BS_PUSHBUTTON | BS_ICON, L"nnnnn mm", 1}, {"push, bitmap and label", BS_PUSHBUTTON, L"nnnnn mm", 2},
            {"push, shield and label", BS_PUSHBUTTON, L"nnnnn mm", 3}, {"push, label alone", BS_PUSHBUTTON, L"nnnnn mm", 0}, {"check box BS_ICON, icon and label", BS_AUTOCHECKBOX | BS_ICON, L"nnnnn mm", 1},
            {"command link, title", BS_COMMANDLINK, L"The first", 0}, {"command link, title and note", BS_COMMANDLINK, L"The first", 4}, {"default command link, title and note", BS_DEFCOMMANDLINK, L"The first", 4},
            {"command link, shield, title and note", BS_COMMANDLINK, L"The first", 5}, {"command link, a long title", BS_COMMANDLINK, L"nnnnn mm nnnnnn nnnnn mm nnnnnn nnnnn mm nnnnnn", 0},
            {"command link, the dialog's long note", BS_COMMANDLINK, L"The first", 6}};
        for (unsigned k = 0; k < sizeof drawn / sizeof drawn[0]; k++) {
            int link = (drawn[k].style & 0xF) >= BS_COMMANDLINK;
            HWND d2 = CreateWindowExW(0, L"BUTTON", drawn[k].label, WS_CHILD | WS_VISIBLE | drawn[k].style, 0, 0, link ? 300 : 160, link ? 72 : 40, top, 0, inst, 0);
            SendMessageW(d2, WM_SETFONT, (WPARAM)(link ? message_font : font), TRUE);
            if (drawn[k].image == 1)
                SendMessageW(d2, BM_SETIMAGE, IMAGE_ICON, (LPARAM)icon);
            if (drawn[k].image == 2)
                SendMessageW(d2, BM_SETIMAGE, IMAGE_BITMAP, (LPARAM)bmp);
            if (drawn[k].image == 3 || drawn[k].image == 5)
                SendMessageW(d2, BCM_SETSHIELD, 0, TRUE);
            if (drawn[k].image == 4 || drawn[k].image == 5)
                SendMessageW(d2, BCM_SETNOTE, 0, (LPARAM)L"A note under it");
            if (drawn[k].image == 6)
                SendMessageW(d2, BCM_SETNOTE, 0, (LPARAM)L"A note about the first, which is long enough to need more than one line of the dialog, as notes go.");
            UpdateWindow(d2);
            ink_of(drawn[k].name, d2, 120);
            ink_of(drawn[k].name, d2, 30);
            DestroyWindow(d2);
        }
        DeleteObject(bmp);
    }
}

/* ---- SysLink on its own ---- */

static void nmlink_note(const char *what, LPARAM lp) {
    NMLINK *n = (NMLINK *)lp;
    r959_note(" %s(link %d, state %x, mask %x, id \"%ls\", url \"%ls\")", what, n->item.iLink, n->item.state, n->item.stateMask, n->item.szID, n->item.szUrl);
}

static LRESULT CALLBACK link_parent(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lp;
        if (h->code == NM_CLICK)
            nmlink_note("NM_CLICK", lp);
        else if (h->code == NM_RETURN)
            nmlink_note("NM_RETURN", lp);
        else
            r959_note(" WM_NOTIFY(%d)", (int)h->code);
        return 0;
    }
    if (msg == WM_COMMAND)
        r959_note(" WM_COMMAND(%lx)", (unsigned long)wp);
    if (msg == WM_CTLCOLORSTATIC)
        r959_note(" WM_CTLCOLORSTATIC");
    if (msg == WM_CTLCOLORBTN)
        r959_note(" WM_CTLCOLORBTN");
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static int link_item(HWND link, int x, int y) {
    LHITTESTINFO hi;
    memset(&hi, 0, sizeof hi);
    hi.pt.x = x, hi.pt.y = y;
    hi.item.mask = LIF_ITEMINDEX;
    if (!SendMessageW(link, LM_HITTEST, 0, (LPARAM)&hi))
        return -1;
    return hi.item.iLink;
}

static void link_items(HWND link, const char *when) {
    printf("r959 l items %s:", when);
    for (int i = 0; i < 5; i++) {
        LITEM it;
        memset(&it, 0, sizeof it);
        it.mask = LIF_ITEMINDEX | LIF_STATE | LIF_ITEMID | LIF_URL;
        it.iLink = i;
        it.stateMask = 0xF;
        LRESULT r = SendMessageW(link, LM_GETITEM, 0, (LPARAM)&it);
        printf(" %d:%d state %x id \"%ls\" url \"%ls\";", i, (int)r, it.state, it.szID, it.szUrl);
    }
    printf("\n");
}

/* A point of each item: the first column of the first row it has. */
static int link_spot(HWND link, int item, int *px, int *py) {
    RECT rc;
    GetClientRect(link, &rc);
    for (int y = 1; y < rc.bottom; y += 2)
        for (int x = 0; x < rc.right; x++)
            if (link_item(link, x, y) == item) {
                *px = x + 3, *py = y + 3;
                return 1;
            }
    return 0;
}

static void r959_link(void) {
    static const WCHAR TEXT[] = L"Content with <a href=\"one\">the first link</a> and <A HREF=\"two\" id=\"second\">another</A>, and <a>one without a target</a>.";
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = link_parent;
    wc.hInstance = inst;
    wc.lpszClassName = L"R959LinkParent";
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    RegisterClassW(&wc);
    HWND parent = CreateWindowExW(0, L"R959LinkParent", L"links", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 60, 420, 200, 0, 0, inst, 0);
    for (int pass = 0; pass < 3; pass++) {
        /* 0: 330 x 30, the message font; 1: 150 x 60, wrapping; 2: LWS_TRANSPARENT | WS_TABSTOP. */
        r959_log[0] = 0;
        HWND link = CreateWindowExW(0, L"SysLink", TEXT, WS_CHILD | WS_VISIBLE | (pass == 2 ? LWS_TRANSPARENT | WS_TABSTOP : 0), 10, 10, pass == 1 ? 150 : 330, pass == 1 ? 60 : 30, parent, (HMENU)77, inst, 0);
        SendMessageW(link, WM_SETFONT, (WPARAM)message_font, TRUE);
        UpdateWindow(parent);
        WCHAR text[300];
        GetWindowTextW(link, text, 300);
        printf("r959 l pass %d: made %s; style %08lx; text \"%ls\" (length %d); messages while made:%s\n", pass, link ? "yes" : "no", (long)GetWindowLongW(link, GWL_STYLE), text, GetWindowTextLengthW(link), r959_log);
        link_items(link, "as made");
        {
            static const int maxw[] = {0, 1, 50, 100, 150, 330, 1000};
            printf("r959 l LM_GETIDEALHEIGHT %d; LM_GETIDEALSIZE:", (int)SendMessageW(link, LM_GETIDEALHEIGHT, 0, 0));
            for (int i = 0; i < 7; i++) {
                SIZE s = {-1, -1};
                LRESULT r = SendMessageW(link, LM_GETIDEALHEIGHT /* LM_GETIDEALSIZE */, maxw[i], (LPARAM)&s);
                printf(" %d:%d,%ldx%ld", maxw[i], (int)r, s.cx, s.cy);
            }
            printf("\n");
        }
        {
            RECT rc;
            GetClientRect(link, &rc);
            for (int y = 0; y < rc.bottom; y += 1) {
                printf("r959 l hit row %d:", y);
                int at = -2, from = 0;
                for (int x = 0; x <= rc.right; x++) {
                    int item = x < rc.right ? link_item(link, x, y) : -3;
                    if (item != at) {
                        if (at != -2)
                            printf(" %d-%d:%d", from, x, at);
                        at = item, from = x;
                    }
                }
                printf("\n");
            }
        }
        ink_of(pass == 0 ? "SysLink 330 x 30" : pass == 1 ? "SysLink 150 x 60" : "SysLink transparent", link, 120);
        printf("r959 l WM_GETDLGCODE: %lx; with a Tab message %lx; with a Return message %lx\n", (long)SendMessageW(link, WM_GETDLGCODE, 0, 0), (long)SendMessageW(link, WM_GETDLGCODE, VK_TAB, 0),
               (long)SendMessageW(link, WM_GETDLGCODE, VK_RETURN, 0));
        {
            int x0 = 0, y0 = 0, x1 = 0, y1 = 0, x2 = 0, y2 = 0;
            link_spot(link, 0, &x0, &y0);
            link_spot(link, 1, &x1, &y1);
            link_spot(link, 2, &x2, &y2);
            int px = 1, py = 1;
            static const char *const steps[] = {"press on the first link", "release there", "press on the second", "release on plain text", "press on plain text", "release on the first link",
                                                "press on the third", "move off", "release off it", "a double click on the first"};
            for (int s = 0; s < 10; s++) {
                r959_log[0] = 0;
                switch (s) {
                case 0:
                    SendMessageW(link, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x0, y0));
                    break;
                case 1:
                    SendMessageW(link, WM_LBUTTONUP, 0, MAKELPARAM(x0, y0));
                    break;
                case 2:
                    SendMessageW(link, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x1, y1));
                    break;
                case 3:
                    SendMessageW(link, WM_LBUTTONUP, 0, MAKELPARAM(px, py));
                    break;
                case 4:
                    SendMessageW(link, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(px, py));
                    break;
                case 5:
                    SendMessageW(link, WM_LBUTTONUP, 0, MAKELPARAM(x0, y0));
                    break;
                case 6:
                    SendMessageW(link, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x2, y2));
                    break;
                case 7:
                    SendMessageW(link, WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(px, py));
                    break;
                case 8:
                    SendMessageW(link, WM_LBUTTONUP, 0, MAKELPARAM(px, py));
                    break;
                case 9:
                    SendMessageW(link, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x0, y0));
                    SendMessageW(link, WM_LBUTTONUP, 0, MAKELPARAM(x0, y0));
                    SendMessageW(link, WM_LBUTTONDBLCLK, MK_LBUTTON, MAKELPARAM(x0, y0));
                    SendMessageW(link, WM_LBUTTONUP, 0, MAKELPARAM(x0, y0));
                    break;
                }
                printf("r959 l %s (%d,%d / %d,%d / %d,%d): focus %s, capture %s, told:%s\n", steps[s], x0, y0, x1, y1, x2, y2, GetFocus() == link ? "the link" : GetFocus() == parent ? "the parent" : "other",
                       GetCapture() == link ? "the link" : GetCapture() ? "other" : "none", r959_log);
                link_items(link, steps[s]);
            }
            ReleaseCapture();
            /* Keys. */
            SetFocus(parent);
            r959_log[0] = 0;
            SetFocus(link);
            printf("r959 l focused: told:%s\n", r959_log);
            link_items(link, "focused");
            static const struct { const char *name; UINT key; } keys[] = {{"Tab", VK_TAB}, {"Tab", VK_TAB}, {"Tab", VK_TAB}, {"Return", VK_RETURN}, {"Space", VK_SPACE}, {"Left", VK_LEFT}, {"Right", VK_RIGHT}, {"Home", VK_HOME}, {"End", VK_END}};
            for (int k = 0; k < 9; k++) {
                r959_log[0] = 0;
                LRESULT a = SendMessageW(link, WM_KEYDOWN, keys[k].key, 0);
                LRESULT b = SendMessageW(link, WM_CHAR, keys[k].key == VK_RETURN ? 13 : keys[k].key == VK_SPACE ? 32 : keys[k].key == VK_TAB ? 9 : 0, 0);
                LRESULT c = SendMessageW(link, WM_KEYUP, keys[k].key, 0xC0000000);
                printf("r959 l key %s: answered %d %d %d, focus %s, told:%s\n", keys[k].name, (int)a, (int)b, (int)c, GetFocus() == link ? "the link" : "other", r959_log);
                link_items(link, keys[k].name);
            }
            /* After focus leaves and returns. */
            SetFocus(parent);
            link_items(link, "focus gone");
            SetFocus(link);
            link_items(link, "focus back");
            /* LM_SETITEM: a link turned off, then pressed; a new url. */
            LITEM it;
            memset(&it, 0, sizeof it);
            it.mask = LIF_ITEMINDEX | LIF_STATE;
            it.iLink = 0, it.stateMask = LIS_ENABLED, it.state = 0;
            LRESULT off = SendMessageW(link, LM_SETITEM, 0, (LPARAM)&it);
            r959_log[0] = 0;
            SendMessageW(link, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x0, y0));
            SendMessageW(link, WM_LBUTTONUP, 0, MAKELPARAM(x0, y0));
            printf("r959 l LM_SETITEM disabled %d; pressed: told:%s\n", (int)off, r959_log);
            memset(&it, 0, sizeof it);
            it.mask = LIF_ITEMINDEX | LIF_URL | LIF_STATE;
            it.iLink = 1, it.stateMask = LIS_VISITED, it.state = LIS_VISITED;
            wcscpy(it.szUrl, L"changed");
            LRESULT url = SendMessageW(link, LM_SETITEM, 0, (LPARAM)&it);
            memset(&it, 0, sizeof it);
            it.mask = LIF_ITEMINDEX;
            it.iLink = 9;
            LRESULT bad = SendMessageW(link, LM_SETITEM, 0, (LPARAM)&it);
            printf("r959 l LM_SETITEM url %d, of item 9 %d\n", (int)url, (int)bad);
            link_items(link, "after LM_SETITEM");
            ink_of("SysLink, the first off, the second visited", link, 120);
        }
        /* WM_SETTEXT. */
        r959_log[0] = 0;
        LRESULT st = SendMessageW(link, WM_SETTEXT, 0, (LPARAM)L"Plain, <a href=\"x\">one</a>.");
        GetWindowTextW(link, text, 300);
        printf("r959 l WM_SETTEXT %d: text \"%ls\"; told:%s\n", (int)st, text, r959_log);
        link_items(link, "after WM_SETTEXT");
        DestroyWindow(link);
    }
    DestroyWindow(parent);
}

/* ---- task dialogs ---- */

static WCHAR r959_text[4][2000];
static HWND links_found[4];
static int links_count;

static BOOL CALLBACK find_links(HWND hwnd, LPARAM lp) {
    WCHAR cls[64];
    (void)lp;
    GetClassNameW(hwnd, cls, 64);
    if (!lstrcmpiW(cls, L"SysLink") && links_count < 4)
        links_found[links_count++] = hwnd;
    return TRUE;
}

static void r959_words(WCHAR *out, int words, const WCHAR *word) {
    out[0] = 0;
    for (int i = 0; i < words; i++) {
        if (i)
            wcscat(out, L" ");
        wcscat(out, word);
    }
}

/* The dialogs' ticks: the hyperlinks pressed, a page navigated to. */
static int tick_959(void) {
    switch (scenario) {
    case 900:
        if (ticks == 2) {
            links_count = 0;
            EnumChildWindows(box, find_links, 0);
            printf(" SysLink windows: %d\n", links_count);
            for (int i = 0; i < links_count; i++) {
                HWND link = links_found[i];
                WCHAR text[200];
                GetWindowTextW(link, text, 200);
                int x, y;
                for (int item = 0; item < 3; item++) {
                    if (!link_spot(link, item, &x, &y))
                        continue;
                    seen[0] = 0;
                    SendMessageW(link, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, y));
                    printf(" link %d \"%ls\" item %d at %d,%d pressed: the callback saw%s; focus %s\n", i, text, item, x, y, seen, GetFocus() == link ? "in it" : "elsewhere");
                    seen[0] = 0;
                    SendMessageW(link, WM_LBUTTONUP, 0, MAKELPARAM(x, y));
                    printf(" link %d item %d released: the callback saw%s\n", i, item, seen);
                }
                seen[0] = 0;
                SetFocus(link);
                SendMessageW(link, WM_KEYDOWN, VK_TAB, 0);
                SendMessageW(link, WM_KEYDOWN, VK_RETURN, 0);
                SendMessageW(link, WM_KEYUP, VK_RETURN, 0);
                printf(" link %d: focused, Tab, Return: the callback saw%s; focus %s\n", i, seen, GetFocus() == link ? "in it" : "elsewhere");
            }
            seen[0] = 0;
        }
        if (ticks == 3) {
            /* Tab through the dialog: where the focus goes. */
            HWND f;
            printf(" Tab order:");
            for (int k = 0; k < 8; k++) {
                WCHAR c[64] = L"", t[64] = L"";
                f = GetFocus();
                if (f)
                    GetClassNameW(f, c, 64), GetWindowTextW(f, t, 64);
                printf(" \"%ls\" \"%.12ls\";", c, t);
                keybd_event(VK_TAB, 0, 0, 0);
                keybd_event(VK_TAB, 0, KEYEVENTF_KEYUP, 0);
                MSG m;
                while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE))
                    if (!IsDialogMessageW(box, &m)) {
                        TranslateMessage(&m);
                        DispatchMessageW(&m);
                    }
            }
            printf("\n");
        }
        return 4;
    case 9911:
    case 9912:
    case 9913:
    case 9917:
        return tick_991();
    case 10101:
    case 10102:
    case 10103:
    case 10104:
    case 10105:
    case 10106:
    case 10107:
    case 10108:
    case 10109:
    case 10110:
        return tick_1010();
    case 901:
    case 904:
        if (ticks == 2) {
            LRESULT a = SendMessageW(box, TDM_NAVIGATE_PAGE, 0, (LPARAM)page_two);
            printf(" TDM_NAVIGATE_PAGE answered %08lx; the callback so far:%s\n", (long)a, seen);
        }
        if (ticks == 3)
            dump("after TDM_NAVIGATE_PAGE");
        return 4;
    default:
        return 2;
    }
}

static void r959_dialogs(void) {
    static const TASKDIALOG_BUTTON radios[] = {{200, L"One"}, {201, L"Two"}, {202, L"Three"}, {203, L"Four"}, {204, L"Five"}, {205, L"Six"}, {206, L"Seven"}, {207, L"Eight"}, {208, L"Nine"}, {209, L"Ten"}, {210, L"Eleven"}, {211, L"Twelve"}};
    static TASKDIALOG_BUTTON links[4];
    static TASKDIALOGCONFIG second;
    UINT_PTR timer = SetTimer(0, 0, 100, tick);
    /* What each dialog is: kind, then a count. */
    static const struct { int kind, n; } cases[] = {
        {0, 0}, {1, 0}, {2, 0}, {3, 0}, {4, 0}, {5, 0},
#define SERIES(k) {k, 1}, {k, 2}, {k, 4}, {k, 6}, {k, 8}, {k, 10}, {k, 12}, {k, 14}, {k, 16}, {k, 18}, {k, 20}, {k, 22}, {k, 24}, {k, 26}, {k, 28}, {k, 30}, {k, 34}, {k, 38}, {k, 42}, {k, 46}, {k, 50}, {k, 55}, {k, 60}, {k, 70}, {k, 80}, {k, 90}, {k, 100}, {k, 120}
        SERIES(10), SERIES(11), SERIES(12), SERIES(13), SERIES(14), SERIES(15), SERIES(16), SERIES(17), SERIES(18), SERIES(19), SERIES(20),
        {21, 1}, {21, 2}, {21, 3}, {21, 4}, {21, 5}, {21, 6}, {21, 7}, {21, 8}, {21, 9}, {21, 10}, {21, 11}, {21, 12},
        {22, 1}, {22, 2}, {22, 3}, {22, 4}, {22, 5}, {22, 6}, {22, 7}, {22, 8}, {22, 9}, {22, 10}, {22, 11}, {22, 12},
        {23, 1}, {23, 2}, {23, 3}, {23, 4}, {23, 6}, {23, 8}, {23, 10}, {23, 12}, {23, 16}, {23, 20}, {23, 30}};
    static const char *const kinds[] = {
        "hyperlinks pressed with the mouse and keys", "TDM_NAVIGATE_PAGE to a page with radio buttons and a default one", "a progress bar above command links", "both progress bar flags",
        "TDM_NAVIGATE_PAGE to a page with TDF_NO_DEFAULT_RADIO_BUTTON", "a progress bar above command links, with an icon"};
    static const char *const series[] = {
        "content of N words", "content of N words, an icon", "TDF_SIZE_TO_CONTENT, content of N words", "TDF_SIZE_TO_CONTENT, content of N words, an icon", "a main instruction of N words",
        "command links, the first with a note of N words", "command links without icons, the first with a note of N words", "command links, the first's title N words", "command links, an icon, the first with a note of N words",
        "expanded by default, expanded information of N words", "expanded by default, an icon, expanded information of N words", "N radio buttons", "N radio buttons, an icon", "N command links, no notes"};
    for (unsigned i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        TASKDIALOGCONFIG c;
        int button = -1, radio = 77, kind = cases[i].kind, n = cases[i].n;
        BOOL verified = -1;
        memset(&c, 0, sizeof c);
        c.cbSize = sizeof c;
        c.pszWindowTitle = L"TaskProbe";
        c.pszMainInstruction = L"The main instruction";
        c.pfCallback = callback;
        scenario = kind < 10 ? 900 + kind : 950;
        brief = 1;
        int measured = -1;
        switch (kind) {
        case 0:
            c.dwFlags = TDF_ENABLE_HYPERLINKS;
            c.pszContent = L"Content with <a href=\"one\">the first link</a> and <A HREF=\"two\">another</A>, and <a>one without a target</a>.";
            c.pszFooter = L"With <a href=\"foot\">a footer link</a>.";
            c.dwCommonButtons = TDCBF_OK_BUTTON | TDCBF_CANCEL_BUTTON;
            break;
        case 1:
        case 4:
            c.pszContent = L"The first page.";
            c.pRadioButtons = radios, c.cRadioButtons = 2;
            memset(&second, 0, sizeof second);
            second.cbSize = sizeof second;
            second.pszWindowTitle = L"TaskProbe two";
            second.pszMainInstruction = L"The second page";
            second.pRadioButtons = radios + 2, second.cRadioButtons = 3, second.nDefaultRadioButton = kind == 1 ? 203 : 0;
            second.dwFlags = kind == 4 ? TDF_NO_DEFAULT_RADIO_BUTTON : 0;
            second.pfCallback = callback;
            page_two = &second;
            break;
        case 2:
        case 5:
            c.dwFlags = TDF_SHOW_PROGRESS_BAR | TDF_USE_COMMAND_LINKS;
            links[0].nButtonID = 100, links[0].pszButtonText = L"The first\nA note about the first.";
            links[1].nButtonID = 101, links[1].pszButtonText = L"The second";
            c.pButtons = links, c.cButtons = 2;
            if (kind == 5)
                c.pszMainIcon = TD_WARNING_ICON;
            break;
        case 3:
            c.dwFlags = TDF_SHOW_PROGRESS_BAR | TDF_SHOW_MARQUEE_PROGRESS_BAR;
            break;
        default: {
            int s = kind - 10;
            WCHAR *t = r959_text[0];
            r959_words(t, n, L"nnnn");
            measured = text_width(kind == 14 ? seg16 : message_font, t);
            if (s <= 3) {
                c.pszContent = t;
                if (s == 1 || s == 3)
                    c.pszMainIcon = TD_WARNING_ICON;
                if (s >= 2)
                    c.dwFlags = TDF_SIZE_TO_CONTENT;
            } else if (s == 4) {
                c.pszMainInstruction = t;
            } else if (s == 5 || s == 6 || s == 8) {
                swprintf(r959_text[1], 2000, L"The first\n%ls", t);
                links[0].nButtonID = 100, links[0].pszButtonText = r959_text[1];
                links[1].nButtonID = 101, links[1].pszButtonText = L"The second";
                c.pButtons = links, c.cButtons = 2;
                c.pszContent = L"The content of the dialog.";
                c.dwFlags = s == 6 ? TDF_USE_COMMAND_LINKS_NO_ICON : TDF_USE_COMMAND_LINKS;
                if (s == 8)
                    c.pszMainIcon = TD_WARNING_ICON;
            } else if (s == 7) {
                links[0].nButtonID = 100, links[0].pszButtonText = t;
                links[1].nButtonID = 101, links[1].pszButtonText = L"The second";
                c.pButtons = links, c.cButtons = 2;
                c.pszContent = L"The content of the dialog.";
                c.dwFlags = TDF_USE_COMMAND_LINKS;
                measured = text_width(seg16, t);
            } else if (s == 9 || s == 10) {
                c.pszContent = L"The content of the dialog.";
                c.pszExpandedInformation = t;
                c.dwFlags = TDF_EXPANDED_BY_DEFAULT;
                if (s == 10)
                    c.pszMainIcon = TD_WARNING_ICON;
            } else if (s == 11 || s == 12) {
                c.pRadioButtons = radios, c.cRadioButtons = n;
                if (s == 12)
                    c.pszMainIcon = TD_WARNING_ICON;
                measured = -1;
            } else {
                static WCHAR titles[4][40];
                TASKDIALOG_BUTTON *many = (TASKDIALOG_BUTTON *)calloc(n, sizeof *many);
                for (int k = 0; k < n; k++) {
                    many[k].nButtonID = 100 + k;
                    many[k].pszButtonText = titles[k & 3];
                    swprintf(titles[k & 3], 40, L"Link %d", k & 3);
                }
                c.pButtons = many, c.cButtons = n;
                c.dwFlags = TDF_USE_COMMAND_LINKS;
                measured = -1;
            }
            break;
        }
        }
        if (kind < 10)
            printf("r959 dialog %d, %s (flags %08x, common buttons %02x):\n", scenario, kinds[kind], (unsigned)c.dwFlags, (unsigned)c.dwCommonButtons);
        else
            printf("r959 dialog %d, %s, N %d, the text %d wide (flags %08x):\n", scenario, series[kind - 10], n, measured, (unsigned)c.dwFlags);
        seen[0] = 0, ticks = 0, box = 0;
        HRESULT hr = TaskDialogIndirect(&c, &button, &radio, &verified);
        printf(" returned %08lx, button %d, radio %d, verified %d after %d ticks; the callback saw%s\n", (long)hr, button, radio, verified, ticks, seen);
        if (kind == 23)
            free((void *)c.pButtons);
    }
    brief = 0;
    KillTimer(0, timer);
}

/* The second part of round 959 (part W): how wide a task dialog is made,
 * from dialogs whose height alone changes (N radio buttons, N lines of
 * one letter, N command links) and from wrapped texts of many lengths.
 * Each dialog: its client size and where its texts are. */
static void r959_widths(void) {
    static TASKDIALOG_BUTTON radios[40], links[20];
    static WCHAR names[40][16];
    static const char *const series[] = {
        "N radio buttons", "content of N lines of one letter", "content of N lines of one letter, an icon", "a main instruction of N lines of one letter", "N command links",
        "content of N lines of 30 n", "content of N lines of 30 n, an icon", "content of N words", "content of N words, an icon", "a main instruction of N words", "expanded by default, N words",
        "content of N lines of 12 n", "a footer of N lines of one letter", "content of N lines of one letter, no main instruction", "N radio buttons, content of 40 words"};
    static const int counts[] = {30, 44, 44, 30, 15, 30, 30, 0, 0, 0, 0, 30, 30, 44, 30};
    UINT_PTR timer = SetTimer(0, 0, 100, tick);
    for (int i = 0; i < 40; i++) {
        swprintf(names[i], 16, L"R%d", i);
        radios[i].nButtonID = 200 + i, radios[i].pszButtonText = names[i];
    }
    for (int i = 0; i < 20; i++)
        links[i].nButtonID = 100 + i, links[i].pszButtonText = names[i];
    for (unsigned s = 0; s < sizeof series / sizeof series[0]; s++) {
        int from = 1, to = counts[s], step = 1;
        if (!to)
            from = 40, to = 160, step = 2;
        for (int n = from; n <= to; n += step) {
            TASKDIALOGCONFIG c;
            int button = -1, radio = 77;
            BOOL verified = -1;
            WCHAR *t = r959_text[0];
            memset(&c, 0, sizeof c);
            c.cbSize = sizeof c;
            c.pszWindowTitle = L"TaskProbe";
            c.pszMainInstruction = L"The main instruction";
            c.pfCallback = callback;
            t[0] = 0;
            const WCHAR *unit = s == 5 || s == 6 ? L"nnnnnnnnnnnnnnnnnnnnnnnnnnnnnn" : s == 11 ? L"nnnnnnnnnnnn" : L"n";
            if (s == 7 || s == 8 || s == 9 || s == 10 || s == 14)
                r959_words(t, s == 14 ? 40 : n, L"nnnn");
            else
                for (int k = 0; k < n; k++) {
                    if (k)
                        wcscat(t, L"\n");
                    wcscat(t, unit);
                }
            switch (s) {
            case 0:
                c.pRadioButtons = radios, c.cRadioButtons = n;
                break;
            case 1:
            case 2:
            case 5:
            case 6:
            case 7:
            case 8:
            case 11:
                c.pszContent = t;
                if (s == 2 || s == 6 || s == 8)
                    c.pszMainIcon = TD_WARNING_ICON;
                break;
            case 3:
            case 9:
                c.pszMainInstruction = t;
                break;
            case 4:
                c.pButtons = links, c.cButtons = n;
                c.dwFlags = TDF_USE_COMMAND_LINKS;
                break;
            case 10:
                c.pszContent = L"The content of the dialog.";
                c.pszExpandedInformation = t;
                c.dwFlags = TDF_EXPANDED_BY_DEFAULT;
                break;
            case 12:
                c.pszFooter = t;
                break;
            case 13:
                c.pszMainInstruction = 0;
                c.pszContent = t;
                break;
            case 14:
                c.pszContent = t;
                c.pRadioButtons = radios, c.cRadioButtons = n;
                break;
            }
            printf("r959 w %s, N %d:", series[s], n);
            scenario = 951, seen[0] = 0, ticks = 0, box = 0;
            brief = 2;
            TaskDialogIndirect(&c, &button, &radio, &verified);
        }
    }
    brief = 0;
    KillTimer(0, timer);
}

static void round959(int only_widths, int widths) {
    LOGFONTW lf;
    NONCLIENTMETRICSW ncm;
    memset(&lf, 0, sizeof lf);
    wcscpy(lf.lfFaceName, L"Segoe UI");
    lf.lfHeight = -16;
    seg16 = CreateFontIndirectW(&lf);
    lf.lfHeight = -12;
    seg12 = CreateFontIndirectW(&lf);
    memset(&ncm, 0, sizeof ncm);
    ncm.cbSize = sizeof ncm;
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
    message_font = CreateFontIndirectW(&ncm.lfMessageFont);
    if (!only_widths) {
        r959_buttons();
        r959_link();
        r959_dialogs();
    }
    if (widths)
        r959_widths();
}

/* ---- round 991 and 992 (#991, #992) ---- */

/* Each SysLink's focused link, by the focus: "class id link". */
static void focus_line(HWND dlg) {
    HWND f = GetFocus();
    WCHAR c[64] = L"", t[64] = L"";
    int item = -1;
    if (f) {
        GetClassNameW(f, c, 64), GetWindowTextW(f, t, 64);
        if (!lstrcmpiW(c, L"SysLink"))
            for (int i = 0; i < 6; i++) {
                LITEM it;
                memset(&it, 0, sizeof it);
                it.mask = LIF_ITEMINDEX | LIF_STATE;
                it.iLink = i;
                it.stateMask = LIS_FOCUSED;
                if (SendMessageW(f, LM_GETITEM, 0, (LPARAM)&it) && (it.state & LIS_FOCUSED))
                    item = i;
            }
    }
    printf(" \"%ls\" %d \"%.10ls\" link %d;", c, f ? GetDlgCtrlID(f) : -1, t, item);
    (void)dlg;
}

/* WM_GETDLGCODE of the focused SysLink with the MSG of a Tab, a
 * Shift+Tab (the key state set) and a Return keydown in lParam. */
static void dlgcode_line(void) {
    HWND f = GetFocus();
    WCHAR c[64] = L"";
    if (!f)
        return;
    GetClassNameW(f, c, 64);
    if (lstrcmpiW(c, L"SysLink"))
        return;
    MSG tab = {f, WM_KEYDOWN, VK_TAB, 0x000F0001}, ret = {f, WM_KEYDOWN, VK_RETURN, 0x001C0001}, ch = {f, WM_CHAR, 9, 0x000F0001};
    LRESULT a = SendMessageW(f, WM_GETDLGCODE, VK_TAB, (LPARAM)&tab);
    BYTE keys[256];
    GetKeyboardState(keys);
    BYTE was = keys[VK_SHIFT];
    keys[VK_SHIFT] = 0x80;
    SetKeyboardState(keys);
    LRESULT b = SendMessageW(f, WM_GETDLGCODE, VK_TAB, (LPARAM)&tab);
    keys[VK_SHIFT] = was;
    SetKeyboardState(keys);
    LRESULT d = SendMessageW(f, WM_GETDLGCODE, VK_RETURN, (LPARAM)&ret), e = SendMessageW(f, WM_GETDLGCODE, 9, (LPARAM)&ch), g = SendMessageW(f, WM_GETDLGCODE, 0, 0);
    printf(" [WM_GETDLGCODE: Tab %lx, Shift+Tab %lx, Return %lx, Tab's WM_CHAR %lx, none %lx]", (long)a, (long)b, (long)d, (long)e, (long)g);
}

static void pump_dialog(HWND dlg) {
    MSG m;
    for (int k = 0; k < 4; k++) {
        while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE))
            if (!IsDialogMessageW(dlg, &m)) {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        Sleep(15);
    }
}

static void key_press(WORD vk, int shift) {
    if (shift)
        keybd_event(VK_SHIFT, 0, 0, 0);
    keybd_event((BYTE)vk, 0, 0, 0);
    keybd_event((BYTE)vk, 0, KEYEVENTF_KEYUP, 0);
    if (shift)
        keybd_event(VK_SHIFT, 0, KEYEVENTF_KEYUP, 0);
}

/* Tab (or Shift+Tab) `n` times through `dlg`, the focus before each. */
static void tab_walk(HWND dlg, const char *what, int n, int shift, int codes) {
    printf("r991 %s:", what);
    for (int k = 0; k <= n; k++) {
        focus_line(dlg);
        if (codes)
            dlgcode_line();
        if (k == n)
            break;
        r959_log[0] = 0;
        key_press(VK_TAB, shift);
        pump_dialog(dlg);
        if (r959_log[0])
            printf(" told:%s;", r959_log);
    }
    printf("\n");
}

static INT_PTR CALLBACK r991_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    (void)hwnd;
    if (msg == WM_INITDIALOG)
        return TRUE;
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lp;
        if (h->code == NM_CLICK)
            nmlink_note("NM_CLICK", lp);
        else if (h->code == NM_RETURN)
            nmlink_note("NM_RETURN", lp);
        else
            r959_note(" WM_NOTIFY(%d from %d)", (int)h->code, (int)h->idFrom);
        return TRUE;
    }
    if (msg == WM_COMMAND) {
        r959_note(" WM_COMMAND(%lx)", (unsigned long)wp);
        return TRUE;
    }
    return FALSE;
}

/* A plain dialog of a button, a SysLink of three links (WS_TABSTOP),
 * one of two (no WS_TABSTOP), a button: Tab and Shift+Tab through it
 * under IsDialogMessage, and Return on a focused link. */
static void r991_plain(void) {
    static const WCHAR THREE[] = L"Three: <a href=\"one\">first</a>, <a href=\"two\">second</a> and <a href=\"three\">third</a>.";
    static const WCHAR TWO[] = L"Two: <a href=\"four\">fourth</a> and <a href=\"five\">fifth</a>.";
    static WORD tpl[64];
    memset(tpl, 0, sizeof tpl);
    DLGTEMPLATE *t = (DLGTEMPLATE *)tpl;
    t->style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE | DS_MODALFRAME;
    t->cx = 220, t->cy = 120, t->x = 20, t->y = 20;
    HWND dlg = CreateDialogIndirectParamW(inst, t, 0, r991_proc, 0);
    if (!dlg) {
        printf("r991 plain: no dialog (%lu)\n", GetLastError());
        return;
    }
    HFONT f = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    HWND a = CreateWindowExW(0, L"Button", L"A", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON, 10, 10, 60, 24, dlg, (HMENU)10, inst, 0);
    HWND l1 = CreateWindowExW(0, L"SysLink", THREE, WS_CHILD | WS_VISIBLE | WS_TABSTOP, 10, 40, 300, 20, dlg, (HMENU)11, inst, 0);
    HWND l2 = CreateWindowExW(0, L"SysLink", TWO, WS_CHILD | WS_VISIBLE, 10, 64, 300, 20, dlg, (HMENU)12, inst, 0);
    HWND b = CreateWindowExW(0, L"Button", L"B", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON, 10, 90, 60, 24, dlg, (HMENU)13, inst, 0);
    SendMessageW(a, WM_SETFONT, (WPARAM)f, 0), SendMessageW(b, WM_SETFONT, (WPARAM)f, 0), SendMessageW(l1, WM_SETFONT, (WPARAM)f, 0), SendMessageW(l2, WM_SETFONT, (WPARAM)f, 0);
    printf("r991 plain: styles: A %08lx, three %08lx, two %08lx, B %08lx\n", (long)GetWindowLongW(a, GWL_STYLE), (long)GetWindowLongW(l1, GWL_STYLE), (long)GetWindowLongW(l2, GWL_STYLE),
           (long)GetWindowLongW(b, GWL_STYLE));
    SetForegroundWindow(dlg);
    pump_dialog(dlg);
    SetFocus(a);
    pump_dialog(dlg);
    tab_walk(dlg, "plain, Tab from A", 10, 0, 1);
    SetFocus(b);
    pump_dialog(dlg);
    tab_walk(dlg, "plain, Shift+Tab from B", 10, 1, 1);
    /* The second SysLink (no WS_TABSTOP) given the focus: Tab on. */
    SetFocus(l2);
    pump_dialog(dlg);
    tab_walk(dlg, "plain, Tab from the SysLink without WS_TABSTOP", 4, 0, 1);
    /* Return on each link of the first. */
    for (int item = 0; item < 3; item++) {
        SetFocus(a);
        pump_dialog(dlg);
        for (int k = 0; k <= item; k++) {
            key_press(VK_TAB, 0);
            pump_dialog(dlg);
        }
        printf("r991 plain, Return:");
        focus_line(dlg);
        r959_log[0] = 0;
        key_press(VK_RETURN, 0);
        pump_dialog(dlg);
        printf(" told:%s;", r959_log);
        focus_line(dlg);
        printf("\n");
    }
    /* Return on the link focused with a press of the mouse, WM_KEYDOWN sent. */
    SetFocus(l1);
    r959_log[0] = 0;
    SendMessageW(l1, WM_KEYDOWN, VK_RETURN, 0x001C0001);
    printf("r991 plain, WM_KEYDOWN Return sent to the focused SysLink: answered, told:%s\n", r959_log);
    DestroyWindow(dlg);
}

static HWND visible_bar;

static BOOL CALLBACK find_bar(HWND hwnd, LPARAM lp) {
    WCHAR cls[64];
    RECT r;
    (void)lp;
    GetClassNameW(hwnd, cls, 64);
    GetWindowRect(hwnd, &r);
    if (!lstrcmpiW(cls, L"ScrollBar") && r.right > r.left && r.bottom > r.top && !visible_bar)
        visible_bar = hwnd;
    return TRUE;
}

static void bar_line(const char *when) {
    SCROLLINFO si;
    memset(&si, 0, sizeof si);
    si.cbSize = sizeof si;
    si.fMask = SIF_ALL;
    GetScrollInfo(visible_bar, SB_CTL, &si);
    printf(" the scroll bar %s: min %d, max %d, page %u, pos %d, track %d\n", when, si.nMin, si.nMax, si.nPage, si.nPos, si.nTrackPos);
}

static int tick_991(void) {
    if (scenario != 9911) {
        /* Too high: the scroll bar's range, then a line and a page down. */
        if (ticks == 2) {
            visible_bar = 0;
            EnumChildWindows(box, find_bar, 0);
            if (!visible_bar) {
                printf(" no scroll bar\n");
                return 2;
            }
            bar_line("as opened");
            SendMessageW(GetParent(visible_bar), WM_VSCROLL, SB_LINEDOWN, (LPARAM)visible_bar);
            bar_line("after SB_LINEDOWN");
            accessible(0);
            SendMessageW(GetParent(visible_bar), WM_VSCROLL, SB_PAGEDOWN, (LPARAM)visible_bar);
            bar_line("after SB_PAGEDOWN");
            SendMessageW(GetParent(visible_bar), WM_VSCROLL, SB_BOTTOM, (LPARAM)visible_bar);
            bar_line("after SB_BOTTOM");
            accessible(0);
        }
        return 3;
    }
    if (ticks == 2) {
        SetForegroundWindow(box);
        pump_dialog(box);
        tab_walk(box, "task dialog, Tab from the start", 9, 0, 1);
        tab_walk(box, "task dialog, Shift+Tab on", 9, 1, 0);
    }
    if (ticks == 3) {
        /* Tab to each link in turn, then Return. */
        for (int target = 0; target < 4; target++) {
            int found = 0;
            for (int k = 0; k < 12 && !found; k++) {
                HWND f = GetFocus();
                WCHAR c[64] = L"";
                if (f)
                    GetClassNameW(f, c, 64);
                if (!lstrcmpiW(c, L"SysLink")) {
                    int n = 0;
                    for (int i = 0; i < 6; i++) {
                        LITEM it;
                        memset(&it, 0, sizeof it);
                        it.mask = LIF_ITEMINDEX | LIF_STATE;
                        it.iLink = i;
                        it.stateMask = LIS_FOCUSED;
                        if (SendMessageW(f, LM_GETITEM, 0, (LPARAM)&it) && (it.state & LIS_FOCUSED))
                            found = target == 3 ? (n == 0 && GetWindowTextLengthW(f) < 40) : (n == target && GetWindowTextLengthW(f) > 40), n++;
                        else if (SendMessageW(f, LM_GETITEM, 0, (LPARAM)&it))
                            n++;
                    }
                }
                if (!found) {
                    key_press(VK_TAB, 0);
                    pump_dialog(box);
                }
            }
            printf("r991 task dialog, Return on link %d (%s):", target, found ? "found" : "not found");
            focus_line(box);
            seen[0] = 0;
            key_press(VK_RETURN, 0);
            pump_dialog(box);
            printf(" the callback saw%s;", seen);
            focus_line(box);
            printf("\n");
        }
    }
    return 4;
}

/* Task dialogs taller than the screen (#991) and every height from 190
 * to 760 (#992): main instruction lines, content lines, radio buttons. */
static void r991_dialogs(void) {
    static TASKDIALOG_BUTTON radios[40], links[20];
    static WCHAR names[40][16];
    UINT_PTR timer = SetTimer(0, 0, 100, tick);
    for (int i = 0; i < 40; i++) {
        swprintf(names[i], 16, L"R%d", i);
        radios[i].nButtonID = 200 + i, radios[i].pszButtonText = names[i];
    }
    for (int i = 0; i < 20; i++)
        links[i].nButtonID = 100 + i, links[i].pszButtonText = names[i];
    int button = -1, radio = 77;
    BOOL verified = -1;
    TASKDIALOGCONFIG c;
    /* Dialog 9911: Tab through hyperlinks. */
    memset(&c, 0, sizeof c);
    c.cbSize = sizeof c;
    c.pszWindowTitle = L"TaskProbe";
    c.pszMainInstruction = L"The main instruction";
    c.pszContent = L"Content with <a href=\"one\">the first link</a> and <A HREF=\"two\">another</A>, and <a>one without a target</a>.";
    c.pszFooter = L"With <a href=\"foot\">a footer link</a>.";
    c.dwFlags = TDF_ENABLE_HYPERLINKS;
    c.dwCommonButtons = TDCBF_OK_BUTTON | TDCBF_CANCEL_BUTTON;
    c.pfCallback = callback;
    printf("r991 dialog 9911, Tab and Return through hyperlinks:\n");
    scenario = 9911, seen[0] = 0, ticks = 0, box = 0, brief = 1;
    TaskDialogIndirect(&c, &button, &radio, &verified);
    printf(" returned button %d\n", button);
    /* Dialogs 9912-9916: too high for the screen. */
    for (int k = 0; k < 5; k++) {
        WCHAR *t = r959_text[0];
        t[0] = 0;
        memset(&c, 0, sizeof c);
        c.cbSize = sizeof c;
        c.pszWindowTitle = L"TaskProbe";
        c.pszMainInstruction = L"The main instruction";
        c.pfCallback = callback;
        c.pszFooter = k == 4 ? L"The footer" : 0;
        int lines = k == 0 ? 60 : k == 3 ? 30 : k == 4 ? 50 : 0;
        for (int i = 0; i < lines; i++) {
            if (i)
                wcscat(t, L"\n");
            wcscat(t, i == 0 ? L"first" : i == lines - 1 ? L"last" : L"n");
        }
        if (lines)
            c.pszContent = t;
        if (k == 1 || k == 3)
            c.pRadioButtons = radios, c.cRadioButtons = k == 1 ? 34 : 20;
        if (k == 2)
            c.pButtons = links, c.cButtons = 20, c.dwFlags = TDF_USE_COMMAND_LINKS;
        if (k == 4)
            c.pszVerificationText = L"Verify", c.dwCommonButtons = TDCBF_OK_BUTTON | TDCBF_CANCEL_BUTTON;
        static const char *const what[] = {"content of 60 lines", "34 radio buttons", "20 command links", "content of 30 lines and 20 radio buttons", "content of 50 lines, a footer, a verification box, OK and Cancel"};
        printf("r991 dialog %d, %s:\n", 9912 + k, what[k]);
        scenario = 9912 + k, seen[0] = 0, ticks = 0, box = 0, brief = 0;
        TaskDialogIndirect(&c, &button, &radio, &verified);
    }
    for (int k = 0; k < 2; k++) {
        WCHAR *t = r959_text[0];
        t[0] = 0;
        memset(&c, 0, sizeof c);
        c.cbSize = sizeof c;
        c.pszWindowTitle = L"TaskProbe";
        c.pszMainInstruction = L"The main instruction";
        c.pfCallback = callback;
        int lines = k == 0 ? 1 : 60;
        for (int i = 0; i < lines; i++) {
            if (i)
                wcscat(t, L"\n");
            wcscat(t, i == 0 ? L"first" : i == lines - 1 ? L"last" : L"n");
        }
        c.pszContent = t;
        if (k == 0)
            c.pRadioButtons = radios, c.cRadioButtons = 34;
        else
            c.pszMainIcon = TD_WARNING_ICON;
        printf("r991 dialog %d, %s:\n", 9917 + k, k == 0 ? "content of a line and 34 radio buttons" : "an icon and content of 60 lines");
        scenario = 9917 + k, seen[0] = 0, ticks = 0, box = 0, brief = 0;
        TaskDialogIndirect(&c, &button, &radio, &verified);
    }
    if (getenv("R991_ONLY"))
        goto out;
    /* #992: heights. */
    static char done_h[1000];
    memset(done_h, 0, sizeof done_h);
    for (int m = 1; m <= 3; m++)
        for (int n = 0; n <= 44; n++)
            for (int r = 0; r <= 30; r++) {
                int h = 81 + 21 * m + 15 * n + (r ? 10 + 22 * r : 0);
                if (h < 190 || h > 760 || done_h[h])
                    continue;
                done_h[h] = 1;
                WCHAR *t = r959_text[0], *mt = r959_text[1];
                t[0] = 0, mt[0] = 0;
                for (int i = 0; i < n; i++) {
                    if (i)
                        wcscat(t, L"\n");
                    wcscat(t, L"n");
                }
                for (int i = 0; i < m; i++) {
                    if (i)
                        wcscat(mt, L"\n");
                    wcscat(mt, L"n");
                }
                memset(&c, 0, sizeof c);
                c.cbSize = sizeof c;
                c.pszWindowTitle = L"TaskProbe";
                c.pszMainInstruction = mt;
                c.pszContent = n ? t : 0;
                c.pfCallback = callback;
                if (r)
                    c.pRadioButtons = radios, c.cRadioButtons = r;
                printf("r992 h main %d, content %d, radios %d:", m, n, r);
                scenario = 9920, seen[0] = 0, ticks = 0, box = 0, brief = 3;
                TaskDialogIndirect(&c, &button, &radio, &verified);
            }
out:
    brief = 0;
    KillTimer(0, timer);
}

/* ---- round 1010 (#1010), part "X" ----
 * Task dialogs too high for the work area, beyond round 991: content
 * with hyperlinks (a SysLink) scrolled in its panel, expanded
 * information (TDF_EXPANDED_BY_DEFAULT) too high in the content area
 * and in the footer's, and content panels only a few pixels high. */
static void r1010_state(const char *when) {
    bar_line(when);
    EnumChildWindows(box, child_line, 0);
    accessible(0);
}

static int tick_1010(void) {
    if (scenario == 10110) {
        /* The series: where the scroll bar is, and its range. */
        if (ticks == 1) {
            RECT c, b;
            GetClientRect(box, &c);
            visible_bar = 0;
            EnumChildWindows(box, find_bar, 0);
            if (!visible_bar) {
                printf(" client %ld x %ld, no scroll bar\n", c.right, c.bottom);
                return 2;
            }
            GetWindowRect(visible_bar, &b);
            MapWindowPoints(0, box, (POINT *)&b, 2);
            printf(" client %ld x %ld, the scroll bar (%ld,%ld)-(%ld,%ld);", c.right, c.bottom, b.left, b.top, b.right, b.bottom);
            bar_line("as opened");
        }
        return 2;
    }
    if (ticks == 2) {
        visible_bar = 0;
        EnumChildWindows(box, find_bar, 0);
        if (!visible_bar) {
            printf(" no scroll bar\n");
            accessible(0);
            return 3;
        }
        HWND sink = GetParent(visible_bar);
        bar_line("as opened");
        if (scenario == 10101)
            ink();
        SendMessageW(sink, WM_VSCROLL, SB_LINEDOWN, (LPARAM)visible_bar);
        r1010_state("after SB_LINEDOWN");
        if (scenario == 10101)
            ink();
        SendMessageW(sink, WM_VSCROLL, SB_PAGEDOWN, (LPARAM)visible_bar);
        bar_line("after SB_PAGEDOWN");
        SendMessageW(sink, WM_VSCROLL, SB_BOTTOM, (LPARAM)visible_bar);
        r1010_state("after SB_BOTTOM");
        if (scenario == 10101) {
            ink();
            /* Back to the top, then Tab through the links: does the
             * panel scroll to the focused one? */
            SendMessageW(sink, WM_VSCROLL, SB_TOP, (LPARAM)visible_bar);
            bar_line("after SB_TOP");
            SetForegroundWindow(box);
            pump_dialog(box);
            for (int k = 0; k < 6; k++) {
                key_press(VK_TAB, 0);
                pump_dialog(box);
                printf(" Tab %d:", k + 1);
                focus_line(box);
                printf("\n");
                bar_line("then");
            }
            EnumChildWindows(box, child_line, 0);
        }
    }
    return 3;
}

static void r1010_dialogs(void) {
    static TASKDIALOG_BUTTON radios[40];
    static WCHAR names[40][16];
    static WCHAR text[4000], more[4000];
    UINT_PTR timer = SetTimer(0, 0, 100, tick);
    for (int i = 0; i < 40; i++) {
        swprintf(names[i], 16, L"R%d", i);
        radios[i].nButtonID = 200 + i, radios[i].pszButtonText = names[i];
    }
    /* What each dialog is: hyperlinks, expanded lines, the footer area,
     * content lines, radio buttons, main instruction lines. */
    static const struct { int links, expanded, footer, lines, radios, main; const char *what; } cases[] = {
        {1, 0, 0, 60, 0, 1, "hyperlinks, content of 60 lines with links on the first, the 30th and the last"},
        {0, 60, 0, 1, 0, 1, "expanded by default, content of a line, expanded information of 60 lines"},
        {0, 60, 1, 1, 0, 1, "expanded by default in the footer area, content of a line, expanded information of 60 lines"},
        {0, 60, 0, 0, 0, 1, "expanded by default, no content, expanded information of 60 lines"},
        {0, 0, 0, 40, 23, 1, "content of 40 lines, 23 radio buttons"},
        {0, 0, 0, 40, 24, 1, "content of 40 lines, 24 radio buttons"},
        {0, 0, 0, 40, 25, 1, "content of 40 lines, 25 radio buttons"},
        {0, 0, 0, 40, 24, 2, "content of 40 lines, 24 radio buttons, a main instruction of 2 lines"},
        {0, 0, 0, 40, 25, 2, "content of 40 lines, 25 radio buttons, a main instruction of 2 lines"},
    };
    for (unsigned k = 0; k < sizeof cases / sizeof cases[0]; k++) {
        TASKDIALOGCONFIG c;
        int button = -1, radio = 77;
        BOOL verified = -1;
        memset(&c, 0, sizeof c);
        c.cbSize = sizeof c;
        c.pszWindowTitle = L"TaskProbe";
        c.pszMainInstruction = cases[k].main == 2 ? L"The main\ninstruction" : L"The main instruction";
        c.pfCallback = callback;
        text[0] = 0;
        for (int i = 0; i < cases[k].lines; i++) {
            if (i)
                wcscat(text, L"\n");
            if (cases[k].links && (i == 0 || i == 29 || i == cases[k].lines - 1)) {
                WCHAR one[64];
                swprintf(one, 64, L"<a href=\"l%d\">link %d</a>", i, i);
                wcscat(text, one);
            } else
                wcscat(text, i == 0 ? L"first" : i == cases[k].lines - 1 ? L"last" : L"n");
        }
        if (cases[k].lines)
            c.pszContent = text;
        if (cases[k].links)
            c.dwFlags |= TDF_ENABLE_HYPERLINKS;
        if (cases[k].expanded) {
            more[0] = 0;
            for (int i = 0; i < cases[k].expanded; i++) {
                if (i)
                    wcscat(more, L"\n");
                wcscat(more, i == 0 ? L"top" : i == cases[k].expanded - 1 ? L"end" : L"x");
            }
            c.pszExpandedInformation = more;
            c.dwFlags |= TDF_EXPANDED_BY_DEFAULT | (cases[k].footer ? TDF_EXPAND_FOOTER_AREA : 0);
        }
        if (cases[k].radios)
            c.pRadioButtons = radios, c.cRadioButtons = cases[k].radios;
        printf("r1010 dialog %d, %s:\n", 10101 + k, cases[k].what);
        scenario = 10101 + k, seen[0] = 0, ticks = 0, box = 0, brief = 0;
        TaskDialogIndirect(&c, &button, &radio, &verified);
    }
    /* Series: content of 40 or 4 lines, a main instruction of 2 + k
     * lines and 24 - k radio buttons: the panel the content would
     * scroll in 20 + k high (a line of the main instruction 21, a radio
     * button 22). */
    for (int lines = 40; lines >= 4; lines -= 36)
        for (int k = 0; k <= 21; k++) {
            static WCHAR mt[400];
            TASKDIALOGCONFIG c;
            int button = -1, radio = 77;
            BOOL verified = -1;
            memset(&c, 0, sizeof c);
            c.cbSize = sizeof c;
            c.pszWindowTitle = L"TaskProbe";
            c.pfCallback = callback;
            mt[0] = 0;
            for (int i = 0; i < 2 + k; i++)
                wcscat(mt, i ? L"\nm" : L"m");
            c.pszMainInstruction = mt;
            text[0] = 0;
            for (int i = 0; i < lines; i++)
                wcscat(text, i ? L"\nn" : L"n");
            c.pszContent = text;
            c.pRadioButtons = radios, c.cRadioButtons = 24 - k;
            printf("r1010 series: content %d lines, main instruction %d lines, %d radio buttons:", lines, 2 + k, 24 - k);
            scenario = 10110, seen[0] = 0, ticks = 0, box = 0, brief = 3;
            TaskDialogIndirect(&c, &button, &radio, &verified);
        }
    brief = 0;
    KillTimer(0, timer);
}

static DWORD watchdog_ms = 240000;

static DWORD WINAPI watchdog(void *arg) {
    (void)arg;
    Sleep(watchdog_ms);
    printf("the probe did not finish in %lu s (dialog %d, tick %d)\n", watchdog_ms / 1000, scenario, ticks);
    fflush(stdout);
    ExitProcess(99);
    return 0;
}

int main(int argc, char **argv) {
    WCHAR path[MAX_PATH];
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 2 && (strchr(argv[2], '9') || strchr(argv[2], 'W') || strchr(argv[2], 'T') || strchr(argv[2], 'X')))
        watchdog_ms = 900000;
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
    if (strchr(parts, '9') || strchr(parts, 'W'))
        round959(!strchr(parts, '9'), strchr(parts, 'W') != 0);
    if (strchr(parts, 'T')) {
        r991_plain();
        r991_dialogs();
    }
    if (strchr(parts, 'X'))
        r1010_dialogs();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
