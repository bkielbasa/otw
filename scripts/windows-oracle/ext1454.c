/* The metric mapping modes' extents and arithmetic (#1454): what
 * GetWindowExtEx and GetViewportExtEx answer after SetMapMode for
 * MM_LOMETRIC, MM_HIMETRIC, MM_LOENGLISH, MM_HIENGLISH and MM_TWIPS, and
 * how LPtoDP and DPtoLP round there.
 *
 *     cl /nologo /W3 /MT ext1454.c gdi32.lib user32.lib
 *
 * For three DCs (`screen`: GetDC(NULL); `mem`: CreateCompatibleDC(NULL);
 * `bmp`: that with a 100 x 100 compatible bitmap selected):
 *
 *   caps DC HORZSIZE VERTSIZE HORZRES VERTRES LOGPIXELSX LOGPIXELSY
 *        DESKTOPHORZRES DESKTOPVERTRES ASPECTX ASPECTY ASPECTXY
 *   ext DC MODE: window CX CY viewport CX CY org X Y vorg X Y
 *   lp2dp DC MODE: V>X,Y ...      (LPtoDP of (V, V) for a ladder of V)
 *   dp2lp DC MODE: V>X,Y ...      (DPtoLP of (V, V))
 *   sweep DC MODE lp2dp|dp2lp FROM..TO: X/Y X/Y ...  (each V from FROM to TO)
 *   then: MODE after MODE (SetMapMode back and forth; ISOTROPIC and
 *   ANISOTROPIC after a metric mode, a metric mode after SetWindowExtEx on
 *   an ISOTROPIC one, SetWindowExtEx/SetViewportExtEx in a metric mode).
 */
#include <windows.h>
#include <stdio.h>

static const char *mode_name(int m) {
    switch (m) {
    case MM_TEXT: return "TEXT";
    case MM_LOMETRIC: return "LOMETRIC";
    case MM_HIMETRIC: return "HIMETRIC";
    case MM_LOENGLISH: return "LOENGLISH";
    case MM_HIENGLISH: return "HIENGLISH";
    case MM_TWIPS: return "TWIPS";
    case MM_ISOTROPIC: return "ISOTROPIC";
    case MM_ANISOTROPIC: return "ANISOTROPIC";
    }
    return "?";
}

static void ext(const char *dc, const char *label, HDC hdc) {
    SIZE w, v;
    POINT wo, vo;
    GetWindowExtEx(hdc, &w);
    GetViewportExtEx(hdc, &v);
    GetWindowOrgEx(hdc, &wo);
    GetViewportOrgEx(hdc, &vo);
    printf("ext %s %s: window %ld %ld viewport %ld %ld org %ld %ld vorg %ld %ld mode %s\n", dc, label, w.cx, w.cy,
           v.cx, v.cy, wo.x, wo.y, vo.x, vo.y, mode_name(GetMapMode(hdc)));
}

static const int ladder[] = {1, 2, 3, 5, 10, 13, 100, 127, 254, 255, 1000, 1024, 2540, 2709, 10000, 27093,
                             32767, 65536, 100000, 1000000, -1, -2, -3, -10, -100, -127, -254, -1000, -2540,
                             -10000, -32767, -100000};
#define NLADDER (sizeof ladder / sizeof ladder[0])

static void points(const char *dc, int mode, HDC hdc) {
    int i;
    printf("lp2dp %s %s:", dc, mode_name(mode));
    for (i = 0; i < (int)NLADDER; i++) {
        POINT p = {ladder[i], ladder[i]};
        BOOL ok = LPtoDP(hdc, &p, 1);
        printf(" %d>%ld,%ld%s", ladder[i], p.x, p.y, ok ? "" : "!");
    }
    printf("\n");
    printf("dp2lp %s %s:", dc, mode_name(mode));
    for (i = 0; i < (int)NLADDER; i++) {
        POINT p = {ladder[i], ladder[i]};
        BOOL ok = DPtoLP(hdc, &p, 1);
        printf(" %d>%ld,%ld%s", ladder[i], p.x, p.y, ok ? "" : "!");
    }
    printf("\n");
}

static void sweep(const char *dc, int mode, HDC hdc, int from, int to) {
    int v, dir;
    for (dir = 0; dir < 2; dir++) {
        printf("sweep %s %s %s %d..%d:", dc, mode_name(mode), dir ? "dp2lp" : "lp2dp", from, to);
        for (v = from; v <= to; v++) {
            POINT p = {v, v};
            if (dir) DPtoLP(hdc, &p, 1); else LPtoDP(hdc, &p, 1);
            printf(" %ld/%ld", p.x, p.y);
        }
        printf("\n");
    }
}

static const int metric[] = {MM_LOMETRIC, MM_HIMETRIC, MM_LOENGLISH, MM_HIENGLISH, MM_TWIPS};

static void one(const char *dc, HDC hdc, int full) {
    int i;
    char label[64];
    printf("caps %s %d %d %d %d %d %d %d %d %d %d %d\n", dc, GetDeviceCaps(hdc, HORZSIZE),
           GetDeviceCaps(hdc, VERTSIZE), GetDeviceCaps(hdc, HORZRES), GetDeviceCaps(hdc, VERTRES),
           GetDeviceCaps(hdc, LOGPIXELSX), GetDeviceCaps(hdc, LOGPIXELSY), GetDeviceCaps(hdc, DESKTOPHORZRES),
           GetDeviceCaps(hdc, DESKTOPVERTRES), GetDeviceCaps(hdc, ASPECTX), GetDeviceCaps(hdc, ASPECTY),
           GetDeviceCaps(hdc, ASPECTXY));
    ext(dc, "TEXT", hdc);
    for (i = 0; i < 5; i++) {
        SetMapMode(hdc, metric[i]);
        ext(dc, mode_name(metric[i]), hdc);
        points(dc, metric[i], hdc);
        if (full) {
            sweep(dc, metric[i], hdc, -40, 400);
        }
    }
    /* Back and forth. */
    SetMapMode(hdc, MM_LOMETRIC);
    SetMapMode(hdc, MM_TEXT);
    ext(dc, "TEXT-after-LOMETRIC", hdc);
    SetMapMode(hdc, MM_LOMETRIC);
    SetMapMode(hdc, MM_ISOTROPIC);
    ext(dc, "ISOTROPIC-after-LOMETRIC", hdc);
    points(dc, MM_ISOTROPIC, hdc);
    SetMapMode(hdc, MM_TWIPS);
    SetMapMode(hdc, MM_ISOTROPIC);
    ext(dc, "ISOTROPIC-after-TWIPS", hdc);
    SetMapMode(hdc, MM_TEXT);
    SetMapMode(hdc, MM_ISOTROPIC);
    ext(dc, "ISOTROPIC-after-TEXT", hdc);
    SetMapMode(hdc, MM_HIENGLISH);
    SetMapMode(hdc, MM_ANISOTROPIC);
    ext(dc, "ANISOTROPIC-after-HIENGLISH", hdc);
    SetMapMode(hdc, MM_TEXT);
    SetMapMode(hdc, MM_ANISOTROPIC);
    ext(dc, "ANISOTROPIC-after-TEXT", hdc);
    SetMapMode(hdc, MM_ISOTROPIC);
    SetWindowExtEx(hdc, 100, 100, NULL);
    SetViewportExtEx(hdc, 50, 30, NULL);
    ext(dc, "ISOTROPIC-100-to-50x30", hdc);
    SetMapMode(hdc, MM_ISOTROPIC);
    ext(dc, "ISOTROPIC-again", hdc);
    SetMapMode(hdc, MM_LOMETRIC);
    ext(dc, "LOMETRIC-after-ISOTROPIC", hdc);
    printf("set %s LOMETRIC: windowext %d viewportext %d\n", dc, SetWindowExtEx(hdc, 10, 10, NULL),
           SetViewportExtEx(hdc, 10, 10, NULL));
    ext(dc, "LOMETRIC-after-set", hdc);
    SetViewportOrgEx(hdc, 7, 9, NULL);
    SetWindowOrgEx(hdc, 3, 5, NULL);
    SetMapMode(hdc, MM_TWIPS);
    ext(dc, "TWIPS-after-orgs", hdc);
    SetMapMode(hdc, MM_TEXT);
    ext(dc, "TEXT-after-orgs", hdc);
    SetViewportOrgEx(hdc, 0, 0, NULL);
    SetWindowOrgEx(hdc, 0, 0, NULL);
    for (i = 0; i < 5; i++) {
        SetMapMode(hdc, metric[i]);
        SetMapMode(hdc, MM_ISOTROPIC);
        sprintf(label, "ISOTROPIC-after-%s", mode_name(metric[i]));
        ext(dc, label, hdc);
    }
    SetMapMode(hdc, MM_TEXT);
}

/* Round 1441 (#1441, #1472): how a device measure that comes to a half
 * logical unit is taken back, on MM_ISOTROPIC and MM_ANISOTROPIC DCs of
 * the same extents and under a GM_ADVANCED world scale. For each case on
 * a memory DC:
 *
 *   half1441 CASE: ext W W V V
 *   half1441 CASE: dp2lp V>X,Y ...  (DPtoLP of (V, V), V from -14 to 40)
 *   half1441 CASE: font FACE tm H A ext CX CY  (MS Sans Serif -13, the
 *       stock System font, Arial -13: TEXTMETRIC's height and ascent,
 *       GetTextExtentPoint32 of "X")
 */
struct half_case {
    const char *name;
    int map, wx, wy, vx, vy;
    float world[2];
};

static const struct half_case halves[] = {
    {"iso3/2x2", MM_ISOTROPIC, 3, 3, 2, 2, {0}},
    {"aniso3/2x2", MM_ANISOTROPIC, 3, 3, 2, 2, {0}},
    {"aniso3/1x2", MM_ANISOTROPIC, 3, 3, 1, 2, {0}},
    {"aniso3/2x1", MM_ANISOTROPIC, 3, 3, 2, 1, {0}},
    {"aniso3/3x2", MM_ANISOTROPIC, 3, 3, 3, 2, {0}},
    {"aniso3/4x2", MM_ANISOTROPIC, 3, 3, 4, 2, {0}},
    {"iso3/4x2", MM_ISOTROPIC, 3, 3, 4, 2, {0}},
    {"iso3/2x-2", MM_ISOTROPIC, 3, 3, 2, -2, {0}},
    {"iso30/20x20", MM_ISOTROPIC, 30, 30, 20, 20, {0}},
    {"iso3x6/2x4", MM_ISOTROPIC, 3, 6, 2, 4, {0}},
    {"iso10/1x1", MM_ISOTROPIC, 10, 10, 1, 1, {0}},
    {"aniso10/1x1", MM_ANISOTROPIC, 10, 10, 1, 1, {0}},
    {"iso100/1x1", MM_ISOTROPIC, 100, 100, 1, 1, {0}},
    {"world2/3", MM_TEXT, 0, 0, 0, 0, {2.0f / 3.0f, 2.0f / 3.0f}},
    {"world1/3x2/3", MM_TEXT, 0, 0, 0, 0, {1.0f / 3.0f, 2.0f / 3.0f}},
};

static void half_font(const char *name, HDC hdc, HFONT font, const char *face) {
    TEXTMETRICA tm;
    SIZE size;
    HGDIOBJ old = SelectObject(hdc, font);
    GetTextMetricsA(hdc, &tm);
    GetTextExtentPoint32A(hdc, "X", 1, &size);
    printf("half1441 %s: font %s tm %ld %ld ext %ld %ld\n", name, face, tm.tmHeight, tm.tmAscent, size.cx, size.cy);
    SelectObject(hdc, old);
}

static void half1441(void) {
    int i, v;
    for (i = 0; i < (int)(sizeof halves / sizeof halves[0]); i++) {
        const struct half_case *c = &halves[i];
        HDC hdc = CreateCompatibleDC(NULL);
        SIZE w, vp;
        HFONT sans = CreateFontA(-13, 0, 0, 0, 400, 0, 0, 0, ANSI_CHARSET, 0, 0, 0, 0, "MS Sans Serif");
        HFONT arial = CreateFontA(-13, 0, 0, 0, 400, 0, 0, 0, ANSI_CHARSET, 0, 0, 0, 0, "Arial");
        if (c->world[0] != 0.0f) {
            XFORM x = {c->world[0], 0.0f, 0.0f, c->world[1], 0.0f, 0.0f};
            SetGraphicsMode(hdc, GM_ADVANCED);
            SetWorldTransform(hdc, &x);
        } else {
            SetMapMode(hdc, c->map);
            SetWindowExtEx(hdc, c->wx, c->wy, NULL);
            SetViewportExtEx(hdc, c->vx, c->vy, NULL);
        }
        GetWindowExtEx(hdc, &w);
        GetViewportExtEx(hdc, &vp);
        printf("half1441 %s: ext %ld %ld %ld %ld\n", c->name, w.cx, w.cy, vp.cx, vp.cy);
        printf("half1441 %s: dp2lp", c->name);
        for (v = -14; v <= 40; v++) {
            POINT p = {v, v};
            DPtoLP(hdc, &p, 1);
            printf(" %d>%ld,%ld", v, p.x, p.y);
        }
        printf("\n");
        half_font(c->name, hdc, sans, "mssans13");
        half_font(c->name, hdc, (HFONT)GetStockObject(SYSTEM_FONT), "systemstock");
        half_font(c->name, hdc, arial, "arial13");
        DeleteObject(sans);
        DeleteObject(arial);
        DeleteDC(hdc);
    }
}

/* Round 1441b: the same three fonts' TEXTMETRIC height and ascent and
 * "X"'s extent where a logical unit is two thirds of a pixel up the page
 * (window 3, viewport 2) and VX/WX along it, and DPtoLP of (13, 13):
 *
 *   sweep1441 aniso WX VX: mssans13 H A CX CY systemstock H A CX CY arial13 H A CX CY dp X Y
 *   sweep1441 world K/48: ...   (GM_ADVANCED, eM11 K/48.0f, eM22 2/3.0f)
 *   sweep1441 up WY VY: ...     (VY/WY up the page, 1 along it)
 */
static void sweep_line(const char *kind, int a, int b, HDC hdc) {
    HFONT sans = CreateFontA(-13, 0, 0, 0, 400, 0, 0, 0, ANSI_CHARSET, 0, 0, 0, 0, "MS Sans Serif");
    HFONT arial = CreateFontA(-13, 0, 0, 0, 400, 0, 0, 0, ANSI_CHARSET, 0, 0, 0, 0, "Arial");
    HGDIOBJ fonts[3];
    POINT p = {13, 13};
    int i;
    fonts[0] = sans;
    fonts[1] = GetStockObject(SYSTEM_FONT);
    fonts[2] = arial;
    printf("sweep1441 %s %d %d:", kind, a, b);
    for (i = 0; i < 3; i++) {
        TEXTMETRICA tm;
        SIZE size;
        HGDIOBJ old = SelectObject(hdc, fonts[i]);
        GetTextMetricsA(hdc, &tm);
        GetTextExtentPoint32A(hdc, "X", 1, &size);
        printf(" %s %ld %ld %ld %ld", i == 0 ? "mssans13" : i == 1 ? "systemstock" : "arial13", tm.tmHeight, tm.tmAscent,
               size.cx, size.cy);
        SelectObject(hdc, old);
    }
    DPtoLP(hdc, &p, 1);
    printf(" dp %ld %ld\n", p.x, p.y);
    DeleteObject(sans);
    DeleteObject(arial);
}

static void sweep1441(void) {
    static const int wxs[] = {3, 7, 10, 48};
    int i, v;
    for (i = 0; i < 4; i++) {
        for (v = 1; v <= 40; v++) {
            HDC hdc = CreateCompatibleDC(NULL);
            SetMapMode(hdc, MM_ANISOTROPIC);
            SetWindowExtEx(hdc, wxs[i], 3, NULL);
            SetViewportExtEx(hdc, v, 2, NULL);
            sweep_line("aniso", wxs[i], v, hdc);
            DeleteDC(hdc);
        }
    }
    for (v = 1; v <= 96; v++) {
        HDC hdc = CreateCompatibleDC(NULL);
        XFORM x = {(float)v / 48.0f, 0.0f, 0.0f, 2.0f / 3.0f, 0.0f, 0.0f};
        SetGraphicsMode(hdc, GM_ADVANCED);
        SetWorldTransform(hdc, &x);
        sweep_line("world", v, 48, hdc);
        DeleteDC(hdc);
    }
    for (v = 1; v <= 12; v++) {
        for (i = 1; i <= 41; i += 2) {
            HDC hdc = CreateCompatibleDC(NULL);
            SetMapMode(hdc, MM_ANISOTROPIC);
            SetWindowExtEx(hdc, 1, i, NULL);
            SetViewportExtEx(hdc, 1, v, NULL);
            sweep_line("up", i, v, hdc);
            DeleteDC(hdc);
        }
    }
}

/* Round 1487 (#1487, #1488): which inverse of the scale takes TEXTMETRIC
 * and extents back where the two scales are alike, at scales that split
 * the reciprocal 1/f32(V/W) from DPtoLP's inverse (each scale the other
 * over the determinant): V/W of 1/10, 1/5, 1/3, 2/3, 3/10, 7/10, 1/7, 4/7,
 * 2/5, 2/7, 6/7, 4/9 and 1/100 in MM_ANISOTROPIC (window W by W to
 * viewport V by V), the same along the page with a unit one pixel up it
 * (window W by 1 to V by 1), and a GM_ADVANCED world transform of
 * (float)V / W both ways. For the TrueType faces (DejaVu Serif and DejaVu
 * Sans, added from the folder given, and Arial) at each lfHeight of
 * -round(E * W / V) and round(E * W / V) for a device em or cell E of 1 to
 * 24 pixels, for MS Sans Serif, Courier and the stock System font at
 * device cells of 8, 10, 13, 16 and 20:
 *
 *   tm1487 CASE FACE HEIGHT: tm H A D IL EL AVE MAX ext CX CY cw W
 *
 * (TEXTMETRIC's height, ascent, descent, internal and external leading,
 * average and greatest width; GetTextExtentPoint32 of "X";
 * GetCharWidth32 of 'X'). Then for the stock System font and MS Sans
 * Serif -13 where a unit is VX/WX of a pixel along the page and VY/WY up
 * it:
 *
 *   x1488 WX VX WY VY FACE: ext N... cw W float F abc A B C tm AVE MAX ext2 N
 *
 * (GetTextExtentPoint32 of 1 to 6 "X"s, GetCharWidth32 and
 * GetCharWidthFloatA of 'X' (%.9g), GetCharABCWidthsA of 'X' (0 0 0 where
 * refused), TEXTMETRIC's average and greatest width, the one "X" again).
 */
struct scale1487 {
    int w, v;
};

static const struct scale1487 scales1487[] = {
    {10, 1}, {5, 1}, {3, 1}, {3, 2}, {10, 3}, {10, 7}, {7, 1}, {7, 4}, {5, 2}, {7, 2}, {7, 6}, {9, 4}, {100, 1},
};

static void tm1487_line(HDC hdc, const char *name, const char *face, int height, HFONT font) {
    TEXTMETRICA tm;
    SIZE size;
    INT cw = 0;
    HGDIOBJ old = SelectObject(hdc, font);
    GetTextMetricsA(hdc, &tm);
    GetTextExtentPoint32A(hdc, "X", 1, &size);
    GetCharWidth32A(hdc, 'X', 'X', &cw);
    printf("tm1487 %s %s %d: tm %ld %ld %ld %ld %ld %ld %ld ext %ld %ld cw %d\n", name, face, height, tm.tmHeight, tm.tmAscent,
           tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, size.cx, size.cy, cw);
    SelectObject(hdc, old);
}

static void tm1487_case(HDC hdc, const char *name, int w, int v) {
    static const char *tt[] = {"DejaVu Serif", "DejaVu Sans", "Arial"};
    static const char *raster[] = {"MS Sans Serif", "Courier"};
    static const int cells[] = {8, 10, 13, 16, 20};
    int f, e, sign, c;
    for (f = 0; f < 3; f++) {
        for (sign = -1; sign <= 1; sign += 2) {
            for (e = 1; e <= 24; e++) {
                int height = sign * (int)((double)e * w / v + 0.5);
                HFONT font = CreateFontA(height, 0, 0, 0, 400, 0, 0, 0, ANSI_CHARSET, 0, 0, 0, 0, tt[f]);
                tm1487_line(hdc, name, tt[f], height, font);
                DeleteObject(font);
            }
        }
    }
    for (f = 0; f < 2; f++) {
        for (c = 0; c < 5; c++) {
            int height = -(int)((double)cells[c] * w / v + 0.5);
            HFONT font = CreateFontA(height, 0, 0, 0, 400, 0, 0, 0, ANSI_CHARSET, 0, 0, 0, 0, raster[f]);
            tm1487_line(hdc, name, raster[f], height, font);
            DeleteObject(font);
        }
    }
    tm1487_line(hdc, name, "System", 0, (HFONT)GetStockObject(SYSTEM_FONT));
}

static void tm1487(void) {
    int i, k;
    char name[64];
    for (i = 0; i < (int)(sizeof scales1487 / sizeof scales1487[0]); i++) {
        int w = scales1487[i].w, v = scales1487[i].v;
        for (k = 0; k < 3; k++) {
            HDC hdc = CreateCompatibleDC(NULL);
            if (k == 2) {
                XFORM x = {(float)v / (float)w, 0.0f, 0.0f, (float)v / (float)w, 0.0f, 0.0f};
                SetGraphicsMode(hdc, GM_ADVANCED);
                SetWorldTransform(hdc, &x);
                sprintf(name, "world%d/%d", v, w);
            } else {
                SetMapMode(hdc, MM_ANISOTROPIC);
                SetWindowExtEx(hdc, w, k == 0 ? w : 1, NULL);
                SetViewportExtEx(hdc, v, k == 0 ? v : 1, NULL);
                sprintf(name, k == 0 ? "aniso%d/%d" : "along%d/%d", v, w);
            }
            tm1487_case(hdc, name, w, v);
            DeleteDC(hdc);
        }
    }
}

static void x1488_line(HDC hdc, const char *label, const char *face, HFONT font) {
    static const char xs[] = "XXXXXX";
    TEXTMETRICA tm;
    SIZE size;
    INT cw = 0;
    FLOAT fw = 0.0f;
    ABC abc = {0, 0, 0};
    int n;
    HGDIOBJ old = SelectObject(hdc, font);
    printf("x1488 %s %s: ext", label, face);
    for (n = 1; n <= 6; n++) {
        GetTextExtentPoint32A(hdc, xs, n, &size);
        printf(" %ld", size.cx);
    }
    GetCharWidth32A(hdc, 'X', 'X', &cw);
    GetCharWidthFloatA(hdc, 'X', 'X', &fw);
    if (!GetCharABCWidthsA(hdc, 'X', 'X', &abc))
        abc.abcA = abc.abcB = abc.abcC = 0;
    GetTextMetricsA(hdc, &tm);
    GetTextExtentPoint32A(hdc, xs, 1, &size);
    printf(" cw %d float %.9g abc %d %u %d tm %ld %ld ext2 %ld\n", cw, fw, abc.abcA, abc.abcB, abc.abcC, tm.tmAveCharWidth,
           tm.tmMaxCharWidth, size.cx);
    SelectObject(hdc, old);
}

static void x1488(void) {
    static const int ups[][2] = {{3, 2}, {3, 1}, {1, 1}, {3, 4}, {9, 2}};
    static const int wxs[] = {3, 7, 10};
    int i, j, vx;
    char label[64];
    for (j = 0; j < (int)(sizeof ups / sizeof ups[0]); j++) {
        for (i = 0; i < 3; i++) {
            for (vx = 1; vx <= 40; vx++) {
                HDC hdc = CreateCompatibleDC(NULL);
                HFONT sans = CreateFontA(-13, 0, 0, 0, 400, 0, 0, 0, ANSI_CHARSET, 0, 0, 0, 0, "MS Sans Serif");
                SetMapMode(hdc, MM_ANISOTROPIC);
                SetWindowExtEx(hdc, wxs[i], ups[j][0], NULL);
                SetViewportExtEx(hdc, vx, ups[j][1], NULL);
                sprintf(label, "%d %d %d %d", wxs[i], vx, ups[j][0], ups[j][1]);
                x1488_line(hdc, label, "systemstock", (HFONT)GetStockObject(SYSTEM_FONT));
                x1488_line(hdc, label, "mssans13", sans);
                DeleteObject(sans);
                DeleteDC(hdc);
            }
        }
    }
}

int main(int argc, char **argv) {
    HDC screen = GetDC(NULL);
    HDC mem = CreateCompatibleDC(NULL);
    HDC bmp = CreateCompatibleDC(NULL);
    HBITMAP bitmap = CreateCompatibleBitmap(screen, 100, 100);
    HDC display = CreateDCA("DISPLAY", NULL, NULL, NULL);
    SelectObject(bmp, bitmap);
    one("screen", screen, 1);
    one("mem", mem, 0);
    one("bmp", bmp, 0);
    one("display", display, 0);
    DeleteDC(display);
    DeleteDC(bmp);
    DeleteDC(mem);
    DeleteObject(bitmap);
    ReleaseDC(NULL, screen);
    half1441();
    sweep1441();
    if (argc > 1) {
        static const char *files[] = {"DejaVuSerif.ttf", "DejaVuSans.ttf"};
        int k;
        for (k = 0; k < 2; k++) {
            char path[MAX_PATH];
            snprintf(path, sizeof path, "%s\\%s", argv[1], files[k]);
            printf("file %s added %d\n", files[k], AddFontResourceExA(path, FR_PRIVATE, 0));
        }
    }
    tm1487();
    x1488();
    printf("bits %d\n", (int)(sizeof(void *) * 8));
    return 0;
}
