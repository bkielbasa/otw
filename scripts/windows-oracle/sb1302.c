/* A status bar's SBT_OWNERDRAW part (#1302).
 *
 * SB_SETTEXT with SBT_OWNERDRAW gives a part a value instead of a text;
 * the bar's parent draws it (WM_DRAWITEM). This prints every
 * DRAWITEMSTRUCT field the parent is given (and WM_DRAWITEM's wParam),
 * the state of its hDC (font, colours, background mode, text alignment,
 * clip box, origins) and, when the bar is printed into a bitmap
 * (WM_PRINTCLIENT, PRF_CLIENT, the bitmap magenta before), what the bar
 * has already drawn when the parent is asked (its own part, the parts
 * after it, its icon, the grip) and what it draws after (the parent
 * fills rcItem green: is the icon over it?). Then when WM_DRAWITEM is
 * sent: SB_SETTEXT itself, each paint, only an invalid part, the same
 * value set again, WM_PRINTCLIENT, WM_PAINT with a DC; the order of two
 * owner-drawn parts; the parent leaving the DC changed (does the next
 * part's text take it?); SBT_NOBORDERS and SBT_POPOUT with it; simple
 * mode (255); SB_SETTEXTA; SB_GETTEXT(A/W) and SB_GETTEXTLENGTH(A/W);
 * WM_SETFONT; and whether its tooltip counts it as cut off.
 *
 *   cl /nologo /W3 sb1302.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *   cl /nologo /W3 /DTB_V6 /Fesb1302v6.exe sb1302.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *
 * Run from scripts/windows-oracle (the fonts are ..\..\fonts). Without
 * TB_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef TB_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top, bar;
static HICON icon16;
static HFONT dejavu;
static char notes[8192];
static int drawn;
/* What the parent does in WM_DRAWITEM: 0 nothing, 1 fill rcItem green,
 * 2 leave the DC with a green text colour, an opaque blue background
 * and DejaVu Sans selected. */
static int action;
/* The DC WM_PRINTCLIENT or WM_PAINT is given (0: the bar paints). */
static HDC given;
static int verbose = 1;

#define MAGENTA 0xFF00FF

static void note(const char *format, ...) {
    va_list args;
    va_start(args, format);
    size_t used = strlen(notes);
    vsnprintf(notes + used, sizeof notes - used, format, args);
    va_end(args);
}

static const char *colour_name(COLORREF c, char *buf) {
    if (c == CLR_INVALID) return "CLR_INVALID";
    if (c == GetSysColor(COLOR_BTNTEXT)) sprintf(buf, "%06lx BTNTEXT", (unsigned long)c);
    else if (c == GetSysColor(COLOR_BTNFACE)) sprintf(buf, "%06lx BTNFACE", (unsigned long)c);
    else if (c == GetSysColor(COLOR_WINDOW)) sprintf(buf, "%06lx WINDOW", (unsigned long)c);
    else sprintf(buf, "%06lx", (unsigned long)c);
    return buf;
}

static const char *font_name(HGDIOBJ f, char *buf) {
    if (f == (HGDIOBJ)SendMessageW(bar, WM_GETFONT, 0, 0) && f) return "the bar's (WM_GETFONT)";
    if (f == GetStockObject(SYSTEM_FONT)) return "SYSTEM_FONT";
    if (f == GetStockObject(DEFAULT_GUI_FONT)) return "DEFAULT_GUI_FONT";
    if (f == dejavu) return "dejavu";
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    GetObjectW(f, sizeof lf, &lf);
    sprintf(buf, "other %ls %ld", lf.lfFaceName, (long)lf.lfHeight);
    return buf;
}

static void rect_of(int part, RECT *r) {
    memset(r, 0, sizeof *r);
    SendMessageW(bar, SB_GETRECT, part, (LPARAM)r);
}

static void pixel(const char *what, HDC dc, int x, int y) {
    COLORREF c = GetPixel(dc, x, y);
    if (c == MAGENTA) note(" %s (%d, %d) not yet", what, x, y);
    else note(" %s (%d, %d) %06lx", what, x, y, (unsigned long)c);
}

static void on_drawitem(WPARAM wp, DRAWITEMSTRUCT *d) {
    drawn++;
    char a[64], b[64], f[96];
    note("    WM_DRAWITEM wParam %llu: CtlType %u, CtlID %u, itemID %u, itemAction %u, itemState %x, hwndItem %s, itemData %llx, rcItem (%d, %d, %d, %d)",
         (unsigned long long)wp, d->CtlType, d->CtlID, d->itemID, d->itemAction, d->itemState,
         d->hwndItem == bar ? "the bar" : d->hwndItem == top ? "the parent" : "other", (unsigned long long)d->itemData, (int)d->rcItem.left,
         (int)d->rcItem.top, (int)d->rcItem.right, (int)d->rcItem.bottom);
    if (verbose) {
        RECT clip;
        int kind = GetClipBox(d->hDC, &clip);
        HRGN rgn = CreateRectRgn(0, 0, 0, 0);
        int has = GetClipRgn(d->hDC, rgn);
        DeleteObject(rgn);
        POINT wo, vo;
        GetWindowOrgEx(d->hDC, &wo);
        GetViewportOrgEx(d->hDC, &vo);
        HWND from = WindowFromDC(d->hDC);
        note("; hDC %s, type %lu, font %s, text %s, bk %s, bk mode %d, align %u, clip box %d (%d, %d, %d, %d), clip region %d, window org (%ld, %ld), viewport org (%ld, %ld)",
             given && d->hDC == given ? "the given DC" : from == bar ? "the bar's" : from ? "another window's" : "no window's", (unsigned long)GetObjectType(d->hDC),
             font_name(GetCurrentObject(d->hDC, OBJ_FONT), f), colour_name(GetTextColor(d->hDC), a), colour_name(GetBkColor(d->hDC), b), GetBkMode(d->hDC),
             GetTextAlign(d->hDC), kind, (int)clip.left, (int)clip.top, (int)clip.right, (int)clip.bottom, has, (long)wo.x, (long)wo.y, (long)vo.x, (long)vo.y);
        if (given && d->hDC == given) {
            RECT own, next, cr;
            rect_of(d->itemID == 255 ? 0 : (int)d->itemID, &own);
            rect_of(d->itemID == 255 ? 1 : (int)d->itemID + 1, &next);
            GetClientRect(bar, &cr);
            int mid = (d->rcItem.top + d->rcItem.bottom) / 2;
            note(";");
            pixel("inside", d->hDC, (d->rcItem.left + d->rcItem.right) / 2 + 40, mid);
            pixel("rcItem's left", d->hDC, d->rcItem.left, mid);
            pixel("own edge", d->hDC, own.left, mid);
            pixel("own bottom", d->hDC, (own.left + own.right) / 2 + 40, own.bottom - 1);
            pixel("icon", d->hDC, own.left + 10, mid);
            if (next.right > next.left)
                pixel("next part's edge", d->hDC, next.left, mid);
            pixel("grip", d->hDC, cr.right - 4, cr.bottom - 4);
            pixel("bar's top", d->hDC, own.left + 100, 0);
        }
    }
    note("\n");
    if (action == 1) {
        HBRUSH green = CreateSolidBrush(0x00FF00);
        FillRect(d->hDC, &d->rcItem, green);
        DeleteObject(green);
    } else if (action == 2) {
        SetTextColor(d->hDC, 0x00FF00);
        SetBkColor(d->hDC, 0xFF0000);
        SetBkMode(d->hDC, OPAQUE);
        if (dejavu)
            SelectObject(d->hDC, dejavu);
    }
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DRAWITEM) {
        on_drawitem(wp, (DRAWITEMSTRUCT *)lp);
        return TRUE;
    }
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lp;
        if ((int)h->code == (int)TTN_GETDISPINFOW)
            note("    asked\n");
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(240000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

/* A square icon: red inside, its edge blue, opaque. */
static HICON make_icon(int size) {
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = size;
    bi.bmiHeader.biHeight = -size;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits = 0;
    HDC dc = GetDC(0);
    HBITMAP colour = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    ReleaseDC(0, dc);
    for (int y = 0; y < size; y++)
        for (int x = 0; x < size; x++)
            bits[y * size + x] = (x == 0 || y == 0 || x == size - 1 || y == size - 1) ? 0xFF0000FF : 0xFFFF0000;
    BYTE *zeros = calloc(size * size, 1);
    HBITMAP mask = CreateBitmap(size, size, 1, 1, zeros);
    ICONINFO ii = {TRUE, 0, 0, mask, colour};
    HICON icon = CreateIconIndirect(&ii);
    DeleteObject(colour);
    DeleteObject(mask);
    free(zeros);
    return icon;
}

static void flush(const char *what) {
    printf("  %s: %d WM_DRAWITEM\n%s", what, drawn, notes);
    notes[0] = 0;
    drawn = 0;
    fflush(stdout);
}

static void make_bar(DWORD style) {
    if (bar)
        DestroyWindow(bar);
    bar = CreateWindowExW(0, STATUSCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | style, 0, 0, 0, 0, top, (HMENU)103, 0, 0);
    int edges[3] = {200, 400, -1};
    SendMessageW(bar, SB_SETPARTS, 3, (LPARAM)edges);
    UpdateWindow(bar);
    notes[0] = 0;
    drawn = 0;
}

static void update(const char *what) {
    UpdateWindow(bar);
    flush(what);
}

/* The bar printed (WM_PRINTCLIENT, or WM_PAINT with the DC when `paint`)
 * into a magenta bitmap; the colour at (x, y) of interest afterwards. */
static DWORD *print(const char *what, int paint, int *w) {
    RECT cr;
    GetClientRect(bar, &cr);
    *w = cr.right;
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = cr.right;
    bi.bmiHeader.biHeight = -cr.bottom;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits = 0;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    HBRUSH m = CreateSolidBrush(MAGENTA);
    FillRect(dc, &cr, m);
    DeleteObject(m);
    GdiFlush();
    given = dc;
    if (paint)
        SendMessageW(bar, WM_PAINT, (WPARAM)dc, 0);
    else
        SendMessageW(bar, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    given = 0;
    GdiFlush();
    char f[96];
    note("    after: the DC's font %s, text %06lx, bk mode %d\n", font_name(GetCurrentObject(dc, OBJ_FONT), f), (unsigned long)GetTextColor(dc), GetBkMode(dc));
    DWORD *copy = malloc(cr.right * cr.bottom * 4);
    for (int i = 0; i < cr.right * cr.bottom; i++)
        copy[i] = bits[i] & 0xFFFFFF;
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    flush(what);
    return copy;
}

/* How many pixels of colour c part `part` has in a print. */
static int count(const DWORD *a, int w, int part, DWORD c) {
    RECT r;
    rect_of(part, &r);
    int n = 0;
    for (int y = r.top; y < r.bottom; y++)
        for (int x = r.left; x < r.right && x < w; x++)
            n += a[y * w + x] == c;
    return n;
}

static void texts(int part) {
    WCHAR wbuf[64];
    char abuf[64];
    memset(wbuf, 0xCC, sizeof wbuf);
    memset(abuf, 0xCC, sizeof abuf);
    LRESULT w = SendMessageW(bar, SB_GETTEXTW, part, (LPARAM)wbuf);
    LRESULT a = SendMessageW(bar, SB_GETTEXTA, part, (LPARAM)abuf);
    LRESULT wn = SendMessageW(bar, SB_GETTEXTLENGTHW, part, 0);
    LRESULT an = SendMessageW(bar, SB_GETTEXTLENGTHA, part, 0);
    printf("  part %d: SB_GETTEXTW %llx, buffer %04x %04x %04x; SB_GETTEXTA %llx, buffer %02x %02x %02x; SB_GETTEXTLENGTHW %llx; SB_GETTEXTLENGTHA %llx\n", part,
           (unsigned long long)w, wbuf[0], wbuf[1], wbuf[2], (unsigned long long)a, (BYTE)abuf[0], (BYTE)abuf[1], (BYTE)abuf[2], (unsigned long long)wn,
           (unsigned long long)an);
    LRESULT nul = SendMessageW(bar, SB_GETTEXTW, part, 0);
    printf("  part %d: SB_GETTEXTW NULL buffer %llx\n", part, (unsigned long long)nul);
}

static void pending(const char *what) {
    RECT u;
    BOOL any = GetUpdateRect(bar, &u, FALSE);
    printf("  %s: %d WM_DRAWITEM before any paint, update %s (%d, %d, %d, %d)\n", what, drawn, any ? "left" : "none", (int)u.left, (int)u.top, (int)u.right,
           (int)u.bottom);
    notes[0] = 0;
    drawn = 0;
}

/* Round 2: what SB_SETTEXT paints at once, which invalid pixels make the
 * part drawn, and simple mode's texts. */
static void round2(const char *look) {
    printf("%s, round 2:\n", look);
    verbose = 0;
    make_bar(SBARS_SIZEGRIP);
    if (!strcmp(look, "theme off"))
        SetWindowTheme(bar, L"", L"");
    UpdateWindow(bar);
    flush("made");
    SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)L"Zero");
    pending("SB_SETTEXTW 0 Zero");
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW, 0x11);
    pending("SB_SETTEXTW 1 | SBT_OWNERDRAW");
    SendMessageW(bar, SB_SETTEXTW, 2, (LPARAM)L"Two");
    pending("SB_SETTEXTW 2 Two");
    ShowWindow(bar, SW_HIDE);
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW, 0x12);
    pending("hidden, SB_SETTEXTW 1 | SBT_OWNERDRAW");
    ShowWindow(bar, SW_SHOW);
    update("shown");
    RECT p1;
    rect_of(1, &p1);
    int mid = (p1.top + p1.bottom) / 2;
    struct { const char *what; RECT r; } spots[] = {
        {"part 1's left edge pixel", {p1.left, mid, p1.left + 1, mid + 1}},
        {"part 1's right edge pixel", {p1.right - 1, mid, p1.right, mid + 1}},
        {"part 1's top edge pixel", {p1.left + 50, p1.top, p1.left + 51, p1.top + 1}},
        {"part 1's bottom edge pixel", {p1.left + 50, p1.bottom - 1, p1.left + 51, p1.bottom}},
        {"rcItem's first pixel", {p1.left + 1, p1.top + 1, p1.left + 2, p1.top + 2}},
        {"between parts 0 and 1", {p1.left - 2, mid, p1.left, mid + 1}},
        {"parts 0 and 2", {0, 0, 0, 0}},
    };
    for (int i = 0; i < 7; i++) {
        if (i == 6) {
            RECT p0, p2;
            rect_of(0, &p0);
            rect_of(2, &p2);
            InvalidateRect(bar, &p0, FALSE);
            InvalidateRect(bar, &p2, FALSE);
        } else {
            InvalidateRect(bar, &spots[i].r, FALSE);
        }
        update(spots[i].what);
    }
    printf("  simple:\n");
    SendMessageW(bar, SB_SETTEXTW, 255 | SBT_OWNERDRAW, 0xAB);
    update("not simple, SB_SETTEXTW 255 | SBT_OWNERDRAW, 0xAB");
    texts(255);
    SendMessageW(bar, SB_SIMPLE, TRUE, 0);
    update("SB_SIMPLE TRUE");
    texts(0);
    SendMessageW(bar, SB_SETTEXTW, 255, (LPARAM)L"Simple");
    update("SB_SETTEXTW 255 Simple");
    texts(0);
    SendMessageW(bar, SB_SETTEXTW, 255 | SBT_OWNERDRAW, 0xCD);
    update("SB_SETTEXTW 255 | SBT_OWNERDRAW, 0xCD");
    texts(0);
    texts(255);
    SendMessageW(bar, SB_SETTEXTW, 255 | SBT_NOBORDERS, (LPARAM)L"Simple2");
    update("SB_SETTEXTW 255 | SBT_NOBORDERS Simple2");
    texts(0);
    SendMessageW(bar, SB_SETTEXTW, 2, (LPARAM)L"Two in simple mode");
    update("SB_SETTEXTW 2 Two in simple mode");
    texts(0);
    texts(2);
    SendMessageW(bar, SB_SIMPLE, FALSE, 0);
    update("SB_SIMPLE FALSE");
    texts(2);
    texts(1);
    verbose = 1;
    fflush(stdout);
}

static void suite(const char *look) {
    round2(look);
    printf("%s:\n", look);
    make_bar(SBARS_SIZEGRIP);
    if (!strcmp(look, "theme off"))
        SetWindowTheme(bar, L"", L"");
    SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)L"Zero");
    SendMessageW(bar, SB_SETTEXTW, 2, (LPARAM)L"Two");
    update("texts 0 and 2");
    LRESULT r = SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW, 0x12345678);
    printf("  SB_SETTEXTW 1 | SBT_OWNERDRAW, 0x12345678 -> %lld\n", (long long)r);
    flush("during SB_SETTEXTW");
    update("first paint");
    texts(1);

    printf("invalid:\n");
    RECT p0, p1, p2;
    rect_of(0, &p0);
    rect_of(1, &p1);
    rect_of(2, &p2);
    InvalidateRect(bar, &p0, FALSE);
    update("part 0 invalid");
    InvalidateRect(bar, &p2, FALSE);
    update("part 2 invalid");
    RECT half = {p1.left + 100, p1.top, p1.right, p1.bottom};
    InvalidateRect(bar, &half, FALSE);
    update("part 1's right half invalid");
    RECT corner = {p1.left, 0, p1.left + 1, 1};
    InvalidateRect(bar, &corner, FALSE);
    update("the pixel above part 1's left invalid");
    InvalidateRect(bar, 0, TRUE);
    update("all invalid");
    SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)L"Zero again");
    update("SB_SETTEXTW 0 Zero again");
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW, 0x12345678);
    update("SB_SETTEXTW 1 | SBT_OWNERDRAW, the same 0x12345678");
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW, 0x1234);
    update("SB_SETTEXTW 1 | SBT_OWNERDRAW, 0x1234");
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW, 0);
    update("SB_SETTEXTW 1 | SBT_OWNERDRAW, 0");
    texts(1);
#ifdef _WIN64
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW, (LPARAM)0x8765432112345678ull);
    update("SB_SETTEXTW 1 | SBT_OWNERDRAW, 0x8765432112345678");
    texts(1);
#endif
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW, 0x12345678);
    UpdateWindow(bar);
    flush("reset");

    printf("printed:\n");
    int w;
    free(print("WM_PRINTCLIENT", 0, &w));
    free(print("WM_PAINT with the DC", 1, &w));
    SendMessageW(bar, SB_SETICON, 1, (LPARAM)icon16);
    UpdateWindow(bar);
    flush("SB_SETICON 1");
    free(print("WM_PRINTCLIENT, part 1 with an icon", 0, &w));
    action = 1;
    DWORD *a = print("WM_PRINTCLIENT, the parent fills rcItem green", 0, &w);
    RECT p;
    rect_of(1, &p);
    int mid = (p.top + p.bottom) / 2;
    printf("    afterwards: icon (%d, %d) %06lx, rcItem's left (%d, %d) %06lx, own edge (%d, %d) %06lx, green %d\n", (int)p.left + 10, mid,
           (unsigned long)a[mid * w + p.left + 10], (int)p.left + 1, mid, (unsigned long)a[mid * w + p.left + 1], (int)p.left, mid,
           (unsigned long)a[mid * w + p.left], count(a, w, 1, 0x00FF00));
    free(a);
    action = 0;
    SendMessageW(bar, SB_SETICON, 1, 0);
    UpdateWindow(bar);
    flush("SB_SETICON 1 NULL");

    printf("the parent leaves the DC changed:\n");
    a = print("WM_PRINTCLIENT, nothing changed", 0, &w);
    printf("    part 2: green %d, blue %d, BTNTEXT %d\n", count(a, w, 2, 0x00FF00), count(a, w, 2, 0x0000FF), count(a, w, 2, GetSysColor(COLOR_BTNTEXT) & 0xFFFFFF));
    free(a);
    action = 2;
    a = print("WM_PRINTCLIENT, green text, opaque blue, DejaVu", 0, &w);
    printf("    part 2: green %d, blue %d, BTNTEXT %d\n", count(a, w, 2, 0x00FF00), count(a, w, 2, 0x0000FF), count(a, w, 2, GetSysColor(COLOR_BTNTEXT) & 0xFFFFFF));
    free(a);
    action = 0;

    printf("two owner-drawn parts:\n");
    SendMessageW(bar, SB_SETTEXTW, 0 | SBT_OWNERDRAW, 0xA0);
    SendMessageW(bar, SB_SETTEXTW, 2 | SBT_OWNERDRAW, 0xA2);
    SendMessageW(bar, SB_SETTEXTW, 1, (LPARAM)L"One");
    flush("set");
    InvalidateRect(bar, 0, TRUE);
    update("all invalid");
    free(print("WM_PRINTCLIENT", 0, &w));

    printf("flags:\n");
    SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)L"Zero");
    SendMessageW(bar, SB_SETTEXTW, 2, (LPARAM)L"Two");
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW | SBT_NOBORDERS, 0x55);
    update("SBT_OWNERDRAW | SBT_NOBORDERS");
    texts(1);
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW | SBT_POPOUT, 0x56);
    update("SBT_OWNERDRAW | SBT_POPOUT");
    texts(1);
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW | SBT_RTLREADING, 0x57);
    update("SBT_OWNERDRAW | SBT_RTLREADING");
    texts(1);
    SendMessageW(bar, SB_SETTEXTW, 1, (LPARAM)L"Plain");
    update("SB_SETTEXTW 1 Plain");
    texts(1);

    printf("A:\n");
    r = SendMessageA(bar, SB_SETTEXTA, 1 | SBT_OWNERDRAW, 0x12345678);
    printf("  SB_SETTEXTA 1 | SBT_OWNERDRAW, 0x12345678 -> %lld\n", (long long)r);
    update("SB_SETTEXTA");
    texts(1);

    printf("font:\n");
    if (dejavu) {
        SendMessageW(bar, WM_SETFONT, (WPARAM)dejavu, TRUE);
        update("WM_SETFONT DejaVu Sans");
        free(print("WM_PRINTCLIENT", 0, &w));
    }

    printf("simple:\n");
    SendMessageW(bar, SB_SIMPLE, TRUE, 0);
    update("SB_SIMPLE TRUE, part 1 owner-drawn");
    SendMessageW(bar, SB_SETTEXTW, 255 | SBT_OWNERDRAW, 0xABCD);
    update("SB_SETTEXTW 255 | SBT_OWNERDRAW, 0xABCD");
    free(print("WM_PRINTCLIENT", 0, &w));
    texts(255);
    texts(1);
    texts(0);
    SendMessageW(bar, SB_SETTEXTW, 1 | SBT_OWNERDRAW, 0xBEEF);
    update("in simple mode SB_SETTEXTW 1 | SBT_OWNERDRAW, 0xBEEF");
    texts(255);
    texts(1);
    SendMessageW(bar, SB_SIMPLE, FALSE, 0);
    update("SB_SIMPLE FALSE");
    texts(1);
    texts(255);

    printf("tooltip:\n");
    make_bar(SBARS_SIZEGRIP | SBARS_TOOLTIPS);
    if (!strcmp(look, "theme off"))
        SetWindowTheme(bar, L"", L"");
    int narrow[2] = {10, -1};
    SendMessageW(bar, SB_SETPARTS, 2, (LPARAM)narrow);
    for (int k = 0; k < 2; k++) {
        if (k == 0)
            SendMessageW(bar, SB_SETTEXTW, 0 | SBT_OWNERDRAW, (LPARAM)L"A long text in a narrow part");
        else
            SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)L"A long text in a narrow part");
        UpdateWindow(bar);
        NMTTDISPINFOW d;
        memset(&d, 0, sizeof d);
        d.hdr.hwndFrom = bar;
        d.hdr.idFrom = 0;
        d.hdr.code = TTN_GETDISPINFOW;
        d.uFlags = 0x40;
        d.lpszText = d.szText;
        verbose = 0;
        drawn = 0;
        notes[0] = 0;
        SendMessageW(bar, WM_NOTIFY, 0, (LPARAM)&d);
        printf("  %s, part 10 wide: %s\n", k == 0 ? "owner-drawn (lParam a long text)" : "the text", strstr(notes, "asked") ? "asked (cut off)" : "not asked");
        notes[0] = 0;
        drawn = 0;
        verbose = 1;
    }
    fflush(stdout);
}

int wmain(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Sb1302";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Sb1302", L"Sb1302", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 800, 300, 0, 0, 0, 0);
    int v6 = GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") != 0;
    printf("sb1302: comctl32 %s, BTNTEXT %06lx, BTNFACE %06lx\n", v6 ? "6" : "5", (unsigned long)GetSysColor(COLOR_BTNTEXT), (unsigned long)GetSysColor(COLOR_BTNFACE));
    icon16 = make_icon(16);
    if (AddFontResourceExA("..\\..\\fonts\\DejaVuSans.ttf", FR_PRIVATE, 0))
        dejavu = CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"DejaVu Sans");
    printf("DejaVu Sans: %s\n", dejavu ? "added" : "not added");
    suite(v6 ? "themed" : "classic");
    if (v6)
        suite("theme off");
    DestroyWindow(bar);
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
