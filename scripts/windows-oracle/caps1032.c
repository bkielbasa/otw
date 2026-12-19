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
#include <string.h>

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

int main(int argc, char **argv)
{
    if (argc < 2 || !strcmp(argv[1], "line"))
        run_lines();
    if (argc < 2 || !strcmp(argv[1], "blit"))
        run_blits();
    return 0;
}
