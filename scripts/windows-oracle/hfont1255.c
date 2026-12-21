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

int main(void) {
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
