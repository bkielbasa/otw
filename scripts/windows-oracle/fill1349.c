/* fill1349.c: which pixels a brush paints in Ellipse, Chord, Pie and
   RoundRect with the null pen, by size (#1349).

   On a 300 x 300 32-bit DIB section, in GM_COMPATIBLE (`fresh`) and in
   GM_ADVANCED (`adv`, the transform never set), with a grey solid brush:

     ellipse    every width and height 1..40 at (5,5), some larger ones,
                some at other origins and some with the corners swapped
     roundrect  some sizes with several corner sizes
     chord, pie some sizes between several pairs of radials

   each drawn four ways (three for chord, pie and roundrect):

     null   the call with NULL_PEN
     pen    the call with CreatePen(PS_SOLID, 0, black)
     path   BeginPath, the call, EndPath, FillPath (null pen)
     rgn    FillRgn of CreateEllipticRgn of the same box (ellipses only)

   Prints one line a picture:
     fill1349 SETUP SHAPE WAY ARGS: BRUSH [| PEN]
   ARGS the call's arguments after the DC, BRUSH the grey pixels and PEN
   (way `pen` only) the black ones as row runs `Y0-Y1:X0-X1,...` (rows Y0
   to Y1 with the same spans, half open), `-` for none.

   `fill1349.exe paths` prints, for the same calls, the path each makes
   (BeginPath, the call, EndPath) with NULL_PEN, CreatePen(PS_SOLID, 0)
   and CreatePen(PS_SOLID, 5) selected, on a new DC each:
     fill1349 SETUP SHAPE path16-PEN ARGS: COUNT X,Y,TYPE ...
     fill1349 SETUP SHAPE flat16-PEN ARGS: COUNT X,Y ...   (FlattenPath)
   in sixteenths of a pixel, read back through a mapping of 16 to 1.

   `fill1349.exe more` prints the same path lines for Rectangle, Arc and
   ArcTo of six boxes, and for every shape of those boxes under the
   setups `adv-scale2`, `adv-turn`, `back-moved`, `map15`, `adv-mirror`
   and `adv-flip` (see set_up).

   `fill1349.exe xf` (#1350) prints the path lines (NULL_PEN and the
   cosmetic pen) of every shape of nine boxes (RoundRect with two corner
   sizes, the arcs between three pairs of radials) in GM_ADVANCED under
   the transforms of `xfs` (mirrored, flipped, turned by 30, 45, 90 and
   120 degrees, sheared, ...), each also with AD_CLOCKWISE (`-cw`). */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define CW 300
#define CH 300

static DWORD *bits;
static HBRUSH grey;

static HDC canvas(void)
{
    BITMAPINFO bi = {0};
    HDC d = CreateCompatibleDC(NULL);
    HBITMAP bm;
    bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
    bi.bmiHeader.biWidth = CW;
    bi.bmiHeader.biHeight = -CH;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bm = CreateDIBSection(d, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    SelectObject(d, bm);
    return d;
}

static int is(DWORD c, int pen)
{
    c &= 0xFFFFFF;
    return pen ? c == 0 : c != 0 && c != 0xFFFFFF;
}

static void runs(int pen)
{
    static char prev[8192], row[8192];
    int x, y, y0 = 0, n = 0;
    prev[0] = 0;
    for (y = 0; y <= CH; y++) {
        int len = 0;
        row[0] = 0;
        for (x = 0; y < CH && x < CW; x++) {
            if (is(bits[y * CW + x], pen) && (x == 0 || !is(bits[y * CW + x - 1], pen))) {
                int e = x;
                while (e < CW && is(bits[y * CW + e], pen))
                    e++;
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
}

static const char *shapes[] = {"ellipse", "roundrect", "chord", "pie", "rectangle", "arc", "arcto"};
static const int counts[] = {4, 6, 8, 8, 4, 8, 8};
static const char *ways[] = {"null", "pen", "path", "rgn"};

static void call(HDC d, int k, const int *a)
{
    switch (k) {
    case 0: Ellipse(d, a[0], a[1], a[2], a[3]); break;
    case 1: RoundRect(d, a[0], a[1], a[2], a[3], a[4], a[5]); break;
    case 2: Chord(d, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]); break;
    case 3: Pie(d, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]); break;
    case 4: Rectangle(d, a[0], a[1], a[2], a[3]); break;
    case 5: Arc(d, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]); break;
    case 6: ArcTo(d, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]); break;
    }
}

static void picture(HDC d, const char *setup, int k, int way, const int *a)
{
    HPEN pen = NULL;
    int i;
    if (way == 3 && k != 0)
        return;
    for (i = 0; i < CW * CH; i++)
        bits[i] = 0xFFFFFF;
    printf("fill1349 %s %s %s", setup, shapes[k], ways[way]);
    for (i = 0; i < counts[k]; i++)
        printf(" %d", a[i]);
    printf(":");
    SelectObject(d, grey);
    SelectObject(d, GetStockObject(NULL_PEN));
    switch (way) {
    case 0:
        call(d, k, a);
        break;
    case 1:
        pen = CreatePen(PS_SOLID, 0, 0);
        SelectObject(d, pen);
        call(d, k, a);
        SelectObject(d, GetStockObject(NULL_PEN));
        DeleteObject(pen);
        break;
    case 2:
        BeginPath(d);
        call(d, k, a);
        EndPath(d);
        FillPath(d);
        break;
    case 3: {
        HRGN r = CreateEllipticRgn(a[0], a[1], a[2], a[3]);
        FillRgn(d, r, grey);
        DeleteObject(r);
        break;
    }
    }
    GdiFlush();
    runs(0);
    if (way == 1) {
        printf(" |");
        runs(1);
    }
    printf("\n");
}

/* The path's points in sixteenths of a pixel (read back through a
   mapping of 16 to 1), with their types when `types` is set. */
static void path_points(HDC d, int with_types)
{
    static POINT pts[8192];
    static BYTE types[8192];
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
    count = GetPath(d, pts, types, 8192);
    RestoreDC(d, -1);
    printf(" %d", count);
    for (k = 0; k < count; k++) {
        if (with_types)
            printf(" %ld,%ld,%d", pts[k].x, pts[k].y, types[k]);
        else
            printf(" %ld,%ld", pts[k].x, pts[k].y);
    }
}

/* `fresh` GM_COMPATIBLE; `adv` GM_ADVANCED; `adv-scale2` and `adv-turn`
   GM_ADVANCED scaled by 2 and turned 30 degrees; `adv-mirror` and
   `adv-flip` GM_ADVANCED with x mirrored (eM11 -1, eDx 63) and y
   (eM22 -1, eDy 63); `back-moved` GM_ADVANCED,
   moved by (3,2), the identity again, then GM_COMPATIBLE; `map15`
   GM_COMPATIBLE in a mapping of 3 device units to 2. */
static void set_up(HDC d, const char *setup)
{
    XFORM id = {1, 0, 0, 1, 0, 0}, move = {1, 0, 0, 1, 3, 2}, two = {2, 0, 0, 2, 0, 0};
    XFORM turn = {0.8660254f, 0.5f, -0.5f, 0.8660254f, 40, 0};
    XFORM mirror = {-1, 0, 0, 1, 63, 0}, flip = {1, 0, 0, -1, 0, 63};
    if (!strcmp(setup, "map15")) {
        SetMapMode(d, MM_ANISOTROPIC);
        SetWindowExtEx(d, 2, 2, NULL);
        SetViewportExtEx(d, 3, 3, NULL);
    }
    if (!strcmp(setup, "fresh") || !strcmp(setup, "map15"))
        return;
    SetGraphicsMode(d, GM_ADVANCED);
    if (!strcmp(setup, "adv-scale2"))
        SetWorldTransform(d, &two);
    if (!strcmp(setup, "adv-turn"))
        SetWorldTransform(d, &turn);
    if (!strcmp(setup, "adv-mirror"))
        SetWorldTransform(d, &mirror);
    if (!strcmp(setup, "adv-flip"))
        SetWorldTransform(d, &flip);
    if (!strcmp(setup, "back-moved")) {
        SetWorldTransform(d, &move);
        SetWorldTransform(d, &id);
        SetGraphicsMode(d, GM_COMPATIBLE);
    }
}

static const char *path_pens[] = {"null", "cosmetic", "wide5"};

/* The call's path with each pen selected: `path16` its points, `flat16`
   FlattenPath's. */
static void paths(const char *setup, int k, const int *a)
{
    int p, i, flat;
    for (p = 0; p < 3; p++)
        for (flat = 0; flat < 2; flat++) {
            HDC d = canvas();
            HPEN pen = p ? CreatePen(PS_SOLID, p == 1 ? 0 : 5, 0) : NULL;
            HBITMAP bm;
            set_up(d, setup);
            SelectObject(d, pen ? pen : GetStockObject(NULL_PEN));
            printf("fill1349 %s %s %s-%s", setup, shapes[k], flat ? "flat16" : "path16", path_pens[p]);
            for (i = 0; i < counts[k]; i++)
                printf(" %d", a[i]);
            printf(":");
            BeginPath(d);
            call(d, k, a);
            EndPath(d);
            if (flat)
                FlattenPath(d);
            path_points(d, !flat);
            printf("\n");
            bm = (HBITMAP)GetCurrentObject(d, OBJ_BITMAP);
            DeleteDC(d);
            DeleteObject(bm);
            if (pen)
                DeleteObject(pen);
        }
}

static int with_paths;

/* `fill1349.exe more`: the paths of Rectangle, Arc and ArcTo too, and of
   every shape under the other setups. */
static void more(void)
{
    static const char *setups[] = {"fresh", "adv", "adv-scale2", "adv-turn", "back-moved", "map15", "adv-mirror", "adv-flip"};
    static const int boxes[][4] = {{6, 7, 26, 22}, {5, 5, 18, 18}, {10, 10, 12, 19}, {10, 10, 11, 30}, {8, 8, 50, 40}, {30, 22, 9, 4}};
    int s, k, b;
    for (s = 0; s < 8; s++)
        for (k = 0; k < 7; k++)
            for (b = 0; b < 6; b++) {
                int a[8];
                if (s < 2 && k < 4)
                    continue;
                memcpy(a, boxes[b], sizeof(boxes[b]));
                a[4] = 8; a[5] = 6;
                if (k != 1) {
                    a[4] = 16; a[5] = 40; a[6] = 0; a[7] = 14;
                }
                paths(setups[s], k, a);
            }
}

/* `fill1349.exe xf` (#1350): the paths (NULL_PEN and the cosmetic pen)
   of every shape under transforms that mirror, flip, turn, shear or
   scale unevenly, each also with AD_CLOCKWISE (setup name `-cw`). */
static const struct {
    const char *name;
    XFORM x;
} xfs[] = {
    {"adv-id", {1, 0, 0, 1, 0, 0}},
    {"adv-mirror", {-1, 0, 0, 1, 63, 0}},
    {"adv-flip", {1, 0, 0, -1, 0, 63}},
    {"adv-rot180", {-1, 0, 0, -1, 63, 63}},
    {"adv-mirror15", {-1.5f, 0, 0, 1.25f, 90, 3}},
    {"adv-turn", {0.8660254f, 0.5f, -0.5f, 0.8660254f, 40, 0}},
    {"adv-turn90", {0, 1, -1, 0, 63, 0}},
    {"adv-turn45", {0.70710678f, 0.70710678f, -0.70710678f, 0.70710678f, 40, 0}},
    {"adv-turn-30", {0.8660254f, -0.5f, 0.5f, 0.8660254f, 3, 30}},
    {"adv-turn120", {-0.5f, 0.8660254f, -0.8660254f, -0.5f, 70, 20}},
    {"adv-turn30s2", {1.7320508f, 1, -1, 1.7320508f, 60, 0}},
    {"adv-mirrorturn", {-0.8660254f, 0.5f, 0.5f, 0.8660254f, 63, 0}},
    {"adv-shear", {1, 0, 0.5f, 1, 0, 0}},
    {"adv-shear-y", {1, 0.25f, 0, 1, 0, 2}},
};

static void xf_paths(int s, int cw, int k, const int *a)
{
    int p, i;
    for (p = 0; p < 2; p++) {
        HDC d = canvas();
        HPEN pen = p ? CreatePen(PS_SOLID, 0, 0) : NULL;
        HBITMAP bm;
        SetGraphicsMode(d, GM_ADVANCED);
        SetWorldTransform(d, &xfs[s].x);
        if (cw)
            SetArcDirection(d, AD_CLOCKWISE);
        SelectObject(d, pen ? pen : GetStockObject(NULL_PEN));
        printf("fill1349 %s%s %s path16-%s", xfs[s].name, cw ? "-cw" : "", shapes[k], path_pens[p]);
        for (i = 0; i < counts[k]; i++)
            printf(" %d", a[i]);
        printf(":");
        BeginPath(d);
        call(d, k, a);
        EndPath(d);
        path_points(d, 1);
        printf("\n");
        bm = (HBITMAP)GetCurrentObject(d, OBJ_BITMAP);
        DeleteDC(d);
        DeleteObject(bm);
        if (pen)
            DeleteObject(pen);
    }
}

static void xf(void)
{
    static const int boxes[][4] = {{6, 7, 26, 22}, {5, 5, 18, 18}, {10, 10, 12, 19}, {10, 10, 11, 30}, {8, 8, 50, 40},
        {30, 22, 9, 4}, {7, 9, 20, 12}, {3, 4, 41, 23}, {12, 5, 19, 33}};
    static const int radials[][4] = {{16, 40, 0, 14}, {30, 0, 3, 50}, {40, 9, 9, 9}};
    static const int corners[][2] = {{8, 6}, {11, 4}};
    int s, cw, k, b, r;
    for (s = 0; s < (int)(sizeof(xfs) / sizeof(xfs[0])); s++)
        for (cw = 0; cw < 2; cw++)
            for (k = 0; k < 7; k++)
                for (b = 0; b < 9; b++)
                    for (r = 0; r < 3; r++) {
                        int a[8];
                        memcpy(a, boxes[b], sizeof(boxes[b]));
                        if (k == 1) {
                            if (r == 2)
                                continue;
                            a[4] = corners[r][0];
                            a[5] = corners[r][1];
                        } else if (k == 0 || k == 4) {
                            if (r)
                                continue;
                        } else
                            memcpy(a + 4, radials[r], sizeof(radials[r]));
                        xf_paths(s, cw, k, a);
                    }
}

static void all_ways(HDC d, const char *setup, int k, const int *a)
{
    int way;
    if (with_paths) {
        paths(setup, k, a);
        return;
    }
    for (way = 0; way < 4; way++)
        picture(d, setup, k, way, a);
}

int main(int argc, char **argv)
{
    static const int large[][2] = {{41, 41}, {48, 48}, {57, 57}, {64, 64}, {65, 65}, {100, 100}, {101, 101},
        {127, 90}, {128, 128}, {129, 129}, {200, 150}, {201, 151}, {240, 17}, {17, 240}, {64, 63}, {63, 64},
        {255, 255}, {256, 256}, {280, 3}, {3, 280}, {150, 41}};
    static const int origins[][2] = {{0, 0}, {6, 7}, {13, 2}, {100, 37}};
    static const int sizes[] = {7, 12, 19, 20};
    static const int rr_sizes[] = {5, 8, 13, 20, 31, 40};
    static const int rr_corners[][2] = {{3, 3}, {4, 6}, {8, 6}, {9, 9}, {16, 10}, {11, 24}, {60, 60}, {1, 1}, {2, 5}};
    static const int boxes[][2] = {{20, 15}, {13, 13}, {30, 9}, {8, 21}, {40, 40}, {21, 16}, {5, 5}, {2, 9}};
    static const int dirs[][2] = {{100, 0}, {70, -70}, {0, -100}, {-80, -50}, {-100, 0}, {-60, 80}, {0, 100}, {90, 40}};
    static const int pairs[][2] = {{0, 2}, {2, 0}, {1, 5}, {5, 1}, {3, 7}, {6, 4}, {4, 4}, {0, 4}, {7, 6}};
    int s, w, h, i, j, k;
    grey = CreateSolidBrush(RGB(0x80, 0x80, 0x80));
    with_paths = argc > 1 && !strcmp(argv[1], "paths");
    if (argc > 1 && !strcmp(argv[1], "xf")) {
        xf();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "more")) {
        more();
        return 0;
    }
    for (s = 0; s < 2; s++) {
        const char *setup = s ? "adv" : "fresh";
        HDC d = canvas();
        int a[8];
        if (s)
            SetGraphicsMode(d, GM_ADVANCED);
        printf("fill1349 %s mode %d\n", setup, GetGraphicsMode(d));
        for (h = 1; h <= 40; h++)
            for (w = 1; w <= 40; w++) {
                a[0] = 5; a[1] = 5; a[2] = 5 + w; a[3] = 5 + h;
                all_ways(d, setup, 0, a);
            }
        for (i = 0; i < (int)(sizeof(large) / sizeof(large[0])); i++) {
            a[0] = 5; a[1] = 5; a[2] = 5 + large[i][0]; a[3] = 5 + large[i][1];
            all_ways(d, setup, 0, a);
        }
        for (i = 0; i < 4; i++)
            for (h = 0; h < 4; h++)
                for (w = 0; w < 4; w++) {
                    a[0] = origins[i][0]; a[1] = origins[i][1]; a[2] = a[0] + sizes[w]; a[3] = a[1] + sizes[h];
                    all_ways(d, setup, 0, a);
                }
        /* The corners swapped. */
        a[0] = 26; a[1] = 22; a[2] = 6; a[3] = 7;
        all_ways(d, setup, 0, a);
        a[0] = 26; a[1] = 7; a[2] = 6; a[3] = 22;
        all_ways(d, setup, 0, a);
        a[0] = 6; a[1] = 22; a[2] = 26; a[3] = 7;
        all_ways(d, setup, 0, a);
        for (h = 0; h < 6; h++)
            for (w = 0; w < 6; w++)
                for (i = 0; i < 9; i++) {
                    a[0] = 10; a[1] = 10; a[2] = 10 + rr_sizes[w]; a[3] = 10 + rr_sizes[h];
                    a[4] = rr_corners[i][0]; a[5] = rr_corners[i][1];
                    all_ways(d, setup, 1, a);
                }
        for (k = 2; k < 4; k++)
            for (i = 0; i < 8; i++)
                for (j = 0; j < 9; j++) {
                    int cx = 10 + boxes[i][0] / 2, cy = 10 + boxes[i][1] / 2;
                    a[0] = 10; a[1] = 10; a[2] = 10 + boxes[i][0]; a[3] = 10 + boxes[i][1];
                    a[4] = cx + dirs[pairs[j][0]][0]; a[5] = cy + dirs[pairs[j][0]][1];
                    a[6] = cx + dirs[pairs[j][1]][0]; a[7] = cy + dirs[pairs[j][1]][1];
                    all_ways(d, setup, k, a);
                }
        DeleteDC(d);
    }
    return 0;
}
