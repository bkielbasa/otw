/* TrueType fonts under a mapping mode or world transform that scales
 * without turning (#1254): hfont1228.c found that Windows makes such a
 * font on the device and scales its metrics back to logical units; this
 * prints, for some of OTW's fonts at many heights, everything a program
 * measures a font with there, to tell how each value is scaled back and
 * rounded.
 *
 *     cl /nologo /W3 hfont1254.c gdi32.lib user32.lib
 *     hfont1254.exe REPO\fonts > hfont1254.txt
 *     hfont1254.exe REPO\fonts 1281 > hfont1281.txt
 *
 * Round 1281 (#1281): DejaVu Sans and Liberation Sans under world
 * transforms that scale x and y apart ((2, 1), (1, 2), (1, 3), (3, 1),
 * (2, 3), (3, 2), (1.5, 1), (1, 1.5), (1/2, 1), (2, -1)), GM_ADVANCED with
 * no world transform on mappings that scale x and y apart, and world
 * transforms on such mappings, flipping ones, at 21 heights and widths;
 * the same lines.
 *
 * Round 1354 (#1354): flips in GM_ADVANCED. The same lines for DejaVu
 * Sans and Liberation Sans under flips round 1281 has not (a world flip
 * of scale 1, world flips on MM_LOMETRIC, an isotropic and an anisotropic
 * mapping flipped, x or the window flipped, MM_LOENGLISH, a world flip
 * undone by the mapping's), then for DejaVu Sans at no height and -16 in
 * those and round 1281's flipping modes the picture of INK:
 *        pic MODE h HEIGHT L T R B: Y:X:DD.. ..
 *            (the device box of the ink drawn as `ink`, then each row
 *             from its first dark pixel: X and the darkness, 255 less the
 *             green, two hex digits a pixel, to the last dark one)
 *        cell MODE h HEIGHT L T R B          (the box of what TextOut draws
 *                                             with an OPAQUE red background)
 *        base MODE h HEIGHT L T R B          (the ink's box with TA_BASELINE)
 *
 *     hfont1254.exe REPO\fonts 1354 > hfont1354.txt
 *
 * Round 1374 (#1374): turns and shears. DejaVu Sans, Liberation Sans,
 * Carlito, Caladea (added from REPO\fonts) and Selawik under world
 * transforms that turn by 30, 45, 90, 180, 270 and 330 degrees, scale by
 * 2 by 3 or 2 by 1 before or after a turn, shear, and escapements of 90
 * and 30 degrees (GM_COMPATIBLE, GM_ADVANCED, on a turn or a scale), at
 * sixteen heights and widths (`MODES1374`, `SIZES1374`); the same lines,
 * after "font "FACE" weight W" alone.
 *
 *     hfont1254.exe REPO\fonts 1374 > hfont1374.txt
 *
 * Round 1282 (#1282): fonts of a device pixel or two (`MODES1282`), the
 * six faces, the same lines after "font "FACE" weight W" alone.
 *
 *     hfont1254.exe REPO\fonts 1282 > hfont1282.txt
 *
 * Round 1440 (#1440): widths of 0.05 to 0.40 of a device pixel where a
 * logical unit is a hundredth of one, in four faces, the same lines after
 * "font "FACE" weight W" alone.
 *
 *     hfont1254.exe REPO\fonts 1440 > hfont1440.txt
 *
 * Lines:
 *   file NAME added N
 *   dpi N N
 *   font "FACE" weight W: face "GOT"
 *   MODE h HEIGHT w WIDTH
 *        tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL AVERAGE MAX
 *        ext CX CY                       (GetTextExtentPoint32, TEXT)
 *        exex E1 .. E12                  (GetTextExtentExPoint's extents)
 *        long CX                         (GetTextExtentPoint32, LONG)
 *        cw W I                          (GetCharWidth32 of 'W', 'i')
 *        abc A B C A B C                 (GetCharABCWidths of 'W', 'i')
 *        gm BX BY OX OY IX IY            (GetGlyphOutline GGO_METRICS of
 *                                         'W', the identity MAT2)
 *        otm EM ASC DESC GAP CAP X L T R B MACASC MACDESC MACGAP
 *            USIZE UPOS SSIZE SPOS       (GetOutlineTextMetrics)
 *        ink L T R B N                   (the device box of the ink of
 *                                         INK drawn by TextOut at the
 *                                         logical origin, device (400,
 *                                         400), and how many pixels;
 *                                         "ink none" when nothing)
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static const char *FILES[] = {
    "DejaVuSans.ttf", "DejaVuSerif.ttf", "LiberationSans-Regular.ttf", "LiberationSans-Bold.ttf",
    "Carlito-Regular.ttf", "selawk.ttf",
};

typedef struct {
    const wchar_t *face;
    int weight;
} FACE;
static const FACE FACES[] = {
    {L"DejaVu Sans", 400}, {L"DejaVu Serif", 400}, {L"Liberation Sans", 400}, {L"Liberation Sans", 700},
    {L"Carlito", 400}, {L"Selawik", 400},
};

typedef struct {
    const char *name;
    int map;
    int wx, wy, vx, vy;
    double world[4];
} MODE;

static const MODE MODES[] = {
    {"text", MM_TEXT, 0, 0, 0, 0, {0}},
    {"x2", MM_ANISOTROPIC, 1, 1, 2, 2, {0}},
    {"x3", MM_ANISOTROPIC, 1, 1, 3, 3, {0}},
    {"half", MM_ANISOTROPIC, 2, 2, 1, 1, {0}},
    {"d3", MM_ANISOTROPIC, 3, 3, 2, 2, {0}},
    {"x3by2", MM_ANISOTROPIC, 2, 2, 3, 3, {0}},
    {"x2y3", MM_ANISOTROPIC, 1, 1, 2, 3, {0}},
    {"x3y2", MM_ANISOTROPIC, 1, 1, 3, 2, {0}},
    {"x1y2", MM_ANISOTROPIC, 1, 1, 1, 2, {0}},
    {"x2y1", MM_ANISOTROPIC, 1, 1, 2, 1, {0}},
    {"x2yneg2", MM_ANISOTROPIC, 1, 1, 2, -2, {0}},
    {"lometric", MM_LOMETRIC, 0, 0, 0, 0, {0}},
    {"himetric", MM_HIMETRIC, 0, 0, 0, 0, {0}},
    {"loenglish", MM_LOENGLISH, 0, 0, 0, 0, {0}},
    {"twips", MM_TWIPS, 0, 0, 0, 0, {0}},
    {"w2", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 2}},
    {"w1y3", MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 3}},
    {"whalf", MM_TEXT, 0, 0, 0, 0, {0.5, 0, 0, 0.5}},
};

static const MODE MODES1281[] = {
    {"text", MM_TEXT, 0, 0, 0, 0, {0}},
    {"w2y1", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 1}},
    {"w1y2", MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 2}},
    {"w1y3", MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 3}},
    {"w3y1", MM_TEXT, 0, 0, 0, 0, {3, 0, 0, 1}},
    {"w2y3", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 3}},
    {"w3y2", MM_TEXT, 0, 0, 0, 0, {3, 0, 0, 2}},
    {"w1.5y1", MM_TEXT, 0, 0, 0, 0, {1.5, 0, 0, 1}},
    {"w1y1.5", MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1.5}},
    {"whalfy1", MM_TEXT, 0, 0, 0, 0, {0.5, 0, 0, 1}},
    {"w2yneg1", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, -1}},
    {"adv+x2y1", MM_ANISOTROPIC, 1, 1, 2, 1, {1, 0, 0, 1}},
    {"adv+x1y3", MM_ANISOTROPIC, 1, 1, 1, 3, {1, 0, 0, 1}},
    {"w2y1+x1y2", MM_ANISOTROPIC, 1, 1, 1, 2, {2, 0, 0, 1}},
    {"w1y2+x2y1", MM_ANISOTROPIC, 1, 1, 2, 1, {1, 0, 0, 2}},
    {"w1y3+x2", MM_ANISOTROPIC, 1, 1, 2, 2, {1, 0, 0, 3}},
    {"w2yneg2", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, -2}},
    {"wneg2y1", MM_TEXT, 0, 0, 0, 0, {-2, 0, 0, 1}},
    {"adv+x2yneg2", MM_ANISOTROPIC, 1, 1, 2, -2, {1, 0, 0, 1}},
    {"adv+lometric", MM_LOMETRIC, 0, 0, 0, 0, {1, 0, 0, 1}},
};

/* Round 1354: these are measured, then MODES1354 and round 1281's flipping
 * modes (and (2, 1), the one they flip) pictured. */
static const MODE MODES1354[] = {
    {"w1yneg1", MM_TEXT, 0, 0, 0, 0, {1, 0, 0, -1}},
    {"wneg1y1", MM_TEXT, 0, 0, 0, 0, {-1, 0, 0, 1}},
    {"wneg2y2", MM_TEXT, 0, 0, 0, 0, {-2, 0, 0, 2}},
    {"adv+x1yneg1", MM_ANISOTROPIC, 1, 1, 1, -1, {1, 0, 0, 1}},
    {"w2yneg2+x1yneg1", MM_ANISOTROPIC, 1, 1, 1, -1, {2, 0, 0, -2}},
    {"lometric+w1yneg1", MM_LOMETRIC, 0, 0, 0, 0, {1, 0, 0, -1}},
    {"lometric+wneg1y1", MM_LOMETRIC, 0, 0, 0, 0, {-1, 0, 0, 1}},
    {"adv+loenglish", MM_LOENGLISH, 0, 0, 0, 0, {1, 0, 0, 1}},
    {"adv+x96yneg96by254", MM_ANISOTROPIC, 254, 254, 96, -96, {1, 0, 0, 1}},
    {"adv+iso2neg2", MM_ISOTROPIC, 1, 1, 2, -2, {1, 0, 0, 1}},
    {"adv+xneg2y2", MM_ANISOTROPIC, 1, 1, -2, 2, {1, 0, 0, 1}},
    {"adv+win1neg1x2", MM_ANISOTROPIC, 1, -1, 2, 2, {1, 0, 0, 1}},
};
/* Round 1374: turns and shears. c30 = cos 30, s30 = sin 30 and so on;
 * "s23r30" scales by (2, 3) then turns by 30 degrees (the matrix S R),
 * "r30s23" turns then scales (R S); "esc..." set lfEscapement and
 * lfOrientation to that many tenths of a degree (`esc` below). */
#define C30 0.86602540378
#define S45 0.70710678118
typedef struct {
    MODE m;
    int esc;
} TURN;
static const TURN MODES1374[] = {
    {{"text", MM_TEXT, 0, 0, 0, 0, {0}}, 0},
    {{"r30", MM_TEXT, 0, 0, 0, 0, {C30, 0.5, -0.5, C30}}, 0},
    {{"r45", MM_TEXT, 0, 0, 0, 0, {S45, S45, -S45, S45}}, 0},
    {{"r90", MM_TEXT, 0, 0, 0, 0, {0, 1, -1, 0}}, 0},
    {{"r180", MM_TEXT, 0, 0, 0, 0, {-1, 0, 0, -1}}, 0},
    {{"r270", MM_TEXT, 0, 0, 0, 0, {0, -1, 1, 0}}, 0},
    {{"r330", MM_TEXT, 0, 0, 0, 0, {C30, -0.5, 0.5, C30}}, 0},
    {{"r30x2", MM_TEXT, 0, 0, 0, 0, {2 * C30, 1, -1, 2 * C30}}, 0},
    {{"s23r30", MM_TEXT, 0, 0, 0, 0, {2 * C30, 1, -1.5, 3 * C30}}, 0},
    {{"r30s23", MM_TEXT, 0, 0, 0, 0, {2 * C30, 1.5, -1, 3 * C30}}, 0},
    {{"s23r45", MM_TEXT, 0, 0, 0, 0, {2 * S45, 2 * S45, -3 * S45, 3 * S45}}, 0},
    {{"r45s23", MM_TEXT, 0, 0, 0, 0, {2 * S45, 3 * S45, -2 * S45, 3 * S45}}, 0},
    {{"s23r90", MM_TEXT, 0, 0, 0, 0, {0, 2, -3, 0}}, 0},
    {{"r90s23", MM_TEXT, 0, 0, 0, 0, {0, 3, -2, 0}}, 0},
    {{"s21r30", MM_TEXT, 0, 0, 0, 0, {2 * C30, 1, -0.5, C30}}, 0},
    {{"r30s21", MM_TEXT, 0, 0, 0, 0, {2 * C30, 0.5, -1, C30}}, 0},
    {{"s12r90", MM_TEXT, 0, 0, 0, 0, {0, 1, -2, 0}}, 0},
    {{"shx", MM_TEXT, 0, 0, 0, 0, {1, 0, 0.5, 1}}, 0},
    {{"shxq", MM_TEXT, 0, 0, 0, 0, {1, 0, 0.25, 1}}, 0},
    {{"shy", MM_TEXT, 0, 0, 0, 0, {1, 0.5, 0, 1}}, 0},
    {{"x2+r30", MM_ANISOTROPIC, 1, 1, 2, 2, {C30, 0.5, -0.5, C30}}, 0},
    {{"esc900", MM_TEXT, 0, 0, 0, 0, {0}}, 900},
    {{"esc300", MM_TEXT, 0, 0, 0, 0, {0}}, 300},
    {{"adv+esc900", MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1}}, 900},
    {{"adv+esc300", MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1}}, 300},
    {{"w2y3+esc900", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 3}}, 900},
    {{"w2y3+esc300", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 3}}, 300},
    {{"r90+esc900", MM_TEXT, 0, 0, 0, 0, {0, 1, -1, 0}}, 900},
    {{"r30+esc300", MM_TEXT, 0, 0, 0, 0, {C30, 0.5, -0.5, C30}}, 300},
};
/* Round 1282: fonts of a device pixel or two. MM_TEXT at heights of 1 to
 * 5; a logical unit a tenth of a pixel (em heights -1 to -30, cells 1 to
 * 40, widths at -10, -16 and 16); a hundredth (ems of 1.30 to 1.70
 * pixels, cells 1.44 to 3.00, widths at ems of 0.6 to 1); MM_HIMETRIC, MM_TWIPS and MM_HIENGLISH with
 * widths and heights about 2 pixels. */
static const MODE MODES1282[] = {
    {"text", MM_TEXT, 0, 0, 0, 0, {0}},
    {"tenth", MM_ANISOTROPIC, 10, 10, 1, 1, {0}},
    {"hundredth", MM_ANISOTROPIC, 100, 100, 1, 1, {0}},
    {"himetric", MM_HIMETRIC, 0, 0, 0, 0, {0}},
    {"twips", MM_TWIPS, 0, 0, 0, 0, {0}},
    {"hienglish", MM_HIENGLISH, 0, 0, 0, 0, {0}},
};
static const char *FILES1374[] = {"Caladea-Regular.ttf"};
static const FACE FACES1374[] = {
    {L"DejaVu Sans", 400}, {L"Liberation Sans", 400}, {L"Carlito", 400}, {L"Caladea", 400}, {L"Selawik", 400},
};
static int escapement;

static const MODE PICTURED1281[] = {
    {"w2y1", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 1}},
    {"w2yneg1", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, -1}},
    {"w2yneg2", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, -2}},
    {"wneg2y1", MM_TEXT, 0, 0, 0, 0, {-2, 0, 0, 1}},
    {"adv+x2yneg2", MM_ANISOTROPIC, 1, 1, 2, -2, {1, 0, 0, 1}},
    {"adv+lometric", MM_LOMETRIC, 0, 0, 0, 0, {1, 0, 0, 1}},
};

typedef struct {
    int height, width;
} SIZEPAIR;
static const SIZEPAIR SIZES[] = {
    {0, 0}, {-7, 0}, {-8, 0}, {-11, 0}, {-13, 0}, {-16, 0}, {-20, 0}, {-37, 0},
    {8, 0}, {11, 0}, {13, 0}, {16, 0}, {24, 0}, {0, 10}, {-16, 10}, {16, 7},
};
static const SIZEPAIR SIZES1281[] = {
    {0, 0}, {-7, 0}, {-8, 0}, {-10, 0}, {-11, 0}, {-12, 0}, {-13, 0}, {-14, 0}, {-16, 0}, {-20, 0}, {-24, 0},
    {-30, 0}, {-37, 0}, {8, 0}, {11, 0}, {13, 0}, {16, 0}, {24, 0}, {0, 10}, {-16, 10}, {16, 7},
};
static const SIZEPAIR SIZES1374[] = {
    {0, 0}, {-8, 0}, {-11, 0}, {-13, 0}, {-16, 0}, {-20, 0}, {-24, 0}, {-37, 0},
    {8, 0}, {11, 0}, {13, 0}, {16, 0}, {24, 0}, {0, 10}, {-16, 10}, {16, 7},
};

static const wchar_t TEXT[] = L"Hello, World";
static const wchar_t LONGTEXT[] = L"The quick brown fox jumps over the lazy dog 0123456789 WAVE iiii";
static const wchar_t INK[] = L"Hello";

#define DW 1600
#define DH 900
static DWORD *bits;

static void line(HDC dc, const char *mode, const FACE *face, int height, int width) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWidth = width;
    lf.lfEscapement = lf.lfOrientation = escapement;
    lf.lfWeight = face->weight;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, face->face);
    HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
    TEXTMETRICW tm;
    SIZE size = {0}, ex = {0}, lsize = {0};
    INT exts[16] = {0};
    INT fit = 0, cw = 0, ci = 0;
    ABC aw = {0}, ai = {0};
    GLYPHMETRICS gm = {0};
    MAT2 identity = {{0, 1}, {0, 0}, {0, 0}, {0, 1}};
    char otmbuf[2048];
    OUTLINETEXTMETRICW *otm = (OUTLINETEXTMETRICW *)otmbuf;
    memset(otmbuf, 0, sizeof otmbuf);
    GetTextMetricsW(dc, &tm);
    GetTextExtentPoint32W(dc, TEXT, (int)wcslen(TEXT), &size);
    GetTextExtentExPointW(dc, TEXT, (int)wcslen(TEXT), 0, NULL, exts, &ex);
    GetTextExtentPoint32W(dc, LONGTEXT, (int)wcslen(LONGTEXT), &lsize);
    GetCharWidth32W(dc, 'W', 'W', &cw);
    GetCharWidth32W(dc, 'i', 'i', &ci);
    GetCharABCWidthsW(dc, 'W', 'W', &aw);
    GetCharABCWidthsW(dc, 'i', 'i', &ai);
    GetGlyphOutlineW(dc, 'W', GGO_METRICS, &gm, 0, NULL, &identity);
    if (!GetOutlineTextMetricsW(dc, sizeof otmbuf, otm))
        memset(otmbuf, 0, sizeof otmbuf);
    printf("%s h %d w %d tm %ld %ld %ld %ld %ld %ld %ld ext %ld %ld exex", mode, height, width, tm.tmHeight, tm.tmAscent, tm.tmDescent,
           tm.tmInternalLeading, tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, size.cx, size.cy);
    for (int k = 0; k < (int)wcslen(TEXT); k++)
        printf(" %d", exts[k]);
    printf(" long %ld cw %d %d abc %d %u %d %d %u %d gm %u %u %ld %ld %d %d", lsize.cx, cw, ci, aw.abcA, aw.abcB, aw.abcC, ai.abcA, ai.abcB,
           ai.abcC, gm.gmBlackBoxX, gm.gmBlackBoxY, gm.gmptGlyphOrigin.x, gm.gmptGlyphOrigin.y, gm.gmCellIncX, gm.gmCellIncY);
    printf(" otm %u %d %d %u %u %u %ld %ld %ld %ld %d %d %u %u %d %u %d", otm->otmEMSquare, otm->otmAscent, otm->otmDescent, otm->otmLineGap,
           otm->otmsCapEmHeight, otm->otmsXHeight, otm->otmrcFontBox.left, otm->otmrcFontBox.top, otm->otmrcFontBox.right,
           otm->otmrcFontBox.bottom, otm->otmMacAscent, otm->otmMacDescent, otm->otmMacLineGap, otm->otmsUnderscoreSize,
           otm->otmsUnderscorePosition, otm->otmsStrikeoutSize, otm->otmsStrikeoutPosition);
    memset(bits, 0xFF, DW * DH * 4);
    GdiFlush();
    TextOutW(dc, 0, 0, INK, (int)wcslen(INK));
    GdiFlush();
    int l = DW, t = DH, r = -1, b = -1, n = 0;
    for (int y = 0; y < DH; y++)
        for (int x = 0; x < DW; x++)
            if ((bits[y * DW + x] & 0xFFFFFF) != 0xFFFFFF) {
                n++;
                if (x < l) l = x;
                if (x > r) r = x;
                if (y < t) t = y;
                if (y > b) b = y;
            }
    if (r < 0)
        printf(" ink none\n");
    else
        printf(" ink %d %d %d %d %d\n", l, t, r + 1, b + 1, n);
    DeleteObject(SelectObject(dc, old));
}

/* The device box of what is not white; 0 when nothing. */
static int box(int *l, int *t, int *r, int *b) {
    *l = DW, *t = DH, *r = -1, *b = -1;
    for (int y = 0; y < DH; y++)
        for (int x = 0; x < DW; x++)
            if ((bits[y * DW + x] & 0xFFFFFF) != 0xFFFFFF) {
                if (x < *l) *l = x;
                if (x > *r) *r = x;
                if (y < *t) *t = y;
                if (y > *b) *b = y;
            }
    (*r)++, (*b)++;
    return *r > 0;
}

static void clear(void) {
    memset(bits, 0xFF, DW * DH * 4);
    GdiFlush();
}

/* Round 1354's picture, cell and baseline box of INK in DejaVu Sans. */
static void picture(HDC dc, const char *mode, int height) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWeight = 400;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, L"DejaVu Sans");
    HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
    int l, t, r, b;
    clear();
    TextOutW(dc, 0, 0, INK, (int)wcslen(INK));
    GdiFlush();
    printf("pic %s h %d", mode, height);
    if (!box(&l, &t, &r, &b))
        printf(" none");
    else {
        printf(" %d %d %d %d:", l, t, r, b);
        for (int y = t; y < b; y++) {
            int first = -1, last = -1;
            for (int x = l; x < r; x++)
                if ((bits[y * DW + x] & 0xFFFFFF) != 0xFFFFFF) {
                    if (first < 0) first = x;
                    last = x;
                }
            if (first < 0)
                continue;
            printf(" %d:%d:", y, first);
            for (int x = first; x <= last; x++)
                printf("%02x", 255 - (int)((bits[y * DW + x] >> 8) & 0xFF));
        }
    }
    printf("\n");
    clear();
    SetBkMode(dc, OPAQUE);
    SetBkColor(dc, RGB(255, 0, 0));
    TextOutW(dc, 0, 0, INK, (int)wcslen(INK));
    GdiFlush();
    SetBkMode(dc, TRANSPARENT);
    if (box(&l, &t, &r, &b))
        printf("cell %s h %d %d %d %d %d\n", mode, height, l, t, r, b);
    else
        printf("cell %s h %d none\n", mode, height);
    clear();
    UINT align = SetTextAlign(dc, TA_BASELINE);
    TextOutW(dc, 0, 0, INK, (int)wcslen(INK));
    GdiFlush();
    SetTextAlign(dc, align);
    if (box(&l, &t, &r, &b))
        printf("base %s h %d %d %d %d %d\n", mode, height, l, t, r, b);
    else
        printf("base %s h %d none\n", mode, height);
    DeleteObject(SelectObject(dc, old));
}

static int set_mode(HDC dc, const MODE *mode) {
    int saved = SaveDC(dc);
    SetMapMode(dc, mode->map);
    if (mode->map == MM_ANISOTROPIC || mode->map == MM_ISOTROPIC) {
        SetWindowExtEx(dc, mode->wx, mode->wy, NULL);
        SetViewportExtEx(dc, mode->vx, mode->vy, NULL);
    }
    SetViewportOrgEx(dc, 400, 400, NULL);
    if (mode->world[0] != 0 || mode->world[1] != 0) {
        XFORM x = {(FLOAT)mode->world[0], (FLOAT)mode->world[1], (FLOAT)mode->world[2], (FLOAT)mode->world[3], 0, 0};
        SetGraphicsMode(dc, GM_ADVANCED);
        if (!SetWorldTransform(dc, &x))
            printf("%s world refused\n", mode->name);
    }
    return saved;
}

int main(int argc, char **argv) {
    for (int k = 0; k < (int)(sizeof FILES / sizeof FILES[0]) && argc > 1; k++) {
        char path[MAX_PATH];
        snprintf(path, sizeof path, "%s\\%s", argv[1], FILES[k]);
        printf("file %s added %d\n", FILES[k], AddFontResourceExA(path, FR_PRIVATE, 0));
    }
    HDC screen = GetDC(NULL);
    HDC dc = CreateCompatibleDC(screen);
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = DW;
    bi.bmiHeader.biHeight = -DH;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    HBITMAP dib = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    SelectObject(dc, dib);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, RGB(0, 0, 0));
    printf("dpi %d %d\n", GetDeviceCaps(dc, LOGPIXELSX), GetDeviceCaps(dc, LOGPIXELSY));

    if (argc > 2 && strcmp(argv[2], "1374") == 0) {
        for (int k = 0; k < (int)(sizeof FILES1374 / sizeof FILES1374[0]); k++) {
            char path[MAX_PATH];
            snprintf(path, sizeof path, "%s\\%s", argv[1], FILES1374[k]);
            printf("file %s added %d\n", FILES1374[k], AddFontResourceExA(path, FR_PRIVATE, 0));
        }
        for (int f = 0; f < (int)(sizeof FACES1374 / sizeof FACES1374[0]); f++) {
            const FACE *face = &FACES1374[f];
            printf("font \"%ls\" weight %d\n", face->face, face->weight);
            for (int m = 0; m < (int)(sizeof MODES1374 / sizeof MODES1374[0]); m++) {
                int saved = set_mode(dc, &MODES1374[m].m);
                escapement = MODES1374[m].esc;
                for (int k = 0; k < (int)(sizeof SIZES1374 / sizeof SIZES1374[0]); k++)
                    line(dc, MODES1374[m].m.name, face, SIZES1374[k].height, SIZES1374[k].width);
                escapement = 0;
                RestoreDC(dc, saved);
            }
        }
        DeleteDC(dc);
        ReleaseDC(NULL, screen);
        return 0;
    }
    if (argc > 2 && strcmp(argv[2], "1282") == 0) {
        for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++) {
            const FACE *face = &FACES[f];
            printf("font \"%ls\" weight %d\n", face->face, face->weight);
            for (int m = 0; m < (int)(sizeof MODES1282 / sizeof MODES1282[0]); m++) {
                const MODE *mode = &MODES1282[m];
                int saved = set_mode(dc, mode);
                if (m == 0) {
                    for (int h = -4; h <= 5; h++)
                        if (h != 0)
                            line(dc, mode->name, face, h, 0);
                    line(dc, mode->name, face, -1, 1);
                    line(dc, mode->name, face, -2, 1);
                    line(dc, mode->name, face, -2, 3);
                    line(dc, mode->name, face, 2, 1);
                } else if (m == 1) {
                    for (int h = 1; h <= 30; h++)
                        line(dc, mode->name, face, -h, 0);
                    for (int h = 1; h <= 40; h++)
                        line(dc, mode->name, face, h, 0);
                    for (int w = 1; w <= 40; w += 3)
                        line(dc, mode->name, face, -10, w);
                    for (int w = 1; w <= 40; w += 3)
                        line(dc, mode->name, face, -16, w);
                    for (int w = 1; w <= 40; w += 3)
                        line(dc, mode->name, face, 16, w);
                    for (int h = 5; h <= 9; h++) {
                        line(dc, mode->name, face, -h, 10);
                        line(dc, mode->name, face, -h, 20);
                    }
                } else if (m == 2) {
                    for (int h = 130; h <= 170; h += 2)
                        line(dc, mode->name, face, -h, 0);
                    for (int h = 145; h <= 155; h += 2)
                        line(dc, mode->name, face, h - 1, 0);
                    for (int h = 150; h <= 300; h += 10)
                        line(dc, mode->name, face, h, 0);
                    for (int h = 60; h <= 100; h += 5)
                        line(dc, mode->name, face, -h, 100);
                    for (int h = 70; h <= 130; h += 10)
                        line(dc, mode->name, face, h, 100);
                } else {
                    static const SIZEPAIR WIDTHS[] = {{-16, 1}, {-16, 5}, {-16, 15}, {-16, 20}, {-16, 30}, {-16, 50},
                                                      {16, 1}, {16, 10}, {16, 15}, {16, 20}, {16, 30}, {-40, 0},
                                                      {-50, 0}, {-60, 0}, {40, 0}, {60, 0}, {80, 0}};
                    for (int k = 0; k < (int)(sizeof WIDTHS / sizeof WIDTHS[0]); k++)
                        line(dc, mode->name, face, WIDTHS[k].height, WIDTHS[k].width);
                }
                RestoreDC(dc, saved);
            }
        }
        DeleteDC(dc);
        ReleaseDC(NULL, screen);
        return 0;
    }
    /* Round 1440: widths of 0.05 to 0.40 of a device pixel (lfWidth 5 to
     * 40 where a logical unit is a hundredth of a pixel) at ems of 1, 1.6,
     * 3, 10 and 30 pixels and a cell of 1.6, in DejaVu Sans, Liberation
     * Sans, Carlito and Selawik: where a width makes a cell of its own. */
    if (argc > 2 && strcmp(argv[2], "1440") == 0) {
        static const MODE HUNDREDTH = {"hundredth", MM_ANISOTROPIC, 100, 100, 1, 1, {0}};
        static const int HEIGHTS1440[] = {-100, -160, 160, -300, -1000, -3000};
        static const int FACES1440[] = {0, 2, 4, 5};
        for (int f = 0; f < 4; f++) {
            const FACE *face = &FACES[FACES1440[f]];
            printf("font \"%ls\" weight %d\n", face->face, face->weight);
            int saved = set_mode(dc, &HUNDREDTH);
            for (int k = 0; k < (int)(sizeof HEIGHTS1440 / sizeof HEIGHTS1440[0]); k++)
                for (int w = 5; w <= 40; w++)
                    line(dc, HUNDREDTH.name, face, HEIGHTS1440[k], w);
            RestoreDC(dc, saved);
        }
        DeleteDC(dc);
        ReleaseDC(NULL, screen);
        return 0;
    }
    int round1354 = argc > 2 && strcmp(argv[2], "1354") == 0;
    int round1281 = round1354 || (argc > 2 && strcmp(argv[2], "1281") == 0);
    const MODE *modes = round1354 ? MODES1354 : round1281 ? MODES1281 : MODES;
    int nmodes = round1354   ? (int)(sizeof MODES1354 / sizeof MODES1354[0])
                 : round1281 ? (int)(sizeof MODES1281 / sizeof MODES1281[0])
                             : (int)(sizeof MODES / sizeof MODES[0]);
    const SIZEPAIR *sizes = round1281 ? SIZES1281 : SIZES;
    int nsizes = round1281 ? (int)(sizeof SIZES1281 / sizeof SIZES1281[0]) : (int)(sizeof SIZES / sizeof SIZES[0]);
    for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++) {
        /* Rounds 1281 and 1354: DejaVu Sans and Liberation Sans. */
        if (round1281 && f != 0 && f != 2)
            continue;
        const FACE *face = &FACES[f];
        wchar_t got[LF_FACESIZE] = L"";
        LOGFONTW lf = {0};
        lf.lfWeight = face->weight;
        lf.lfCharSet = DEFAULT_CHARSET;
        wcscpy(lf.lfFaceName, face->face);
        HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
        GetTextFaceW(dc, LF_FACESIZE, got);
        DeleteObject(SelectObject(dc, old));
        printf("font \"%ls\" weight %d: face \"%ls\"\n", face->face, face->weight, got);
        for (int m = 0; m < nmodes; m++) {
            const MODE *mode = &modes[m];
            int saved = set_mode(dc, mode);
            for (int k = 0; k < nsizes; k++)
                line(dc, mode->name, face, sizes[k].height, sizes[k].width);
            RestoreDC(dc, saved);
        }
    }
    if (round1354) {
        static const int HEIGHTS[] = {0, -16};
        for (int set = 0; set < 2; set++) {
            const MODE *list = set ? MODES1354 : PICTURED1281;
            int n = set ? (int)(sizeof MODES1354 / sizeof MODES1354[0]) : (int)(sizeof PICTURED1281 / sizeof PICTURED1281[0]);
            for (int m = 0; m < n; m++)
                for (int k = 0; k < 2; k++) {
                    int saved = set_mode(dc, &list[m]);
                    picture(dc, list[m].name, HEIGHTS[k]);
                    RestoreDC(dc, saved);
                }
        }
    }
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}
