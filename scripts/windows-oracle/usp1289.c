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
#include <stdlib.h>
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

/* `usp1289.exe 1366` (#1366): where a unit is smaller than a pixel,
 * what ScriptPlace measures and from which font, and where
 * ScriptStringOut draws each glyph.
 *
 *   strike FACE HEIGHT tm TMHEIGHT AVE MAX cw W..   (MM_TEXT, lfHeight
 *       HEIGHT: GetTextMetricsW's height, average and maximum width and
 *       GetCharWidth32W of each of SET)
 *   m FACE MODE h HEIGHT s NAME tm TMHEIGHT AVE MAX cw W.. abcw RET A B C..
 *       ext CX cmap HR G.. gabc A B C.. place HR ADV.. abc A B C cheight HR H
 *       warm HR ADV.. wheight H back HR ADV..
 *       (in MODE: GetTextMetricsW; GetCharWidth32W and GetCharABCWidthsW
 *        of each character; GetTextExtentPoint32W; with a fresh
 *        SCRIPT_CACHE ScriptGetCMap and ScriptGetGlyphABCWidth of each
 *        glyph, ScriptShape and ScriptPlace's advances and ABC,
 *        ScriptCacheGetHeight; "warm": a cache first used to shape and
 *        place the string in MM_TEXT on the same DC, then used here;
 *        "back": the fresh cache, after this, used in MM_TEXT)
 *   o FACE MODE h HEIGHT s NAME items N ssa HR chars N size CX lw W..
 *       cpx LEAD/TRAIL.. out COLS.. dxlw COLS.. dxadv COLS.. sto COLS..
 *       (ScriptItemize's item count; ScriptStringAnalyse(SSA_GLYPHS),
 *        ScriptString_pcOutChars, pSize, ScriptStringGetLogicalWidths,
 *        ScriptStringCPtoX of each character leading and trailing; the
 *        inked device columns (origin 0) of ScriptStringOut,
 *        ExtTextOutW with the logical widths as lpDx, ExtTextOutW with
 *        ScriptPlace's advances as lpDx and ScriptTextOut)
 *   sel I box L R ink COLS..
 *       (ScriptStringOut with character I alone selected: the device
 *        columns of the highlight's background and the ink inside it)
 */
static const wchar_t *SET = L"Ab cdHeloWr,mil.|1";

static const MODE MODES66[] = {
    {"text", MM_TEXT, 0, 0, 0, 0, {0}},
    {"a2", MM_ANISOTROPIC, 1, 1, 2, 2, {0}},
    {"a15", MM_ANISOTROPIC, 2, 2, 3, 3, {0}},
    {"a43", MM_ANISOTROPIC, 3, 3, 4, 4, {0}},
    {"a54", MM_ANISOTROPIC, 4, 4, 5, 5, {0}},
    {"a52", MM_ANISOTROPIC, 2, 2, 5, 5, {0}},
    {"x7y5", MM_ANISOTROPIC, 4, 4, 7, 5, {0}},
    {"d43", MM_ANISOTROPIC, 4, 4, 3, 3, {0}},
    {"d3", MM_ANISOTROPIC, 3, 3, 2, 2, {0}},
    {"d2", MM_ANISOTROPIC, 2, 2, 1, 1, {0}},
};

static const STR STRS66[] = {
    {"ascii", L"Ab cd"},
    {"hello", L"Hello, World"},
    {"narrow", L"il.Wmi|1"},
    {"ells", L"llllllll"},
    {"commas", L"l,l,l,l,"},
    {"spaces", L"l l l l "},
    {"arrs", L"rrrrrrrr"},
    {"abab", L"AbAbAbAb"},
    {"iwi", L"iiiWWiii"},
};

/* The device columns, from the origin 400, of rows 300..559 whose pixels
 * are `want` (or, want < 0, not white) between columns lo and hi. */
static void cols(int want, int lo, int hi) {
    GdiFlush();
    int start = -1, any = 0;
    for (int x = lo; x <= hi + 1; x++) {
        int hit = 0;
        if (x <= hi)
            for (int y = 300; y < 560; y++) {
                DWORD p = bits[y * DW + x] & 0xFFFFFF;
                if (want < 0 ? p != 0xFFFFFF : p == (DWORD)want) {
                    hit = 1;
                    break;
                }
            }
        if (hit && start < 0)
            start = x;
        if (!hit && start >= 0) {
            printf(" %d-%d", start - 400, x - 1 - 400);
            start = -1;
            any = 1;
        }
    }
    if (!any)
        printf(" none");
}

static void strikes(HDC dc) {
    for (int f = 0; f < 3; f++)
        for (int h = 8; h <= 40; h++) {
            HGDIOBJ old = SelectObject(dc, make(FACES[f], h));
            TEXTMETRICW tm;
            GetTextMetricsW(dc, &tm);
            printf("strike %d %d tm %ld %ld %ld cw", f, h, tm.tmHeight, tm.tmAveCharWidth, tm.tmMaxCharWidth);
            for (const wchar_t *c = SET; *c; c++) {
                INT w = -1;
                GetCharWidth32W(dc, *c, *c, &w);
                printf(" %d", w);
            }
            printf("\n");
            DeleteObject(SelectObject(dc, old));
        }
}

static void place_text(HDC dc, SCRIPT_CACHE *sc, const wchar_t *t, int n, int *adv, ABC *abc, int *ng, HRESULT *out) {
    SCRIPT_ITEM items[16];
    int count = 0;
    WORD glyphs[64], clusters[64];
    SCRIPT_VISATTR va[64];
    GOFFSET off[64];
    HRESULT hr = ScriptItemize(t, n, 16, NULL, NULL, items, &count);
    SCRIPT_ANALYSIS a = items[0].a;
    if (hr == S_OK)
        hr = ScriptShape(dc, sc, t, n, 64, &a, glyphs, clusters, va, ng);
    if (hr == S_OK)
        hr = ScriptPlace(dc, sc, glyphs, *ng, va, &a, adv, off, abc);
    *out = hr;
}

static void plain_dc(HDC dc) {
    SetGraphicsMode(dc, GM_ADVANCED);
    ModifyWorldTransform(dc, NULL, MWT_IDENTITY);
    SetMapMode(dc, MM_TEXT);
    SetViewportOrgEx(dc, 400, 400, NULL);
}

static void measure66(HDC dc, int f, const MODE *mode, int height, const STR *s) {
    const wchar_t *t = s->text;
    int n = (int)wcslen(t);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    printf("m %d %s h %d s %s tm %ld %ld %ld cw", f, mode->name, height, s->name, tm.tmHeight, tm.tmAveCharWidth, tm.tmMaxCharWidth);
    for (int i = 0; i < n; i++) {
        INT w = -1;
        GetCharWidth32W(dc, t[i], t[i], &w);
        printf(" %d", w);
    }
    printf(" abcw");
    for (int i = 0; i < n; i++) {
        ABC abc = {0};
        BOOL ok = GetCharABCWidthsW(dc, t[i], t[i], &abc);
        if (i == 0)
            printf(" %d", ok);
        printf(" %d %u %d", abc.abcA, abc.abcB, abc.abcC);
    }
    SIZE size = {0};
    GetTextExtentPoint32W(dc, t, n, &size);
    printf(" ext %ld", size.cx);

    SCRIPT_CACHE sc = NULL;
    WORD g[64] = {0};
    HRESULT hr = ScriptGetCMap(dc, &sc, t, n, 0, g);
    printf(" cmap %08lx", (unsigned long)hr);
    for (int i = 0; i < n; i++)
        printf(" %u", g[i]);
    printf(" gabc");
    for (int i = 0; i < n; i++) {
        ABC abc = {0};
        hr = ScriptGetGlyphABCWidth(dc, &sc, g[i], &abc);
        if (i == 0)
            printf(" %08lx", (unsigned long)hr);
        printf(" %d %u %d", abc.abcA, abc.abcB, abc.abcC);
    }
    ScriptFreeCache(&sc);

    sc = NULL;
    int adv[64] = {0}, ng = 0;
    ABC abc = {0};
    place_text(dc, &sc, t, n, adv, &abc, &ng, &hr);
    printf(" place %08lx", (unsigned long)hr);
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    printf(" abc %d %u %d", abc.abcA, abc.abcB, abc.abcC);
    long ch = -1;
    hr = ScriptCacheGetHeight(dc, &sc, &ch);
    printf(" cheight %08lx %ld", (unsigned long)hr, ch);

    SCRIPT_CACHE warm = NULL;
    int saved = SaveDC(dc);
    plain_dc(dc);
    place_text(dc, &warm, t, n, adv, &abc, &ng, &hr);
    RestoreDC(dc, saved);
    place_text(dc, &warm, t, n, adv, &abc, &ng, &hr);
    printf(" warm %08lx", (unsigned long)hr);
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    ch = -1;
    ScriptCacheGetHeight(dc, &warm, &ch);
    printf(" wheight %ld", ch);
    ScriptFreeCache(&warm);

    saved = SaveDC(dc);
    plain_dc(dc);
    place_text(dc, &sc, t, n, adv, &abc, &ng, &hr);
    RestoreDC(dc, saved);
    printf(" back %08lx", (unsigned long)hr);
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    ScriptFreeCache(&sc);
    printf("\n");
}

static void draw66(HDC dc, int f, const MODE *mode, int height, const STR *s, int sel) {
    const wchar_t *t = s->text;
    int n = (int)wcslen(t);
    SCRIPT_ITEM items[16];
    int count = 0;
    ScriptItemize(t, n, 16, NULL, NULL, items, &count);
    printf("o %d %s h %d s %s items %d", f, mode->name, height, s->name, count);
    SCRIPT_STRING_ANALYSIS ssa = NULL;
    HRESULT hr = ScriptStringAnalyse(dc, t, n, n * 3 / 2 + 16, -1, SSA_GLYPHS, 0, NULL, NULL, NULL, NULL, NULL, &ssa);
    printf(" ssa %08lx", (unsigned long)hr);
    if (hr != S_OK) {
        printf("\n");
        return;
    }
    const int *pc = ScriptString_pcOutChars(ssa);
    const SIZE *ps = ScriptString_pSize(ssa);
    int lw[64] = {0};
    ScriptStringGetLogicalWidths(ssa, lw);
    printf(" chars %d size %ld lw", pc ? *pc : -1, ps ? ps->cx : -1);
    for (int i = 0; i < n; i++)
        printf(" %d", lw[i]);
    printf(" cpx");
    for (int i = 0; i < n; i++) {
        int lead = 0, trail = 0;
        ScriptStringCPtoX(ssa, i, FALSE, &lead);
        ScriptStringCPtoX(ssa, i, TRUE, &trail);
        printf(" %d/%d", lead, trail);
    }
    clear();
    ScriptStringOut(ssa, 0, 0, 0, NULL, 0, 0, FALSE);
    printf(" out");
    cols(-1, 0, DW - 1);
    clear();
    ExtTextOutW(dc, 0, 0, 0, NULL, t, n, lw);
    printf(" dxlw");
    cols(-1, 0, DW - 1);

    SCRIPT_CACHE sc = NULL;
    WORD glyphs[64], clusters[64];
    SCRIPT_VISATTR va[64];
    GOFFSET off[64];
    int adv[64] = {0}, ng = 0;
    ABC abc;
    SCRIPT_ANALYSIS a = items[0].a;
    hr = ScriptShape(dc, &sc, t, n, 64, &a, glyphs, clusters, va, &ng);
    if (hr == S_OK)
        hr = ScriptPlace(dc, &sc, glyphs, ng, va, &a, adv, off, &abc);
    clear();
    ExtTextOutW(dc, 0, 0, 0, NULL, t, n, adv);
    printf(" dxadv");
    cols(-1, 0, DW - 1);
    clear();
    if (hr == S_OK)
        ScriptTextOut(dc, &sc, 0, 0, 0, NULL, &a, NULL, 0, glyphs, ng, adv, NULL, off);
    printf(" sto");
    cols(-1, 0, DW - 1);
    printf("\n");
    ScriptFreeCache(&sc);

    if (sel) {
        COLORREF hl = GetSysColor(COLOR_HIGHLIGHT);
        int want = (GetRValue(hl) << 16) | (GetGValue(hl) << 8) | GetBValue(hl);
        for (int i = 0; i < n; i++) {
            clear();
            ScriptStringOut(ssa, 0, 0, 0, NULL, i, i + 1, FALSE);
            GdiFlush();
            int l = -1, r = -1;
            for (int x = 0; x < DW; x++)
                for (int y = 300; y < 560; y++)
                    if ((bits[y * DW + x] & 0xFFFFFF) == (DWORD)want) {
                        if (l < 0)
                            l = x;
                        r = x;
                        break;
                    }
            printf("sel %d box %d %d ink", i, l < 0 ? -1 : l - 400, r < 0 ? -1 : r - 400);
            if (l >= 0) {
                /* ink inside the box: neither the highlight nor white */
                int start = -1, any = 0;
                for (int x = l; x <= r + 1; x++) {
                    int hit = 0;
                    if (x <= r)
                        for (int y = 300; y < 560; y++) {
                            DWORD p = bits[y * DW + x] & 0xFFFFFF;
                            if (p != (DWORD)want && p != 0xFFFFFF) {
                                hit = 1;
                                break;
                            }
                        }
                    if (hit && start < 0)
                        start = x;
                    if (!hit && start >= 0) {
                        printf(" %d-%d", start - 400, x - 1 - 400);
                        start = -1;
                        any = 1;
                    }
                }
                if (!any)
                    printf(" none");
            }
            printf("\n");
        }
    }
    ScriptStringFree(&ssa);
}

static void round66(HDC dc) {
    COLORREF hl = GetSysColor(COLOR_HIGHLIGHT), ht = GetSysColor(COLOR_HIGHLIGHTTEXT);
    printf("highlight %06lx %06lx\n", (unsigned long)hl, (unsigned long)ht);
    strikes(dc);
    for (int f = 0; f < 3; f++)
        for (int m = 0; m < (int)(sizeof MODES66 / sizeof MODES66[0]); m++) {
            const MODE *mode = &MODES66[m];
            int saved = SaveDC(dc);
            SetMapMode(dc, mode->map);
            if (mode->map == MM_ANISOTROPIC) {
                SetWindowExtEx(dc, mode->wx, mode->wy, NULL);
                SetViewportExtEx(dc, mode->vx, mode->vy, NULL);
            }
            SetViewportOrgEx(dc, 400, 400, NULL);
            for (int k = 0; k < (int)(sizeof HEIGHTS / sizeof HEIGHTS[0]); k++)
                for (int s = 0; s < (int)(sizeof STRS66 / sizeof STRS66[0]); s++) {
                    HGDIOBJ old = SelectObject(dc, make(FACES[f], HEIGHTS[k]));
                    if (s < 3)
                        measure66(dc, f, mode, HEIGHTS[k], &STRS66[s]);
                    draw66(dc, f, mode, HEIGHTS[k], &STRS66[s], 1);
                    DeleteObject(SelectObject(dc, old));
                }
            RestoreDC(dc, saved);
        }
}

/* `usp1289.exe 1366b`: the second round of #1366.
 *
 *   p FACE MODE s NAME adv A.. again A.. other A..
 *       (ScriptPlace's advances of the string's single item with a fresh
 *        cache; "again": the same call once more on that cache; "other":
 *        a fresh cache, ScriptPlace of "lll" first, then of the string)
 *   b FACE MODE s NAME items P.. lw W.. out COLS.. x1 COLS.. x2 COLS..
 *       per COLS.. peradv A..
 *       (ScriptItemize's items as their first characters; the logical
 *        widths; ScriptStringOut's inked columns at x 0, 1 and 2; each
 *        item shaped, placed with one cache and drawn by ScriptTextOut at
 *        its first character's logical place, and those advances)
 */
static const MODE MODES66B[] = {
    {"a15", MM_ANISOTROPIC, 2, 2, 3, 3, {0}},
    {"a43", MM_ANISOTROPIC, 3, 3, 4, 4, {0}},
    {"a54", MM_ANISOTROPIC, 4, 4, 5, 5, {0}},
    {"a74", MM_ANISOTROPIC, 4, 4, 7, 7, {0}},
    {"a52", MM_ANISOTROPIC, 2, 2, 5, 5, {0}},
    {"d3", MM_ANISOTROPIC, 3, 3, 2, 2, {0}},
    {"d52", MM_ANISOTROPIC, 5, 5, 2, 2, {0}},
    {"d54", MM_ANISOTROPIC, 5, 5, 4, 4, {0}},
    {"d74", MM_ANISOTROPIC, 7, 7, 4, 4, {0}},
    {"d53", MM_ANISOTROPIC, 5, 5, 3, 3, {0}},
    {"d31", MM_ANISOTROPIC, 3, 3, 1, 1, {0}},
};

static const STR STRS66B[] = {
    {"ells", L"llllllllllll"},
    {"ays", L"AAAAAAAAAAAA"},
    {"la", L"lAlAlAlAlAlA"},
    {"hello", L"Hello, World"},
    {"commas", L"l,l,l,l,l,l,l,l,l,l,l,l,"},
    {"pairs", L"ll,ll,ll,ll,ll,ll,ll,ll,"},
    {"bars", L"A|A|A|A|A|A|A|A|A|A|"},
};

static void place66(HDC dc, int f, const MODE *mode, const STR *s) {
    int n = (int)wcslen(s->text), adv[64] = {0}, ng = 0;
    ABC abc;
    HRESULT hr;
    SCRIPT_CACHE sc = NULL;
    printf("p %d %s s %s adv", f, mode->name, s->name);
    place_text(dc, &sc, s->text, n, adv, &abc, &ng, &hr);
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    printf(" again");
    place_text(dc, &sc, s->text, n, adv, &abc, &ng, &hr);
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    ScriptFreeCache(&sc);
    sc = NULL;
    place_text(dc, &sc, L"lll", 3, adv, &abc, &ng, &hr);
    place_text(dc, &sc, s->text, n, adv, &abc, &ng, &hr);
    printf(" other");
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    ScriptFreeCache(&sc);
    printf("\n");
}

static void items66(HDC dc, int f, const MODE *mode, const STR *s) {
    const wchar_t *t = s->text;
    int n = (int)wcslen(t);
    SCRIPT_ITEM items[64];
    int count = 0;
    ScriptItemize(t, n, 63, NULL, NULL, items, &count);
    printf("b %d %s s %s items", f, mode->name, s->name);
    for (int k = 0; k < count; k++)
        printf(" %d", items[k].iCharPos);
    SCRIPT_STRING_ANALYSIS ssa = NULL;
    if (ScriptStringAnalyse(dc, t, n, n * 3 / 2 + 16, -1, SSA_GLYPHS, 0, NULL, NULL, NULL, NULL, NULL, &ssa) != S_OK) {
        printf(" failed\n");
        return;
    }
    int lw[64] = {0};
    ScriptStringGetLogicalWidths(ssa, lw);
    printf(" lw");
    for (int i = 0; i < n; i++)
        printf(" %d", lw[i]);
    const char *names[] = {" out", " x1", " x2"};
    for (int x = 0; x < 3; x++) {
        clear();
        ScriptStringOut(ssa, x, 0, 0, NULL, 0, 0, FALSE);
        printf("%s", names[x]);
        cols(-1, 0, DW - 1);
    }
    ScriptStringFree(&ssa);
    clear();
    SCRIPT_CACHE sc = NULL;
    int all[64] = {0}, at = 0, logical = 0;
    for (int k = 0; k < count; k++) {
        int from = items[k].iCharPos, len = items[k + 1].iCharPos - from;
        WORD glyphs[64], clusters[64];
        SCRIPT_VISATTR va[64];
        GOFFSET off[64];
        int adv[64] = {0}, ng = 0;
        ABC abc;
        SCRIPT_ANALYSIS a = items[k].a;
        if (ScriptShape(dc, &sc, t + from, len, 64, &a, glyphs, clusters, va, &ng) != S_OK)
            continue;
        ScriptPlace(dc, &sc, glyphs, ng, va, &a, adv, off, &abc);
        ScriptTextOut(dc, &sc, logical, 0, 0, NULL, &a, NULL, 0, glyphs, ng, adv, NULL, off);
        for (int i = 0; i < ng; i++) {
            logical += adv[i];
            all[at++] = adv[i];
        }
    }
    ScriptFreeCache(&sc);
    printf(" per");
    cols(-1, 0, DW - 1);
    printf(" peradv");
    for (int i = 0; i < at; i++)
        printf(" %d", all[i]);
    printf("\n");
}

static void round66b(HDC dc) {
    for (int f = 0; f < 3; f += 2)
        for (int m = 0; m < (int)(sizeof MODES66B / sizeof MODES66B[0]); m++) {
            const MODE *mode = &MODES66B[m];
            int saved = SaveDC(dc);
            SetMapMode(dc, mode->map);
            SetWindowExtEx(dc, mode->wx, mode->wy, NULL);
            SetViewportExtEx(dc, mode->vx, mode->vy, NULL);
            SetViewportOrgEx(dc, 400, 400, NULL);
            HGDIOBJ old = SelectObject(dc, make(FACES[f], 0));
            for (int s = 0; s < (int)(sizeof STRS66B / sizeof STRS66B[0]); s++) {
                if (s < 4)
                    place66(dc, f, mode, &STRS66B[s]);
                items66(dc, f, mode, &STRS66B[s]);
            }
            DeleteObject(SelectObject(dc, old));
            RestoreDC(dc, saved);
        }
}

/* `usp1289.exe 1366c`: the calls ScriptStringOut makes, recorded in an
 * enhanced metafile with the mapping set on it.
 *
 *   e FACE MODE s NAME           (ScriptStringOut at 0, 0 of the string)
 *   t ref X Y opts O n N dx D.. "TEXT"   (each EMR_EXTTEXTOUTW: its
 *       reference point, options, characters and lpDx)
 *   r TYPE                       (any other record but the header's,
 *       the mapping's and EOF)
 */
static int CALLBACK record(HDC dc, HANDLETABLE *ht, const ENHMETARECORD *r, int n, LPARAM p) {
    (void)dc; (void)ht; (void)n; (void)p;
    if (r->iType == EMR_EXTTEXTOUTW) {
        const EMREXTTEXTOUTW *e = (const EMREXTTEXTOUTW *)r;
        const wchar_t *s = (const wchar_t *)((const BYTE *)r + e->emrtext.offString);
        const INT *dx = (const INT *)((const BYTE *)r + e->emrtext.offDx);
        printf("t ref %ld %ld opts %lx n %lu dx", e->emrtext.ptlReference.x, e->emrtext.ptlReference.y, e->emrtext.fOptions, e->emrtext.nChars);
        for (DWORD i = 0; i < e->emrtext.nChars; i++)
            printf(" %d", e->emrtext.offDx ? dx[i] : 0);
        printf(" \"");
        for (DWORD i = 0; i < e->emrtext.nChars; i++)
            printf("%c", s[i] < 128 ? (char)s[i] : '?');
        printf("\" mode %lu scale %g %g\n", e->iGraphicsMode, e->exScale, e->eyScale);
    } else if (r->iType != EMR_HEADER && r->iType != EMR_EOF && r->iType != EMR_SETMAPMODE && r->iType != EMR_SETWINDOWEXTEX && r->iType != EMR_SETVIEWPORTEXTEX)
        printf("r %lu\n", r->iType);
    return 1;
}

static void round66c(HDC screen) {
    static const MODE modes[] = {
        {"a15", MM_ANISOTROPIC, 2, 2, 3, 3, {0}},
        {"a43", MM_ANISOTROPIC, 3, 3, 4, 4, {0}},
        {"x7y5", MM_ANISOTROPIC, 4, 4, 7, 5, {0}},
        {"d3", MM_ANISOTROPIC, 3, 3, 2, 2, {0}},
    };
    static const STR strs[] = {
        {"hello", L"Hello, World"},
        {"narrow", L"il.Wmi|1"},
        {"commas", L"l,l,l,l,l,l,l,l,"},
    };
    for (int f = 0; f < 3; f += 2)
        for (int m = 0; m < 4; m++)
            for (int s = 0; s < 3; s++) {
                HDC dc = CreateEnhMetaFileW(screen, NULL, NULL, NULL);
                SetMapMode(dc, MM_ANISOTROPIC);
                SetWindowExtEx(dc, modes[m].wx, modes[m].wy, NULL);
                SetViewportExtEx(dc, modes[m].vx, modes[m].vy, NULL);
                SetBkMode(dc, TRANSPARENT);
                HGDIOBJ old = SelectObject(dc, make(FACES[f], 0));
                const wchar_t *t = strs[s].text;
                int n = (int)wcslen(t);
                printf("e %d %s s %s\n", f, modes[m].name, strs[s].name);
                SCRIPT_STRING_ANALYSIS ssa = NULL;
                if (ScriptStringAnalyse(dc, t, n, n * 3 / 2 + 16, -1, SSA_GLYPHS, 0, NULL, NULL, NULL, NULL, NULL, &ssa) == S_OK) {
                    int lw[64] = {0};
                    ScriptStringGetLogicalWidths(ssa, lw);
                    printf("lw");
                    for (int i = 0; i < n; i++)
                        printf(" %d", lw[i]);
                    printf("\n");
                    ScriptStringOut(ssa, 0, 0, 0, NULL, 0, 0, FALSE);
                    ScriptStringFree(&ssa);
                } else
                    printf("failed\n");
                DeleteObject(SelectObject(dc, old));
                HENHMETAFILE emf = CloseEnhMetaFile(dc);
                EnumEnhMetaFile(NULL, emf, record, NULL, NULL);
                DeleteEnhMetaFile(emf);
            }
}

/* `usp1289.exe 1376 N` (#1376): what a SCRIPT_CACHE keeps of the DC
 * state it was first used in. Case N (or every case in one process with
 * "all") takes one family's fonts (0: MS Sans Serif at no height, 1:
 * Arial at -16) and two states A and B, each one of STATES76: a mapping
 * on the first DC or a second one, and the font selected (the family's
 * own, another height, another face, the other family). One cache is
 * used at A, then at B, then at A again, then freed and a new one used
 * at B:
 *
 *   case N F A B
 *   a|b|back|f STATE shape HR G.. place HR ADV.. abc A B C new HR ADV..
 *       gabc HR A B C A B C cheight HR H props HR BLANK DEFAULT INVALID
 *       KASHIDA sto COLS.. ssa HR SIZE lw W.. out COLS..
 *       ("Ab cd" shaped and placed with the cache; "new": "Wmil" placed
 *        with it, glyphs it has not met; ScriptGetGlyphABCWidth of 'A's
 *        and 'W's glyph, ScriptCacheGetHeight, ScriptGetFontProperties;
 *        the device columns ScriptTextOut of "Ab cd" inks at the origin;
 *        ScriptStringAnalyse's size and logical widths of "Ab cd" and the
 *        columns of its ScriptStringOut, which takes no cache)
 */
typedef struct {
    const char *name;
    int dc, map, wx, wy, vx, vy;
    float world;
    int font;
} STATE76;

static const STATE76 STATES76[] = {
    {"text", 0, MM_TEXT, 0, 0, 0, 0, 0, 0},
    {"a15", 0, MM_ANISOTROPIC, 2, 2, 3, 3, 0, 0},
    {"d3", 0, MM_ANISOTROPIC, 3, 3, 2, 2, 0, 0},
    {"lom", 0, MM_LOMETRIC, 0, 0, 0, 0, 0, 0},
    {"w2", 0, MM_TEXT, 0, 0, 0, 0, 2, 0},
    {"dc2", 1, MM_TEXT, 0, 0, 0, 0, 0, 0},
    {"dc2a15", 1, MM_ANISOTROPIC, 2, 2, 3, 3, 0, 0},
    {"height", 0, MM_TEXT, 0, 0, 0, 0, 0, 1},
    {"face", 0, MM_TEXT, 0, 0, 0, 0, 0, 2},
    {"cross", 0, MM_TEXT, 0, 0, 0, 0, 0, 3},
};

/* (A, B) by index into STATES76. */
static const int PAIRS76[][2] = {
    {0, 1}, {0, 2}, {0, 3}, {0, 4}, {0, 5}, {0, 6}, {0, 7}, {0, 8}, {0, 9},
    {1, 0}, {2, 0}, {3, 0}, {4, 0}, {6, 0}, {7, 0}, {8, 0}, {9, 0},
    {1, 2}, {2, 1}, {1, 5},
};
#define NPAIRS76 ((int)(sizeof PAIRS76 / sizeof PAIRS76[0]))

static HDC dcs76[2];
static DWORD *bits76[2];
static HFONT fonts76[2][4];

static int enter76(const STATE76 *st, int f) {
    HDC dc = dcs76[st->dc];
    bits = bits76[st->dc];
    int saved = SaveDC(dc);
    SetMapMode(dc, st->map);
    if (st->map == MM_ANISOTROPIC) {
        SetWindowExtEx(dc, st->wx, st->wy, NULL);
        SetViewportExtEx(dc, st->vx, st->vy, NULL);
    }
    SetViewportOrgEx(dc, 400, 400, NULL);
    if (st->world != 0) {
        XFORM x = {st->world, 0, 0, st->world, 0, 0};
        SetGraphicsMode(dc, GM_ADVANCED);
        SetWorldTransform(dc, &x);
    }
    SelectObject(dc, fonts76[f][st->font]);
    return saved;
}

static void report76(const char *tag, const STATE76 *st, int f, SCRIPT_CACHE *sc) {
    int saved = enter76(st, f);
    HDC dc = dcs76[st->dc];
    const wchar_t *t = L"Ab cd";
    printf("%s %s shape", tag, st->name);
    SCRIPT_ITEM items[16];
    int count = 0, ng = 0, adv[64] = {0};
    WORD glyphs[64] = {0}, clusters[64];
    SCRIPT_VISATTR va[64];
    GOFFSET off[64];
    ABC abc = {0};
    ScriptItemize(t, 5, 16, NULL, NULL, items, &count);
    SCRIPT_ANALYSIS a = items[0].a;
    HRESULT hr = ScriptShape(dc, sc, t, 5, 64, &a, glyphs, clusters, va, &ng);
    printf(" %08lx", (unsigned long)hr);
    for (int i = 0; i < ng; i++)
        printf(" %u", glyphs[i]);
    hr = ScriptPlace(dc, sc, glyphs, ng, va, &a, adv, off, &abc);
    printf(" place %08lx", (unsigned long)hr);
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    printf(" abc %d %u %d", abc.abcA, abc.abcB, abc.abcC);

    int nadv[64] = {0}, nng = 0;
    ABC nabc;
    WORD nglyphs[64] = {0};
    {
        const wchar_t *w = L"Wmil";
        SCRIPT_ITEM it[8];
        int c = 0;
        ScriptItemize(w, 4, 8, NULL, NULL, it, &c);
        SCRIPT_ANALYSIS na = it[0].a;
        WORD ncl[8];
        SCRIPT_VISATTR nva[8];
        GOFFSET noff[8];
        hr = ScriptShape(dc, sc, w, 4, 64, &na, nglyphs, ncl, nva, &nng);
        if (hr == S_OK)
            hr = ScriptPlace(dc, sc, nglyphs, nng, nva, &na, nadv, noff, &nabc);
        printf(" new %08lx", (unsigned long)hr);
        for (int i = 0; i < nng; i++)
            printf(" %d", nadv[i]);
    }
    WORD which[2] = {glyphs[0], nglyphs[0]};
    printf(" gabc");
    for (int i = 0; i < 2; i++) {
        ABC g = {0};
        hr = ScriptGetGlyphABCWidth(dc, sc, which[i], &g);
        if (i == 0)
            printf(" %08lx", (unsigned long)hr);
        printf(" %d %u %d", g.abcA, g.abcB, g.abcC);
    }
    long h = -1;
    hr = ScriptCacheGetHeight(dc, sc, &h);
    printf(" cheight %08lx %ld", (unsigned long)hr, h);
    SCRIPT_FONTPROPERTIES fp = {0};
    fp.cBytes = sizeof fp;
    hr = ScriptGetFontProperties(dc, sc, &fp);
    printf(" props %08lx %u %u %u %u", (unsigned long)hr, fp.wgBlank, fp.wgDefault, fp.wgInvalid, fp.wgKashida);

    clear();
    hr = ScriptTextOut(dc, sc, 0, 0, 0, NULL, &a, NULL, 0, glyphs, ng, adv, NULL, off);
    printf(" sto");
    if (hr == S_OK)
        cols(-1, 0, DW - 1);
    else
        printf(" failed %08lx", (unsigned long)hr);

    SCRIPT_STRING_ANALYSIS ssa = NULL;
    hr = ScriptStringAnalyse(dc, t, 5, 5 * 3 / 2 + 16, -1, SSA_GLYPHS, 0, NULL, NULL, NULL, NULL, NULL, &ssa);
    printf(" ssa %08lx", (unsigned long)hr);
    if (hr == S_OK) {
        const SIZE *ps = ScriptString_pSize(ssa);
        int lw[8] = {0};
        ScriptStringGetLogicalWidths(ssa, lw);
        printf(" %ld lw", ps ? ps->cx : -1);
        for (int i = 0; i < 5; i++)
            printf(" %d", lw[i]);
        clear();
        ScriptStringOut(ssa, 0, 0, 0, NULL, 0, 0, FALSE);
        printf(" out");
        cols(-1, 0, DW - 1);
        ScriptStringFree(&ssa);
    }
    printf("\n");
    RestoreDC(dc, saved);
}

static void case76(int n) {
    int f = n / NPAIRS76;
    const STATE76 *A = &STATES76[PAIRS76[n % NPAIRS76][0]], *B = &STATES76[PAIRS76[n % NPAIRS76][1]];
    printf("case %d %d %s %s\n", n, f, A->name, B->name);
    SCRIPT_CACHE sc = NULL;
    report76("a", A, f, &sc);
    report76("b", B, f, &sc);
    report76("back", A, f, &sc);
    ScriptFreeCache(&sc);
    report76("f", B, f, &sc);
    ScriptFreeCache(&sc);
}

/* `usp1289.exe 1376 x`: SetTextCharacterExtra and no DC.
 *
 *   x F TAG HR ADV..
 *       (ScriptShape and ScriptPlace of "Ab cd" on the first DC in
 *        MM_TEXT with the family's font. e0, e3: a fresh cache with a
 *        character extra of 0 and 3; e0then3, e3then0: that cache again
 *        with the other extra; plain: a fresh cache, extra 0; null: that
 *        cache once the DC is window 2 viewport 3, with no DC; dc: with
 *        the DC; cheight: ScriptCacheGetHeight with no DC)
 */
static void xline76(const char *tag, int f, HDC dc, SCRIPT_CACHE *sc) {
    int adv[64] = {0}, ng = 0;
    ABC abc;
    HRESULT hr;
    place_text(dc, sc, L"Ab cd", 5, adv, &abc, &ng, &hr);
    printf("x %d %s %08lx", f, tag, (unsigned long)hr);
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    printf("\n");
}

static void extra76(int f) {
    HDC dc = dcs76[0];
    int saved = SaveDC(dc);
    SelectObject(dc, fonts76[f][0]);
    SCRIPT_CACHE sc = NULL;
    SetTextCharacterExtra(dc, 0);
    xline76("e0", f, dc, &sc);
    SetTextCharacterExtra(dc, 3);
    xline76("e0then3", f, dc, &sc);
    ScriptFreeCache(&sc);
    xline76("e3", f, dc, &sc);
    SetTextCharacterExtra(dc, 0);
    xline76("e3then0", f, dc, &sc);
    ScriptFreeCache(&sc);
    xline76("plain", f, dc, &sc);
    SetMapMode(dc, MM_ANISOTROPIC);
    SetWindowExtEx(dc, 2, 2, NULL);
    SetViewportExtEx(dc, 3, 3, NULL);
    xline76("null", f, NULL, &sc);
    xline76("dc", f, dc, &sc);
    long h = -1;
    HRESULT hr = ScriptCacheGetHeight(NULL, &sc, &h);
    printf("x %d cheight %08lx %ld\n", f, (unsigned long)hr, h);
    ScriptFreeCache(&sc);
    RestoreDC(dc, saved);
}

static void round76(HDC first, HDC screen, const char *which) {
    static const wchar_t *faces[2][4] = {
        {L"MS Sans Serif", L"MS Sans Serif", L"Courier", L"Arial"},
        {L"Arial", L"Arial", L"Times New Roman", L"MS Sans Serif"},
    };
    static const int heights[2][4] = {{0, -24, 0, -16}, {-16, -24, -16, 0}};
    dcs76[0] = first;
    bits76[0] = bits;
    HDC dc2 = CreateCompatibleDC(screen);
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = DW;
    bi.bmiHeader.biHeight = -DH;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    SelectObject(dc2, CreateDIBSection(dc2, &bi, DIB_RGB_COLORS, (void **)&bits76[1], NULL, 0));
    SetBkMode(dc2, TRANSPARENT);
    SetTextColor(dc2, RGB(0, 0, 0));
    dcs76[1] = dc2;
    for (int f = 0; f < 2; f++)
        for (int k = 0; k < 4; k++)
            fonts76[f][k] = make(faces[f][k], heights[f][k]);
    if (strcmp(which, "x") == 0) {
        extra76(0);
        extra76(1);
    } else if (strcmp(which, "all") == 0) {
        for (int n = 0; n < 2 * NPAIRS76; n++)
            case76(n);
    } else {
        int n = atoi(which);
        if (n >= 0 && n < 2 * NPAIRS76)
            case76(n);
    }
}

/* `usp1289.exe 1398 N`: ScriptPlace's run ABC of a TrueType font (#1398),
 * one case (face, height, mapping) per process.
 *
 *   case N FACE ITALIC HEIGHT MODE
 *   s NAME lo L ITEM K rtl R script S glyphs G.. adv A.. off DU,DV..
 *       abc A B C gabc A,B,C.. gabci A,B,C.. place HR
 *   c NAME CODE A,B,C Af,Bf,Cf (per character: GetCharABCWidthsW and
 *       GetCharABCWidthsFloatW, logical units)
 *   ssa NAME HR SIZE lw W..
 *       (ScriptItemize's items of the string, SCRIPT_ANALYSIS's
 *        fLogicalOrder set to L, shaped and placed each with a fresh
 *        cache: the glyphs, advances,
 *        offsets, ScriptPlace's ABC, each glyph's ScriptGetGlyphABCWidth
 *        and GetCharABCWidthsI; ScriptStringAnalyse(SSA_GLYPHS)'s
 *        ScriptString_pSize and logical widths)
 */
typedef struct {
    const char *name;
    const wchar_t *text;
} STR98;

static const STR98 STRS98[] = {
    {"abcd", L"Ab cd"}, {"f", L"f"}, {"fj", L"fj"}, {"jf", L"jf"}, {"Tj", L"Tj"},
    {"sas", L" a "}, {"A", L"A"}, {"Wdot", L"W."}, {"slashes", L"/\\"},
    {"spaced", L"  Ab  "}, {"j", L"j"}, {"T", L"T"}, {"fff", L"fff"},
    {"hebrew", L"\x05e9\x05dc\x05d5\x05dd"}, {"hebj", L"\x05d3\x05da"},
    {"mark", L"e\x0301"}, {"markmid", L"Ta\x0301f"}, {"Vy", L"Vyf"},
};

static void round98(HDC dc, int n) {
    static const wchar_t *faces[] = {L"Arial", L"Times New Roman"};
    static const int heights[] = {-11, -16, -32};
    static const STATE76 modes[] = {
        {"text", 0, MM_TEXT, 0, 0, 0, 0, 0, 0},
        {"a15", 0, MM_ANISOTROPIC, 2, 2, 3, 3, 0, 0},
        {"d3", 0, MM_ANISOTROPIC, 3, 3, 2, 2, 0, 0},
        {"w2", 0, MM_TEXT, 0, 0, 0, 0, 2, 0},
    };
    if (n < 0 || n >= 2 * 2 * 3 * 4)
        return;
    int m = n % 4, h = n / 4 % 3, it = n / 12 % 2, f = n / 24;
    const STATE76 *st = &modes[m];
    LOGFONTW lf = {0};
    lf.lfHeight = heights[h];
    lf.lfWeight = 400;
    lf.lfItalic = (BYTE)it;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, faces[f]);
    HFONT font = CreateFontIndirectW(&lf);
    printf("case %d \"%ls\" %d %d %s\n", n, faces[f], it, heights[h], st->name);
    SetMapMode(dc, st->map);
    if (st->map == MM_ANISOTROPIC) {
        SetWindowExtEx(dc, st->wx, st->wy, NULL);
        SetViewportExtEx(dc, st->vx, st->vy, NULL);
    }
    SetViewportOrgEx(dc, 400, 400, NULL);
    if (st->world != 0) {
        XFORM x = {st->world, 0, 0, st->world, 0, 0};
        SetGraphicsMode(dc, GM_ADVANCED);
        SetWorldTransform(dc, &x);
    }
    SelectObject(dc, font);
    for (int s = 0; s < (int)(sizeof STRS98 / sizeof STRS98[0]); s++) {
        const wchar_t *t = STRS98[s].text;
        int len = (int)wcslen(t);
        for (int lo = 0; lo < 2; lo++) {
            SCRIPT_ITEM items[16];
            int count = 0;
            ScriptItemize(t, len, 16, NULL, NULL, items, &count);
            for (int k = 0; k < count; k++) {
                SCRIPT_CACHE sc = NULL;
                SCRIPT_ANALYSIS a = items[k].a;
                a.fLogicalOrder = lo;
                int at = items[k].iCharPos, cn = items[k + 1].iCharPos - at, ng = 0;
                WORD glyphs[64] = {0}, clusters[64];
                SCRIPT_VISATTR va[64];
                GOFFSET off[64] = {0};
                int adv[64] = {0};
                ABC abc = {0};
                HRESULT hr = ScriptShape(dc, &sc, t + at, cn, 64, &a, glyphs, clusters, va, &ng);
                if (hr == S_OK)
                    hr = ScriptPlace(dc, &sc, glyphs, ng, va, &a, adv, off, &abc);
                printf("s %s lo %d item %d rtl %d script %d glyphs", STRS98[s].name, lo, k, a.fRTL, a.eScript);
                for (int i = 0; i < ng; i++)
                    printf(" %u", glyphs[i]);
                printf(" adv");
                for (int i = 0; i < ng; i++)
                    printf(" %d", adv[i]);
                printf(" off");
                for (int i = 0; i < ng; i++)
                    printf(" %d,%d", off[i].du, off[i].dv);
                printf(" abc %d %u %d gabc", abc.abcA, abc.abcB, abc.abcC);
                for (int i = 0; i < ng; i++) {
                    ABC g = {0};
                    ScriptGetGlyphABCWidth(dc, &sc, glyphs[i], &g);
                    printf(" %d,%u,%d", g.abcA, g.abcB, g.abcC);
                }
                printf(" gabci");
                for (int i = 0; i < ng; i++) {
                    ABC g = {0};
                    GetCharABCWidthsI(dc, glyphs[i], 1, NULL, &g);
                    printf(" %d,%u,%d", g.abcA, g.abcB, g.abcC);
                }
                printf(" place %08lx\n", (unsigned long)hr);
                ScriptFreeCache(&sc);
            }
        }
        for (int i = 0; i < len; i++) {
            ABC g = {0};
            ABCFLOAT gf = {0};
            GetCharABCWidthsW(dc, t[i], t[i], &g);
            GetCharABCWidthsFloatW(dc, t[i], t[i], &gf);
            printf("c %s %04x %d,%u,%d %.4f,%.4f,%.4f\n", STRS98[s].name, t[i], g.abcA, g.abcB, g.abcC, gf.abcfA, gf.abcfB, gf.abcfC);
        }
        SCRIPT_STRING_ANALYSIS ssa = NULL;
        HRESULT hr = ScriptStringAnalyse(dc, t, len, len * 3 / 2 + 16, -1, SSA_GLYPHS, 0, NULL, NULL, NULL, NULL, NULL, &ssa);
        printf("ssa %s %08lx", STRS98[s].name, (unsigned long)hr);
        if (hr == S_OK) {
            const SIZE *ps = ScriptString_pSize(ssa);
            int lw[64] = {0};
            ScriptStringGetLogicalWidths(ssa, lw);
            printf(" %ld lw", ps ? ps->cx : -1);
            for (int i = 0; i < len; i++)
                printf(" %d", lw[i]);
            ScriptStringFree(&ssa);
        }
        printf("\n");
    }
}

/* `usp1289.exe 1397` (#1397): a raster face's SCRIPT_FONTPROPERTIES
 * beside its TEXTMETRIC, for each face at each height:
 *   fp "FACE" h HEIGHT face "GOT" tm first LAST DEFAULT BREAK charset CS
 *      height H hr HR cb CB blank B def D inv I kash K kw W
 *      cmap hr HR def G hr HR brk G
 */
static void round97(HDC dc) {
    static const wchar_t *faces[] = {L"System", L"MS Sans Serif", L"MS Serif", L"Courier", L"Fixedsys", L"Terminal", L"Small Fonts"};
    static const int heights[] = {0, -8, -10, -11, -13, -16, -19, -24, -32};
    for (int f = 0; f < 7; f++)
        for (int k = 0; k < 9; k++) {
            HFONT font = make(faces[f], heights[k]);
            HGDIOBJ old = SelectObject(dc, font);
            wchar_t got[64] = {0};
            GetTextFaceW(dc, 64, got);
            TEXTMETRICW tm;
            GetTextMetricsW(dc, &tm);
            printf("fp \"%ls\" h %d face \"%ls\" tm first %u %u %u %u charset %u height %ld\n", faces[f], heights[k], got,
                   (unsigned)tm.tmFirstChar, (unsigned)tm.tmLastChar, (unsigned)tm.tmDefaultChar, (unsigned)tm.tmBreakChar,
                   (unsigned)tm.tmCharSet, (long)tm.tmHeight);
            SCRIPT_CACHE sc = NULL;
            SCRIPT_FONTPROPERTIES fp;
            memset(&fp, 0, sizeof fp);
            fp.cBytes = sizeof fp;
            HRESULT hr = ScriptGetFontProperties(dc, &sc, &fp);
            printf("  props hr %08lx cb %d blank %u def %u inv %u kash %u kw %d\n", (unsigned long)hr, fp.cBytes,
                   (unsigned)fp.wgBlank, (unsigned)fp.wgDefault, (unsigned)fp.wgInvalid, (unsigned)fp.wgKashida,
                   fp.iKashidaWidth);
            WCHAR ch[2] = {tm.tmDefaultChar, tm.tmBreakChar};
            WORD g[2] = {0xEEEE, 0xEEEE};
            HRESULT h1 = ScriptGetCMap(dc, &sc, ch, 1, 0, &g[0]);
            HRESULT h2 = ScriptGetCMap(dc, &sc, ch + 1, 1, 0, &g[1]);
            printf("  cmap def hr %08lx %u brk hr %08lx %u\n", (unsigned long)h1, (unsigned)g[0], (unsigned long)h2, (unsigned)g[1]);
            ScriptFreeCache(&sc);
            SelectObject(dc, old);
            DeleteObject(font);
        }
}

/* `usp1289.exe 1413 N`: where ScriptGetGlyphABCWidth's ABC of a
 * TrueType glyph comes from (#1413), one case (face, italic, height,
 * mapping) per process: Arial and Times New Roman, regular and italic,
 * at 14 heights, in MM_TEXT, window 2 viewport 3, window 3 viewport 2
 * and a world transform of 2.
 *
 *   case N FACE ITALIC HEIGHT MODE tm H A D
 *   g CODE GLYPH gabc A,B,C gi A,B,C gfi Af,Bf,Cf cw W
 *     ggo X,BX,INC ggou X,BX,INC ggob X,BX,INC
 *     place ADV A,B,C q Q:A,B,C/A,B,C ..
 *       (per character of SET98 its glyph: ScriptGetGlyphABCWidth with a
 *        fresh cache; GetCharABCWidthsI; the character's
 *        GetCharABCWidthsFloatW;
 *        GetCharWidthI; GetGlyphOutlineW's GGO_METRICS (hinted),
 *        GGO_METRICS|GGO_UNHINTED and GGO_BITMAP's gmptGlyphOrigin.x,
 *        gmBlackBoxX and gmCellIncX, all by glyph index; ScriptPlace of
 *        the glyph alone: its advance and ABC; then for each lfQuality Q
 *        of 1 to 5 a font made with it: ScriptGetGlyphABCWidth with a
 *        fresh cache / GetCharABCWidthsI)
 */
static const wchar_t SET13[] = L"AbcdefjTVWy./\\ ilmorstx0\x05e9\x05dc\x05d5\x05dd\x05d3\x05da";

static void round13(HDC dc, int n) {
    static const wchar_t *faces[] = {L"Arial", L"Times New Roman"};
    static const int heights[] = {-8, -9, -10, -11, -12, -13, -14, -16, -18, -20, -24, -28, -32, -40};
    enum { NH = sizeof heights / sizeof heights[0] };
    static const STATE76 modes[] = {
        {"text", 0, MM_TEXT, 0, 0, 0, 0, 0, 0},
        {"a15", 0, MM_ANISOTROPIC, 2, 2, 3, 3, 0, 0},
        {"d3", 0, MM_ANISOTROPIC, 3, 3, 2, 2, 0, 0},
        {"w2", 0, MM_TEXT, 0, 0, 0, 0, 2, 0},
    };
    if (n < 0 || n >= 2 * 2 * NH * 4)
        return;
    int m = n % 4, h = n / 4 % NH, it = n / (4 * NH) % 2, f = n / (8 * NH);
    const STATE76 *st = &modes[m];
    LOGFONTW lf = {0};
    lf.lfHeight = heights[h];
    lf.lfWeight = 400;
    lf.lfItalic = (BYTE)it;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, faces[f]);
    HFONT font = CreateFontIndirectW(&lf);
    HFONT q[6];
    for (int k = 1; k <= 5; k++) {
        LOGFONTW lq = lf;
        lq.lfQuality = (BYTE)k;
        q[k] = CreateFontIndirectW(&lq);
    }
    SetMapMode(dc, st->map);
    if (st->map == MM_ANISOTROPIC) {
        SetWindowExtEx(dc, st->wx, st->wy, NULL);
        SetViewportExtEx(dc, st->vx, st->vy, NULL);
    }
    SetViewportOrgEx(dc, 400, 400, NULL);
    if (st->world != 0) {
        XFORM x = {st->world, 0, 0, st->world, 0, 0};
        SetGraphicsMode(dc, GM_ADVANCED);
        SetWorldTransform(dc, &x);
    }
    SelectObject(dc, font);
    TEXTMETRICW tm = {0};
    GetTextMetricsW(dc, &tm);
    printf("case %d \"%ls\" %d %d %s tm %ld %ld %ld\n", n, faces[f], it, heights[h], st->name, tm.tmHeight, tm.tmAscent, tm.tmDescent);
    static const MAT2 ident = {{0, 1}, {0, 0}, {0, 0}, {0, 1}};
    static BYTE buf[1 << 16];
    int len = (int)wcslen(SET13);
    for (int i = 0; i < len; i++) {
        SelectObject(dc, font);
        WORD g = 0;
        GetGlyphIndicesW(dc, &SET13[i], 1, &g, 0);
        SCRIPT_CACHE sc = NULL;
        ABC a = {0}, gi = {0};
        ABCFLOAT gf = {0};
        INT cw = 0;
        ScriptGetGlyphABCWidth(dc, &sc, g, &a);
        ScriptFreeCache(&sc);
        GetCharABCWidthsI(dc, g, 1, NULL, &gi);
        GetCharABCWidthsFloatW(dc, SET13[i], SET13[i], &gf);
        GetCharWidthI(dc, g, 1, NULL, &cw);
        printf("g %04x %u gabc %d,%u,%d gi %d,%u,%d gfi %.4f,%.4f,%.4f cw %d", SET13[i], g, a.abcA, a.abcB, a.abcC, gi.abcA, gi.abcB, gi.abcC, gf.abcfA, gf.abcfB, gf.abcfC, cw);
        static const UINT fmts[] = {GGO_METRICS, GGO_METRICS | GGO_UNHINTED, GGO_BITMAP};
        static const char *fn[] = {"ggo", "ggou", "ggob"};
        for (int k = 0; k < 3; k++) {
            GLYPHMETRICS gm = {0};
            DWORD r = GetGlyphOutlineW(dc, g, fmts[k] | GGO_GLYPH_INDEX, &gm, fmts[k] == GGO_BITMAP ? sizeof buf : 0, fmts[k] == GGO_BITMAP ? buf : NULL, &ident);
            if (r == GDI_ERROR)
                printf(" %s err", fn[k]);
            else
                printf(" %s %ld,%u,%d", fn[k], gm.gmptGlyphOrigin.x, gm.gmBlackBoxX, gm.gmCellIncX);
        }
        SCRIPT_ANALYSIS sa = {0};
        SCRIPT_VISATTR va = {0};
        GOFFSET off = {0};
        int adv = 0;
        ABC pa = {0};
        va.uJustification = SCRIPT_JUSTIFY_CHARACTER;
        HRESULT hr = ScriptPlace(dc, &sc, &g, 1, &va, &sa, &adv, &off, &pa);
        ScriptFreeCache(&sc);
        printf(" place %d %d,%u,%d q", hr == S_OK ? adv : -1, pa.abcA, pa.abcB, pa.abcC);
        for (int k = 1; k <= 5; k++) {
            SelectObject(dc, q[k]);
            ABC qa = {0}, qi = {0};
            ScriptGetGlyphABCWidth(dc, &sc, g, &qa);
            ScriptFreeCache(&sc);
            GetCharABCWidthsI(dc, g, 1, NULL, &qi);
            printf(" %d:%d,%u,%d/%d,%u,%d", k, qa.abcA, qa.abcB, qa.abcC, qi.abcA, qi.abcB, qi.abcC);
        }
        printf("\n");
    }
}

/* `usp1289.exe 1393 N [ORG]` (#1393): where ScriptStringOut puts each
 * item of a line of several on a scaled DC, case N (0 to 64: thirteen
 * modes by five strings, MS Sans Serif at no height) in a process of its
 * own, the viewport origin at device x ORG (400 when not given).
 *
 *   case N MODE s NAME org ORG
 *   STEP items P.. lw W.. cpx X.. out COLS.. x1 COLS.. x2 COLS..
 *   t STEP x X y Y opts O align A cp CX CY n N dx D.. after CX CY
 *       first U [rect L T R B]
 *       (STEP "fresh": the first Uniscribe call of the process, at the
 *        scale; "text": then the same in MM_TEXT; "again": then at the
 *        scale again. ScriptItemize's items as their first characters,
 *        ScriptStringGetLogicalWidths, ScriptStringCPtoX's leading edge
 *        of each character, and ScriptStringOut's inked device columns
 *        (less 400) at x 0, 1 and 2. Each "t": a call of win32u's
 *        NtGdiExtTextOutW made inside the ScriptStringOut at x 0, with
 *        its reference point, options, the DC's text alignment and
 *        current position before and after, its lpDx, its first
 *        character and its rectangle.)
 */
typedef BOOL (WINAPI *NTETO)(HDC, INT, INT, UINT, LPRECT, LPWSTR, INT, LPINT, DWORD);
static BYTE *eto93;
static BYTE saved93[12], patch93[12];
static const char *step93;
static int logging93;

static void poke93(const BYTE *bytes) {
    DWORD old;
    VirtualProtect(eto93, 12, PAGE_EXECUTE_READWRITE, &old);
    memcpy(eto93, bytes, 12);
    VirtualProtect(eto93, 12, old, &old);
    FlushInstructionCache(GetCurrentProcess(), eto93, 12);
}

static BOOL WINAPI hook93(HDC dc, INT x, INT y, UINT opts, LPRECT rc, LPWSTR s, INT n, LPINT dx, DWORD cp) {
    POINT before = {0}, after = {0};
    GetCurrentPositionEx(dc, &before);
    UINT align = GetTextAlign(dc);
    poke93(saved93);
    BOOL r = ((NTETO)eto93)(dc, x, y, opts, rc, s, n, dx, cp);
    poke93(patch93);
    if (logging93) {
        GetCurrentPositionEx(dc, &after);
        printf("t %s x %d y %d opts %x align %x cp %ld %ld n %d dx", step93, x, y, opts, align, before.x, before.y, n);
        int count = (opts & ETO_PDY) ? n * 2 : n;
        for (int i = 0; dx && i < count; i++)
            printf(" %d", dx[i]);
        printf(" after %ld %ld first %04x", after.x, after.y, (n > 0 && s) ? s[0] : 0);
        if (rc)
            printf(" rect %ld %ld %ld %ld", rc->left, rc->top, rc->right, rc->bottom);
        printf("\n");
    }
    return r;
}

static void hook_on93(void) {
    HMODULE w = LoadLibraryW(L"win32u.dll");
    eto93 = w ? (BYTE *)GetProcAddress(w, "NtGdiExtTextOutW") : NULL;
    if (!eto93) {
        printf("no NtGdiExtTextOutW\n");
        return;
    }
    memcpy(saved93, eto93, 12);
    /* mov rax, hook93; jmp rax */
    patch93[0] = 0x48;
    patch93[1] = 0xB8;
    UINT64 to = (UINT64)(ULONG_PTR)hook93;
    memcpy(patch93 + 2, &to, 8);
    patch93[10] = 0xFF;
    patch93[11] = 0xE0;
    poke93(patch93);
}

static void step_93(HDC dc, const char *step, const wchar_t *t) {
    int n = (int)wcslen(t);
    SCRIPT_ITEM items[64];
    int count = 0;
    ScriptItemize(t, n, 63, NULL, NULL, items, &count);
    printf("%s items", step);
    for (int k = 0; k < count; k++)
        printf(" %d", items[k].iCharPos);
    SCRIPT_STRING_ANALYSIS ssa = NULL;
    if (ScriptStringAnalyse(dc, t, n, n * 3 / 2 + 16, -1, SSA_GLYPHS, 0, NULL, NULL, NULL, NULL, NULL, &ssa) != S_OK) {
        printf(" failed\n");
        return;
    }
    int lw[64] = {0};
    ScriptStringGetLogicalWidths(ssa, lw);
    printf(" lw");
    for (int i = 0; i < n; i++)
        printf(" %d", lw[i]);
    printf(" cpx");
    for (int i = 0; i < n; i++) {
        int x = 0;
        ScriptStringCPtoX(ssa, i, FALSE, &x);
        printf(" %d", x);
    }
    const char *names[] = {" out", " x1", " x2"};
    for (int x = 0; x < 3; x++) {
        clear();
        ScriptStringOut(ssa, x, 0, 0, NULL, 0, 0, FALSE);
        printf("%s", names[x]);
        cols(-1, 0, DW - 1);
    }
    printf("\n");
    clear();
    step93 = step;
    logging93 = 1;
    ScriptStringOut(ssa, 0, 0, 0, NULL, 0, 0, FALSE);
    logging93 = 0;
    ScriptStringFree(&ssa);
}

static void round93(HDC dc, int n, int org) {
    static const MODE modes[] = {
        {"a15", MM_ANISOTROPIC, 2, 2, 3, 3, {0}},
        {"a43", MM_ANISOTROPIC, 3, 3, 4, 4, {0}},
        {"a54", MM_ANISOTROPIC, 4, 4, 5, 5, {0}},
        {"a74", MM_ANISOTROPIC, 4, 4, 7, 7, {0}},
        {"a52", MM_ANISOTROPIC, 2, 2, 5, 5, {0}},
        {"d3", MM_ANISOTROPIC, 3, 3, 2, 2, {0}},
        {"d52", MM_ANISOTROPIC, 5, 5, 2, 2, {0}},
        {"d54", MM_ANISOTROPIC, 5, 5, 4, 4, {0}},
        {"d74", MM_ANISOTROPIC, 7, 7, 4, 4, {0}},
        {"d53", MM_ANISOTROPIC, 5, 5, 3, 3, {0}},
        {"d31", MM_ANISOTROPIC, 3, 3, 1, 1, {0}},
        {"x15y2", MM_ANISOTROPIC, 2, 1, 3, 2, {0}},
        {"x7y5", MM_ANISOTROPIC, 4, 4, 7, 5, {0}},
    };
    static const STR strs[] = {
        {"hello", L"Hello, World"},
        {"narrow", L"il.Wmi|1"},
        {"commas", L"l,l,l,l,l,l,l,l,l,l,l,l,"},
        {"pairs", L"ll,ll,ll,ll,ll,ll,ll,ll,"},
        {"bars", L"A|A|A|A|A|A|A|A|A|A|"},
    };
    if (n < 0 || n >= 13 * 5)
        return;
    const MODE *mode = &modes[n / 5];
    const STR *s = &strs[n % 5];
    printf("case %d %s s %s org %d\n", n, mode->name, s->name, org);
    hook_on93();
    SelectObject(dc, make(FACES[0], 0));
    for (int k = 0; k < 3; k++) {
        int saved = SaveDC(dc);
        if (k != 1) {
            SetMapMode(dc, mode->map);
            SetWindowExtEx(dc, mode->wx, mode->wy, NULL);
            SetViewportExtEx(dc, mode->vx, mode->vy, NULL);
        }
        SetViewportOrgEx(dc, org, 400, NULL);
        step_93(dc, k == 0 ? "fresh" : k == 1 ? "text" : "again", s->text);
        RestoreDC(dc, saved);
    }
}

/* `usp1289.exe 1393b` (#1393): where TA_UPDATECP leaves the current
 * position after ExtTextOutW of one character with lpDx N on a scaled
 * DC (what ScriptStringOut asks GDI before it places its items).
 *
 *   g MODE start S opts O cp C1 .. C200
 *       (MS Sans Serif at no height; MoveToEx to logical S, then
 *        ExtTextOutW(TA_UPDATECP) of a space with options O, an empty
 *        clipping rectangle when O has ETO_CLIPPED, lpDx N for N 1 to
 *        200; each current position x after)
 */
static void round93b(HDC dc) {
    static const MODE modes[] = {
        {"a15", MM_ANISOTROPIC, 2, 2, 3, 3, {0}},
        {"a43", MM_ANISOTROPIC, 3, 3, 4, 4, {0}},
        {"a54", MM_ANISOTROPIC, 4, 4, 5, 5, {0}},
        {"a74", MM_ANISOTROPIC, 4, 4, 7, 7, {0}},
        {"a52", MM_ANISOTROPIC, 2, 2, 5, 5, {0}},
        {"a2", MM_ANISOTROPIC, 1, 1, 2, 2, {0}},
        {"d3", MM_ANISOTROPIC, 3, 3, 2, 2, {0}},
        {"d52", MM_ANISOTROPIC, 5, 5, 2, 2, {0}},
        {"d54", MM_ANISOTROPIC, 5, 5, 4, 4, {0}},
        {"d74", MM_ANISOTROPIC, 7, 7, 4, 4, {0}},
        {"d53", MM_ANISOTROPIC, 5, 5, 3, 3, {0}},
        {"d31", MM_ANISOTROPIC, 3, 3, 1, 1, {0}},
        {"d2", MM_ANISOTROPIC, 2, 2, 1, 1, {0}},
    };
    static const int starts[] = {0, 1, 7, -5};
    static const UINT options[] = {0, ETO_CLIPPED | ETO_IGNORELANGUAGE};
    SelectObject(dc, make(FACES[0], 0));
    for (int m = 0; m < (int)(sizeof modes / sizeof modes[0]); m++)
        for (int s = 0; s < 4; s++)
            for (int o = 0; o < 2; o++) {
                const MODE *mode = &modes[m];
                int saved = SaveDC(dc);
                SetMapMode(dc, mode->map);
                SetWindowExtEx(dc, mode->wx, mode->wy, NULL);
                SetViewportExtEx(dc, mode->vx, mode->vy, NULL);
                SetViewportOrgEx(dc, 400, 400, NULL);
                SetTextAlign(dc, TA_UPDATECP);
                printf("g %s start %d opts %x cp", mode->name, starts[s], options[o]);
                for (int n = 1; n <= 200; n++) {
                    RECT empty = {0, 0, 0, 0};
                    POINT p;
                    INT dx = n;
                    MoveToEx(dc, starts[s], 0, NULL);
                    ExtTextOutW(dc, 0, 0, options[o], options[o] & ETO_CLIPPED ? &empty : NULL, L" ", 1, &dx);
                    GetCurrentPositionEx(dc, &p);
                    printf(" %ld", p.x);
                }
                printf("\n");
                RestoreDC(dc, saved);
            }
}

/* `usp1289.exe 1393c` (#1393): 1393b's current position with other
 * viewport and window origins.
 *
 *   o MODE vorg V worg W cp C-20 .. C80
 *       (the viewport origin V, the window origin W; from logical 0,
 *        lpDx N for N -20 to 80 (a negative one too), each position x
 *        after)
 */
static void round93c(HDC dc) {
    static const MODE modes[] = {
        {"a15", MM_ANISOTROPIC, 2, 2, 3, 3, {0}},
        {"a43", MM_ANISOTROPIC, 3, 3, 4, 4, {0}},
        {"a54", MM_ANISOTROPIC, 4, 4, 5, 5, {0}},
        {"a74", MM_ANISOTROPIC, 4, 4, 7, 7, {0}},
        {"d3", MM_ANISOTROPIC, 3, 3, 2, 2, {0}},
        {"d54", MM_ANISOTROPIC, 5, 5, 4, 4, {0}},
        {"d74", MM_ANISOTROPIC, 7, 7, 4, 4, {0}},
        {"d53", MM_ANISOTROPIC, 5, 5, 3, 3, {0}},
        {"d52", MM_ANISOTROPIC, 5, 5, 2, 2, {0}},
        {"a73", MM_ANISOTROPIC, 3, 3, 7, 7, {0}},
        {"d97", MM_ANISOTROPIC, 9, 9, 7, 7, {0}},
        {"a1310", MM_ANISOTROPIC, 10, 10, 13, 13, {0}},
    };
    static const int vorgs[] = {0, 20, 400, 401, 7, -3, 1000};
    static const int worgs[] = {0, 5, -2};
    SelectObject(dc, make(FACES[0], 0));
    for (int m = 0; m < (int)(sizeof modes / sizeof modes[0]); m++)
        for (int vo = 0; vo < 7; vo++)
            for (int wo = 0; wo < 3; wo++) {
                const MODE *mode = &modes[m];
                int saved = SaveDC(dc);
                SetMapMode(dc, mode->map);
                SetWindowExtEx(dc, mode->wx, mode->wy, NULL);
                SetViewportExtEx(dc, mode->vx, mode->vy, NULL);
                SetViewportOrgEx(dc, vorgs[vo], 400, NULL);
                SetWindowOrgEx(dc, worgs[wo], 0, NULL);
                SetTextAlign(dc, TA_UPDATECP);
                printf("o %s vorg %d worg %d cp", mode->name, vorgs[vo], worgs[wo]);
                for (int n = -20; n <= 80; n++) {
                    POINT p;
                    INT dx = n;
                    MoveToEx(dc, 0, 0, NULL);
                    ExtTextOutW(dc, 0, 0, 0, NULL, L" ", 1, &dx);
                    GetCurrentPositionEx(dc, &p);
                    printf(" %ld", p.x);
                }
                printf("\n");
                RestoreDC(dc, saved);
            }
}

/* `usp1289.exe 1423` (#1423): the glyph a raster face gives a character
 * it lacks, in ScriptShape beside ScriptGetCMap, for each face at each
 * height and U+0041, U+2022 and U+4E00:
 *   fp "FACE" h HEIGHT face "GOT" tm first F L DEFAULT BREAK charset CS height H
 *     props hr HR def D
 *     ch CODE cmap hr HR G shape hr HR n N g G.. fNoGlyphIndex F
 *       (ScriptItemize's first item of the character, shaped with a
 *        fresh cache; ScriptGetCMap of it)
 */
static void round23(HDC dc) {
    static const wchar_t *faces[] = {L"Helv", L"Tms Rmn", L"Courier", L"Small Fonts", L"System", L"Fixedsys", L"Terminal", L"MS Sans Serif", L"MS Serif"};
    static const int heights[] = {0, -8, -12, -18};
    static const wchar_t chars[] = {0x41, 0x2022, 0x4E00};
    for (int f = 0; f < 9; f++)
        for (int k = 0; k < 4; k++) {
            HFONT font = make(faces[f], heights[k]);
            HGDIOBJ old = SelectObject(dc, font);
            wchar_t got[64] = {0};
            GetTextFaceW(dc, 64, got);
            TEXTMETRICW tm;
            GetTextMetricsW(dc, &tm);
            printf("fp \"%ls\" h %d face \"%ls\" tm first %u %u %u %u charset %u height %ld\n", faces[f], heights[k], got,
                   (unsigned)tm.tmFirstChar, (unsigned)tm.tmLastChar, (unsigned)tm.tmDefaultChar, (unsigned)tm.tmBreakChar,
                   (unsigned)tm.tmCharSet, (long)tm.tmHeight);
            SCRIPT_CACHE sc = NULL;
            SCRIPT_FONTPROPERTIES fp;
            memset(&fp, 0, sizeof fp);
            fp.cBytes = sizeof fp;
            HRESULT hr = ScriptGetFontProperties(dc, &sc, &fp);
            printf("  props hr %08lx def %u\n", (unsigned long)hr, (unsigned)fp.wgDefault);
            for (int c = 0; c < 3; c++) {
                WCHAR ch[2] = {chars[c], 0};
                WORD g = 0xEEEE;
                HRESULT h1 = ScriptGetCMap(dc, &sc, ch, 1, 0, &g);
                SCRIPT_ITEM items[4];
                int count = 0, ng = 0;
                SCRIPT_CACHE sc2 = NULL;
                WORD glyphs[8] = {0}, clusters[8];
                SCRIPT_VISATTR va[8];
                SCRIPT_ANALYSIS a = {0};
                HRESULT h2 = ScriptItemize(ch, 1, 4, NULL, NULL, items, &count);
                if (h2 == S_OK) {
                    a = items[0].a;
                    h2 = ScriptShape(dc, &sc2, ch, 1, 8, &a, glyphs, clusters, va, &ng);
                }
                printf("  ch %u cmap hr %08lx %u shape hr %08lx n %d g", (unsigned)chars[c], (unsigned long)h1, (unsigned)g,
                       (unsigned long)h2, ng);
                for (int i = 0; i < ng; i++)
                    printf(" %u", (unsigned)glyphs[i]);
                printf(" fNoGlyphIndex %d\n", a.fNoGlyphIndex);
                ScriptFreeCache(&sc2);
            }
            ScriptFreeCache(&sc);
            SelectObject(dc, old);
            DeleteObject(font);
        }
}

static void round42(HDC dc);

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
    if (argc > 2 && strcmp(argv[1], "1376") == 0) {
        round76(dc, screen, argv[2]);
        return 0;
    }
    if (argc > 2 && strcmp(argv[1], "1398") == 0) {
        round98(dc, atoi(argv[2]));
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1397") == 0) {
        round97(dc);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1423") == 0) {
        round23(dc);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1442") == 0) {
        round42(dc);
        return 0;
    }
    if (argc > 2 && strcmp(argv[1], "1413") == 0) {
        round13(dc, atoi(argv[2]));
        return 0;
    }
    if (argc > 2 && strcmp(argv[1], "1393") == 0) {
        round93(dc, atoi(argv[2]), argc > 3 ? atoi(argv[3]) : 400);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1393b") == 0) {
        round93b(dc);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1393c") == 0) {
        round93c(dc);
        return 0;
    }
    if (argc > 2 && strcmp(argv[1], "1414") == 0) {
        void round14(HDC dc, int n);
        round14(dc, atoi(argv[2]));
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1457") == 0) {
        void round57(HDC dc, int argc, char **argv);
        round57(dc, argc, argv);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1456") == 0) {
        void round56(HDC dc);
        round56(dc);
        return 0;
    }
    if (argc > 2 && strcmp(argv[1], "1435") == 0) {
        void round35(HDC dc, int n);
        round35(dc, atoi(argv[2]));
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1437") == 0) {
        void round37(HDC dc);
        round37(dc);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1444") == 0) {
        void round44(HDC dc);
        round44(dc);
        return 0;
    }
    printf("dpi %d %d\n", GetDeviceCaps(dc, LOGPIXELSX), GetDeviceCaps(dc, LOGPIXELSY));
    if (argc > 1 && strcmp(argv[1], "1366") == 0) {
        round66(dc);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1366b") == 0) {
        round66b(dc);
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "1366c") == 0) {
        round66c(screen);
        return 0;
    }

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

/* `usp1289.exe 1414 N` (#1414): ScriptPlaceOpenType's run ABC beside
 * ScriptPlace's, on the cases of round 1398 (N 0 to 47: Arial and Times
 * New Roman, regular and italic, -11, -16 and -32, in MM_TEXT, window 2
 * viewport 3, window 3 viewport 2 and a world transform of 2), on the
 * strings of 1398 and on runs that start or end with a zero-width glyph
 * (a combining mark, ZWJ, ZWNJ, only marks, Hebrew with points), each
 * item of ScriptItemizeOpenType with fLogicalOrder off and on:
 *
 *   case N FACE ITALIC HEIGHT MODE
 *   items NAME N M   (ScriptItemize's and ScriptItemizeOpenType's counts)
 *   s NAME lo L item K rtl R script S glyphs G.. zw Z.. adv A.. off DU,DV..
 *     abc A B C gabc A,B,C.. place HR
 *       (ScriptShape and ScriptPlace with a fresh cache; zw each glyph's
 *        fZeroWidth; gabc each glyph's ScriptGetGlyphABCWidth)
 *   o NAME lo L item K tag HEX feat F glyphs G.. zw Z.. adv A.. off ..
 *     abc A B C gabc A,B,C.. shape HR place HR
 *       (ScriptShapeOpenType and ScriptPlaceOpenType with a fresh cache,
 *        the item's script tag and no language; F none: no ranges, koff:
 *        one range over the run with kern 0, kon: kern 1)
 */
typedef struct {
    const char *name;
    const wchar_t *text;
} STR14;

static const STR14 STRS14[] = {
    {"xmark", L"x\x0301"}, {"markx", L"\x0301x"}, {"marks", L"\x0301\x0300"}, {"mark1", L"\x0301"},
    {"zwj", L"a\x200d"}, {"zwjb", L"\x200d" L"a"}, {"zwjmid", L"a\x200d" L"b"},
    {"zwnj", L"a\x200c"}, {"zwnjb", L"\x200c" L"a"}, {"AVTo", L"AVTo"},
    {"hebend", L"\x05e9\x05dc\x05b8"}, {"hebstart", L"\x05b8\x05e9\x05dc"},
    {"hebmarks", L"\x05b8\x05b4"}, {"hebone", L"\x05e9"}, {"hebmid", L"\x05e9\x05b8\x05dc"},
};

static void line14(const char *head, int ng, const WORD *glyphs, const int *zw, const int *adv, const GOFFSET *off, const ABC *abc, HDC dc, SCRIPT_CACHE *sc) {
    printf("%s glyphs", head);
    for (int i = 0; i < ng; i++)
        printf(" %u", glyphs[i]);
    printf(" zw");
    for (int i = 0; i < ng; i++)
        printf(" %d", zw[i]);
    printf(" adv");
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    printf(" off");
    for (int i = 0; i < ng; i++)
        printf(" %d,%d", off[i].du, off[i].dv);
    printf(" abc %d %u %d gabc", abc->abcA, abc->abcB, abc->abcC);
    for (int i = 0; i < ng; i++) {
        ABC g = {0};
        ScriptGetGlyphABCWidth(dc, sc, glyphs[i], &g);
        printf(" %d,%u,%d", g.abcA, g.abcB, g.abcC);
    }
}

static void strings14(HDC dc, const char *name, const wchar_t *t) {
    int len = (int)wcslen(t);
    SCRIPT_ITEM items[16], plain[16];
    OPENTYPE_TAG tags[16];
    int count = 0, pcount = 0;
    ScriptItemize(t, len, 16, NULL, NULL, plain, &pcount);
    ScriptItemizeOpenType(t, len, 16, NULL, NULL, items, tags, &count);
    printf("items %s %d %d\n", name, pcount, count);
    for (int lo = 0; lo < 2; lo++)
        for (int k = 0; k < count; k++) {
            SCRIPT_ANALYSIS a = items[k].a;
            a.fLogicalOrder = lo;
            int at = items[k].iCharPos, cn = items[k + 1].iCharPos - at, ng = 0;
            WORD glyphs[64] = {0}, clusters[64];
            SCRIPT_VISATTR va[64];
            GOFFSET off[64] = {0};
            int adv[64] = {0}, zw[64] = {0};
            ABC abc = {0};
            SCRIPT_CACHE sc = NULL;
            HRESULT hr = ScriptShape(dc, &sc, t + at, cn, 64, &a, glyphs, clusters, va, &ng);
            if (hr == S_OK)
                hr = ScriptPlace(dc, &sc, glyphs, ng, va, &a, adv, off, &abc);
            for (int i = 0; i < ng; i++)
                zw[i] = va[i].fZeroWidth;
            char head[128];
            snprintf(head, sizeof head, "s %s lo %d item %d rtl %d script %d", name, lo, k, a.fRTL, a.eScript);
            line14(head, ng, glyphs, zw, adv, off, &abc, dc, &sc);
            printf(" place %08lx\n", (unsigned long)hr);
            ScriptFreeCache(&sc);
            static const char *feats[] = {"none", "koff", "kon"};
            for (int f = 0; f < 3; f++) {
                OPENTYPE_FEATURE_RECORD rec = {0x6e72656b, f == 2 ? 1 : 0};
                TEXTRANGE_PROPERTIES props = {&rec, 1};
                TEXTRANGE_PROPERTIES *pprops = &props;
                int ranges = cn;
                int nr = f == 0 ? 0 : 1;
                SCRIPT_CHARPROP cp[64];
                SCRIPT_GLYPHPROP gp[64];
                WORD og[64] = {0}, oc[64];
                GOFFSET oo[64] = {0};
                int oa[64] = {0}, oz[64] = {0}, on = 0;
                ABC ob = {0};
                SCRIPT_CACHE os = NULL;
                HRESULT sh = ScriptShapeOpenType(dc, &os, &a, tags[k], 0, nr ? &ranges : NULL, nr ? &pprops : NULL, nr, t + at, cn, 64, oc, cp, og, gp, &on);
                HRESULT pl = E_FAIL;
                if (sh == S_OK)
                    pl = ScriptPlaceOpenType(dc, &os, &a, tags[k], 0, nr ? &ranges : NULL, nr ? &pprops : NULL, nr, t + at, oc, cp, cn, og, gp, on, oa, oo, &ob);
                for (int i = 0; i < on; i++)
                    oz[i] = gp[i].sva.fZeroWidth;
                unsigned long tg = tags[k];
                snprintf(head, sizeof head, "o %s lo %d item %d tag %08lx feat %s", name, lo, k, tg, feats[f]);
                line14(head, on, og, oz, oa, oo, &ob, dc, &os);
                printf(" shape %08lx place %08lx\n", (unsigned long)sh, (unsigned long)pl);
                ScriptFreeCache(&os);
            }
        }
}

void round14(HDC dc, int n) {
    static const wchar_t *faces[] = {L"Arial", L"Times New Roman"};
    static const int heights[] = {-11, -16, -32};
    static const STATE76 modes[] = {
        {"text", 0, MM_TEXT, 0, 0, 0, 0, 0, 0},
        {"a15", 0, MM_ANISOTROPIC, 2, 2, 3, 3, 0, 0},
        {"d3", 0, MM_ANISOTROPIC, 3, 3, 2, 2, 0, 0},
        {"w2", 0, MM_TEXT, 0, 0, 0, 0, 2, 0},
    };
    if (n < 0 || n >= 2 * 2 * 3 * 4)
        return;
    int m = n % 4, h = n / 4 % 3, it = n / 12 % 2, f = n / 24;
    const STATE76 *st = &modes[m];
    LOGFONTW lf = {0};
    lf.lfHeight = heights[h];
    lf.lfWeight = 400;
    lf.lfItalic = (BYTE)it;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, faces[f]);
    HFONT font = CreateFontIndirectW(&lf);
    printf("case %d \"%ls\" %d %d %s\n", n, faces[f], it, heights[h], st->name);
    SetMapMode(dc, st->map);
    if (st->map == MM_ANISOTROPIC) {
        SetWindowExtEx(dc, st->wx, st->wy, NULL);
        SetViewportExtEx(dc, st->vx, st->vy, NULL);
    }
    SetViewportOrgEx(dc, 400, 400, NULL);
    if (st->world != 0) {
        XFORM x = {st->world, 0, 0, st->world, 0, 0};
        SetGraphicsMode(dc, GM_ADVANCED);
        SetWorldTransform(dc, &x);
    }
    SelectObject(dc, font);
    for (int s = 0; s < (int)(sizeof STRS98 / sizeof STRS98[0]); s++)
        strings14(dc, STRS98[s].name, STRS98[s].text);
    for (int s = 0; s < (int)(sizeof STRS14 / sizeof STRS14[0]); s++)
        strings14(dc, STRS14[s].name, STRS14[s].text);
}

/* `usp1289.exe 1442` (#1442): a raster face's glyphs are bytes. The code
 * pages, then for nine bitmap faces at lfHeight 0, -12 and -18:
 *   cp acp N oemcp N
 *   fp "FACE" h HEIGHT charset CS def D
 *     ch CODE cmap HR G shape HR G gi G GM
 *       (ScriptGetCMap; ScriptShape of ScriptItemize's first item;
 *        GetGlyphIndicesW without and with GGI_MARK_NONEXISTING_GLYPHS)
 *     g GLYPH place HR ADV abc HR A B C cwi OK W abci OK A B C
 *         st INK eto INK wa INK wo INK
 *       (the glyph alone: ScriptPlace's advance (fresh cache, the item
 *        and visual attribute of "A"), ScriptGetGlyphABCWidth,
 *        GetCharWidthI, GetCharABCWidthsI; then the ink of
 *        ScriptTextOut of it, ExtTextOutW(ETO_GLYPH_INDEX) of it and,
 *        for a glyph under 256, TextOutW of its byte read in the ANSI
 *        and in the OEM code page; INK is "none" or a hash of the
 *        pixels drawn at (8, 8) and the ink's width, HASH:WIDTH, so
 *        drawings are compared by hash)
 *     sso INK text INK   (ScriptStringOut and TextOutW of "A\x2022\xe9")
 */
static void ink42(void) {
    GdiFlush();
    unsigned h = 2166136261u;
    int any = 0, l = 1000, r = -1;
    for (int y = 0; y < 64; y++)
        for (int x = 0; x < 96; x++) {
            unsigned p = bits[y * DW + x] & 0xFFFFFF;
            if (p != 0xFFFFFF) {
                any = 1;
                if (x < l) l = x;
                if (x > r) r = x;
            }
            h = (h ^ (p != 0xFFFFFF)) * 16777619u;
        }
    if (any)
        printf(" %08x:%d", h, r - l + 1);
    else
        printf(" none");
}

static void round42(HDC dc) {
    static const wchar_t *faces[] = {L"Helv", L"Tms Rmn", L"Courier", L"Small Fonts", L"System", L"Fixedsys", L"Terminal", L"MS Sans Serif", L"MS Serif"};
    static const int heights[] = {0, -12, -18};
    static const wchar_t chars[] = {0x41, 0x2022, 0xE9, 0xF2, 0xC4, 0x192, 0x20AC, 0x2591, 0x263A, 0x81, 0x8D, 0xA0, 0xFF, 0x7F, 0x07, 0xFFFD};
    static const unsigned glyphs[] = {0, 7, 31, 32, 65, 96, 127, 128, 129, 141, 149, 233, 255, 256, 288, 300, 1000, 8226, 0xFFFF};
    printf("cp acp %u oemcp %u\n", GetACP(), GetOEMCP());
    for (int f = 0; f < 9; f++)
        for (int k = 0; k < 3; k++) {
            HFONT font = make(faces[f], heights[k]);
            HGDIOBJ old = SelectObject(dc, font);
            TEXTMETRICW tm;
            GetTextMetricsW(dc, &tm);
            SCRIPT_CACHE sc = NULL;
            SCRIPT_FONTPROPERTIES fp;
            memset(&fp, 0, sizeof fp);
            fp.cBytes = sizeof fp;
            ScriptGetFontProperties(dc, &sc, &fp);
            printf("fp \"%ls\" h %d charset %u def %u\n", faces[f], heights[k], (unsigned)tm.tmCharSet, (unsigned)fp.wgDefault);
            for (int c = 0; c < (int)(sizeof chars / sizeof chars[0]); c++) {
                WCHAR ch[2] = {chars[c], 0};
                WORD g = 0xEEEE, gi = 0xEEEE, gm = 0xEEEE;
                HRESULT h1 = ScriptGetCMap(dc, &sc, ch, 1, 0, &g);
                SCRIPT_ITEM items[4];
                int count = 0, ng = 0;
                SCRIPT_CACHE sc2 = NULL;
                WORD out[8] = {0}, clusters[8];
                SCRIPT_VISATTR va[8];
                HRESULT h2 = ScriptItemize(ch, 1, 4, NULL, NULL, items, &count);
                if (h2 == S_OK)
                    h2 = ScriptShape(dc, &sc2, ch, 1, 8, &items[0].a, out, clusters, va, &ng);
                ScriptFreeCache(&sc2);
                GetGlyphIndicesW(dc, ch, 1, &gi, 0);
                GetGlyphIndicesW(dc, ch, 1, &gm, GGI_MARK_NONEXISTING_GLYPHS);
                printf("  ch %u cmap %08lx %u shape %08lx %u gi %u %u\n", (unsigned)chars[c], (unsigned long)h1, (unsigned)g, (unsigned long)h2,
                       ng > 0 ? (unsigned)out[0] : 0xEEEEu, (unsigned)gi, (unsigned)gm);
            }
            /* The item and visual attribute of "A". */
            SCRIPT_ITEM items[4];
            int count = 0, ng = 0;
            WORD ag[8], clusters[8];
            SCRIPT_VISATTR va[8];
            SCRIPT_CACHE sc3 = NULL;
            ScriptItemize(L"A", 1, 4, NULL, NULL, items, &count);
            ScriptShape(dc, &sc3, L"A", 1, 8, &items[0].a, ag, clusters, va, &ng);
            ScriptFreeCache(&sc3);
            for (int i = 0; i < (int)(sizeof glyphs / sizeof glyphs[0]); i++) {
                WORD g = (WORD)glyphs[i];
                SCRIPT_CACHE c4 = NULL;
                SCRIPT_ANALYSIS a = items[0].a;
                int adv = -999;
                GOFFSET off = {0, 0};
                ABC abc = {0, 0, 0}, ga = {-999, 0, 0}, gabc = {-999, 0, 0};
                HRESULT hp = ScriptPlace(dc, &c4, &g, 1, va, &a, &adv, &off, &abc);
                HRESULT ha = ScriptGetGlyphABCWidth(dc, &c4, g, &ga);
                INT w = -999;
                BOOL okw = GetCharWidthI(dc, g, 1, NULL, &w);
                BOOL oka = GetCharABCWidthsI(dc, g, 1, NULL, &gabc);
                printf("  g %u place %08lx %d abc %08lx %d %u %d cwi %d %d abci %d %d %u %d", (unsigned)g, (unsigned long)hp, adv, (unsigned long)ha,
                       ga.abcA, ga.abcB, ga.abcC, okw, w, oka, gabc.abcA, gabc.abcB, gabc.abcC);
                int step = 20;
                clear();
                HRESULT ht = ScriptTextOut(dc, &c4, 8, 8, 0, NULL, &a, NULL, 0, &g, 1, &step, NULL, &off);
                printf(" st");
                ink42();
                if (ht != S_OK)
                    printf(" hr %08lx", (unsigned long)ht);
                clear();
                ExtTextOutW(dc, 8, 8, ETO_GLYPH_INDEX, NULL, (LPCWSTR)&g, 1, NULL);
                printf(" eto");
                ink42();
                if (g < 256) {
                    char b = (char)g;
                    WCHAR wa = 0, wo = 0;
                    MultiByteToWideChar(CP_ACP, 0, &b, 1, &wa, 1);
                    MultiByteToWideChar(CP_OEMCP, 0, &b, 1, &wo, 1);
                    clear();
                    TextOutW(dc, 8, 8, &wa, 1);
                    printf(" wa %u", (unsigned)wa);
                    ink42();
                    clear();
                    TextOutW(dc, 8, 8, &wo, 1);
                    printf(" wo %u", (unsigned)wo);
                    ink42();
                }
                printf("\n");
                ScriptFreeCache(&c4);
            }
            {
                static const wchar_t t[] = L"A\x2022\xe9";
                SCRIPT_STRING_ANALYSIS ssa = NULL;
                clear();
                HRESULT hs = ScriptStringAnalyse(dc, t, 3, 0, -1, SSA_GLYPHS, 0, NULL, NULL, NULL, NULL, NULL, &ssa);
                if (hs == S_OK)
                    ScriptStringOut(ssa, 8, 8, 0, NULL, 0, 0, FALSE);
                ScriptStringFree(&ssa);
                printf("  sso");
                ink42();
                clear();
                TextOutW(dc, 8, 8, t, 3);
                printf(" text");
                ink42();
                printf("\n");
            }
            ScriptFreeCache(&sc);
            SelectObject(dc, old);
            DeleteObject(font);
        }
}

/* `usp1289.exe 1456` (#1456) and `usp1289.exe 1444` (#1444):
 * ScriptShapeOpenType and ScriptPlaceOpenType beside ScriptShape and
 * ScriptPlace, each call with a fresh cache:
 *   font "FACE" h HEIGHT
 *   str CODE,CODE.. items N
 *   item K at P len L tag HEX script E rtl R props HEX HEX
 *     (ScriptItemizeOpenType's item and tag; SCRIPT_PROPERTIES of eScript
 *      as its two DWORDs)
 *   s shape HR n G g G.. c C.. v V.. place HR adv A.. off DU,DV.. abc A B C
 *     (ScriptShape, then ScriptPlace when it is S_OK; v each SCRIPT_VISATTR
 *      as a hex WORD)
 *   o TAG shape HR n G g G.. c C.. cp CP.. gp V.. place HR adv .. off .. abc ..
 *     (ScriptShapeOpenType with the tag, no language and no ranges, then
 *      ScriptPlaceOpenType when it is S_OK; cp each SCRIPT_CHARPROP and gp
 *      each SCRIPT_GLYPHPROP's sva, hex WORDs)
 * 1456: the nine bitmap faces of round 1442 at lfHeight 0, -12 and -18,
 * round 1442's sixteen characters alone, U+4E00 (missing), U+0001 (a
 * control character), "A\x2022\xe9" and "Hello, World"; each item with
 * its own tag, 0 and 'latn'.
 * 1444: Arial, Times New Roman, Segoe UI and MS Sans Serif at -16, a
 * spread of items, each with tag 0, its own tag, a wrong one ('arab', or
 * 'latn' on an Arabic item) and 'DFLT'; then for every eScript of
 * ScriptGetProperties a bare SCRIPT_ANALYSIS of it on "a", U+0301 and
 * U+05E9:
 *   e E props HEX HEX t CODE s HR o0 HR HR ol HR HR
 *     (ScriptShape; ScriptShapeOpenType and ScriptPlaceOpenType with tag
 *      0 and with 'latn')
 */
#define TAG_LATN 0x6e74616cUL
#define TAG_ARAB 0x62617261UL
#define TAG_DFLT 0x544c4644UL

static void words56(const char *name, const WORD *w, int n, int hex) {
    printf(" %s", name);
    for (int i = 0; i < n; i++)
        printf(hex ? " %04x" : " %u", (unsigned)w[i]);
}

static void placed56(HRESULT pl, int ng, const int *adv, const GOFFSET *off, const ABC *abc) {
    printf(" place %08lx", (unsigned long)pl);
    if (pl != S_OK)
        return;
    printf(" adv");
    for (int i = 0; i < ng; i++)
        printf(" %d", adv[i]);
    printf(" off");
    for (int i = 0; i < ng; i++)
        printf(" %d,%d", off[i].du, off[i].dv);
    printf(" abc %d %u %d", abc->abcA, abc->abcB, abc->abcC);
}

static void plain56(HDC dc, const wchar_t *t, int n, SCRIPT_ANALYSIS a) {
    WORD g[64] = {0}, c[64] = {0}, v[64];
    SCRIPT_VISATTR va[64];
    int ng = 0, adv[64] = {0};
    GOFFSET off[64] = {0};
    ABC abc = {0};
    SCRIPT_CACHE sc = NULL;
    HRESULT sh = ScriptShape(dc, &sc, t, n, 64, &a, g, c, va, &ng);
    printf("  s shape %08lx", (unsigned long)sh);
    if (sh == S_OK) {
        for (int i = 0; i < ng; i++)
            memcpy(&v[i], &va[i], 2);
        printf(" n %d", ng);
        words56("g", g, ng, 0);
        words56("c", c, n, 0);
        words56("v", v, ng, 1);
        HRESULT pl = ScriptPlace(dc, &sc, g, ng, va, &a, adv, off, &abc);
        placed56(pl, ng, adv, off, &abc);
    }
    printf("\n");
    ScriptFreeCache(&sc);
}

static void ot56(HDC dc, const wchar_t *t, int n, SCRIPT_ANALYSIS a, OPENTYPE_TAG tag) {
    WORD g[64] = {0}, c[64] = {0}, cpw[64], gpw[64];
    SCRIPT_CHARPROP cp[64];
    SCRIPT_GLYPHPROP gp[64];
    int ng = 0, adv[64] = {0};
    GOFFSET off[64] = {0};
    ABC abc = {0};
    SCRIPT_CACHE sc = NULL;
    memset(cp, 0, sizeof cp);
    memset(gp, 0, sizeof gp);
    HRESULT sh = ScriptShapeOpenType(dc, &sc, &a, tag, 0, NULL, NULL, 0, t, n, 64, c, cp, g, gp, &ng);
    printf("  o %08lx shape %08lx", (unsigned long)tag, (unsigned long)sh);
    if (sh == S_OK) {
        for (int i = 0; i < n; i++)
            memcpy(&cpw[i], &cp[i], 2);
        for (int i = 0; i < ng; i++)
            memcpy(&gpw[i], &gp[i].sva, 2);
        printf(" n %d", ng);
        words56("g", g, ng, 0);
        words56("c", c, n, 0);
        words56("cp", cpw, n, 1);
        words56("gp", gpw, ng, 1);
        HRESULT pl = ScriptPlaceOpenType(dc, &sc, &a, tag, 0, NULL, NULL, 0, t, c, cp, n, g, gp, ng, adv, off, &abc);
        placed56(pl, ng, adv, off, &abc);
    }
    printf("\n");
    ScriptFreeCache(&sc);
}

static void props56(int e) {
    const SCRIPT_PROPERTIES **sp = NULL;
    int ns = 0;
    DWORD d[2] = {0, 0};
    ScriptGetProperties(&sp, &ns);
    if (e >= 0 && e < ns)
        memcpy(d, sp[e], sizeof d);
    printf(" props %08lx %08lx", (unsigned long)d[0], (unsigned long)d[1]);
}

/* Each item of `t`: its tag and analysis, ScriptShape and ScriptPlace,
 * then the OpenType pair with each tag of `which` (0 the item's own tag,
 * 1 zero, 2 'latn', 3 a wrong one, 4 'DFLT'). */
static void items56(HDC dc, const wchar_t *t, int n, const int *which, int nw) {
    SCRIPT_ITEM items[64];
    OPENTYPE_TAG tags[64];
    int count = 0;
    printf("str");
    for (int i = 0; i < n; i++)
        printf("%s%04x", i ? "," : " ", (unsigned)t[i]);
    HRESULT hr = ScriptItemizeOpenType(t, n, 63, NULL, NULL, items, tags, &count);
    printf(" items %d", hr == S_OK ? count : -1);
    printf("\n");
    if (hr != S_OK)
        return;
    for (int k = 0; k < count; k++) {
        SCRIPT_ANALYSIS a = items[k].a;
        int at = items[k].iCharPos, len = items[k + 1].iCharPos - at;
        printf(" item %d at %d len %d tag %08lx script %u rtl %u", k, at, len, (unsigned long)tags[k], (unsigned)a.eScript, (unsigned)a.fRTL);
        props56(a.eScript);
        printf("\n");
        plain56(dc, t + at, len, a);
        for (int w = 0; w < nw; w++) {
            OPENTYPE_TAG tag = 0;
            switch (which[w]) {
            case 0: tag = tags[k]; break;
            case 1: tag = 0; break;
            case 2: tag = TAG_LATN; break;
            case 3: tag = tags[k] == TAG_ARAB ? TAG_LATN : TAG_ARAB; break;
            case 4: tag = TAG_DFLT; break;
            }
            ot56(dc, t + at, len, a, tag);
        }
    }
}

void round56(HDC dc) {
    static const wchar_t *faces[] = {L"Helv", L"Tms Rmn", L"Courier", L"Small Fonts", L"System", L"Fixedsys", L"Terminal", L"MS Sans Serif", L"MS Serif"};
    static const int heights[] = {0, -12, -18};
    static const wchar_t chars[] = {0x41, 0x2022, 0xE9, 0xF2, 0xC4, 0x192, 0x20AC, 0x2591, 0x263A, 0x81, 0x8D, 0xA0, 0xFF, 0x7F, 0x07, 0xFFFD, 0x4E00, 0x01};
    static const wchar_t *runs[] = {L"A\x2022\xe9", L"Hello, World"};
    static const int which[] = {0, 1, 2};
    for (int f = 0; f < 9; f++)
        for (int k = 0; k < 3; k++) {
            HFONT font = make(faces[f], heights[k]);
            HGDIOBJ old = SelectObject(dc, font);
            printf("font \"%ls\" h %d\n", faces[f], heights[k]);
            for (int c = 0; c < (int)(sizeof chars / sizeof chars[0]); c++)
                items56(dc, &chars[c], 1, which, 3);
            for (int r = 0; r < 2; r++)
                items56(dc, runs[r], (int)wcslen(runs[r]), which, 3);
            SelectObject(dc, old);
            DeleteObject(font);
        }
}

void round44(HDC dc) {
    static const wchar_t *faces[] = {L"Arial", L"Times New Roman", L"Segoe UI", L"MS Sans Serif"};
    static const wchar_t *strs[] = {
        L"Ab", L"123", L".,;", L" ", L"\x0301", L"\x0301\x0300", L"\x0301x", L"/\\", L"W.", L"a1", L"1a", L"(+)",
        L"\x05e9\x05dc", L"\x05b8", L"\x0627\x0644", L"\x064e", L"\x0661\x0662", L"\x4e00\x4e01", L"\x3042", L"\xac00",
        L"\x0e01", L"\x0915", L"\x2022", L"\x263a", L"\x2192", L"\x20ac", L"\x00a9", L"\xe000", L"\x00a0", L"\x200d",
        L"\x0001", L"\x0009",
    };
    static const int which[] = {1, 0, 3, 4};
    static const wchar_t sweep[] = {L'a', 0x0301, 0x05e9};
    for (int f = 0; f < 4; f++) {
        HFONT font = make(faces[f], -16);
        HGDIOBJ old = SelectObject(dc, font);
        printf("font \"%ls\" h -16\n", faces[f]);
        for (int s = 0; s < (int)(sizeof strs / sizeof strs[0]); s++)
            items56(dc, strs[s], (int)wcslen(strs[s]), which, 4);
        const SCRIPT_PROPERTIES **sp = NULL;
        int ns = 0;
        ScriptGetProperties(&sp, &ns);
        for (int e = 0; e < ns; e++)
            for (int k = 0; k < 3; k++) {
                SCRIPT_ANALYSIS a;
                memset(&a, 0, sizeof a);
                a.eScript = (WORD)e;
                printf("e %d", e);
                props56(e);
                printf(" t %04x", (unsigned)sweep[k]);
                WORD g[8] = {0}, c[8] = {0};
                SCRIPT_VISATTR va[8];
                int ng = 0;
                SCRIPT_CACHE sc = NULL;
                printf(" s %08lx", (unsigned long)ScriptShape(dc, &sc, &sweep[k], 1, 8, &a, g, c, va, &ng));
                ScriptFreeCache(&sc);
                static const OPENTYPE_TAG tg[] = {0, TAG_LATN};
                for (int i = 0; i < 2; i++) {
                    SCRIPT_CHARPROP cp[8];
                    SCRIPT_GLYPHPROP gp[8] = {0};
                    int adv[8];
                    GOFFSET off[8];
                    ABC abc;
                    SCRIPT_CACHE os = NULL;
                    ng = 0;
                    HRESULT sh = ScriptShapeOpenType(dc, &os, &a, tg[i], 0, NULL, NULL, 0, &sweep[k], 1, 8, c, cp, g, gp, &ng);
                    HRESULT pl = ScriptPlaceOpenType(dc, &os, &a, tg[i], 0, NULL, NULL, 0, &sweep[k], c, cp, 1, g, gp, sh == S_OK ? ng : 1, adv, off, &abc);
                    printf(" %s %08lx %08lx", i ? "ol" : "o0", (unsigned long)sh, (unsigned long)pl);
                    ScriptFreeCache(&os);
                }
                printf("\n");
            }
        SelectObject(dc, old);
        DeleteObject(font);
    }
}

/* `usp1289.exe 1435 N`: the fractional ink box ScriptGetGlyphABCWidth
 * may scale back on a scaled DC (#1435), the cases of round 1413 (N 0
 * to 223: face, italic, height and mode as there).
 *
 *   case N FACE ITALIC HEIGHT MODE
 *   g CODE GLYPH gabc A,B,C ggo X,BX,INC nat XMIN,XMAX natu XMIN,XMAX
 *     (per character of SET13 its glyph: ScriptGetGlyphABCWidth with a
 *      fresh cache; GGO_METRICS' gmptGlyphOrigin.x, gmBlackBoxX and
 *      gmCellIncX; the least and greatest x of the points of
 *      GGO_NATIVE's outline, hinted and GGO_UNHINTED, as 16.16 fixed
 *      point (65536 a pixel), "none" for an empty outline)
 */
static void native35(HDC dc, WORD g, UINT fmt, const MAT2 *ident) {
    static BYTE buf[1 << 16];
    GLYPHMETRICS gm = {0};
    DWORD n = GetGlyphOutlineW(dc, g, fmt | GGO_GLYPH_INDEX, &gm, sizeof buf, buf, ident);
    if (n == GDI_ERROR) {
        printf(" err");
        return;
    }
    long lo = 0x7fffffffL, hi = -0x7fffffffL - 1;
    DWORD at = 0;
    while (at + sizeof(TTPOLYGONHEADER) <= n) {
        TTPOLYGONHEADER *h = (TTPOLYGONHEADER *)(buf + at);
        DWORD end = at + h->cb;
        long v = (long)h->pfxStart.x.value * 65536 + h->pfxStart.x.fract;
        lo = v < lo ? v : lo;
        hi = v > hi ? v : hi;
        DWORD p = at + sizeof(TTPOLYGONHEADER);
        while (p + 4 <= end) {
            TTPOLYCURVE *c = (TTPOLYCURVE *)(buf + p);
            for (int i = 0; i < c->cpfx; i++) {
                long x = (long)c->apfx[i].x.value * 65536 + c->apfx[i].x.fract;
                lo = x < lo ? x : lo;
                hi = x > hi ? x : hi;
            }
            p += 4 + c->cpfx * sizeof(POINTFX);
        }
        at = end;
    }
    if (lo > hi)
        printf(" none");
    else
        printf(" %ld,%ld", lo, hi);
}

void round35(HDC dc, int n) {
    static const wchar_t *faces[] = {L"Arial", L"Times New Roman"};
    static const int heights[] = {-8, -9, -10, -11, -12, -13, -14, -16, -18, -20, -24, -28, -32, -40};
    enum { NH = sizeof heights / sizeof heights[0] };
    static const STATE76 modes[] = {
        {"text", 0, MM_TEXT, 0, 0, 0, 0, 0, 0},
        {"a15", 0, MM_ANISOTROPIC, 2, 2, 3, 3, 0, 0},
        {"d3", 0, MM_ANISOTROPIC, 3, 3, 2, 2, 0, 0},
        {"w2", 0, MM_TEXT, 0, 0, 0, 0, 2, 0},
    };
    if (n < 0 || n >= 2 * 2 * NH * 4)
        return;
    int m = n % 4, h = n / 4 % NH, it = n / (4 * NH) % 2, f = n / (8 * NH);
    const STATE76 *st = &modes[m];
    LOGFONTW lf = {0};
    lf.lfHeight = heights[h];
    lf.lfWeight = 400;
    lf.lfItalic = (BYTE)it;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, faces[f]);
    HFONT font = CreateFontIndirectW(&lf);
    SetMapMode(dc, st->map);
    if (st->map == MM_ANISOTROPIC) {
        SetWindowExtEx(dc, st->wx, st->wy, NULL);
        SetViewportExtEx(dc, st->vx, st->vy, NULL);
    }
    SetViewportOrgEx(dc, 400, 400, NULL);
    if (st->world != 0) {
        XFORM x = {st->world, 0, 0, st->world, 0, 0};
        SetGraphicsMode(dc, GM_ADVANCED);
        SetWorldTransform(dc, &x);
    }
    SelectObject(dc, font);
    printf("case %d \"%ls\" %d %d %s\n", n, faces[f], it, heights[h], st->name);
    static const MAT2 ident = {{0, 1}, {0, 0}, {0, 0}, {0, 1}};
    int len = (int)wcslen(SET13);
    for (int i = 0; i < len; i++) {
        WORD g = 0;
        GetGlyphIndicesW(dc, &SET13[i], 1, &g, 0);
        SCRIPT_CACHE sc = NULL;
        ABC a = {0};
        ScriptGetGlyphABCWidth(dc, &sc, g, &a);
        ScriptFreeCache(&sc);
        GLYPHMETRICS gm = {0};
        GetGlyphOutlineW(dc, g, GGO_METRICS | GGO_GLYPH_INDEX, &gm, 0, NULL, &ident);
        printf("g %04x %u gabc %d,%u,%d ggo %ld,%u,%d nat", SET13[i], g, a.abcA, a.abcB, a.abcC, gm.gmptGlyphOrigin.x, gm.gmBlackBoxX, gm.gmCellIncX);
        native35(dc, g, GGO_NATIVE, &ident);
        printf(" natu");
        native35(dc, g, GGO_NATIVE | GGO_UNHINTED, &ident);
        printf("\n");
    }
    DeleteObject(font);
}

/* `usp1289.exe 1437` (#1437): which scales round a half down when a
 * raster font's device places are taken back to logical units. MS Sans
 * Serif at no height, window W viewport V both ways, origin 400; the
 * scales where 1 over the single precision V/W, itself in single
 * precision, is a little under W/V (7/4, 7/2, 13/8, 13/4, 15/8, 15/4,
 * 15/2) and some where it is W/V (9/2, 11/2, 11/4, 9/8, 3/2, 5/4).
 *
 *   m NAME W V tm HEIGHT ASCENT AVE
 *   s NAME STRING ex CX dx D.. cw W.. lw L.. size CX place A.. / ..
 *     (GetTextExtentExPointW's width and partial extents, GetCharWidth32W
 *      of each character, ScriptStringAnalyse(SSA_GLYPHS)'s logical
 *      widths and ScriptString_pSize's cx, ScriptPlace's advances of
 *      each item with a fresh cache, "/" between items)
 */
void round37(HDC dc) {
    static const struct { const char *name; int w, v; } modes[] = {
        {"d74", 7, 4}, {"d72", 7, 2}, {"d138", 13, 8}, {"d134", 13, 4}, {"d158", 15, 8}, {"d154", 15, 4}, {"d152", 15, 2},
        {"d92", 9, 2}, {"d112", 11, 2}, {"d114", 11, 4}, {"d98", 9, 8}, {"d32", 3, 2}, {"d54", 5, 4},
    };
    static const STR strs[] = {
        {"hello", L"Hello, World"},
        {"narrow", L"il.Wmi|1"},
        {"pairs", L"ll,ll,ll,ll,"},
        {"ascii", L"Ab cd"},
    };
    HFONT font = make(FACES[0], 0);
    for (int m = 0; m < (int)(sizeof modes / sizeof modes[0]); m++) {
        int saved = SaveDC(dc);
        SetMapMode(dc, MM_ANISOTROPIC);
        SetWindowExtEx(dc, modes[m].w, modes[m].w, NULL);
        SetViewportExtEx(dc, modes[m].v, modes[m].v, NULL);
        SetViewportOrgEx(dc, 400, 400, NULL);
        SelectObject(dc, font);
        TEXTMETRICW tm = {0};
        GetTextMetricsW(dc, &tm);
        printf("m %s %d %d tm %ld %ld %ld\n", modes[m].name, modes[m].w, modes[m].v, tm.tmHeight, tm.tmAscent, tm.tmAveCharWidth);
        for (int s = 0; s < (int)(sizeof strs / sizeof strs[0]); s++) {
            const wchar_t *t = strs[s].text;
            int len = (int)wcslen(t);
            int dx[64] = {0};
            SIZE sz = {0};
            /* (No lpnFit: run 51190652584 passed one with nMaxExtent 0,
             * and its partial extents were all 0.) */
            GetTextExtentExPointW(dc, t, len, 0, NULL, dx, &sz);
            printf("s %s %s ex %ld dx", modes[m].name, strs[s].name, sz.cx);
            for (int i = 0; i < len; i++)
                printf(" %d", dx[i]);
            printf(" cw");
            for (int i = 0; i < len; i++) {
                INT w = 0;
                GetCharWidth32W(dc, t[i], t[i], &w);
                printf(" %d", w);
            }
            SCRIPT_STRING_ANALYSIS ssa = NULL;
            HRESULT hr = ScriptStringAnalyse(dc, t, len, len * 2 + 16, -1, SSA_GLYPHS, 0, NULL, NULL, NULL, NULL, NULL, &ssa);
            printf(" lw");
            if (hr == S_OK) {
                int lw[64] = {0};
                ScriptStringGetLogicalWidths(ssa, lw);
                for (int i = 0; i < len; i++)
                    printf(" %d", lw[i]);
                const SIZE *ps = ScriptString_pSize(ssa);
                printf(" size %ld", ps ? ps->cx : -1);
                ScriptStringFree(&ssa);
            } else {
                printf(" hr %08lx size -1", (unsigned long)hr);
            }
            printf(" place");
            SCRIPT_ITEM items[64];
            int count = 0;
            if (ScriptItemize(t, len, 63, NULL, NULL, items, &count) == S_OK) {
                for (int k = 0; k < count; k++) {
                    WORD g[64], cl[64];
                    SCRIPT_VISATTR va[64];
                    GOFFSET off[64];
                    int adv[64], ng = 0;
                    ABC abc;
                    SCRIPT_CACHE sc = NULL;
                    int from = items[k].iCharPos, n = items[k + 1].iCharPos - from;
                    if (k)
                        printf(" /");
                    if (ScriptShape(dc, &sc, t + from, n, 64, &items[k].a, g, cl, va, &ng) == S_OK &&
                        ScriptPlace(dc, &sc, g, ng, va, &items[k].a, adv, off, &abc) == S_OK)
                        for (int i = 0; i < ng; i++)
                            printf(" %d", adv[i]);
                    else
                        printf(" err");
                    ScriptFreeCache(&sc);
                }
            }
            printf("\n");
        }
        RestoreDC(dc, saved);
    }
    DeleteObject(font);
}

/* `usp1289.exe 1457 STEP..` (#1457): what Uniscribe keeps of a raster
 * face across SCRIPT_CACHEs. Each STEP is FACE,HEIGHT[,FLAGS], FACE T
 * (Terminal), S (MS Sans Serif) or E (MS Serif); FLAGS any of k (keep
 * the font: no DeleteObject), l (leak the cache: no ScriptFreeCache), p
 * (ScriptShape, ScriptPlace and ScriptTextOut of "A" and of glyph 300
 * with that cache, as round 1442 does), s (ScriptStringAnalyse of
 * "A\x2022\xe9" with no cache, ScriptStringOut and ScriptStringFree,
 * as round 1442 does), a (the same without ScriptStringOut). Each step,
 * in the order given,
 * in one process:
 *   s1457 FACE HEIGHT FLAGS hfont HANDLE tm def D first F height H
 *     wg W cmap HR G gi G
 *       (GetTextMetricsW; ScriptGetFontProperties' wgDefault with a
 *        fresh cache, ScriptGetCMap of U+4E00 with it, GetGlyphIndicesW's
 *        of U+4E00)
 */
void round57(HDC dc, int argc, char **argv) {
    for (int i = 2; i < argc; i++) {
        char face = argv[i][0], flags[16] = {0};
        int height = 0;
        if (sscanf(argv[i] + 1, ",%d,%15s", &height, flags) < 1)
            continue;
        const wchar_t *name = face == 'S' ? L"MS Sans Serif" : face == 'E' ? L"MS Serif" : L"Terminal";
        HFONT font = make(name, height);
        HGDIOBJ old = SelectObject(dc, font);
        TEXTMETRICW tm;
        GetTextMetricsW(dc, &tm);
        SCRIPT_CACHE sc = NULL;
        SCRIPT_FONTPROPERTIES fp;
        memset(&fp, 0, sizeof fp);
        fp.cBytes = sizeof fp;
        ScriptGetFontProperties(dc, &sc, &fp);
        WCHAR ch[2] = {0x4E00, 0};
        WORD g = 0xEEEE, gi = 0xEEEE;
        HRESULT hr = ScriptGetCMap(dc, &sc, ch, 1, 0, &g);
        GetGlyphIndicesW(dc, ch, 1, &gi, 0);
        printf("s1457 %c %d %s hfont %08lx tm def %u first %u height %ld wg %u cmap %08lx %u gi %u\n", face, height, flags[0] ? flags : "-",
               (unsigned long)(ULONG_PTR)font, (unsigned)tm.tmDefaultChar, (unsigned)tm.tmFirstChar, (long)tm.tmHeight,
               (unsigned)fp.wgDefault, (unsigned long)hr, (unsigned)g, (unsigned)gi);
        if (strchr(flags, 'p')) {
            WCHAR a[2] = {L'A', 0};
            SCRIPT_ITEM items[4];
            int count = 0, ng = 0, adv[8];
            WORD glyphs[8], clusters[8];
            SCRIPT_VISATTR va[8];
            GOFFSET off[8];
            ABC abc;
            if (ScriptItemize(a, 1, 4, NULL, NULL, items, &count) == S_OK &&
                ScriptShape(dc, &sc, a, 1, 8, &items[0].a, glyphs, clusters, va, &ng) == S_OK) {
                ScriptPlace(dc, &sc, glyphs, ng, va, &items[0].a, adv, off, &abc);
                ScriptTextOut(dc, &sc, 8, 8, 0, NULL, &items[0].a, NULL, 0, glyphs, ng, adv, NULL, off);
                WORD other = 300;
                ScriptPlace(dc, &sc, &other, 1, va, &items[0].a, adv, off, &abc);
                ScriptTextOut(dc, &sc, 8, 8, 0, NULL, &items[0].a, NULL, 0, &other, 1, adv, NULL, off);
            }
        }
        if (strchr(flags, 's') || strchr(flags, 'a')) {
            SCRIPT_STRING_ANALYSIS ssa = NULL;
            HRESULT hs = ScriptStringAnalyse(dc, L"A\x2022\xe9", 3, 0, -1, SSA_GLYPHS, 0, NULL, NULL, NULL, NULL, NULL, &ssa);
            if (hs == S_OK && strchr(flags, 's'))
                ScriptStringOut(ssa, 8, 8, 0, NULL, 0, 0, FALSE);
            ScriptStringFree(&ssa);
        }
        if (!strchr(flags, 'l'))
            ScriptFreeCache(&sc);
        SelectObject(dc, old);
        if (!strchr(flags, 'k'))
            DeleteObject(font);
    }
}
