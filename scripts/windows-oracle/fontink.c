/* Where GDI puts the ink of the fonts OTW ships (#904), and the widths
 * CLEARTYPE_NATURAL_QUALITY gives them (#903). Run by the windows-oracle
 * workflow:
 *
 *     cl /nologo /W3 fontink.c gdi32.lib user32.lib
 *     fontink.exe REPO\fonts > fontink.txt
 *     fontink.exe REPO\fonts outlines > fontink-outlines.txt
 *
 * Lines:
 *   font "FACE" weight W italic I
 *   h HEIGHT                            (a LOGFONT height)
 *   b X,Y,W,H ...                       (GetGlyphOutlineW(GGO_METRICS) of
 *                                        U+0020..U+007E, lfQuality 0:
 *                                        gmptGlyphOrigin and gmBlackBox;
 *                                        heights of the list BOXES)
 *   differs abc CODE:A,B,C ...          (GetCharABCWidthsW where A is not
 *                                        the origin's x or B not the box)
 *   differs box Q CODE:X,Y,W,H ...      (GGO_METRICS in lfQuality Q, where
 *                                        it is not quality 0's)
 *   n N N N ...                         (GetCharWidth32W in lfQuality 6)
 *   n = w                               (the same as lfQuality 0's)
 *   na A,B,C ...                        (GetCharABCWidthsW in lfQuality 6,
 *                                        heights of BOXES)
 *   nf N N N ...                        (GetCharWidthFloatW in lfQuality
 *                                        6, in 256ths, where not whole)
 *   t Q LEFT RIGHT WIDTH "TEXT"         (TextOutW at x 10 in lfQuality Q:
 *                                        the first and the last column
 *                                        with ink, and
 *                                        GetTextExtentPoint32W)
 *   d Q LEFT RIGHT WIDTH "TEXT"         (DrawTextW, the same)
 *   g CODE X,Y,W,H ROW/ROW/...          (GGO_BITMAP in lfQuality 3: the
 *                                        origin, the box and each row's
 *                                        bits in hex; faces and heights
 *                                        of the list BITMAPS)
 *   p Q CODE ROW/ROW/...                (TextOutW of one character at
 *                                        (8, 8) in lfQuality Q: each row
 *                                        of the cell, a digit 0..9 per
 *                                        pixel for how dark; DejaVu Sans
 *                                        -16 only)
 *
 * With "outlines", for every face and every height of BOXES:
 *   o CODE X,Y l X,Y ... q X,Y ... ; X,Y ...
 *                                       (GGO_NATIVE in lfQuality 3: each
 *                                        contour's start, then its lines
 *                                        and splines, in 64ths of a
 *                                        pixel; a value that is not a
 *                                        whole 64th is in 65536ths with
 *                                        a ' after it)
 *   o4 CODE ...                         (the same in lfQuality 4, where it
 *                                        is not lfQuality 3's)
 *   g CODE X,Y,W,H ROW/ROW/...          (GGO_BITMAP in lfQuality 3)
 *   a CODE X,Y,W,H ROW/ROW/...          (GGO_GRAY4_BITMAP in lfQuality 4:
 *                                        a character 0..9, a..g per pixel
 *                                        for its level of 16)
 *   a8 CODE X,Y,W,H ROW/ROW/...         (GGO_GRAY8_BITMAP in lfQuality 4:
 *                                        two digits per pixel, its level
 *                                        of 64; faces and heights of
 *                                        BITMAPS)
 *   x Q CODE X0 ROW/ROW/...             (TextOutW of one character at
 *                                        (8, 8) in lfQuality Q (3, 4): two
 *                                        hex digits per pixel for how
 *                                        dark, from column X0 of the
 *                                        surface; faces and heights of
 *                                        BITMAPS)
 *
 * With "cleartype" (#966, #967), for the faces and heights of BITMAPS:
 *   o5 CODE ...                         (GGO_NATIVE in lfQuality 5,
 *                                        CLEARTYPE_QUALITY, as `o`)
 *   b5 CODE X,Y,W,H                     (GGO_METRICS in lfQuality 5)
 *   c CODE X0 ROW/ROW/...               (TextOutW of one character at
 *                                        (8, 8) in lfQuality 5: six hex
 *                                        digits per pixel, its red, green
 *                                        and blue, from column X0)
 *
 * With "smooth1756" (#1756): a line of Selawik on light and dark
 * backgrounds in three lfQualities, and the smoothing parameters (see
 * `smooth1756`).
 *
 * With "cleartype1766" (#1766, #1763): Selawik's ClearType stems, its
 * emboldening at 600 and 700, ClearType over an alpha, and which of
 * Selawik's files a name and weight select (see `cleartype1766`).
 *
 * With "cleartype1775" (#1775): ClearType of the faces with programs and
 * of Wine's Tahoma (renamed, see `cleartype1775`).
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define FIRST 0x20
#define LAST 0x7E
#define COUNT (LAST - FIRST + 1)

static const char *FILES[] = {
    "DejaVuSans.ttf", "DejaVuSans-Bold.ttf", "DejaVuSans-Oblique.ttf", "DejaVuSerif.ttf", "DejaVuSansMono.ttf",
    "LiberationSans-Regular.ttf", "LiberationSans-Bold.ttf", "LiberationSans-Italic.ttf", "LiberationSerif-Regular.ttf",
    "LiberationMono-Regular.ttf", "Carlito-Regular.ttf", "Carlito-Bold.ttf", "Carlito-Italic.ttf", "Caladea-Regular.ttf",
    "Gelasio-Regular.ttf", "selawk.ttf", "Inconsolata-SemiExpanded.ttf",
};

typedef struct {
    const wchar_t *face;
    int weight;
    int italic;
    int bitmaps;
} FACE;
static const FACE FACES[] = {
    {L"DejaVu Sans", 400, 0, 1},
    {L"DejaVu Sans", 700, 0, 0},
    {L"DejaVu Sans", 400, 1, 0},
    {L"DejaVu Serif", 400, 0, 0},
    {L"DejaVu Sans Mono", 400, 0, 0},
    {L"Liberation Sans", 400, 0, 1},
    {L"Liberation Sans", 700, 0, 0},
    {L"Liberation Sans", 400, 1, 0},
    {L"Liberation Serif", 400, 0, 0},
    {L"Liberation Mono", 400, 0, 0},
    {L"Carlito", 400, 0, 1},
    {L"Carlito", 700, 0, 0},
    {L"Carlito", 400, 1, 0},
    {L"Caladea", 400, 0, 0},
    {L"Gelasio", 400, 0, 0},
    {L"Selawik", 400, 0, 0},
    {L"Inconsolata SemiExpanded", 400, 0, 0},
};

static const int HEIGHTS[] = {8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 28, 32, 36, 48};
#define HEIGHT_COUNT (sizeof HEIGHTS / sizeof HEIGHTS[0])
static const int BOXES[] = {-8, -9, -10, -11, -12, -13, -14, -15, -16, -17, -18, -20, -24, -32, 16, 20};
static const int BITMAPS[] = {-11, -13, -16};
static const wchar_t *TEXTS[] = {L"AVATAR To office", L"nnnnn mm nnnnnn"};

#define W 400
#define H 80
static DWORD *bits;
static HDC dc;
static void cleartype1766(const char *fonts);
static void cleartype1775(const char *fonts);
static const MAT2 identity = {{0, 1}, {0, 0}, {0, 0}, {0, 1}};

static int in_list(const int *list, int count, int value) {
    for (int i = 0; i < count; i++)
        if (list[i] == value)
            return 1;
    return 0;
}

static HFONT make(const FACE *face, int height, int quality) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWeight = face->weight;
    lf.lfItalic = (BYTE)face->italic;
    lf.lfCharSet = DEFAULT_CHARSET;
    lf.lfQuality = (BYTE)quality;
    wcscpy(lf.lfFaceName, face->face);
    return CreateFontIndirectW(&lf);
}

static void clear(void) {
    for (int i = 0; i < W * H; i++)
        bits[i] = 0x00FFFFFF;
}

/* The first and the last column that is not white. */
static void ink(int *left, int *right) {
    *left = -1;
    *right = -1;
    GdiFlush();
    for (int x = 0; x < W; x++)
        for (int y = 0; y < H; y++)
            if ((bits[y * W + x] & 0xFFFFFF) != 0xFFFFFF) {
                if (*left < 0)
                    *left = x;
                *right = x;
                break;
            }
}

static void texts(const FACE *face, int height) {
    static const int QUALITY[] = {0, 3, 4, 5, 6};
    for (int q = 0; q < 5; q++) {
        HFONT font = make(face, height, QUALITY[q]);
        HGDIOBJ old = SelectObject(dc, font);
        for (int t = 0; t < 2; t++) {
            int n = (int)wcslen(TEXTS[t]), left, right;
            SIZE size = {0};
            GetTextExtentPoint32W(dc, TEXTS[t], n, &size);
            clear();
            TextOutW(dc, 10, 10, TEXTS[t], n);
            ink(&left, &right);
            printf("t %d %d %d %ld \"%ls\"\n", QUALITY[q], left, right, size.cx, TEXTS[t]);
            RECT rc = {0, 0, 0, 0};
            DrawTextW(dc, TEXTS[t], n, &rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            int calc = rc.right;
            SetRect(&rc, 10, 10, W, H);
            clear();
            DrawTextW(dc, TEXTS[t], n, &rc, DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP);
            ink(&left, &right);
            printf("d %d %d %d %d \"%ls\"\n", QUALITY[q], left, right, calc, TEXTS[t]);
        }
        SelectObject(dc, old);
        DeleteObject(font);
    }
}

static void boxes(const FACE *face, int height) {
    GLYPHMETRICS base[COUNT];
    for (int q = 0; q <= 6; q++) {
        if (q == 1 || q == 2)
            continue;
        HFONT font = make(face, height, q);
        HGDIOBJ old = SelectObject(dc, font);
        GLYPHMETRICS gm[COUNT];
        memset(gm, 0, sizeof gm);
        for (int i = 0; i < COUNT; i++)
            GetGlyphOutlineW(dc, FIRST + i, GGO_METRICS, &gm[i], 0, NULL, &identity);
        ABC abc[COUNT];
        memset(abc, 0, sizeof abc);
        GetCharABCWidthsW(dc, FIRST, LAST, abc);
        if (q == 0) {
            memcpy(base, gm, sizeof gm);
            printf("b");
            for (int i = 0; i < COUNT; i++)
                printf(" %ld,%ld,%u,%u", gm[i].gmptGlyphOrigin.x, gm[i].gmptGlyphOrigin.y, gm[i].gmBlackBoxX, gm[i].gmBlackBoxY);
            printf("\n");
            int any = 0;
            for (int i = 0; i < COUNT; i++)
                if (abc[i].abcA != gm[i].gmptGlyphOrigin.x || abc[i].abcB != gm[i].gmBlackBoxX) {
                    printf("%s %x:%d,%u,%d", any ? "" : "differs abc", FIRST + i, abc[i].abcA, abc[i].abcB, abc[i].abcC);
                    any = 1;
                }
            if (any)
                printf("\n");
        } else {
            int any = 0;
            for (int i = 0; i < COUNT; i++)
                if (memcmp(&gm[i].gmptGlyphOrigin, &base[i].gmptGlyphOrigin, sizeof(POINT)) || gm[i].gmBlackBoxX != base[i].gmBlackBoxX || gm[i].gmBlackBoxY != base[i].gmBlackBoxY) {
                    if (!any)
                        printf("differs box %d", q);
                    any = 1;
                    printf(" %x:%ld,%ld,%u,%u", FIRST + i, gm[i].gmptGlyphOrigin.x, gm[i].gmptGlyphOrigin.y, gm[i].gmBlackBoxX, gm[i].gmBlackBoxY);
                }
            if (any)
                printf("\n");
            if (q == 6) {
                printf("na");
                for (int i = 0; i < COUNT; i++)
                    printf(" %d,%u,%d", abc[i].abcA, abc[i].abcB, abc[i].abcC);
                printf("\n");
            }
        }
        SelectObject(dc, old);
        DeleteObject(font);
    }
}

static void natural(const FACE *face, int height) {
    int w[COUNT] = {0}, n[COUNT] = {0};
    HFONT font = make(face, height, 0);
    HGDIOBJ old = SelectObject(dc, font);
    GetCharWidth32W(dc, FIRST, LAST, w);
    SelectObject(dc, old);
    DeleteObject(font);
    font = make(face, height, 6);
    old = SelectObject(dc, font);
    GetCharWidth32W(dc, FIRST, LAST, n);
    if (memcmp(w, n, sizeof w) == 0) {
        printf("n = w\n");
    } else {
        printf("n");
        for (int i = 0; i < COUNT; i++)
            printf(" %d", n[i]);
        printf("\n");
    }
    FLOAT floats[COUNT];
    memset(floats, 0, sizeof floats);
    GetCharWidthFloatW(dc, FIRST, LAST, floats);
    int whole = 1;
    for (int i = 0; i < COUNT; i++)
        whole &= floats[i] * 16 == (float)n[i];
    if (!whole) {
        printf("nf");
        for (int i = 0; i < COUNT; i++)
            printf(" %d", (int)(floats[i] * 16 * 256 + 0.5f));
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(font);
}

static void bitmaps(const FACE *face, int height) {
    HFONT font = make(face, height, 3);
    HGDIOBJ old = SelectObject(dc, font);
    for (int i = 1; i < COUNT; i++) {
        GLYPHMETRICS gm = {0};
        static BYTE buffer[65536];
        DWORD size = GetGlyphOutlineW(dc, FIRST + i, GGO_BITMAP, &gm, sizeof buffer, buffer, &identity);
        if (size == GDI_ERROR || size == 0)
            continue;
        printf("g %x %ld,%ld,%u,%u ", FIRST + i, gm.gmptGlyphOrigin.x, gm.gmptGlyphOrigin.y, gm.gmBlackBoxX, gm.gmBlackBoxY);
        int stride = ((gm.gmBlackBoxX + 31) / 32) * 4, bytes = (gm.gmBlackBoxX + 7) / 8;
        for (UINT row = 0; row < gm.gmBlackBoxY && (row + 1) * stride <= size; row++) {
            for (int k = 0; k < bytes; k++)
                printf("%02x", buffer[row * stride + k]);
            printf("%s", row + 1 < gm.gmBlackBoxY ? "/" : "");
        }
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(font);
}

/* One character drawn: how dark each pixel of its cell is. */
static void pixels(const FACE *face, int height) {
    static const int QUALITY[] = {3, 4};
    for (int q = 0; q < 2; q++) {
        HFONT font = make(face, height, QUALITY[q]);
        HGDIOBJ old = SelectObject(dc, font);
        TEXTMETRICW tm;
        GetTextMetricsW(dc, &tm);
        for (int i = 1; i < COUNT; i++) {
            wchar_t ch = (wchar_t)(FIRST + i);
            int width = 0;
            GetCharWidth32W(dc, ch, ch, &width);
            clear();
            TextOutW(dc, 8, 8, &ch, 1);
            GdiFlush();
            printf("p %d %x ", QUALITY[q], FIRST + i);
            for (int y = 8; y < 8 + tm.tmHeight; y++) {
                for (int x = 6; x < 8 + width + 2; x++) {
                    DWORD c = bits[y * W + x];
                    int light = ((c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF)) / 3;
                    printf("%d", (255 - light) * 9 / 255);
                }
                printf("%s", y + 1 < 8 + tm.tmHeight ? "/" : "");
            }
            printf("\n");
        }
        SelectObject(dc, old);
        DeleteObject(font);
    }
}

static long fixed_of(FIXED f) {
    return ((long)f.value << 16) | f.fract;
}

/* GGO_NATIVE's contours. Returns the text's length in `text`. */
static int native(wchar_t ch, char *text, int room) {
    static BYTE buffer[65536];
    GLYPHMETRICS gm = {0};
    DWORD size = GetGlyphOutlineW(dc, ch, GGO_NATIVE, &gm, sizeof buffer, buffer, &identity);
    int n = 0;
    text[0] = 0;
    if (size == GDI_ERROR || size == 0)
        return 0;
    DWORD at = 0;
    while (at + sizeof(TTPOLYGONHEADER) <= size && n < room - 64) {
        TTPOLYGONHEADER *header = (TTPOLYGONHEADER *)(buffer + at);
        DWORD end = at + header->cb;
        long x = fixed_of(header->pfxStart.x), y = fixed_of(header->pfxStart.y);
        n += snprintf(text + n, room - n, "%s", at ? " ; " : "");
#define VALUE(v) n += (v) % 1024 == 0 ? snprintf(text + n, room - n, "%ld", (v) / 1024) : snprintf(text + n, room - n, "%ld'", (v))
        VALUE(x);
        n += snprintf(text + n, room - n, ",");
        VALUE(y);
        at += sizeof(TTPOLYGONHEADER);
        while (at + 4 <= end && n < room - 64) {
            TTPOLYCURVE *curve = (TTPOLYCURVE *)(buffer + at);
            n += snprintf(text + n, room - n, " %c", curve->wType == TT_PRIM_LINE ? 'l' : curve->wType == TT_PRIM_QSPLINE ? 'q' : 'c');
            for (int k = 0; k < curve->cpfx && n < room - 64; k++) {
                long px = fixed_of(curve->apfx[k].x), py = fixed_of(curve->apfx[k].y);
                n += snprintf(text + n, room - n, " ");
                VALUE(px);
                n += snprintf(text + n, room - n, ",");
                VALUE(py);
            }
            at += 4 + curve->cpfx * sizeof(POINTFX);
        }
        at = end;
    }
    return n;
}

static void grey(const char *tag, wchar_t ch, UINT format, int digits) {
    static BYTE buffer[65536];
    GLYPHMETRICS gm = {0};
    DWORD size = GetGlyphOutlineW(dc, ch, format, &gm, sizeof buffer, buffer, &identity);
    if (size == GDI_ERROR || size == 0)
        return;
    printf("%s %x %ld,%ld,%u,%u ", tag, ch, gm.gmptGlyphOrigin.x, gm.gmptGlyphOrigin.y, gm.gmBlackBoxX, gm.gmBlackBoxY);
    int stride = (gm.gmBlackBoxX + 3) & ~3;
    for (UINT row = 0; row < gm.gmBlackBoxY && (row + 1) * stride <= size; row++) {
        for (UINT k = 0; k < gm.gmBlackBoxX; k++) {
            int level = buffer[row * stride + k];
            if (digits == 1)
                printf("%c", level < 10 ? '0' + level : 'a' + level - 10);
            else
                printf("%02d", level);
        }
        printf("%s", row + 1 < gm.gmBlackBoxY ? "/" : "");
    }
    printf("\n");
}

/* One character drawn: how dark each pixel is, in full. */
static void drawn(const FACE *face, int height, int quality) {
    HFONT font = make(face, height, quality);
    HGDIOBJ old = SelectObject(dc, font);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    for (int i = 1; i < COUNT; i++) {
        wchar_t ch = (wchar_t)(FIRST + i);
        int width = 0;
        GetCharWidth32W(dc, ch, ch, &width);
        clear();
        TextOutW(dc, 8, 8, &ch, 1);
        GdiFlush();
        printf("x %d %x 4 ", quality, FIRST + i);
        for (int y = 8; y < 8 + tm.tmHeight; y++) {
            for (int x = 4; x < 8 + width + 4; x++) {
                DWORD c = bits[y * W + x];
                printf("%02x", 255 - (int)((c >> 8) & 0xFF));
            }
            printf("%s", y + 1 < 8 + tm.tmHeight ? "/" : "");
        }
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(font);
}

static void outlines(const FACE *face, int height) {
    static char plain[COUNT][16384], smooth[16384];
    HFONT font = make(face, height, 3);
    HGDIOBJ old = SelectObject(dc, font);
    for (int i = 1; i < COUNT; i++) {
        native((wchar_t)(FIRST + i), plain[i], sizeof plain[i]);
        printf("o %x %s\n", FIRST + i, plain[i]);
    }
    SelectObject(dc, old);
    DeleteObject(font);
    bitmaps(face, height);
    font = make(face, height, 4);
    old = SelectObject(dc, font);
    for (int i = 1; i < COUNT; i++) {
        native((wchar_t)(FIRST + i), smooth, sizeof smooth);
        if (strcmp(smooth, plain[i]))
            printf("o4 %x %s\n", FIRST + i, smooth);
    }
    for (int i = 1; i < COUNT; i++)
        grey("a", (wchar_t)(FIRST + i), GGO_GRAY4_BITMAP, 1);
    if (face->bitmaps && in_list(BITMAPS, sizeof BITMAPS / sizeof BITMAPS[0], height))
        for (int i = 1; i < COUNT; i++)
            grey("a8", (wchar_t)(FIRST + i), GGO_GRAY8_BITMAP, 2);
    SelectObject(dc, old);
    DeleteObject(font);
    if (face->bitmaps && in_list(BITMAPS, sizeof BITMAPS / sizeof BITMAPS[0], height)) {
        drawn(face, height, 3);
        drawn(face, height, 4);
    }
}

/* ClearType's outlines, boxes and pixels (#966, #967). */
static void cleartype(const FACE *face, int height) {
    static char text[16384];
    HFONT font = make(face, height, 5);
    HGDIOBJ old = SelectObject(dc, font);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    for (int i = 1; i < COUNT; i++) {
        wchar_t ch = (wchar_t)(FIRST + i);
        GLYPHMETRICS gm = {0};
        GetGlyphOutlineW(dc, ch, GGO_METRICS, &gm, 0, NULL, &identity);
        printf("b5 %x %ld,%ld,%u,%u\n", FIRST + i, gm.gmptGlyphOrigin.x, gm.gmptGlyphOrigin.y, gm.gmBlackBoxX, gm.gmBlackBoxY);
        native(ch, text, sizeof text);
        printf("o5 %x %s\n", FIRST + i, text);
        int width = 0;
        GetCharWidth32W(dc, ch, ch, &width);
        clear();
        TextOutW(dc, 8, 8, &ch, 1);
        GdiFlush();
        printf("c %x 4 ", FIRST + i);
        for (int y = 8; y < 8 + tm.tmHeight; y++) {
            for (int x = 4; x < 8 + width + 4; x++)
                printf("%06lx", (unsigned long)(bits[y * W + x] & 0xFFFFFF));
            printf("%s", y + 1 < 8 + tm.tmHeight ? "/" : "");
        }
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(font);
}

/* How a line of Selawik is smoothed on a light and on a dark background
 * (#1756): for each lfQuality of 0 (DEFAULT_QUALITY), 4 and 5, Selawik
 * 400 and 600 at -13, -15 and -16, "Firefox Browser 80%" drawn at (4, 4)
 * over a fill in seven colour pairs (text on background: black on white,
 * white on black, A49A9A on 1D1A1A, FF0000 on 00FF00, FF8000 on 808080,
 * 0000FF on 404040, FFFFFF on 0078D7), each pixel of the 24 rows as six hex
 * digits of its red, green and blue:
 *   s Q WEIGHT HEIGHT TEXT BACK ROW/ROW/...
 * then the screen DC's LOGPIXELSX and the smoothing parameters. */
static void smooth1756(void) {
    static const int QUALITY[] = {0, 4, 5}, WEIGHTS[] = {400, 600}, SIZES[] = {-13, -15, -16};
    static const DWORD PAIRS[][2] = {{0x000000, 0xFFFFFF}, {0xFFFFFF, 0x000000}, {0xA49A9A, 0x1D1A1A},
                                          {0xFF0000, 0x00FF00}, {0xFF8000, 0x808080}, {0x0000FF, 0x404040}, {0xFFFFFF, 0x0078D7}};
    static const wchar_t text[] = L"Firefox Browser 80%";
    UINT orientation = 99, contrast = 0, type = 0;
    BOOL on = FALSE;
    SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &on, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, &type, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGCONTRAST, 0, &contrast, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGORIENTATION, 0, &orientation, 0);
    HDC screen = GetDC(0);
    printf("smooth1756 on %d type %u contrast %u orientation %u logpixels %d %d\n", on, type, contrast, orientation,
           GetDeviceCaps(screen, LOGPIXELSX), GetDeviceCaps(screen, LOGPIXELSY));
    ReleaseDC(0, screen);
    for (int q = 0; q < 3; q++)
        for (int w = 0; w < 2; w++)
            for (int s = 0; s < 3; s++) {
                FACE face = {L"Selawik", WEIGHTS[w], 0, 0};
                HFONT font = make(&face, SIZES[s], QUALITY[q]);
                HGDIOBJ old = SelectObject(dc, font);
                for (int p = 0; p < (int)(sizeof PAIRS / sizeof PAIRS[0]); p++) {
                    for (int i = 0; i < W * H; i++)
                        bits[i] = PAIRS[p][1];
                    SetTextColor(dc, RGB(PAIRS[p][0] >> 16 & 0xFF, PAIRS[p][0] >> 8 & 0xFF, PAIRS[p][0] & 0xFF));
                    TextOutW(dc, 4, 4, text, (int)wcslen(text));
                    GdiFlush();
                    printf("s %d %d %d %06lx %06lx ", QUALITY[q], WEIGHTS[w], SIZES[s], (unsigned long)PAIRS[p][0], (unsigned long)PAIRS[p][1]);
                    for (int y = 0; y < 24; y++) {
                        for (int x = 0; x < 160; x++)
                            printf("%06lx", (unsigned long)(bits[y * W + x] & 0xFFFFFF));
                        printf("%s", y + 1 < 24 ? "/" : "");
                    }
                    printf("\n");
                }
                SelectObject(dc, old);
                DeleteObject(font);
            }
    SetTextColor(dc, 0);
}

int main(int argc, char **argv) {
    for (int k = 0; k < (int)(sizeof FILES / sizeof FILES[0]) && argc > 1; k++) {
        char path[MAX_PATH];
        snprintf(path, sizeof path, "%s\\%s", argv[1], FILES[k]);
        printf("file %s added %d\n", FILES[k], AddFontResourceExA(path, FR_PRIVATE, 0));
    }
    BOOL on = FALSE;
    UINT type = 0, contrast = 0;
    SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &on, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, &type, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGCONTRAST, 0, &contrast, 0);
    printf("smoothing %d %u %u\n", on, type, contrast);

    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -H;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    dc = CreateCompatibleDC(0);
    SelectObject(dc, CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0));
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, 0);

    if (argc > 2 && !strcmp(argv[2], "smooth1756")) {
        smooth1756();
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "cleartype1766")) {
        cleartype1766(argv[1]);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "cleartype1775")) {
        cleartype1775(argv[1]);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "cleartype")) {
        for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++) {
            if (!FACES[f].bitmaps)
                continue;
            printf("font \"%ls\" weight %d italic %d\n", FACES[f].face, FACES[f].weight, FACES[f].italic);
            for (int h = 0; h < (int)(sizeof BITMAPS / sizeof BITMAPS[0]); h++) {
                printf("h %d\n", BITMAPS[h]);
                cleartype(&FACES[f], BITMAPS[h]);
            }
        }
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "outlines")) {
        for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++) {
            printf("font \"%ls\" weight %d italic %d\n", FACES[f].face, FACES[f].weight, FACES[f].italic);
            for (int h = 0; h < (int)(sizeof BOXES / sizeof BOXES[0]); h++) {
                printf("h %d\n", BOXES[h]);
                outlines(&FACES[f], BOXES[h]);
            }
        }
        return 0;
    }
    for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++) {
        printf("font \"%ls\" weight %d italic %d\n", FACES[f].face, FACES[f].weight, FACES[f].italic);
        for (int sign = -1; sign <= 1; sign += 2)
            for (int h = 0; h < (int)HEIGHT_COUNT; h++) {
                int height = sign * HEIGHTS[h];
                printf("h %d\n", height);
                natural(&FACES[f], height);
                if (in_list(BOXES, sizeof BOXES / sizeof BOXES[0], height)) {
                    boxes(&FACES[f], height);
                    texts(&FACES[f], height);
                }
                if (FACES[f].bitmaps && in_list(BITMAPS, sizeof BITMAPS / sizeof BITMAPS[0], height))
                    bitmaps(&FACES[f], height);
                if (f == 0 && height == -16)
                    pixels(&FACES[f], height);
            }
    }
    return 0;
}

/* One character drawn at (8, 8) over `back`, each pixel of its cell from
 * column 4 as six hex digits (eight with `argb`: its alpha too). */
static void cell1766(const char *tag, wchar_t ch, DWORD text, DWORD back, int argb) {
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    int width = 0;
    GetCharWidth32W(dc, ch, ch, &width);
    for (int i = 0; i < W * H; i++)
        bits[i] = back;
    SetTextColor(dc, RGB(text >> 16 & 0xFF, text >> 8 & 0xFF, text & 0xFF));
    TextOutW(dc, 8, 8, &ch, 1);
    GdiFlush();
    printf("%s %x %d 4 ", tag, ch, width);
    for (int y = 8; y < 8 + tm.tmHeight && y < H; y++) {
        for (int x = 4; x < 8 + width + 6 && x < W; x++)
            printf(argb ? "%08lx" : "%06lx", (unsigned long)(argb ? bits[y * W + x] : bits[y * W + x] & 0xFFFFFF));
        printf("%s", y + 1 < 8 + tm.tmHeight ? "/" : "");
    }
    printf("\n");
}

/* ClearType and emboldening of Selawik (#1766, #1763), run as
 * `fontink.exe FONTS cleartype1766` with only selawk.ttf of Selawik's files
 * added (main's FILES):
 *   r1766 ON TYPE CONTRAST ORIENTATION      (the smoothing parameters)
 *   m W H TMHEIGHT TMAVE TMMAX TMOVERHANG TMWEIGHT l,o-WIDTHS l-ABC FACE
 *                                           (Selawik at weight W, lfHeight H)
 *   g8 W H CH X,Y,BW,BH LEVELS              (GGO_GRAY8_BITMAP in lfQuality 4)
 *   n W H CH CONTOURS                       (GGO_NATIVE in lfQuality 3)
 *   t Q W H CH WIDTH X0 ROW/...             (TextOutW, black on white)
 *   c Q H TEXT BACK CH WIDTH X0 ROW/...     (one character in lfQuality Q at
 *                                           many heights: where its stems
 *                                           fall in a pixel's thirds)
 *   a Q BACK CH WIDTH X0 ROW/...            (white on a background with an
 *                                           alpha, AARRGGBB)
 * then with Selawik's other weights' files added:
 *   f NAME W FACE TMWEIGHT FULLNAME EXTENT  (which file a name and weight
 *                                           select, and "Firefox Browser
 *                                           80%"'s width at -13)
 *   s2 Q W H ROW/...                        (that line at (4, 4) as smooth1756) */
static void cleartype1766(const char *fonts) {
    static const int WEIGHTS[] = {400, 600, 700}, SIZES[] = {-9, -11, -13, -15, -16, -20, -24, -32};
    static const wchar_t CHARS[] = L"lHo";
    UINT orientation = 99, contrast = 0, type = 0;
    BOOL on = FALSE;
    SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &on, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, &type, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGCONTRAST, 0, &contrast, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGORIENTATION, 0, &orientation, 0);
    printf("r1766 %d %u %u %u\n", on, type, contrast, orientation);
    char tag[64];
    static char text[16384];
    for (int w = 0; w < 3; w++)
        for (int s = 0; s < (int)(sizeof SIZES / sizeof SIZES[0]); s++) {
            FACE face = {L"Selawik", WEIGHTS[w], 0, 0};
            for (int q = 3; q <= 5; q++) {
                HFONT font = make(&face, SIZES[s], q);
                HGDIOBJ old = SelectObject(dc, font);
                if (q == 3) {
                    TEXTMETRICW tm;
                    GetTextMetricsW(dc, &tm);
                    int wl = 0, wo = 0;
                    ABC abc = {0};
                    GetCharWidth32W(dc, 'l', 'l', &wl);
                    GetCharWidth32W(dc, 'o', 'o', &wo);
                    GetCharABCWidthsW(dc, 'l', 'l', &abc);
                    wchar_t name[LF_FACESIZE] = {0};
                    GetTextFaceW(dc, LF_FACESIZE, name);
                    printf("m %d %d %ld %ld %ld %ld %ld %d,%d %d,%u,%d %ls\n", WEIGHTS[w], SIZES[s], tm.tmHeight, tm.tmAveCharWidth, tm.tmMaxCharWidth,
                           tm.tmOverhang, tm.tmWeight, wl, wo, abc.abcA, abc.abcB, abc.abcC, name);
                    if (SIZES[s] == -16 || SIZES[s] == -32)
                        for (int k = 0; CHARS[k]; k++) {
                            native(CHARS[k], text, sizeof text);
                            printf("n %d %d %x %s\n", WEIGHTS[w], SIZES[s], CHARS[k], text);
                        }
                }
                if (q == 4)
                    for (int k = 0; CHARS[k]; k++) {
                        snprintf(tag, sizeof tag, "g8 %d %d", WEIGHTS[w], SIZES[s]);
                        grey(tag, CHARS[k], GGO_GRAY8_BITMAP, 2);
                    }
                for (int k = 0; CHARS[k]; k++) {
                    snprintf(tag, sizeof tag, "t %d %d %d", q, WEIGHTS[w], SIZES[s]);
                    cell1766(tag, CHARS[k], 0x000000, 0xFFFFFF, 0);
                }
                SelectObject(dc, old);
                DeleteObject(font);
            }
        }
    static const wchar_t STEMS[] = L"lIi|";
    for (int q = 0; q <= 5; q += 5)
        for (int h = -6; h >= -40; h--) {
            FACE face = {L"Selawik", 400, 0, 0};
            HFONT font = make(&face, h, q);
            HGDIOBJ old = SelectObject(dc, font);
            for (int k = 0; STEMS[k] && (q == 5 || h == -13 || h == -16); k++) {
                snprintf(tag, sizeof tag, "c %d %d 000000 ffffff", q, h);
                cell1766(tag, STEMS[k], 0x000000, 0xFFFFFF, 0);
                if (h == -13 || h == -16 || h == -24) {
                    snprintf(tag, sizeof tag, "c %d %d ffffff 000000", q, h);
                    cell1766(tag, STEMS[k], 0xFFFFFF, 0x000000, 0);
                    snprintf(tag, sizeof tag, "c %d %d ff0000 00ff00", q, h);
                    cell1766(tag, STEMS[k], 0xFF0000, 0x00FF00, 0);
                }
            }
            SelectObject(dc, old);
            DeleteObject(font);
        }
    static const DWORD BACKS[] = {0x00000000, 0xFF000000, 0x80404040, 0xFFFFFFFF};
    for (int q = 4; q <= 5; q++) {
        FACE face = {L"Selawik", 400, 0, 0};
        HFONT font = make(&face, -16, q);
        HGDIOBJ old = SelectObject(dc, font);
        for (int b = 0; b < 4; b++) {
            snprintf(tag, sizeof tag, "a %d %08lx", q, (unsigned long)BACKS[b]);
            cell1766(tag, 'l', BACKS[b] == 0xFFFFFFFF ? 0x000000 : 0xFFFFFF, BACKS[b], 1);
            cell1766(tag, 'o', BACKS[b] == 0xFFFFFFFF ? 0x000000 : 0xFFFFFF, BACKS[b], 1);
        }
        SelectObject(dc, old);
        DeleteObject(font);
    }
    static const char *MORE[] = {"selawkb.ttf", "selawksb.ttf", "selawkl.ttf", "selawksl.ttf"};
    for (int k = 0; k < 4; k++) {
        char path[MAX_PATH];
        snprintf(path, sizeof path, "%s\\%s", fonts, MORE[k]);
        printf("file %s added %d\n", MORE[k], AddFontResourceExA(path, FR_PRIVATE, 0));
    }
    static const wchar_t *NAMES[] = {L"Selawik", L"Selawik Semibold", L"Selawik Light", L"Selawik Semilight"};
    static const wchar_t line[] = L"Firefox Browser 80%";
    for (int k = 0; k < 4; k++)
        for (int weight = 100; weight <= 900; weight += 100) {
            FACE face = {NAMES[k], weight, 0, 0};
            HFONT font = make(&face, -13, 4);
            HGDIOBJ old = SelectObject(dc, font);
            TEXTMETRICW tm;
            GetTextMetricsW(dc, &tm);
            wchar_t name[LF_FACESIZE] = {0};
            GetTextFaceW(dc, LF_FACESIZE, name);
            static BYTE otm[4096];
            const wchar_t *full = L"?";
            if (GetOutlineTextMetricsW(dc, sizeof otm, (OUTLINETEXTMETRICW *)otm))
                full = (const wchar_t *)(otm + (UINT_PTR)((OUTLINETEXTMETRICW *)otm)->otmpFullName);
            SIZE size = {0};
            GetTextExtentPoint32W(dc, line, (int)wcslen(line), &size);
            printf("f \"%ls\" %d \"%ls\" %ld \"%ls\" %ld\n", NAMES[k], weight, name, tm.tmWeight, full, size.cx);
            SelectObject(dc, old);
            DeleteObject(font);
        }
    for (int q = 4; q <= 5; q++)
        for (int weight = 600; weight <= 700; weight += 100) {
            FACE face = {L"Selawik", weight, 0, 0};
            HFONT font = make(&face, -13, q);
            HGDIOBJ old = SelectObject(dc, font);
            for (int i = 0; i < W * H; i++)
                bits[i] = 0xFFFFFF;
            SetTextColor(dc, 0);
            TextOutW(dc, 4, 4, line, (int)wcslen(line));
            GdiFlush();
            printf("s2 %d %d -13 ", q, weight);
            for (int y = 0; y < 24; y++) {
                for (int x = 0; x < 160; x++)
                    printf("%06lx", (unsigned long)(bits[y * W + x] & 0xFFFFFF));
                printf("%s", y + 1 < 24 ? "/" : "");
            }
            printf("\n");
            SelectObject(dc, old);
            DeleteObject(font);
        }
    SetTextColor(dc, 0);
}

/* A font file with "Tahoma" renamed "Tahomx" in its name table, added from
 * memory, so that Wine's Tahoma OTW ships is drawn and not Windows' own. */
static void renamed1775(const char *fonts, const char *file) {
    char path[MAX_PATH];
    snprintf(path, sizeof path, "%s\\%s", fonts, file);
    FILE *f = fopen(path, "rb");
    if (!f) {
        printf("renamed %s missing\n", file);
        return;
    }
    static unsigned char data[1 << 20];
    size_t size = fread(data, 1, sizeof data, f);
    fclose(f);
    unsigned tables = data[4] << 8 | data[5], changed = 0;
    for (unsigned t = 0; t < tables; t++) {
        const unsigned char *e = data + 12 + 16 * t;
        if (memcmp(e, "name", 4))
            continue;
        size_t offset = (size_t)e[8] << 24 | e[9] << 16 | e[10] << 8 | e[11];
        size_t length = (size_t)e[12] << 24 | e[13] << 16 | e[14] << 8 | e[15];
        for (size_t i = offset; i + 12 <= offset + length && i + 12 <= size; i++) {
            if (!memcmp(data + i, "Tahoma", 6)) {
                data[i + 5] = 'x';
                changed++;
            }
            if (!memcmp(data + i, "\0T\0a\0h\0o\0m\0a", 12)) {
                data[i + 11] = 'x';
                changed++;
            }
        }
    }
    DWORD count = 0;
    HANDLE h = AddFontMemResourceEx(data, (DWORD)size, NULL, &count);
    printf("renamed %s size %u names %u added %d fonts %lu\n", file, (unsigned)size, changed, h != NULL, (unsigned long)count);
}

/* ClearType of the faces with programs OTW ships and of Wine's Tahoma
 * (#1775), run as `fontink.exe FONTS cleartype1775`, black on white:
 *   r1775 ON TYPE CONTRAST ORIENTATION      (the smoothing parameters)
 *   face N "NAME" W I DATA "TEXTFACE"       (face N; DATA: GetFontData's
 *                                           size, the file's)
 *   u N Q H CH WIDTH 4 ROW/...              (one character at (8, 8) in
 *                                           lfQuality Q, the rows of its
 *                                           cell from column 4, RRGGBB)
 *   v N Q H TEXT BACK ROW/...               ("AVATAR To office" at (4, 4),
 *                                           24 rows of 200 pixels) */
static void cleartype1775(const char *fonts) {
    static const FACE LIST[] = {
        {L"Liberation Sans", 400, 0, 0}, {L"Liberation Sans", 700, 0, 0}, {L"Liberation Sans", 400, 1, 0},
        {L"Liberation Serif", 400, 0, 0}, {L"Liberation Mono", 400, 0, 0}, {L"DejaVu Sans", 400, 0, 0},
        {L"DejaVu Sans", 700, 0, 0}, {L"DejaVu Sans Mono", 400, 0, 0}, {L"DejaVu Serif", 400, 0, 0},
        {L"Carlito", 400, 0, 0}, {L"Carlito", 700, 0, 0}, {L"Caladea", 400, 0, 0},
        {L"Gelasio", 400, 0, 0}, {L"Inconsolata SemiExpanded", 400, 0, 0}, {L"Tahomx", 400, 0, 0},
        {L"Tahomx", 700, 0, 0},
    };
    static const int SIZES[] = {-9, -11, -12, -13, -14, -15, -16, -20, 16};
    static const int QUALITY[] = {5, 0, 4};
    static const wchar_t CHARS[] = L"lHoemaWg1";
    static const wchar_t line[] = L"AVATAR To office";
    static const DWORD PAIRS[][2] = {{0x000000, 0xFFFFFF}, {0xFFFFFF, 0x000000}, {0xA49A9A, 0x1D1A1A}, {0xFF0000, 0x00FF00}};
    UINT orientation = 99, contrast = 0, type = 0;
    BOOL on = FALSE;
    SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &on, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, &type, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGCONTRAST, 0, &contrast, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGORIENTATION, 0, &orientation, 0);
    printf("r1775 %d %u %u %u\n", on, type, contrast, orientation);
    renamed1775(fonts, "tahoma.ttf");
    renamed1775(fonts, "tahomabd.ttf");
    char tag[64];
    for (int n = 0; n < (int)(sizeof LIST / sizeof LIST[0]); n++) {
        HFONT probe = make(&LIST[n], -13, 5);
        HGDIOBJ was = SelectObject(dc, probe);
        wchar_t name[LF_FACESIZE] = {0};
        GetTextFaceW(dc, LF_FACESIZE, name);
        printf("face %d \"%ls\" %d %d %lu \"%ls\"\n", n, LIST[n].face, LIST[n].weight, LIST[n].italic,
               (unsigned long)GetFontData(dc, 0, 0, NULL, 0), name);
        SelectObject(dc, was);
        DeleteObject(probe);
        for (int s = 0; s < (int)(sizeof SIZES / sizeof SIZES[0]); s++)
            for (int q = 0; q < 3; q++) {
                HFONT font = make(&LIST[n], SIZES[s], QUALITY[q]);
                HGDIOBJ old = SelectObject(dc, font);
                for (int k = 0; CHARS[k]; k++) {
                    snprintf(tag, sizeof tag, "u %d %d %d", n, QUALITY[q], SIZES[s]);
                    cell1766(tag, CHARS[k], 0x000000, 0xFFFFFF, 0);
                }
                for (int p = 0; p < 4; p++) {
                    if (QUALITY[q] == 4 || (p > 0 && (SIZES[s] != -13 || n > 1)))
                        continue;
                    for (int i = 0; i < W * H; i++)
                        bits[i] = PAIRS[p][1];
                    SetTextColor(dc, RGB(PAIRS[p][0] >> 16 & 0xFF, PAIRS[p][0] >> 8 & 0xFF, PAIRS[p][0] & 0xFF));
                    TextOutW(dc, 4, 4, line, (int)wcslen(line));
                    GdiFlush();
                    printf("v %d %d %d %06lx %06lx ", n, QUALITY[q], SIZES[s], (unsigned long)PAIRS[p][0], (unsigned long)PAIRS[p][1]);
                    for (int y = 0; y < 24; y++) {
                        for (int x = 0; x < 200; x++)
                            printf("%06lx", (unsigned long)(bits[y * W + x] & 0xFFFFFF));
                        printf("%s", y + 1 < 24 ? "/" : "");
                    }
                    printf("\n");
                }
                SetTextColor(dc, 0);
                SelectObject(dc, old);
                DeleteObject(font);
            }
    }
}
