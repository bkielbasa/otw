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
