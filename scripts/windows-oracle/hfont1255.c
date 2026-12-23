/* Raster fonts under a mapping mode or world transform (#1255): which
 * device strike Windows picks for a raster font (MS Sans Serif, MS
 * Serif, Courier, System, Fixedsys, Terminal, Small Fonts), whether it
 * stretches it, and what it reports in logical units.
 *
 *     cl /nologo /W3 hfont1255.c gdi32.lib user32.lib
 *     hfont1255.exe > hfont1255.txt
 *
 * Lines:
 *   dpi N N
 *   font "FACE"
 *   pick h HEIGHT w WIDTH tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL
 *        AVERAGE MAX PITCH
 *       (MM_TEXT: the device font each height and width selects)
 *   MODE h HEIGHT w WIDTH tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL
 *        AVERAGE MAX PITCH ext CX CY cw W I face "GOT" ink L T R B
 *       (TEXTMETRIC, GetTextExtentPoint32 of "Hello, World" and
 *        GetCharWidth32 of 'W' and 'i' in logical units; the device
 *        bounding box of the ink of "Hello" drawn by TextOut at the
 *        logical origin, which is device (400, 400); "ink none" when
 *        nothing was drawn)
 */
#include <windows.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

static const wchar_t *FACES[] = {L"MS Sans Serif", L"MS Serif", L"Courier", L"System", L"Fixedsys", L"Terminal", L"Small Fonts"};

typedef struct {
    const char *name;
    int map;
    int wx, wy, vx, vy;
    double world[4];
} MODE;

#define DEG30C 0.86602540378
#define DEG30S 0.5
static const MODE MODES[] = {
    {"text", MM_TEXT, 0, 0, 0, 0, {0}},
    {"x2", MM_ISOTROPIC, 1, 1, 2, 2, {0}},
    {"x3", MM_ISOTROPIC, 1, 1, 3, 3, {0}},
    {"half", MM_ISOTROPIC, 2, 2, 1, 1, {0}},
    {"d3", MM_ISOTROPIC, 3, 3, 2, 2, {0}},
    {"x2y1", MM_ANISOTROPIC, 1, 1, 2, 1, {0}},
    {"x1y2", MM_ANISOTROPIC, 1, 1, 1, 2, {0}},
    {"x2yneg2", MM_ANISOTROPIC, 1, 1, 2, -2, {0}},
    {"lometric", MM_LOMETRIC, 0, 0, 0, 0, {0}},
    {"twips", MM_TWIPS, 0, 0, 0, 0, {0}},
    {"w2", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 2}},
    {"w3y1", MM_TEXT, 0, 0, 0, 0, {3, 0, 0, 1}},
    {"rot30", MM_TEXT, 0, 0, 0, 0, {DEG30C, DEG30S, -DEG30S, DEG30C}},
    {"rot90", MM_TEXT, 0, 0, 0, 0, {0, 1, -1, 0}},
};

static const int HEIGHTS[] = {0, -6, -8, -10, -11, -13, -16, -20, -24, 6, 8, 10, 13, 16, 20, 24, 32, 40};
static const wchar_t TEXT[] = L"Hello, World";
static const wchar_t INK[] = L"Hello";

#define DW 1600
#define DH 800
static DWORD *bits;

static HFONT make(const wchar_t *face, int height, int width) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWidth = width;
    lf.lfWeight = 400;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, face);
    return CreateFontIndirectW(&lf);
}

static void pick(HDC dc, const wchar_t *face, int height, int width) {
    HGDIOBJ old = SelectObject(dc, make(face, height, width));
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    printf("pick h %d w %d tm %ld %ld %ld %ld %ld %ld %ld %d\n", height, width, tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading,
           tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmPitchAndFamily);
    DeleteObject(SelectObject(dc, old));
}

static void line(HDC dc, const char *mode, const wchar_t *face, int height, int width) {
    HGDIOBJ old = SelectObject(dc, make(face, height, width));
    TEXTMETRICW tm;
    SIZE size = {0};
    INT cw = 0, ci = 0;
    wchar_t got[LF_FACESIZE] = L"";
    GetTextMetricsW(dc, &tm);
    GetTextExtentPoint32W(dc, TEXT, (int)wcslen(TEXT), &size);
    GetCharWidth32W(dc, 'W', 'W', &cw);
    GetCharWidth32W(dc, 'i', 'i', &ci);
    GetTextFaceW(dc, LF_FACESIZE, got);
    memset(bits, 0xFF, DW * DH * 4);
    GdiFlush();
    TextOutW(dc, 0, 0, INK, (int)wcslen(INK));
    GdiFlush();
    int l = DW, t = DH, r = -1, b = -1;
    for (int y = 0; y < DH; y++)
        for (int x = 0; x < DW; x++)
            if ((bits[y * DW + x] & 0xFFFFFF) != 0xFFFFFF) {
                if (x < l) l = x;
                if (x > r) r = x;
                if (y < t) t = y;
                if (y > b) b = y;
            }
    printf("%s h %d w %d tm %ld %ld %ld %ld %ld %ld %ld %d ext %ld %ld cw %d %d face \"%ls\" ", mode, height, width, tm.tmHeight, tm.tmAscent,
           tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmPitchAndFamily, size.cx,
           size.cy, cw, ci, got);
    if (r < 0)
        printf("ink none\n");
    else
        printf("ink %d %d %d %d\n", l, t, r + 1, b + 1);
    DeleteObject(SelectObject(dc, old));
}

static void str1269(HDC dc);
static void wid1269(HDC dc);
static void ita1476(HDC dc);
static void fon1473(HDC dc);
static void ovh1486(HDC dc);

int main(int argc, char **argv) {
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
    if (argc > 1 && strcmp(argv[1], "str1269") == 0) {
        str1269(dc);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "wid1269") == 0) {
        wid1269(dc);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "ita1476") == 0) {
        ita1476(dc);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "fon1473") == 0) {
        fon1473(dc);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "ovh1486") == 0) {
        ovh1486(dc);
        return 0;
    }

    for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++) {
        const wchar_t *face = FACES[f];
        printf("font \"%ls\"\n", face);
        for (int h = -60; h <= 100; h++)
            pick(dc, face, h, 0);
        for (int w = 1; w <= 40; w++) {
            pick(dc, face, 0, w);
            pick(dc, face, 32, w);
        }
        for (int m = 0; m < (int)(sizeof MODES / sizeof MODES[0]); m++) {
            const MODE *mode = &MODES[m];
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
            for (int k = 0; k < (int)(sizeof HEIGHTS / sizeof HEIGHTS[0]); k++)
                line(dc, mode->name, face, HEIGHTS[k], 0);
            line(dc, mode->name, face, 0, 10);
            line(dc, mode->name, face, 16, 10);
            RestoreDC(dc, saved);
        }
    }
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}

/* Round str1269 (#1269): a stretched raster font's styles and ink, run as
 * `hfont1255.exe str1269`.
 *
 *   str FACE h H w W style STYLE tm HEIGHT ASCENT DESCENT INTERNAL AVERAGE
 *       MAX OVERHANG WEIGHT ITALIC UNDERLINED STRUCKOUT cw l W ext CX
 *       ink L T R B line L T R B rep NX NY MISS
 *
 * STYLE is plain, bold (700), italic, underline or strikeout. TEXTMETRIC,
 * GetCharWidth32 of 'l' and 'W', the extent of "Hello", the ink box of
 * "Hello" and of two spaces (the underline or strikeout alone; "none"
 * without ink) drawn by TextOut at (8, 8) in MM_TEXT, and for a stretch of
 * a strike NX along by NY up: how many pixels of the ink of "Hello" are
 * not the strike's (in the same style) at ((x - 8) / NX, (y - 8) / NY),
 * 0 where the stretch is the strike's pixels replicated.
 */
#define MW 800
#define MH 400
static unsigned char inked[2][MW * MH];

static HFONT styled(const wchar_t *face, int height, int width, int style) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWidth = width;
    lf.lfWeight = style == 1 ? 700 : 400;
    lf.lfItalic = style == 2;
    lf.lfUnderline = style == 3;
    lf.lfStrikeOut = style == 4;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, face);
    return CreateFontIndirectW(&lf);
}

/* The ink of `s` drawn at (8, 8) into `map`, its box into `box` (r < 0
 * for none). */
static void ink_of(HDC dc, const wchar_t *s, unsigned char *map, int box[4]) {
    memset(bits, 0xFF, DW * DH * 4);
    GdiFlush();
    TextOutW(dc, 8, 8, s, (int)wcslen(s));
    GdiFlush();
    box[0] = MW, box[1] = MH, box[2] = -1, box[3] = -1;
    for (int y = 0; y < MH; y++)
        for (int x = 0; x < MW; x++) {
            int on = (bits[y * DW + x] & 0xFFFFFF) != 0xFFFFFF;
            if (map)
                map[y * MW + x] = (unsigned char)on;
            if (on) {
                if (x < box[0]) box[0] = x;
                if (y < box[1]) box[1] = y;
                if (x + 1 > box[2]) box[2] = x + 1;
                if (y + 1 > box[3]) box[3] = y + 1;
            }
        }
}

static void print_box(const char *name, const int box[4]) {
    if (box[2] < 0)
        printf(" %s none", name);
    else
        printf(" %s %d %d %d %d", name, box[0], box[1], box[2], box[3]);
}

static void str1269(HDC dc) {
    static const char *STYLES[] = {"plain", "bold", "italic", "underline", "strikeout"};
    /* face, height, width, and the strike it stretches (height, width)
     * NX along by NY up; NX 0 for no stretch. */
    static const struct { const wchar_t *face; int h, w, bh, bw, nx, ny; } CASES[] = {
        {L"MS Sans Serif", 13, 0, 0, 0, 0, 0},
        {L"MS Sans Serif", 16, 0, 0, 0, 0, 0},
        {L"MS Sans Serif", 26, 0, 13, 0, 2, 2},
        {L"MS Sans Serif", 32, 0, 16, 0, 2, 2},
        {L"MS Sans Serif", 39, 0, 13, 0, 3, 3},
        {L"MS Sans Serif", 64, 0, 16, 0, 4, 4},
        {L"MS Sans Serif", 0, 14, 16, 0, 2, 1},
        {L"MS Sans Serif", 32, 21, 16, 0, 3, 2},
        {L"Courier", 26, 0, 13, 0, 2, 2},
        {L"System", 32, 0, 16, 0, 2, 2},
    };
    SetMapMode(dc, MM_TEXT);
    for (int c = 0; c < (int)(sizeof CASES / sizeof CASES[0]); c++) {
        for (int st = 0; st < 5; st++) {
            HFONT f = styled(CASES[c].face, CASES[c].h, CASES[c].w, st);
            HGDIOBJ old = SelectObject(dc, f);
            TEXTMETRICW tm;
            INT cl = 0, cw = 0;
            SIZE ext = {0};
            int box[4], line[4];
            GetTextMetricsW(dc, &tm);
            GetCharWidth32W(dc, 'l', 'l', &cl);
            GetCharWidth32W(dc, 'W', 'W', &cw);
            GetTextExtentPoint32W(dc, L"Hello", 5, &ext);
            ink_of(dc, L"  ", NULL, line);
            ink_of(dc, L"Hello", inked[0], box);
            SelectObject(dc, old);
            DeleteObject(f);
            printf("str %ls h %d w %d style %s tm %ld %ld %ld %ld %ld %ld %ld %ld %d %d %d cw %d %d ext %ld", CASES[c].face, CASES[c].h, CASES[c].w,
                   STYLES[st], tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmOverhang,
                   tm.tmWeight, tm.tmItalic, tm.tmUnderlined, tm.tmStruckOut, cl, cw, ext.cx);
            print_box("ink", box);
            print_box("line", line);
            if (CASES[c].nx) {
                int nx = CASES[c].nx, ny = CASES[c].ny, miss = 0, bbox[4];
                HFONT b = styled(CASES[c].face, CASES[c].bh, CASES[c].bw, st);
                old = SelectObject(dc, b);
                ink_of(dc, L"Hello", inked[1], bbox);
                SelectObject(dc, old);
                DeleteObject(b);
                for (int y = 0; y < MH; y++)
                    for (int x = 0; x < MW; x++) {
                        int want = 0;
                        if (x >= 8 && y >= 8) {
                            int bx = 8 + (x - 8) / nx, by = 8 + (y - 8) / ny;
                            want = inked[1][by * MW + bx];
                        }
                        miss += inked[0][y * MW + x] != want;
                    }
                printf(" rep %d %d %d", nx, ny, miss);
            }
            printf("\n");
        }
    }
}

/* Round wid1269 (#1269): the strike and stretch a width selects at a
 * height, run as `hfont1255.exe wid1269`: `font` and `pick` lines as
 * above, for five faces at thirteen heights and the widths 1 to 30.
 */
static void wid1269(HDC dc) {
    static const wchar_t *WFACES[] = {L"MS Sans Serif", L"MS Serif", L"Courier", L"System", L"Small Fonts"};
    static const int WHEIGHTS[] = {-11, -13, 8, 10, 12, 13, 14, 16, 20, 24, 26, 32, 40};
    SetMapMode(dc, MM_TEXT);
    for (int f = 0; f < (int)(sizeof WFACES / sizeof WFACES[0]); f++) {
        printf("font \"%ls\"\n", WFACES[f]);
        for (int k = 0; k < (int)(sizeof WHEIGHTS / sizeof WHEIGHTS[0]); k++)
            for (int w = 1; w <= 30; w++)
                pick(dc, WFACES[f], WHEIGHTS[k], w);
    }
}

/* Round ita1476 (#1476): a raster font emboldened and italicized, run as
 * `hfont1255.exe ita1476`. In MM_TEXT, for MS Sans Serif, MS Serif,
 * Courier and the System font, at their own strikes and stretched:
 *
 *   ita FACE h H w W style STYLE tm HEIGHT ASCENT AVERAGE MAX OVERHANG
 *       WEIGHT ITALIC ext X HELLO F ext16 HELLO cw X H F L abc RET A B C
 *       calc W bg L R rbg L R right L R cp DX ink L T R B line L T R B
 *   dump FACE h H w W style STYLE ch C x X0 cols N rows M
 *   |#..#...   (M rows, '#' ink, from device (X0, 8))
 *
 * STYLE is regular, bold (700), italic, bolditalic, italicunder (italic
 * and underlined) or italicstrike (italic and struck out). ext: Get
 * TextExtentPoint32W of "X", "Hello" and "f"; ext16 GetTextExtentPointW
 * of "Hello"; cw GetCharWidth32W of X, H, f and l; abc GetCharABCWidthsW
 * of 'H' (its result, then A B C, 0 0 0 when it fails); calc the width
 * of DrawTextW's DT_CALCRECT of "Hello"; bg the left and right of the
 * OPAQUE background of "Hello" drawn at (8, 8), rbg of it drawn TA_RIGHT
 * at (300, 8); right the ink's left and right drawn TA_RIGHT at (300, 8);
 * cp how far TA_UPDATECP moves the pen for "Hello"; ink the box of the
 * ink of "Hello" at (8, 8), line of "  " ("none" without ink). The dumps
 * are 'l', 'H', 'f' and "Hello" ("  " underlined or struck out) drawn at
 * (8, 8), the cell's rows, from 4 left of the origin to 4 past the
 * extent plus tmOverhang.
 */
static HFONT styled1476(const wchar_t *face, int height, int width, int style) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWidth = width;
    lf.lfWeight = (style == 1 || style == 3) ? 700 : 400;
    lf.lfItalic = style >= 2 && style != 1;
    lf.lfUnderline = style == 4;
    lf.lfStrikeOut = style == 5;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, face);
    return CreateFontIndirectW(&lf);
}

/* The left and right of what differs from `fill` after `s` is drawn at
 * (x, 8) OPAQUE (white on black ink) on a bitmap filled with `fill`. */
static void bg_of(HDC dc, const wchar_t *s, int x, int lr[2]) {
    for (int i = 0; i < DW * DH; i++)
        bits[i] = 0x808080;
    GdiFlush();
    SetBkMode(dc, OPAQUE);
    SetBkColor(dc, RGB(255, 255, 255));
    TextOutW(dc, x, 8, s, (int)wcslen(s));
    GdiFlush();
    SetBkMode(dc, TRANSPARENT);
    lr[0] = MW, lr[1] = -1;
    for (int y = 0; y < MH; y++)
        for (int xx = 0; xx < MW; xx++)
            if ((bits[y * DW + xx] & 0xFFFFFF) != 0x808080) {
                if (xx < lr[0]) lr[0] = xx;
                if (xx + 1 > lr[1]) lr[1] = xx + 1;
            }
}

static void ita1476(HDC dc) {
    static const char *STYLES[] = {"regular", "bold", "italic", "bolditalic", "italicunder", "italicstrike"};
    static const struct { const wchar_t *face; int h, w; } CASES[] = {
        {L"MS Sans Serif", 13, 0}, {L"MS Sans Serif", 16, 0}, {L"MS Sans Serif", 26, 0}, {L"MS Sans Serif", 32, 0},
        {L"MS Sans Serif", 0, 14}, {L"MS Sans Serif", 32, 21},
        {L"System", 16, 0}, {L"System", 32, 0},
        {L"Courier", 13, 0}, {L"Courier", 26, 0},
        {L"MS Serif", 13, 0}, {L"MS Serif", 16, 0}, {L"MS Serif", 26, 0}, {L"MS Serif", 32, 0},
    };
    static const wchar_t *DUMPS[] = {L"l", L"H", L"f", L"Hello"};
    SetMapMode(dc, MM_TEXT);
    for (int c = 0; c < (int)(sizeof CASES / sizeof CASES[0]); c++) {
        for (int st = 0; st < 6; st++) {
            HFONT f = styled1476(CASES[c].face, CASES[c].h, CASES[c].w, st);
            HGDIOBJ old = SelectObject(dc, f);
            TEXTMETRICW tm;
            SIZE ex = {0}, eh = {0}, ef = {0}, e16 = {0};
            INT cx = 0, ch = 0, cf = 0, cl = 0;
            ABC abc = {0};
            RECT calc = {0, 0, 0, 0};
            POINT cp;
            int box[4], linebox[4], bg[2], rbg[2], right[4];
            GetTextMetricsW(dc, &tm);
            GetTextExtentPoint32W(dc, L"X", 1, &ex);
            GetTextExtentPoint32W(dc, L"Hello", 5, &eh);
            GetTextExtentPoint32W(dc, L"f", 1, &ef);
            GetTextExtentPointW(dc, L"Hello", 5, &e16);
            GetCharWidth32W(dc, 'X', 'X', &cx);
            GetCharWidth32W(dc, 'H', 'H', &ch);
            GetCharWidth32W(dc, 'f', 'f', &cf);
            GetCharWidth32W(dc, 'l', 'l', &cl);
            BOOL abcok = GetCharABCWidthsW(dc, 'H', 'H', &abc);
            DrawTextW(dc, L"Hello", 5, &calc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            bg_of(dc, L"Hello", 8, bg);
            SetTextAlign(dc, TA_RIGHT);
            bg_of(dc, L"Hello", 300, rbg);
            memset(bits, 0xFF, DW * DH * 4);
            GdiFlush();
            TextOutW(dc, 300, 8, L"Hello", 5);
            GdiFlush();
            right[0] = MW, right[2] = -1;
            for (int y = 0; y < MH; y++)
                for (int x = 0; x < MW; x++)
                    if ((bits[y * DW + x] & 0xFFFFFF) != 0xFFFFFF) {
                        if (x < right[0]) right[0] = x;
                        if (x + 1 > right[2]) right[2] = x + 1;
                    }
            SetTextAlign(dc, TA_UPDATECP);
            MoveToEx(dc, 8, 8, NULL);
            TextOutW(dc, 0, 0, L"Hello", 5);
            GetCurrentPositionEx(dc, &cp);
            SetTextAlign(dc, TA_LEFT | TA_TOP | TA_NOUPDATECP);
            ink_of(dc, L"  ", NULL, linebox);
            ink_of(dc, L"Hello", NULL, box);
            printf("ita %ls h %d w %d style %s tm %ld %ld %ld %ld %ld %ld %d ext %ld %ld %ld ext16 %ld cw %d %d %d %d abc %d %d %u %d calc %ld bg %d %d rbg %d %d right %d %d cp %ld",
                   CASES[c].face, CASES[c].h, CASES[c].w, STYLES[st], tm.tmHeight, tm.tmAscent, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmOverhang,
                   tm.tmWeight, tm.tmItalic, ex.cx, eh.cx, ef.cx, e16.cx, cx, ch, cf, cl, abcok ? 1 : 0, abc.abcA, abc.abcB, abc.abcC,
                   calc.right - calc.left, bg[0], bg[1], rbg[0], rbg[1], right[0], right[2], cp.x - 8);
            print_box("ink", box);
            print_box("line", linebox);
            printf("\n");
            for (int d = 0; d < 4; d++) {
                const wchar_t *s = st >= 4 ? (d == 3 ? L"  " : NULL) : DUMPS[d];
                if (!s)
                    continue;
                SIZE se = {0};
                GetTextExtentPoint32W(dc, s, (int)wcslen(s), &se);
                int x0 = 4, cols = 4 + se.cx + tm.tmOverhang + 4, rows = tm.tmHeight;
                ink_of(dc, s, NULL, box);
                printf("dump %ls h %d w %d style %s ch %ls x %d cols %d rows %d\n", CASES[c].face, CASES[c].h, CASES[c].w, STYLES[st],
                       wcscmp(s, L"  ") == 0 ? L"spaces" : s, x0, cols, rows);
                for (int y = 8; y < 8 + rows; y++) {
                    putchar('|');
                    for (int x = x0; x < x0 + cols; x++)
                        putchar((bits[y * DW + x] & 0xFFFFFF) != 0xFFFFFF ? '#' : '.');
                    putchar('\n');
                }
            }
            SelectObject(dc, old);
            DeleteObject(f);
        }
    }
}

/* Round fon1473 (#1473): what the mapper may weigh besides the height and
 * width, run as `hfont1255.exe fon1473`:
 *
 *   enum "FACE" type T tm HEIGHT INTERNAL AVERAGE MAX WEIGHT ITALIC
 *        CHARSET PITCH aspect X Y
 *       (each font EnumFontFamiliesExW gives for the face, DEFAULT_CHARSET;
 *        T the FontType bits; aspect tmDigitizedAspectX and Y)
 *   asp "FACE" h H w W tm HEIGHT INTERNAL AVERAGE aspect X Y
 *       (the font a height selects, w 0, and for Small Fonts widths 1 to
 *        30 at heights 10 and 32, with its TEXTMETRIC's aspect)
 *   ansi "FACE" h H w W tm HEIGHT INTERNAL AVERAGE weight W charset C
 *       (as `pick`, asked ANSI_CHARSET instead of DEFAULT_CHARSET)
 */
static int CALLBACK fon1473_enum(const LOGFONTW *lf, const TEXTMETRICW *tm, DWORD type, LPARAM face) {
    (void)lf;
    printf("enum \"%ls\" type %lu tm %ld %ld %ld %ld %ld %d %d %d aspect %ld %ld\n", (const wchar_t *)face, type, tm->tmHeight, tm->tmInternalLeading,
           tm->tmAveCharWidth, tm->tmMaxCharWidth, tm->tmWeight, tm->tmItalic, tm->tmCharSet, tm->tmPitchAndFamily, tm->tmDigitizedAspectX,
           tm->tmDigitizedAspectY);
    return 1;
}

static void fon1473_asp(HDC dc, const wchar_t *face, int h, int w) {
    HGDIOBJ old = SelectObject(dc, make(face, h, w));
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    printf("asp \"%ls\" h %d w %d tm %ld %ld %ld aspect %ld %ld\n", face, h, w, tm.tmHeight, tm.tmInternalLeading, tm.tmAveCharWidth,
           tm.tmDigitizedAspectX, tm.tmDigitizedAspectY);
    DeleteObject(SelectObject(dc, old));
}

static void fon1473(HDC dc) {
    static const wchar_t *AFACES[] = {L"MS Sans Serif", L"MS Serif", L"Courier", L"System", L"Fixedsys", L"Small Fonts"};
    static const int AHEIGHTS[] = {-13, 10, 12, 26, 32};
    SetMapMode(dc, MM_TEXT);
    for (int f = 0; f < (int)(sizeof AFACES / sizeof AFACES[0]); f++) {
        LOGFONTW lf = {0};
        lf.lfCharSet = DEFAULT_CHARSET;
        wcscpy(lf.lfFaceName, AFACES[f]);
        EnumFontFamiliesExW(dc, &lf, fon1473_enum, (LPARAM)AFACES[f], 0);
    }
    for (int f = 0; f < (int)(sizeof AFACES / sizeof AFACES[0]); f++)
        for (int h = -30; h <= 60; h++)
            fon1473_asp(dc, AFACES[f], h, 0);
    for (int w = 1; w <= 30; w++) {
        fon1473_asp(dc, L"Small Fonts", 10, w);
        fon1473_asp(dc, L"Small Fonts", 32, w);
    }
    for (int f = 0; f < (int)(sizeof AFACES / sizeof AFACES[0]); f += 5)
        for (int k = 0; k < (int)(sizeof AHEIGHTS / sizeof AHEIGHTS[0]); k++)
            for (int w = 1; w <= 30; w++) {
                LOGFONTW lf = {0};
                lf.lfHeight = AHEIGHTS[k];
                lf.lfWidth = w;
                lf.lfWeight = 400;
                lf.lfCharSet = ANSI_CHARSET;
                wcscpy(lf.lfFaceName, AFACES[f]);
                HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
                TEXTMETRICW tm;
                GetTextMetricsW(dc, &tm);
                printf("ansi \"%ls\" h %d w %d tm %ld %ld %ld weight %ld charset %d\n", AFACES[f], AHEIGHTS[k], w, tm.tmHeight, tm.tmInternalLeading,
                       tm.tmAveCharWidth, tm.tmWeight, tm.tmCharSet);
                DeleteObject(SelectObject(dc, old));
            }
}

/* Round ovh1486 (#1486): where USER's text functions, ExtTextOut with
 * lpDx and the classic controls count a raster font's tmOverhang, run as
 * `hfont1255.exe ovh1486`. In MM_TEXT, for MS Sans Serif and the System
 * font at their strikes and twice up, regular, bold, italic and bold
 * italic, black on white; every line starts "ovh FACE h H style STYLE":
 *
 *   ... tm HEIGHT OVERHANG ext HELLO HI HELLOWORLD WORLD PATH
 *       ref HELLO HI          (the ink's left of TextOut at x 8, from 8)
 *   ... align LEFT WIDTH FORMAT o X r R
 *       (DrawTextW of "Hello", DT_SINGLELINE, in a rectangle from LEFT
 *        WIDTH wide; FORMAT left, center or right; X the origin, the
 *        ink's left less ref; R the ink's right, -1 for none)
 *   ... multi FORMAT o X1 X2  ("Hello\nHi" so drawn, each line's origin)
 *   ... calc ONE W MULTI W H THREE W H
 *       (DT_CALCRECT of "Hello" single-line, "Hello\nHi" and
 *        "Hi\nHello\nab")
 *   ... wb W LINES CW ...  (DT_CALCRECT | DT_WORDBREAK of "Hello World"
 *        in W: lines and width, W from its extent - 2 to + overhang + 2)
 *   ... wbnarrow W CW H    (the same in the extent of "Hello" + overhang)
 *   ... ell W LEN ...      (DrawTextW DT_END_ELLIPSIS | DT_MODIFYSTRING of
 *        "Hello World" in W: how long the string it leaves)
 *   ... path W LEN ...     (DT_PATH_ELLIPSIS of "ab\cd\Hello")
 *   ... tabs calc W draw L R tte TAB ONE tto TAB L R ONE
 *       (DT_EXPANDTABS of "ab\tHello": DT_CALCRECT's width and the ink
 *        drawn at 8; GetTabbedTextExtentW of it and of "Hello";
 *        TabbedTextOutW at 8 of it (returned width, ink) and of "Hello")
 *   ... dx bg L R bg2 L R nodx L R clip R dxclip R clipop L R
 *          bg2 L R bg3 L R bg4 L R
 *       (OPAQUE ExtTextOutW of "Hello" at 8 with lpDx the widths, each 2
 *        more, none: what changed on gray, left and right; then
 *        transparent with ETO_CLIPPED to 8..8+extent: the ink's right,
 *        without and with lpDx; ETO_CLIPPED | ETO_OPAQUE: background;
 *        last the white background alone with lpDx each 2 more, each 2
 *        less, the last 20 more: the second bg2, bg3, bg4)
 *   ... ctl KIND WIDTH o X t Y r R
 *       (a classic BUTTON or STATIC child WIDTH wide given the font by
 *        WM_SETFONT and drawn by WM_PRINTCLIENT: the black ink's origin
 *        as above, its top and right, inside 3 of the edges)
 */
static void fill1486(DWORD v) {
    GdiFlush();
    for (int i = 0; i < DW * DH; i++)
        bits[i] = v;
    GdiFlush();
}

/* The left and right (r one past) of pixels other than `fill` in
 * [x0, x1) x [y0, y1); -1 -1 for none; *top the first row with one. */
static void lr1486(int x0, int y0, int x1, int y1, DWORD fill, int lr[2], int *top) {
    GdiFlush();
    lr[0] = -1, lr[1] = -1;
    if (top)
        *top = -1;
    for (int y = y0; y < y1; y++)
        for (int x = x0; x < x1; x++)
            if ((bits[y * DW + x] & 0xFFFFFF) != fill) {
                if (lr[0] < 0 || x < lr[0]) lr[0] = x;
                if (x + 1 > lr[1]) lr[1] = x + 1;
                if (top && *top < 0) *top = y;
            }
}

static LRESULT CALLBACK parent1486(HWND w, UINT m, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(w, m, wp, lp);
}

static void ovh1486(HDC dc) {
    static const char *STYLES[] = {"regular", "bold", "italic", "bolditalic"};
    static const struct { const wchar_t *face; int h; } CASES[] = {
        {L"MS Sans Serif", 13}, {L"MS Sans Serif", 26}, {L"System", 16}, {L"System", 32},
    };
    static const char *FORMATS[] = {"left", "center", "right"};
    static const UINT FMT[] = {DT_LEFT, DT_CENTER, DT_RIGHT};
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = parent1486;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"ovh1486";
    wc.hbrBackground = (HBRUSH)(COLOR_3DFACE + 1);
    RegisterClassW(&wc);
    HWND parent = CreateWindowExW(0, L"ovh1486", L"", WS_POPUP, 0, 0, 400, 200, NULL, NULL, wc.hInstance, NULL);
    SetMapMode(dc, MM_TEXT);
    SetTextColor(dc, RGB(0, 0, 0));
    for (int c = 0; c < (int)(sizeof CASES / sizeof CASES[0]); c++) {
        for (int st = 0; st < 4; st++) {
            char head[96];
            snprintf(head, sizeof head, "ovh %ls h %d style %s", CASES[c].face, CASES[c].h, STYLES[st]);
            HFONT f = styled1476(CASES[c].face, CASES[c].h, 0, st);
            HGDIOBJ old = SelectObject(dc, f);
            TEXTMETRICW tm;
            GetTextMetricsW(dc, &tm);
            int H = tm.tmHeight, ov = tm.tmOverhang;
            SIZE eh, ei, ehw, ew, ep;
            GetTextExtentPoint32W(dc, L"Hello", 5, &eh);
            GetTextExtentPoint32W(dc, L"Hi", 2, &ei);
            GetTextExtentPoint32W(dc, L"Hello World", 11, &ehw);
            GetTextExtentPoint32W(dc, L"World", 5, &ew);
            GetTextExtentPoint32W(dc, L"ab\\cd\\Hello", 11, &ep);
            int lr[2], lr2[2], top, refh, refi;
            SetBkMode(dc, TRANSPARENT);
            fill1486(0xFFFFFF);
            TextOutW(dc, 8, 8, L"Hello", 5);
            lr1486(0, 8, MW, 8 + H, 0xFFFFFF, lr, NULL);
            refh = lr[0] - 8;
            fill1486(0xFFFFFF);
            TextOutW(dc, 8, 8, L"Hi", 2);
            lr1486(0, 8, MW, 8 + H, 0xFFFFFF, lr, NULL);
            refi = lr[0] - 8;
            printf("%s tm %d %d ext %ld %ld %ld %ld %ld ref %d %d\n", head, H, ov, eh.cx, ei.cx, ehw.cx, ew.cx, ep.cx, refh, refi);

            static const int RECTS[3][2] = {{8, 200}, {8, 201}, {9, 200}};
            for (int r = 0; r < 3; r++)
                for (int k = 0; k < 3; k++) {
                    RECT rc = {RECTS[r][0], 8, RECTS[r][0] + RECTS[r][1], 8 + 2 * H};
                    fill1486(0xFFFFFF);
                    DrawTextW(dc, L"Hello", 5, &rc, FMT[k] | DT_SINGLELINE | DT_NOPREFIX);
                    lr1486(0, 8, MW, 8 + H, 0xFFFFFF, lr, NULL);
                    printf("%s align %d %d %s o %d r %d\n", head, RECTS[r][0], RECTS[r][1], FORMATS[k], lr[0] < 0 ? -999 : lr[0] - refh, lr[1]);
                }
            for (int k = 1; k < 3; k++) {
                RECT rc = {8, 8, 208, 8 + 3 * H};
                fill1486(0xFFFFFF);
                DrawTextW(dc, L"Hello\nHi", -1, &rc, FMT[k] | DT_NOPREFIX);
                lr1486(0, 8, MW, 8 + H, 0xFFFFFF, lr, NULL);
                lr1486(0, 8 + H, MW, 8 + 2 * H, 0xFFFFFF, lr2, NULL);
                printf("%s multi %s o %d %d\n", head, FORMATS[k], lr[0] - refh, lr2[0] - refi);
            }

            RECT c1 = {0, 0, 0, 0}, c2 = {0, 0, 0, 0}, c3 = {0, 0, 0, 0};
            DrawTextW(dc, L"Hello", 5, &c1, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            DrawTextW(dc, L"Hello\nHi", -1, &c2, DT_CALCRECT | DT_NOPREFIX);
            DrawTextW(dc, L"Hi\nHello\nab", -1, &c3, DT_CALCRECT | DT_NOPREFIX);
            printf("%s calc %ld %ld %ld %ld %ld\n", head, c1.right, c2.right, c2.bottom, c3.right, c3.bottom);

            printf("%s wb", head);
            for (int k = -2; k <= ov + 2; k++) {
                RECT rc = {0, 0, ehw.cx + k, 0};
                DrawTextW(dc, L"Hello World", 11, &rc, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
                printf(" %ld %ld %ld", ehw.cx + k, rc.bottom / H, rc.right);
            }
            printf("\n");
            {
                RECT rc = {0, 0, eh.cx + ov, 0};
                DrawTextW(dc, L"Hello World", 11, &rc, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
                printf("%s wbnarrow %ld %ld %ld\n", head, eh.cx + ov, rc.right, rc.bottom);
            }

            for (int p = 0; p < 2; p++) {
                const wchar_t *s = p ? L"ab\\cd\\Hello" : L"Hello World";
                int base = p ? ep.cx : ehw.cx;
                printf("%s %s", head, p ? "path" : "ell");
                for (int k = -14; k <= ov + 2; k++) {
                    wchar_t buf[64];
                    wcscpy(buf, s);
                    RECT rc = {8, 8, 8 + base + k, 8 + 2 * H};
                    fill1486(0xFFFFFF);
                    DrawTextW(dc, buf, -1, &rc, DT_SINGLELINE | DT_NOPREFIX | DT_MODIFYSTRING | (p ? DT_PATH_ELLIPSIS : DT_END_ELLIPSIS));
                    printf(" %d %d", base + k, (int)wcslen(buf));
                }
                printf("\n");
            }

            {
                RECT rc = {0, 0, 0, 0};
                DrawTextW(dc, L"ab\tHello", 8, &rc, DT_CALCRECT | DT_SINGLELINE | DT_EXPANDTABS | DT_NOPREFIX);
                RECT rd = {8, 8, 408, 8 + 2 * H};
                fill1486(0xFFFFFF);
                DrawTextW(dc, L"ab\tHello", 8, &rd, DT_SINGLELINE | DT_EXPANDTABS | DT_NOPREFIX);
                lr1486(0, 8, MW, 8 + H, 0xFFFFFF, lr, NULL);
                DWORD t1 = GetTabbedTextExtentW(dc, L"ab\tHello", 8, 0, NULL);
                DWORD t2 = GetTabbedTextExtentW(dc, L"Hello", 5, 0, NULL);
                fill1486(0xFFFFFF);
                LONG o1 = TabbedTextOutW(dc, 8, 8, L"ab\tHello", 8, 0, NULL, 8);
                lr1486(0, 8, MW, 8 + H, 0xFFFFFF, lr2, NULL);
                LONG o2 = TabbedTextOutW(dc, 8, 8 + 2 * H, L"Hello", 5, 0, NULL, 8);
                printf("%s tabs calc %ld draw %d %d tte %d %d tto %d %d %d %d\n", head, rc.right, lr[0], lr[1], (int)LOWORD(t1), (int)LOWORD(t2),
                       (int)LOWORD(o1), lr2[0], lr2[1], (int)LOWORD(o2));
            }

            {
                INT dx[5], dx2[5];
                for (int i = 0; i < 5; i++) {
                    GetCharWidth32W(dc, L"Hello"[i], L"Hello"[i], &dx[i]);
                    dx2[i] = dx[i] + 2;
                }
                int bg[2], bg2[2], nodx[2], clip[2], dxclip[2], clipop[2];
                SetBkMode(dc, OPAQUE);
                SetBkColor(dc, RGB(255, 255, 255));
                fill1486(0x808080);
                ExtTextOutW(dc, 8, 8, 0, NULL, L"Hello", 5, dx);
                lr1486(0, 0, MW, MH, 0x808080, bg, NULL);
                fill1486(0x808080);
                ExtTextOutW(dc, 8, 8, 0, NULL, L"Hello", 5, dx2);
                lr1486(0, 0, MW, MH, 0x808080, bg2, NULL);
                fill1486(0x808080);
                ExtTextOutW(dc, 8, 8, 0, NULL, L"Hello", 5, NULL);
                lr1486(0, 0, MW, MH, 0x808080, nodx, NULL);
                RECT rc = {8, 8, 8 + eh.cx, 8 + H};
                fill1486(0x808080);
                ExtTextOutW(dc, 8, 8, ETO_CLIPPED | ETO_OPAQUE, &rc, L"Hello", 5, NULL);
                lr1486(0, 0, MW, MH, 0x808080, clipop, NULL);
                SetBkMode(dc, TRANSPARENT);
                fill1486(0xFFFFFF);
                ExtTextOutW(dc, 8, 8, ETO_CLIPPED, &rc, L"Hello", 5, NULL);
                lr1486(0, 0, MW, MH, 0xFFFFFF, clip, NULL);
                fill1486(0xFFFFFF);
                ExtTextOutW(dc, 8, 8, ETO_CLIPPED, &rc, L"Hello", 5, dx);
                lr1486(0, 0, MW, MH, 0xFFFFFF, dxclip, NULL);
                printf("%s dx bg %d %d bg2 %d %d nodx %d %d clip %d dxclip %d clipop %d %d", head, bg[0], bg[1], bg2[0], bg2[1], nodx[0], nodx[1],
                       clip[1], dxclip[1], clipop[0], clipop[1]);
                /* The white background alone (not the ink) with lpDx the
                 * widths 2 more, 2 less, the last 20 more. */
                INT dxs[3][5];
                for (int i = 0; i < 5; i++) {
                    dxs[0][i] = dx[i] + 2;
                    dxs[1][i] = dx[i] - 2;
                    dxs[2][i] = dx[i] + (i == 4 ? 20 : 0);
                }
                SetBkMode(dc, OPAQUE);
                for (int k = 0; k < 3; k++) {
                    fill1486(0x808080);
                    ExtTextOutW(dc, 8, 8, 0, NULL, L"Hello", 5, dxs[k]);
                    GdiFlush();
                    int l = -1, r = -1;
                    for (int y = 0; y < MH; y++)
                        for (int x = 0; x < MW; x++)
                            if ((bits[y * DW + x] & 0xFFFFFF) == 0xFFFFFF) {
                                if (l < 0 || x < l) l = x;
                                if (x + 1 > r) r = x + 1;
                            }
                    printf(" bg%d %d %d", k + 2, l, r);
                }
                SetBkMode(dc, TRANSPARENT);
                printf("\n");
            }

            static const struct { const char *name; const wchar_t *cls; DWORD style; int w, h; } CTLS[] = {
                {"button", L"BUTTON", BS_PUSHBUTTON, 100, 24}, {"button", L"BUTTON", BS_PUSHBUTTON, 101, 24},
                {"static-center", L"STATIC", SS_CENTER, 100, 20}, {"static-center", L"STATIC", SS_CENTER, 101, 20},
                {"static-right", L"STATIC", SS_RIGHT, 100, 20},
            };
            for (int k = 0; k < (int)(sizeof CTLS / sizeof CTLS[0]); k++) {
                HWND w = CreateWindowExW(0, CTLS[k].cls, L"Hello", WS_CHILD | CTLS[k].style, 0, 0, CTLS[k].w, CTLS[k].h, parent, NULL, wc.hInstance, NULL);
                SendMessageW(w, WM_SETFONT, (WPARAM)f, FALSE);
                fill1486(0xFFFFFF);
                int saved = SaveDC(dc);
                SendMessageW(w, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
                RestoreDC(dc, saved);
                GdiFlush();
                /* black ink only, inside 3 of the edges */
                int l = -1, r = -1, t = -1;
                for (int y = 3; y < CTLS[k].h - 3; y++)
                    for (int x = 3; x < CTLS[k].w - 3; x++)
                        if ((bits[y * DW + x] & 0xFFFFFF) == 0) {
                            if (l < 0 || x < l) l = x;
                            if (x + 1 > r) r = x + 1;
                            if (t < 0) t = y;
                        }
                printf("%s ctl %s %d o %d t %d r %d\n", head, CTLS[k].name, CTLS[k].w, l < 0 ? -999 : l - refh, t, r);
                DestroyWindow(w);
            }
            SelectObject(dc, old);
            DeleteObject(f);
        }
    }
    DestroyWindow(parent);
}
