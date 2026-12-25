/* What Windows answers for user32, gdi32 and imm32 functions that a
 * conformance run found OTW lacking (#2261): regions compared and built
 * from several polygons, a DC's meta region and bounds rectangle,
 * LineDDA's points, the average character width dialogs use, a font's
 * code page and Unicode ranges, colour spaces and ICM profiles, the gamma
 * ramp, the D3DKMT adapter handles, the double-click time, swapped mouse
 * buttons, SetSysColors, class words, packed DDE lParams, DDEML string
 * handles, window station and desktop names, a list box's items per
 * column, OemKeyScan, the old SetWindowsHook, BroadcastSystemMessage,
 * ImmDisableIME, and the sizes GetObject answers.
 *
 * Each line is `section case: values`. Handles and pointers are never
 * printed, only whether they are NULL or equal to another.
 *
 * cl /nologo /W3 /MT gui2261.c   (x64 and x86); gui2261 SECTION
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <dde.h>
#include <ddeml.h>
#include <imm.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "imm32.lib")

static HMODULE gdi32, user32;

static void pump(void)
{
    MSG m;
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE))
        DispatchMessageW(&m);
}

/* ── Regions ────────────────────────────────────────────────────────── */

static void shape(const char *what, HRGN r)
{
    char buf[2048];
    RGNDATA *d = (RGNDATA *)buf;
    RECT b = {-1, -1, -1, -1};
    DWORD i, n;
    int kind;
    if (!r) {
        printf("rgn %s: null error=%lu\n", what, GetLastError());
        return;
    }
    kind = GetRgnBox(r, &b);
    printf("rgn %s: kind=%d box=%ld,%ld,%ld,%ld rects=", what, kind, b.left, b.top, b.right, b.bottom);
    n = GetRegionData(r, sizeof buf, d);
    if (!n) {
        printf("?\n");
        return;
    }
    for (i = 0; i < d->rdh.nCount; i++) {
        RECT *q = (RECT *)d->Buffer + i;
        printf("%s%ld,%ld,%ld,%ld", i ? ";" : "", q->left, q->top, q->right, q->bottom);
    }
    printf("\n");
}

static void equal(const char *what, HRGN a, HRGN b)
{
    BOOL r;
    SetLastError(0xBEEF);
    r = EqualRgn(a, b);
    printf("rgn EqualRgn %s: %d error=%lu\n", what, r, GetLastError());
}

static void poly(const char *what, const POINT *pts, const INT *counts, int n, int mode)
{
    HRGN r;
    SetLastError(0xBEEF);
    r = CreatePolyPolygonRgn(pts, counts, n, mode);
    shape(what, r);
    if (r)
        DeleteObject(r);
}

static void regions(void)
{
    HRGN a = CreateRectRgn(0, 0, 10, 10), b = CreateRectRgn(0, 0, 10, 10), c = CreateRectRgn(0, 0, 10, 11);
    HRGN l = CreateRectRgn(0, 0, 5, 10), r = CreateRectRgn(5, 0, 10, 10), u = CreateRectRgn(0, 0, 0, 0);
    HRGN e1 = CreateRectRgn(0, 0, 0, 0), e2 = CreateRectRgn(5, 5, 5, 5), moved = CreateRectRgn(1, 1, 11, 11);
    HRGN round1 = CreateEllipticRgn(0, 0, 20, 20), round2 = CreateEllipticRgn(0, 0, 20, 20);
    static const POINT two[] = {{0, 0}, {10, 0}, {10, 10}, {0, 10}, {20, 20}, {30, 20}, {30, 30}, {20, 30}};
    static const INT two_counts[] = {4, 4};
    static const POINT nested[] = {{0, 0}, {30, 0}, {30, 30}, {0, 30}, {10, 10}, {20, 10}, {20, 20}, {10, 20}};
    static const POINT nested_rev[] = {{0, 0}, {30, 0}, {30, 30}, {0, 30}, {10, 10}, {10, 20}, {20, 20}, {20, 10}};
    static const POINT tri[] = {{0, 0}, {8, 0}, {0, 8}};
    static const INT one3[] = {3}, one2[] = {2}, one1[] = {1}, one0[] = {0}, mix[] = {4, 1}, mix2[] = {1, 4};
    static const POINT overlap[] = {{0, 0}, {20, 0}, {20, 20}, {0, 20}, {10, 10}, {30, 10}, {30, 30}, {10, 30}};

    CombineRgn(u, l, r, RGN_OR);
    equal("same", a, b);
    equal("self", a, a);
    equal("taller", a, c);
    equal("halves", a, u);
    equal("empties", e1, e2);
    equal("empty-and-not", e1, a);
    equal("moved", a, moved);
    equal("ellipses", round1, round2);
    equal("null-first", NULL, a);
    equal("null-second", a, NULL);
    equal("null-both", NULL, NULL);
    equal("brush-first", (HRGN)GetStockObject(WHITE_BRUSH), a);
    equal("brush-second", a, (HRGN)GetStockObject(WHITE_BRUSH));
    equal("brush-both", (HRGN)GetStockObject(WHITE_BRUSH), (HRGN)GetStockObject(WHITE_BRUSH));

    poly("two alternate", two, two_counts, 2, ALTERNATE);
    poly("two winding", two, two_counts, 2, WINDING);
    poly("nested alternate", nested, two_counts, 2, ALTERNATE);
    poly("nested winding", nested, two_counts, 2, WINDING);
    poly("nested-reversed alternate", nested_rev, two_counts, 2, ALTERNATE);
    poly("nested-reversed winding", nested_rev, two_counts, 2, WINDING);
    poly("overlap alternate", overlap, two_counts, 2, ALTERNATE);
    poly("overlap winding", overlap, two_counts, 2, WINDING);
    poly("triangle", tri, one3, 1, ALTERNATE);
    poly("two-points", tri, one2, 1, ALTERNATE);
    poly("one-point", tri, one1, 1, ALTERNATE);
    poly("no-points", tri, one0, 1, ALTERNATE);
    poly("square-and-point", two, mix, 2, ALTERNATE);
    poly("point-and-square", two, mix2, 2, ALTERNATE);
    poly("no-polygons", two, two_counts, 0, ALTERNATE);
    poly("negative-polygons", two, two_counts, -1, ALTERNATE);
    poly("mode-0", two, two_counts, 2, 0);
    poly("mode-3", two, two_counts, 2, 3);
    poly("null-points", NULL, two_counts, 2, ALTERNATE);
    poly("null-counts", two, NULL, 2, ALTERNATE);
}

/* ── A DC's meta region, bounds, brush origin, ResetDC, ExtEscape ───── */

static void clipbox(const char *what, HDC dc)
{
    RECT b = {-1, -1, -1, -1};
    int k = GetClipBox(dc, &b);
    printf("dc %s: clipbox=%d %ld,%ld,%ld,%ld\n", what, k, b.left, b.top, b.right, b.bottom);
}

static void meta_of(const char *what, HDC dc)
{
    HRGN r = CreateRectRgn(7, 7, 8, 8);
    RECT b = {-1, -1, -1, -1};
    int got, kind, i;
    SetLastError(0xBEEF);
    got = GetMetaRgn(dc, r);
    kind = GetRgnBox(r, &b);
    printf("dc %s: GetMetaRgn=%d kind=%d box=%ld,%ld,%ld,%ld error=%lu", what, got, kind, b.left, b.top, b.right, b.bottom, GetLastError());
    SetRectRgn(r, 7, 7, 8, 8);
    got = GetClipRgn(dc, r);
    kind = GetRgnBox(r, &b);
    printf(" GetClipRgn=%d box=%ld,%ld,%ld,%ld", got, b.left, b.top, b.right, b.bottom);
    for (i = 1; i <= 3; i++) {
        SetRectRgn(r, 7, 7, 8, 8);
        got = GetRandomRgn(dc, r, i);
        kind = GetRgnBox(r, &b);
        printf(" random%d=%d box=%ld,%ld,%ld,%ld", i, got, b.left, b.top, b.right, b.bottom);
    }
    printf("\n");
    DeleteObject(r);
}

static void bounds_of(const char *what, HDC dc, UINT flags)
{
    RECT b = {-1, -1, -1, -1};
    UINT r;
    SetLastError(0xBEEF);
    r = GetBoundsRect(dc, &b, flags);
    printf("dc %s: GetBoundsRect(%#x)=%#x rect=%ld,%ld,%ld,%ld error=%lu\n", what, flags, r, b.left, b.top, b.right, b.bottom, GetLastError());
}

static void set_bounds(const char *what, HDC dc, const RECT *rect, UINT flags)
{
    UINT r;
    SetLastError(0xBEEF);
    r = SetBoundsRect(dc, rect, flags);
    printf("dc %s: SetBoundsRect(%#x)=%#x error=%lu\n", what, flags, r, GetLastError());
}

static void dcstate(void)
{
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HBITMAP bmp = CreateCompatibleBitmap(screen, 100, 100);
    HRGN r;
    RECT one = {10, 20, 30, 40}, two = {25, 5, 50, 30}, all = {0, 0, 100, 100}, turned = {30, 40, 10, 20};
    POINT pt = {77, 77};
    BOOL ok;
    int v, saved;
    DEVMODEA dm;
    DEVMODEW dmw;
    HDC got;
    DWORD code;
    char out[64];
    SelectObject(dc, bmp);
    FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));

    meta_of("meta new", dc);
    SetLastError(0xBEEF);
    v = SetMetaRgn(dc);
    printf("dc SetMetaRgn no-clip: %d error=%lu\n", v, GetLastError());
    meta_of("meta after-no-clip", dc);
    r = CreateRectRgn(10, 10, 60, 60);
    SelectClipRgn(dc, r);
    meta_of("meta clip-selected", dc);
    saved = SaveDC(dc);
    v = SetMetaRgn(dc);
    printf("dc SetMetaRgn first: %d\n", v);
    meta_of("meta first", dc);
    clipbox("meta first", dc);
    SetRectRgn(r, 40, 40, 90, 90);
    SelectClipRgn(dc, r);
    meta_of("meta second-clip-selected", dc);
    clipbox("meta second-clip-selected", dc);
    FillRect(dc, &all, (HBRUSH)GetStockObject(BLACK_BRUSH));
    printf("dc meta painted: 5,5=%06lx 20,20=%06lx 50,50=%06lx 70,70=%06lx\n", GetPixel(dc, 5, 5), GetPixel(dc, 20, 20), GetPixel(dc, 50, 50), GetPixel(dc, 70, 70));
    v = SetMetaRgn(dc);
    printf("dc SetMetaRgn second: %d\n", v);
    meta_of("meta second", dc);
    clipbox("meta second", dc);
    SelectClipRgn(dc, NULL);
    meta_of("meta clip-removed", dc);
    clipbox("meta clip-removed", dc);
    SetRectRgn(r, 200, 200, 300, 300);
    SelectClipRgn(dc, r);
    v = SetMetaRgn(dc);
    printf("dc SetMetaRgn apart: %d\n", v);
    meta_of("meta apart", dc);
    clipbox("meta apart", dc);
    RestoreDC(dc, saved);
    meta_of("meta restored", dc);
    clipbox("meta restored", dc);
    SelectClipRgn(dc, NULL);
    SetLastError(0xBEEF);
    v = SetMetaRgn(NULL);
    printf("dc SetMetaRgn null: %d error=%lu\n", v, GetLastError());
    meta_of("meta null", NULL);
    SetLastError(0xBEEF);
    v = GetMetaRgn(dc, NULL);
    printf("dc GetMetaRgn null-region: %d error=%lu\n", v, GetLastError());
    DeleteObject(r);
    DeleteDC(dc);
    dc = CreateCompatibleDC(screen);
    SelectObject(dc, bmp);

    bounds_of("bounds new", dc, 0);
    set_bounds("bounds enable", dc, NULL, DCB_ENABLE);
    bounds_of("bounds enabled", dc, 0);
    Rectangle(dc, 10, 20, 30, 40);
    bounds_of("bounds Rectangle", dc, 0);
    MoveToEx(dc, 50, 50, NULL);
    LineTo(dc, 60, 55);
    bounds_of("bounds LineTo", dc, DCB_RESET);
    bounds_of("bounds after-reset", dc, 0);
    SetPixel(dc, 3, 4, 0);
    bounds_of("bounds SetPixel", dc, DCB_RESET);
    PatBlt(dc, 5, 6, 7, 8, BLACKNESS);
    bounds_of("bounds PatBlt", dc, DCB_RESET);
    FillRect(dc, &one, (HBRUSH)GetStockObject(WHITE_BRUSH));
    bounds_of("bounds FillRect", dc, DCB_RESET);
    Ellipse(dc, 10, 10, 21, 21);
    bounds_of("bounds Ellipse", dc, DCB_RESET);
    BitBlt(dc, 70, 70, 10, 10, dc, 0, 0, SRCCOPY);
    bounds_of("bounds BitBlt", dc, DCB_RESET);
    Rectangle(dc, 90, 90, 150, 150);
    bounds_of("bounds past-the-bitmap", dc, DCB_RESET);
    set_bounds("bounds set", dc, &one, DCB_SET);
    bounds_of("bounds set", dc, 0);
    set_bounds("bounds accumulate", dc, &two, DCB_ACCUMULATE);
    bounds_of("bounds accumulated", dc, 0);
    set_bounds("bounds reset", dc, NULL, DCB_RESET);
    bounds_of("bounds reset", dc, 0);
    set_bounds("bounds accumulate-into-none", dc, &two, DCB_ACCUMULATE);
    bounds_of("bounds accumulated-into-none", dc, 0);
    set_bounds("bounds set-turned", dc, &turned, DCB_SET);
    bounds_of("bounds set-turned", dc, 0);
    set_bounds("bounds reset-and-accumulate", dc, &one, DCB_RESET | DCB_ACCUMULATE);
    bounds_of("bounds reset-and-accumulate", dc, 0);
    set_bounds("bounds accumulate-null", dc, NULL, DCB_ACCUMULATE);
    bounds_of("bounds accumulate-null", dc, 0);
    set_bounds("bounds disable", dc, NULL, DCB_DISABLE);
    Rectangle(dc, 0, 0, 90, 90);
    bounds_of("bounds disabled-drawn", dc, 0);
    set_bounds("bounds enable-and-disable", dc, NULL, DCB_ENABLE | DCB_DISABLE);
    set_bounds("bounds after-both", dc, NULL, 0);
    set_bounds("bounds flags-0x10", dc, NULL, 0x10);
    set_bounds("bounds flags-0", dc, NULL, 0);
    set_bounds("bounds null-dc", NULL, NULL, DCB_ENABLE);
    bounds_of("bounds null-dc", NULL, 0);
    SetLastError(0xBEEF);
    v = GetBoundsRect(dc, NULL, 0);
    printf("dc bounds null-rect: %#x error=%lu\n", v, GetLastError());
    bounds_of("bounds flags-0x10", dc, 0x10);
    bounds_of("bounds screen", screen, 0);
    set_bounds("bounds screen", screen, NULL, 0);

    SetBrushOrgEx(dc, 3, 4, NULL);
    SetLastError(0xBEEF);
    ok = FixBrushOrgEx(dc, 1, 2, &pt);
    printf("dc FixBrushOrgEx: %d point=%ld,%ld error=%lu", ok, pt.x, pt.y, GetLastError());
    GetBrushOrgEx(dc, &pt);
    printf(" origin=%ld,%ld\n", pt.x, pt.y);
    SetLastError(0xBEEF);
    ok = FixBrushOrgEx(NULL, 1, 2, NULL);
    printf("dc FixBrushOrgEx null: %d error=%lu\n", ok, GetLastError());

    memset(&dm, 0, sizeof dm);
    dm.dmSize = sizeof dm;
    memset(&dmw, 0, sizeof dmw);
    dmw.dmSize = sizeof dmw;
    SetLastError(0xBEEF);
    got = ResetDCA(dc, &dm);
    printf("dc ResetDCA memory: %s error=%lu\n", !got ? "null" : got == dc ? "same" : "other", GetLastError());
    SetLastError(0xBEEF);
    got = ResetDCW(dc, &dmw);
    printf("dc ResetDCW memory: %s error=%lu\n", !got ? "null" : got == dc ? "same" : "other", GetLastError());
    SetLastError(0xBEEF);
    got = ResetDCA(screen, &dm);
    printf("dc ResetDCA screen: %s error=%lu\n", !got ? "null" : got == screen ? "same" : "other", GetLastError());
    SetLastError(0xBEEF);
    got = ResetDCA(dc, NULL);
    printf("dc ResetDCA null-mode: %s error=%lu\n", !got ? "null" : got == dc ? "same" : "other", GetLastError());
    SetLastError(0xBEEF);
    got = ResetDCA(NULL, &dm);
    printf("dc ResetDCA null-dc: %s error=%lu\n", !got ? "null" : "other", GetLastError());

    {
        static const int codes[] = {QUERYESCSUPPORT, PASSTHROUGH, GETFACENAME, NEXTBAND, STARTDOC, 0x1234};
        int i;
        for (i = 0; i < 6; i++) {
            code = codes[i];
            SetLastError(0xBEEF);
            v = ExtEscape(dc, QUERYESCSUPPORT, sizeof code, (const char *)&code, 0, NULL);
            printf("dc ExtEscape query %d: %d error=%lu", codes[i], v, GetLastError());
            v = ExtEscape(screen, QUERYESCSUPPORT, sizeof code, (const char *)&code, 0, NULL);
            printf(" screen=%d", v);
            v = Escape(dc, QUERYESCSUPPORT, sizeof code, (const char *)&code, NULL);
            printf(" Escape=%d\n", v);
        }
        memset(out, '#', sizeof out);
        SetLastError(0xBEEF);
        v = ExtEscape(dc, 0x1234, 0, NULL, sizeof out, out);
        printf("dc ExtEscape unknown: %d out=%02x error=%lu\n", v, out[0] & 0xFF, GetLastError());
        SetLastError(0xBEEF);
        v = ExtEscape(dc, GETFACENAME, 0, NULL, sizeof out, out);
        printf("dc ExtEscape facename: %d out=%02x error=%lu\n", v, out[0] & 0xFF, GetLastError());
        SetLastError(0xBEEF);
        v = ExtEscape(dc, QUERYESCSUPPORT, 0, NULL, 0, NULL);
        printf("dc ExtEscape query-without-code: %d error=%lu\n", v, GetLastError());
        SetLastError(0xBEEF);
        v = ExtEscape(NULL, QUERYESCSUPPORT, sizeof code, (const char *)&code, 0, NULL);
        printf("dc ExtEscape null-dc: %d error=%lu\n", v, GetLastError());
    }
    DeleteDC(dc);
    DeleteObject(bmp);
    ReleaseDC(NULL, screen);
}

/* ── LineDDA ────────────────────────────────────────────────────────── */

static int dda_count;

static void CALLBACK dda_point(int x, int y, LPARAM data)
{
    if (data != (LPARAM)0x1234)
        printf("[data %#lx]", (unsigned long)data);
    printf("%s%d,%d", dda_count++ ? " " : "", x, y);
}

static void dda(void)
{
    static const int lines[][4] = {
        {0, 0, 5, 0}, {0, 0, 0, 5}, {0, 0, 5, 5}, {0, 0, 5, 2}, {0, 0, 2, 5}, {5, 2, 0, 0}, {2, 5, 0, 0},
        {0, 0, -5, -2}, {0, 0, -5, 2}, {0, 0, 5, -2}, {0, 0, -2, -5}, {0, 0, -2, 5}, {0, 0, 2, -5},
        {3, 3, 3, 3}, {0, 0, 7, 3}, {0, 0, -7, 3}, {0, 0, 3, -7}, {10, 10, 4, 13}, {0, 0, 6, 3},
        {0, 0, -6, -3}, {0, 0, 3, 6}, {0, 0, -3, -6}, {0, 0, 6, -3}, {0, 0, -6, 3}, {0, 0, 4, 2},
        {0, 0, -4, 2}, {0, 0, 2, 4}, {0, 0, 2, -4}, {0, 0, 1, 0}, {0, 0, 0, -1}, {0, 0, 10, 1},
        {0, 0, 1, 10}, {0, 0, -10, 1}, {0, 0, 10, -1}, {0, 0, 9, 4}, {0, 0, 4, 9}, {-3, -3, 3, 1},
        {0, 0, 8, 6}, {0, 0, -8, -6}, {8, 6, 0, 0}, {0, 0, 5, -5}, {0, 0, -5, 5}, {0, 0, -5, -5},
    };
    int i;
    BOOL ok;
    for (i = 0; i < (int)(sizeof lines / sizeof lines[0]); i++) {
        const int *l = lines[i];
        printf("dda %d,%d-%d,%d: ", l[0], l[1], l[2], l[3]);
        dda_count = 0;
        SetLastError(0xBEEF);
        ok = LineDDA(l[0], l[1], l[2], l[3], dda_point, (LPARAM)0x1234);
        printf(" | ok=%d count=%d error=%lu\n", ok, dda_count, GetLastError());
    }
    SetLastError(0xBEEF);
    ok = LineDDA(3, 3, 3, 3, NULL, 0);
    printf("dda null-proc no-points: ok=%d error=%lu\n", ok, GetLastError());
}

/* ── Fonts ──────────────────────────────────────────────────────────── */

typedef LONG (WINAPI *CharDimensions)(HDC, TEXTMETRICW *, LONG *);
typedef DWORD (WINAPI *CodePage)(HDC);

static HFONT font_of(const char *face, int height, int weight, BYTE charset)
{
    LOGFONTA lf;
    memset(&lf, 0, sizeof lf);
    lf.lfHeight = height;
    lf.lfWeight = weight;
    lf.lfCharSet = charset;
    strcpy(lf.lfFaceName, face);
    return CreateFontIndirectA(&lf);
}

static void dimensions(const char *what, HDC dc, CharDimensions get)
{
    static const WCHAR letters[] = L"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    TEXTMETRICW tm, real;
    LONG height = -7, width;
    SIZE size = {0, 0};
    memset(&tm, 0x55, sizeof tm);
    GetTextMetricsW(dc, &real);
    GetTextExtentPointW(dc, letters, 52, &size);
    width = get(dc, &tm, &height);
    printf("font dimensions %s: width=%ld height=%ld letters=%ld,%ld tm-height=%ld tm-average=%ld filled=%d", what, width, height, size.cx, size.cy,
           real.tmHeight, real.tmAveCharWidth, memcmp(&tm, &real, sizeof tm) == 0);
    height = -7;
    width = get(dc, NULL, &height);
    printf(" without-metrics=%ld,%ld", width, height);
    width = get(dc, NULL, NULL);
    printf(" without-both=%ld\n", width);
}

static void ranges(const char *what, HDC dc)
{
    char buf[16384];
    GLYPHSET *g = (GLYPHSET *)buf;
    DWORD need, got, i, total = 0;
    SetLastError(0xBEEF);
    need = GetFontUnicodeRanges(dc, NULL);
    memset(buf, 0x55, sizeof buf);
    got = need && need <= sizeof buf ? GetFontUnicodeRanges(dc, g) : 0;
    if (!got) {
        printf("font ranges %s: need=%lu got=%lu error=%lu\n", what, need, got, GetLastError());
        return;
    }
    for (i = 0; i < g->cRanges; i++)
        total += g->ranges[i].cGlyphs;
    printf("font ranges %s: need=%lu got=%lu cbThis=%lu flAccel=%lu glyphs=%lu ranges=%lu header=%lu summed=%lu after=%02x first=", what, need, got, g->cbThis,
           g->flAccel, g->cGlyphsSupported, g->cRanges, (DWORD)((char *)g->ranges - buf), total, buf[need] & 0xFF);
    for (i = 0; i < g->cRanges && i < 6; i++)
        printf("%s%04x+%u", i ? "," : "", g->ranges[i].wcLow, g->ranges[i].cGlyphs);
    printf("\n");
}

static void fonts(void)
{
    static const struct { const char *face; int height; } faces[] = {
        {"Tahoma", -11}, {"Tahoma", -13}, {"Arial", -16}, {"Courier New", -13}, {"MS Sans Serif", -11},
        {"Segoe UI", -12}, {"Times New Roman", -24}, {"MS Shell Dlg", -11}, {"System", 16},
    };
    static const BYTE charsets[] = {0, 1, 2, 77, 128, 129, 130, 134, 136, 161, 162, 163, 177, 178, 186, 204, 222, 238, 255, 100};
    CharDimensions dims = (CharDimensions)GetProcAddress(gdi32, "GdiGetCharDimensions");
    CodePage page = (CodePage)GetProcAddress(gdi32, "GdiGetCodePage");
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HFONT f, old;
    int i;
    char face[64];
    ENUMLOGFONTEXDVA exa;
    ENUMLOGFONTEXDVW exw;
    LOGFONTA lf;
    char big[1024];

    printf("font exports: GdiGetCharDimensions=%d GdiGetCodePage=%d ACP=%u OEMCP=%u\n", dims != NULL, page != NULL, GetACP(), GetOEMCP());
    if (dims) {
        dimensions("new-dc", dc, dims);
        for (i = 0; i < (int)(sizeof faces / sizeof faces[0]); i++) {
            char what[64];
            f = font_of(faces[i].face, faces[i].height, 400, DEFAULT_CHARSET);
            old = (HFONT)SelectObject(dc, f);
            sprintf(what, "%s %d", faces[i].face, faces[i].height);
            dimensions(what, dc, dims);
            SelectObject(dc, old);
            DeleteObject(f);
        }
        old = (HFONT)SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
        dimensions("gui-font", dc, dims);
        SelectObject(dc, old);
        SetLastError(0xBEEF);
        printf("font dimensions null-dc: %ld error=%lu\n", dims(NULL, NULL, NULL), GetLastError());
    }
    if (page) {
        SetLastError(0xBEEF);
        printf("font codepage new-dc: %lu charset=%d\n", page(dc), GetTextCharset(dc));
        printf("font codepage screen: %lu charset=%d\n", page(screen), GetTextCharset(screen));
        for (i = 0; i < (int)sizeof charsets; i++) {
            f = font_of("Arial", -16, 400, charsets[i]);
            old = (HFONT)SelectObject(dc, f);
            GetTextFaceA(dc, sizeof face, face);
            printf("font codepage asked=%d: %lu charset=%d face=%s\n", charsets[i], page(dc), GetTextCharset(dc), face);
            SelectObject(dc, old);
            DeleteObject(f);
        }
        f = font_of("Symbol", -16, 400, SYMBOL_CHARSET);
        old = (HFONT)SelectObject(dc, f);
        printf("font codepage Symbol: %lu charset=%d\n", page(dc), GetTextCharset(dc));
        SelectObject(dc, old);
        DeleteObject(f);
        old = (HFONT)SelectObject(dc, GetStockObject(OEM_FIXED_FONT));
        printf("font codepage oem-fixed: %lu charset=%d\n", page(dc), GetTextCharset(dc));
        SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
        printf("font codepage gui-font: %lu charset=%d\n", page(dc), GetTextCharset(dc));
        SelectObject(dc, old);
        SetLastError(0xBEEF);
        printf("font codepage null-dc: %lu error=%lu\n", page(NULL), GetLastError());
    }

    ranges("new-dc", dc);
    for (i = 0; i < (int)(sizeof faces / sizeof faces[0]); i++) {
        char what[64];
        f = font_of(faces[i].face, faces[i].height, 400, DEFAULT_CHARSET);
        old = (HFONT)SelectObject(dc, f);
        sprintf(what, "%s %d", faces[i].face, faces[i].height);
        ranges(what, dc);
        SelectObject(dc, old);
        DeleteObject(f);
    }
    f = font_of("Symbol", -16, 400, SYMBOL_CHARSET);
    old = (HFONT)SelectObject(dc, f);
    ranges("Symbol", dc);
    SelectObject(dc, old);
    DeleteObject(f);
    ranges("null-dc", NULL);

    memset(&exa, 0, sizeof exa);
    exa.elfEnumLogfontEx.elfLogFont.lfHeight = -20;
    exa.elfEnumLogfontEx.elfLogFont.lfWeight = 700;
    strcpy(exa.elfEnumLogfontEx.elfLogFont.lfFaceName, "Arial");
    strcpy((char *)exa.elfEnumLogfontEx.elfFullName, "Some Full Name");
    strcpy((char *)exa.elfEnumLogfontEx.elfStyle, "Some Style");
    SetLastError(0xBEEF);
    f = CreateFontIndirectExA(&exa);
    memset(&lf, 0x55, sizeof lf);
    printf("font CreateFontIndirectExA: %s type=%lu size=%d", f ? "made" : "null", GetObjectType(f), GetObjectA(f, 0, NULL));
    i = GetObjectA(f, sizeof lf, &lf);
    printf(" got=%d height=%ld weight=%ld face=%s", i, lf.lfHeight, lf.lfWeight, lf.lfFaceName);
    memset(big, 0x55, sizeof big);
    i = GetObjectA(f, sizeof big, big);
    printf(" whole=%d full-name=%s style=%s\n", i, big + sizeof(LOGFONTA), big + sizeof(LOGFONTA) + LF_FULLFACESIZE);
    old = (HFONT)SelectObject(dc, f);
    GetTextFaceA(dc, sizeof face, face);
    printf("font CreateFontIndirectExA selected: face=%s\n", face);
    SelectObject(dc, old);
    DeleteObject(f);
    memset(&exw, 0, sizeof exw);
    exw.elfEnumLogfontEx.elfLogFont.lfHeight = -20;
    lstrcpyW(exw.elfEnumLogfontEx.elfLogFont.lfFaceName, L"Arial");
    f = CreateFontIndirectExW(&exw);
    printf("font CreateFontIndirectExW: %s type=%lu size=%d sizeW=%d\n", f ? "made" : "null", GetObjectType(f), GetObjectA(f, 0, NULL), GetObjectW(f, 0, NULL));
    DeleteObject(f);
    SetLastError(0xBEEF);
    f = CreateFontIndirectExA(NULL);
    printf("font CreateFontIndirectExA null: %s error=%lu\n", f ? "made" : "null", GetLastError());
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
}

/* ── Colour spaces, ICM profiles, the gamma ramp ────────────────────── */

static int profiles;

static int CALLBACK profile_a(LPSTR name, LPARAM data)
{
    const char *tail = name ? strrchr(name, '\\') : NULL;
    printf("icm   profile A %d: %s\n", profiles++, name ? (tail ? tail + 1 : name) : "(null)");
    return (int)data;
}

static int CALLBACK profile_w(LPWSTR name, LPARAM data)
{
    profiles++;
    (void)name;
    return (int)data;
}

static void logspace(const char *what, HCOLORSPACE h, DWORD size)
{
    char buf[sizeof(LOGCOLORSPACEW) + 8];
    LOGCOLORSPACEA *a = (LOGCOLORSPACEA *)buf;
    BOOL ok;
    memset(buf, 0x55, sizeof buf);
    SetLastError(0xBEEF);
    ok = GetLogColorSpaceA(h, a, size);
    printf("icm GetLogColorSpaceA %s size=%lu: %d error=%lu", what, size, ok, GetLastError());
    if (ok)
        printf(" signature=%08lx version=%lx lcsSize=%lu type=%08lx intent=%ld gamma=%lx,%lx,%lx file=\"%s\"", a->lcsSignature, a->lcsVersion, a->lcsSize, a->lcsCSType,
               a->lcsIntent, a->lcsGammaRed, a->lcsGammaGreen, a->lcsGammaBlue, a->lcsFilename);
    else
        printf(" first=%02x", buf[0] & 0xFF);
    printf("\n");
}

static void icm(void)
{
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HCOLORSPACE def, def2, made, prev;
    LOGCOLORSPACEA lcs;
    LOGCOLORSPACEW lcsw;
    WORD ramp[3][256], other[3][256];
    BOOL ok;
    int v, i;
    char path[MAX_PATH];
    DWORD size;

    SetLastError(0xBEEF);
    def = GetColorSpace(dc);
    def2 = GetColorSpace(screen);
    printf("icm GetColorSpace: memory=%s screen=%s same=%d type=%lu error=%lu\n", def ? "handle" : "null", def2 ? "handle" : "null", def == def2, GetObjectType(def),
           GetLastError());
    SetLastError(0xBEEF);
    printf("icm GetColorSpace null-dc: %s error=%lu\n", GetColorSpace(NULL) ? "handle" : "null", GetLastError());
    printf("icm sizes: LOGCOLORSPACEA=%u LOGCOLORSPACEW=%u\n", (unsigned)sizeof(LOGCOLORSPACEA), (unsigned)sizeof(LOGCOLORSPACEW));
    logspace("default", def, sizeof(LOGCOLORSPACEA));
    logspace("default", def, sizeof(LOGCOLORSPACEA) - 1);
    logspace("default", def, sizeof(LOGCOLORSPACEA) + 4);
    logspace("default", def, 0);
    logspace("null", NULL, sizeof(LOGCOLORSPACEA));
    logspace("brush", (HCOLORSPACE)GetStockObject(WHITE_BRUSH), sizeof(LOGCOLORSPACEA));
    memset(&lcsw, 0x55, sizeof lcsw);
    SetLastError(0xBEEF);
    ok = GetLogColorSpaceW(def, &lcsw, sizeof lcsw);
    printf("icm GetLogColorSpaceW default: %d error=%lu signature=%08lx lcsSize=%lu type=%08lx\n", ok, GetLastError(), lcsw.lcsSignature, lcsw.lcsSize, lcsw.lcsCSType);
    SetLastError(0xBEEF);
    ok = GetLogColorSpaceW(def, &lcsw, sizeof(LOGCOLORSPACEA));
    printf("icm GetLogColorSpaceW a-size: %d error=%lu\n", ok, GetLastError());

    memset(&lcs, 0, sizeof lcs);
    lcs.lcsSignature = LCS_SIGNATURE;
    lcs.lcsVersion = 0x400;
    lcs.lcsSize = sizeof lcs;
    lcs.lcsCSType = LCS_sRGB;
    lcs.lcsIntent = LCS_GM_IMAGES;
    SetLastError(0xBEEF);
    made = CreateColorSpaceA(&lcs);
    printf("icm CreateColorSpaceA sRGB: %s type=%lu error=%lu\n", made ? "handle" : "null", GetObjectType(made), GetLastError());
    logspace("made", made, sizeof(LOGCOLORSPACEA));
    SetLastError(0xBEEF);
    prev = SetColorSpace(dc, made);
    printf("icm SetColorSpace: %s error=%lu now=%s\n", !prev ? "null" : prev == def ? "the-default" : prev == made ? "the-new" : "other", GetLastError(),
           GetColorSpace(dc) == made ? "the-new" : GetColorSpace(dc) == def ? "the-default" : "other");
    SetLastError(0xBEEF);
    ok = DeleteColorSpace(made);
    printf("icm DeleteColorSpace selected: %d error=%lu now=%s\n", ok, GetLastError(), GetColorSpace(dc) == made ? "the-new" : GetColorSpace(dc) == def ? "the-default" : "other");
    prev = SetColorSpace(dc, def);
    printf("icm SetColorSpace back: %s\n", !prev ? "null" : prev == def ? "the-default" : prev == made ? "the-new" : "other");
    SetLastError(0xBEEF);
    ok = DeleteColorSpace(made);
    printf("icm DeleteColorSpace unselected: %d error=%lu\n", ok, GetLastError());
    SetLastError(0xBEEF);
    ok = DeleteColorSpace(NULL);
    printf("icm DeleteColorSpace null: %d error=%lu\n", ok, GetLastError());
    SetLastError(0xBEEF);
    ok = DeleteColorSpace(def);
    printf("icm DeleteColorSpace default: %d error=%lu\n", ok, GetLastError());
    SetLastError(0xBEEF);
    prev = SetColorSpace(dc, NULL);
    printf("icm SetColorSpace null: %s error=%lu\n", prev ? "handle" : "null", GetLastError());
    SetLastError(0xBEEF);
    prev = SetColorSpace(NULL, def);
    printf("icm SetColorSpace null-dc: %s error=%lu\n", prev ? "handle" : "null", GetLastError());
    lcs.lcsSignature = 0;
    SetLastError(0xBEEF);
    made = CreateColorSpaceA(&lcs);
    printf("icm CreateColorSpaceA no-signature: %s error=%lu\n", made ? "handle" : "null", GetLastError());
    if (made)
        DeleteColorSpace(made);
    lcs.lcsSignature = LCS_SIGNATURE;
    lcs.lcsSize = 4;
    SetLastError(0xBEEF);
    made = CreateColorSpaceA(&lcs);
    printf("icm CreateColorSpaceA size-4: %s error=%lu\n", made ? "handle" : "null", GetLastError());
    if (made)
        DeleteColorSpace(made);
    lcs.lcsSize = sizeof lcs;
    lcs.lcsVersion = 0x123;
    SetLastError(0xBEEF);
    made = CreateColorSpaceA(&lcs);
    printf("icm CreateColorSpaceA version-0x123: %s error=%lu\n", made ? "handle" : "null", GetLastError());
    if (made)
        DeleteColorSpace(made);
    lcs.lcsVersion = 0x400;
    lcs.lcsCSType = LCS_CALIBRATED_RGB;
    strcpy(lcs.lcsFilename, "no such profile.icm");
    SetLastError(0xBEEF);
    made = CreateColorSpaceA(&lcs);
    printf("icm CreateColorSpaceA missing-file: %s error=%lu\n", made ? "handle" : "null", GetLastError());
    if (made) {
        logspace("missing-file", made, sizeof(LOGCOLORSPACEA));
        DeleteColorSpace(made);
    }
    SetLastError(0xBEEF);
    made = CreateColorSpaceA(NULL);
    printf("icm CreateColorSpaceA null: %s error=%lu\n", made ? "handle" : "null", GetLastError());

    for (i = 0; i < 2; i++) {
        HDC d = i ? screen : dc;
        const char *which = i ? "screen" : "memory";
        v = SetICMMode(d, ICM_QUERY);
        printf("icm SetICMMode %s query: %d\n", which, v);
        size = sizeof path;
        path[0] = 0;
        SetLastError(0xBEEF);
        ok = GetICMProfileA(d, &size, path);
        printf("icm GetICMProfileA %s: %d size-is-length-plus-1=%d error=%lu\n", which, ok, size == strlen(path) + 1, GetLastError());
        profiles = 0;
        SetLastError(0xBEEF);
        v = EnumICMProfilesA(d, profile_a, 1);
        printf("icm EnumICMProfilesA %s: %d count=%d error=%lu\n", which, v, profiles, GetLastError());
        profiles = 0;
        SetLastError(0xBEEF);
        v = EnumICMProfilesA(d, profile_a, 0);
        printf("icm EnumICMProfilesA %s stopped: %d count=%d error=%lu\n", which, v, profiles, GetLastError());
        profiles = 0;
        SetLastError(0xBEEF);
        v = EnumICMProfilesW(d, profile_w, 1);
        printf("icm EnumICMProfilesW %s: %d count=%d error=%lu\n", which, v, profiles, GetLastError());
        SetLastError(0xBEEF);
        v = EnumICMProfilesA(d, NULL, 1);
        printf("icm EnumICMProfilesA %s null-proc: %d error=%lu\n", which, v, GetLastError());
        SetLastError(0xBEEF);
        ok = SetICMProfileA(d, (LPSTR)"no such profile.icm");
        printf("icm SetICMProfileA %s missing: %d error=%lu\n", which, ok, GetLastError());
        SetLastError(0xBEEF);
        ok = SetICMProfileW(d, (LPWSTR)L"no such profile.icm");
        printf("icm SetICMProfileW %s missing: %d error=%lu\n", which, ok, GetLastError());
        SetLastError(0xBEEF);
        ok = SetICMProfileA(d, NULL);
        printf("icm SetICMProfileA %s null: %d error=%lu\n", which, ok, GetLastError());
        if (path[0]) {
            SetLastError(0xBEEF);
            ok = SetICMProfileA(d, path);
            printf("icm SetICMProfileA %s its-own: %d error=%lu\n", which, ok, GetLastError());
        }
        memset(ramp, 0x55, sizeof ramp);
        SetLastError(0xBEEF);
        ok = GetDeviceGammaRamp(d, ramp);
        printf("icm GetDeviceGammaRamp %s: %d error=%lu red=%04x,%04x,%04x,%04x,%04x green=%04x,%04x blue=%04x,%04x\n", which, ok, GetLastError(), ramp[0][0], ramp[0][1],
               ramp[0][2], ramp[0][128], ramp[0][255], ramp[1][1], ramp[1][255], ramp[2][1], ramp[2][255]);
        if (ok) {
            SetLastError(0xBEEF);
            ok = SetDeviceGammaRamp(d, ramp);
            printf("icm SetDeviceGammaRamp %s same: %d error=%lu\n", which, ok, GetLastError());
        } else {
            int j;
            for (j = 0; j < 256; j++)
                other[0][j] = other[1][j] = other[2][j] = (WORD)(j * 257);
            SetLastError(0xBEEF);
            ok = SetDeviceGammaRamp(d, other);
            printf("icm SetDeviceGammaRamp %s straight: %d error=%lu\n", which, ok, GetLastError());
        }
        SetLastError(0xBEEF);
        ok = GetDeviceGammaRamp(d, NULL);
        printf("icm GetDeviceGammaRamp %s null-ramp: %d error=%lu\n", which, ok, GetLastError());
        SetLastError(0xBEEF);
        ok = SetDeviceGammaRamp(d, NULL);
        printf("icm SetDeviceGammaRamp %s null-ramp: %d error=%lu\n", which, ok, GetLastError());
    }
    SetLastError(0xBEEF);
    v = EnumICMProfilesA(NULL, profile_a, 1);
    printf("icm EnumICMProfilesA null-dc: %d error=%lu\n", v, GetLastError());
    SetLastError(0xBEEF);
    ok = SetICMProfileA(NULL, (LPSTR)"x.icm");
    printf("icm SetICMProfileA null-dc: %d error=%lu\n", ok, GetLastError());
    SetLastError(0xBEEF);
    ok = GetDeviceGammaRamp(NULL, ramp);
    printf("icm GetDeviceGammaRamp null-dc: %d error=%lu\n", ok, GetLastError());
    SetLastError(0xBEEF);
    ok = SetDeviceGammaRamp(NULL, ramp);
    printf("icm SetDeviceGammaRamp null-dc: %d error=%lu\n", ok, GetLastError());
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
}

/* ── D3DKMT adapter handles ─────────────────────────────────────────── */

typedef struct {
    WCHAR DeviceName[32];
    UINT hAdapter;
    LUID AdapterLuid;
    UINT VidPnSourceId;
} OpenByName;

typedef struct {
    UINT hAdapter;
} CloseAdapter;

typedef LONG (WINAPI *KmtCall)(void *);

static void kmt(void)
{
    KmtCall open = (KmtCall)GetProcAddress(gdi32, "D3DKMTOpenAdapterFromGdiDisplayName");
    KmtCall close = (KmtCall)GetProcAddress(gdi32, "D3DKMTCloseAdapter");
    DISPLAY_DEVICEW dd;
    OpenByName o, second;
    CloseAdapter c;
    LONG st;
    printf("kmt exports: open=%d close=%d size=%u\n", open != NULL, close != NULL, (unsigned)sizeof o);
    if (!open || !close)
        return;
    memset(&dd, 0, sizeof dd);
    dd.cb = sizeof dd;
    EnumDisplayDevicesW(NULL, 0, &dd, 0);
    printf("kmt first display: %ls\n", dd.DeviceName);
    memset(&o, 0x55, sizeof o);
    lstrcpyW(o.DeviceName, dd.DeviceName);
    st = open(&o);
    printf("kmt open display: %08lx handle=%s luid=%s source=%u\n", st, o.hAdapter == 0x55555555 ? "untouched" : o.hAdapter ? "set" : "zero",
           o.AdapterLuid.LowPart == 0x55555555 ? "untouched" : (o.AdapterLuid.LowPart || o.AdapterLuid.HighPart) ? "set" : "zero", o.VidPnSourceId);
    memset(&second, 0x55, sizeof second);
    lstrcpyW(second.DeviceName, dd.DeviceName);
    st = open(&second);
    printf("kmt open again: %08lx same-handle=%d same-luid=%d\n", st, second.hAdapter == o.hAdapter,
           second.AdapterLuid.LowPart == o.AdapterLuid.LowPart && second.AdapterLuid.HighPart == o.AdapterLuid.HighPart);
    c.hAdapter = second.hAdapter;
    printf("kmt close second: %08lx\n", close(&c));
    c.hAdapter = o.hAdapter;
    printf("kmt close: %08lx\n", close(&c));
    printf("kmt close twice: %08lx\n", close(&c));
    c.hAdapter = 0;
    printf("kmt close zero: %08lx\n", close(&c));
    c.hAdapter = 0x12345678;
    printf("kmt close unknown: %08lx\n", close(&c));
    printf("kmt close null: %08lx\n", close(NULL));
    printf("kmt open null: %08lx\n", open(NULL));
    memset(&o, 0x55, sizeof o);
    o.DeviceName[0] = 0;
    st = open(&o);
    printf("kmt open empty-name: %08lx handle=%s\n", st, o.hAdapter == 0x55555555 ? "untouched" : o.hAdapter ? "set" : "zero");
    memset(&o, 0x55, sizeof o);
    lstrcpyW(o.DeviceName, L"\\\\.\\DISPLAY99");
    st = open(&o);
    printf("kmt open no-such-display: %08lx handle=%s\n", st, o.hAdapter == 0x55555555 ? "untouched" : o.hAdapter ? "set" : "zero");
    memset(&o, 0x55, sizeof o);
    lstrcpyW(o.DeviceName, L"display");
    st = open(&o);
    printf("kmt open other-text: %08lx handle=%s\n", st, o.hAdapter == 0x55555555 ? "untouched" : o.hAdapter ? "set" : "zero");
}

/* ── Double-click time, swapped buttons, system colours, class words ── */

static int colour_changes;

static LRESULT CALLBACK plain_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_SYSCOLORCHANGE)
        colour_changes++;
    return DefWindowProcW(w, msg, wp, lp);
}

static HWND plain_window(int extra)
{
    static int made;
    WNDCLASSW wc;
    WCHAR name[32];
    wsprintfW(name, L"gui2261-%d", made++);
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = plain_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = name;
    wc.cbClsExtra = extra;
    RegisterClassW(&wc);
    return CreateWindowW(name, L"gui2261", WS_OVERLAPPEDWINDOW, 0, 0, 200, 200, NULL, NULL, wc.hInstance, NULL);
}

static void class_word(const char *what, HWND w, int index, WORD value)
{
    WORD r, after;
    DWORD e;
    SetLastError(0xBEEF);
    r = SetClassWord(w, index, value);
    e = GetLastError();
    SetLastError(0xBEEF);
    after = GetClassWord(w, index);
    printf("user SetClassWord %s index=%d: %#x error=%lu then GetClassWord=%#x error=%lu\n", what, index, r, e, after, GetLastError());
}

static void state(void)
{
    UINT time0 = GetDoubleClickTime();
    static const UINT times[] = {300, 0, 1, 5000, 5001, 0x7FFFFFFF, 0xFFFFFFFF};
    BOOL ok, swapped0;
    int i;
    INT ids[2];
    COLORREF colours[2], face0, window0;
    HBRUSH brush;
    LOGBRUSH lb;
    HWND w;
    printf("user GetDoubleClickTime at-start: %u\n", time0);
    for (i = 0; i < 7; i++) {
        SetLastError(0xBEEF);
        ok = SetDoubleClickTime(times[i]);
        printf("user SetDoubleClickTime %u: %d error=%lu now=%u\n", times[i], ok, GetLastError(), GetDoubleClickTime());
    }
    SetDoubleClickTime(time0);

    swapped0 = GetSystemMetrics(SM_SWAPBUTTON);
    printf("user swapped at-start: %d\n", swapped0);
    ok = SwapMouseButton(TRUE);
    printf("user SwapMouseButton TRUE: %d metric=%d\n", ok, GetSystemMetrics(SM_SWAPBUTTON));
    ok = SwapMouseButton(TRUE);
    printf("user SwapMouseButton TRUE again: %d metric=%d\n", ok, GetSystemMetrics(SM_SWAPBUTTON));
    ok = SwapMouseButton(2);
    printf("user SwapMouseButton 2: %d metric=%d\n", ok, GetSystemMetrics(SM_SWAPBUTTON));
    ok = SwapMouseButton(FALSE);
    printf("user SwapMouseButton FALSE: %d metric=%d\n", ok, GetSystemMetrics(SM_SWAPBUTTON));
    ok = SwapMouseButton(FALSE);
    printf("user SwapMouseButton FALSE again: %d metric=%d\n", ok, GetSystemMetrics(SM_SWAPBUTTON));
    SwapMouseButton(swapped0);

    w = plain_window(0);
    pump();
    face0 = GetSysColor(COLOR_3DFACE);
    window0 = GetSysColor(COLOR_WINDOW);
    brush = GetSysColorBrush(COLOR_3DFACE);
    ids[0] = COLOR_3DFACE;
    colours[0] = 0x123456;
    colour_changes = 0;
    SetLastError(0xBEEF);
    ok = SetSysColors(1, ids, colours);
    printf("user SetSysColors one: %d error=%lu colour=%06lx changes-sent=%d", ok, GetLastError(), GetSysColor(COLOR_3DFACE), colour_changes);
    pump();
    memset(&lb, 0, sizeof lb);
    GetObjectW(brush, sizeof lb, &lb);
    printf(" after-pump=%d same-brush=%d old-brush-colour=%06lx", colour_changes, GetSysColorBrush(COLOR_3DFACE) == brush, lb.lbColor);
    GetObjectW(GetSysColorBrush(COLOR_3DFACE), sizeof lb, &lb);
    printf(" brush-colour=%06lx\n", lb.lbColor);
    ids[0] = COLOR_3DFACE;
    ids[1] = COLOR_WINDOW;
    colours[0] = 0x01020304;
    colours[1] = 0x00ABCDEF;
    colour_changes = 0;
    ok = SetSysColors(2, ids, colours);
    pump();
    printf("user SetSysColors two: %d face=%08lx window=%08lx changes=%d\n", ok, GetSysColor(COLOR_3DFACE), GetSysColor(COLOR_WINDOW), colour_changes);
    colour_changes = 0;
    SetLastError(0xBEEF);
    ok = SetSysColors(0, ids, colours);
    pump();
    printf("user SetSysColors none: %d error=%lu changes=%d\n", ok, GetLastError(), colour_changes);
    ids[0] = 31;
    colours[0] = 0x111111;
    colour_changes = 0;
    SetLastError(0xBEEF);
    ok = SetSysColors(1, ids, colours);
    pump();
    printf("user SetSysColors index-31: %d error=%lu colour=%06lx changes=%d\n", ok, GetLastError(), GetSysColor(31), colour_changes);
    ids[0] = -1;
    SetLastError(0xBEEF);
    ok = SetSysColors(1, ids, colours);
    pump();
    printf("user SetSysColors index--1: %d error=%lu\n", ok, GetLastError());
    ids[0] = 500;
    ids[1] = COLOR_WINDOW;
    colours[1] = 0x222222;
    SetLastError(0xBEEF);
    ok = SetSysColors(2, ids, colours);
    pump();
    printf("user SetSysColors bad-then-good: %d error=%lu window=%06lx\n", ok, GetLastError(), GetSysColor(COLOR_WINDOW));
    printf("user GetSysColor out-of-range: 31=%06lx 500=%06lx brush31=%s\n", GetSysColor(31), GetSysColor(500), GetSysColorBrush(31) ? "handle" : "null");
    ids[0] = COLOR_3DFACE;
    ids[1] = COLOR_WINDOW;
    colours[0] = face0;
    colours[1] = window0;
    SetSysColors(2, ids, colours);
    pump();
    DestroyWindow(w);

    w = plain_window(6);
    class_word("first", w, 0, 0x1234);
    class_word("again", w, 0, 0x5678);
    class_word("last-whole", w, 4, 0x9ABC);
    class_word("half-past", w, 5, 0x1111);
    class_word("past", w, 6, 0x1111);
    class_word("atom", w, GCW_ATOM, 0x1111);
    class_word("minus-2", w, -2, 0x1111);
    class_word("minus-8", w, -8, 0x1111);
    class_word("null-window", NULL, 0, 0x1111);
    printf("user GetClassLong after: %08lx atom-is-class=%d\n", GetClassLongW(w, 0), GetClassWord(w, GCW_ATOM) == (WORD)GetClassLongW(w, GCW_ATOM));
    DestroyWindow(w);
    w = plain_window(0);
    class_word("no-extra", w, 0, 0x1111);
    DestroyWindow(w);
}

/* ── Packed DDE lParams and DDEML string handles ────────────────────── */

static HDDEDATA CALLBACK dde_proc(UINT type, UINT fmt, HCONV conv, HSZ a, HSZ b, HDDEDATA data, ULONG_PTR d1, ULONG_PTR d2)
{
    (void)type; (void)fmt; (void)conv; (void)a; (void)b; (void)data; (void)d1; (void)d2;
    return NULL;
}

static void dde(void)
{
    static const UINT msgs[] = {WM_DDE_INITIATE, WM_DDE_TERMINATE, WM_DDE_ADVISE, WM_DDE_UNADVISE, WM_DDE_ACK, WM_DDE_DATA, WM_DDE_REQUEST, WM_DDE_POKE, WM_DDE_EXECUTE, 0, WM_USER};
    static const char *names[] = {"INITIATE", "TERMINATE", "ADVISE", "UNADVISE", "ACK", "DATA", "REQUEST", "POKE", "EXECUTE", "0", "WM_USER"};
    int i;
    DWORD inst = 0;
    UINT err;
    HSZ abc, upper, abd, again, zebra;
    CONVINFO ci;
    for (i = 0; i < 11; i++) {
        UINT_PTR lo = 0x55, hi = 0x55;
        LPARAM lp, reused;
        BOOL ok, freed;
        const char *kind;
        SIZE_T size = 0;
        SetLastError(0xBEEF);
        lp = PackDDElParam(msgs[i], 0x1234, 0x5678);
        kind = lp == (LPARAM)MAKELONG(0x1234, 0x5678) ? "the-two-words" : lp == 0x5678 ? "the-high" : lp == 0 ? "zero" : "memory";
        if (!strcmp(kind, "memory"))
            size = GlobalSize((HGLOBAL)lp);
        ok = UnpackDDElParam(msgs[i], lp, &lo, &hi);
        printf("dde Pack %s: %s size=%lu unpack=%d lo=%#lx hi=%#lx", names[i], kind, (unsigned long)size, ok, (unsigned long)lo, (unsigned long)hi);
        reused = ReuseDDElParam(lp, msgs[i], msgs[i], 0x1111, 0x2222);
        lo = hi = 0x55;
        UnpackDDElParam(msgs[i], reused, &lo, &hi);
        printf(" reuse=%s lo=%#lx hi=%#lx", reused == lp ? "same" : reused == (LPARAM)MAKELONG(0x1111, 0x2222) ? "the-two-words" : reused == 0x2222 ? "the-high" : "other",
               (unsigned long)lo, (unsigned long)hi);
        SetLastError(0xBEEF);
        freed = FreeDDElParam(msgs[i], reused);
        printf(" free=%d error=%lu\n", freed, GetLastError());
    }
    {
        UINT_PTR lo = 0x55, hi = 0x55;
        LPARAM lp = PackDDElParam(WM_DDE_ACK, 0x11112222, 0x33334444);
        UnpackDDElParam(WM_DDE_ACK, lp, &lo, &hi);
        printf("dde Pack ACK wide-values: lo=%#lx hi=%#lx", (unsigned long)lo, (unsigned long)hi);
        printf(" unpack-without-outs=%d", UnpackDDElParam(WM_DDE_ACK, lp, NULL, NULL));
        printf(" reuse-to-EXECUTE=%s", ReuseDDElParam(lp, WM_DDE_ACK, WM_DDE_EXECUTE, 0x1111, 0x2222) == 0x2222 ? "the-high" : "other");
        printf("\n");
        lp = PackDDElParam(WM_DDE_EXECUTE, 0x1234, 0x5678);
        lp = ReuseDDElParam(lp, WM_DDE_EXECUTE, WM_DDE_ACK, 0x1111, 0x2222);
        lo = hi = 0x55;
        UnpackDDElParam(WM_DDE_ACK, lp, &lo, &hi);
        printf("dde Reuse EXECUTE-to-ACK: %s lo=%#lx hi=%#lx free=%d\n", lp == (LPARAM)MAKELONG(0x1111, 0x2222) ? "the-two-words" : "memory", (unsigned long)lo,
               (unsigned long)hi, FreeDDElParam(WM_DDE_ACK, lp));
        SetLastError(0xBEEF);
        printf("dde Free ACK zero: %d error=%lu\n", FreeDDElParam(WM_DDE_ACK, 0), GetLastError());
        SetLastError(0xBEEF);
        printf("dde Free EXECUTE any: %d error=%lu\n", FreeDDElParam(WM_DDE_EXECUTE, 0x1234), GetLastError());
        lo = hi = 0x55;
        SetLastError(0xBEEF);
        printf("dde Unpack ACK zero: %d", UnpackDDElParam(WM_DDE_ACK, 0, &lo, &hi));
        printf(" lo=%#lx hi=%#lx error=%lu\n", (unsigned long)lo, (unsigned long)hi, GetLastError());
    }

    err = DdeInitializeW(&inst, dde_proc, APPCMD_CLIENTONLY, 0);
    printf("dde DdeInitialize: %u\n", err);
    abc = DdeCreateStringHandleW(inst, L"abc", CP_WINUNICODE);
    upper = DdeCreateStringHandleW(inst, L"ABC", CP_WINUNICODE);
    abd = DdeCreateStringHandleW(inst, L"abd", CP_WINUNICODE);
    zebra = DdeCreateStringHandleW(inst, L"Zebra", CP_WINUNICODE);
    again = DdeCreateStringHandleW(inst, L"abc", CP_WINUNICODE);
    printf("dde handles: other-case-same=%d again-same=%d abd-above-abc=%d zebra-above-abd=%d\n", abc == upper, abc == again, (UINT_PTR)abd > (UINT_PTR)abc,
           (UINT_PTR)zebra > (UINT_PTR)abd);
    printf("dde DdeCmpStringHandles: same=%d other-case=%d abc-abd=%d abd-abc=%d abd-zebra=%d zebra-abd=%d null-abc=%d abc-null=%d nulls=%d\n", DdeCmpStringHandles(abc, again),
           DdeCmpStringHandles(abc, upper), DdeCmpStringHandles(abc, abd), DdeCmpStringHandles(abd, abc), DdeCmpStringHandles(abd, zebra), DdeCmpStringHandles(zebra, abd),
           DdeCmpStringHandles(0, abc), DdeCmpStringHandles(abc, 0), DdeCmpStringHandles(0, 0));
    memset(&ci, 0, sizeof ci);
    ci.cb = sizeof ci;
    printf("dde DdeQueryConvInfo null: %u", DdeQueryConvInfo(NULL, QID_SYNC, &ci));
    printf(" error=%#x\n", DdeGetLastError(inst));
    printf("dde DdeQueryConvInfo unknown: %u", DdeQueryConvInfo((HCONV)(UINT_PTR)0x12345, QID_SYNC, &ci));
    printf(" error=%#x\n", DdeGetLastError(inst));
    printf("dde DdeQueryConvInfo null-info: %u", DdeQueryConvInfo(NULL, QID_SYNC, NULL));
    printf(" error=%#x\n", DdeGetLastError(inst));
    printf("dde sizes: CONVINFO=%u\n", (unsigned)sizeof ci);
    DdeUninitialize(inst);
}

/* ── Window stations and desktops ───────────────────────────────────── */

static int names_seen;

static BOOL CALLBACK name_a(LPSTR name, LPARAM data)
{
    printf("winsta   %s A %d: %s\n", (const char *)data, names_seen++, name);
    return TRUE;
}

static BOOL CALLBACK name_w(LPWSTR name, LPARAM data)
{
    printf("winsta   %s W %d: %ls\n", (const char *)data, names_seen++, name);
    return TRUE;
}

static BOOL CALLBACK name_stop(LPSTR name, LPARAM data)
{
    (void)name;
    names_seen++;
    SetLastError((DWORD)data);
    return FALSE;
}

static void winsta(void)
{
    char name[128];
    DWORD need = 0;
    BOOL ok;
    HWINSTA sta = GetProcessWindowStation();
    name[0] = 0;
    GetUserObjectInformationA(sta, UOI_NAME, name, sizeof name, &need);
    printf("winsta station: %s\n", name);
    name[0] = 0;
    GetUserObjectInformationA(GetThreadDesktop(GetCurrentThreadId()), UOI_NAME, name, sizeof name, &need);
    printf("winsta desktop: %s\n", name);
    names_seen = 0;
    SetLastError(0xBEEF);
    ok = EnumWindowStationsA(name_a, (LPARAM) "stations");
    printf("winsta EnumWindowStationsA: %d count=%d error=%lu\n", ok, names_seen, GetLastError());
    names_seen = 0;
    SetLastError(0xBEEF);
    ok = EnumWindowStationsW(name_w, (LPARAM) "stations");
    printf("winsta EnumWindowStationsW: %d count=%d error=%lu\n", ok, names_seen, GetLastError());
    names_seen = 0;
    SetLastError(0xBEEF);
    ok = EnumWindowStationsA(name_stop, 0xDEAD);
    printf("winsta EnumWindowStationsA stopped: %d count=%d error=%#lx\n", ok, names_seen, GetLastError());
    names_seen = 0;
    SetLastError(0xBEEF);
    ok = EnumDesktopsA(sta, name_a, (LPARAM) "desktops");
    printf("winsta EnumDesktopsA station: %d count=%d error=%lu\n", ok, names_seen, GetLastError());
    names_seen = 0;
    SetLastError(0xBEEF);
    ok = EnumDesktopsW(sta, name_w, (LPARAM) "desktops");
    printf("winsta EnumDesktopsW station: %d count=%d error=%lu\n", ok, names_seen, GetLastError());
    names_seen = 0;
    SetLastError(0xBEEF);
    ok = EnumDesktopsA(NULL, name_a, (LPARAM) "desktops-of-null");
    printf("winsta EnumDesktopsA null-station: %d count=%d error=%lu\n", ok, names_seen, GetLastError());
    names_seen = 0;
    SetLastError(0xBEEF);
    ok = EnumDesktopsA(sta, name_stop, 0xDEAD);
    printf("winsta EnumDesktopsA stopped: %d count=%d error=%#lx\n", ok, names_seen, GetLastError());
    names_seen = 0;
    SetLastError(0xBEEF);
    ok = EnumDesktopsA((HWINSTA)(UINT_PTR)0x12344, name_a, (LPARAM) "desktops-of-unknown");
    printf("winsta EnumDesktopsA unknown-station: %d count=%d error=%lu\n", ok, names_seen, GetLastError());
}

/* ── A list box's items per column ──────────────────────────────────── */

static void listbox_case(const char *what, DWORD style, int width, int height, int items, int column)
{
    HWND lb = CreateWindowW(L"LISTBOX", L"", WS_POPUP | style, 0, 0, width, height, NULL, NULL, NULL, NULL);
    RECT rc;
    int i;
    DWORD info, by_message;
    for (i = 0; i < items; i++)
        SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"item");
    if (column)
        SendMessageW(lb, LB_SETCOLUMNWIDTH, column, 0);
    GetClientRect(lb, &rc);
    SetLastError(0xBEEF);
    info = GetListBoxInfo(lb);
    by_message = (DWORD)SendMessageW(lb, LB_GETLISTBOXINFO, 0, 0);
    printf("listbox %s: info=%lu by-message=%lu error=%lu client=%ld,%ld item-height=%ld count=%ld\n", what, info, by_message, GetLastError(), rc.right, rc.bottom,
           (long)SendMessageW(lb, LB_GETITEMHEIGHT, 0, 0), (long)SendMessageW(lb, LB_GETCOUNT, 0, 0));
    DestroyWindow(lb);
}

static void listbox(void)
{
    HWND other;
    listbox_case("plain", WS_BORDER, 100, 100, 20, 0);
    listbox_case("plain-empty", WS_BORDER, 100, 100, 0, 0);
    listbox_case("plain-short", WS_BORDER | LBS_NOINTEGRALHEIGHT, 100, 10, 3, 0);
    listbox_case("columns", WS_BORDER | LBS_MULTICOLUMN, 200, 100, 20, 0);
    listbox_case("columns-empty", WS_BORDER | LBS_MULTICOLUMN, 200, 100, 0, 0);
    listbox_case("columns-narrow", WS_BORDER | LBS_MULTICOLUMN, 200, 100, 20, 30);
    listbox_case("columns-tall", WS_BORDER | LBS_MULTICOLUMN | LBS_NOINTEGRALHEIGHT, 200, 170, 5, 0);
    listbox_case("columns-flat", WS_BORDER | LBS_MULTICOLUMN | LBS_NOINTEGRALHEIGHT, 200, 10, 5, 0);
    listbox_case("columns-no-border", LBS_MULTICOLUMN | LBS_NOINTEGRALHEIGHT, 200, 55, 5, 0);
    other = CreateWindowW(L"BUTTON", L"", WS_POPUP, 0, 0, 50, 50, NULL, NULL, NULL, NULL);
    SetLastError(0xBEEF);
    printf("listbox button: info=%lu error=%lu\n", GetListBoxInfo(other), GetLastError());
    DestroyWindow(other);
    SetLastError(0xBEEF);
    printf("listbox null: info=%lu error=%lu\n", GetListBoxInfo(NULL), GetLastError());
    SetLastError(0xBEEF);
    printf("listbox unknown: info=%lu error=%lu\n", GetListBoxInfo((HWND)(UINT_PTR)0x12344), GetLastError());
}

/* ── OemKeyScan ─────────────────────────────────────────────────────── */

static void oemkey(void)
{
    int c;
    char layout[KL_NAMELENGTH];
    GetKeyboardLayoutNameA(layout);
    printf("oemkey layout: %s OEMCP=%u\n", layout, GetOEMCP());
    for (c = 0; c < 256; c++) {
        char oem = (char)c;
        WCHAR wide = 0;
        SHORT vk;
        OemToCharBuffW(&oem, &wide, 1);
        vk = VkKeyScanW(wide);
        printf("oemkey %02x: %08lx wide=%04x vkscan=%04x vsc=%02x\n", c, OemKeyScan((WORD)c), wide, (WORD)vk, vk == -1 ? 0 : MapVirtualKeyW(vk & 0xFF, MAPVK_VK_TO_VSC));
    }
    printf("oemkey 0x141: %08lx\n", OemKeyScan(0x141));
    printf("oemkey 0xff41: %08lx\n", OemKeyScan(0xFF41));
}

/* ── The old SetWindowsHook ─────────────────────────────────────────── */

static int cbt_calls;
static HHOOK cbt_hook;

static LRESULT CALLBACK cbt_proc(int code, WPARAM wp, LPARAM lp)
{
    cbt_calls++;
    return CallNextHookEx(cbt_hook, code, wp, lp);
}

static LRESULT CALLBACK cbt_proc2(int code, WPARAM wp, LPARAM lp)
{
    return CallNextHookEx(NULL, code, wp, lp);
}

static const char *hook_value(HHOOK h)
{
    static char text[32];
    UINT_PTR v = (UINT_PTR)h;
    if (!v)
        return "null";
    if (v == (UINT_PTR)-1)
        return "-1";
    if (v < 0x10000)
        sprintf(text, "small-%u", (unsigned)v);
    else
        strcpy(text, "handle");
    return text;
}

static void hook(void)
{
    HWND w;
    BOOL ok;
    HHOOK h;
    SetLastError(0xBEEF);
    cbt_hook = SetWindowsHookA(WH_CBT, cbt_proc);
    printf("hook SetWindowsHookA WH_CBT: %s error=%lu\n", hook_value(cbt_hook), GetLastError());
    h = SetWindowsHookA(WH_CBT, cbt_proc2);
    printf("hook SetWindowsHookA WH_CBT second: %s same-as-first=%d\n", hook_value(h), h == cbt_hook);
    printf("hook UnhookWindowsHook second: %d\n", UnhookWindowsHook(WH_CBT, cbt_proc2));
    w = plain_window(0);
    printf("hook calls making a window: %s\n", cbt_calls ? "some" : "none");
    DestroyWindow(w);
    SetLastError(0xBEEF);
    ok = UnhookWindowsHook(WH_CBT, cbt_proc2);
    printf("hook UnhookWindowsHook other-proc: %d error=%lu\n", ok, GetLastError());
    SetLastError(0xBEEF);
    ok = UnhookWindowsHook(WH_KEYBOARD, cbt_proc);
    printf("hook UnhookWindowsHook other-kind: %d error=%lu\n", ok, GetLastError());
    SetLastError(0xBEEF);
    ok = UnhookWindowsHook(WH_CBT, cbt_proc);
    printf("hook UnhookWindowsHook: %d error=%lu\n", ok, GetLastError());
    cbt_calls = 0;
    w = plain_window(0);
    printf("hook calls after unhooking: %s\n", cbt_calls ? "some" : "none");
    DestroyWindow(w);
    SetLastError(0xBEEF);
    ok = UnhookWindowsHook(WH_CBT, cbt_proc);
    printf("hook UnhookWindowsHook twice: %d error=%lu\n", ok, GetLastError());
    SetLastError(0xBEEF);
    h = SetWindowsHookW(WH_CBT, cbt_proc2);
    printf("hook SetWindowsHookW WH_CBT: %s error=%lu unhook-ex=%d\n", hook_value(h), GetLastError(), UnhookWindowsHookEx(h));
    SetLastError(0xBEEF);
    h = SetWindowsHookA(99, cbt_proc2);
    printf("hook SetWindowsHookA kind-99: %s error=%lu\n", hook_value(h), GetLastError());
    SetLastError(0xBEEF);
    h = SetWindowsHookA(WH_CBT, NULL);
    printf("hook SetWindowsHookA null-proc: %s error=%lu\n", hook_value(h), GetLastError());
    if (h)
        UnhookWindowsHookEx(h);
    SetLastError(0xBEEF);
    h = SetWindowsHookA(WH_KEYBOARD_LL, cbt_proc2);
    printf("hook SetWindowsHookA low-level-keyboard: %s error=%lu\n", hook_value(h), GetLastError());
    if (h)
        UnhookWindowsHookEx(h);
    SetLastError(0xBEEF);
    h = SetWindowsHookA(WH_JOURNALRECORD, cbt_proc2);
    printf("hook SetWindowsHookA journal-record: %s error=%lu\n", hook_value(h), GetLastError());
    if (h)
        UnhookWindowsHookEx(h);
}

/* ── BroadcastSystemMessage ─────────────────────────────────────────── */

static UINT private_message;
static int private_seen;
static LRESULT private_answer = TRUE;

static LRESULT CALLBACK broadcast_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == private_message && private_message) {
        private_seen++;
        return private_answer;
    }
    return DefWindowProcW(w, msg, wp, lp);
}

static void broadcast_case(const char *what, DWORD flags, DWORD *recipients, UINT msg)
{
    long r;
    DWORD before = recipients ? *recipients : 0;
    private_seen = 0;
    SetLastError(0xBEEF);
    r = BroadcastSystemMessageA(flags | BSF_NOHANG, recipients, msg, 0, 0);
    printf("broadcast A %s: %ld error=%lu recipients=%#lx->%#lx seen=%d", what, r, GetLastError(), before, recipients ? *recipients : 0, private_seen);
    pump();
    printf(" after-pump=%d\n", private_seen);
}

static void broadcast(void)
{
    WNDCLASSW wc;
    HWND w;
    DWORD who;
    BSMINFO info;
    long r;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = broadcast_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"gui2261-broadcast";
    RegisterClassW(&wc);
    w = CreateWindowW(wc.lpszClassName, L"gui2261", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, NULL, NULL, wc.hInstance, NULL);
    private_message = RegisterWindowMessageW(L"gui2261-broadcast-message");
    pump();

    who = BSM_APPLICATIONS;
    broadcast_case("applications send", 0, &who, private_message);
    who = BSM_APPLICATIONS;
    broadcast_case("applications post", BSF_POSTMESSAGE, &who, private_message);
    who = BSM_APPLICATIONS;
    broadcast_case("applications query", BSF_QUERY, &who, private_message);
    who = BSM_APPLICATIONS;
    private_answer = BROADCAST_QUERY_DENY;
    broadcast_case("applications query-denied", BSF_QUERY, &who, private_message);
    who = BSM_APPLICATIONS;
    broadcast_case("applications send-answer-ignored", 0, &who, private_message);
    who = BSM_APPLICATIONS;
    private_answer = 0;
    broadcast_case("applications query-answer-0", BSF_QUERY, &who, private_message);
    private_answer = TRUE;
    who = BSM_APPLICATIONS;
    broadcast_case("applications query-and-post", BSF_QUERY | BSF_POSTMESSAGE, &who, private_message);
    who = BSM_APPLICATIONS;
    broadcast_case("applications ignore-current-task", BSF_IGNORECURRENTTASK, &who, private_message);
    who = BSM_ALLCOMPONENTS;
    broadcast_case("all-components", 0, &who, private_message);
    who = 0xFFFFFFF0;
    broadcast_case("recipients-0xfffffff0", 0, &who, private_message);
    who = BSM_VXDS;
    broadcast_case("vxds", 0, &who, private_message);
    broadcast_case("null-recipients", 0, NULL, private_message);
    who = BSM_APPLICATIONS;
    broadcast_case("flags-0x80000000", 0x80000000, &who, private_message);
    who = BSM_APPLICATIONS;
    broadcast_case("message-WM_NULL", 0, &who, WM_NULL);

    who = BSM_APPLICATIONS;
    private_seen = 0;
    SetLastError(0xBEEF);
    r = BroadcastSystemMessageW(BSF_NOHANG, &who, private_message, 0, 0);
    printf("broadcast W send: %ld error=%lu seen=%d\n", r, GetLastError(), private_seen);
    memset(&info, 0x55, sizeof info);
    info.cbSize = sizeof info;
    who = BSM_APPLICATIONS;
    private_seen = 0;
    SetLastError(0xBEEF);
    r = BroadcastSystemMessageExA(BSF_NOHANG, &who, private_message, 0, 0, &info);
    printf("broadcast ExA send: %ld error=%lu seen=%d info-window=%s size=%u\n", r, GetLastError(), private_seen,
           info.hwnd == w ? "ours" : info.hwnd == NULL ? "null" : "untouched-or-other", (unsigned)sizeof info);
    private_answer = BROADCAST_QUERY_DENY;
    memset(&info, 0x55, sizeof info);
    info.cbSize = sizeof info;
    who = BSM_APPLICATIONS;
    SetLastError(0xBEEF);
    r = BroadcastSystemMessageExW(BSF_NOHANG | BSF_QUERY, &who, private_message, 0, 0, &info);
    printf("broadcast ExW query-denied: %ld error=%lu info-window=%s\n", r, GetLastError(), info.hwnd == w ? "ours" : info.hwnd == NULL ? "null" : "untouched-or-other");
    private_answer = TRUE;
    who = BSM_APPLICATIONS;
    SetLastError(0xBEEF);
    r = BroadcastSystemMessageExW(BSF_NOHANG, &who, private_message, 0, 0, NULL);
    printf("broadcast ExW null-info: %ld error=%lu\n", r, GetLastError());
    memset(&info, 0x55, sizeof info);
    info.cbSize = 4;
    who = BSM_APPLICATIONS;
    SetLastError(0xBEEF);
    r = BroadcastSystemMessageExW(BSF_NOHANG, &who, private_message, 0, 0, &info);
    printf("broadcast ExW info-size-4: %ld error=%lu\n", r, GetLastError());
    DestroyWindow(w);
}

/* ── IMM ────────────────────────────────────────────────────────────── */

static void imm(const char *how)
{
    HWND w;
    HIMC c;
    BOOL ok;
    if (!strcmp(how, "imm-off")) {
        SetLastError(0xBEEF);
        ok = ImmDisableIME(0);
        printf("imm ImmDisableIME 0 before-windows: %d error=%lu\n", ok, GetLastError());
    } else if (!strcmp(how, "imm-all")) {
        SetLastError(0xBEEF);
        ok = ImmDisableIME((DWORD)-1);
        printf("imm ImmDisableIME -1 before-windows: %d error=%lu\n", ok, GetLastError());
    }
    w = plain_window(0);
    printf("imm %s default-ime-window: %s\n", how, ImmGetDefaultIMEWnd(w) ? "window" : "null");
    c = ImmGetContext(w);
    printf("imm %s context: %s\n", how, c ? "handle" : "null");
    SetLastError(0xBEEF);
    ok = ImmSetCompositionStringA(c, SCS_SETSTR, (void *)"ab", 2, NULL, 0);
    printf("imm %s ImmSetCompositionStringA: %d error=%lu\n", how, ok, GetLastError());
    SetLastError(0xBEEF);
    ok = ImmSetCompositionStringW(c, SCS_SETSTR, (void *)L"ab", 4, NULL, 0);
    printf("imm %s ImmSetCompositionStringW: %d error=%lu\n", how, ok, GetLastError());
    SetLastError(0xBEEF);
    ok = ImmSetCompositionStringA(NULL, SCS_SETSTR, (void *)"ab", 2, NULL, 0);
    printf("imm %s ImmSetCompositionStringA null-context: %d error=%lu\n", how, ok, GetLastError());
    if (c)
        ImmReleaseContext(w, c);
    SetLastError(0xBEEF);
    ok = ImmDisableIME(0);
    printf("imm %s ImmDisableIME 0 with-a-window: %d error=%lu default-ime-window=%s\n", how, ok, GetLastError(), ImmGetDefaultIMEWnd(w) ? "window" : "null");
    SetLastError(0xBEEF);
    ok = ImmDisableIME(GetCurrentThreadId());
    printf("imm %s ImmDisableIME this-thread: %d error=%lu\n", how, ok, GetLastError());
    SetLastError(0xBEEF);
    ok = ImmDisableIME(0x7FFFFFF0);
    printf("imm %s ImmDisableIME unknown-thread: %d error=%lu\n", how, ok, GetLastError());
    DestroyWindow(w);
}

/* ── The sizes GetObject answers ────────────────────────────────────── */

static void object_case(const char *what, HANDLE h, int whole)
{
    char buf[512];
    static const int deltas[] = {0, 1, -1, 100};
    int i, r;
    SetLastError(0xBEEF);
    r = GetObjectA(h, 0, NULL);
    printf("object %s: struct=%d no-buffer=%d error=%lu", what, whole, r, GetLastError());
    for (i = 0; i < 4; i++) {
        memset(buf, 0x55, sizeof buf);
        SetLastError(0xBEEF);
        r = GetObjectA(h, whole + deltas[i], buf);
        printf(" size%+d=%d(e%lu,%s)", deltas[i], r, GetLastError(), (buf[whole - 1] & 0xFF) == 0x55 && (buf[0] & 0xFF) == 0x55 ? "untouched" : "written");
    }
    SetLastError(0xBEEF);
    r = GetObjectA(h, 0, buf);
    printf(" size-0-with-buffer=%d(e%lu)", r, GetLastError());
    SetLastError(0xBEEF);
    r = GetObjectA(h, whole, NULL);
    printf(" size-without-buffer=%d(e%lu)", r, GetLastError());
    SetLastError(0xBEEF);
    r = GetObjectW(h, whole, buf);
    printf(" W=%d(e%lu)\n", r, GetLastError());
}

static void objects(void)
{
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    LOGBRUSH lb = {BS_SOLID, 0x123456, 0};
    LOGBRUSH hatch = {BS_HATCHED, 0x123456, HS_CROSS};
    LOGPALETTE pal = {0x300, 1, {{1, 2, 3, 0}}};
    BITMAPINFO bi;
    void *bits;
    HANDLE h;
    char buf[64];
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 4;
    bi.bmiHeader.biHeight = 4;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    printf("object sizes: LOGPEN=%u LOGBRUSH=%u LOGFONTA=%u LOGFONTW=%u BITMAP=%u DIBSECTION=%u EXTLOGPEN=%u\n", (unsigned)sizeof(LOGPEN), (unsigned)sizeof(LOGBRUSH),
           (unsigned)sizeof(LOGFONTA), (unsigned)sizeof(LOGFONTW), (unsigned)sizeof(BITMAP), (unsigned)sizeof(DIBSECTION), (unsigned)sizeof(EXTLOGPEN));
    h = CreatePen(PS_SOLID, 2, 0x123456);
    object_case("pen", h, sizeof(LOGPEN));
    DeleteObject(h);
    h = CreateBrushIndirect(&lb);
    object_case("brush", h, sizeof(LOGBRUSH));
    DeleteObject(h);
    h = CreateBrushIndirect(&hatch);
    object_case("hatch-brush", h, sizeof(LOGBRUSH));
    memset(buf, 0x55, sizeof buf);
    GetObjectA(h, sizeof(LOGBRUSH), buf);
    printf("object hatch-brush fields: style=%u colour=%06lx hatch=%lu\n", ((LOGBRUSH *)buf)->lbStyle, ((LOGBRUSH *)buf)->lbColor, (unsigned long)((LOGBRUSH *)buf)->lbHatch);
    DeleteObject(h);
    object_case("stock-brush", GetStockObject(GRAY_BRUSH), sizeof(LOGBRUSH));
    h = CreateFontA(-12, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0, "Arial");
    object_case("font", h, sizeof(LOGFONTA));
    DeleteObject(h);
    h = CreateBitmap(4, 4, 1, 1, NULL);
    object_case("bitmap", h, sizeof(BITMAP));
    DeleteObject(h);
    h = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &bits, NULL, 0);
    object_case("dib-section", h, sizeof(DIBSECTION));
    object_case("dib-section-as-bitmap", h, sizeof(BITMAP));
    DeleteObject(h);
    h = CreatePalette(&pal);
    object_case("palette", h, sizeof(WORD));
    DeleteObject(h);
    h = ExtCreatePen(PS_GEOMETRIC | PS_SOLID, 3, &lb, 0, NULL);
    object_case("geometric-pen", h, sizeof(EXTLOGPEN) - sizeof(DWORD));
    object_case("geometric-pen-as-pen", h, sizeof(LOGPEN));
    DeleteObject(h);
    h = ExtCreatePen(PS_COSMETIC | PS_SOLID, 1, &lb, 0, NULL);
    object_case("cosmetic-pen", h, sizeof(EXTLOGPEN) - sizeof(DWORD));
    DeleteObject(h);
    h = CreateRectRgn(0, 0, 1, 1);
    object_case("region", h, 16);
    DeleteObject(h);
    object_case("dc", dc, 16);
    object_case("null", NULL, 16);
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
}

/* ── Which monitor a rectangle or a point is on ─────────────────────── */

static const char *which_monitor(HMONITOR m, HMONITOR primary)
{
    return !m ? "null" : m == primary ? "primary" : "other";
}

static void monitors(void)
{
    POINT origin = {0, 0};
    HMONITOR primary = MonitorFromPoint(origin, MONITOR_DEFAULTTOPRIMARY);
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    int count = GetSystemMetrics(SM_CMONITORS);
    static const struct {
        const char *name;
        int l, t, r, b; /* 10000: the screen's width or height */
    } rects[] = {
        {"inside", 10, 10, 20, 20},
        {"whole", 0, 0, 10000, 10000},
        {"partly-left", -5, 5, 5, 10},
        {"above", -1, -2, 2, 0},
        {"left-touching", -5, 0, 0, 5},
        {"right-touching", 10000, 0, 10005, 5},
        {"below-touching", 0, 10000, 5, 10005},
        {"far", -500, -500, -400, -400},
        {"empty-inside", 5, 5, 5, 5},
        {"empty-at-origin", 0, 0, 0, 0},
        {"no-width-inside", 5, 5, 5, 9},
        {"no-height-inside", 5, 5, 9, 5},
        {"turned-inside", 10, 10, 5, 5},
        {"turned-height-from-left", -1, 0, 2, -1},
        {"turned-height-inside", 1, 3, 4, 2},
        {"empty-outside", -5, -5, -5, -5},
        {"empty-on-right-edge", 10000, 5, 10000, 5},
        {"empty-on-last-pixel", 9999, 9999, 9999, 9999},
        {"no-width-crossing-top", 5, -5, 5, 5},
        {"no-height-crossing-left", -5, 5, 5, 5},
    };
    static const struct {
        const char *name;
        int x, y;
    } points[] = {
        {"origin", 0, 0}, {"inside", 5, 5}, {"left", -1, 0}, {"above", 0, -1},
        {"right-edge", 10000, 0}, {"bottom-edge", 0, 10000}, {"last-pixel", 9999, 9999}, {"far", -500, -500},
    };
    static const DWORD flags[] = {MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST, 3, 0x100};
    int i, f;
    printf("monitor count: %d primary=%s\n", count, primary ? "handle" : "null");
    for (i = 0; i < (int)(sizeof rects / sizeof rects[0]); i++) {
        RECT r;
        r.left = rects[i].l == 10000 ? w : rects[i].l == 9999 ? w - 1 : rects[i].l;
        r.top = rects[i].t == 10000 ? h : rects[i].t == 9999 ? h - 1 : rects[i].t;
        r.right = rects[i].r == 10000 ? w : rects[i].r == 10005 ? w + 5 : rects[i].r == 9999 ? w - 1 : rects[i].r;
        r.bottom = rects[i].b == 10000 ? h : rects[i].b == 10005 ? h + 5 : rects[i].b == 9999 ? h - 1 : rects[i].b;
        printf("monitor rect %s:", rects[i].name);
        for (f = 0; f < 5; f++) {
            HMONITOR m;
            SetLastError(0xBEEF);
            m = MonitorFromRect(&r, flags[f]);
            printf(" flags-%#lx=%s(e%lu)", flags[f], which_monitor(m, primary), GetLastError());
        }
        printf("\n");
    }
    for (i = 0; i < (int)(sizeof points / sizeof points[0]); i++) {
        POINT p;
        p.x = points[i].x == 10000 ? w : points[i].x == 9999 ? w - 1 : points[i].x;
        p.y = points[i].y == 10000 ? h : points[i].y == 9999 ? h - 1 : points[i].y;
        printf("monitor point %s:", points[i].name);
        for (f = 0; f < 5; f++) {
            HMONITOR m;
            SetLastError(0xBEEF);
            m = MonitorFromPoint(p, flags[f]);
            printf(" flags-%#lx=%s(e%lu)", flags[f], which_monitor(m, primary), GetLastError());
        }
        printf("\n");
    }
    {
        HMONITOR m;
        SetLastError(0xBEEF);
        m = MonitorFromWindow(NULL, MONITOR_DEFAULTTONULL);
        printf("monitor window null: flags-0=%s(e%lu)", which_monitor(m, primary), GetLastError());
        SetLastError(0xBEEF);
        m = MonitorFromWindow(NULL, MONITOR_DEFAULTTOPRIMARY);
        printf(" flags-0x1=%s(e%lu)", which_monitor(m, primary), GetLastError());
        SetLastError(0xBEEF);
        m = MonitorFromWindow(GetDesktopWindow(), MONITOR_DEFAULTTONULL);
        printf(" desktop=%s(e%lu)\n", which_monitor(m, primary), GetLastError());
    }
    /* Last: may fault. */
    {
        HMONITOR m;
        SetLastError(0xBEEF);
        m = MonitorFromRect(NULL, MONITOR_DEFAULTTONULL);
        printf("monitor rect null-pointer: flags-0=%s(e%lu)", which_monitor(m, primary), GetLastError());
        SetLastError(0xBEEF);
        m = MonitorFromRect(NULL, MONITOR_DEFAULTTOPRIMARY);
        printf(" flags-0x1=%s(e%lu)\n", which_monitor(m, primary), GetLastError());
    }
}

/* ── A window made its own parent or its descendant's child, and
 *    regions of very tall polygons ──────────────────────────────────── */

static const char *which_window(HWND w, HWND top, HWND child, HWND grand)
{
    return !w ? "null" : w == top ? "top" : w == child ? "child" : w == grand ? "grandchild" : w == GetDesktopWindow() ? "desktop" : "other";
}

static void tall_polygon(const char *what, int height, int triangle, int polygons)
{
    POINT p[8];
    INT counts[2] = {4, 4};
    HRGN r;
    RECT b = {-1, -1, -1, -1};
    DWORD need;
    int kind;
    p[0].x = 0, p[0].y = 0;
    p[1].x = 10, p[1].y = 0;
    p[2].x = 10, p[2].y = height;
    p[3].x = triangle ? 10 : 0, p[3].y = triangle ? height : height;
    if (triangle) p[3] = p[0];
    p[4].x = 20, p[4].y = 0;
    p[5].x = 30, p[5].y = 0;
    p[6].x = 30, p[6].y = 5;
    p[7].x = 20, p[7].y = 5;
    SetLastError(0xBEEF);
    r = polygons ? CreatePolyPolygonRgn(p, counts, polygons, ALTERNATE) : CreatePolygonRgn(p, 4, ALTERNATE);
    if (!r) {
        printf("edge polygon %s: null error=%lu\n", what, GetLastError());
        return;
    }
    kind = GetRgnBox(r, &b);
    need = GetRegionData(r, 0, NULL);
    printf("edge polygon %s: kind=%d box=%ld,%ld,%ld,%ld data=%lu error=%lu\n", what, kind, b.left, b.top, b.right, b.bottom, need, GetLastError());
    DeleteObject(r);
}

static void edge(void)
{
    WNDCLASSA wc = {0};
    HWND top, child, grand, other, was;
    static const int heights[] = {100000, 1 << 20, (1 << 27) - 1, 1 << 27, (1 << 27) + 1, 1 << 28, 0x7FFFFFFF, -100000, -(1 << 27), -(1 << 27) - 1};
    char name[64];
    int i;
    wc.lpfnWndProc = DefWindowProcA;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "gui2261edge";
    RegisterClassA(&wc);
    top = CreateWindowA("gui2261edge", "top", WS_OVERLAPPEDWINDOW, 10, 10, 200, 200, NULL, NULL, wc.hInstance, NULL);
    other = CreateWindowA("gui2261edge", "other", WS_OVERLAPPEDWINDOW, 10, 10, 200, 200, NULL, NULL, wc.hInstance, NULL);
    child = CreateWindowA("gui2261edge", "child", WS_CHILD, 0, 0, 100, 100, top, NULL, wc.hInstance, NULL);
    grand = CreateWindowA("gui2261edge", "grand", WS_CHILD, 0, 0, 50, 50, child, NULL, wc.hInstance, NULL);
#define PARENT_CASE(what, w, to) \
    SetLastError(0xBEEF); \
    was = SetParent(w, to); \
    printf("edge SetParent %s: %s error=%lu", what, which_window(was, top, child, grand), GetLastError()); \
    printf(" parent-now=%s", which_window(GetParent(w), top, child, grand)); \
    printf(" ancestor=%s\n", which_window(GetAncestor(w, GA_PARENT), top, child, grand));
    PARENT_CASE("child-to-itself", child, child)
    PARENT_CASE("top-to-itself", top, top)
    PARENT_CASE("child-to-its-child", child, grand)
    PARENT_CASE("top-to-its-child", top, child)
    PARENT_CASE("top-to-its-grandchild", top, grand)
    PARENT_CASE("grandchild-to-top", grand, top)
    PARENT_CASE("grandchild-back", grand, child)
    PARENT_CASE("child-to-null", child, NULL)
    PARENT_CASE("child-back", child, top)
    PARENT_CASE("null-window", NULL, top)
    PARENT_CASE("child-to-unknown", child, (HWND)(ULONG_PTR)0x7FFF1234)
    PARENT_CASE("child-to-desktop", child, GetDesktopWindow())
    PARENT_CASE("child-back-again", child, top)
    PARENT_CASE("desktop-to-top", GetDesktopWindow(), top)
    PARENT_CASE("top-to-other", top, other)
#undef PARENT_CASE
    DestroyWindow(top);
    DestroyWindow(other);
    for (i = 0; i < (int)(sizeof heights / sizeof heights[0]); i++) {
        sprintf(name, "rectangle height=%d", heights[i]);
        tall_polygon(name, heights[i], 0, 0);
        sprintf(name, "triangle height=%d", heights[i]);
        tall_polygon(name, heights[i], 1, 0);
        sprintf(name, "two rectangle height=%d", heights[i]);
        tall_polygon(name, heights[i], 0, 2);
    }
    {
        HRGN r;
        RECT b = {-1, -1, -1, -1};
        int kind;
        SetLastError(0xBEEF);
        r = CreateRectRgn(0, 0, 10, 0x7FFFFFFF);
        kind = r ? GetRgnBox(r, &b) : -1;
        printf("edge rect-region tallest: %s kind=%d box=%ld,%ld,%ld,%ld error=%lu\n", r ? "made" : "null", kind, b.left, b.top, b.right, b.bottom, GetLastError());
        if (r) DeleteObject(r);
        SetLastError(0xBEEF);
        r = CreateRectRgn(-0x7FFFFFFF - 1, -0x7FFFFFFF - 1, 0x7FFFFFFF, 0x7FFFFFFF);
        kind = r ? GetRgnBox(r, &b) : -1;
        printf("edge rect-region widest: %s kind=%d box=%ld,%ld,%ld,%ld error=%lu\n", r ? "made" : "null", kind, b.left, b.top, b.right, b.bottom, GetLastError());
        if (r) DeleteObject(r);
    }
}

int main(int argc, char **argv)
{
    const char *s = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    gdi32 = GetModuleHandleA("gdi32.dll");
    user32 = GetModuleHandleA("user32.dll");
    if (!strcmp(s, "regions")) regions();
    else if (!strcmp(s, "dc")) dcstate();
    else if (!strcmp(s, "dda")) dda();
    else if (!strcmp(s, "fonts")) fonts();
    else if (!strcmp(s, "icm")) icm();
    else if (!strcmp(s, "kmt")) kmt();
    else if (!strcmp(s, "state")) state();
    else if (!strcmp(s, "dde")) dde();
    else if (!strcmp(s, "winsta")) winsta();
    else if (!strcmp(s, "listbox")) listbox();
    else if (!strcmp(s, "oemkey")) oemkey();
    else if (!strcmp(s, "hook")) hook();
    else if (!strcmp(s, "broadcast")) broadcast();
    else if (!strncmp(s, "imm", 3)) imm(s);
    else if (!strcmp(s, "objects")) objects();
    else if (!strcmp(s, "monitors")) monitors();
    else if (!strcmp(s, "edge")) edge();
    else {
        printf("unknown section\n");
        return 2;
    }
    return 0;
}
