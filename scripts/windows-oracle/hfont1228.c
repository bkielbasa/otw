/* A LOGFONT with no height under a mapping mode or world transform
 * (#1228): hfont1181.c found that the default em of 16 pixels is device
 * pixels where two device units are a logical one; this prints TEXTMETRIC
 * (logical units) and the extent of a string at lfHeight 0 and -16 (and
 * 0 with a width) in modes that scale x and y apart, shrink, flip, are
 * metric, or are a world transform (scaled, stretched, turned), for OTW's
 * fonts, some of Windows' TrueType ones, the raster and vector fonts.
 *
 *     cl /nologo /W3 hfont1228.c gdi32.lib user32.lib
 *     hfont1228.exe REPO\fonts > hfont1228.txt
 *
 * Lines:
 *   file NAME added N
 *   dpi N
 *   font "FACE" weight W: face "GOT"
 *   MODE h HEIGHT w WIDTH tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL
 *        AVERAGE MAX PITCH ext CX CY
 */
#include <windows.h>
#include <math.h>
#include <stdio.h>

static const char *FILES[] = {
    "DejaVuSans.ttf", "DejaVuSerif.ttf", "DejaVuSansMono.ttf", "LiberationSans-Regular.ttf", "LiberationSans-Bold.ttf",
    "LiberationSerif-Regular.ttf", "LiberationMono-Regular.ttf", "Carlito-Regular.ttf", "Caladea-Regular.ttf",
    "Gelasio-Regular.ttf", "selawk.ttf", "selawkb.ttf", "Inconsolata-SemiExpanded.ttf",
};

typedef struct {
    const wchar_t *face;
    int weight;
} FACE;
static const FACE FACES[] = {
    {L"DejaVu Sans", 400}, {L"DejaVu Serif", 400}, {L"DejaVu Sans Mono", 400}, {L"Liberation Sans", 400}, {L"Liberation Sans", 700},
    {L"Liberation Serif", 400}, {L"Liberation Mono", 400}, {L"Carlito", 400}, {L"Caladea", 400}, {L"Gelasio", 400},
    {L"Selawik", 400}, {L"Selawik", 700}, {L"Inconsolata SemiExpanded", 400},
    {L"Segoe UI", 400}, {L"Arial", 400}, {L"Tahoma", 400}, {L"Verdana", 400}, {L"Courier New", 400},
    {L"MS Sans Serif", 400}, {L"MS Serif", 400}, {L"Courier", 400}, {L"System", 400}, {L"Fixedsys", 400},
    {L"Terminal", 400}, {L"Small Fonts", 400}, {L"Modern", 400},
};

typedef struct {
    const char *name;
    int map;          /* mapping mode */
    int wx, wy, vx, vy; /* window and viewport extents (MM_ANISOTROPIC) */
    double world[4];  /* eM11 eM12 eM21 eM22 (GM_ADVANCED) or zero */
} MODE;

#define DEG30C 0.86602540378
#define DEG30S 0.5
static const MODE MODES[] = {
    {"text", MM_TEXT, 0, 0, 0, 0, {0}},
    {"x2", MM_ANISOTROPIC, 1, 1, 2, 2, {0}},
    {"x2y3", MM_ANISOTROPIC, 1, 1, 2, 3, {0}},
    {"x3y2", MM_ANISOTROPIC, 1, 1, 3, 2, {0}},
    {"x1y2", MM_ANISOTROPIC, 1, 1, 1, 2, {0}},
    {"x2y1", MM_ANISOTROPIC, 1, 1, 2, 1, {0}},
    {"x2yneg2", MM_ANISOTROPIC, 1, 1, 2, -2, {0}},
    {"x3", MM_ANISOTROPIC, 1, 1, 3, 3, {0}},
    {"d3", MM_ANISOTROPIC, 3, 3, 2, 2, {0}},
    {"half", MM_ANISOTROPIC, 2, 2, 1, 1, {0}},
    {"x3by2", MM_ANISOTROPIC, 2, 2, 3, 3, {0}},
    {"lometric", MM_LOMETRIC, 0, 0, 0, 0, {0}},
    {"himetric", MM_HIMETRIC, 0, 0, 0, 0, {0}},
    {"loenglish", MM_LOENGLISH, 0, 0, 0, 0, {0}},
    {"hienglish", MM_HIENGLISH, 0, 0, 0, 0, {0}},
    {"twips", MM_TWIPS, 0, 0, 0, 0, {0}},
    {"w2", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 2}},
    {"w2y1", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 1}},
    {"w1y3", MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 3}},
    {"whalf", MM_TEXT, 0, 0, 0, 0, {0.5, 0, 0, 0.5}},
    {"w1.5", MM_TEXT, 0, 0, 0, 0, {1.5, 0, 0, 1.5}},
    {"rot30", MM_TEXT, 0, 0, 0, 0, {DEG30C, DEG30S, -DEG30S, DEG30C}},
    {"rot30x2", MM_TEXT, 0, 0, 0, 0, {2 * DEG30C, 2 * DEG30S, -2 * DEG30S, 2 * DEG30C}},
    {"rot90", MM_TEXT, 0, 0, 0, 0, {0, 1, -1, 0}},
    {"rot90x2y3", MM_TEXT, 0, 0, 0, 0, {0, 2, -3, 0}},
    {"shear", MM_TEXT, 0, 0, 0, 0, {1, 0, 0.5, 1}},
    {"w2+x2", MM_ANISOTROPIC, 1, 1, 2, 2, {2, 0, 0, 2}},
};

static const wchar_t TEXT[] = L"Hello, World";

static void line(HDC dc, const char *mode, const FACE *face, int height, int width) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWidth = width;
    lf.lfWeight = face->weight;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, face->face);
    HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
    TEXTMETRICW tm;
    SIZE size = {0};
    GetTextMetricsW(dc, &tm);
    GetTextExtentPoint32W(dc, TEXT, (int)wcslen(TEXT), &size);
    printf("%s h %d w %d tm %ld %ld %ld %ld %ld %ld %ld %d ext %ld %ld\n", mode, height, width, tm.tmHeight, tm.tmAscent, tm.tmDescent,
           tm.tmInternalLeading, tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmPitchAndFamily, size.cx, size.cy);
    DeleteObject(SelectObject(dc, old));
}

int main(int argc, char **argv) {
    for (int k = 0; k < (int)(sizeof FILES / sizeof FILES[0]) && argc > 1; k++) {
        char path[MAX_PATH];
        snprintf(path, sizeof path, "%s\\%s", argv[1], FILES[k]);
        printf("file %s added %d\n", FILES[k], AddFontResourceExA(path, FR_PRIVATE, 0));
    }
    HDC screen = GetDC(NULL);
    HDC dc = CreateCompatibleDC(screen);
    printf("dpi %d %d\n", GetDeviceCaps(dc, LOGPIXELSX), GetDeviceCaps(dc, LOGPIXELSY));

    for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++) {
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
        for (int m = 0; m < (int)(sizeof MODES / sizeof MODES[0]); m++) {
            const MODE *mode = &MODES[m];
            int saved = SaveDC(dc);
            SetMapMode(dc, mode->map);
            if (mode->map == MM_ANISOTROPIC) {
                SetWindowExtEx(dc, mode->wx, mode->wy, NULL);
                SetViewportExtEx(dc, mode->vx, mode->vy, NULL);
            }
            if (mode->world[0] != 0 || mode->world[1] != 0) {
                XFORM x = {(FLOAT)mode->world[0], (FLOAT)mode->world[1], (FLOAT)mode->world[2], (FLOAT)mode->world[3], 0, 0};
                SetGraphicsMode(dc, GM_ADVANCED);
                if (!SetWorldTransform(dc, &x))
                    printf("%s world refused\n", mode->name);
            }
            line(dc, mode->name, face, 0, 0);
            line(dc, mode->name, face, -16, 0);
            line(dc, mode->name, face, 16, 0);
            line(dc, mode->name, face, 0, 10);
            RestoreDC(dc, saved);
        }
    }
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}
