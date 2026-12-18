/* The advance widths GDI gives the fonts OTW ships (#888): for each font,
 * LOGFONT height (both signs: an em and a cell) and lfQuality, TEXTMETRIC
 * and GetCharWidth32W of the ASCII letters, and whether GetCharWidthI,
 * GetTextExtentPoint32W, GetCharABCWidthsW, GetGlyphOutlineW's cell
 * increment and the float widths say the same. Run by the windows-oracle
 * workflow:
 *
 *     cl /nologo /W3 fontadv.c gdi32.lib user32.lib
 *     fontadv.exe REPO\fonts > fontadv.txt
 *
 * Lines:
 *   file NAME added N
 *   smoothing ON TYPE CONTRAST          (the system's font smoothing)
 *   font "FACE" weight W italic I
 *   h HEIGHT tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL AVERAGE MAX
 *                                       (lfQuality 0, DEFAULT_QUALITY)
 *   w N N N ...                         (GetCharWidth32W of U+0020..U+007E)
 *   w = h HEIGHT                        (the same widths as that height's)
 *   x N N N ...                         (U+00A0..U+017F, where asked)
 *   differs API CODE:VALUE ...          (an API that says otherwise)
 *   s WIDTH "TEXT"                      (GetTextExtentPoint32W of a text)
 *   q 1:same ... 6:tmN,wN               (lfQuality 1..6: TEXTMETRIC and
 *                                        widths as with 0, or how many
 *                                        values of each are not)
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define FIRST 0x20
#define LAST 0x7E
#define COUNT (LAST - FIRST + 1)
#define XFIRST 0xA0
#define XLAST 0x17F
#define XCOUNT (XLAST - XFIRST + 1)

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
    int extended; /* also U+00A0..U+017F and the ABC widths */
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
#define QUALITIES 7

/* The width rows printed for the face so far. */
typedef struct { int height, w[COUNT]; } ROW;
static ROW rows[2 * HEIGHT_COUNT];
static int row_count;
/* Quality 0's answers for the height being measured. */
static int base_w[COUNT];
static TEXTMETRICW base_tm;

static void differs(const char *api, const int *base, const int *other, int first, int count) {
    int any = 0;
    for (int i = 0; i < count; i++)
        if (base[i] != other[i]) {
            if (!any)
                printf("differs %s", api);
            any = 1;
            printf(" %x:%d", first + i, other[i]);
        }
    if (any)
        printf("\n");
}

static void measure(HDC dc, const FACE *face, int height, int quality) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWeight = face->weight;
    lf.lfItalic = (BYTE)face->italic;
    lf.lfCharSet = DEFAULT_CHARSET;
    lf.lfQuality = (BYTE)quality;
    wcscpy(lf.lfFaceName, face->face);
    HFONT font = CreateFontIndirectW(&lf);
    HGDIOBJ old = SelectObject(dc, font);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    int w[COUNT] = {0};
    GetCharWidth32W(dc, FIRST, LAST, w);
    if (quality != 0) {
        int tm_differs = (tm.tmHeight != base_tm.tmHeight) + (tm.tmAscent != base_tm.tmAscent) + (tm.tmDescent != base_tm.tmDescent) +
                         (tm.tmInternalLeading != base_tm.tmInternalLeading) + (tm.tmExternalLeading != base_tm.tmExternalLeading) +
                         (tm.tmAveCharWidth != base_tm.tmAveCharWidth) + (tm.tmMaxCharWidth != base_tm.tmMaxCharWidth);
        int w_differs = 0;
        for (int i = 0; i < COUNT; i++)
            w_differs += w[i] != base_w[i];
        if (tm_differs || w_differs)
            printf(" %d:tm%d,w%d", quality, tm_differs, w_differs);
        else
            printf(" %d:same", quality);
        SelectObject(dc, old);
        DeleteObject(font);
        return;
    }
    base_tm = tm;
    memcpy(base_w, w, sizeof w);
    wchar_t got[LF_FACESIZE] = L"";
    GetTextFaceW(dc, LF_FACESIZE, got);
    printf("h %d tm %ld %ld %ld %ld %ld %ld %ld", height, tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading,
           tm.tmAveCharWidth, tm.tmMaxCharWidth);
    if (wcscmp(got, face->face) != 0)
        printf(" face \"%ls\"", got);
    printf("\n");

    const ROW *same = NULL;
    for (int i = 0; i < row_count && !same; i++)
        if (memcmp(rows[i].w, w, sizeof w) == 0)
            same = &rows[i];
    if (same) {
        printf("w = h %d\n", same->height);
    } else {
        printf("w");
        for (int i = 0; i < COUNT; i++)
            printf(" %d", w[i]);
        printf("\n");
        rows[row_count].height = height;
        memcpy(rows[row_count].w, w, sizeof w);
        row_count++;
    }

    /* The other ways to ask. */
    int other[COUNT];
    WORD glyphs[COUNT];
    wchar_t text[COUNT];
    for (int i = 0; i < COUNT; i++)
        text[i] = (wchar_t)(FIRST + i);
    GetGlyphIndicesW(dc, text, COUNT, glyphs, 0);
    memset(other, 0, sizeof other);
    GetCharWidthI(dc, 0, COUNT, glyphs, other);
    differs("GetCharWidthI", w, other, FIRST, COUNT);
    for (int i = 0; i < COUNT; i++) {
        SIZE size = {0};
        GetTextExtentPoint32W(dc, &text[i], 1, &size);
        other[i] = size.cx;
    }
    differs("GetTextExtentPoint32W", w, other, FIRST, COUNT);
    ABC abc[COUNT];
    memset(abc, 0, sizeof abc);
    GetCharABCWidthsW(dc, FIRST, LAST, abc);
    for (int i = 0; i < COUNT; i++)
        other[i] = abc[i].abcA + (int)abc[i].abcB + abc[i].abcC;
    differs("GetCharABCWidthsW", w, other, FIRST, COUNT);
    static const MAT2 identity = {{0, 1}, {0, 0}, {0, 0}, {0, 1}};
    for (int i = 0; i < COUNT; i++) {
        GLYPHMETRICS gm = {0};
        GetGlyphOutlineW(dc, FIRST + i, GGO_METRICS, &gm, 0, NULL, &identity);
        other[i] = gm.gmCellIncX;
    }
    differs("GetGlyphOutlineW", w, other, FIRST, COUNT);
    FLOAT floats[COUNT];
    memset(floats, 0, sizeof floats);
    GetCharWidthFloatW(dc, FIRST, LAST, floats);
    /* A width as a float is the width over 16. */
    for (int i = 0; i < COUNT; i++)
        other[i] = floats[i] * 16 == (float)w[i] ? w[i] : (int)(floats[i] * 256 + 0.5f) + 100000;
    differs("GetCharWidthFloatW(256ths+100000)", w, other, FIRST, COUNT);
    ABCFLOAT abcf[COUNT];
    memset(abcf, 0, sizeof abcf);
    GetCharABCWidthsFloatW(dc, FIRST, LAST, abcf);
    for (int i = 0; i < COUNT; i++) {
        float sum = abcf[i].abcfA + abcf[i].abcfB + abcf[i].abcfC;
        other[i] = sum == (float)w[i] ? w[i] : (int)(sum * 16 + 0.5f) + 100000;
    }
    differs("GetCharABCWidthsFloatW(16ths+100000)", w, other, FIRST, COUNT);

    if (face->extended && height < 0) {
        int x[XCOUNT] = {0};
        GetCharWidth32W(dc, XFIRST, XLAST, x);
        printf("x");
        for (int i = 0; i < XCOUNT; i++)
            printf(" %d", x[i]);
        printf("\n");
    }
    {
        static const wchar_t *TEXTS[] = {L"AVATAR To office", L"nnnnn mm nnnnnn"};
        for (int i = 0; i < 2; i++) {
            SIZE size = {0};
            GetTextExtentPoint32W(dc, TEXTS[i], (int)wcslen(TEXTS[i]), &size);
            printf("s %ld \"%ls\"\n", size.cx, TEXTS[i]);
        }
    }
    SelectObject(dc, old);
    DeleteObject(font);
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
    bi.bmiHeader.biWidth = 64;
    bi.bmiHeader.biHeight = -64;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    void *bits;
    HDC dc = CreateCompatibleDC(0);
    SelectObject(dc, CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &bits, 0, 0));
    printf("dpi %d\n", GetDeviceCaps(dc, LOGPIXELSY));

    for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++) {
        printf("font \"%ls\" weight %d italic %d\n", FACES[f].face, FACES[f].weight, FACES[f].italic);
        row_count = 0;
        for (int sign = -1; sign <= 1; sign += 2)
            for (int h = 0; h < (int)HEIGHT_COUNT; h++)
                for (int q = 0; q < QUALITIES; q++) {
                    if (q == 1)
                        printf("q");
                    measure(dc, &FACES[f], sign * HEIGHTS[h], q);
                    if (q == QUALITIES - 1)
                        printf("\n");
                }
    }
    return 0;
}
