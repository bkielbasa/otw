/* Uniscribe and a raster font on a scaled DC (#1289): what
 * ScriptStringAnalyse measures, what ScriptShape and ScriptPlace give,
 * and where ScriptStringOut and ScriptTextOut draw, beside TextOutW on
 * the same DC, for MS Sans Serif, System and Courier in MM_TEXT and in
 * anisotropic modes that scale by 2, 3, 3/2, 2/3 and unevenly, and a
 * world transform of 2.
 *
 *     cl /nologo /W3 usp1289.c usp10.lib gdi32.lib user32.lib
 *     usp1289.exe > usp1289.txt
 *
 * Lines (logical units unless said):
 *   dpi N N
 *   font "FACE"
 *   MODE h HEIGHT s NAME ext CX CY
 *        ssa HR SIZE_CX SIZE_CY lw W1 .. Wn
 *        place HR NOGLYPHINDEX adv A1 .. An abc A B C
 *        text INK out INK sto INK
 *       (GetTextExtentPoint32W; ScriptStringAnalyse(SSA_GLYPHS)'s
 *        HRESULT, ScriptString_pSize and ScriptStringGetLogicalWidths;
 *        ScriptItemize's first item shaped and placed: the HRESULT, the
 *        item's fNoGlyphIndex after ScriptShape, ScriptPlace's advances
 *        and ABC; the ink of TextOutW, ScriptStringOut and ScriptTextOut
 *        at the logical origin, which is device (400, 400), each as the
 *        device box L T R B then "cols" and the device column ranges
 *        that have ink, A-B inclusive; "same" after ScriptStringOut's or
 *        ScriptTextOut's ink when its pixels are TextOutW's exactly).
 */
#include <windows.h>
#include <usp10.h>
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
    {"a2", MM_ANISOTROPIC, 1, 1, 2, 2, {0}},
    {"a3", MM_ANISOTROPIC, 1, 1, 3, 3, {0}},
    {"a15", MM_ANISOTROPIC, 2, 2, 3, 3, {0}},
    {"d3", MM_ANISOTROPIC, 3, 3, 2, 2, {0}},
    {"x2", MM_ANISOTROPIC, 1, 1, 2, 1, {0}},
    {"y2", MM_ANISOTROPIC, 1, 1, 1, 2, {0}},
    {"x3y2", MM_ANISOTROPIC, 1, 1, 3, 2, {0}},
    {"x15y2", MM_ANISOTROPIC, 2, 1, 3, 2, {0}},
    {"x7y5", MM_ANISOTROPIC, 4, 4, 7, 5, {0}},
    {"w2", MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 2}},
};

static const int HEIGHTS[] = {0, -11};

typedef struct {
    const char *name;
    const wchar_t *text;
} STR;

static const STR STRS[] = {
    {"ascii", L"Ab cd"},
    {"hello", L"Hello, World"},
    {"narrow", L"il.Wmi|1"},
};

#define DW 1400
#define DH 700
static DWORD *bits;
static DWORD plain[DW * DH];

static HFONT make(const wchar_t *face, int height) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWeight = 400;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, face);
    return CreateFontIndirectW(&lf);
}

static void clear(void) {
    memset(bits, 0xFF, DW * DH * 4);
    GdiFlush();
}

static void ink(int same) {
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
    if (r < 0) {
        printf(" none");
        return;
    }
    printf(" %d %d %d %d cols", l, t, r + 1, b + 1);
    int start = -1;
    for (int x = l; x <= r + 1; x++) {
        int any = 0;
        if (x <= r)
            for (int y = t; y <= b; y++)
                if ((bits[y * DW + x] & 0xFFFFFF) != 0xFFFFFF) {
                    any = 1;
                    break;
                }
        if (any && start < 0)
            start = x;
        if (!any && start >= 0) {
            printf(" %d-%d", start, x - 1);
            start = -1;
        }
    }
    if (same)
        printf(memcmp(bits, plain, sizeof plain) == 0 ? " same" : " differs");
}

static void line(HDC dc, const char *mode, const wchar_t *face, int height, const STR *s) {
    HGDIOBJ old = SelectObject(dc, make(face, height));
    SIZE size = {0};
    int n = (int)wcslen(s->text);
    GetTextExtentPoint32W(dc, s->text, n, &size);
    printf("%s h %d s %s ext %ld %ld", mode, height, s->name, size.cx, size.cy);

    SCRIPT_STRING_ANALYSIS ssa = NULL;
    HRESULT hr = ScriptStringAnalyse(dc, s->text, n, n * 3 / 2 + 16, -1, SSA_GLYPHS, 0, NULL, NULL, NULL, NULL, NULL, &ssa);
    printf(" ssa %08lx", (unsigned long)hr);
    if (hr == S_OK) {
        const SIZE *ps = ScriptString_pSize(ssa);
        int lw[64] = {0};
        ScriptStringGetLogicalWidths(ssa, lw);
        printf(" %ld %ld lw", ps ? ps->cx : -1, ps ? ps->cy : -1);
        for (int i = 0; i < n; i++)
            printf(" %d", lw[i]);
    }

    SCRIPT_ITEM items[16];
    int count = 0;
    SCRIPT_CACHE sc = NULL;
    WORD glyphs[64], clusters[64];
    SCRIPT_VISATTR va[64];
    int adv[64] = {0};
    GOFFSET off[64];
    ABC abc = {0};
    int ng = 0;
    SCRIPT_ANALYSIS a = {0};
    hr = ScriptItemize(s->text, n, 16, NULL, NULL, items, &count);
    if (hr == S_OK) {
        a = items[0].a;
        hr = ScriptShape(dc, &sc, s->text, n, 64, &a, glyphs, clusters, va, &ng);
    }
    if (hr == S_OK)
        hr = ScriptPlace(dc, &sc, glyphs, ng, va, &a, adv, off, &abc);
    printf(" place %08lx %d adv", (unsigned long)hr, a.fNoGlyphIndex);
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    printf(" abc %d %u %d", abc.abcA, abc.abcB, abc.abcC);

    clear();
    TextOutW(dc, 0, 0, s->text, n);
    printf(" text");
    ink(0);
    memcpy(plain, bits, sizeof plain);

    clear();
    printf(" out");
    if (ssa && ScriptStringOut(ssa, 0, 0, 0, NULL, 0, 0, FALSE) == S_OK)
        ink(1);
    else
        printf(" failed");

    clear();
    printf(" sto");
    if (hr == S_OK && ScriptTextOut(dc, &sc, 0, 0, 0, NULL, &a, NULL, 0, glyphs, ng, adv, NULL, off) == S_OK)
        ink(1);
    else
        printf(" failed");
    printf("\n");
    if (ssa)
        ScriptStringFree(&ssa);
    ScriptFreeCache(&sc);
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
            for (int k = 0; k < (int)(sizeof HEIGHTS / sizeof HEIGHTS[0]); k++)
                for (int s = 0; s < (int)(sizeof STRS / sizeof STRS[0]); s++)
                    line(dc, mode->name, face, HEIGHTS[k], &STRS[s]);
            RestoreDC(dc, saved);
        }
    }
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}
