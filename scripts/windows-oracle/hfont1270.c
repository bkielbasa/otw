/* Text a raster font lacks under a mapping mode or world transform
 * (#1270): the extents, widths and ink of wide strings mixing ASCII with
 * characters MS Sans Serif, System and Courier do not have (Greek,
 * Cyrillic, CJK, symbols), which Windows draws in a font linked to the
 * raster one, in MM_TEXT and in modes that scale without turning.
 *
 *     cl /nologo /W3 hfont1270.c gdi32.lib user32.lib
 *     hfont1270.exe > hfont1270.txt
 *
 * Lines:
 *   dpi N N
 *   font "FACE"
 *   MODE h HEIGHT s NAME tm HEIGHT ASCENT ext CX CY exex E1 .. En
 *        cw W1 .. Wn ink L T R B
 *       (TEXTMETRIC's height and ascent, GetTextExtentPoint32W of the
 *        string, GetTextExtentExPointW's extents of each code unit,
 *        GetCharWidth32W of each code unit, all in logical units; the
 *        device bounding box of the ink of the string drawn by TextOutW
 *        at the logical origin, which is device (400, 400); "ink none"
 *        when nothing was drawn). MODE "text" is MM_TEXT at the heights
 *        the scaled modes make on the device too.
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static const wchar_t *FACES[] = {L"MS Sans Serif", L"System", L"Courier"};

typedef struct {
    const char *name;
    int map;
    int wx, wy, vx, vy;
    double world[4];
} MODE;

static const MODE MODES[] = {
    {"text", MM_TEXT, 0, 0, 0, 0, {0}},
    {"x2", MM_ISOTROPIC, 1, 1, 2, 2, {0}},
    {"x3", MM_ISOTROPIC, 1, 1, 3, 3, {0}},
    {"half", MM_ISOTROPIC, 2, 2, 1, 1, {0}},
    {"d3", MM_ISOTROPIC, 3, 3, 2, 2, {0}},
    {"lometric", MM_LOMETRIC, 0, 0, 0, 0, {0}},
    {"w2", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 2}},
};

static const int HEIGHTS[] = {0, -11, -16, 13};
/* MM_TEXT also at the device heights the scaled modes make. */
static const int TEXT_HEIGHTS[] = {0, -11, -16, 13, -4, -5, -6, -7, -8, -22, -32, -33, -48, 5, 6, 7, 9, 26, 39};

typedef struct {
    const char *name;
    const wchar_t *text;
} STR;

static const STR STRS[] = {
    {"ascii", L"Ab cd"},
    {"greek", L"Ab \x03B1\x03B2\x03B3 cd"},
    {"cyrillic", L"Ab \x0436\x0438\x043B cd"},
    {"cjk", L"Ab \x6F22\x5B57 cd"},
    {"symbol", L"Ab \x2605\x2192 cd"},
    {"only", L"\x03B1\x0436\x6F22\x2605"},
};

#define DW 1800
#define DH 900
static DWORD *bits;

static HFONT make(const wchar_t *face, int height) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWeight = 400;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, face);
    return CreateFontIndirectW(&lf);
}

static void line(HDC dc, const char *mode, const wchar_t *face, int height, const STR *s) {
    HGDIOBJ old = SelectObject(dc, make(face, height));
    TEXTMETRICW tm;
    SIZE size = {0}, exsize = {0};
    int n = (int)wcslen(s->text);
    INT ex[32] = {0};
    GetTextMetricsW(dc, &tm);
    GetTextExtentPoint32W(dc, s->text, n, &size);
    GetTextExtentExPointW(dc, s->text, n, 0, NULL, ex, &exsize);
    printf("%s h %d s %s tm %ld %ld ext %ld %ld exex", mode, height, s->name, tm.tmHeight, tm.tmAscent, size.cx, size.cy);
    for (int i = 0; i < n; i++)
        printf(" %d", ex[i]);
    printf(" cw");
    for (int i = 0; i < n; i++) {
        INT w = 0;
        GetCharWidth32W(dc, s->text[i], s->text[i], &w);
        printf(" %d", w);
    }
    memset(bits, 0xFF, DW * DH * 4);
    GdiFlush();
    TextOutW(dc, 0, 0, s->text, n);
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
    if (r < 0)
        printf(" ink none\n");
    else
        printf(" ink %d %d %d %d\n", l, t, r + 1, b + 1);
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
            const int *hs = m == 0 ? TEXT_HEIGHTS : HEIGHTS;
            int count = m == 0 ? (int)(sizeof TEXT_HEIGHTS / sizeof TEXT_HEIGHTS[0]) : (int)(sizeof HEIGHTS / sizeof HEIGHTS[0]);
            for (int k = 0; k < count; k++)
                for (int s = 0; s < (int)(sizeof STRS / sizeof STRS[0]); s++)
                    line(dc, mode->name, face, hs[k], &STRS[s]);
            RestoreDC(dc, saved);
        }
    }
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}
