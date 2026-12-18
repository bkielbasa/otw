/* USP.EXE / USP32.EXE: Uniscribe (#718) — Polish, Japanese and emoji
 * through ScriptStringAnalyse(SSA_GLYPHS | SSA_FALLBACK) and
 * ScriptStringOut, and through the item chain ScriptItemize,
 * ScriptShape, ScriptPlace and ScriptTextOut, on a 32-bit DIB section.
 *
 * For each line it prints the items (position, script, direction), the
 * glyph counts, the size, every character's CPtoX edges and XtoCP at a
 * few points, and checks what Windows guarantees: the string's width is
 * GetTextExtentPoint32W's (the same fonts, linked per character), the
 * logical widths add up to it, the last character's trailing edge is the
 * width, XtoCP past the end is the character count, and ScriptStringOut
 * draws the very pixels TextOutW draws. Then ScriptBreak, ScriptIsComplex,
 * ScriptGetProperties, ScriptLayout, ScriptGetFontProperties,
 * ScriptCacheGetHeight and ScriptFreeCache.
 *
 * OpenType shaping (#794): Arabic "\u0633\u0644\u0627\u0645" (salam) in
 * Tahoma through the item chain and in Segoe UI through
 * ScriptStringAnalyse with fallback, Latin "office" (an ffi ligature) and
 * "AV" (kerning) in Calibri, "a" and "A" with a combining acute (GPOS
 * mark-to-base) in Verdana; each item's glyph ids, clusters, advances and
 * offsets printed; then ScriptGetFontScriptTags, ScriptGetFontFeatureTags,
 * ScriptSubstituteSingleGlyph, ScriptGetFontAlternateGlyphs,
 * ScriptShapeOpenType and ScriptPlaceOpenType with a feature turned off.
 *
 * It saves the picture as USP10.BMP beside itself (top: ScriptStringOut
 * with fallback fonts; then the item chain in the DC's font alone, a
 * character it lacks drawn as the default glyph; then the OpenType rows).
 * Below them (#795): an "&File" menu string in each SSA_HOTKEY mode
 * (DrawTextW's prefix underline), SSA_FIT to a wider and a narrower
 * width, the caller's piDx, SSA_DZWG, numbers beside Hebrew at bidi
 * level 2, fOverrideDirection, fDigitSubstitute's Arabic digits, and the
 * System raster font, measured and drawn as TextOutW and DrawTextW.
 * Exit code: the number of failed checks; each prints a FAIL line.
 */
#include <windows.h>
#include <usp10.h>
#include <stdio.h>
#include <string.h>

static int checks, failures;

static void check(int ok, const char *what, int line) {
    checks++;
    if (!ok) {
        failures++;
        printf("FAIL line %d: %s\n", line, what);
    }
}

static const WCHAR *lines[] = {
    L"Zażółć gęślą jaźń",
    L"日本語のテキスト",
    L"Emoji \xD83D\xDE00\xD83D\xDC4D ok",
    L"Żółw 漢字 \xD83D\xDE00",
};
#define LINES (sizeof lines / sizeof lines[0])
#define W 640
#define H 820

static DWORD *bits_a, *bits_b;

static HDC dib(DWORD **bits) {
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -H;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)bits, 0, 0);
    SelectObject(dc, bmp);
    PatBlt(dc, 0, 0, W, H, WHITENESS);
    SetBkMode(dc, TRANSPARENT);
    return dc;
}

static void save(const char *path, const DWORD *bits) {
    BITMAPFILEHEADER fh = {0};
    BITMAPINFOHEADER ih = {0};
    ih.biSize = sizeof ih;
    ih.biWidth = W;
    ih.biHeight = -H;
    ih.biPlanes = 1;
    ih.biBitCount = 32;
    fh.bfType = 0x4D42;
    fh.bfOffBits = sizeof fh + sizeof ih;
    fh.bfSize = fh.bfOffBits + W * H * 4;
    FILE *f = fopen(path, "wb");
    if (!f)
        return;
    fwrite(&fh, sizeof fh, 1, f);
    fwrite(&ih, sizeof ih, 1, f);
    fwrite(bits, 4, W * H, f);
    fclose(f);
}

/* The rows y..y+h of both pictures alike. */
static int same_rows(int y, int h) {
    return memcmp(bits_a + y * W, bits_b + y * W, (size_t)h * W * 4) == 0;
}

static void string_line(HDC dc, HDC ref, int i, int y) {
    const WCHAR *s = lines[i];
    int n = lstrlenW(s);
    SCRIPT_STRING_ANALYSIS ssa = 0;
    HRESULT hr = ScriptStringAnalyse(dc, s, n, n * 2 + 16, -1, SSA_GLYPHS | SSA_FALLBACK, 0, 0, 0, 0, 0, 0, &ssa);
    printf("line %d: ScriptStringAnalyse hr=%08lx\n", i, hr);
    check(hr == S_OK && ssa, "ScriptStringAnalyse", i);
    if (hr != S_OK)
        return;
    const SIZE *size = ScriptString_pSize(ssa);
    const int *out = ScriptString_pcOutChars(ssa);
    SIZE ext;
    GetTextExtentPoint32W(ref, s, n, &ext);
    printf("line %d: size %ldx%ld, out chars %d, GetTextExtentPoint32W %ldx%ld\n", i, size->cx, size->cy, *out, ext.cx, ext.cy);
    check(size->cx == ext.cx, "width is GetTextExtentPoint32W's", i);
    check(*out == n, "pcOutChars", i);
    printf("line %d: CPtoX", i);
    int last = -1, monotonic = 1;
    for (int cp = 0; cp < n; cp++) {
        int lead = 0, trail = 0;
        ScriptStringCPtoX(ssa, cp, FALSE, &lead);
        ScriptStringCPtoX(ssa, cp, TRUE, &trail);
        printf(" %d:%d-%d", cp, lead, trail);
        if (lead < last || trail < lead)
            monotonic = 0;
        last = lead;
        if (cp == n - 1)
            check(trail == size->cx, "last trailing edge is the width", i);
    }
    printf("\n");
    check(monotonic, "CPtoX grows left to right", i);
    int xs[] = {-1, 0, size->cx / 2, size->cx - 1, size->cx, size->cx + 5};
    printf("line %d: XtoCP", i);
    for (int k = 0; k < 6; k++) {
        int cp = 0, trailing = 0;
        ScriptStringXtoCP(ssa, xs[k], &cp, &trailing);
        printf(" %d->%d,%d", xs[k], cp, trailing);
        if (k == 0)
            check(cp == -1 && trailing == 1, "XtoCP before the start", i);
        if (k == 4)
            check(cp == n && trailing == 0, "XtoCP past the end", i);
    }
    printf("\n");
    int widths[64] = {0}, sum = 0;
    ScriptStringGetLogicalWidths(ssa, widths);
    for (int k = 0; k < n; k++)
        sum += widths[k];
    check(sum == size->cx, "logical widths add up to the width", i);
    ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
    TextOutW(ref, 10, y, s, n);
    int same = same_rows(y, 30);
    printf("line %d: ScriptStringOut %s TextOutW\n", i, same ? "draws as" : "differs from");
    check(same, "ScriptStringOut draws TextOutW's pixels", i);
    check(ScriptStringFree(&ssa) == S_OK, "ScriptStringFree", i);
}

static void chain_line(HDC dc, HDC ref, int i, int y) {
    const WCHAR *s = lines[i];
    int n = lstrlenW(s), count = 0;
    SCRIPT_ITEM items[32];
    HRESULT hr = ScriptItemize(s, n, 32, 0, 0, items, &count);
    check(hr == S_OK, "ScriptItemize", i);
    printf("line %d: %d items:", i, count);
    for (int k = 0; k < count; k++)
        printf(" [%d script %d%s]", items[k].iCharPos, items[k].a.eScript, items[k].a.fRTL ? " rtl" : "");
    printf("\n");
    check(items[count].iCharPos == n, "the item after the last", i);
    SCRIPT_CACHE sc = 0;
    int x = 10, total = 0, glyph_total = 0, missing = 0;
    for (int k = 0; k < count; k++) {
        int start = items[k].iCharPos, len = items[k + 1].iCharPos - start;
        WORD glyphs[128], clusters[64];
        SCRIPT_VISATTR va[128];
        int ng = 0, adv[128];
        GOFFSET off[128];
        ABC abc;
        hr = ScriptShape(dc, &sc, s + start, len, 128, &items[k].a, glyphs, clusters, va, &ng);
        printf("line %d item %d: ScriptShape hr=%08lx glyphs %d:", i, k, hr, ng);
        for (int g = 0; g < ng; g++) {
            printf(" %u", glyphs[g]);
            missing += glyphs[g] == 0;
        }
        printf("\n");
        if (FAILED(hr))
            continue;
        hr = ScriptPlace(dc, &sc, glyphs, ng, va, &items[k].a, adv, off, &abc);
        check(hr == S_OK, "ScriptPlace", i);
        int w = 0;
        for (int g = 0; g < ng; g++)
            w += adv[g];
        check(w == abc.abcA + (int)abc.abcB + abc.abcC, "advances add up to the ABC", i);
        int cpx = 0, cp = 0, tr = 0;
        ScriptCPtoX(len - 1, TRUE, len, ng, clusters, va, adv, &items[k].a, &cpx);
        check(cpx == w, "ScriptCPtoX of the run's end", i);
        ScriptXtoCP(w, len, ng, clusters, va, adv, &items[k].a, &cp, &tr);
        check(cp == len && tr == 0, "ScriptXtoCP past the run", i);
        hr = ScriptTextOut(dc, &sc, x, y, 0, 0, &items[k].a, 0, 0, glyphs, ng, adv, 0, off);
        check(hr == S_OK, "ScriptTextOut", i);
        x += w;
        total += w;
        glyph_total += ng;
    }
    printf("line %d: chain glyphs %d, default glyphs %d, width %d\n", i, glyph_total, missing, total);
    if (i == 0) {
        /* Polish: Segoe UI has every letter: the chain's width is
         * GetTextExtentPoint32W's, and its pixels TextOutW's. */
        SIZE ext;
        GetTextExtentPoint32W(ref, s, n, &ext);
        check(total == ext.cx && missing == 0, "Polish chain width is GetTextExtentPoint32W's", i);
        TextOutW(ref, 10, y, s, n);
        check(same_rows(y, 30), "ScriptTextOut draws TextOutW's pixels", i);
    }
    if (i == 1)
        check(missing > 0, "Japanese without fallback: default glyphs", i);
    LONG height = 0;
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    check(ScriptCacheGetHeight(dc, &sc, &height) == S_OK && height == tm.tmHeight, "ScriptCacheGetHeight", i);
    SCRIPT_FONTPROPERTIES fp = {sizeof fp};
    check(ScriptGetFontProperties(dc, &sc, &fp) == S_OK && fp.wgDefault == 0, "ScriptGetFontProperties", i);
    ScriptFreeCache(&sc);
    check(sc == 0, "ScriptFreeCache", i);
}

/* A line through ScriptItemize, ScriptShape, ScriptPlace and
 * ScriptTextOut in `font`, every item's glyphs, clusters, advances and
 * offsets printed. The glyph count of the last item. */
static int ot_line(HDC dc, HFONT font, const WCHAR *s, int y, const char *what) {
    int n = lstrlenW(s), count = 0, last = 0;
    SCRIPT_ITEM items[16];
    HGDIOBJ old = SelectObject(dc, font);
    check(ScriptItemize(s, n, 16, 0, 0, items, &count) == S_OK, what, -2);
    SCRIPT_CACHE sc = 0;
    int x = 10;
    for (int k = 0; k < count; k++) {
        int start = items[k].iCharPos, len = items[k + 1].iCharPos - start;
        WORD glyphs[64], clusters[64];
        SCRIPT_VISATTR va[64];
        int ng = 0, adv[64];
        GOFFSET off[64];
        ABC abc;
        HRESULT hr = ScriptShape(dc, &sc, s + start, len, 64, &items[k].a, glyphs, clusters, va, &ng);
        printf("%s item %d: script %d%s ScriptShape hr=%08lx glyphs", what, k, items[k].a.eScript, items[k].a.fRTL ? " rtl" : "", hr);
        for (int g = 0; g < ng; g++)
            printf(" %u", glyphs[g]);
        printf(" clusters");
        for (int c = 0; c < len; c++)
            printf(" %u", clusters[c]);
        if (FAILED(hr)) {
            printf("\n");
            continue;
        }
        hr = ScriptPlace(dc, &sc, glyphs, ng, va, &items[k].a, adv, off, &abc);
        printf(" advances");
        for (int g = 0; g < ng; g++)
            printf(" %d", adv[g]);
        printf(" offsets");
        for (int g = 0; g < ng; g++)
            printf(" %ld,%ld", (long)off[g].du, (long)off[g].dv);
        printf("\n");
        check(hr == S_OK, "ScriptPlace", -2);
        check(ScriptTextOut(dc, &sc, x, y, 0, 0, &items[k].a, 0, 0, glyphs, ng, adv, 0, off) == S_OK, "ScriptTextOut", -2);
        for (int g = 0; g < ng; g++)
            x += adv[g];
        last = ng;
    }
    ScriptFreeCache(&sc);
    SelectObject(dc, old);
    return last;
}

static HFONT font_of(const WCHAR *face, int height) {
    return CreateFontW(-height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, face);
}

static void opentype(HDC dc) {
    static const WCHAR salam[] = L"\x0633\x0644\x0627\x0645";
    HFONT tahoma = font_of(L"Tahoma", 32), segoe = font_of(L"Segoe UI", 32), calibri = font_of(L"Calibri", 32), verdana = font_of(L"Verdana", 32);
    /* The DC's own font, put back before these are deleted. */
    HGDIOBJ old = GetCurrentObject(dc, OBJ_FONT);
    /* Salam: seen, lam and alef joined, lam-alef one ligature: 3 glyphs. */
    int ng = ot_line(dc, tahoma, salam, 300, "salam Tahoma");
    check(ng == 3, "salam in Tahoma is three glyphs (lam-alef)", -2);
    /* The same through ScriptStringAnalyse with fallback fonts. */
    SelectObject(dc, segoe);
    SCRIPT_STRING_ANALYSIS ssa = 0;
    HRESULT hr = ScriptStringAnalyse(dc, salam, 4, 32, -1, SSA_GLYPHS | SSA_FALLBACK, 0, 0, 0, 0, 0, 0, &ssa);
    check(hr == S_OK, "ScriptStringAnalyse(salam)", -2);
    if (hr == S_OK) {
        const SIZE *size = ScriptString_pSize(ssa);
        int widths[4] = {0}, sum = 0;
        ScriptStringGetLogicalWidths(ssa, widths);
        for (int k = 0; k < 4; k++)
            sum += widths[k];
        printf("salam Segoe UI string: size %ldx%ld, logical widths %d %d %d %d\n", size->cx, size->cy, widths[0], widths[1], widths[2], widths[3]);
        check(sum == size->cx, "salam's logical widths add up", -2);
        ScriptStringOut(ssa, 10, 340, 0, 0, 0, 0, FALSE);
        ScriptStringFree(&ssa);
    }
    /* Without fallback, in Segoe UI alone (OTW's Selawik has no Arabic). */
    {
        SCRIPT_ITEM items[4];
        int count = 0, n = 0;
        WORD glyphs[16], clusters[16];
        SCRIPT_VISATTR va[16];
        SCRIPT_CACHE sc = 0;
        ScriptItemize(salam, 4, 4, 0, 0, items, &count);
        hr = ScriptShape(dc, &sc, salam, 4, 16, &items[0].a, glyphs, clusters, va, &n);
        printf("salam Segoe UI ScriptShape hr=%08lx\n", hr);
        ScriptFreeCache(&sc);
    }
    /* Latin: office (ffi), AV kerned; a and A with a combining acute. */
    ot_line(dc, calibri, L"office AV", 380, "latin Calibri");
    ot_line(dc, verdana, L"a\x0301 A\x0301", 420, "acute Verdana");
    /* The tag calls, on Tahoma. */
    SelectObject(dc, tahoma);
    SCRIPT_CACHE sc = 0;
    OPENTYPE_TAG tags[64];
    int ntags = 0;
    hr = ScriptGetFontScriptTags(dc, &sc, 0, 64, tags, &ntags);
    printf("Tahoma ScriptGetFontScriptTags hr=%08lx:", hr);
    for (int k = 0; k < ntags && k < 64; k++)
        printf(" %.4s", (char *)&tags[k]);
    printf("\n");
    check(hr == S_OK && ntags > 0, "ScriptGetFontScriptTags", -2);
    OPENTYPE_TAG arab = 'a' | 'r' << 8 | 'a' << 16 | 'b' << 24, init = 'i' | 'n' << 8 | 'i' << 16 | 't' << 24;
    hr = ScriptGetFontFeatureTags(dc, &sc, 0, arab, 0, 64, tags, &ntags);
    printf("Tahoma arab ScriptGetFontFeatureTags hr=%08lx:", hr);
    for (int k = 0; k < ntags && k < 64; k++)
        printf(" %.4s", (char *)&tags[k]);
    printf("\n");
    WORD seen = 0, out = 0, alts[8];
    int nalts = 0;
    ScriptGetCMap(dc, &sc, salam, 1, 0, &seen);
    hr = ScriptSubstituteSingleGlyph(dc, &sc, 0, arab, 0, init, 1, seen, &out);
    printf("Tahoma seen %u init -> %u hr=%08lx\n", seen, out, hr);
    check(hr == S_OK && out != seen, "ScriptSubstituteSingleGlyph init", -2);
    hr = ScriptGetFontAlternateGlyphs(dc, &sc, 0, arab, 0, init, seen, 8, alts, &nalts);
    printf("Tahoma seen init alternates hr=%08lx count %d first %u\n", hr, nalts, nalts > 0 ? alts[0] : 0);
    ScriptFreeCache(&sc);
    /* ScriptShapeOpenType with liga off, ScriptPlaceOpenType with kern
     * off, in Calibri. */
    SelectObject(dc, calibri);
    {
        static const WCHAR office[] = L"office";
        SCRIPT_ITEM items[4];
        int count = 0, n = 0;
        ScriptItemize(office, 6, 4, 0, 0, items, &count);
        OPENTYPE_FEATURE_RECORD off_liga = {'l' | 'i' << 8 | 'g' << 16 | 'a' << 24, 0};
        TEXTRANGE_PROPERTIES range = {&off_liga, 1};
        TEXTRANGE_PROPERTIES *ranges[1] = {&range};
        int lengths[1] = {6};
        WORD glyphs[16], clusters[16];
        SCRIPT_CHARPROP cp[16];
        SCRIPT_GLYPHPROP gp[16];
        hr = ScriptShapeOpenType(dc, &sc, &items[0].a, 0, 0, lengths, ranges, 1, office, 6, 16, clusters, cp, glyphs, gp, &n);
        printf("office ScriptShapeOpenType liga off hr=%08lx glyphs %d\n", hr, n);
        check(hr == S_OK && n == 6, "liga off: a glyph per letter", -2);
        static const WCHAR av[] = L"AV";
        OPENTYPE_FEATURE_RECORD off_kern = {'k' | 'e' << 8 | 'r' << 16 | 'n' << 24, 0};
        TEXTRANGE_PROPERTIES krange = {&off_kern, 1};
        TEXTRANGE_PROPERTIES *kranges[1] = {&krange};
        int klen[1] = {2}, adv[4];
        GOFFSET goff[4];
        ABC abc;
        hr = ScriptShapeOpenType(dc, &sc, &items[0].a, 0, 0, 0, 0, 0, av, 2, 16, clusters, cp, glyphs, gp, &n);
        hr = ScriptPlaceOpenType(dc, &sc, &items[0].a, 0, 0, klen, kranges, 1, av, clusters, cp, 2, glyphs, gp, n, adv, goff, &abc);
        printf("AV ScriptPlaceOpenType kern off hr=%08lx advances %d %d\n", hr, adv[0], adv[1]);
        ScriptFreeCache(&sc);
    }
    SelectObject(dc, old);
    DeleteObject(tahoma);
    DeleteObject(segoe);
    DeleteObject(calibri);
    DeleteObject(verdana);
}

static void helpers(void) {
    SCRIPT_LOGATTR la[16];
    const WCHAR *hw = L"Hello world";
    SCRIPT_ANALYSIS sa = {0};
    check(ScriptBreak(hw, 11, &sa, la) == S_OK, "ScriptBreak", -1);
    printf("ScriptBreak(\"Hello world\"): soft %d%d white %d\n", la[5].fSoftBreak, la[6].fSoftBreak, la[5].fWhiteSpace);
    check(!la[5].fSoftBreak && la[6].fSoftBreak && la[5].fWhiteSpace && la[6].fWordStop, "a break after the space", -1);
    check(ScriptIsComplex(L"Zażółć", 6, SIC_COMPLEX) == S_FALSE, "Polish is not complex", -1);
    check(ScriptIsComplex(L"\x05e9\x05dc\x05d5\x05dd", 4, SIC_COMPLEX) == S_OK, "Hebrew is complex", -1);
    const SCRIPT_PROPERTIES **props = 0;
    int nprops = 0;
    check(ScriptGetProperties(&props, &nprops) == S_OK && nprops > 10 && props && props[0], "ScriptGetProperties", -1);
    printf("ScriptGetProperties: %d scripts\n", nprops);
    BYTE levels[] = {0, 1, 1, 0};
    int v2l[4], l2v[4];
    check(ScriptLayout(4, levels, v2l, l2v) == S_OK && v2l[1] == 2 && v2l[2] == 1 && l2v[0] == 0, "ScriptLayout", -1);
    SCRIPT_DIGITSUBSTITUTE sds;
    check(ScriptRecordDigitSubstitution(0x409, &sds) == S_OK && sds.DigitSubstitute == SCRIPT_DIGITSUBSTITUTE_NONE, "ScriptRecordDigitSubstitution", -1);
    SCRIPT_CONTROL control = {0};
    SCRIPT_STATE state = {0};
    check(ScriptApplyDigitSubstitution(&sds, &control, &state) == S_OK, "ScriptApplyDigitSubstitution", -1);
}

/* A string's analysis on `dc` with these flags, the caller's control,
 * state and widths; its size printed. */
static SCRIPT_STRING_ANALYSIS analyse(HDC dc, const WCHAR *s, DWORD flags, int width, SCRIPT_CONTROL *control, SCRIPT_STATE *state, const int *dx, const char *what) {
    int n = lstrlenW(s);
    SCRIPT_STRING_ANALYSIS ssa = 0;
    HRESULT hr = ScriptStringAnalyse(dc, s, n, n * 2 + 16, -1, SSA_GLYPHS | flags, width, control, state, dx, 0, 0, &ssa);
    check(hr == S_OK && ssa, what, -1);
    if (hr != S_OK)
        return 0;
    const SIZE *size = ScriptString_pSize(ssa);
    int widths[64] = {0};
    ScriptStringGetLogicalWidths(ssa, widths);
    printf("%s: hr=%08lx size %ldx%ld out chars %d widths", what, hr, size->cx, size->cy, *ScriptString_pcOutChars(ssa));
    for (int k = 0; k < n && k < 64; k++)
        printf(" %d", widths[k]);
    printf("\n");
    return ssa;
}

static int width_of(SCRIPT_STRING_ANALYSIS ssa) {
    return ssa ? ScriptString_pSize(ssa)->cx : -1;
}

static int extent(HDC dc, const WCHAR *s) {
    SIZE ext;
    GetTextExtentPoint32W(dc, s, lstrlenW(s), &ext);
    return ext.cx;
}

/* Rows y..y+h of the first picture with any ink (not white). */
static int inked_rows(int y, int h) {
    int rows = 0;
    for (int r = y; r < y + h; r++)
        for (int c = 0; c < W; c++)
            if ((bits_a[r * W + c] & 0xFFFFFF) != 0xFFFFFF) {
                rows++;
                break;
            }
    return rows;
}

/* SSA_HOTKEY, SSA_HIDEHOTKEY and SSA_HOTKEYONLY on a menu string, SSA_FIT
 * to a wider and a narrower width, the caller's piDx, SSA_DZWG, numbers
 * at bidi level 2, fOverrideDirection and fDigitSubstitute, and the
 * System raster font. */
static void controls(HDC dc, HDC ref, int y) {
    RECT r;
    /* "&File": the '&' hidden, the F underlined as DrawText underlines it. */
    static const DWORD modes[] = {0, SSA_HOTKEY, SSA_HIDEHOTKEY, SSA_HOTKEYONLY};
    static const char *names[] = {"none", "SSA_HOTKEY", "SSA_HIDEHOTKEY", "SSA_HOTKEYONLY"};
    int file = extent(ref, L"File"), amp_file = extent(ref, L"&File");
    for (int m = 0; m < 4; m++) {
        char what[64];
        sprintf(what, "hotkey %s", names[m]);
        SCRIPT_STRING_ANALYSIS ssa = analyse(dc, L"&File", modes[m], 0, 0, 0, 0, what);
        if (!ssa)
            continue;
        int cx = width_of(ssa), x0 = 0, x1 = 0;
        ScriptStringCPtoX(ssa, 1, FALSE, &x0);
        ScriptStringCPtoX(ssa, 1, TRUE, &x1);
        printf("%s: F at %d-%d\n", what, x0, x1);
        check(cx == (m ? file : amp_file), m ? "a hotkey string is as wide as the text without '&'" : "without SSA_HOTKEY the '&' is drawn", -1);
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        if (m == 1) {
            SetRect(&r, 10, y, 300, y + 30);
            DrawTextW(ref, L"&File", -1, &r, DT_SINGLELINE | DT_NOCLIP | DT_LEFT | DT_TOP);
            int same = same_rows(y, 30);
            printf("%s %s DrawTextW\n", what, same ? "draws as" : "differs from");
            check(same, "SSA_HOTKEY draws DrawTextW's prefix underline", -1);
        } else if (m == 2) {
            TextOutW(ref, 10, y, L"File", 4);
            int same = same_rows(y, 30);
            printf("%s %s TextOutW of File\n", what, same ? "draws as" : "differs from");
            check(same, "SSA_HIDEHOTKEY draws the text without '&'", -1);
        } else if (m == 3) {
            int rows = inked_rows(y, 30);
            printf("%s: %d inked rows\n", what, rows);
            check(rows >= 1 && rows <= 2, "SSA_HOTKEYONLY draws the underline alone", -1);
        } else {
            TextOutW(ref, 10, y, L"&File", 5);
        }
        ScriptStringFree(&ssa);
        y += 30;
    }
    /* SSA_FIT: justified to 40 pixels more, and to 10 less. */
    const WCHAR *fit = L"Fit this line";
    int natural = extent(ref, fit);
    SCRIPT_STRING_ANALYSIS ssa = analyse(dc, fit, SSA_FIT, natural + 40, 0, 0, 0, "SSA_FIT wide");
    check(width_of(ssa) == natural + 40, "SSA_FIT widens to iReqWidth", -1);
    if (ssa) {
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        ScriptStringFree(&ssa);
    }
    y += 30;
    ssa = analyse(dc, fit, SSA_FIT, natural - 10, 0, 0, 0, "SSA_FIT narrow");
    check(width_of(ssa) == natural - 10, "SSA_FIT narrows to iReqWidth", -1);
    if (ssa) {
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        ScriptStringFree(&ssa);
    }
    y += 30;
    /* piDx: the caller's logical widths. */
    static const int given[] = {20, 30, 40};
    ssa = analyse(dc, L"abc", 0, 0, 0, 0, given, "piDx 20 30 40");
    if (ssa) {
        int widths[3] = {0}, x = 0;
        ScriptStringGetLogicalWidths(ssa, widths);
        ScriptStringCPtoX(ssa, 2, FALSE, &x);
        check(width_of(ssa) == 90 && widths[0] == 20 && widths[1] == 30 && widths[2] == 40 && x == 50, "piDx gives the widths", -1);
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        ScriptStringFree(&ssa);
    }
    y += 30;
    /* SSA_DZWG: a zero-width joiner shown. */
    ssa = analyse(dc, L"a\x200d" L"b", 0, 0, 0, 0, 0, "ZWJ");
    int plain = width_of(ssa);
    ScriptStringFree(&ssa);
    ssa = analyse(dc, L"a\x200d" L"b", SSA_DZWG, 0, 0, 0, 0, "ZWJ SSA_DZWG");
    printf("SSA_DZWG: %d without, %d with\n", plain, width_of(ssa));
    check(plain == extent(ref, L"ab"), "a joiner has no width", -1);
    ScriptStringFree(&ssa);
    /* The item chain's controls: numbers at level 2 beside Hebrew,
     * fOverrideDirection, fDigitSubstitute in Arabic. */
    SCRIPT_ITEM items[16];
    SCRIPT_CONTROL control = {0};
    SCRIPT_STATE state = {0};
    int count = 0;
    const WCHAR *heb = L"\x05e9 123.";
    struct { SCRIPT_CONTROL *c; SCRIPT_STATE *s; const char *what; } runs[] = {
        {0, 0, "no control"}, {&control, &state, "control"}, {&control, &state, "override"}};
    for (int k = 0; k < 3; k++) {
        if (k == 2)
            state.fOverrideDirection = 1;
        ScriptItemize(heb, 6, 16, runs[k].c, runs[k].s, items, &count);
        printf("items of hebrew 123. (%s):", runs[k].what);
        for (int i = 0; i < count; i++)
            printf(" [%d script %d level %d rtl %d layoutrtl %d override %d]", items[i].iCharPos, items[i].a.eScript, items[i].a.s.uBidiLevel,
                   items[i].a.fRTL, items[i].a.fLayoutRTL, items[i].a.s.fOverrideDirection);
        printf("\n");
        if (k == 1)
            check(count == 3 && items[1].iCharPos == 2 && items[1].a.s.uBidiLevel == 2 && !items[1].a.fRTL && items[1].a.fLayoutRTL &&
                  items[2].a.s.uBidiLevel == 0, "numbers beside Hebrew at level 2", -1);
        if (k == 2)
            check(count == 3 && items[0].a.s.uBidiLevel == 0 && !items[0].a.fRTL && items[0].a.s.fOverrideDirection && items[1].a.fLayoutRTL,
                  "fOverrideDirection keeps the paragraph's level", -1);
    }
    state.fOverrideDirection = 0;
    control.uDefaultLanguage = LANG_ARABIC;
    state.fDigitSubstitute = 1;
    ScriptItemize(L"abc 123", 7, 16, &control, &state, items, &count);
    printf("items of abc 123 (Arabic digits):");
    for (int i = 0; i < count; i++)
        printf(" [%d script %d level %d digitsubst %d]", items[i].iCharPos, items[i].a.eScript, items[i].a.s.uBidiLevel, items[i].a.s.fDigitSubstitute);
    printf("\n");
    if (count == 2) {
        SCRIPT_CACHE sc = 0;
        WORD glyphs[8], clusters[8], cmap[3];
        SCRIPT_VISATTR va[8];
        int ng = 0;
        HRESULT hr = ScriptShape(dc, &sc, L"123", 3, 8, &items[1].a, glyphs, clusters, va, &ng);
        ScriptGetCMap(dc, &sc, L"\x0661\x0662\x0663", 3, 0, cmap);
        printf("Arabic digits: ScriptShape hr=%08lx glyphs %u %u %u, cmap of U+0661.. %u %u %u\n", hr, glyphs[0], glyphs[1], glyphs[2], cmap[0], cmap[1], cmap[2]);
        check(hr == S_OK && glyphs[0] == cmap[0] && glyphs[2] == cmap[2], "fDigitSubstitute shapes Arabic digits", -1);
        ScriptFreeCache(&sc);
    }
    ssa = analyse(dc, L"abc 123", SSA_FALLBACK, 0, &control, &state, 0, "abc 123 with Arabic digits");
    if (ssa) {
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        ScriptStringFree(&ssa);
    }
    y += 30;
    /* The System raster font: measured and drawn as TextOutW. */
    HGDIOBJ old_a = SelectObject(dc, GetStockObject(SYSTEM_FONT)), old_b = SelectObject(ref, GetStockObject(SYSTEM_FONT));
    const WCHAR *sys = L"System font &Ok";
    ssa = analyse(dc, sys, 0, 0, 0, 0, 0, "System font");
    TEXTMETRICW tm;
    GetTextMetricsW(ref, &tm);
    check(width_of(ssa) == extent(ref, sys) && ssa && ScriptString_pSize(ssa)->cy == tm.tmHeight, "the System font is measured as GetTextExtentPoint32W", -1);
    if (ssa) {
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        TextOutW(ref, 10, y, sys, lstrlenW(sys));
        int same = same_rows(y, 30);
        printf("System font: ScriptStringOut %s TextOutW\n", same ? "draws as" : "differs from");
        check(same, "the System font draws TextOutW's pixels", -1);
        ScriptStringFree(&ssa);
    }
    y += 30;
    ssa = analyse(dc, sys, SSA_HOTKEY, 0, 0, 0, 0, "System font SSA_HOTKEY");
    if (ssa) {
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        SetRect(&r, 10, y, 400, y + 30);
        DrawTextW(ref, sys, -1, &r, DT_SINGLELINE | DT_NOCLIP | DT_LEFT | DT_TOP);
        int same = same_rows(y, 30);
        printf("System font SSA_HOTKEY %s DrawTextW\n", same ? "draws as" : "differs from");
        check(same, "the System font's hotkey draws as DrawTextW", -1);
        ScriptStringFree(&ssa);
    }
    SelectObject(dc, old_a);
    SelectObject(ref, old_b);
}

int main(void) {
    printf("pointer size %d\n", (int)sizeof(void *));
    HDC a = dib(&bits_a), b = dib(&bits_b);
    HFONT font = CreateFontW(-20, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Segoe UI");
    SelectObject(a, font);
    SelectObject(b, font);
    for (int i = 0; i < (int)LINES; i++)
        string_line(a, b, i, 6 + i * 34);
    for (int i = 0; i < (int)LINES; i++)
        chain_line(a, b, i, 156 + i * 34);
    helpers();
    opentype(a);
    controls(a, b, 480);
    save("USP10.BMP", bits_a);
    printf("%d checks, %d failed\n", checks, failures);
    return failures;
}
