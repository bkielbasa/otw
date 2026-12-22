/* Wide pens' ends and blits in scaled mappings, as Windows draws them.
 *
 * "line" (#1032): the pixels of single lines drawn with pens 2 to 6
 * wide (CreatePen PS_SOLID: round caps; ExtCreatePen PS_GEOMETRIC with
 * round, square and flat caps), horizontal, vertical, diagonal, shallow
 * and steep, both ways, in MM_TEXT and through MM_ANISOTROPIC mappings
 * that scale a 1-wide pen; each also drawn as WidenPath + FillPath of
 * the same line, and whether that fills the same pixels.
 *
 * "blit" (#1035): where PatBlt, BitBlt, StretchBlt, MaskBlt, PlgBlt,
 * TransparentBlt, AlphaBlend, StretchDIBits, SetDIBitsToDevice and
 * OffsetClipRgn land in MM_ANISOTROPIC mappings whose x and y scales
 * differ (fractional, one axis flipped), with the mapping on the
 * destination, the source or both: the destination's painted box and
 * which source column and row each pixel of its top row and left
 * column came from (the source's pixel at x, y is 0xXXYY01).
 *
 * cl /nologo /W3 caps1032.c user32.lib gdi32.lib msimg32.lib */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>

#define CW 64
#define CH 64
#define BW 200
#define BH 200
#define SW 64
#define SH 64

static HDC dc, src, maskdc;
static DWORD *bits, *sbits;
static int cw, ch;

static HDC canvas(int w, int h, DWORD **out, int bpp)
{
    BITMAPINFO bi = {0};
    HDC d = CreateCompatibleDC(NULL);
    HBITMAP bm;
    bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = (WORD)bpp;
    bm = CreateDIBSection(d, &bi, DIB_RGB_COLORS, (void **)out, NULL, 0);
    SelectObject(d, bm);
    return d;
}

static void clear(void)
{
    int i;
    GdiFlush();
    for (i = 0; i < cw * ch; i++)
        bits[i] = 0xFFFFFF;
}

static int box(DWORD *b, int *l, int *t, int *r, int *bt)
{
    int x, y, n = 0;
    GdiFlush();
    *l = cw; *t = ch; *r = -1; *bt = -1;
    for (y = 0; y < ch; y++)
        for (x = 0; x < cw; x++)
            if ((b[y * cw + x] & 0xFFFFFF) != 0xFFFFFF) {
                n++;
                if (x < *l) *l = x;
                if (y < *t) *t = y;
                if (x > *r) *r = x;
                if (y > *bt) *bt = y;
            }
    return n;
}

/* ---------------------------------------------------------------- lines */

static void map(HDC d, int mode, int wex, int wey, int vex, int vey)
{
    SetMapMode(d, mode);
    if (mode == MM_ANISOTROPIC) {
        SetWindowExtEx(d, wex, wey, NULL);
        SetViewportExtEx(d, vex, vey, NULL);
    }
}

static void grid(DWORD *b)
{
    int l, t, r, bt, x, y;
    int n = box(b, &l, &t, &r, &bt);
    if (!n) {
        printf("  (nothing)\n");
        return;
    }
    printf("  box %d %d %d %d\n", l, t, r + 1, bt + 1);
    for (y = t; y <= bt; y++) {
        printf("  %3d ", y);
        for (x = l; x <= r; x++)
            putchar((b[y * cw + x] & 0xFFFFFF) != 0xFFFFFF ? '#' : '.');
        putchar('\n');
    }
}

static const struct { const char *name; int x0, y0, x1, y1; } lines[] = {
    {"right", 20, 30, 32, 30}, {"left", 32, 30, 20, 30},
    {"down", 30, 20, 30, 32}, {"up", 30, 32, 30, 20},
    {"diag", 20, 20, 32, 32}, {"diag-back", 32, 32, 20, 20},
    {"anti", 32, 20, 20, 32}, {"anti-back", 20, 32, 32, 20},
    {"shallow", 20, 30, 32, 33}, {"shallow-back", 32, 33, 20, 30},
    {"steep", 30, 20, 33, 32}, {"steep-back", 33, 32, 30, 20},
};

static const struct { const char *name; int mode, wex, wey, vex, vey, width; } maps[] = {
    {"text", MM_TEXT, 0, 0, 0, 0, 0},
    {"x2y2", MM_ANISOTROPIC, 32, 24, 64, 48, 1},
    {"x2y3", MM_ANISOTROPIC, 32, 24, 64, 72, 1},
    {"x3y2", MM_ANISOTROPIC, 32, 24, 96, 48, 1},
};

static const struct { const char *name; DWORD style; } caps[] = {
    {"pen", 0},
    {"round", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND},
    {"square", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_ROUND},
    {"flat", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_ROUND},
};

static HPEN make_pen(int cap, int width)
{
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    if (caps[cap].style == 0)
        return CreatePen(PS_SOLID, width, 0);
    return ExtCreatePen(caps[cap].style, width, &lb, 0, NULL);
}

static void one_line(int m, int cap, int width, int li)
{
    static DWORD drawn[CW * CH];
    int x0 = lines[li].x0, y0 = lines[li].y0, x1 = lines[li].x1, y1 = lines[li].y1;
    HPEN pen = make_pen(cap, width), old;
    int i, same = 1;
    if (maps[m].mode != MM_TEXT) {
        /* Logical points that map to the same device ones as MM_TEXT's
           where they can (x2: halves). */
        x0 = x0 * maps[m].wex / maps[m].vex; x1 = x1 * maps[m].wex / maps[m].vex;
        y0 = y0 * maps[m].wey / maps[m].vey; y1 = y1 * maps[m].wey / maps[m].vey;
    }
    printf("line %s %s %d %s %d,%d %d,%d\n", maps[m].name, caps[cap].name, width, lines[li].name, x0, y0, x1, y1);
    clear();
    map(dc, maps[m].mode, maps[m].wex, maps[m].wey, maps[m].vex, maps[m].vey);
    old = SelectObject(dc, pen);
    MoveToEx(dc, x0, y0, NULL);
    LineTo(dc, x1, y1);
    GdiFlush();
    memcpy(drawn, bits, sizeof(drawn));
    grid(bits);
    clear();
    SelectObject(dc, GetStockObject(BLACK_BRUSH));
    SetPolyFillMode(dc, WINDING);
    BeginPath(dc);
    MoveToEx(dc, x0, y0, NULL);
    LineTo(dc, x1, y1);
    EndPath(dc);
    WidenPath(dc);
    {
        /* the outline WidenPath made, in device units */
        POINT pts[512];
        BYTE types[512];
        int k, count;
        map(dc, MM_TEXT, 0, 0, 0, 0);
        count = GetPath(dc, pts, types, 512);
        printf("  outline %d", count);
        for (k = 0; k < count; k++) {
            printf(" %ld,%ld,%d", pts[k].x, pts[k].y, types[k]);
        }
        printf("\n");
        /* the same in sixteenths of a pixel (GDI keeps a path's points
           in 28.4 fixed point; a mapping 16 to 1 reads them back) */
        map(dc, MM_ANISOTROPIC, 16, 16, 1, 1);
        count = GetPath(dc, pts, types, 512);
        printf("  outline16 %d", count);
        for (k = 0; k < count; k++)
            printf(" %ld,%ld", pts[k].x, pts[k].y);
        printf("\n");
        map(dc, maps[m].mode, maps[m].wex, maps[m].wey, maps[m].vex, maps[m].vey);
    }
    FillPath(dc);
    GdiFlush();
    for (i = 0; i < CW * CH; i++)
        if ((drawn[i] & 0xFFFFFF) != (bits[i] & 0xFFFFFF))
            same = 0;
    if (same) {
        printf("  path same\n");
    } else {
        printf("  path differs\n");
        grid(bits);
    }
    SelectObject(dc, old);
    DeleteObject(pen);
    map(dc, MM_TEXT, 0, 0, 0, 0);
}

static void run_lines(void)
{
    int m, cap, w, li;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (m = 0; m < 4; m++)
        for (cap = 0; cap < 4; cap++) {
            if (m && cap > 1)
                continue;
            for (w = 2; w <= 6; w++) {
                int width = m ? maps[m].width : w;
                if (m && w > 2)
                    break;
                if (cap > 1 && w > 3)
                    break;
                for (li = 0; li < 12; li++)
                    one_line(m, cap, width, li);
            }
        }
    /* #1032's own: a metafile's pen 1 in x2 from 0,20 to 16,20 */
    {
        HPEN pen = CreatePen(PS_SOLID, 1, 0), old;
        printf("line x2y2 pen 1 edge 0,20 16,20\n");
        clear();
        map(dc, MM_ANISOTROPIC, 32, 24, 64, 48);
        old = SelectObject(dc, pen);
        MoveToEx(dc, 0, 20, NULL);
        LineTo(dc, 16, 20);
        grid(bits);
        SelectObject(dc, old);
        DeleteObject(pen);
        map(dc, MM_TEXT, 0, 0, 0, 0);
    }
}

/* ---------------------------------------------------------------- blits */

typedef struct { const char *name; int wox, woy, wex, wey, vox, voy, vex, vey, svox, svoy; } Mapping;

static const Mapping bmaps[] = {
    {"x1.5y2.5", 0, 0, 20, 20, 0, 0, 30, 50, 0, 0},
    {"x2y3", 0, 0, 1, 1, 0, 0, 2, 3, 0, 0},
    {"x4/3y9/7", 1, 2, 3, 7, 5, 6, 4, 9, 5, 6},
    {"yflip", 0, 0, 20, 20, 0, 190, 30, -50, 0, 60},
    {"xflip", 0, 0, 20, 20, 190, 0, -30, 50, 60, 0},
    {"x0.5y0.75", 0, 0, 4, 4, 10, 10, 2, 3, 10, 10},
};

static void set_map(HDC d, const Mapping *m, int source)
{
    SetMapMode(d, MM_ANISOTROPIC);
    SetWindowOrgEx(d, m->wox, m->woy, NULL);
    SetWindowExtEx(d, m->wex, m->wey, NULL);
    SetViewportExtEx(d, m->vex, m->vey, NULL);
    SetViewportOrgEx(d, source ? m->svox : m->vox, source ? m->svoy : m->voy, NULL);
}

static void unmap(HDC d)
{
    SetMapMode(d, MM_TEXT);
    SetWindowOrgEx(d, 0, 0, NULL);
    SetViewportOrgEx(d, 0, 0, NULL);
}

static void from(DWORD p, char *out)
{
    if ((p & 0xFF) == 1)
        sprintf(out, " %d,%d", (int)((p >> 16) & 0xFF), (int)((p >> 8) & 0xFF));
    else
        sprintf(out, " -");
}

static void report(const char *call, const char *mname, const char *variant, BOOL ret, int sourced)
{
    int l, t, r, bt, x, y;
    char cell[32];
    int n = box(bits, &l, &t, &r, &bt);
    printf("blit %s %s %s ret %d", call, mname, variant, ret ? 1 : 0);
    if (!n) {
        printf(" nothing\n");
        return;
    }
    printf(" box %d %d %d %d n %d\n", l, t, r + 1, bt + 1, n);
    if (!sourced)
        return;
    printf("  top");
    for (x = l; x <= r; x++) {
        from(bits[t * cw + x], cell);
        printf("%s", cell);
    }
    printf("\n  left");
    for (y = t; y <= bt; y++) {
        from(bits[y * cw + l], cell);
        printf("%s", cell);
    }
    printf("\n");
}

enum { PAT, BIT, STRETCH, STRETCH_NEG, MASK, PLG, TRANS, ALPHA, SDIB, SETDIB, OFFCLIP, CALLS };
static const char *call_names[] = {"PatBlt", "BitBlt", "StretchBlt", "StretchBlt-negh", "MaskBlt", "PlgBlt",
    "TransparentBlt", "AlphaBlend", "StretchDIBits", "SetDIBitsToDevice", "OffsetClipRgn"};

static BITMAPINFO sbi;
static HBITMAP mask;

static BOOL do_call(int c)
{
    BLENDFUNCTION bf = {AC_SRC_OVER, 0, 255, 0};
    POINT plg[3] = {{3, 5}, {14, 5}, {3, 14}};
    switch (c) {
    case PAT: return PatBlt(dc, 3, 5, 11, 9, PATCOPY);
    case BIT: return BitBlt(dc, 3, 5, 11, 9, src, 2, 3, SRCCOPY);
    case STRETCH: return StretchBlt(dc, 3, 5, 11, 9, src, 2, 3, 7, 5, SRCCOPY);
    case STRETCH_NEG: return StretchBlt(dc, 3, 14, 11, -9, src, 2, 3, 7, 5, SRCCOPY);
    case MASK: return MaskBlt(dc, 3, 5, 11, 9, src, 2, 3, mask, 0, 0, MAKEROP4(SRCCOPY, SRCCOPY));
    case PLG: return PlgBlt(dc, plg, src, 2, 3, 7, 5, NULL, 0, 0);
    case TRANS: return TransparentBlt(dc, 3, 5, 11, 9, src, 2, 3, 7, 5, 0x00FEFEFE);
    case ALPHA: return AlphaBlend(dc, 3, 5, 11, 9, src, 2, 3, 7, 5, bf);
    case SDIB: return StretchDIBits(dc, 3, 5, 11, 9, 2, 3, 7, 5, sbits, &sbi, DIB_RGB_COLORS, SRCCOPY) != 0;
    case SETDIB: return SetDIBitsToDevice(dc, 3, 5, 11, 9, 2, 3, 0, SH, sbits, &sbi, DIB_RGB_COLORS) != 0;
    case OFFCLIP: {
        HRGN rgn = CreateRectRgn(20, 20, 60, 60);
        int k;
        SelectClipRgn(dc, rgn);
        DeleteObject(rgn);
        k = OffsetClipRgn(dc, 4, 6);
        return k != ERROR;
    }
    }
    return FALSE;
}

static int uses_source(int c)
{
    return c != PAT && c != OFFCLIP && c != SDIB && c != SETDIB;
}

static void run_blits(void)
{
    int c, m, x, y;
    HBRUSH brush = CreateSolidBrush(0x00800000);
    cw = BW; ch = BH;
    dc = canvas(BW, BH, &bits, 32);
    src = canvas(SW, SH, &sbits, 32);
    for (y = 0; y < SH; y++)
        for (x = 0; x < SW; x++)
            sbits[y * SW + x] = (x << 16) | (y << 8) | 1;
    sbi.bmiHeader.biSize = sizeof(sbi.bmiHeader);
    sbi.bmiHeader.biWidth = SW;
    sbi.bmiHeader.biHeight = -SH;
    sbi.bmiHeader.biPlanes = 1;
    sbi.bmiHeader.biBitCount = 32;
    mask = CreateBitmap(SW, SH, 1, 1, NULL);
    maskdc = CreateCompatibleDC(NULL);
    SelectObject(maskdc, mask);
    PatBlt(maskdc, 0, 0, SW, SH, WHITENESS);
    DeleteDC(maskdc);
    SelectObject(dc, brush);
    for (c = 0; c < CALLS; c++) {
        {
            BOOL ret;
            clear();
            ret = do_call(c);
            if (c == OFFCLIP) {
                /* where the clip went: paint it all */
                PatBlt(dc, 0, 0, BW, BH, PATCOPY);
                SelectClipRgn(dc, NULL);
            }
            report(call_names[c], "text", "dest", ret, c != PAT && c != OFFCLIP);
        }
        for (m = 0; m < (int)(sizeof(bmaps) / sizeof(bmaps[0])); m++) {
            const Mapping *mp = &bmaps[m];
            BOOL ret;
            clear();
            set_map(dc, mp, 0);
            ret = do_call(c);
            unmap(dc);
            if (c == OFFCLIP) {
                PatBlt(dc, 0, 0, BW, BH, PATCOPY);
                SelectClipRgn(dc, NULL);
            }
            report(call_names[c], mp->name, "dest", ret, c != PAT && c != OFFCLIP);
            if (!uses_source(c))
                continue;
            clear();
            set_map(src, mp, 1);
            ret = do_call(c);
            unmap(src);
            report(call_names[c], mp->name, "source", ret, 1);
            clear();
            set_map(dc, mp, 0);
            set_map(src, mp, 1);
            ret = do_call(c);
            unmap(dc);
            unmap(src);
            report(call_names[c], mp->name, "both", ret, 1);
        }
    }
}

/* ------------------------------------------------- round caps1032b */

/* The outline WidenPath makes of the path in the DC, in sixteenths of a
   device pixel, each figure on a line of its own. */
static void outline16(HDC d, const char *label)
{
    static POINT pts[4096];
    static BYTE types[4096];
    int k, count;
    XFORM id = {1, 0, 0, 1, 0, 0};
    int gm = GetGraphicsMode(d);
    SaveDC(d);
    if (gm == GM_ADVANCED)
        SetWorldTransform(d, &id);
    SetGraphicsMode(d, GM_COMPATIBLE);
    SetMapMode(d, MM_ANISOTROPIC);
    SetWindowOrgEx(d, 0, 0, NULL);
    SetViewportOrgEx(d, 0, 0, NULL);
    SetWindowExtEx(d, 16, 16, NULL);
    SetViewportExtEx(d, 1, 1, NULL);
    count = GetPath(d, pts, types, 4096);
    RestoreDC(d, -1);
    printf("  %s %d", label, count);
    for (k = 0; k < count; k++) {
        if (types[k] == PT_MOVETO && k)
            printf(" |");
        printf(" %ld,%ld", pts[k].x, pts[k].y);
    }
    printf("\n");
}

/* The nib: round caps of pens 1 to 40 wide along three lines, in MM_TEXT,
   then pens 1 to 6 wide in mappings and world transforms. */
static void run_nib(void)
{
    static const struct { int x1, y1; } dirs[] = {{140, 100}, {100, 140}, {137, 113}, {129, 141}};
    static const struct { const char *name; int wex, wey, vex, vey; } nmaps[] = {
        {"x1.5", 2, 2, 3, 3}, {"x1.25", 4, 4, 5, 5}, {"x0.5", 2, 2, 1, 1}, {"x0.75", 4, 4, 3, 3},
        {"x2y3", 1, 1, 2, 3}, {"x3y2", 1, 1, 3, 2}, {"x1y2", 1, 1, 1, 2}, {"x2y1", 1, 1, 2, 1},
        {"x4/3y3/2", 3, 2, 4, 3}, {"x2y-2", 1, 1, 2, -2}, {"x1y3", 1, 1, 1, 3},
    };
    static const struct { const char *name; float m11, m12, m21, m22; } worlds[] = {
        {"scale2", 2, 0, 0, 2}, {"scale1.5", 1.5f, 0, 0, 1.5f}, {"rot30", 0.8660254f, 0.5f, -0.5f, 0.8660254f},
        {"rot45", 0.70710678f, 0.70710678f, -0.70710678f, 0.70710678f}, {"x2y3", 2, 0, 0, 3},
        {"shear", 1, 0, 0.5f, 1},
    };
    int w, d, m;
    HDC h = canvas(64, 64, &bits, 32);
    for (w = 1; w <= 40; w++)
        for (d = 0; d < 4; d++) {
            HPEN pen = CreatePen(PS_SOLID, w, 0), old = SelectObject(h, pen);
            printf("nib text %d 100,100 %d,%d\n", w, dirs[d].x1, dirs[d].y1);
            BeginPath(h);
            MoveToEx(h, 100, 100, NULL);
            LineTo(h, dirs[d].x1, dirs[d].y1);
            EndPath(h);
            WidenPath(h);
            outline16(h, "outline16");
            SelectObject(h, old);
            DeleteObject(pen);
        }
    for (m = 0; m < (int)(sizeof(nmaps) / sizeof(nmaps[0])); m++)
        for (w = 1; w <= 6; w++)
            for (d = 0; d < 4; d++) {
                HPEN pen = CreatePen(PS_SOLID, w, 0), old = SelectObject(h, pen);
                /* 12 * (100..141 less 100) + 48: the device points are
                   whole in every mapping here */
                int x1 = 48 + 12 * (dirs[d].x1 - 100), y1 = 48 + 12 * (dirs[d].y1 - 100);
                printf("nib %s %d 48,48 %d,%d\n", nmaps[m].name, w, x1, y1);
                map(h, MM_ANISOTROPIC, nmaps[m].wex, nmaps[m].wey, nmaps[m].vex, nmaps[m].vey);
                BeginPath(h);
                MoveToEx(h, 48, 48, NULL);
                LineTo(h, x1, y1);
                EndPath(h);
                WidenPath(h);
                outline16(h, "outline16");
                map(h, MM_TEXT, 0, 0, 0, 0);
                SelectObject(h, old);
                DeleteObject(pen);
            }
    for (m = 0; m < (int)(sizeof(worlds) / sizeof(worlds[0])); m++)
        for (w = 1; w <= 6; w++)
            for (d = 0; d < 2; d++) {
                XFORM x = {worlds[m].m11, worlds[m].m12, worlds[m].m21, worlds[m].m22, 0, 0};
                XFORM id = {1, 0, 0, 1, 0, 0};
                HPEN pen = CreatePen(PS_SOLID, w, 0), old = SelectObject(h, pen);
                printf("nib world-%s %d 40,40 %d,%d\n", worlds[m].name, w, dirs[d].x1 - 60, dirs[d].y1 - 60);
                SetGraphicsMode(h, GM_ADVANCED);
                SetWorldTransform(h, &x);
                BeginPath(h);
                MoveToEx(h, 40, 40, NULL);
                LineTo(h, dirs[d].x1 - 60, dirs[d].y1 - 60);
                EndPath(h);
                WidenPath(h);
                outline16(h, "outline16");
                SetWorldTransform(h, &id);
                SetGraphicsMode(h, GM_COMPATIBLE);
                SelectObject(h, old);
                DeleteObject(pen);
            }
}

/* Corners and closed figures: what Polyline, Polygon, Rectangle, Ellipse
   and RoundRect draw with wide pens, and whether that is FillPath of
   WidenPath of the same figure. */
static const struct { const char *name; DWORD style; } jpens[] = {
    {"pen", 0},
    {"miter", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_MITER},
    {"bevel", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_BEVEL},
    {"roundj", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_ROUND},
    {"square", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_MITER},
    {"inside", PS_INSIDEFRAME},
};

static HPEN jpen(int p, int width)
{
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    if (jpens[p].style == 0 || jpens[p].style == PS_INSIDEFRAME)
        return CreatePen(jpens[p].style, width, 0);
    return ExtCreatePen(jpens[p].style, width, &lb, 0, NULL);
}

enum { F_POLYLINE, F_POLYGON, F_RECT, F_ELLIPSE, F_ROUNDRECT };

static void figure(HDC d, int kind, const POINT *pts, int n)
{
    switch (kind) {
    case F_POLYLINE: Polyline(d, pts, n); break;
    case F_POLYGON: Polygon(d, pts, n); break;
    case F_RECT: Rectangle(d, pts[0].x, pts[0].y, pts[1].x, pts[1].y); break;
    case F_ELLIPSE: Ellipse(d, pts[0].x, pts[0].y, pts[1].x, pts[1].y); break;
    case F_ROUNDRECT: RoundRect(d, pts[0].x, pts[0].y, pts[1].x, pts[1].y, pts[2].x, pts[2].y); break;
    }
}

static void one_figure(const char *label, int p, int width, int kind, const POINT *pts, int n)
{
    static DWORD drawn[CW * CH];
    HPEN pen = jpen(p, width), old;
    int i, same = 1;
    printf("%s %s %d", label, jpens[p].name, width);
    for (i = 0; i < n; i++)
        printf(" %ld,%ld", pts[i].x, pts[i].y);
    printf("\n");
    clear();
    SelectObject(dc, GetStockObject(NULL_BRUSH));
    old = SelectObject(dc, pen);
    figure(dc, kind, pts, n);
    GdiFlush();
    memcpy(drawn, bits, sizeof(drawn));
    grid(bits);
    clear();
    BeginPath(dc);
    figure(dc, kind, pts, n);
    EndPath(dc);
    WidenPath(dc);
    outline16(dc, "outline16");
    SelectObject(dc, GetStockObject(BLACK_BRUSH));
    SetPolyFillMode(dc, WINDING);
    FillPath(dc);
    GdiFlush();
    for (i = 0; i < CW * CH; i++)
        if ((drawn[i] & 0xFFFFFF) != (bits[i] & 0xFFFFFF))
            same = 0;
    if (same) {
        printf("  path same\n");
    } else {
        printf("  path differs\n");
        grid(bits);
    }
    SelectObject(dc, old);
    DeleteObject(pen);
}

static void run_joins(void)
{
    static const POINT turns[] = {{20, 0}, {20, 7}, {20, 20}, {7, 20}, {0, 20}, {-7, 20}, {-20, 20},
        {-20, 7}, {-20, 2}, {-20, 0}, {20, -7}, {0, -20}, {-20, -20}, {13, 5}};
    static const int widths[] = {2, 3, 4, 5, 6, 8};
    int t, p, w;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (p = 0; p < 5; p++)
        for (w = 0; w < 6; w++)
            for (t = 0; t < (int)(sizeof(turns) / sizeof(turns[0])); t++) {
                POINT pts[3] = {{12, 32}, {32, 32}, {32 + turns[t].x, 32 + turns[t].y}};
                one_figure("join", p, widths[w], F_POLYLINE, pts, 3);
            }
    for (p = 0; p < 6; p++)
        for (w = 1; w < 6; w++) {
            POINT tri[3] = {{10, 50}, {30, 12}, {52, 44}};
            POINT box[3] = {{10, 12}, {41, 33}, {12, 9}};
            POINT oval[2] = {{10, 12}, {47, 37}};
            POINT dia[4] = {{32, 8}, {54, 30}, {32, 52}, {10, 30}};
            one_figure("polygon", p, widths[w], F_POLYGON, tri, 3);
            one_figure("diamond", p, widths[w], F_POLYGON, dia, 4);
            one_figure("rectangle", p, widths[w], F_RECT, box, 2);
            one_figure("ellipse", p, widths[w], F_ELLIPSE, oval, 2);
            one_figure("roundrect", p, widths[w], F_ROUNDRECT, box, 3);
        }
}

/* #1036: null-pen rectangles and ellipses, and pens, under world
   transforms and mappings that scale. */
static void run_world(void)
{
    static const struct { const char *name; float sx, sy, dx, dy; } ws[] = {
        {"2", 2, 2, 0, 0}, {"0.5+8,6", 0.5f, 0.5f, 8, 6}, {"1.5", 1.5f, 1.5f, 0, 0}, {"0.75", 0.75f, 0.75f, 0, 0},
        {"2.5", 2.5f, 2.5f, 0, 0}, {"48/31,24/23", 48.0f / 31, 24.0f / 23, 0, 0}, {"2+0.25", 2, 2, 0.25f, 0.25f},
        {"1+0.5", 1, 1, 0.5f, 0.5f}, {"1+0.25", 1, 1, 0.25f, 0.75f}, {"1.25", 1.25f, 1.25f, 0, 0}, {"1", 1, 1, 0, 0},
    };
    static const struct { const char *name; int wex, wey, vex, vey; } ms[] = {
        {"x2", 1, 1, 2, 2}, {"x0.5", 2, 2, 1, 1}, {"x1.5", 2, 2, 3, 3}, {"48/31,24/23", 31, 23, 48, 24},
        {"x0.75", 4, 4, 3, 3}, {"x2.5", 2, 2, 5, 5},
    };
    static const RECT rects[] = {{2, 2, 15, 11}, {3, 5, 14, 14}, {1, 1, 6, 6}, {0, 0, 7, 5}, {5, 3, 6, 4}, {4, 4, 9, 13}};
    int i, r, k, l, t, rr, b, n, pw;
    XFORM id = {1, 0, 0, 1, 0, 0};
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (k = 0; k < 2; k++)
        for (i = 0; i < (int)(k ? sizeof(ms) / sizeof(ms[0]) : sizeof(ws) / sizeof(ws[0])); i++)
            for (r = 0; r < (int)(sizeof(rects) / sizeof(rects[0])); r++) {
                const char *shape[] = {"rect", "ellipse", "rect-pen", "fillrect"};
                int s;
                for (s = 0; s < 4; s++) {
                    clear();
                    if (k == 0) {
                        XFORM x = {ws[i].sx, 0, 0, ws[i].sy, ws[i].dx, ws[i].dy};
                        SetGraphicsMode(dc, GM_ADVANCED);
                        SetWorldTransform(dc, &x);
                    } else {
                        map(dc, MM_ANISOTROPIC, ms[i].wex, ms[i].wey, ms[i].vex, ms[i].vey);
                    }
                    SelectObject(dc, s == 2 ? GetStockObject(BLACK_PEN) : GetStockObject(NULL_PEN));
                    SelectObject(dc, s == 2 ? GetStockObject(NULL_BRUSH) : GetStockObject(BLACK_BRUSH));
                    if (s == 1)
                        Ellipse(dc, rects[r].left, rects[r].top, rects[r].right, rects[r].bottom);
                    else if (s == 3)
                        FillRect(dc, &rects[r], GetStockObject(BLACK_BRUSH));
                    else
                        Rectangle(dc, rects[r].left, rects[r].top, rects[r].right, rects[r].bottom);
                    SetWorldTransform(dc, &id);
                    SetGraphicsMode(dc, GM_COMPATIBLE);
                    map(dc, MM_TEXT, 0, 0, 0, 0);
                    n = box(bits, &l, &t, &rr, &b);
                    printf("world %s %s %s %ld,%ld,%ld,%ld", k ? "map" : "xform", k ? ms[i].name : ws[i].name, shape[s],
                        rects[r].left, rects[r].top, rects[r].right, rects[r].bottom);
                    if (!n)
                        printf(" nothing\n");
                    else
                        printf(" box %d %d %d %d n %d\n", l, t, rr + 1, b + 1, n);
                    if (s == 1 || s == 2)
                        grid(bits);
                }
            }
    /* pens: 0 to 3 wide, a line and a polyline corner */
    for (k = 0; k < 2; k++)
        for (i = 0; i < (int)(k ? sizeof(ms) / sizeof(ms[0]) : sizeof(ws) / sizeof(ws[0])); i++)
            for (pw = 0; pw <= 3; pw++) {
                HPEN pen = CreatePen(PS_SOLID, pw, 0), old;
                POINT pts[3] = {{2, 4}, {16, 4}, {16, 12}};
                clear();
                if (k == 0) {
                    XFORM x = {ws[i].sx, 0, 0, ws[i].sy, ws[i].dx, ws[i].dy};
                    SetGraphicsMode(dc, GM_ADVANCED);
                    SetWorldTransform(dc, &x);
                } else {
                    map(dc, MM_ANISOTROPIC, ms[i].wex, ms[i].wey, ms[i].vex, ms[i].vey);
                }
                old = SelectObject(dc, pen);
                Polyline(dc, pts, 3);
                MoveToEx(dc, 1, 16, NULL);
                LineTo(dc, 13, 19);
                SetWorldTransform(dc, &id);
                SetGraphicsMode(dc, GM_COMPATIBLE);
                map(dc, MM_TEXT, 0, 0, 0, 0);
                printf("world %s %s pen %d\n", k ? "map" : "xform", k ? ms[i].name : ws[i].name, pw);
                grid(bits);
                SelectObject(dc, old);
                DeleteObject(pen);
            }
}

/* #1039: an enhanced metafile's header when it is made without a frame:
   the reference DC's sizes, the bounds and the frame Windows works out. */
static void run_frame(void)
{
    static const RECT rs[] = {{0, 0, 31, 23}, {0, 0, 32, 24}, {-5, -7, 40, 30}, {3, 4, 100, 77}, {0, 0, 1, 1},
        {0, 0, 2, 2}, {-100, -50, -3, -2}, {10, 10, 11, 11}, {0, 0, 300, 200}, {7, 9, 513, 389}, {-1, -1, 0, 0}};
    HDC screen = GetDC(NULL);
    int i, k;
    ENHMETAHEADER hd;
    printf("frame screen HORZSIZE %d VERTSIZE %d HORZRES %d VERTRES %d LOGPIXELSX %d LOGPIXELSY %d DESKTOPHORZRES %d DESKTOPVERTRES %d\n",
        GetDeviceCaps(screen, HORZSIZE), GetDeviceCaps(screen, VERTSIZE), GetDeviceCaps(screen, HORZRES),
        GetDeviceCaps(screen, VERTRES), GetDeviceCaps(screen, LOGPIXELSX), GetDeviceCaps(screen, LOGPIXELSY),
        GetDeviceCaps(screen, DESKTOPHORZRES), GetDeviceCaps(screen, DESKTOPVERTRES));
    for (k = 0; k < 2; k++)
        for (i = 0; i < (int)(sizeof(rs) / sizeof(rs[0])) + 100; i++) {
            RECT r;
            HDC m = CreateEnhMetaFileA(NULL, NULL, NULL, NULL);
            HENHMETAFILE e;
            if (i < (int)(sizeof(rs) / sizeof(rs[0])))
                r = rs[i];
            else
                SetRect(&r, 0, 0, i - (int)(sizeof(rs) / sizeof(rs[0])) + 1, 3 * (i - (int)(sizeof(rs) / sizeof(rs[0]))) + 2);
            if (k == 0) {
                SelectObject(m, GetStockObject(NULL_PEN));
                Rectangle(m, r.left, r.top, r.right + 1, r.bottom + 1);
            } else {
                /* a pixel at each corner */
                SetPixel(m, r.left, r.top, 0);
                SetPixel(m, r.right, r.bottom, 0);
            }
            e = CloseEnhMetaFile(m);
            GetEnhMetaFileHeader(e, sizeof(hd), &hd);
            printf("frame %s %ld,%ld,%ld,%ld bounds %ld %ld %ld %ld frame %ld %ld %ld %ld device %ld %ld mm %ld %ld um %ld %ld\n",
                k ? "pixels" : "rect", r.left, r.top, r.right, r.bottom,
                hd.rclBounds.left, hd.rclBounds.top, hd.rclBounds.right, hd.rclBounds.bottom,
                hd.rclFrame.left, hd.rclFrame.top, hd.rclFrame.right, hd.rclFrame.bottom,
                hd.szlDevice.cx, hd.szlDevice.cy, hd.szlMillimeters.cx, hd.szlMillimeters.cy,
                hd.szlMicrometers.cx, hd.szlMicrometers.cy);
            DeleteEnhMetaFile(e);
        }
    ReleaseDC(NULL, screen);
}

/* #1045: which source pixel each destination pixel of a PlgBlt and a
   TransparentBlt takes, for many sizes, plain and through mappings. */
static void run_plg(void)
{
    static const struct { const char *name; int wex, wey, vex, vey, vox, voy; } pm[] = {
        {"text", 1, 1, 1, 1, 0, 0}, {"x1.5", 2, 2, 3, 3, 0, 0}, {"x4/3", 3, 3, 4, 4, 0, 0}, {"x0.5", 2, 2, 1, 1, 0, 0},
        {"xflip", 1, 1, -1, 1, 190, 0}, {"yflip", 1, 1, 1, -1, 0, 190}, {"xflip1.5", 2, 2, -3, 3, 190, 0},
    };
    static const int sws[] = {3, 5, 7, 8};
    int m, s, w, x;
    cw = BW; ch = BH;
    dc = canvas(BW, BH, &bits, 32);
    src = canvas(SW, SH, &sbits, 32);
    for (x = 0; x < SW * SH; x++)
        sbits[x] = ((x % SW) << 16) | ((x / SW) << 8) | 1;
    for (m = 0; m < (int)(sizeof(pm) / sizeof(pm[0])); m++)
        for (s = 0; s < 4; s++)
            for (w = 1; w <= 24; w++) {
                int c;
                for (c = 0; c < 3; c++) {
                    int l, t, r, b, n;
                    BOOL ret;
                    char cell[32];
                    clear();
                    SetMapMode(dc, MM_ANISOTROPIC);
                    SetWindowExtEx(dc, pm[m].wex, pm[m].wey, NULL);
                    SetViewportExtEx(dc, pm[m].vex, pm[m].vey, NULL);
                    SetViewportOrgEx(dc, pm[m].vox, pm[m].voy, NULL);
                    if (c == 0) {
                        POINT plg[3] = {{3, 5}, {3 + w, 5}, {3, 5 + w}};
                        ret = PlgBlt(dc, plg, src, 2, 3, sws[s], sws[s], NULL, 0, 0);
                    } else if (c == 1) {
                        ret = TransparentBlt(dc, 3, 5, w, w, src, 2, 3, sws[s], sws[s], 0x00FEFEFE);
                    } else {
                        ret = StretchBlt(dc, 3, 5, w, w, src, 2, 3, sws[s], sws[s], SRCCOPY);
                    }
                    SetMapMode(dc, MM_TEXT);
                    SetViewportOrgEx(dc, 0, 0, NULL);
                    n = box(bits, &l, &t, &r, &b);
                    printf("plg %s %s %d from %d ret %d", c == 0 ? "PlgBlt" : c == 1 ? "TransparentBlt" : "StretchBlt",
                        pm[m].name, w, sws[s], ret ? 1 : 0);
                    if (!n) {
                        printf(" nothing\n");
                        continue;
                    }
                    printf(" box %d %d %d %d n %d\n  top", l, t, r + 1, b + 1, n);
                    for (x = l; x <= r; x++) {
                        from(bits[t * cw + x], cell);
                        printf("%s", cell);
                    }
                    printf("\n  left");
                    for (x = t; x <= b; x++) {
                        from(bits[x * cw + l], cell);
                        printf("%s", cell);
                    }
                    printf("\n");
                }
            }
}

/* Single lines fanned out over the first quadrant (40,k and k,40):
   the outline of each, for flat, square and round caps, pens of many
   widths, in MM_TEXT and in two mappings that make the pen an ellipse. */
static void run_fan(void)
{
    static const int ws[] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 16, 20, 40};
    static const struct { const char *name; int wex, wey, vex, vey; } fm[] = {
        {"text", 1, 1, 1, 1}, {"x2y3", 1, 1, 2, 3}, {"x3y2", 1, 1, 3, 2},
    };
    static const char *capn[] = {"flat", "square", "round"};
    static const DWORD capv[] = {PS_ENDCAP_FLAT, PS_ENDCAP_SQUARE, PS_ENDCAP_ROUND};
    HDC h = canvas(64, 64, &bits, 32);
    int m, c, w, k;
    for (m = 0; m < 3; m++)
        for (c = 0; c < 3; c++)
            for (w = 0; w < (int)(sizeof(ws) / sizeof(ws[0])); w++) {
                if (m && ws[w] > 3)
                    break;
                for (k = 0; k < 81; k++) {
                    LOGBRUSH lb = {BS_SOLID, 0, 0};
                    HPEN pen = ExtCreatePen(PS_GEOMETRIC | PS_SOLID | capv[c] | PS_JOIN_ROUND, ws[w], &lb, 0, NULL), old;
                    int dx = k <= 40 ? 40 : k - 41, dy = k <= 40 ? k : 40;
                    char label[64];
                    old = SelectObject(h, pen);
                    SetMapMode(h, MM_ANISOTROPIC);
                    SetWindowExtEx(h, fm[m].wex, fm[m].wey, NULL);
                    SetViewportExtEx(h, fm[m].vex, fm[m].vey, NULL);
                    BeginPath(h);
                    MoveToEx(h, 100, 100, NULL);
                    LineTo(h, 100 + dx, 100 + dy);
                    EndPath(h);
                    WidenPath(h);
                    sprintf(label, "fan %s %s %d %d,%d", fm[m].name, capn[c], ws[w], dx, dy);
                    printf("%s\n", label);
                    outline16(h, "outline16");
                    SetMapMode(h, MM_TEXT);
                    SelectObject(h, old);
                    DeleteObject(pen);
                }
            }
}

/* ------------------------------------------------- round caps1081 */
/* #1081 and #1079: the pen polygon ("nib") of wide round pens past 40
   pixels and at radii that are not whole pixels, elliptical ones, the
   flattened Ellipse of the same box, the outline WidenPath makes of the
   world round's figures, and one-pixel lines between fractional points.

   "nib1081": each case is the outline (sixteenths) of a round-capped
   line going right and of one going down from device (100,100):
   "w W" CreatePen W in MM_TEXT; "r R" CreatePen 16 under a world
   transform scaling by R/128 (a radius of R sixteenths); "e RX RY" the
   same scaling RX/128 across and RY/128 down; then "flat W" an
   Ellipse of the box of W pixels round (100,100) (a world transform of
   1/16, so its points are sixteenths), its Béziers and FlattenPath's
   points. */
static void nib_lines(HDC h, HPEN pen, const XFORM *x, const char *label)
{
    static const POINT ends[2] = {{40, 0}, {0, 40}};
    XFORM id = {1, 0, 0, 1, 0, 0};
    int d;
    for (d = 0; d < 2; d++) {
        HPEN old = SelectObject(h, pen);
        int ex = ends[d].x, ey = ends[d].y;
        printf("nib1081 %s %s\n", label, d ? "down" : "right");
        SetGraphicsMode(h, GM_ADVANCED);
        if (x) {
            /* the line's start at device (100,100); its end 40 pixels
               on, about */
            ex = (int)(ex / x->eM11);
            ey = (int)(ey / x->eM22);
            SetWorldTransform(h, x);
        }
        BeginPath(h);
        MoveToEx(h, x ? 0 : 100, x ? 0 : 100, NULL);
        LineTo(h, (x ? 0 : 100) + ex, (x ? 0 : 100) + ey);
        EndPath(h);
        WidenPath(h);
        outline16(h, "outline16");
        SetWorldTransform(h, &id);
        SetGraphicsMode(h, GM_COMPATIBLE);
        SelectObject(h, old);
    }
}

static void run_nib1081(void)
{
    static const int widths[] = {41, 42, 43, 44, 45, 46, 47, 48, 50, 52, 55, 58, 60, 64, 70, 75, 80, 90, 100, 110, 120,
        128, 150, 160, 200, 255, 256, 300};
    static const int ell[][2] = {{100, 150}, {150, 100}, {128, 384}, {384, 128}, {200, 120}, {96, 104}, {256, 512},
        {512, 256}, {137, 211}, {300, 90}};
    HDC h = canvas(64, 64, &bits, 32);
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    int i, w, r;
    char label[64];
    for (i = 0; i < (int)(sizeof(widths) / sizeof(widths[0])); i++) {
        HPEN pen = CreatePen(PS_SOLID, widths[i], 0);
        sprintf(label, "w %d", widths[i]);
        nib_lines(h, pen, NULL, label);
        DeleteObject(pen);
    }
    for (r = 40; r <= 330; r++) {
        HPEN pen = CreatePen(PS_SOLID, 16, 0);
        XFORM x = {r / 128.0f, 0, 0, r / 128.0f, 100, 100};
        sprintf(label, "r %d", r);
        nib_lines(h, pen, &x, label);
        DeleteObject(pen);
    }
    for (i = 0; i < (int)(sizeof(ell) / sizeof(ell[0])); i++) {
        HPEN pen = CreatePen(PS_SOLID, 16, 0);
        XFORM x = {ell[i][0] / 128.0f, 0, 0, ell[i][1] / 128.0f, 100, 100};
        sprintf(label, "e %d %d", ell[i][0], ell[i][1]);
        nib_lines(h, pen, &x, label);
        DeleteObject(pen);
    }
    /* flat caps of the same radii (the side points' rule) */
    for (r = 40; r <= 330; r += 7) {
        HPEN pen = ExtCreatePen(PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_ROUND, 16, &lb, 0, NULL);
        XFORM x = {r / 128.0f, 0, 0, r / 128.0f, 100, 100};
        sprintf(label, "flatcap %d", r);
        nib_lines(h, pen, &x, label);
        DeleteObject(pen);
    }
    for (w = 1; w <= 80; w++) {
        XFORM x = {1 / 16.0f, 0, 0, 1 / 16.0f, 100, 100};
        XFORM id = {1, 0, 0, 1, 0, 0};
        printf("nib1081 flat %d\n", w);
        SetGraphicsMode(h, GM_ADVANCED);
        SetWorldTransform(h, &x);
        BeginPath(h);
        Ellipse(h, -8 * w, -8 * w, 8 * w, 8 * w);
        EndPath(h);
        outline16(h, "beziers16");
        FlattenPath(h);
        outline16(h, "flat16");
        AbortPath(h);
        SetWorldTransform(h, &id);
        SetGraphicsMode(h, GM_COMPATIBLE);
    }
}

/* "world1081": the outline WidenPath makes of the world round's pen
   figures (the Polyline 2,4 16,4 16,12 and the line 1,16 13,19) under
   its world transforms, pens 1 to 3; "line1081": one-pixel lines
   (CreatePen 0) between points a sixteenth to fifteen sixteenths off
   the pixel grid (a world transform moving them), and a Polyline's
   corner, as pixels. */
static void run_world1081(void)
{
    static const struct { const char *name; float sx, sy, dx, dy; } ws[] = {
        {"2", 2, 2, 0, 0}, {"0.5+8,6", 0.5f, 0.5f, 8, 6}, {"1.5", 1.5f, 1.5f, 0, 0}, {"0.75", 0.75f, 0.75f, 0, 0},
        {"2.5", 2.5f, 2.5f, 0, 0}, {"48/31,24/23", 48.0f / 31, 24.0f / 23, 0, 0}, {"2+0.25", 2, 2, 0.25f, 0.25f},
        {"1+0.5", 1, 1, 0.5f, 0.5f}, {"1+0.25", 1, 1, 0.25f, 0.75f}, {"1.25", 1.25f, 1.25f, 0, 0}, {"1", 1, 1, 0, 0},
    };
    static const POINT lines[][2] = {{{2, 3}, {20, 6}}, {{2, 3}, {9, 20}}, {{2, 3}, {14, 15}}, {{20, 6}, {2, 3}},
        {{9, 20}, {2, 3}}, {{2, 3}, {20, 3}}, {{2, 3}, {2, 20}}, {{20, 3}, {2, 9}}, {{3, 20}, {12, 2}}};
    static const float scales[] = {1, 0.75f, 1.25f, 1.5f};
    XFORM id = {1, 0, 0, 1, 0, 0};
    int i, pw, s, fx, fy, k;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (i = 0; i < (int)(sizeof(ws) / sizeof(ws[0])); i++)
        for (pw = 1; pw <= 3; pw++) {
            HPEN pen = CreatePen(PS_SOLID, pw, 0), old = SelectObject(dc, pen);
            POINT pts[3] = {{2, 4}, {16, 4}, {16, 12}};
            XFORM x = {ws[i].sx, 0, 0, ws[i].sy, ws[i].dx, ws[i].dy};
            printf("world1081 %s pen %d\n", ws[i].name, pw);
            SetGraphicsMode(dc, GM_ADVANCED);
            SetWorldTransform(dc, &x);
            BeginPath(dc);
            Polyline(dc, pts, 3);
            MoveToEx(dc, 1, 16, NULL);
            LineTo(dc, 13, 19);
            EndPath(dc);
            WidenPath(dc);
            outline16(dc, "outline16");
            AbortPath(dc);
            SetWorldTransform(dc, &id);
            SetGraphicsMode(dc, GM_COMPATIBLE);
            SelectObject(dc, old);
            DeleteObject(pen);
        }
    for (s = 0; s < 4; s++)
        for (fx = 0; fx < 16; fx += 3)
            for (fy = 0; fy < 16; fy += 5)
                for (k = 0; k < (int)(sizeof(lines) / sizeof(lines[0])) + 1; k++) {
                    HPEN pen = CreatePen(PS_SOLID, 0, 0), old;
                    XFORM x = {scales[s], 0, 0, scales[s], fx / 16.0f, fy / 16.0f};
                    clear();
                    old = SelectObject(dc, pen);
                    SetGraphicsMode(dc, GM_ADVANCED);
                    SetWorldTransform(dc, &x);
                    if (k < (int)(sizeof(lines) / sizeof(lines[0]))) {
                        MoveToEx(dc, lines[k][0].x, lines[k][0].y, NULL);
                        LineTo(dc, lines[k][1].x, lines[k][1].y);
                        printf("line1081 %g %d/16,%d/16 %ld,%ld %ld,%ld\n", scales[s], fx, fy, lines[k][0].x, lines[k][0].y,
                            lines[k][1].x, lines[k][1].y);
                    } else {
                        POINT pts[3] = {{2, 4}, {16, 4}, {16, 12}};
                        Polyline(dc, pts, 3);
                        printf("line1081 %g %d/16,%d/16 polyline 2,4 16,4 16,12\n", scales[s], fx, fy);
                    }
                    SetWorldTransform(dc, &id);
                    SetGraphicsMode(dc, GM_COMPATIBLE);
                    grid(bits);
                    SelectObject(dc, old);
                    DeleteObject(pen);
                }
}

/* ------------------------------------------------- round shape1102 */

/* "shape1102" (#1102): what Ellipse, RoundRect, Arc, Chord, Pie, ArcTo
   and PolyBezier draw with wide pens, beside the path of the same call
   (its points and FlattenPath's, in sixteenths), WidenPath's outline of
   it (in pixels and in sixteenths), FillPath of that (WINDING, and
   ALTERNATE for some), StrokePath and StrokeAndFillPath; in MM_TEXT,
   clockwise, under world transforms and in a mapping; and dashed
   geometric pens the same way. */
enum { G_ELLIPSE, G_ROUNDRECT, G_ARC, G_CHORD, G_PIE, G_ARCTO, G_BEZIER, G_POLYLINE, G_RECTANGLE };
static const char *gnames[] = {"ellipse", "roundrect", "arc", "chord", "pie", "arcto", "bezier", "polyline", "rectangle"};
static const int gcount[] = {2, 3, 4, 4, 4, 5, 4, 3, 2};

static void figure1102(HDC d, int kind, const POINT *p)
{
    switch (kind) {
    case G_ELLIPSE: Ellipse(d, p[0].x, p[0].y, p[1].x, p[1].y); break;
    case G_ROUNDRECT: RoundRect(d, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y); break;
    case G_ARC: Arc(d, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y); break;
    case G_CHORD: Chord(d, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y); break;
    case G_PIE: Pie(d, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y); break;
    case G_ARCTO:
        MoveToEx(d, p[4].x, p[4].y, NULL);
        ArcTo(d, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y);
        break;
    case G_BEZIER: PolyBezier(d, p, 4); break;
    case G_POLYLINE: Polyline(d, p, 3); break;
    case G_RECTANGLE: Rectangle(d, p[0].x, p[0].y, p[1].x, p[1].y); break;
    }
}

/* The DC's path in device units over `per` (16: sixteenths), with the
   points' types when `types` is set. */
static void path_points(HDC d, const char *label, int per, int with_types)
{
    static POINT pts[4096];
    static BYTE types[4096];
    int k, count;
    XFORM id = {1, 0, 0, 1, 0, 0};
    int gm = GetGraphicsMode(d);
    SaveDC(d);
    if (gm == GM_ADVANCED)
        SetWorldTransform(d, &id);
    SetGraphicsMode(d, GM_COMPATIBLE);
    SetMapMode(d, MM_ANISOTROPIC);
    SetWindowOrgEx(d, 0, 0, NULL);
    SetViewportOrgEx(d, 0, 0, NULL);
    SetWindowExtEx(d, per, per, NULL);
    SetViewportExtEx(d, 1, 1, NULL);
    count = GetPath(d, pts, types, 4096);
    RestoreDC(d, -1);
    printf("  %s %d", label, count);
    for (k = 0; k < count; k++) {
        if (types[k] == PT_MOVETO && k)
            printf(" |");
        if (with_types)
            printf(" %ld,%ld,%d", pts[k].x, pts[k].y, types[k]);
        else
            printf(" %ld,%ld", pts[k].x, pts[k].y);
    }
    printf("\n");
}

/* '#' the pen's black, '+' any other colour. */
static void grid3(DWORD *b)
{
    int l, t, r, bt, x, y;
    int n = box(b, &l, &t, &r, &bt);
    if (!n) {
        printf("  (nothing)\n");
        return;
    }
    printf("  box %d %d %d %d\n", l, t, r + 1, bt + 1);
    for (y = t; y <= bt; y++) {
        printf("  %3d ", y);
        for (x = l; x <= r; x++) {
            DWORD c = b[y * cw + x] & 0xFFFFFF;
            putchar(c == 0xFFFFFF ? '.' : c == 0 ? '#' : '+');
        }
        putchar('\n');
    }
}

static int same_as(const DWORD *drawn)
{
    int i;
    GdiFlush();
    for (i = 0; i < CW * CH; i++)
        if ((drawn[i] & 0xFFFFFF) != (bits[i] & 0xFFFFFF))
            return 0;
    return 1;
}

typedef struct {
    const char *name;
    int advanced;
    XFORM x;
    int wex, wey, vex, vey; /* a mapping when wex is not 0 */
    int clockwise;
} SETUP;

static void setup1102(HDC d, const SETUP *s)
{
    if (s->advanced) {
        SetGraphicsMode(d, GM_ADVANCED);
        SetWorldTransform(d, &s->x);
    }
    if (s->wex)
        map(d, MM_ANISOTROPIC, s->wex, s->wey, s->vex, s->vey);
    SetArcDirection(d, s->clockwise ? AD_CLOCKWISE : AD_COUNTERCLOCKWISE);
}

static void unset1102(HDC d)
{
    XFORM id = {1, 0, 0, 1, 0, 0};
    if (GetGraphicsMode(d) == GM_ADVANCED)
        SetWorldTransform(d, &id);
    SetGraphicsMode(d, GM_COMPATIBLE);
    SetMapMode(d, MM_TEXT);
    SetArcDirection(d, AD_COUNTERCLOCKWISE);
}

static void one_shape(const SETUP *s, const char *pname, HPEN pen, int width, int kind, const POINT *pts, int alternate)
{
    static DWORD drawn[CW * CH];
    HBRUSH grey = CreateSolidBrush(RGB(128, 128, 128));
    HPEN old;
    int i;
    printf("shape1102 %s %s %d %s", s->name, pname, width, gnames[kind]);
    for (i = 0; i < gcount[kind]; i++)
        printf(" %ld,%ld", pts[i].x, pts[i].y);
    printf("\n");
    clear();
    SelectObject(dc, GetStockObject(NULL_BRUSH));
    old = SelectObject(dc, pen);
    setup1102(dc, s);
    figure1102(dc, kind, pts);
    GdiFlush();
    memcpy(drawn, bits, sizeof(drawn));
    grid(bits);
    /* the path as recorded and as FlattenPath leaves it */
    BeginPath(dc);
    figure1102(dc, kind, pts);
    EndPath(dc);
    path_points(dc, "path16", 16, 1);
    FlattenPath(dc);
    path_points(dc, "flat16", 16, 0);
    AbortPath(dc);
    /* widened */
    clear();
    BeginPath(dc);
    figure1102(dc, kind, pts);
    EndPath(dc);
    if (!WidenPath(dc))
        printf("  widen failed %lu\n", GetLastError());
    path_points(dc, "outline", 1, 1);
    path_points(dc, "outline16", 16, 0);
    SelectObject(dc, GetStockObject(BLACK_BRUSH));
    SetPolyFillMode(dc, WINDING);
    FillPath(dc);
    if (same_as(drawn)) {
        printf("  path same\n");
    } else {
        printf("  path differs\n");
        grid(bits);
    }
    /* StrokePath */
    clear();
    BeginPath(dc);
    figure1102(dc, kind, pts);
    EndPath(dc);
    StrokePath(dc);
    if (same_as(drawn)) {
        printf("  stroke same\n");
    } else {
        printf("  stroke differs\n");
        grid(bits);
    }
    if (alternate) {
        clear();
        BeginPath(dc);
        figure1102(dc, kind, pts);
        EndPath(dc);
        WidenPath(dc);
        SetPolyFillMode(dc, ALTERNATE);
        FillPath(dc);
        GdiFlush();
        printf("  alternate\n");
        grid(bits);
        /* the call with a brush, and StrokeAndFillPath of its path */
        clear();
        SelectObject(dc, grey);
        figure1102(dc, kind, pts);
        GdiFlush();
        memcpy(drawn, bits, sizeof(drawn));
        printf("  brushed\n");
        grid3(bits);
        clear();
        BeginPath(dc);
        figure1102(dc, kind, pts);
        EndPath(dc);
        StrokeAndFillPath(dc);
        if (same_as(drawn)) {
            printf("  strokefill same\n");
        } else {
            printf("  strokefill differs\n");
            grid3(bits);
        }
        SetPolyFillMode(dc, WINDING);
        SelectObject(dc, GetStockObject(BLACK_BRUSH));
    }
    unset1102(dc);
    SelectObject(dc, old);
    DeleteObject(grey);
}

static void run_shape1102(void)
{
    static const SETUP plain = {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0};
    static const SETUP setups[] = {
        {"clockwise", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 1},
        {"advanced", 1, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0},
        {"world1.5", 1, {1.5f, 0, 0, 1.5f, 0, 0}, 0, 0, 0, 0, 0},
        {"world1+0.25,0.5", 1, {1, 0, 0, 1, 0.25f, 0.5f}, 0, 0, 0, 0, 0},
        {"world2,1.25", 1, {2, 0, 0, 1.25f, 0, 0}, 0, 0, 0, 0, 0},
        {"map1.25,1.5", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 5, 6, 0},
    };
    static const POINT larger[8][5] = {
        {{11, 9}, {40, 50}},
        {{8, 8}, {50, 40}, {20, 14}},
        {{10, 12}, {47, 37}, {47, 14}, {12, 40}},
        {{10, 12}, {47, 37}, {47, 14}, {12, 40}},
        {{10, 12}, {47, 37}, {47, 14}, {12, 40}},
        {{10, 12}, {47, 37}, {47, 14}, {12, 40}, {5, 55}},
        {{10, 40}, {20, 5}, {40, 60}, {55, 20}},
        {{8, 12}, {55, 12}, {55, 50}},
    };
    static const POINT lesser[8][5] = {
        {{6, 7}, {26, 22}},
        {{6, 7}, {26, 22}, {8, 6}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}, {3, 28}},
        {{5, 20}, {10, 3}, {20, 28}, {27, 10}},
        {{5, 6}, {27, 6}, {27, 25}},
    };
    static const POINT circle[2] = {{20, 20}, {33, 33}};
    static const int widths[] = {3, 4, 6, 8};
    static const struct { const char *name; DWORD style; } dpens[] = {
        {"dash-flat", PS_GEOMETRIC | PS_DASH | PS_ENDCAP_FLAT | PS_JOIN_MITER},
        {"dot-round", PS_GEOMETRIC | PS_DOT | PS_ENDCAP_ROUND | PS_JOIN_ROUND},
        {"dashdot-square", PS_GEOMETRIC | PS_DASHDOT | PS_ENDCAP_SQUARE | PS_JOIN_BEVEL},
    };
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    int p, w, k, s;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (p = 0; p < 6; p++)
        for (w = 0; w < 4; w++) {
            HPEN pen = jpen(p, widths[w]);
            for (k = 0; k < 7; k++)
                one_shape(&plain, jpens[p].name, pen, widths[w], k, larger[k], (p == 0 || p == 1) && widths[w] == 6);
            one_shape(&plain, jpens[p].name, pen, widths[w], G_ELLIPSE, circle, 0);
            if ((p == 0 || p == 1) && widths[w] == 6)
                one_shape(&plain, jpens[p].name, pen, widths[w], G_POLYLINE, larger[G_POLYLINE], 1);
            DeleteObject(pen);
        }
    for (s = 0; s < (int)(sizeof(setups) / sizeof(setups[0])); s++)
        for (p = 0; p < 2; p++)
            for (w = 0; w < 4; w += 2) {
                HPEN pen = jpen(p, widths[w]);
                for (k = 0; k < 7; k++)
                    one_shape(&setups[s], jpens[p].name, pen, widths[w], k, lesser[k], 0);
                DeleteObject(pen);
            }
    for (p = 0; p < 3; p++)
        for (w = 0; w < 4; w += 2) {
            HPEN pen = ExtCreatePen(dpens[p].style, widths[w], &lb, 0, NULL);
            one_shape(&plain, dpens[p].name, pen, widths[w], G_POLYLINE, larger[G_POLYLINE], 0);
            one_shape(&plain, dpens[p].name, pen, widths[w], G_ELLIPSE, larger[G_ELLIPSE], 0);
            one_shape(&plain, dpens[p].name, pen, widths[w], G_BEZIER, larger[G_BEZIER], 0);
            DeleteObject(pen);
        }
}

/* "box1102" (#1102): the path (in sixteenths) of Ellipse, RoundRect,
   Rectangle, Arc and Pie in GM_COMPATIBLE mappings with a thin, a wide
   and a PS_INSIDEFRAME pen (which box the mapping gives them), the
   path of arcs between twelve pairs of radials in MM_TEXT, clockwise
   and in GM_ADVANCED, and what FillPath fills of paths not widened. */
static void run_box1102(void)
{
    static const struct { const char *name; int wex, wey, vex, vey, wox, woy; } bmaps[] = {
        {"x2y2", 1, 1, 2, 2, 0, 0}, {"x2y3", 1, 1, 2, 3, 0, 0}, {"x1.5", 2, 2, 3, 3, 0, 0}, {"x1.25", 4, 4, 5, 5, 0, 0},
        {"x0.75", 4, 4, 3, 3, 0, 0}, {"x0.5", 2, 2, 1, 1, 0, 0}, {"x4/3y3/2", 3, 2, 4, 3, 0, 0}, {"x2y-2", 1, 1, 2, -2, 0, 40},
        {"x1.25y1.5", 4, 4, 5, 6, 0, 0}, {"x1.5org1", 2, 2, 3, 3, 1, 1}, {"x1", 1, 1, 1, 1, 0, 0},
    };
    static const POINT boxes[][2] = {{{6, 7}, {26, 22}}, {{5, 5}, {20, 20}}, {{3, 4}, {14, 19}}, {{2, 2}, {9, 7}}};
    static const POINT rays[][2] = {
        {{30, 5}, {2, 9}}, {{20, 0}, {0, 20}}, {{35, 18}, {18, 35}}, {{31, 30}, {30, 3}}, {{3, 3}, {33, 4}}, {{18, 2}, {19, 2}},
        {{19, 2}, {18, 2}}, {{36, 20}, {0, 21}}, {{25, 9}, {9, 12}}, {{4, 30}, {33, 31}}, {{18, 0}, {36, 18}}, {{27, 28}, {8, 6}},
    };
    static const SETUP fsetups[] = {
        {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0},
        {"world1.5", 1, {1.5f, 0, 0, 1.5f, 0, 0}, 0, 0, 0, 0, 0},
        {"world1+0.25,0.5", 1, {1, 0, 0, 1, 0.25f, 0.5f}, 0, 0, 0, 0, 0},
        {"map1.25,1.5", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 5, 6, 0},
    };
    static const POINT fpts[8][5] = {
        {{6, 7}, {26, 22}},
        {{6, 7}, {26, 22}, {8, 6}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}, {3, 28}},
        {{5, 20}, {10, 3}, {20, 28}, {27, 10}},
        {{5, 6}, {27, 6}, {12, 25}},
    };
    HPEN pens[3];
    static const char *pnames[] = {"thin", "wide3", "inside3"};
    int m, b, p, k, r, s;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    pens[0] = GetStockObject(BLACK_PEN);
    pens[1] = CreatePen(PS_SOLID, 3, 0);
    pens[2] = CreatePen(PS_INSIDEFRAME, 3, 0);
    for (m = 0; m < (int)(sizeof(bmaps) / sizeof(bmaps[0])); m++)
        for (p = 0; p < 3; p++)
            for (b = 0; b < 4; b++) {
                int l = boxes[b][0].x, t = boxes[b][0].y, rr = boxes[b][1].x, bt = boxes[b][1].y;
                HPEN old = SelectObject(dc, pens[p]);
                SetMapMode(dc, MM_ANISOTROPIC);
                SetWindowExtEx(dc, bmaps[m].wex, bmaps[m].wey, NULL);
                SetViewportExtEx(dc, bmaps[m].vex, bmaps[m].vey, NULL);
                SetWindowOrgEx(dc, bmaps[m].wox, bmaps[m].woy, NULL);
                printf("box1102 %s %s %d,%d %d,%d\n", bmaps[m].name, pnames[p], l, t, rr, bt);
                BeginPath(dc); Ellipse(dc, l, t, rr, bt); EndPath(dc);
                path_points(dc, "ellipse16", 16, 0);
                BeginPath(dc); Rectangle(dc, l, t, rr, bt); EndPath(dc);
                path_points(dc, "rectangle16", 16, 0);
                BeginPath(dc); RoundRect(dc, l, t, rr, bt, 6, 4); EndPath(dc);
                path_points(dc, "roundrect16", 16, 0);
                BeginPath(dc); Pie(dc, l, t, rr, bt, rr, t + 1, l + 1, bt); EndPath(dc);
                path_points(dc, "pie16", 16, 0);
                BeginPath(dc); Polyline(dc, boxes[b], 2); EndPath(dc);
                path_points(dc, "polyline16", 16, 0);
                AbortPath(dc);
                SetWindowOrgEx(dc, 0, 0, NULL);
                SetMapMode(dc, MM_TEXT);
                SelectObject(dc, old);
            }
    for (s = 0; s < 3; s++)
        for (r = 0; r < (int)(sizeof(rays) / sizeof(rays[0])); r++) {
            static const char *anames[] = {"text", "clockwise", "advanced"};
            if (s == 1)
                SetArcDirection(dc, AD_CLOCKWISE);
            if (s == 2)
                SetGraphicsMode(dc, GM_ADVANCED);
            printf("arc1102 %s 2,3 35,32 %ld,%ld %ld,%ld\n", anames[s], rays[r][0].x, rays[r][0].y, rays[r][1].x, rays[r][1].y);
            BeginPath(dc);
            Arc(dc, 2, 3, 35, 32, rays[r][0].x, rays[r][0].y, rays[r][1].x, rays[r][1].y);
            EndPath(dc);
            path_points(dc, "path16", 16, 1);
            AbortPath(dc);
            SetArcDirection(dc, AD_COUNTERCLOCKWISE);
            SetGraphicsMode(dc, GM_COMPATIBLE);
        }
    /* FillPath of paths as recorded (not widened), both fill modes */
    SelectObject(dc, GetStockObject(BLACK_BRUSH));
    for (s = 0; s < 4; s++)
        for (k = 0; k < 8; k++) {
            int mode;
            if (k == G_ARC || k == G_ARCTO)
                continue;
            for (mode = ALTERNATE; mode <= WINDING; mode++) {
                int i;
                printf("fill1102 %s %s %s", fsetups[s].name, mode == WINDING ? "winding" : "alternate", gnames[k]);
                for (i = 0; i < gcount[k]; i++)
                    printf(" %ld,%ld", fpts[k][i].x, fpts[k][i].y);
                printf("\n");
                clear();
                setup1102(dc, &fsetups[s]);
                SetPolyFillMode(dc, mode);
                BeginPath(dc);
                figure1102(dc, k, fpts[k]);
                if (k == G_POLYLINE) {
                    /* a second figure crossing the first */
                    POINT star[5] = {{8, 24}, {16, 4}, {24, 24}, {4, 11}, {28, 11}};
                    Polygon(dc, star, 5);
                }
                EndPath(dc);
                path_points(dc, "path16", 16, 1);
                FillPath(dc);
                GdiFlush();
                unset1102(dc);
                grid(bits);
            }
        }
}

/* "mode1102" (#1102): whether a DC that was in GM_ADVANCED and is back
   in GM_COMPATIBLE still leaves out a shape's right and bottom edges:
   on a fresh DC each time, the graphics mode after the steps, the path
   of Ellipse(6,7,26,22) in sixteenths, and the boxes that a null-pen
   black Rectangle and a thin-pen Ellipse of the same box paint. */
static void run_mode1102(void)
{
    static const char *names[] = {"fresh", "advanced-back", "advanced-identity-back", "advanced-scaled-back",
        "scaled-back-maptext", "scaled-back-savedc", "modify-back", "advanced"};
    XFORM id = {1, 0, 0, 1, 0, 0}, x15 = {1.5f, 0, 0, 1.5f, 0, 0};
    int s;
    cw = CW; ch = CH;
    for (s = 0; s < 8; s++) {
        int l, t, r, b, n, ok = 1;
        HDC d = canvas(CW, CH, &bits, 32);
        dc = d;
        switch (s) {
        case 1: SetGraphicsMode(d, GM_ADVANCED); ok = SetGraphicsMode(d, GM_COMPATIBLE); break;
        case 2: SetGraphicsMode(d, GM_ADVANCED); SetWorldTransform(d, &id); ok = SetGraphicsMode(d, GM_COMPATIBLE); break;
        case 3: case 4: case 5:
            SetGraphicsMode(d, GM_ADVANCED); SetWorldTransform(d, &x15); SetWorldTransform(d, &id);
            ok = SetGraphicsMode(d, GM_COMPATIBLE);
            if (s == 4) { SetMapMode(d, MM_ANISOTROPIC); SetMapMode(d, MM_TEXT); }
            if (s == 5) { SaveDC(d); RestoreDC(d, -1); }
            break;
        case 6: SetGraphicsMode(d, GM_ADVANCED); ModifyWorldTransform(d, &x15, MWT_LEFTMULTIPLY);
            ModifyWorldTransform(d, NULL, MWT_IDENTITY); ok = SetGraphicsMode(d, GM_COMPATIBLE); break;
        case 7: SetGraphicsMode(d, GM_ADVANCED); break;
        }
        printf("mode1102 %s set %d mode %d\n", names[s], ok != 0, GetGraphicsMode(d));
        BeginPath(d); Ellipse(d, 6, 7, 26, 22); EndPath(d);
        path_points(d, "ellipse16", 16, 0);
        BeginPath(d); Rectangle(d, 6, 7, 26, 22); EndPath(d);
        path_points(d, "rectangle16", 16, 0);
        AbortPath(d);
        clear();
        SelectObject(d, GetStockObject(NULL_PEN));
        SelectObject(d, GetStockObject(BLACK_BRUSH));
        Rectangle(d, 6, 7, 26, 22);
        n = box(bits, &l, &t, &r, &b);
        printf("  rectangle-null-pen %d: %d %d %d %d\n", n, l, t, r + 1, b + 1);
        clear();
        SelectObject(d, GetStockObject(BLACK_PEN));
        SelectObject(d, GetStockObject(NULL_BRUSH));
        Rectangle(d, 6, 7, 26, 22);
        n = box(bits, &l, &t, &r, &b);
        printf("  rectangle-pen %d: %d %d %d %d\n", n, l, t, r + 1, b + 1);
        clear();
        Ellipse(d, 6, 7, 26, 22);
        n = box(bits, &l, &t, &r, &b);
        printf("  ellipse-pen %d: %d %d %d %d\n", n, l, t, r + 1, b + 1);
        DeleteDC(d);
    }
}

/* ------------------------------------------------- round caps1103 */
/* #1103: where a flat cap's side points are, and which of the pen
   polygon's vertices a round join of a flat-capped pen goes over.
   "side1103 W DX,DY": the outline of one line from (100,100), a
   geometric pen W wide with flat caps, in the three quadrants the
   `fan` round left out. "frac1103 R DX,DY": the same with a pen of 16
   under a world transform scaling by R/128 (a half width of R
   sixteenths), the line from device (100,100) to about DX,DY pixels on.
   "at1103 W FX,FY DX,DY": a pen W wide, the line's start FX,FY
   sixteenths off the pixel (a world transform moving it).
   "turn1103 W X0,Y0 X1,Y1 X2,Y2" and "turnpen1103 ...": the outline of
   a Polyline of two lines meeting at (100,100), flat caps with round
   joins, and CreatePen's round pen. */
static void line1103(HDC h, HPEN pen, const XFORM *x, const POINT *pts, int n, const char *label)
{
    XFORM id = {1, 0, 0, 1, 0, 0};
    HPEN old = SelectObject(h, pen);
    if (x) {
        SetGraphicsMode(h, GM_ADVANCED);
        SetWorldTransform(h, x);
    }
    BeginPath(h);
    Polyline(h, pts, n);
    EndPath(h);
    WidenPath(h);
    outline16(h, label);
    AbortPath(h);
    if (x) {
        SetWorldTransform(h, &id);
        SetGraphicsMode(h, GM_COMPATIBLE);
    }
    SelectObject(h, old);
}

static void run_fan1103(void)
{
    static const int ws[] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 16, 20, 40};
    static const int quad[3][2] = {{-1, 1}, {-1, -1}, {1, -1}};
    static const int radii[] = {44, 52, 60, 68, 75, 84, 100, 124, 180, 236, 292, 300};
    static const POINT fdirs[] = {{40, 0}, {40, 13}, {40, 27}, {40, 40}, {27, 40}, {13, 40}};
    static const POINT offs[] = {{1, 0}, {4, 0}, {8, 0}, {9, 0}, {15, 0}, {0, 4}, {0, 8}, {3, 11}, {8, 8}, {12, 5}};
    static const POINT d1s[] = {{20, 0}, {0, 20}, {-20, 0}, {0, -20}, {16, 9}, {-17, -11}};
    static const POINT d2s[] = {{20, 0}, {20, 20}, {20, 7}, {7, 20}};
    static const int tw[] = {2, 3, 4, 6, 8, 11, 16};
    static const int pw[] = {3, 8};
    HDC h = canvas(64, 64, &bits, 32);
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    DWORD flat = PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_ROUND;
    char label[96];
    int q, w, k, i, j, r, t;
    for (q = 0; q < 3; q++)
        for (w = 0; w < (int)(sizeof(ws) / sizeof(ws[0])); w++)
            for (k = 0; k < 81; k++) {
                HPEN pen = ExtCreatePen(flat, ws[w], &lb, 0, NULL);
                int dx = quad[q][0] * (k <= 40 ? 40 : k - 41), dy = quad[q][1] * (k <= 40 ? k : 40);
                POINT pts[2] = {{100, 100}, {100 + dx, 100 + dy}};
                sprintf(label, "side1103 %d %d,%d :", ws[w], dx, dy);
                line1103(h, pen, NULL, pts, 2, label);
                DeleteObject(pen);
            }
    for (i = 0; i < (int)(sizeof(radii) / sizeof(radii[0])); i++)
        for (j = 0; j < (int)(sizeof(fdirs) / sizeof(fdirs[0])); j++)
            for (r = 0; r < 4; r++) {
                HPEN pen = ExtCreatePen(flat, 16, &lb, 0, NULL);
                XFORM x = {radii[i] / 128.0f, 0, 0, radii[i] / 128.0f, 100, 100};
                /* the direction turned r quarter turns */
                int dx = fdirs[j].x, dy = fdirs[j].y, s;
                POINT pts[2] = {{0, 0}, {0, 0}};
                for (s = 0; s < r; s++) {
                    int o = dx;
                    dx = -dy;
                    dy = o;
                }
                pts[1].x = (int)(dx / x.eM11);
                pts[1].y = (int)(dy / x.eM22);
                sprintf(label, "frac1103 %d %d,%d :", radii[i], dx, dy);
                line1103(h, pen, &x, pts, 2, label);
                DeleteObject(pen);
            }
    for (w = 0; w < 2; w++)
        for (i = 0; i < (int)(sizeof(offs) / sizeof(offs[0])); i++)
            for (j = 0; j < (int)(sizeof(fdirs) / sizeof(fdirs[0])); j++)
                for (r = 0; r < 4; r += (j % 2) + 1) {
                    HPEN pen = ExtCreatePen(flat, w ? 8 : 3, &lb, 0, NULL);
                    XFORM x = {1, 0, 0, 1, 100 + offs[i].x / 16.0f, 100 + offs[i].y / 16.0f};
                    int dx = fdirs[j].x, dy = fdirs[j].y, s;
                    POINT pts[2] = {{0, 0}, {0, 0}};
                    for (s = 0; s < r; s++) {
                        int o = dx;
                        dx = -dy;
                        dy = o;
                    }
                    pts[1].x = dx;
                    pts[1].y = dy;
                    sprintf(label, "at1103 %d %ld,%ld %d,%d :", w ? 8 : 3, offs[i].x, offs[i].y, dx, dy);
                    line1103(h, pen, &x, pts, 2, label);
                    DeleteObject(pen);
                }
    for (t = 0; t < 2; t++)
        for (w = 0; w < (t ? 2 : (int)(sizeof(tw) / sizeof(tw[0]))); w++)
            for (i = 0; i < (int)(sizeof(d1s) / sizeof(d1s[0])); i++)
                for (j = 0; j < 4; j++)
                    for (r = 0; r < 4; r++) {
                        int width = t ? pw[w] : tw[w];
                        HPEN pen = t ? CreatePen(PS_SOLID, width, 0) : ExtCreatePen(flat, width, &lb, 0, NULL);
                        int dx = d2s[j].x, dy = d2s[j].y, s;
                        POINT pts[3] = {{100, 100}, {100, 100}, {100, 100}};
                        for (s = 0; s < r; s++) {
                            int o = dx;
                            dx = -dy;
                            dy = o;
                        }
                        pts[0].x -= d1s[i].x;
                        pts[0].y -= d1s[i].y;
                        pts[2].x += dx;
                        pts[2].y += dy;
                        sprintf(label, "%s %d %ld,%ld 100,100 %ld,%ld :", t ? "turnpen1103" : "turn1103", width, pts[0].x,
                            pts[0].y, pts[2].x, pts[2].y);
                        line1103(h, pen, NULL, pts, 3, label);
                        DeleteObject(pen);
                    }
}

/* ------------------------------------------------- round caps1104 */

/* The lit pixels of the canvas on one line: "x,y x,y ...", row by row. */
static void pixels(DWORD *b)
{
    int x, y, n = 0;
    GdiFlush();
    for (y = 0; y < ch; y++)
        for (x = 0; x < cw; x++)
            if ((b[y * cw + x] & 0xFFFFFF) != 0xFFFFFF) {
                printf(" %d,%d", x, y);
                n++;
            }
    if (!n)
        printf(" -");
    printf("\n");
}

/* "line1104" (#1104): one-pixel lines (CreatePen 0) as pixels.
   "six1104 X0,Y0 X1,Y1 :": a Polyline between two points given in
   sixteenths of a pixel (a world transform of 1/16): from each of the
   256 places in pixel (20,20) along 16 directions 2.5 pixels long and
   4 short ones.
   "whole1104 X0,Y0 X1,Y1 :": LineTo between whole pixels in MM_TEXT,
   from (20,20) to every point up to 9 away.
   "dot1104 STYLE X0,Y0 X1,Y1 :": the same with a PS_DOT (2), PS_DASH
   (1) or PS_ALTERNATE (8, cosmetic ExtCreatePen) pen.
   "move1104 CALL FX,FY :": a line from 2,3 to 9,3 and on to 9,8 on a
   new DC under a world transform that only moves it FX,FY sixteenths,
   drawn by LineTo, PolylineTo, Polyline, or MoveToEx and LineTo in a
   path stroked by StrokePath; "used" after the DC had a scaling
   transform, "compat" back in GM_COMPATIBLE after the move was set
   (the identity then).
   "pen1104 RX,RY FX,FY :" the outline WidenPath makes of a Polyline
   0,0 256,0 256,256 with CreatePen 1 under a world transform scaling by
   RX/256 and RY/256 (a pen with radii of RX/32 and RY/32 sixteenths,
   the points whole pixels) and moving by 100 pixels and FX,FY
   sixty-fourths of a pixel. */
static void run_line1104(void)
{
    static const POINT dirs[] = {{40, 0}, {40, 13}, {40, 40}, {13, 40}, {0, 40}, {-13, 40}, {-40, 40}, {-40, 13},
        {-40, 0}, {-40, -13}, {-40, -40}, {-13, -40}, {0, -40}, {13, -40}, {40, -40}, {40, -13},
        {5, 3}, {-7, 2}, {8, -8}, {0, -11}};
    static const POINT dots[][2] = {{{1, 16}, {13, 19}}, {{13, 19}, {1, 16}}, {{3, 2}, {6, 30}}, {{6, 30}, {3, 2}},
        {{2, 2}, {30, 2}}, {{30, 30}, {2, 2}}, {{30, 5}, {4, 16}}, {{4, 40}, {17, 9}}};
    static const int styles[] = {PS_DOT, PS_DASH, 8};
    static const POINT moves[] = {{8, 8}, {4, 12}, {15, 15}, {-4, -4}, {-8, 9}, {16, 0}, {1, 1}};
    static const char *calls[] = {"lineto", "polylineto", "polyline", "path", "used", "compat"};
    static const int grid_r[] = {267, 326, 397, 470, 547, 656, 810, 979};
    XFORM id = {1, 0, 0, 1, 0, 0};
    XFORM six = {1 / 16.0f, 0, 0, 1 / 16.0f, 0, 0};
    HPEN pen, old;
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    int fx, fy, k, dx, dy, s, c, i, j, r;
    char label[96];
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    pen = CreatePen(PS_SOLID, 0, 0);
    old = SelectObject(dc, pen);
    for (k = 0; k < (int)(sizeof(dirs) / sizeof(dirs[0])); k++)
        for (fy = 0; fy < 16; fy++)
            for (fx = 0; fx < 16; fx++) {
                POINT pts[2];
                pts[0].x = 320 + fx; pts[0].y = 320 + fy;
                pts[1].x = pts[0].x + dirs[k].x; pts[1].y = pts[0].y + dirs[k].y;
                clear();
                SetGraphicsMode(dc, GM_ADVANCED);
                SetWorldTransform(dc, &six);
                Polyline(dc, pts, 2);
                SetWorldTransform(dc, &id);
                SetGraphicsMode(dc, GM_COMPATIBLE);
                printf("six1104 %ld,%ld %ld,%ld :", pts[0].x, pts[0].y, pts[1].x, pts[1].y);
                pixels(bits);
            }
    SelectObject(dc, old);
    DeleteDC(dc);
    /* A DC that never had a world transform. */
    dc = canvas(CW, CH, &bits, 32);
    old = SelectObject(dc, pen);
    for (dy = -9; dy <= 9; dy++)
        for (dx = -9; dx <= 9; dx++) {
            clear();
            MoveToEx(dc, 20, 20, NULL);
            LineTo(dc, 20 + dx, 20 + dy);
            printf("whole1104 20,20 %d,%d :", 20 + dx, 20 + dy);
            pixels(bits);
        }
    SelectObject(dc, old);
    for (s = 0; s < 3; s++)
        for (k = 0; k < (int)(sizeof(dots) / sizeof(dots[0])); k++) {
            HPEN dp = styles[s] == 8 ? ExtCreatePen(PS_COSMETIC | PS_ALTERNATE, 1, &lb, 0, NULL) : CreatePen(styles[s], 1, 0);
            HPEN o = SelectObject(dc, dp);
            int bk = SetBkMode(dc, TRANSPARENT);
            clear();
            MoveToEx(dc, dots[k][0].x, dots[k][0].y, NULL);
            LineTo(dc, dots[k][1].x, dots[k][1].y);
            printf("dot1104 %d %ld,%ld %ld,%ld :", styles[s], dots[k][0].x, dots[k][0].y, dots[k][1].x, dots[k][1].y);
            pixels(bits);
            SetBkMode(dc, bk);
            SelectObject(dc, o);
            DeleteObject(dp);
        }
    DeleteDC(dc);
    for (c = 0; c < 6; c++)
        for (k = 0; k < (int)(sizeof(moves) / sizeof(moves[0])); k++) {
            XFORM x = {1, 0, 0, 1, moves[k].x / 16.0f, moves[k].y / 16.0f};
            POINT pts[3] = {{2, 3}, {9, 3}, {9, 8}};
            dc = canvas(CW, CH, &bits, 32);
            old = SelectObject(dc, pen);
            clear();
            SetGraphicsMode(dc, GM_ADVANCED);
            if (c == 4) {
                XFORM twice = {2, 0, 0, 2, 0, 0};
                SetWorldTransform(dc, &twice);
            }
            SetWorldTransform(dc, &x);
            if (c == 5)
                SetGraphicsMode(dc, GM_COMPATIBLE); /* fails while the transform is set */
            if (c == 2)
                Polyline(dc, pts, 3);
            else if (c == 1) {
                MoveToEx(dc, 2, 3, NULL);
                PolylineTo(dc, pts + 1, 2);
            } else {
                if (c == 3)
                    BeginPath(dc);
                MoveToEx(dc, 2, 3, NULL);
                LineTo(dc, 9, 3);
                LineTo(dc, 9, 8);
                if (c == 3) {
                    EndPath(dc);
                    StrokePath(dc);
                }
            }
            SetWorldTransform(dc, &id);
            SetGraphicsMode(dc, GM_COMPATIBLE);
            printf("move1104 %s %ld,%ld :", calls[c], moves[k].x, moves[k].y);
            pixels(bits);
            SelectObject(dc, old);
            DeleteDC(dc);
        }
    DeleteObject(pen);
    /* Pens whose radii are not whole sixteenths. */
    dc = canvas(CW, CH, &bits, 32);
    pen = CreatePen(PS_SOLID, 1, 0);
    for (r = 256; r <= 1920; r += 2) {
        XFORM x = {r / 256.0f, 0, 0, r / 256.0f, 100, 100};
        POINT pts[3] = {{0, 0}, {256, 0}, {256, 256}};
        sprintf(label, "pen1104 %d,%d 0,0 :", r, r);
        line1103(dc, pen, &x, pts, 3, label);
    }
    for (i = 0; i < 8; i++)
        for (j = 0; j < 8; j++) {
            XFORM x = {grid_r[i] / 256.0f, 0, 0, grid_r[j] / 256.0f, 100, 100};
            POINT pts[3] = {{0, 0}, {256, 0}, {256, 256}};
            if (i == j)
                continue;
            sprintf(label, "pen1104 %d,%d 0,0 :", grid_r[i], grid_r[j]);
            line1103(dc, pen, &x, pts, 3, label);
        }
    for (i = 0; i < 2; i++)
        for (r = -20; r <= 20; r++) {
            int rx = i ? 397 : 397 + r, ry = i ? 267 + r : 267;
            XFORM x = {rx / 256.0f, 0, 0, ry / 256.0f, 100, 100};
            POINT pts[3] = {{0, 0}, {256, 0}, {256, 256}};
            sprintf(label, "pen1104 %d,%d 0,0 :", rx, ry);
            line1103(dc, pen, &x, pts, 3, label);
        }
    for (k = 0; k < 3; k++)
        for (fy = 0; fy < 4; fy++)
            for (fx = 0; fx < 4; fx++) {
                static const int rs[3][2] = {{397, 267}, {400, 400}, {547, 326}};
                XFORM x = {rs[k][0] / 256.0f, 0, 0, rs[k][1] / 256.0f, 100 + fx / 64.0f, 100 + fy / 64.0f};
                POINT pts[3] = {{0, 0}, {256, 0}, {256, 256}};
                if (!fx && !fy)
                    continue;
                sprintf(label, "pen1104 %d,%d %d,%d :", rs[k][0], rs[k][1], fx, fy);
                line1103(dc, pen, &x, pts, 3, label);
            }
    DeleteObject(pen);
    DeleteDC(dc);
}

/* ------------------------------------------------- round caps1195 */

/* A path of one PolyBezier or Polyline whose points are sixteenths (a
   world transform of 1/16, the pen 16 times as wide): the path as
   recorded and WidenPath's outline, both in sixteenths. */
static void curve1195(HDC h, HPEN pen, const POINT *pts, int n, int bezier, const char *label)
{
    XFORM id = {1, 0, 0, 1, 0, 0};
    XFORM six = {1 / 16.0f, 0, 0, 1 / 16.0f, 0, 0};
    HPEN old = SelectObject(h, pen);
    int i;
    printf("%s", label);
    for (i = 0; i < n; i++)
        printf(" %ld,%ld", pts[i].x, pts[i].y);
    printf("\n");
    SetGraphicsMode(h, GM_ADVANCED);
    SetWorldTransform(h, &six);
    BeginPath(h);
    if (bezier)
        PolyBezier(h, pts, n);
    else
        Polyline(h, pts, n);
    EndPath(h);
    path_points(h, "path16", 16, 1);
    WidenPath(h);
    outline16(h, "outline16");
    AbortPath(h);
    SetWorldTransform(h, &id);
    SetGraphicsMode(h, GM_COMPATIBLE);
    SelectObject(h, old);
}

/* "cap1195" (#1195): square caps at the ends of Béziers and of lines
   between points in sixteenths, square-capped arcs, and a Bézier whose
   end runs along an edge of an elliptical pen's polygon, mirrored and
   reversed. */
static void run_cap1195(void)
{
    static const POINT curves[][4] = {
        {{668, 261}, {614, 217}, {533, 192}, {448, 192}},
        {{160, 384}, {160, 446}, {205, 504}, {280, 540}},
        {{448, 192}, {533, 192}, {614, 217}, {668, 261}},
        {{280, 540}, {205, 504}, {160, 446}, {160, 384}},
        {{320, 320}, {374, 364}, {428, 408}, {482, 452}},
        {{668, 261}, {641, 239}, {533, 192}, {448, 192}},
        {{668, 261}, {560, 173}, {533, 192}, {448, 192}},
        {{668, 261}, {506, 129}, {533, 192}, {448, 192}},
        {{668, 261}, {614, 217}, {560, 150}, {448, 192}},
        {{668, 261}, {614, 217}, {500, 230}, {448, 192}},
        {{668, 261}, {614, 217}, {614, 100}, {448, 192}},
        {{668, 261}, {614, 217}, {533, 192}, {300, 192}},
        {{668, 261}, {614, 217}, {533, 192}, {560, 120}},
        {{671, 266}, {617, 222}, {536, 197}, {451, 197}},
        {{684, 277}, {630, 233}, {549, 208}, {464, 208}},
        {{668, 261}, {560, 173}, {398, 123}, {228, 123}},
        {{668, 261}, {641, 239}, {601, 227}, {558, 227}},
        {{320, 320}, {320, 260}, {380, 200}, {440, 200}},
        {{320, 320}, {360, 280}, {440, 280}, {480, 320}},
        {{100, 500}, {200, 100}, {500, 800}, {700, 300}},
        {{96, 480}, {208, 80}, {400, 672}, {544, 240}},
        {{331, 507}, {349, 470}, {402, 455}, {441, 468}},
    };
    static const POINT ldirs[] = {{54, 44}, {75, 36}, {-54, -44}, {98, 51}, {37, 91}, {200, 10}, {13, 7}, {640, 16},
        {-100, 300}, {160, 160}, {588, -619}, {-75, -36}, {81, 66}, {300, -20}, {-7, 13}, {480, 320}};
    static const POINT lfrom[] = {{320, 320}, {323, 331}, {80, 880}};
    static const POINT arcs[][4] = {
        {{10, 12}, {47, 37}, {47, 30}, {20, 5}},
        {{8, 8}, {50, 40}, {10, 10}, {50, 45}},
        {{5, 5}, {58, 30}, {58, 20}, {5, 25}},
        {{20, 6}, {40, 56}, {40, 10}, {22, 50}},
        {{10, 10}, {50, 50}, {50, 12}, {12, 48}},
        {{10, 10}, {50, 50}, {30, 0}, {0, 30}},
    };
    /* 5,20 10,3 20,28 27,10 in the 1.25 by 1.5 mapping ends along an
       edge of the 6-wide pen's polygon: its mirror images, and each
       backwards. */
    static const POINT ties[][4] = {
        {{5, 20}, {10, 3}, {20, 28}, {27, 10}},
        {{27, 10}, {20, 28}, {10, 3}, {5, 20}},
        {{27, 20}, {22, 3}, {12, 28}, {5, 10}},
        {{5, 10}, {12, 28}, {22, 3}, {27, 20}},
        {{5, 10}, {10, 27}, {20, 2}, {27, 20}},
        {{27, 20}, {20, 2}, {10, 27}, {5, 10}},
        {{27, 10}, {22, 27}, {12, 2}, {5, 20}},
        {{5, 20}, {12, 2}, {22, 27}, {27, 10}},
    };
    static const SETUP plain = {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0};
    static const SETUP mapped = {"map1.25,1.5", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 5, 6, 0};
    static const int ws[] = {3, 6, 8, 16};
    static const int aw[] = {3, 5, 8};
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    DWORD square = PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_MITER;
    HDC h = canvas(64, 64, &bits, 32);
    char label[96];
    int w, k, f, p;
    for (w = 0; w < 4; w++) {
        HPEN pen = ExtCreatePen(square, 16 * ws[w], &lb, 0, NULL);
        for (k = 0; k < (int)(sizeof(curves) / sizeof(curves[0])); k++) {
            sprintf(label, "sq1195 %d", ws[w]);
            curve1195(h, pen, curves[k], 4, 1, label);
        }
        for (f = 0; f < 3; f++)
            for (k = 0; k < (int)(sizeof(ldirs) / sizeof(ldirs[0])); k++) {
                POINT pts[2];
                pts[0] = lfrom[f];
                pts[1].x = pts[0].x + ldirs[k].x;
                pts[1].y = pts[0].y + ldirs[k].y;
                sprintf(label, "sqline1195 %d", ws[w]);
                curve1195(h, pen, pts, 2, 0, label);
            }
        DeleteObject(pen);
    }
    DeleteDC(h);
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (w = 0; w < 3; w++) {
        HPEN pen = jpen(4, aw[w]);
        for (k = 0; k < (int)(sizeof(arcs) / sizeof(arcs[0])); k++)
            one_shape(&plain, jpens[4].name, pen, aw[w], G_ARC, arcs[k], 0);
        DeleteObject(pen);
    }
    for (p = 0; p < 2; p++) {
        HPEN pen = jpen(p, 6);
        for (k = 0; k < (int)(sizeof(ties) / sizeof(ties[0])); k++)
            one_shape(&mapped, jpens[p].name, pen, 6, G_BEZIER, ties[k], 0);
        DeleteObject(pen);
    }
}

/* "arc1195" (#1195): what decides a square cap's place at an arc's end:
   the arc's Béziers given to PolyBezier, arcs in GM_ADVANCED, short
   Béziers and lines between whole pixels in both modes, and a circle's
   arcs from every fifteen degrees. */
static void run_arc1195(void)
{
    static const POINT polys[][10] = {
        {{668, 261}, {614, 217}, {533, 192}, {448, 192}, {288, 192}, {160, 278}, {160, 384}, {160, 446}, {205, 504}, {280, 540}},
        {{704, 263}, {645, 198}, {560, 160}, {472, 160}, {299, 160}, {160, 300}, {160, 472}, {160, 555}, {193, 634}, {251, 693}},
    };
    static const POINT quarter[4] = {{472, 160}, {300, 160}, {160, 300}, {160, 472}};
    static const POINT arcs[][4] = {
        {{10, 12}, {47, 37}, {47, 14}, {12, 40}},
        {{10, 12}, {47, 37}, {47, 30}, {20, 5}},
        {{8, 8}, {50, 40}, {10, 10}, {50, 45}},
        {{5, 5}, {58, 30}, {58, 20}, {5, 25}},
        {{20, 6}, {40, 56}, {40, 10}, {22, 50}},
        {{10, 10}, {50, 50}, {50, 12}, {12, 48}},
        {{10, 10}, {50, 50}, {30, 0}, {0, 30}},
    };
    static const POINT beziers[][4] = {
        {{20, 20}, {22, 18}, {30, 16}, {40, 16}},
        {{20, 20}, {21, 20}, {30, 25}, {40, 40}},
        {{40, 16}, {30, 16}, {22, 18}, {20, 20}},
        {{20, 20}, {20, 23}, {24, 30}, {30, 32}},
        {{10, 10}, {13, 14}, {30, 10}, {40, 30}},
    };
    static const POINT lines[][3] = {
        {{20, 20}, {23, 22}, {40, 25}},
        {{20, 20}, {21, 20}, {30, 30}},
        {{30, 30}, {29, 27}, {20, 10}},
        {{20, 20}, {20, 21}, {30, 30}},
        {{20, 20}, {22, 23}, {22, 40}},
    };
    static const SETUP plain = {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0};
    static const SETUP advanced = {"advanced", 1, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0};
    static const int ws[] = {3, 5, 8};
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    DWORD square = PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_MITER;
    HDC h = canvas(64, 64, &bits, 32);
    char label[96];
    int w, k, m;
    for (w = 0; w < 3; w++) {
        HPEN pen = ExtCreatePen(square, 16 * ws[w], &lb, 0, NULL);
        sprintf(label, "sq1195 %d", ws[w]);
        for (k = 0; k < 2; k++)
            curve1195(h, pen, polys[k], 10, 1, label);
        curve1195(h, pen, quarter, 4, 1, label);
        DeleteObject(pen);
    }
    DeleteDC(h);
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (w = 0; w < 3; w += 2) {
        HPEN pen = jpen(4, ws[w]);
        for (k = 0; k < (int)(sizeof(arcs) / sizeof(arcs[0])); k++)
            one_shape(&advanced, jpens[4].name, pen, ws[w], G_ARC, arcs[k], 0);
        for (m = 0; m < 2; m++) {
            for (k = 0; k < (int)(sizeof(beziers) / sizeof(beziers[0])); k++)
                one_shape(m ? &advanced : &plain, jpens[4].name, pen, ws[w], G_BEZIER, beziers[k], 0);
            for (k = 0; k < (int)(sizeof(lines) / sizeof(lines[0])); k++)
                one_shape(m ? &advanced : &plain, jpens[4].name, pen, ws[w], G_POLYLINE, lines[k], 0);
        }
        DeleteObject(pen);
    }
    for (w = 0; w < 3; w += 2) {
        HPEN pen = jpen(4, ws[w]);
        for (k = 0; k < 24; k++) {
            double a = k * 15 * 3.14159265358979 / 180, b = (k * 15 + 130) * 3.14159265358979 / 180;
            POINT p[4] = {{10, 10}, {50, 50}, {0, 0}, {0, 0}};
            p[2].x = 30 + (LONG)floor(25 * cos(a) + 0.5); p[2].y = 30 - (LONG)floor(25 * sin(a) + 0.5);
            p[3].x = 30 + (LONG)floor(25 * cos(b) + 0.5); p[3].y = 30 - (LONG)floor(25 * sin(b) + 0.5);
            one_shape(&plain, jpens[4].name, pen, ws[w], G_ARC, p, 0);
        }
        DeleteObject(pen);
    }
}

/* "tiny1195" (#1195): square caps where the line's whole-pixel part is
   nothing (the ends of very small arcs), and under world transforms and
   a mapping. */
static void run_tiny1195(void)
{
    static const POINT boxes[] = {{3, 2}, {4, 3}, {5, 5}, {6, 4}, {2, 2}, {8, 3}, {3, 8}, {7, 7}, {10, 6}};
    static const SETUP plain = {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0};
    static const SETUP setups[] = {
        {"world1+0.25,0.5", 1, {1, 0, 0, 1, 0.25f, 0.5f}, 0, 0, 0, 0, 0},
        {"world1.5", 1, {1.5f, 0, 0, 1.5f, 0, 0}, 0, 0, 0, 0, 0},
        {"world2,1.25", 1, {2, 0, 0, 1.25f, 0, 0}, 0, 0, 0, 0, 0},
        {"map1.25,1.5", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 5, 6, 0},
    };
    static const POINT arcs[2][4] = {
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}},
        {{5, 5}, {25, 25}, {25, 7}, {7, 23}},
    };
    static const POINT bez[4] = {{5, 20}, {10, 3}, {20, 28}, {27, 10}};
    static const POINT line[3] = {{5, 6}, {8, 8}, {27, 10}};
    static const int ws[] = {3, 8};
    int w, k, s;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (w = 0; w < 2; w++) {
        HPEN pen = jpen(4, ws[w]);
        for (k = 0; k < (int)(sizeof(boxes) / sizeof(boxes[0])); k++) {
            POINT p[4];
            p[0].x = 20; p[0].y = 20;
            p[1].x = 20 + boxes[k].x; p[1].y = 20 + boxes[k].y;
            p[2].x = p[1].x + 5; p[2].y = 15;
            p[3].x = 15; p[3].y = p[1].y + 5;
            one_shape(&plain, jpens[4].name, pen, ws[w], G_ARC, p, 0);
            p[2].x = 15; p[2].y = 15;
            p[3].x = p[1].x + 5; p[3].y = p[1].y + 5;
            one_shape(&plain, jpens[4].name, pen, ws[w], G_ARC, p, 0);
        }
        DeleteObject(pen);
    }
    for (s = 0; s < 4; s++)
        for (w = 0; w < 2; w++) {
            HPEN pen = jpen(4, ws[w]);
            one_shape(&setups[s], jpens[4].name, pen, ws[w], G_ARC, arcs[0], 0);
            one_shape(&setups[s], jpens[4].name, pen, ws[w], G_ARC, arcs[1], 0);
            one_shape(&setups[s], jpens[4].name, pen, ws[w], G_BEZIER, bez, 0);
            one_shape(&setups[s], jpens[4].name, pen, ws[w], G_POLYLINE, line, 0);
            DeleteObject(pen);
        }
}

/* ------------------------------------------------- round caps1196 */

/* "rect1196" (#1196): Rectangle with wide pens, the one shape Windows
   does not draw as its widened path: CreatePen's solid and
   PS_INSIDEFRAME pens, ExtCreatePen's geometric ones with each join and
   cap, geometric PS_INSIDEFRAME pens and wide dashed ones, 2 to 12
   wide, boxes large, small, given backwards, narrower than the pen and
   tiny, with and without a brush, clockwise, under world transforms (a
   turn among them) and in a mapping. */
static void run_rect1196(void)
{
    static const SETUP plain = {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0};
    static const SETUP setups[] = {
        {"clockwise", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 1},
        {"advanced", 1, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0},
        {"world1.5", 1, {1.5f, 0, 0, 1.5f, 0, 0}, 0, 0, 0, 0, 0},
        {"world1+0.25,0.5", 1, {1, 0, 0, 1, 0.25f, 0.5f}, 0, 0, 0, 0, 0},
        {"world2,1.25", 1, {2, 0, 0, 1.25f, 0, 0}, 0, 0, 0, 0, 0},
        {"rot30", 1, {0.866025f, 0.5f, -0.5f, 0.866025f, 16, 0}, 0, 0, 0, 0, 0},
        {"map1.25,1.5", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 5, 6, 0},
    };
    static const struct { const char *name; DWORD style; int create; } pens[] = {
        {"pen", PS_SOLID, 1},
        {"inside", PS_INSIDEFRAME, 1},
        {"cdash", PS_DASH, 1},
        {"miter", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_MITER, 0},
        {"bevel", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_BEVEL, 0},
        {"roundj", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_ROUND, 0},
        {"square", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_MITER, 0},
        {"roundr", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 0},
        {"insidem", PS_GEOMETRIC | PS_INSIDEFRAME | PS_ENDCAP_FLAT | PS_JOIN_MITER, 0},
        {"insideb", PS_GEOMETRIC | PS_INSIDEFRAME | PS_ENDCAP_FLAT | PS_JOIN_BEVEL, 0},
        {"insidej", PS_GEOMETRIC | PS_INSIDEFRAME | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 0},
    };
    static const struct { const char *name; DWORD style; } dpens[] = {
        {"dash-flat", PS_GEOMETRIC | PS_DASH | PS_ENDCAP_FLAT | PS_JOIN_MITER},
        {"dot-round", PS_GEOMETRIC | PS_DOT | PS_ENDCAP_ROUND | PS_JOIN_ROUND},
        {"dashdot-square", PS_GEOMETRIC | PS_DASHDOT | PS_ENDCAP_SQUARE | PS_JOIN_BEVEL},
    };
    static const POINT boxes[][2] = {
        {{10, 12}, {41, 33}},
        {{6, 7}, {26, 22}},
        {{20, 10}, {24, 50}},
        {{41, 33}, {10, 12}},
        {{20, 20}, {22, 22}},
        {{10, 12}, {11, 40}},
    };
    static const int widths[] = {2, 3, 4, 5, 6, 7, 8, 12};
    static const int some[] = {0, 3, 5};
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    int p, w, k, s;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (p = 0; p < (int)(sizeof(pens) / sizeof(pens[0])); p++)
        for (w = 0; w < 8; w++) {
            HPEN pen = pens[p].create ? CreatePen(pens[p].style, widths[w], 0) : ExtCreatePen(pens[p].style, widths[w], &lb, 0, NULL);
            if (!pen)
                printf("pen1196 %s %d failed %lu\n", pens[p].name, widths[w], GetLastError());
            else
                for (k = 0; k < 6; k++)
                    one_shape(&plain, pens[p].name, pen, widths[w], G_RECTANGLE, boxes[k], k < 3);
            DeleteObject(pen);
        }
    for (s = 0; s < (int)(sizeof(setups) / sizeof(setups[0])); s++)
        for (p = 0; p < 3; p++)
            for (w = 1; w < 7; w += 3) {
                int q = p == 0 ? 0 : p == 1 ? 1 : 5;
                HPEN pen = pens[q].create ? CreatePen(pens[q].style, widths[w], 0) : ExtCreatePen(pens[q].style, widths[w], &lb, 0, NULL);
                for (k = 0; k < 2; k++)
                    one_shape(&setups[s], pens[q].name, pen, widths[w], G_RECTANGLE, boxes[k], k == 0);
                DeleteObject(pen);
            }
    for (p = 0; p < 3; p++)
        for (w = 0; w < 3; w++) {
            HPEN pen = ExtCreatePen(dpens[p].style, widths[some[w] + 1], &lb, 0, NULL);
            one_shape(&plain, dpens[p].name, pen, widths[some[w] + 1], G_RECTANGLE, boxes[0], 1);
            DeleteObject(pen);
        }
}

/* "inside1234" (#1234): where a PS_INSIDEFRAME pen moves a shape's box
   in under a world transform that turns or shears: the path of
   Rectangle, Ellipse and RoundRect in sixteenths, with CreatePen's
   PS_INSIDEFRAME pens 1 to 12 wide (and the 1-wide solid pen's box for
   reference), both arc directions. */
static void run_inside1234(void)
{
    static const struct { const char *name; XFORM x; } xfs[] = {
        {"rot30", {0.866025f, 0.5f, -0.5f, 0.866025f, 16, 0}},
        {"rot45", {0.70710678f, 0.70710678f, -0.70710678f, 0.70710678f, 40.25f, 3.5f}},
        {"rot120", {-0.5f, 0.866025f, -0.866025f, -0.5f, 70, 20}},
        {"shear", {1, 0, 0.5f, 1, 0, 0}},
        {"rot30x1.5", {1.299038f, 0.75f, -0.75f, 1.299038f, 20, 0}},
        {"rot20", {0.9396926f, 0.3420201f, -0.3420201f, 0.9396926f, 12.5f, 0.75f}},
    };
    static const POINT boxes[][3] = {
        {{10, 12}, {41, 33}, {10, 8}},
        {{6, 7}, {26, 22}, {7, 9}},
        {{5, 9}, {38, 20}, {12, 6}},
        {{12, 5}, {23, 37}, {5, 11}},
        {{8, 8}, {29, 29}, {9, 9}},
        {{4, 6}, {43, 41}, {16, 14}},
    };
    static const int kinds[] = {G_RECTANGLE, G_ELLIPSE, G_ROUNDRECT};
    int s, d, w, k, f, i;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (s = 0; s < (int)(sizeof(xfs) / sizeof(xfs[0])); s++)
        for (d = 0; d < 2; d++)
            for (w = 0; w <= 12; w++) {
                HPEN pen = w ? CreatePen(PS_INSIDEFRAME, w, 0) : CreatePen(PS_SOLID, 1, 0);
                SelectObject(dc, pen);
                SetGraphicsMode(dc, GM_ADVANCED);
                SetWorldTransform(dc, &xfs[s].x);
                SetArcDirection(dc, d ? AD_CLOCKWISE : AD_COUNTERCLOCKWISE);
                for (k = 0; k < (int)(sizeof(boxes) / sizeof(boxes[0])); k++)
                    for (f = 0; f < 3; f++) {
                        printf("inside1234 %s %s %s %d %s", xfs[s].name, d ? "cw" : "ccw", w ? "inside" : "pen", w ? w : 1, gnames[kinds[f]]);
                        for (i = 0; i < gcount[kinds[f]]; i++)
                            printf(" %ld,%ld", boxes[k][i].x, boxes[k][i].y);
                        printf("\n");
                        BeginPath(dc);
                        figure1102(dc, kinds[f], boxes[k]);
                        EndPath(dc);
                        path_points(dc, "path16", 16, 0);
                        AbortPath(dc);
                    }
                unset1102(dc);
                SelectObject(dc, GetStockObject(BLACK_PEN));
                DeleteObject(pen);
            }
}

/* "inside1372" (#1372): whether a PS_INSIDEFRAME pen one device pixel
   wide (or thinner) moves a shape's box in without a turn, and how the
   pen's width is measured on the device when x and y scale differently:
   CreatePen's and ExtCreatePen's (geometric, flat, mitred)
   PS_INSIDEFRAME pens 0 to 5 wide and the solid pen 1 wide, Rectangle,
   Ellipse and RoundRect of three boxes, in MM_TEXT, GM_ADVANCED scales
   that keep the axes, flips, MM_ANISOTROPIC mappings, and scales uneven
   in x and y before and after a 30 degree turn, shears. Each case: the
   path in sixteenths, then the call drawn with a grey brush on a fresh
   DC: the count and box of the pen's black pixels and of the brush's
   grey ones. */
static void px_boxes(void)
{
    int x, y, k, n[2] = {0, 0}, l[2], t[2], r[2], b[2];
    GdiFlush();
    for (k = 0; k < 2; k++) {
        l[k] = cw; t[k] = ch; r[k] = -1; b[k] = -1;
    }
    for (y = 0; y < ch; y++)
        for (x = 0; x < cw; x++) {
            DWORD c = bits[y * cw + x] & 0xFFFFFF;
            k = c == 0 ? 0 : c == 0x808080 ? 1 : -1;
            if (k < 0)
                continue;
            n[k]++;
            if (x < l[k]) l[k] = x;
            if (y < t[k]) t[k] = y;
            if (x > r[k]) r[k] = x;
            if (y > b[k]) b[k] = y;
        }
    printf("  px");
    for (k = 0; k < 2; k++)
        if (n[k])
            printf(" %d %d %d %d %d", n[k], l[k], t[k], r[k] + 1, b[k] + 1);
        else
            printf(" 0 0 0 0 0");
    printf("\n");
}

static void run_inside1372(void)
{
    static const struct {
        const char *name;
        int advanced;
        XFORM x;
        int wex, wey, vex, vey, vox, voy; /* a mapping when wex is not 0 */
        int clockwise;
    } setups[] = {
        {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"textcw", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0, 0, 1},
        {"advanced", 1, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x2", 1, {2, 0, 0, 2, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x2y1", 1, {2, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x1y2", 1, {1, 0, 0, 2, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x3y2", 1, {3, 0, 0, 2, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x1.5", 1, {1.5f, 0, 0, 1.5f, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x0.5", 1, {0.5f, 0, 0, 0.5f, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x0.5y2", 1, {0.5f, 0, 0, 2, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x2y0.5", 1, {2, 0, 0, 0.5f, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"flipx", 1, {-1, 0, 0, 1, 60, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"flipy", 1, {1, 0, 0, -1, 0, 60}, 0, 0, 0, 0, 0, 0, 0},
        {"map2,1", 0, {1, 0, 0, 1, 0, 0}, 1, 1, 2, 1, 0, 0, 0},
        {"map1.5,2", 0, {1, 0, 0, 1, 0, 0}, 2, 2, 3, 4, 0, 0, 0},
        {"map0.5,1.5", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 2, 6, 0, 0, 0},
        {"map1,-1", 0, {1, 0, 0, 1, 0, 0}, 1, 1, 1, -1, 0, 60, 0},
        {"x2y1rot30", 1, {1.732051f, 1, -0.5f, 0.866025f, 55, 43}, 0, 0, 0, 0, 0, 0, 0},
        {"rot30x2y1", 1, {1.732051f, 0.5f, -1, 0.866025f, 65, 53}, 0, 0, 0, 0, 0, 0, 0},
        {"x0.5y2rot30", 1, {0.433013f, 0.25f, -1, 1.732051f, 91, 40}, 0, 0, 0, 0, 0, 0, 0},
        {"x2y0.5rot30", 1, {1.732051f, 1, -0.25f, 0.433013f, 50, 51}, 0, 0, 0, 0, 0, 0, 0},
        {"rot30x0.5y2", 1, {0.433013f, 1, -0.25f, 1.732051f, 76, 25}, 0, 0, 0, 0, 0, 0, 0},
        {"rot30x2y0.5", 1, {1.732051f, 0.25f, -1, 0.433013f, 65, 66}, 0, 0, 0, 0, 0, 0, 0},
        {"x1.5y0.8rot30", 1, {1.299038f, 0.75f, -0.4f, 0.69282f, 62, 51}, 0, 0, 0, 0, 0, 0, 0},
        {"x0.8y1.5rot30", 1, {0.69282f, 0.4f, -0.75f, 1.299038f, 81, 46}, 0, 0, 0, 0, 0, 0, 0},
        {"shear", 1, {1, 0, 0.5f, 1, 50, 60}, 0, 0, 0, 0, 0, 0, 0},
        {"sheary", 1, {1, 0.5f, 0, 1, 60, 50}, 0, 0, 0, 0, 0, 0, 0},
        /* where a pen stops being one pixel wide */
        {"x1.25", 1, {1.25f, 0, 0, 1.25f, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x1.375", 1, {1.375f, 0, 0, 1.375f, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x1.45", 1, {1.45f, 0, 0, 1.45f, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"x1.49", 1, {1.49f, 0, 0, 1.49f, 0, 0}, 0, 0, 0, 0, 0, 0, 0},
        {"shear0.8", 1, {1, 0, 0.8f, 1, 20, 20}, 0, 0, 0, 0, 0, 0, 0},
        {"shear0.9", 1, {1, 0, 0.9f, 1, 20, 20}, 0, 0, 0, 0, 0, 0, 0},
        {"shear1", 1, {1, 0, 1, 1, 20, 20}, 0, 0, 0, 0, 0, 0, 0},
        {"sheary0.9", 1, {1, 0.9f, 0, 1, 20, 20}, 0, 0, 0, 0, 0, 0, 0},
        {"map1.25", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 5, 5, 0, 0, 0},
        {"map1.375", 0, {1, 0, 0, 1, 0, 0}, 8, 8, 11, 11, 0, 0, 0},
        {"map1.45", 0, {1, 0, 0, 1, 0, 0}, 20, 20, 29, 29, 0, 0, 0},
        {"map1.25,3", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 5, 12, 0, 0, 0},
        {"map3,0.5", 0, {1, 0, 0, 1, 0, 0}, 2, 2, 6, 1, 0, 0, 0},
        {"advmap0.5,2", 1, {1, 0, 0, 1, 0, 0}, 2, 2, 1, 4, 0, 0, 0},
        {"advmap2,0.5", 1, {1, 0, 0, 1, 0, 0}, 2, 2, 4, 1, 0, 0, 0},
        {"x0.5y2map2,0.5", 1, {0.5f, 0, 0, 2, 0, 0}, 2, 2, 4, 1, 0, 0, 0},
    };
    static const POINT boxes[][3] = {
        {{6, 7}, {26, 22}, {7, 9}},
        {{5, 9}, {30, 20}, {12, 6}},
        {{12, 5}, {23, 37}, {5, 11}},
    };
    static const int kinds[] = {G_RECTANGLE, G_ELLIPSE, G_ROUNDRECT};
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    HBRUSH grey = CreateSolidBrush(RGB(128, 128, 128));
    int s, p, w, k, f, i, pass;
    for (s = 0; s < (int)(sizeof(setups) / sizeof(setups[0])); s++)
        for (p = 0; p < 3; p++)
            for (w = p ? 0 : 1; w <= (p ? 5 : 1); w++) {
                const char *pname = p == 0 ? "pen" : p == 1 ? "inside" : "extinside";
                HPEN pen = p == 0 ? CreatePen(PS_SOLID, 1, 0) : p == 1 ? CreatePen(PS_INSIDEFRAME, w, 0)
                    : ExtCreatePen(PS_GEOMETRIC | PS_INSIDEFRAME | PS_ENDCAP_FLAT | PS_JOIN_MITER, w, &lb, 0, NULL);
                if (!pen) {
                    printf("inside1372 %s %s %d failed %lu\n", setups[s].name, pname, w, GetLastError());
                    continue;
                }
                for (k = 0; k < (int)(sizeof(boxes) / sizeof(boxes[0])); k++)
                    for (f = 0; f < 3; f++) {
                        printf("inside1372 %s %s %d %s", setups[s].name, pname, w, gnames[kinds[f]]);
                        for (i = 0; i < gcount[kinds[f]]; i++)
                            printf(" %ld,%ld", boxes[k][i].x, boxes[k][i].y);
                        printf("\n");
                        /* a fresh DC each time: one whose world transform
                           was ever set keeps a box's right and bottom
                           edges in GM_COMPATIBLE */
                        for (pass = 0; pass < 2; pass++) {
                            HDC d;
                            HBITMAP old;
                            cw = 160; ch = 160;
                            d = canvas(cw, ch, &bits, 32);
                            dc = d;
                            clear();
                            SelectObject(d, pen);
                            SelectObject(d, pass ? (HGDIOBJ)grey : GetStockObject(NULL_BRUSH));
                            if (setups[s].advanced) {
                                SetGraphicsMode(d, GM_ADVANCED);
                                SetWorldTransform(d, &setups[s].x);
                            }
                            if (setups[s].wex) {
                                map(d, MM_ANISOTROPIC, setups[s].wex, setups[s].wey, setups[s].vex, setups[s].vey);
                                SetViewportOrgEx(d, setups[s].vox, setups[s].voy, NULL);
                            }
                            SetArcDirection(d, setups[s].clockwise ? AD_CLOCKWISE : AD_COUNTERCLOCKWISE);
                            if (!pass) {
                                BeginPath(d);
                                figure1102(d, kinds[f], boxes[k]);
                                EndPath(d);
                                path_points(d, "path16", 16, 0);
                                AbortPath(d);
                            } else {
                                figure1102(d, kinds[f], boxes[k]);
                                px_boxes();
                            }
                            SelectObject(d, GetStockObject(BLACK_PEN));
                            SelectObject(d, GetStockObject(WHITE_BRUSH));
                            old = (HBITMAP)GetCurrentObject(d, OBJ_BITMAP);
                            DeleteDC(d);
                            DeleteObject(old);
                        }
                    }
                DeleteObject(pen);
            }
    DeleteObject(grey);
}

/* ------------------------------------------------- round dash1192 */

/* "dash1192" (#1192): dashed geometric pens. Each case is a figure drawn
   with a pen from ExtCreatePen (its whole style in hex, its width, its
   PS_USERSTYLE entries), then the same calls in a path: the path in
   sixteenths, WidenPath's outline in sixteenths, whether FillPath of it
   and StrokePath paint what the calls drew (and what they drew when
   not). */
typedef struct { DWORD style; int n; DWORD e[6]; } DPEN;
enum { D_POLYLINE, D_POLYGON, D_CLOSED, D_TWO, D_LINETO, D_BEZIER, D_ELLIPSE, D_ROUNDRECT, D_ARC, D_PIE, D_CHORD };
static const char *dnames[] = {"polyline", "polygon", "closed", "two", "lineto", "bezier", "ellipse", "roundrect", "arc", "pie", "chord"};

static void figure1192(HDC d, int kind, const POINT *p, int n)
{
    int i;
    switch (kind) {
    case D_POLYLINE: Polyline(d, p, n); break;
    case D_POLYGON: Polygon(d, p, n); break;
    case D_CLOSED:
        MoveToEx(d, p[0].x, p[0].y, NULL);
        for (i = 1; i < n; i++)
            LineTo(d, p[i].x, p[i].y);
        CloseFigure(d);
        break;
    case D_TWO:
        MoveToEx(d, p[0].x, p[0].y, NULL);
        for (i = 1; i < n / 2; i++)
            LineTo(d, p[i].x, p[i].y);
        MoveToEx(d, p[n / 2].x, p[n / 2].y, NULL);
        for (i = n / 2 + 1; i < n; i++)
            LineTo(d, p[i].x, p[i].y);
        break;
    case D_LINETO:
        MoveToEx(d, p[0].x, p[0].y, NULL);
        for (i = 1; i < n; i++)
            LineTo(d, p[i].x, p[i].y);
        break;
    case D_BEZIER: PolyBezier(d, p, n); break;
    case D_ELLIPSE: Ellipse(d, p[0].x, p[0].y, p[1].x, p[1].y); break;
    case D_ROUNDRECT: RoundRect(d, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y); break;
    case D_ARC: Arc(d, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y); break;
    case D_PIE: Pie(d, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y); break;
    case D_CHORD: Chord(d, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y); break;
    }
}

typedef struct { int kind, n; POINT p[8]; } DFIG;

static void one_dash(const SETUP *s, const DPEN *dp, int width, const DFIG *f)
{
    static DWORD drawn[CW * CH];
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    HPEN pen, old;
    int i;
    printf("dash1192 %s %lx:", s->name, dp->style);
    if (!dp->n)
        printf("-");
    for (i = 0; i < dp->n; i++)
        printf(i ? ",%lu" : "%lu", dp->e[i]);
    printf(" %d %s", width, dnames[f->kind]);
    for (i = 0; i < f->n; i++)
        printf(" %ld,%ld", f->p[i].x, f->p[i].y);
    printf("\n");
    SetLastError(0);
    pen = ExtCreatePen(dp->style, width, &lb, dp->n, dp->n ? dp->e : NULL);
    if (!pen) {
        printf("  pen failed %lu\n", GetLastError());
        return;
    }
    clear();
    SelectObject(dc, GetStockObject(NULL_BRUSH));
    old = SelectObject(dc, pen);
    setup1102(dc, s);
    figure1192(dc, f->kind, f->p, f->n);
    GdiFlush();
    memcpy(drawn, bits, sizeof(drawn));
    clear();
    BeginPath(dc);
    figure1192(dc, f->kind, f->p, f->n);
    EndPath(dc);
    path_points(dc, "path16", 16, 1);
    if (!WidenPath(dc))
        printf("  widen failed %lu\n", GetLastError());
    path_points(dc, "outline16", 16, 0);
    SelectObject(dc, GetStockObject(BLACK_BRUSH));
    SetPolyFillMode(dc, WINDING);
    FillPath(dc);
    if (same_as(drawn)) {
        printf("  path same\n");
    } else {
        printf("  path differs\n");
        grid(drawn);
    }
    clear();
    SelectObject(dc, GetStockObject(NULL_BRUSH));
    BeginPath(dc);
    figure1192(dc, f->kind, f->p, f->n);
    EndPath(dc);
    StrokePath(dc);
    if (same_as(drawn)) {
        printf("  stroke same\n");
    } else {
        printf("  stroke differs\n");
        grid(bits);
    }
    unset1102(dc);
    SelectObject(dc, old);
    DeleteObject(pen);
}

#define GEO PS_GEOMETRIC
static void run_dash1192(void)
{
    static const SETUP plain = {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0};
    static const SETUP setups[] = {
        {"advanced", 1, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0},
        {"world1.5", 1, {1.5f, 0, 0, 1.5f, 0, 0}, 0, 0, 0, 0, 0},
        {"world1+0.25,0.5", 1, {1, 0, 0, 1, 0.25f, 0.5f}, 0, 0, 0, 0, 0},
        {"world2,1.25", 1, {2, 0, 0, 1.25f, 0, 0}, 0, 0, 0, 0, 0},
        {"world0.5", 1, {0.5f, 0, 0, 0.5f, 0, 0}, 0, 0, 0, 0, 0},
        {"map1.25,1.5", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 5, 6, 0},
        {"map2,2", 0, {1, 0, 0, 1, 0, 0}, 1, 1, 2, 2, 0},
    };
    static const SETUP six = {"world1/16", 1, {1 / 16.0f, 0, 0, 1 / 16.0f, 0, 0}, 0, 0, 0, 0, 0};
    static const DPEN pens[] = {
        {GEO | PS_DASH | PS_ENDCAP_FLAT | PS_JOIN_MITER, 0, {0}},
        {GEO | PS_DOT | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 0, {0}},
        {GEO | PS_DASHDOT | PS_ENDCAP_SQUARE | PS_JOIN_BEVEL, 0, {0}},
        {GEO | PS_DASHDOTDOT | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 0, {0}},
        {GEO | PS_DASH | PS_ENDCAP_SQUARE | PS_JOIN_MITER, 0, {0}},
        {GEO | PS_DASH | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 0, {0}},
        {GEO | PS_DOT | PS_ENDCAP_FLAT | PS_JOIN_BEVEL, 0, {0}},
        /* 7.. user styles */
        {GEO | PS_USERSTYLE | PS_ENDCAP_FLAT | PS_JOIN_MITER, 2, {5, 3}},
        {GEO | PS_USERSTYLE | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 2, {5, 3}},
        {GEO | PS_USERSTYLE | PS_ENDCAP_SQUARE | PS_JOIN_MITER, 4, {6, 2, 1, 2}},
        {GEO | PS_USERSTYLE | PS_ENDCAP_FLAT | PS_JOIN_MITER, 3, {4, 2, 3}},
        {GEO | PS_USERSTYLE | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 2, {0, 4}},
        {GEO | PS_USERSTYLE | PS_ENDCAP_FLAT | PS_JOIN_MITER, 4, {4, 0, 2, 3}},
        {GEO | PS_ALTERNATE | PS_ENDCAP_FLAT | PS_JOIN_MITER, 0, {0}},
        {GEO | PS_USERSTYLE | PS_ENDCAP_FLAT | PS_JOIN_BEVEL, 2, {1, 1}},
        {GEO | PS_USERSTYLE | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 2, {12, 5}},
        {GEO | PS_USERSTYLE | PS_ENDCAP_SQUARE | PS_JOIN_BEVEL, 2, {2, 9}},
    };
    static const DFIG figs[] = {
        {D_POLYLINE, 3, {{8, 12}, {55, 12}, {55, 50}}},
        {D_POLYLINE, 4, {{5, 5}, {40, 17}, {20, 50}, {58, 58}}},
        {D_POLYLINE, 4, {{58, 58}, {20, 50}, {40, 17}, {5, 5}}},
        {D_POLYGON, 4, {{10, 10}, {50, 14}, {44, 50}, {14, 40}}},
        {D_CLOSED, 4, {{10, 10}, {50, 10}, {50, 46}, {10, 46}}},
        {D_TWO, 4, {{8, 10}, {50, 10}, {8, 30}, {50, 34}}},
        {D_LINETO, 3, {{8, 12}, {55, 12}, {55, 50}}},
        {D_BEZIER, 4, {{10, 40}, {20, 5}, {40, 60}, {55, 20}}},
        {D_ELLIPSE, 2, {{11, 9}, {40, 50}}},
        {D_ROUNDRECT, 3, {{8, 8}, {50, 40}, {20, 14}}},
        {D_PIE, 4, {{10, 12}, {47, 37}, {47, 14}, {12, 40}}},
        {D_ARC, 4, {{10, 12}, {47, 37}, {47, 14}, {12, 40}}},
        {D_CHORD, 4, {{10, 12}, {47, 37}, {47, 14}, {12, 40}}},
        {D_ELLIPSE, 2, {{20, 20}, {27, 26}}},
        {D_POLYLINE, 3, {{8, 12}, {44, 12}, {44, 50}}},
        {D_POLYLINE, 3, {{8, 12}, {17, 12}, {17, 50}}},
        {D_POLYLINE, 2, {{8, 12}, {44, 12}}},
        {D_POLYGON, 3, {{30, 6}, {56, 50}, {6, 50}}},
        {D_CLOSED, 4, {{10, 10}, {34, 10}, {34, 34}, {10, 34}}},
        {D_POLYLINE, 3, {{8, 20}, {40, 20}, {8, 20}}},
        {D_BEZIER, 7, {{6, 30}, {12, 4}, {24, 4}, {30, 30}, {36, 56}, {48, 56}, {56, 30}}},
        {D_CLOSED, 3, {{20, 8}, {50, 40}, {10, 44}}},
    };
    /* which figures the user styles and the other widths get */
    static const int some[] = {0, 1, 4, 7, 8};
    static const int few[] = {0, 1, 7, 8};
    static const int others[] = {1, 2, 4, 5, 8, 13};
    static const DFIG dsmall[] = {
        {D_POLYLINE, 3, {{5, 6}, {27, 6}, {27, 25}}},
        {D_POLYLINE, 4, {{3, 3}, {20, 9}, {10, 25}, {29, 29}}},
        {D_BEZIER, 4, {{5, 20}, {10, 3}, {20, 28}, {27, 10}}},
        {D_ELLIPSE, 2, {{6, 7}, {26, 22}}},
        {D_POLYGON, 4, {{5, 5}, {25, 7}, {22, 25}, {7, 20}}},
    };
    static const int spens[] = {0, 1, 2, 7, 9};
    static const DFIG fine[] = {
        {D_POLYLINE, 3, {{130, 195}, {871, 203}, {877, 790}}},
        {D_POLYLINE, 4, {{77, 83}, {640, 277}, {311, 800}, {930, 931}}},
        {D_POLYLINE, 6, {{100, 100}, {107, 106}, {300, 110}, {305, 300}, {312, 307}, {600, 320}}},
        {D_POLYGON, 4, {{163, 171}, {803, 227}, {707, 811}, {221, 643}}},
        {D_BEZIER, 4, {{160, 640}, {320, 80}, {640, 960}, {880, 320}}},
        {D_POLYLINE, 4, {{930, 931}, {311, 800}, {640, 277}, {77, 83}}},
    };
    static const int fpens[] = {0, 1, 2, 4, 7};
    int p, w, k, s;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (p = 0; p < 7; p++)
        for (w = 3; w <= 6; w += 3)
            for (k = 0; k < (int)(sizeof(figs) / sizeof(figs[0])); k++)
                one_dash(&plain, &pens[p], w, &figs[k]);
    for (p = 7; p < (int)(sizeof(pens) / sizeof(pens[0])); p++)
        for (w = 3; w <= 6; w += 3)
            for (k = 0; k < (int)(sizeof(some) / sizeof(some[0])); k++)
                one_dash(&plain, &pens[p], w, &figs[some[k]]);
    for (p = 0; p < 3; p++)
        for (w = 0; w < (int)(sizeof(others) / sizeof(others[0])); w++)
            for (k = 0; k < (int)(sizeof(few) / sizeof(few[0])); k++)
                one_dash(&plain, &pens[p], others[w], &figs[few[k]]);
    for (s = 0; s < (int)(sizeof(setups) / sizeof(setups[0])); s++)
        for (p = 0; p < (int)(sizeof(spens) / sizeof(spens[0])); p++)
            for (w = 3; w <= 6; w += 3)
                for (k = 0; k < (int)(sizeof(dsmall) / sizeof(dsmall[0])); k++)
                    one_dash(&setups[s], &pens[spens[p]], w, &dsmall[k]);
    for (p = 0; p < (int)(sizeof(fpens) / sizeof(fpens[0])); p++)
        for (w = 3; w <= 6; w += 3)
            for (k = 0; k < (int)(sizeof(fine) / sizeof(fine[0])); k++)
                one_dash(&six, &pens[fpens[p]], 16 * w, &fine[k]);
}

/* "tiny1192" (#1192): the same of curves whose flattened lines are
   shorter than a pixel: small ellipses, round rectangles with small
   corners and short Béziers. */
static void run_tiny1192(void)
{
    static const SETUP plain = {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0};
    static const DPEN pens[] = {
        {GEO | PS_USERSTYLE | PS_ENDCAP_FLAT | PS_JOIN_BEVEL, 2, {1, 1}},
        {GEO | PS_DOT | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 0, {0}},
        {GEO | PS_DASH | PS_ENDCAP_FLAT | PS_JOIN_MITER, 0, {0}},
        {GEO | PS_USERSTYLE | PS_ENDCAP_SQUARE | PS_JOIN_MITER, 2, {2, 1}},
    };
    static const DFIG figs[] = {
        {D_ELLIPSE, 2, {{20, 20}, {23, 23}}},
        {D_ELLIPSE, 2, {{20, 20}, {24, 25}}},
        {D_ELLIPSE, 2, {{20, 20}, {26, 24}}},
        {D_ELLIPSE, 2, {{20, 20}, {29, 27}}},
        {D_ELLIPSE, 2, {{20, 20}, {32, 31}}},
        {D_ROUNDRECT, 3, {{10, 10}, {40, 30}, {6, 6}}},
        {D_ROUNDRECT, 3, {{10, 10}, {40, 30}, {4, 3}}},
        {D_BEZIER, 4, {{20, 20}, {22, 18}, {24, 23}, {26, 21}}},
        {D_BEZIER, 4, {{20, 20}, {21, 20}, {22, 21}, {23, 22}}},
        {D_BEZIER, 4, {{30, 30}, {28, 28}, {26, 29}, {25, 27}}},
        {D_BEZIER, 7, {{20, 20}, {26, 18}, {26, 26}, {22, 24}, {18, 22}, {24, 30}, {28, 27}}},
        {D_BEZIER, 4, {{20, 20}, {30, 21}, {21, 30}, {22, 21}}},
    };
    int p, w, k;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (p = 0; p < (int)(sizeof(pens) / sizeof(pens[0])); p++)
        for (w = 1; w <= 3; w++)
            for (k = 0; k < (int)(sizeof(figs) / sizeof(figs[0])); k++)
                one_dash(&plain, &pens[p], w, &figs[k]);
}

/* "tie1192" (#1192): lines and curves that start exactly diagonally,
   each way, with solid and dashed pens 1 to 8 wide: which of the pen's
   two vertices that are as far out a cap and a dot start at. */
static void run_tie1192(void)
{
    static const SETUP plain = {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0};
    static const DPEN pens[] = {
        {GEO | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 0, {0}},
        {GEO | PS_DOT | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 0, {0}},
        {GEO | PS_DASH | PS_ENDCAP_FLAT | PS_JOIN_MITER, 0, {0}},
        {GEO | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_MITER, 0, {0}},
    };
    static const DFIG figs[] = {
        {D_POLYLINE, 2, {{20, 20}, {32, 32}}},
        {D_POLYLINE, 2, {{32, 32}, {20, 20}}},
        {D_POLYLINE, 2, {{20, 32}, {32, 20}}},
        {D_POLYLINE, 2, {{32, 20}, {20, 32}}},
        {D_BEZIER, 4, {{20, 20}, {22, 18}, {24, 23}, {26, 21}}},
        {D_BEZIER, 4, {{26, 21}, {24, 23}, {22, 18}, {20, 20}}},
        {D_BEZIER, 4, {{20, 20}, {22, 22}, {24, 17}, {26, 19}}},
        {D_BEZIER, 4, {{26, 19}, {24, 17}, {22, 22}, {20, 20}}},
        {D_BEZIER, 4, {{20, 20}, {30, 30}, {40, 14}, {50, 24}}},
        {D_BEZIER, 4, {{50, 24}, {40, 14}, {30, 30}, {20, 20}}},
        {D_BEZIER, 4, {{20, 30}, {30, 20}, {40, 36}, {50, 26}}},
        {D_BEZIER, 4, {{50, 26}, {40, 36}, {30, 20}, {20, 30}}},
        {D_ELLIPSE, 2, {{20, 20}, {23, 23}}},
        {D_ELLIPSE, 2, {{20, 20}, {22, 22}}},
        {D_POLYLINE, 3, {{20, 20}, {32, 32}, {44, 20}}},
        {D_POLYLINE, 3, {{44, 20}, {32, 32}, {20, 20}}},
    };
    static const int ws[] = {1, 2, 3, 4, 5, 6, 8};
    int p, w, k;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (p = 0; p < (int)(sizeof(pens) / sizeof(pens[0])); p++)
        for (w = 0; w < (int)(sizeof(ws) / sizeof(ws[0])); w++)
            for (k = 0; k < (int)(sizeof(figs) / sizeof(figs[0])); k++)
                one_dash(&plain, &pens[p], ws[w], &figs[k]);
}

/* ------------------------------------------------- round poly1232 */

/* "poly1232" (#1232): Polygon and PolyPolygon with solid and dashed
   geometric pens 3 and 6 wide, in MM_TEXT, GM_ADVANCED, under world
   transforms that put the points between pixels and in a mapping. Each
   case as dash1192's (KIND `polygon`, or `polypolygon:N,M,...` with the
   polygons' counts), then the same with a grey brush in the case's fill
   mode (`alternate` or `winding` after the points): `strokefill same`
   when StrokeAndFillPath of the path paints what the call did, else
   `strokefill differs` and both pictures ('#' pen, '+' brush). */
typedef struct { int n, counts[3], winding; POINT p[10]; } PFIG;

static void poly1232(HDC d, const PFIG *f)
{
    if (f->counts[1])
        PolyPolygon(d, f->p, f->counts, f->counts[2] ? 3 : 2);
    else
        Polygon(d, f->p, f->n);
}

static void one_poly(const SETUP *s, const DPEN *dp, int width, const PFIG *f)
{
    static DWORD drawn[CW * CH];
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    HBRUSH grey;
    HPEN pen, old;
    int i;
    printf("poly1232 %s %lx:- %d ", s->name, dp->style, width);
    if (f->counts[1]) {
        printf("polypolygon:%d", f->counts[0]);
        for (i = 1; i < 3 && f->counts[i]; i++)
            printf(",%d", f->counts[i]);
    } else {
        printf("polygon");
    }
    for (i = 0; i < f->n; i++)
        printf(" %ld,%ld", f->p[i].x, f->p[i].y);
    printf(" %s\n", f->winding ? "winding" : "alternate");
    pen = ExtCreatePen(dp->style, width, &lb, 0, NULL);
    if (!pen) {
        printf("  pen failed %lu\n", GetLastError());
        return;
    }
    clear();
    SelectObject(dc, GetStockObject(NULL_BRUSH));
    old = SelectObject(dc, pen);
    setup1102(dc, s);
    SetPolyFillMode(dc, f->winding ? WINDING : ALTERNATE);
    poly1232(dc, f);
    GdiFlush();
    memcpy(drawn, bits, sizeof(drawn));
    clear();
    BeginPath(dc);
    poly1232(dc, f);
    EndPath(dc);
    path_points(dc, "path16", 16, 1);
    if (!WidenPath(dc))
        printf("  widen failed %lu\n", GetLastError());
    path_points(dc, "outline16", 16, 0);
    SelectObject(dc, GetStockObject(BLACK_BRUSH));
    SetPolyFillMode(dc, WINDING);
    FillPath(dc);
    if (same_as(drawn)) {
        printf("  path same\n");
    } else {
        printf("  path differs\n");
        grid(drawn);
    }
    clear();
    SelectObject(dc, GetStockObject(NULL_BRUSH));
    BeginPath(dc);
    poly1232(dc, f);
    EndPath(dc);
    StrokePath(dc);
    if (same_as(drawn)) {
        printf("  stroke same\n");
    } else {
        printf("  stroke differs\n");
        grid(bits);
    }
    grey = CreateSolidBrush(RGB(128, 128, 128));
    SelectObject(dc, grey);
    SetPolyFillMode(dc, f->winding ? WINDING : ALTERNATE);
    clear();
    poly1232(dc, f);
    GdiFlush();
    memcpy(drawn, bits, sizeof(drawn));
    clear();
    BeginPath(dc);
    poly1232(dc, f);
    EndPath(dc);
    StrokeAndFillPath(dc);
    if (same_as(drawn)) {
        printf("  strokefill same\n");
        grid3(drawn);
    } else {
        printf("  strokefill differs\n");
        grid3(drawn);
        grid3(bits);
    }
    SelectObject(dc, GetStockObject(NULL_BRUSH));
    DeleteObject(grey);
    unset1102(dc);
    SelectObject(dc, old);
    DeleteObject(pen);
}

static void run_poly1232(void)
{
    static const SETUP setups[] = {
        {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0},
        {"advanced", 1, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0},
        {"world1.5", 1, {1.5f, 0, 0, 1.5f, 0, 0}, 0, 0, 0, 0, 0},
        {"world1+0.25,0.5", 1, {1, 0, 0, 1, 0.25f, 0.5f}, 0, 0, 0, 0, 0},
        {"world2,1.25", 1, {2, 0, 0, 1.25f, 0, 0}, 0, 0, 0, 0, 0},
        {"world0.5", 1, {0.5f, 0, 0, 0.5f, 0, 0}, 0, 0, 0, 0, 0},
        {"world1.25+0.375,0.625", 1, {1.25f, 0, 0, 1.25f, 0.375f, 0.625f}, 0, 0, 0, 0, 0},
        {"map1.25,1.5", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 5, 6, 0},
    };
    static const DPEN pens[] = {
        {GEO | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_MITER, 0, {0}},
        {GEO | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 0, {0}},
        {GEO | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_BEVEL, 0, {0}},
        {GEO | PS_DASH | PS_ENDCAP_FLAT | PS_JOIN_MITER, 0, {0}},
    };
    static const PFIG figs[] = {
        {4, {4}, 0, {{10, 10}, {50, 14}, {44, 50}, {14, 40}}},
        {3, {3}, 0, {{30, 6}, {56, 50}, {6, 50}}},
        {5, {5}, 1, {{32, 4}, {50, 58}, {4, 22}, {60, 22}, {14, 58}}},
        {3, {3}, 0, {{8, 8}, {56, 20}, {8, 28}}},
        {7, {4, 3}, 1, {{6, 6}, {40, 8}, {36, 40}, {8, 36}, {20, 20}, {58, 30}, {28, 58}}},
    };
    static const int ws[] = {3, 6};
    int s, p, w, k;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (s = 0; s < (int)(sizeof(setups) / sizeof(setups[0])); s++)
        for (p = 0; p < (int)(sizeof(pens) / sizeof(pens[0])); p++)
            for (w = 0; w < (int)(sizeof(ws) / sizeof(ws[0])); w++)
                for (k = 0; k < (int)(sizeof(figs) / sizeof(figs[0])); k++)
                    one_poly(&setups[s], &pens[p], ws[w], &figs[k]);
}

/* ------------------------------------------------- round fold1235 */

/* "fold1235" (#1235): closed figures whose sides fold back on
   themselves or have no length, in MM_TEXT: a closed figure of two
   points each way, a Rectangle's path a pixel wide (two points each
   twice), coincident points, a figure folding back along its line and
   a triangle with a side of no length, drawn by Polygon (or Rectangle)
   with CreatePen's solid pen and ExtCreatePen's geometric ones of each
   join and cap, 1 to 12 wide. Each case `fold1235 PEN WIDTH FIGURE`,
   the path in sixteenths with its types, WidenPath's outline in
   sixteenths (or `widen failed`), and whether FillPath of it paints
   what the call drew (`path same`, else `path differs` and both
   pictures). */
typedef struct { const char *name; int rect, n; POINT p[5]; } FFIG;

static void fold1235(HDC d, const FFIG *f)
{
    if (f->rect)
        Rectangle(d, f->p[0].x, f->p[0].y, f->p[1].x, f->p[1].y);
    else
        Polygon(d, f->p, f->n);
}

static void run_fold1235(void)
{
    static const struct { const char *name; DWORD style; int create; } pens[] = {
        {"pen", PS_SOLID, 1},
        {"miter", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_MITER, 0},
        {"bevel", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_BEVEL, 0},
        {"roundj", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_ROUND, 0},
        {"square", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_MITER, 0},
        {"roundr", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 0},
        {"roundm", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_MITER, 0},
        {"squarej", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_ROUND, 0},
    };
    static const FFIG figs[] = {
        {"down", 0, 2, {{10, 12}, {10, 39}}},
        {"up", 0, 2, {{10, 39}, {10, 12}}},
        {"right", 0, 2, {{8, 20}, {40, 20}}},
        {"left", 0, 2, {{40, 20}, {8, 20}}},
        {"slope", 0, 2, {{10, 10}, {30, 25}}},
        {"slopeback", 0, 2, {{30, 25}, {10, 10}}},
        {"twice", 0, 4, {{10, 12}, {10, 12}, {10, 39}, {10, 39}}},
        {"rectline", 1, 2, {{10, 12}, {11, 40}}},
        {"rectflat", 1, 2, {{8, 20}, {40, 21}}},
        {"point", 0, 3, {{21, 21}, {21, 21}, {21, 21}}},
        {"point2", 0, 2, {{21, 21}, {21, 21}}},
        {"rectpoint", 1, 2, {{21, 21}, {22, 22}}},
        {"fold", 0, 3, {{10, 20}, {40, 20}, {25, 20}}},
        {"zeroside", 0, 4, {{10, 10}, {40, 10}, {40, 10}, {25, 35}}},
    };
    static const int widths[] = {1, 2, 3, 4, 5, 6, 7, 8, 12};
    static DWORD drawn[CW * CH];
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    int p, w, k;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (p = 0; p < (int)(sizeof(pens) / sizeof(pens[0])); p++)
        for (w = 0; w < (int)(sizeof(widths) / sizeof(widths[0])); w++) {
            HPEN pen = pens[p].create ? CreatePen(pens[p].style, widths[w], 0) : ExtCreatePen(pens[p].style, widths[w], &lb, 0, NULL);
            HPEN old;
            if (!pen) {
                printf("fold1235 %s %d failed %lu\n", pens[p].name, widths[w], GetLastError());
                continue;
            }
            old = SelectObject(dc, pen);
            SelectObject(dc, GetStockObject(NULL_BRUSH));
            for (k = 0; k < (int)(sizeof(figs) / sizeof(figs[0])); k++) {
                const FFIG *f = &figs[k];
                printf("fold1235 %s %d %s\n", pens[p].name, widths[w], f->name);
                clear();
                fold1235(dc, f);
                GdiFlush();
                memcpy(drawn, bits, sizeof(drawn));
                clear();
                BeginPath(dc);
                fold1235(dc, f);
                EndPath(dc);
                path_points(dc, "path16", 16, 1);
                if (!WidenPath(dc))
                    printf("  widen failed %lu\n", GetLastError());
                path_points(dc, "outline16", 16, 0);
                SelectObject(dc, GetStockObject(BLACK_BRUSH));
                FillPath(dc);
                SelectObject(dc, GetStockObject(NULL_BRUSH));
                if (same_as(drawn)) {
                    printf("  path same\n");
                    grid3(drawn);
                } else {
                    printf("  path differs\n");
                    grid3(drawn);
                    grid3(bits);
                }
            }
            SelectObject(dc, old);
            DeleteObject(pen);
        }
}

/* ------------------------------------------------- round caps1193 */

/* "arc1193" (#1193): how Arc and AngleArc build their Béziers, read back
   in sixteenths: Arc of circles and 2:1 ellipses 16, 256 and 4000 pixels
   in radius round the origin, between radials 20000 units long at a
   start angle and a sweep (degrees, counterclockwise on the screen
   unless `cw`), in GM_COMPATIBLE (`text`) and GM_ADVANCED; and AngleArc
   of the same circles from the same start angles and sweeps, both ways
   (a negative sweep). Large radii show the constants to five digits. */
static void run_arc1193(void)
{
    static const int radii[] = {16, 256, 4000};
    static const double starts[] = {0, 10, 30, 45, 60, 80, 89, 90, 135, 200, 271};
    static const double sweeps[] = {0.3, 1, 2, 4, 7, 12, 25, 45, 70, 89, 90, 91, 120, 180, 300};
    static const char *modes[] = {"text", "advanced"};
    const double rad = 3.14159265358979323846 / 180.0;
    int m, r, e, d, s, w;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (m = 0; m < 2; m++)
        for (r = 0; r < 3; r++) {
            SetGraphicsMode(dc, m ? GM_ADVANCED : GM_COMPATIBLE);
            for (e = 0; e < 2; e++)
                for (d = 0; d < 2; d++)
                    for (s = 0; s < (int)(sizeof(starts) / sizeof(starts[0])); s++)
                        for (w = 0; w < (int)(sizeof(sweeps) / sizeof(sweeps[0])); w++) {
                            int rx = radii[r], ry = e ? radii[r] / 2 : radii[r];
                            double a0 = starts[s], a1 = starts[s] + (d ? -sweeps[w] : sweeps[w]);
                            long sx = (long)floor(20000 * cos(a0 * rad) + 0.5), sy = (long)floor(-20000 * sin(a0 * rad) + 0.5);
                            long ex = (long)floor(20000 * cos(a1 * rad) + 0.5), ey = (long)floor(-20000 * sin(a1 * rad) + 0.5);
                            SetArcDirection(dc, d ? AD_CLOCKWISE : AD_COUNTERCLOCKWISE);
                            printf("arc1193 %s %s %d,%d %d,%d %ld,%ld %ld,%ld\n", modes[m], d ? "cw" : "ccw", -rx, -ry, rx, ry, sx, sy, ex, ey);
                            BeginPath(dc);
                            Arc(dc, -rx, -ry, rx, ry, sx, sy, ex, ey);
                            EndPath(dc);
                            path_points(dc, "path16", 16, 1);
                            AbortPath(dc);
                        }
            SetArcDirection(dc, AD_COUNTERCLOCKWISE);
            for (d = 0; d < 2; d++)
                for (s = 0; s < (int)(sizeof(starts) / sizeof(starts[0])); s++)
                    for (w = 0; w < (int)(sizeof(sweeps) / sizeof(sweeps[0])); w++) {
                        float sw = (float)(d ? -sweeps[w] : sweeps[w]);
                        printf("anglearc1193 %s %d %g %g\n", modes[m], radii[r], starts[s], sw);
                        BeginPath(dc);
                        MoveToEx(dc, 0, 0, NULL);
                        AngleArc(dc, 0, 0, radii[r], (float)starts[s], sw);
                        EndPath(dc);
                        path_points(dc, "path16", 16, 1);
                        AbortPath(dc);
                    }
            SetGraphicsMode(dc, GM_COMPATIBLE);
        }
}

/* ------------------------------------------------- round miter1233 */

/* "miter1233" (#1233): mitred joins between lines off the axes: open
   polylines (Polyline) and closed figures (Polygon) whose corners turn
   by sharp, square and obtuse angles in every direction, drawn with
   ExtCreatePen's geometric mitre-joined pens (flat, square and round
   caps), 2 to 12 wide, in MM_TEXT and in GM_ADVANCED under turns of 30
   and 45 degrees about the canvas's middle. Each case
   `miter1233 SETUP PEN WIDTH FIGURE`, the path in sixteenths with its
   types, WidenPath's outline in sixteenths (or `widen failed`), and
   whether FillPath of it paints what the call drew (`path same`, else
   `path differs` and both pictures). */
typedef struct { const char *name; int closed, n; POINT p[5]; } MFIG;

static void run_miter1233(void)
{
    static const struct { const char *name; DWORD style; } pens[] = {
        {"miter", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_MITER},
        {"square", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_MITER},
        {"roundm", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_MITER},
    };
    static const MFIG figs[] = {
        {"vee", 0, 3, {{12, 44}, {30, 14}, {50, 40}}},
        {"zig", 0, 4, {{8, 20}, {26, 30}, {36, 10}, {54, 26}}},
        {"obtuse", 0, 3, {{8, 40}, {30, 30}, {56, 28}}},
        {"sharp", 0, 3, {{14, 50}, {32, 12}, {40, 50}}},
        {"steep", 0, 3, {{20, 8}, {28, 54}, {44, 20}}},
        {"tri", 1, 3, {{10, 12}, {52, 22}, {22, 52}}},
        {"quad", 1, 4, {{30, 8}, {54, 26}, {36, 54}, {10, 36}}},
        {"kite", 1, 4, {{32, 6}, {46, 32}, {32, 58}, {18, 32}}},
    };
    static const struct { const char *name; double deg; } setups[] = {{"text", 0}, {"rot30", 30}, {"rot45", 45}};
    static const int widths[] = {2, 3, 4, 5, 6, 7, 8, 12};
    static DWORD drawn[CW * CH];
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    int s, p, w, k;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (s = 0; s < (int)(sizeof(setups) / sizeof(setups[0])); s++)
        for (p = 0; p < (int)(sizeof(pens) / sizeof(pens[0])); p++)
            for (w = 0; w < (int)(sizeof(widths) / sizeof(widths[0])); w++) {
                HPEN pen = ExtCreatePen(pens[p].style, widths[w], &lb, 0, NULL);
                HPEN old;
                if (!pen) {
                    printf("miter1233 %s %s %d failed %lu\n", setups[s].name, pens[p].name, widths[w], GetLastError());
                    continue;
                }
                if (setups[s].deg != 0) {
                    double r = setups[s].deg * 3.14159265358979323846 / 180.0;
                    XFORM x;
                    x.eM11 = (FLOAT)cos(r);
                    x.eM12 = (FLOAT)sin(r);
                    x.eM21 = -x.eM12;
                    x.eM22 = x.eM11;
                    x.eDx = (FLOAT)(32.0 - 32.0 * x.eM11 + 32.0 * x.eM12);
                    x.eDy = (FLOAT)(32.0 - 32.0 * x.eM12 - 32.0 * x.eM11);
                    SetGraphicsMode(dc, GM_ADVANCED);
                    SetWorldTransform(dc, &x);
                }
                old = SelectObject(dc, pen);
                SelectObject(dc, GetStockObject(NULL_BRUSH));
                for (k = 0; k < (int)(sizeof(figs) / sizeof(figs[0])); k++) {
                    const MFIG *f = &figs[k];
                    printf("miter1233 %s %s %d %s\n", setups[s].name, pens[p].name, widths[w], f->name);
                    clear();
                    if (f->closed)
                        Polygon(dc, f->p, f->n);
                    else
                        Polyline(dc, f->p, f->n);
                    GdiFlush();
                    memcpy(drawn, bits, sizeof(drawn));
                    clear();
                    BeginPath(dc);
                    if (f->closed)
                        Polygon(dc, f->p, f->n);
                    else
                        Polyline(dc, f->p, f->n);
                    EndPath(dc);
                    path_points(dc, "path16", 16, 1);
                    if (!WidenPath(dc))
                        printf("  widen failed %lu\n", GetLastError());
                    path_points(dc, "outline16", 16, 0);
                    SelectObject(dc, GetStockObject(BLACK_BRUSH));
                    FillPath(dc);
                    SelectObject(dc, GetStockObject(NULL_BRUSH));
                    if (same_as(drawn)) {
                        printf("  path same\n");
                        grid3(drawn);
                    } else {
                        printf("  path differs\n");
                        grid3(drawn);
                        grid3(bits);
                    }
                }
                SelectObject(dc, old);
                DeleteObject(pen);
                if (setups[s].deg != 0) {
                    ModifyWorldTransform(dc, NULL, MWT_IDENTITY);
                    SetGraphicsMode(dc, GM_COMPATIBLE);
                }
            }
}

static void runs1194(const char *label, int pen);

/* ------------------------------------------------- round cap1257 */

/* "cap1257" (#1257, #1250): open polylines of pens whose caps and joins
   differ: round caps with mitred (`roundm`) and bevelled (`roundb`)
   joins, square caps with round joins (`squarej`), 2 to 12 wide, in
   MM_TEXT and in GM_ADVANCED turned 30 degrees about the canvas's
   middle (points off the pixel grid): single lines in several
   directions and polylines whose corners turn by acute, right and
   obtuse angles each way, with long and short legs. Each case
   `cap1257 SETUP PEN WIDTH FIGURE`, the path in sixteenths with its
   types, WidenPath's outline in sixteenths, `path same` or `path
   differs` (FillPath of the outline against the call's pixels) and the
   call's pixels as row runs (`pen`). */
static void run_cap1257(void)
{
    static const struct { const char *name; DWORD style; } pens[] = {
        {"roundm", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_MITER},
        {"roundb", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_BEVEL},
        {"squarej", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_ROUND},
    };
    static const MFIG figs[] = {
        {"right", 0, 2, {{10, 32}, {54, 32}}},
        {"down", 0, 2, {{32, 10}, {32, 54}}},
        {"diag", 0, 2, {{12, 12}, {50, 50}}},
        {"up45", 0, 2, {{12, 50}, {50, 12}}},
        {"s13", 0, 2, {{10, 40}, {52, 26}}},
        {"s31", 0, 2, {{26, 52}, {40, 10}}},
        {"left", 0, 2, {{54, 30}, {10, 36}}},
        {"s21", 0, 2, {{40, 10}, {20, 50}}},
        {"acute1", 0, 3, {{10, 50}, {32, 10}, {40, 48}}},
        {"acute2", 0, 3, {{54, 50}, {32, 10}, {24, 48}}},
        {"right1", 0, 3, {{10, 40}, {30, 20}, {50, 40}}},
        {"right2", 0, 3, {{10, 20}, {30, 40}, {50, 20}}},
        {"obt1", 0, 3, {{8, 40}, {30, 30}, {56, 28}}},
        {"obt2", 0, 3, {{8, 24}, {30, 34}, {56, 36}}},
        {"short", 0, 3, {{20, 30}, {22, 32}, {40, 20}}},
        {"tiny", 0, 3, {{28, 28}, {31, 29}, {30, 32}}},
        {"zig", 0, 4, {{8, 20}, {26, 30}, {36, 10}, {54, 26}}},
        {"leg", 0, 3, {{20, 50}, {34, 14}, {37, 30}}},
        {"steep", 0, 3, {{20, 8}, {28, 54}, {44, 20}}},
    };
    static const struct { const char *name; double deg; } setups[] = {{"text", 0}, {"rot30", 30}};
    static DWORD drawn[CW * CH];
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    int s, p, w, k;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (s = 0; s < (int)(sizeof(setups) / sizeof(setups[0])); s++)
        for (p = 0; p < (int)(sizeof(pens) / sizeof(pens[0])); p++)
            for (w = 2; w <= 12; w++) {
                HPEN pen = ExtCreatePen(pens[p].style, w, &lb, 0, NULL);
                HPEN old;
                if (!pen) {
                    printf("cap1257 %s %s %d failed %lu\n", setups[s].name, pens[p].name, w, GetLastError());
                    continue;
                }
                if (setups[s].deg != 0) {
                    double r = setups[s].deg * 3.14159265358979323846 / 180.0;
                    XFORM x;
                    x.eM11 = (FLOAT)cos(r);
                    x.eM12 = (FLOAT)sin(r);
                    x.eM21 = -x.eM12;
                    x.eM22 = x.eM11;
                    x.eDx = (FLOAT)(32.0 - 32.0 * x.eM11 + 32.0 * x.eM12);
                    x.eDy = (FLOAT)(32.0 - 32.0 * x.eM12 - 32.0 * x.eM11);
                    SetGraphicsMode(dc, GM_ADVANCED);
                    SetWorldTransform(dc, &x);
                }
                old = SelectObject(dc, pen);
                SelectObject(dc, GetStockObject(NULL_BRUSH));
                for (k = 0; k < (int)(sizeof(figs) / sizeof(figs[0])); k++) {
                    const MFIG *f = &figs[k];
                    printf("cap1257 %s %s %d %s\n", setups[s].name, pens[p].name, w, f->name);
                    clear();
                    Polyline(dc, f->p, f->n);
                    GdiFlush();
                    memcpy(drawn, bits, sizeof(drawn));
                    clear();
                    BeginPath(dc);
                    Polyline(dc, f->p, f->n);
                    EndPath(dc);
                    path_points(dc, "path16", 16, 1);
                    if (!WidenPath(dc))
                        printf("  widen failed %lu\n", GetLastError());
                    path_points(dc, "outline16", 16, 0);
                    SelectObject(dc, GetStockObject(BLACK_BRUSH));
                    FillPath(dc);
                    SelectObject(dc, GetStockObject(NULL_BRUSH));
                    printf("  path %s\n", same_as(drawn) ? "same" : "differs");
                    memcpy(bits, drawn, sizeof(drawn));
                    runs1194("pen", 1);
                }
                SelectObject(dc, old);
                DeleteObject(pen);
                if (setups[s].deg != 0) {
                    ModifyWorldTransform(dc, NULL, MWT_IDENTITY);
                    SetGraphicsMode(dc, GM_COMPATIBLE);
                }
            }
}

/* ------------------------------------------------- round tie1362 */

/* "tie1362" (#1362): which of an edge's two vertices a round join takes
   after a line that runs exactly along that edge of the pen's polygon.
   ExtCreatePen's geometric pens with round joins and round (`round`),
   square (`square`) and flat (`flat`) caps, 2 to 12 wide, in MM_TEXT on
   a 160 by 160 canvas: for each edge of the pen's polygon (its direction
   in whole pixels, both senses: the edges of OTW's nib, measured in
   caps1032b and caps1081), a polyline whose first line ends at 80,80
   running exactly along the edge (`on`, at least 16 pixels long) or
   with its start a pixel to either side across it (`plus`: y + 1, or x +
   1 for a line more down than across; `minus` the other way), then a
   second line 16 pixels long turning by TURN degrees (positive
   clockwise on the screen, y down); `fwd` drawn as such, `back` the
   same points in reverse (the line along the edge last, the other
   sense). Each case `tie1362 CAP W EX,EY VARIANT TURN ORDER`, the path
   in sixteenths with its types, WidenPath's outline in sixteenths and
   the call's pixels as row runs (`pen`). */
static void run_tie1362(void)
{
    static const struct { const char *name; DWORD style; } pens[] = {
        {"round", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND},
        {"square", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_SQUARE | PS_JOIN_ROUND},
        {"flat", PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_ROUND},
    };
    static const struct { int w, n; int e[16][2]; } nibs[] = {
        {2, 6, {{1, 0}, {1, 2}, {-1, 2}, {-1, 0}, {-1, -2}, {1, -2}}},
        {3, 8, {{1, -1}, {1, 0}, {1, 1}, {0, 1}, {-1, 1}, {-1, 0}, {-1, -1}, {0, -1}}},
        {4, 12, {{1, -2}, {2, -1}, {1, 0}, {2, 1}, {1, 2}, {0, 1}, {-1, 2}, {-2, 1}, {-1, 0}, {-2, -1}, {-1, -2}, {0, -1}}},
        {5, 16, {{1, -2}, {1, -1}, {2, -1}, {1, 0}, {2, 1}, {1, 1}, {1, 2}, {0, 1}, {-1, 2}, {-1, 1}, {-2, 1}, {-1, 0}, {-2, -1}, {-1, -1}, {-1, -2}, {0, -1}}},
        {6, 16, {{1, -2}, {1, -1}, {2, -1}, {1, 0}, {2, 1}, {1, 1}, {1, 2}, {0, 1}, {-1, 2}, {-1, 1}, {-2, 1}, {-1, 0}, {-2, -1}, {-1, -1}, {-1, -2}, {0, -1}}},
        {7, 8, {{40, -17}, {40, 17}, {16, 39}, {-16, 39}, {-40, 17}, {-40, -17}, {-16, -39}, {16, -39}}},
        {8, 8, {{45, -19}, {46, 19}, {2, 5}, {-19, 45}, {-45, 19}, {-46, -19}, {-2, -5}, {19, -45}}},
        {9, 8, {{17, -7}, {17, 7}, {7, 17}, {-7, 17}, {-17, 7}, {-17, -7}, {-7, -17}, {7, -17}}},
        {10, 8, {{19, -8}, {19, 8}, {23, 56}, {-23, 56}, {-19, 8}, {-19, -8}, {-23, -56}, {23, -56}}},
        {11, 8, {{31, -13}, {31, 13}, {13, 31}, {-13, 31}, {-31, 13}, {-31, -13}, {-13, -31}, {13, -31}}},
        {12, 12, {{3, -2}, {19, -4}, {19, 4}, {3, 2}, {7, 17}, {-7, 17}, {-3, 2}, {-19, 4}, {-19, -4}, {-3, -2}, {-7, -17}, {7, -17}}},
    };
    static const int turns[] = {-150, -90, -30, 30, 90, 150};
    static const char *variants[] = {"on", "plus", "minus"};
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    int p, i, j, v, t, o;
    cw = 160; ch = 160;
    dc = canvas(cw, ch, &bits, 32);
    for (p = 0; p < (int)(sizeof(pens) / sizeof(pens[0])); p++)
        for (i = 0; i < (int)(sizeof(nibs) / sizeof(nibs[0])); i++) {
            int w = nibs[i].w;
            HPEN pen = ExtCreatePen(pens[p].style, w, &lb, 0, NULL);
            HPEN old;
            if (!pen) {
                printf("tie1362 %s %d failed %lu\n", pens[p].name, w, GetLastError());
                continue;
            }
            old = SelectObject(dc, pen);
            SelectObject(dc, GetStockObject(NULL_BRUSH));
            for (j = 0; j < nibs[i].n; j++) {
                int ex = nibs[i].e[j][0], ey = nibs[i].e[j][1];
                double len = sqrt((double)(ex * ex + ey * ey));
                int m = (int)ceil(16.0 / len);
                for (v = 0; v < 3; v++)
                    for (t = 0; t < (int)(sizeof(turns) / sizeof(turns[0])); t++)
                        for (o = 0; o < 2; o++) {
                            POINT q[3];
                            double a = atan2((double)ey, (double)ex) + turns[t] * 3.14159265358979323846 / 180.0;
                            int off = v == 1 ? 1 : v == 2 ? -1 : 0;
                            q[0].x = 80 - m * ex;
                            q[0].y = 80 - m * ey;
                            if (abs(ex) >= abs(ey))
                                q[0].y += off;
                            else
                                q[0].x += off;
                            q[1].x = 80;
                            q[1].y = 80;
                            q[2].x = 80 + (int)floor(16.0 * cos(a) + 0.5);
                            q[2].y = 80 + (int)floor(16.0 * sin(a) + 0.5);
                            if (o) {
                                POINT s = q[0];
                                q[0] = q[2];
                                q[2] = s;
                            }
                            printf("tie1362 %s %d %d,%d %s %d %s\n", pens[p].name, w, ex, ey, variants[v], turns[t], o ? "back" : "fwd");
                            clear();
                            Polyline(dc, q, 3);
                            GdiFlush();
                            BeginPath(dc);
                            Polyline(dc, q, 3);
                            EndPath(dc);
                            path_points(dc, "path16", 16, 1);
                            if (!WidenPath(dc))
                                printf("  widen failed %lu\n", GetLastError());
                            path_points(dc, "outline16", 16, 0);
                            AbortPath(dc);
                            runs1194("pen", 1);
                        }
            }
            SelectObject(dc, old);
            DeleteObject(pen);
        }
}

/* ------------------------------------------------- round brush1194 */

/* The canvas's pixels of one class as row runs "Y0-Y1:X0-X1,X2-X3 ..."
   (rows Y0 to Y1 with the same spans, all half open), "-" for none:
   `pen` the black pixels, else the other ones not white. */
static void runs1194(const char *label, int pen)
{
    static char prev[1024], row[1024];
    int x, y, y0 = 0, n = 0;
    GdiFlush();
    printf("  %s", label);
    prev[0] = 0;
    for (y = 0; y <= ch; y++) {
        int len = 0;
        row[0] = 0;
        for (x = 0; y < ch && x < cw; x++) {
            DWORD c = bits[y * cw + x] & 0xFFFFFF;
            int in = pen ? c == 0 : c != 0 && c != 0xFFFFFF;
            if (in && (x == 0 || !(pen ? (bits[y * cw + x - 1] & 0xFFFFFF) == 0 : ((bits[y * cw + x - 1] & 0xFFFFFF) != 0 && (bits[y * cw + x - 1] & 0xFFFFFF) != 0xFFFFFF)))) {
                int e = x;
                while (e < cw) {
                    DWORD d = bits[y * cw + e] & 0xFFFFFF;
                    if (!(pen ? d == 0 : d != 0 && d != 0xFFFFFF))
                        break;
                    e++;
                }
                len += sprintf(row + len, "%s%d-%d", len ? "," : "", x, e);
            }
        }
        if (strcmp(row, prev)) {
            if (prev[0]) {
                printf(" %d-%d:%s", y0, y, prev);
                n++;
            }
            strcpy(prev, row);
            y0 = y;
        }
    }
    if (!n)
        printf(" -");
    printf("\n");
}

/* "brush1194" (#1194): closed shapes (Ellipse, RoundRect, Chord, Pie)
   and paths of open ones (Arc, PolyBezier) with wide pens, with and
   without a brush. "brush1194 SETUP PEN W FIGURE P...", then:
   `pen`: the call with NULL_BRUSH; for the closed shapes `brushed pen`
   and `brushed brush`: the call with a grey brush (ALTERNATE);
   `strokefill pen`, `strokefill brush`: StrokeAndFillPath of the call's
   path with the grey brush; `hollow pen`: StrokeAndFillPath with
   NULL_BRUSH; `flatstroke pen`: StrokePath of the path after
   FlattenPath. All as row runs. */
static void one_brush(const SETUP *s, const char *pname, HPEN pen, int width, int kind, const POINT *pts)
{
    HBRUSH grey = CreateSolidBrush(RGB(128, 128, 128));
    int closed = kind == G_ELLIPSE || kind == G_ROUNDRECT || kind == G_CHORD || kind == G_PIE;
    int i;
    printf("brush1194 %s %s %d %s", s->name, pname, width, gnames[kind]);
    for (i = 0; i < gcount[kind]; i++)
        printf(" %ld,%ld", pts[i].x, pts[i].y);
    printf("\n");
    SelectObject(dc, pen);
    setup1102(dc, s);
    SetPolyFillMode(dc, ALTERNATE);
    clear();
    SelectObject(dc, GetStockObject(NULL_BRUSH));
    figure1102(dc, kind, pts);
    runs1194("pen", 1);
    SelectObject(dc, grey);
    if (closed) {
        clear();
        figure1102(dc, kind, pts);
        runs1194("brushed pen", 1);
        runs1194("brushed brush", 0);
    }
    clear();
    BeginPath(dc);
    figure1102(dc, kind, pts);
    EndPath(dc);
    StrokeAndFillPath(dc);
    runs1194("strokefill pen", 1);
    runs1194("strokefill brush", 0);
    SelectObject(dc, GetStockObject(NULL_BRUSH));
    clear();
    BeginPath(dc);
    figure1102(dc, kind, pts);
    EndPath(dc);
    StrokeAndFillPath(dc);
    runs1194("hollow pen", 1);
    clear();
    BeginPath(dc);
    figure1102(dc, kind, pts);
    EndPath(dc);
    FlattenPath(dc);
    StrokePath(dc);
    runs1194("flatstroke pen", 1);
    SetPolyFillMode(dc, WINDING);
    SelectObject(dc, GetStockObject(BLACK_BRUSH));
    unset1102(dc);
    DeleteObject(grey);
}

static void run_brush1194(void)
{
    static const SETUP plain = {"text", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 0};
    static const SETUP setups[] = {
        {"clockwise", 0, {1, 0, 0, 1, 0, 0}, 0, 0, 0, 0, 1},
        {"world1.5", 1, {1.5f, 0, 0, 1.5f, 0, 0}, 0, 0, 0, 0, 0},
        {"world1.25+0.375,0.625", 1, {1.25f, 0, 0, 1.25f, 0.375f, 0.625f}, 0, 0, 0, 0, 0},
        {"map1.25,1.5", 0, {1, 0, 0, 1, 0, 0}, 4, 4, 5, 6, 0},
    };
    static const POINT larger[][4] = {
        {{11, 9}, {40, 50}},
        {{8, 8}, {50, 40}, {20, 14}},
        {{10, 12}, {47, 37}, {47, 14}, {12, 40}},
        {{10, 12}, {47, 37}, {47, 14}, {12, 40}},
        {{10, 12}, {47, 37}, {47, 14}, {12, 40}},
        {{10, 40}, {20, 5}, {40, 60}, {55, 20}},
    };
    static const POINT lesser[][4] = {
        {{6, 7}, {26, 22}},
        {{6, 7}, {26, 22}, {8, 6}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}},
        {{6, 7}, {26, 22}, {26, 8}, {7, 22}},
        {{5, 20}, {10, 3}, {20, 28}, {27, 10}},
    };
    static const int kinds[] = {G_ELLIPSE, G_ROUNDRECT, G_ARC, G_CHORD, G_PIE, G_BEZIER};
    static const int widths[] = {3, 5, 6, 7};
    int p, w, k, s;
    cw = CW; ch = CH;
    dc = canvas(CW, CH, &bits, 32);
    for (p = 0; p < 6; p++)
        for (w = 0; w < 4; w++) {
            HPEN pen = jpen(p, widths[w]);
            for (k = 0; k < 6; k++)
                one_brush(&plain, jpens[p].name, pen, widths[w], kinds[k], larger[k]);
            DeleteObject(pen);
        }
    for (s = 0; s < (int)(sizeof(setups) / sizeof(setups[0])); s++)
        for (p = 1; p < 6; p += 4) /* miter and inside */
            for (w = 0; w < 4; w += 2) {
                HPEN pen = jpen(p, widths[w]);
                for (k = 0; k < 6; k++)
                    one_brush(&setups[s], jpens[p].name, pen, widths[w], kinds[k], lesser[k]);
                DeleteObject(pen);
            }
}

int main(int argc, char **argv)
{
    if (argc >= 2 && !strcmp(argv[1], "tie1362"))
        run_tie1362();
    if (argc >= 2 && !strcmp(argv[1], "cap1257"))
        run_cap1257();
    if (argc >= 2 && !strcmp(argv[1], "miter1233"))
        run_miter1233();
    if (argc >= 2 && !strcmp(argv[1], "fold1235"))
        run_fold1235();
    if (argc >= 2 && !strcmp(argv[1], "brush1194"))
        run_brush1194();
    if (argc >= 2 && !strcmp(argv[1], "arc1193"))
        run_arc1193();
    if (argc >= 2 && !strcmp(argv[1], "poly1232"))
        run_poly1232();
    if (argc >= 2 && !strcmp(argv[1], "rect1196"))
        run_rect1196();
    if (argc >= 2 && !strcmp(argv[1], "inside1234"))
        run_inside1234();
    if (argc >= 2 && !strcmp(argv[1], "inside1372"))
        run_inside1372();
    if (argc >= 2 && !strcmp(argv[1], "tie1192"))
        run_tie1192();
    if (argc >= 2 && !strcmp(argv[1], "tiny1192"))
        run_tiny1192();
    if (argc >= 2 && !strcmp(argv[1], "dash1192"))
        run_dash1192();
    if (argc >= 2 && !strcmp(argv[1], "tiny1195"))
        run_tiny1195();
    if (argc >= 2 && !strcmp(argv[1], "arc1195"))
        run_arc1195();
    if (argc >= 2 && !strcmp(argv[1], "cap1195"))
        run_cap1195();
    if (argc >= 2 && !strcmp(argv[1], "line1104"))
        run_line1104();
    if (argc >= 2 && !strcmp(argv[1], "fan1103"))
        run_fan1103();
    if (argc >= 2 && !strcmp(argv[1], "mode1102"))
        run_mode1102();
    if (argc >= 2 && !strcmp(argv[1], "box1102"))
        run_box1102();
    if (argc >= 2 && !strcmp(argv[1], "shape1102"))
        run_shape1102();
    if (argc >= 2 && !strcmp(argv[1], "nib1081"))
        run_nib1081();
    if (argc >= 2 && !strcmp(argv[1], "world1081"))
        run_world1081();
    if (argc >= 2 && !strcmp(argv[1], "fan"))
        run_fan();
    if (argc < 2 || !strcmp(argv[1], "line"))
        run_lines();
    if (argc < 2 || !strcmp(argv[1], "blit"))
        run_blits();
    if (argc >= 2 && !strcmp(argv[1], "nib"))
        run_nib();
    if (argc >= 2 && !strcmp(argv[1], "join"))
        run_joins();
    if (argc >= 2 && !strcmp(argv[1], "world"))
        run_world();
    if (argc >= 2 && !strcmp(argv[1], "frame"))
        run_frame();
    if (argc >= 2 && !strcmp(argv[1], "plg"))
        run_plg();
    return 0;
}
