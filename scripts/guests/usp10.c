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
 * DejaVu Sans through the item chain and in Segoe UI through
 * ScriptStringAnalyse with fallback, Latin "office" (an ffi ligature) and
 * "AV" (kerning) in Carlito, "a" and "A" with a combining acute (GPOS
 * mark-to-base) in DejaVu Sans; each item's glyph ids, clusters, advances and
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
 * Then (#799): items through embeddings, overrides and isolates
 * (RLE/RLO/RLI/FSI ... PDF/PDI), fNeutralOverride, fNumericOverride,
 * fInvertPreBoundDir and fLinkStringBefore/After; ScriptShape's
 * fInhibitSymSwap, fInhibitLigate, fDisplayZWG and fCharShape;
 * ScriptBreak by its item's script; pbInClass; SSA_GCP and SSA_LAYOUTRTL;
 * SSA_METAFILE on a memory DC and on a metafile DC (its EXTTEXTOUTW
 * records counted); the item
 * chain on the System raster font; and fDigitSubstitute in DejaVu Sans,
 * which has the Arabic-Indic digits.
 * At the bottom (#798): GDI's own text of complex scripts, as Windows'
 * language pack hands it to Uniscribe: TextOutW of Arabic and Hebrew in
 * DejaVu Sans draws ScriptStringOut's pixels and GetTextExtentPoint32W
 * measures its width, DrawTextW draws as TextOutW, and
 * ExtTextOutW(ETO_IGNORELANGUAGE) draws the letters unshaped.
 * Last (#806, #807): Hebrew with "(abc)" and "[x(y)z]" and UAX #9's
 * "ARABIC book(s)" in a right-to-left paragraph, itemized and drawn with
 * the bracket pairs (rule N0) and with fUseStandardBidi; fArabicNumContext
 * on "12$" and with fContextDigits on "12 ab 34" in DejaVu Sans.
 * Below them (#809, #810): DrawTextW with DT_RTLREADING of Hebrew and
 * Arabic against TextOutW after SetTextAlign(TA_RTLREADING) (and with
 * DT_RIGHT); GetCharacterPlacementW(GCP_REORDER | GCP_GLYPHSHAPE |
 * GCP_LIGATE) of salam, its outputs printed and its glyphs drawn with
 * ExtTextOutW(ETO_GLYPH_INDEX) against TextOutW; ExtTextOutW with
 * ETO_PDY pairs against lpDx; and ScriptStringOut of Arabic on the System
 * raster font against TextOutW.
 * Last (#819, #820): GetCharacterPlacementW with GCP_CLASSIN (preset
 * classes, GCPCLASS_PREBOUNDRTL) against ScriptStringAnalyse's pbInClass
 * and ScriptStringCPtoX; GCP_GLYPHSHAPE without GCP_REORDER of salam
 * in display order against the reordered call's glyphs; GCP_JUSTIFY with
 * GCP_MAXEXTENT of Hebrew and Latin with a trailing space; a Hebrew point
 * with and without GCP_DIACRITIC; DrawTextW's prefix underline of
 * "&shalom" (DejaVu Sans, with and without DT_RTLREADING, and the System
 * font) under shin, the rightmost glyph; and ExtTextOutW(ETO_PDY) on the
 * System font with a rise after the second character.
 * Then (#816, #817): bidi controls in TextOutW, and a right-to-left
 * paragraph of Latin text alone, in DejaVu Sans and on the System font.
 * Then (#853, #850, #852): DrawTextW of Latin text is Uniscribe's line,
 * kerned and ligated, where TextOutW's is not; a hidden prefix does not
 * part the letters around it (kerning, a ligature) and is one more
 * character of the cluster after it; the underline inside a ligature
 * and a marked cluster; ScriptStringCPtoX and ScriptStringXtoCP inside
 * clusters (shared in Arabic and a Latin ligature, whole in Hebrew); a
 * mark's fZeroWidth and fDiacritic; and GetCharacterPlacementW on the
 * System font (the characters it lacks blank and of no width); and
 * (#851) the items of signs beside numbers and of substituted digits.
 * Last (#865, #869, #867, #868): ScriptJustify past the blanks' limit
 * against the measured rule written out here, over made-up lines too,
 * and GCP_JUSTIFY on the System font by the same rule; a letter and its
 * mark as the precomposed glyph in GetCharacterPlacementW on the System
 * font; fNumericOverride's items; and the items of letters with a
 * combining mark.
 * The fonts with glyph numbers printed (DejaVu Sans, Carlito) are OTW's
 * own files, loaded from beside the program, so that Windows
 * (scripts/windows-oracle/guests.py) and OTW shape the same fonts; every
 * check is what Windows does (#829, run on Windows by the oracle).
 * Exit code: the number of failed checks; each prints a FAIL line.
 *
 * A program to run by hand (`otw-vm --run`) and on Windows. OTW's tests
 * hold its strings, tables and Windows' answers without it: the
 * usp_guest_* tests of crates/otw-win32-dwrite/src/win32/usp10/usp_guest_tests.rs
 * and, check by check, the other tests there and in tests.rs,
 * state_tests.rs and opentype_tests.rs beside it.
 */
#include <windows.h>
#include <usp10.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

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
#define H 2400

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
    /* A line with a character the font lacks is in fallback fonts, which
     * Uniscribe and GDI's font linking choose each their own way on
     * Windows: printed, not checked. */
    WORD have[64];
    int own = GetGlyphIndicesW(ref, s, n, have, GGI_MARK_NONEXISTING_GLYPHS) == (DWORD)n;
    for (int k = 0; k < n && own; k++)
        own = have[k] != 0xFFFF && !(s[k] >= 0xD800 && s[k] < 0xE000);
    printf("line %d: size %ldx%ld, out chars %d, GetTextExtentPoint32W %ldx%ld%s\n", i, size->cx, size->cy, *out, ext.cx, ext.cy, own ? "" : " (fallback fonts)");
    if (own)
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
    if (own)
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
        printf(" [%d%s]", items[k].iCharPos, items[k].a.fRTL ? " rtl" : "");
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
        printf("%s item %d:%s ScriptShape hr=%08lx glyphs", what, k, items[k].a.fRTL ? " rtl" : "", hr);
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
    HFONT tahoma = font_of(L"DejaVu Sans", 32), segoe = font_of(L"Segoe UI", 32), calibri = font_of(L"Carlito", 32), verdana = font_of(L"DejaVu Sans", 32);
    /* The DC's own font, put back before these are deleted. */
    HGDIOBJ old = GetCurrentObject(dc, OBJ_FONT);
    /* Salam: seen, lam and alef joined, lam-alef one ligature: 3 glyphs. */
    int ng = ot_line(dc, tahoma, salam, 300, "salam DejaVu Sans");
    check(ng == 3, "salam in DejaVu Sans is three glyphs (lam-alef)", -2);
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
    ot_line(dc, calibri, L"office AV", 380, "latin Carlito");
    int acute = ot_line(dc, verdana, L"a\x0301 A\x0301", 420, "acute DejaVu Sans");
    check(acute == 3, "a letter and its one combining mark are the font's precomposed glyph", -2);
    /* The tag calls, on DejaVu Sans. */
    SelectObject(dc, tahoma);
    SCRIPT_CACHE sc = 0;
    OPENTYPE_TAG tags[64];
    int ntags = 0;
    hr = ScriptGetFontScriptTags(dc, &sc, 0, 64, tags, &ntags);
    printf("DejaVu Sans ScriptGetFontScriptTags hr=%08lx:", hr);
    for (int k = 0; k < ntags && k < 64; k++)
        printf(" %.4s", (char *)&tags[k]);
    printf("\n");
    check(hr == S_OK && ntags > 0, "ScriptGetFontScriptTags", -2);
    OPENTYPE_TAG arab = 'a' | 'r' << 8 | 'a' << 16 | 'b' << 24, init = 'i' | 'n' << 8 | 'i' << 16 | 't' << 24;
    hr = ScriptGetFontFeatureTags(dc, &sc, 0, arab, 0, 64, tags, &ntags);
    printf("DejaVu Sans arab ScriptGetFontFeatureTags hr=%08lx:", hr);
    for (int k = 0; k < ntags && k < 64; k++)
        printf(" %.4s", (char *)&tags[k]);
    printf("\n");
    WORD seen = 0, out = 0, alts[8];
    int nalts = 0;
    ScriptGetCMap(dc, &sc, salam, 1, 0, &seen);
    hr = ScriptSubstituteSingleGlyph(dc, &sc, 0, arab, 0, init, 1, seen, &out);
    printf("DejaVu Sans seen %u init -> %u hr=%08lx\n", seen, out, hr);
    check(hr == S_OK && out != seen, "ScriptSubstituteSingleGlyph init", -2);
    hr = ScriptGetFontAlternateGlyphs(dc, &sc, 0, arab, 0, init, seen, 8, alts, &nalts);
    printf("DejaVu Sans seen init alternates hr=%08lx count %d first %u\n", hr, nalts, nalts > 0 ? alts[0] : 0);
    ScriptFreeCache(&sc);
    /* ScriptShapeOpenType with liga off, ScriptPlaceOpenType with kern
     * off, in Carlito. */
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
        /* Without a script tag: E_INVALIDARG. */
        OPENTYPE_TAG latn = 'l' | 'a' << 8 | 't' << 16 | 'n' << 24;
        hr = ScriptShapeOpenType(dc, &sc, &items[0].a, 0, 0, lengths, ranges, 1, office, 6, 16, clusters, cp, glyphs, gp, &n);
        printf("office ScriptShapeOpenType with no script tag hr=%08lx\n", hr);
        check(hr == E_INVALIDARG, "ScriptShapeOpenType wants a script tag", -2);
        hr = ScriptShapeOpenType(dc, &sc, &items[0].a, latn, 0, 0, 0, 0, office, 6, 16, clusters, cp, glyphs, gp, &n);
        printf("office ScriptShapeOpenType hr=%08lx glyphs %d\n", hr, n);
        check(hr == S_OK && n == 4, "office: the ffi ligature", -2);
        hr = ScriptShapeOpenType(dc, &sc, &items[0].a, latn, 0, lengths, ranges, 1, office, 6, 16, clusters, cp, glyphs, gp, &n);
        printf("office ScriptShapeOpenType liga off hr=%08lx glyphs %d\n", hr, n);
        check(hr == S_OK && n == 6, "liga off: a glyph per letter", -2);
        /* A range that names no feature turns the Latin defaults off too. */
        TEXTRANGE_PROPERTIES empty = {0, 0};
        TEXTRANGE_PROPERTIES *eranges[1] = {&empty};
        hr = ScriptShapeOpenType(dc, &sc, &items[0].a, latn, 0, lengths, eranges, 1, office, 6, 16, clusters, cp, glyphs, gp, &n);
        printf("office ScriptShapeOpenType with a range of no features hr=%08lx glyphs %d\n", hr, n);
        check(hr == S_OK && n == 6, "a range of no features: no ligature", -2);
        static const WCHAR av[] = L"AV";
        OPENTYPE_FEATURE_RECORD off_kern = {'k' | 'e' << 8 | 'r' << 16 | 'n' << 24, 0};
        TEXTRANGE_PROPERTIES krange = {&off_kern, 1};
        TEXTRANGE_PROPERTIES *kranges[1] = {&krange};
        int klen[1] = {2}, adv[4] = {0}, kerned[4] = {0};
        GOFFSET goff[4];
        ABC abc;
        hr = ScriptShapeOpenType(dc, &sc, &items[0].a, latn, 0, 0, 0, 0, av, 2, 16, clusters, cp, glyphs, gp, &n);
        hr = ScriptPlaceOpenType(dc, &sc, &items[0].a, latn, 0, 0, 0, 0, av, clusters, cp, 2, glyphs, gp, n, kerned, goff, &abc);
        check(hr == S_OK, "ScriptPlaceOpenType", -2);
        hr = ScriptPlaceOpenType(dc, &sc, &items[0].a, latn, 0, klen, kranges, 1, av, clusters, cp, 2, glyphs, gp, n, adv, goff, &abc);
        printf("AV ScriptPlaceOpenType hr=%08lx advances %d %d, kern off %d %d\n", hr, kerned[0], kerned[1], adv[0], adv[1]);
        check(hr == S_OK && n == 2 && adv[0] > kerned[0] && adv[1] == kerned[1], "kern off: A keeps its own advance", -2);
        hr = ScriptPlaceOpenType(dc, &sc, &items[0].a, 0, 0, klen, kranges, 1, av, clusters, cp, 2, glyphs, gp, n, adv, goff, &abc);
        printf("AV ScriptPlaceOpenType with no script tag hr=%08lx\n", hr);
        check(hr == E_INVALIDARG, "ScriptPlaceOpenType wants a script tag", -2);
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

static int logical_sum(SCRIPT_STRING_ANALYSIS ssa, int n) {
    int widths[64] = {0}, sum = 0;
    if (!ssa)
        return -1;
    ScriptStringGetLogicalWidths(ssa, widths);
    for (int k = 0; k < n && k < 64; k++)
        sum += widths[k];
    return sum;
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
        /* The hidden '&' and its letter are one cluster: they share the
         * letter's cell. */
        if (m)
            check(x0 > 0 && x0 == x1 / 2, "a hidden '&' shares its letter's cell", -1);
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
    SCRIPT_STRING_ANALYSIS ssa = analyse(dc, fit, 0, 0, 0, 0, 0, "SSA_FIT's line");
    int natural = width_of(ssa);
    ScriptStringFree(&ssa);
    /* The size stays the line's own; the logical widths (and the
     * drawing) are fitted. */
    ssa = analyse(dc, fit, SSA_FIT, natural + 40, 0, 0, 0, "SSA_FIT wide");
    check(width_of(ssa) == natural && logical_sum(ssa, 13) == natural + 40, "SSA_FIT widens the logical widths to iReqWidth, the size the line's own", -1);
    if (ssa) {
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        ScriptStringFree(&ssa);
    }
    y += 30;
    ssa = analyse(dc, fit, SSA_FIT, natural - 10, 0, 0, 0, "SSA_FIT narrow");
    check(width_of(ssa) == natural && logical_sum(ssa, 13) == natural - 10, "SSA_FIT narrows the logical widths to iReqWidth", -1);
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
            printf(" [%d level %d rtl %d layoutrtl %d override %d]", items[i].iCharPos, items[i].a.s.uBidiLevel,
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
        printf(" [%d level %d digitsubst %d]", items[i].iCharPos, items[i].a.s.uBidiLevel, items[i].a.s.fDigitSubstitute);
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

/* Each item's (position, level, fRTL, fOverrideDirection) printed. */
static int items_of(const WCHAR *s, SCRIPT_CONTROL *c, SCRIPT_STATE *st, SCRIPT_ITEM *items, const char *what) {
    int count = 0;
    HRESULT hr = ScriptItemize(s, lstrlenW(s), 16, c, st, items, &count);
    printf("items of %s: hr=%08lx", what, hr);
    for (int i = 0; i < count; i++)
        printf(" [%d level %d rtl %d override %d linkb %d linka %d]", items[i].iCharPos, items[i].a.s.uBidiLevel, items[i].a.fRTL,
               items[i].a.s.fOverrideDirection, items[i].a.fLinkBefore, items[i].a.fLinkAfter);
    printf("\n");
    return count;
}

/* The level of the item character `cp` is in. */
static int level_at(const SCRIPT_ITEM *items, int count, int cp) {
    for (int i = count - 1; i >= 0; i--)
        if (items[i].iCharPos <= cp)
            return items[i].a.s.uBidiLevel;
    return -1;
}

/* ScriptShape of `s` as one item of `a` on dc; the glyph count. */
static int shape_one(HDC dc, const WCHAR *s, SCRIPT_ANALYSIS *a, WORD *glyphs, SCRIPT_VISATTR *va, HRESULT *hr_out) {
    SCRIPT_CACHE sc = 0;
    WORD clusters[32];
    int ng = 0;
    HRESULT hr = ScriptShape(dc, &sc, s, lstrlenW(s), 32, a, glyphs, clusters, va, &ng);
    ScriptFreeCache(&sc);
    if (hr_out)
        *hr_out = hr;
    return SUCCEEDED(hr) ? ng : -1;
}

static void issue799(HDC dc, HDC ref, int y) {
    SCRIPT_ITEM items[16];
    SCRIPT_CONTROL control = {0};
    SCRIPT_STATE state = {0};
    int count;
    /* Embeddings, overrides, isolates. */
    count = items_of(L"a\x202b" L"b\x202c" L"c", &control, &state, items, "a RLE b PDF c");
    check(level_at(items, count, 2) == 2 && level_at(items, count, 4) == 0, "RLE embeds Latin at level 2", -3);
    count = items_of(L"\x202e" L"abc\x202c", &control, &state, items, "RLO abc PDF");
    {
        int k = count - 1;
        while (k > 0 && items[k].iCharPos > 1)
            k--;
        check(items[k].a.s.uBidiLevel == 1 && items[k].a.fRTL && items[k].a.s.fOverrideDirection, "RLO overrides Latin right to left", -3);
    }
    count = items_of(L"a \x2067" L"b\x2069 c", &control, &state, items, "a RLI b PDI c");
    check(count == 1 && items[0].a.s.uBidiLevel == 0, "RLI and PDI are letters left to right: one item", -3);
    count = items_of(L"x\x2068\x05d0\x2069y", &control, &state, items, "x FSI alef PDI y");
    check(level_at(items, count, 2) == 1 && level_at(items, count, 4) == 0, "FSI takes the Hebrew's direction", -3);
    /* The control's overrides and bounds. */
    count = items_of(L"\x05d0 \x05d1", &control, &state, items, "alef space bet");
    check(level_at(items, count, 1) == 1, "a space between Hebrew letters is right to left", -3);
    control.fNeutralOverride = 1;
    count = items_of(L"\x05d0 \x05d1", &control, &state, items, "alef space bet (fNeutralOverride)");
    check(level_at(items, count, 1) == 0, "fNeutralOverride: the space at the paragraph's direction", -3);
    control.fNeutralOverride = 0;
    control.fNumericOverride = 1;
    count = items_of(L"\x05d0 12", &control, &state, items, "alef 12 (fNumericOverride)");
    check(level_at(items, count, 2) == 0, "fNumericOverride: the digits at level 0", -3);
    control.fNumericOverride = 0;
    control.fInvertPreBoundDir = 1;
    count = items_of(L"!\x05d0", &control, &state, items, "! alef (fInvertPreBoundDir)");
    check(level_at(items, count, 0) == 1, "fInvertPreBoundDir: right to left before the string", -3);
    control.fInvertPreBoundDir = 0;
    control.fLinkStringBefore = 1;
    control.fLinkStringAfter = 1;
    count = items_of(L"ab \x0644", &control, &state, items, "ab lam (fLinkString*)");
    check(count >= 2 && items[0].a.fLinkBefore && items[count - 1].a.fLinkAfter, "fLinkStringBefore/After link the end items", -3);
    memset(&control, 0, sizeof control);
    /* ScriptShape's state flags, in DejaVu Sans (Hebrew and Arabic). */
    HFONT dejavu = font_of(L"DejaVu Sans", 24), tahoma = font_of(L"DejaVu Sans", 24);
    HGDIOBJ old = SelectObject(dc, dejavu);
    WORD glyphs[32], cmap[4];
    SCRIPT_VISATTR va[32];
    SCRIPT_CACHE sc = 0;
    HRESULT hr;
    count = items_of(L"\x05d0(\x05d1", 0, 0, items, "alef ( bet");
    ScriptGetCMap(dc, &sc, L"()", 2, 0, cmap);
    SCRIPT_ANALYSIS a = items[0].a;
    int ng = shape_one(dc, L"\x05d0(\x05d1", &a, glyphs, va, &hr);
    printf("Hebrew bracket: hr=%08lx glyphs %d: %u %u %u, cmap ( %u ) %u\n", hr, ng, glyphs[0], glyphs[1], glyphs[2], cmap[0], cmap[1]);
    check(ng == 3 && glyphs[1] == cmap[1], "a right-to-left bracket is mirrored", -3);
    a.s.fInhibitSymSwap = 1;
    ng = shape_one(dc, L"\x05d0(\x05d1", &a, glyphs, va, &hr);
    printf("Hebrew bracket fInhibitSymSwap: glyphs %d: %u %u %u\n", ng, glyphs[0], glyphs[1], glyphs[2]);
    check(ng == 3 && glyphs[1] == cmap[1], "fInhibitSymSwap: a bracket shaped among Hebrew letters is mirrored all the same", -3);
    /* A bracket that is a right-to-left item of its own is kept by it. */
    {
        SCRIPT_CONTROL none = {0};
        SCRIPT_STATE rtl = {0};
        rtl.uBidiLevel = 1;
        WORD swapped[4] = {0}, kept[4] = {0};
        count = items_of(L"\x05d0(\x05d1", &none, &rtl, items, "alef ( bet (RTL)");
        int k = count > 1 ? 1 : 0;
        a = items[k].a;
        shape_one(dc, L"(", &a, swapped, va, &hr);
        a.s.fInhibitSymSwap = 1;
        shape_one(dc, L"(", &a, kept, va, &hr);
        printf("right-to-left bracket item: at %d rtl %d glyph %u, with fInhibitSymSwap %u\n", items[k].iCharPos, items[k].a.fRTL, swapped[0], kept[0]);
        check(items[k].iCharPos == 1 && items[k].a.fRTL && swapped[0] == cmap[1] && kept[0] == cmap[0], "fInhibitSymSwap keeps a bracket that is a right-to-left item", -3);
    }
    /* fDisplayZWG: a ZWJ shown. */
    SelectObject(dc, dejavu);
    count = items_of(L"a\x200d" L"b", 0, 0, items, "a ZWJ b");
    a = items[0].a;
    ng = shape_one(dc, L"a\x200d" L"b", &a, glyphs, va, &hr);
    int hidden = ng == 3 && va[1].fZeroWidth;
    a.s.fDisplayZWG = 1;
    ng = shape_one(dc, L"a\x200d" L"b", &a, glyphs, va, &hr);
    printf("ZWJ: zero width %d, with fDisplayZWG %d\n", hidden, ng == 3 ? va[1].fZeroWidth : -1);
    check(hidden && ng == 3 && !va[1].fZeroWidth, "fDisplayZWG shows a joiner", -3);
    /* fCharShape: not implemented (MSDN): presentation forms as they are. */
    count = items_of(L"\xfedf\xfe8e", 0, 0, items, "presentation forms");
    a = items[0].a;
    WORD g2[32];
    ng = shape_one(dc, L"\xfedf\xfe8e", &a, glyphs, va, &hr);
    a.s.fCharShape = 1;
    int ng2 = shape_one(dc, L"\xfedf\xfe8e", &a, g2, va, &hr);
    check(ng == ng2 && ng > 0 && !memcmp(glyphs, g2, ng * sizeof(WORD)), "fCharShape changes nothing", -3);
    ScriptFreeCache(&sc);
    /* fInhibitLigate: salam in DejaVu Sans without its lam-alef. */
    SelectObject(dc, tahoma);
    count = items_of(L"\x0633\x0644\x0627\x0645", 0, 0, items, "salam");
    a = items[0].a;
    ng = shape_one(dc, L"\x0633\x0644\x0627\x0645", &a, glyphs, va, &hr);
    a.s.fInhibitLigate = 1;
    ng2 = shape_one(dc, L"\x0633\x0644\x0627\x0645", &a, glyphs, va, &hr);
    printf("salam DejaVu Sans: %d glyphs, fInhibitLigate %d\n", ng, ng2);
    check(ng == 3 && ng2 == 3, "fInhibitLigate changes nothing: lam-alef still", -3);
    /* ScriptBreak by the item's script. */
    {
        SCRIPT_LOGATTR la[8];
        const WCHAR *ksha = L"\x0915\x094d\x0937";
        items_of(ksha, 0, 0, items, "ksha");
        ScriptBreak(ksha, 3, &items[0].a, la);
        printf("ksha ScriptBreak char stops %d%d%d\n", la[0].fCharStop, la[1].fCharStop, la[2].fCharStop);
        check(la[0].fCharStop && !la[1].fCharStop && !la[2].fCharStop, "Devanagari ksha is one caret stop", -3);
        const WCHAR *thai = L" \x0e34";
        items_of(L"\x0e01", 0, 0, items, "Thai ko kai");
        ScriptBreak(thai, 2, &items[0].a, la);
        int after_space = la[1].fInvalid;
        ScriptBreak(thai + 1, 1, &items[0].a, la);
        int alone = la[0].fInvalid;
        ScriptBreak(L"\x0e01\x0e34\x0e34", 3, &items[0].a, la);
        printf("Thai vowel ScriptBreak fInvalid: after a space %d, alone %d, a second one %d%d%d\n", after_space, alone, la[0].fInvalid, la[1].fInvalid, la[2].fInvalid);
        check(!after_space && alone && !la[1].fInvalid && la[2].fInvalid, "a Thai vowel that starts the string or follows another is invalid; after a space it is not", -3);
    }
    /* fDigitSubstitute in DejaVu Sans: Arabic-Indic digits it has. */
    SelectObject(dc, dejavu);
    control.uDefaultLanguage = LANG_ARABIC;
    state.fDigitSubstitute = 1;
    count = items_of(L"abc 123", &control, &state, items, "abc 123 (Arabic digits, DejaVu Sans)");
    if (count == 2) {
        WORD latin[3];
        ScriptGetCMap(dc, &sc, L"\x0661\x0662\x0663", 3, 0, cmap);
        ScriptGetCMap(dc, &sc, L"123", 3, 0, latin);
        a = items[1].a;
        ng = shape_one(dc, L"123", &a, glyphs, va, &hr);
        printf("DejaVu Arabic digits: glyphs %u %u %u, cmap U+0661.. %u %u %u, of 1 2 3 %u %u %u\n", glyphs[0], glyphs[1], glyphs[2], cmap[0], cmap[1], cmap[2], latin[0], latin[1], latin[2]);
        check(ng == 3 && cmap[0] && glyphs[0] == cmap[0] && glyphs[2] == cmap[2] && glyphs[0] != latin[0], "DejaVu Sans shapes 123 as Arabic-Indic digits", -3);
        ScriptFreeCache(&sc);
    } else
        check(0, "abc 123 is two items", -3);
    SCRIPT_STRING_ANALYSIS ssa = analyse(dc, L"abc 123", 0, 0, &control, &state, 0, "DejaVu abc 123 Arabic digits");
    if (ssa) {
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        ScriptStringFree(&ssa);
    }
    memset(&control, 0, sizeof control);
    memset(&state, 0, sizeof state);
    y += 30;
    SelectObject(dc, old);
    /* pbInClass: Latin letters as Hebrew. */
    {
        static const BYTE hebrew[3] = {2, 2, 2};
        SCRIPT_STRING_ANALYSIS c = 0;
        hr = ScriptStringAnalyse(dc, L"abc", 3, 32, -1, SSA_GLYPHS, 0, 0, 0, 0, 0, hebrew, &c);
        int x = -1;
        if (hr == S_OK) {
            ScriptStringCPtoX(c, 0, FALSE, &x);
            printf("pbInClass hebrew abc: width %ld, a's leading edge %d\n", ScriptString_pSize(c)->cx, x);
            check(x == ScriptString_pSize(c)->cx, "pbInClass lays abc right to left", -3);
            ScriptStringFree(&c);
        } else
            check(0, "ScriptStringAnalyse with pbInClass", -3);
    }
    /* SSA_GCP and SSA_LAYOUTRTL: accepted, the same string. */
    ssa = analyse(dc, L"Plain text", SSA_GCP | SSA_LAYOUTRTL, 0, 0, 0, 0, "SSA_GCP | SSA_LAYOUTRTL");
    check(width_of(ssa) == extent(ref, L"Plain text"), "SSA_GCP | SSA_LAYOUTRTL: the same width", -3);
    ScriptStringFree(&ssa);
    /* SSA_METAFILE on the memory DC: TextOutW's pixels. */
    const WCHAR *meta = L"Metafile text";
    ssa = analyse(dc, meta, SSA_METAFILE, 0, 0, 0, 0, "SSA_METAFILE");
    if (ssa) {
        check(ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE) == S_OK, "SSA_METAFILE ScriptStringOut", -3);
        TextOutW(ref, 10, y, meta, lstrlenW(meta));
        int same = same_rows(y, 30);
        printf("SSA_METAFILE %s TextOutW\n", same ? "draws as" : "differs from");
        check(same, "SSA_METAFILE draws TextOutW's pixels", -3);
        ScriptStringFree(&ssa);
    }
    y += 30;
    /* SSA_METAFILE on a metafile DC, played back. */
    {
        HDC emf = CreateEnhMetaFileW(ref, 0, 0, 0);
        HFONT font = (HFONT)GetCurrentObject(dc, OBJ_FONT);
        SelectObject(emf, font);
        SetBkMode(emf, TRANSPARENT);
        SCRIPT_STRING_ANALYSIS e = 0;
        hr = ScriptStringAnalyse(emf, meta, lstrlenW(meta), 64, -1, SSA_GLYPHS | SSA_METAFILE, 0, 0, 0, 0, 0, 0, &e);
        HRESULT out = E_FAIL;
        if (hr == S_OK) {
            out = ScriptStringOut(e, 10, y, 0, 0, 0, 0, FALSE);
            ScriptStringFree(&e);
        }
        HENHMETAFILE h = CloseEnhMetaFile(emf);
        UINT bytes = h ? GetEnhMetaFileBits(h, 0, 0) : 0;
        int texts = 0;
        if (bytes) {
            BYTE *buf = malloc(bytes);
            GetEnhMetaFileBits(h, bytes, buf);
            for (UINT at = 0; at + 8 <= bytes;) {
                DWORD type = *(DWORD *)(buf + at), size = *(DWORD *)(buf + at + 4);
                if (type == EMR_EXTTEXTOUTW)
                    texts++;
                if (size < 8)
                    break;
                at += size;
            }
            free(buf);
        }
        printf("metafile DC SSA_METAFILE: analyse hr=%08lx out hr=%08lx, %u bytes, %d EXTTEXTOUTW records\n", hr, out, bytes, texts);
        check(hr == S_OK && out == S_OK && texts >= 1, "SSA_METAFILE records ExtTextOutW", -3);
        if (h)
            DeleteEnhMetaFile(h);
    }
    /* The item chain on the System raster font. */
    HGDIOBJ old_a = SelectObject(dc, GetStockObject(SYSTEM_FONT)), old_b = SelectObject(ref, GetStockObject(SYSTEM_FONT));
    {
        const WCHAR *sys = L"Raster chain";
        int n = lstrlenW(sys), x = 10, total = 0, noglyph = 0, codes = 1;
        count = items_of(sys, 0, 0, items, "Raster chain");
        sc = 0;
        for (int k = 0; k < count; k++) {
            int start = items[k].iCharPos, len = items[k + 1].iCharPos - start, adv[32];
            WORD cl[32];
            GOFFSET off[32];
            ABC abc;
            hr = ScriptShape(dc, &sc, sys + start, len, 32, &items[k].a, glyphs, cl, va, &ng);
            noglyph |= items[k].a.fNoGlyphIndex;
            codes &= SUCCEEDED(hr) && glyphs[0] == sys[start];
            hr = ScriptPlace(dc, &sc, glyphs, ng, va, &items[k].a, adv, off, &abc);
            ScriptTextOut(dc, &sc, x, y, 0, 0, &items[k].a, 0, 0, glyphs, ng, adv, 0, off);
            for (int g = 0; g < ng; g++)
                x += adv[g], total += adv[g];
        }
        LONG height = 0;
        TEXTMETRICW tm;
        GetTextMetricsW(ref, &tm);
        ScriptCacheGetHeight(dc, &sc, &height);
        ScriptFreeCache(&sc);
        TextOutW(ref, 10, y, sys, n);
        int same = same_rows(y, 30);
        printf("Raster chain: fNoGlyphIndex %d, width %d (GetTextExtentPoint32W %d), height %ld (%ld), ScriptTextOut %s TextOutW\n", noglyph, total, extent(ref, sys), height,
               tm.tmHeight, same ? "draws as" : "differs from");
        check(!noglyph && codes, "ScriptShape on a raster font: the characters' codes, fNoGlyphIndex left clear", -3);
        check(total == extent(ref, sys) && height == tm.tmHeight, "the raster chain measures as GetTextExtentPoint32W", -3);
        check(same, "the raster chain draws TextOutW's pixels", -3);
    }
    SelectObject(dc, old_a);
    SelectObject(ref, old_b);
    DeleteObject(dejavu);
    DeleteObject(tahoma);
}

/* GDI's text of complex scripts (#798): drawn and measured as
 * ScriptStringAnalyse(SSA_GLYPHS | SSA_FALLBACK, a paragraph left to right)
 * and ScriptStringOut do. */
static void gdi_complex(HDC dc, HDC ref, int y) {
    static const WCHAR salam[] = L"\x0633\x0644\x0627\x0645";
    static const WCHAR *texts[] = {salam, L"\x05e9\x05dc\x05d5\x05dd", L"\x0633\x0644\x0627\x0645 \x0639\x0644\x064a\x0643\x0645", L"ab \x05e9\x05dc\x05d5\x05dd cd"};
    static const char *names[] = {"salam", "shalom", "salam alaykum", "ab shalom cd"};
    HFONT tahoma = font_of(L"DejaVu Sans", 24);
    HGDIOBJ old_a = SelectObject(dc, tahoma), old_b = SelectObject(ref, tahoma);
    for (int k = 0; k < 4; k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s);
        /* With a SCRIPT_CONTROL and a SCRIPT_STATE, as the language pack
         * passes them: the bidi algorithm at the paragraph's level 0. */
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        SCRIPT_STRING_ANALYSIS ssa = analyse(dc, s, SSA_FALLBACK, 0, &control, &state, 0, names[k]);
        if (!ssa)
            continue;
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        TextOutW(ref, 10, y, s, n);
        int same = same_rows(y, 30), width = width_of(ssa), ext = extent(ref, s);
        printf("%s: TextOutW %s ScriptStringOut, width %d, GetTextExtentPoint32W %d\n", names[k], same ? "draws as" : "differs from", width, ext);
        check(same, "TextOutW of a complex script draws ScriptStringOut's pixels", k);
        check(width == ext, "GetTextExtentPoint32W of a complex script is ScriptStringOut's width", k);
        ScriptStringFree(&ssa);
        y += 34;
    }
    RECT r;
    SetRect(&r, 10, y, 400, y + 30);
    TextOutW(dc, 10, y, salam, 4);
    DrawTextW(ref, salam, 4, &r, DT_SINGLELINE | DT_NOCLIP | DT_LEFT | DT_TOP);
    int same = same_rows(y, 30);
    printf("salam: DrawTextW %s TextOutW\n", same ? "draws as" : "differs from");
    check(same, "DrawTextW of Arabic draws as TextOutW", -3);
    y += 34;
    TextOutW(dc, 10, y, salam, 4);
    ExtTextOutW(ref, 10, y, ETO_IGNORELANGUAGE, 0, salam, 4, 0);
    same = same_rows(y, 30);
    printf("salam: TextOutW %s ExtTextOutW(ETO_IGNORELANGUAGE)\n", same ? "draws as" : "differs from");
    check(!same, "ETO_IGNORELANGUAGE draws Arabic unshaped", -3);
    SelectObject(dc, old_a);
    SelectObject(ref, old_b);
    DeleteObject(tahoma);
}

/* #806: paired brackets (UAX #9 rule N0) and SCRIPT_CONTROL's
 * fUseStandardBidi; #807: SCRIPT_STATE's fArabicNumContext. Each string
 * itemized and drawn by ScriptStringOut in a right-to-left paragraph
 * (SSA_RTL: ScriptStringAnalyse takes the paragraph's level from it, not
 * from the state), with the matching pair algorithm (left) and without
 * (right). */
static void bracket_row(HDC dc, const WCHAR *s, int y, int cp, int want, int want_standard, const char *what) {
    SCRIPT_ITEM items[16];
    SCRIPT_CONTROL control = {0};
    SCRIPT_STATE state = {0};
    char label[96];
    state.uBidiLevel = 1;
    for (int standard = 0; standard <= 1; standard++) {
        control.fUseStandardBidi = standard;
        snprintf(label, sizeof label, "%s%s", what, standard ? " (fUseStandardBidi)" : "");
        int count = items_of(s, &control, &state, items, label);
        int got = level_at(items, count, cp);
        printf("%s: character %d at level %d\n", label, cp, got);
        check(got == (standard ? want_standard : want), standard ? "fUseStandardBidi skips the bracket pairs" : "rule N0 pairs the brackets", -4);
        SCRIPT_STRING_ANALYSIS ssa = analyse(dc, s, SSA_RTL, 0, &control, &state, 0, label);
        if (ssa) {
            ScriptStringOut(ssa, standard ? 330 : 10, y, 0, 0, 0, 0, FALSE);
            ScriptStringFree(&ssa);
        }
    }
}

static void issue806(HDC dc, int y) {
    HFONT dejavu = font_of(L"DejaVu Sans", 20);
    HGDIOBJ old = SelectObject(dc, dejavu);
    /* Hebrew, Latin "xy (abc)": the pair has only L inside and L before
     * it, so ')' (10) is L, level 2; without N0 it sits between 'c' and
     * Hebrew, at the paragraph's level 1. */
    bracket_row(dc, L"\x05d0\x05d1 xy (abc) \x05d2", y, 10, 2, 1, "alef bet xy (abc) gimel");
    /* Nested "[x(y)z]" after Latin "ab": ']' (11) the same way. */
    bracket_row(dc, L"\x05d0 ab [x(y)z] \x05d1", y + 26, 11, 2, 1, "alef ab [x(y)z] bet");
    /* UAX #9's third N0 example: "ARABIC book(s)" in Hebrew letters. */
    bracket_row(dc, L"\x05d0\x05d1\x05d2 book(s)", y + 52, 13, 2, 1, "HEBREW book(s)");
    /* fArabicNumContext: "12$" in a right-to-left paragraph; European
     * digits keep '$' with them (level 2), Arabic numbers (rule W2 with
     * Arabic before the paragraph) leave it neutral (level 1). */
    SCRIPT_ITEM items[16];
    SCRIPT_CONTROL control = {0};
    SCRIPT_STATE state = {0};
    state.uBidiLevel = 1;
    int count = items_of(L"12$", &control, &state, items, "12$ (RTL)");
    int plain = level_at(items, count, 2);
    state.fArabicNumContext = 1;
    count = items_of(L"12$", &control, &state, items, "12$ (RTL, fArabicNumContext)");
    int arabic = level_at(items, count, 2);
    printf("12$: '$' at level %d, with fArabicNumContext %d\n", plain, arabic);
    check(plain == 2 && arabic == 1, "fArabicNumContext makes leading digits Arabic numbers", -4);
    /* With fContextDigits and fDigitSubstitute the first digits are
     * Arabic-Indic under fArabicNumContext, European without. */
    control.fContextDigits = 1;
    state.fDigitSubstitute = 1;
    WORD glyphs[32], arabic_digits[2], latin_digits[2];
    SCRIPT_VISATTR va[32];
    SCRIPT_CACHE sc = 0;
    HRESULT hr;
    ScriptGetCMap(dc, &sc, L"\x0661\x0662", 2, 0, arabic_digits);
    ScriptGetCMap(dc, &sc, L"12", 2, 0, latin_digits);
    ScriptFreeCache(&sc);
    for (int context = 1; context >= 0; context--) {
        state.fArabicNumContext = context;
        count = items_of(L"12 ab 34", &control, &state, items, context ? "12 ab 34 (fContextDigits, fArabicNumContext)" : "12 ab 34 (fContextDigits)");
        int k = 0;
        while (k + 1 < count && items[k + 1].iCharPos <= 0)
            k++;
        SCRIPT_ANALYSIS a = items[k].a;
        int ng = shape_one(dc, L"12", &a, glyphs, va, &hr);
        printf("12 ab 34 context %d: first digits' glyphs %u %u (U+0661.. %u %u, 1 2 %u %u)\n", context, glyphs[0], glyphs[1], arabic_digits[0], arabic_digits[1], latin_digits[0],
               latin_digits[1]);
        check(ng == 2 && glyphs[0] == latin_digits[0] && arabic_digits[0] != latin_digits[0], context ? "fArabicNumContext: the first digits European all the same" : "without it European digits", -4);
        SCRIPT_STRING_ANALYSIS ssa = analyse(dc, L"12 ab 34", SSA_RTL, 0, &control, &state, 0, "12 ab 34");
        if (ssa) {
            ScriptStringOut(ssa, context ? 10 : 330, y + 78, 0, 0, 0, 0, FALSE);
            ScriptStringFree(&ssa);
        }
    }
    SelectObject(dc, old);
    DeleteObject(dejavu);
}

/* #809: DrawTextW's DT_RTLREADING, GetCharacterPlacementW's reordering and
 * ExtTextOutW's ETO_PDY of complex scripts; #810: ScriptStringOut of
 * Arabic on a raster font's DC. */
static void issue809(HDC dc, HDC ref, int y) {
    static const WCHAR salam[] = L"\x0633\x0644\x0627\x0645";
    static const WCHAR *rtl_texts[] = {L"ab \x05e9\x05dc\x05d5\x05dd", L"\x0633\x0644\x0627\x0645 \x0639\x0644\x064a\x0643\x0645 12"};
    static const char *rtl_names[] = {"ab shalom", "salam alaykum 12"};
    HFONT tahoma = font_of(L"DejaVu Sans", 24);
    HGDIOBJ old_a = SelectObject(dc, tahoma), old_b = SelectObject(ref, tahoma);
    RECT r;
    for (int k = 0; k < 2; k++) {
        const WCHAR *s = rtl_texts[k];
        int n = lstrlenW(s);
        SetRect(&r, 10, y, 400, y + 30);
        DrawTextW(dc, s, n, &r, DT_SINGLELINE | DT_NOCLIP | DT_RTLREADING);
        UINT align = SetTextAlign(ref, TA_RTLREADING);
        TextOutW(ref, 10, y, s, n);
        SetTextAlign(ref, align);
        int same = same_rows(y, 30);
        printf("%s: DrawTextW(DT_RTLREADING) %s TextOutW(TA_RTLREADING)\n", rtl_names[k], same ? "draws as" : "differs from");
        check(same, "DrawTextW with DT_RTLREADING draws as TextOutW with TA_RTLREADING", -5);
        /* DT_RIGHT on the right half: the line ends at the rectangle's
         * right edge (both pictures alike). */
        SetRect(&r, 420, y, 630, y + 30);
        DrawTextW(dc, s, n, &r, DT_SINGLELINE | DT_NOCLIP | DT_RTLREADING | DT_RIGHT);
        DrawTextW(ref, s, n, &r, DT_SINGLELINE | DT_NOCLIP | DT_RTLREADING | DT_RIGHT);
        int right = 0;
        for (int row = y; row < y + 30; row++)
            for (int c = 420; c < W; c++)
                if ((bits_a[row * W + c] & 0xFFFFFF) != 0xFFFFFF && c > right)
                    right = c;
        printf("%s: DT_RTLREADING | DT_RIGHT ink ends at %d (rectangle right 630)\n", rtl_names[k], right);
        check(right >= 620 && right < 630, "DT_RIGHT with DT_RTLREADING ends the line at the right", -5);
        y += 34;
    }
    /* GetCharacterPlacementW of salam, reordered and shaped. */
    WCHAR out[16] = {0}, glyphs[16] = {0};
    UINT order[16] = {0};
    int dx[16] = {0}, carets[16] = {0};
    char classes[16] = {0};
    GCP_RESULTSW gcp = {sizeof gcp, out, order, dx, carets, classes, glyphs, 16, 0};
    DWORD placed = GetCharacterPlacementW(dc, salam, 4, 0, &gcp, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE);
    printf("salam GetCharacterPlacementW: width %lu height %lu nGlyphs %u nMaxFit %d glyphs", placed & 0xFFFF, placed >> 16, gcp.nGlyphs, gcp.nMaxFit);
    for (UINT g = 0; g < gcp.nGlyphs && g < 16; g++)
        printf(" %u", glyphs[g]);
    printf(" dx");
    for (UINT g = 0; g < gcp.nGlyphs && g < 16; g++)
        printf(" %d", dx[g]);
    printf(" order");
    for (int i = 0; i < 4; i++)
        printf(" %u", order[i]);
    printf(" carets");
    for (int i = 0; i < 4; i++)
        printf(" %d", carets[i]);
    printf(" classes");
    for (int i = 0; i < 4; i++)
        printf(" %d", classes[i]);
    printf(" out");
    for (int i = 0; i < 4; i++)
        printf(" %04x", out[i]);
    printf("\n");
    check((int)(placed & 0xFFFF) == extent(ref, salam), "GetCharacterPlacementW's width is GetTextExtentPoint32W's", -5);
    check(gcp.nGlyphs == 3 && order[1] == order[2] && out[0] == 0x0645 && out[3] == 0x0633, "GCP_REORDER | GCP_LIGATE: three glyphs, lam-alef one, display order", -5);
    check(carets[0] == (int)(placed & 0xFFFF) - 1 && carets[3] == dx[0] - 1, "the carets are the right edges of right-to-left characters, less one", -5);
    ExtTextOutW(dc, 10, y, ETO_GLYPH_INDEX, 0, glyphs, gcp.nGlyphs, dx);
    TextOutW(ref, 10, y, salam, 4);
    int same = same_rows(y, 30);
    printf("salam: ExtTextOutW(ETO_GLYPH_INDEX) of GetCharacterPlacementW's glyphs %s TextOutW\n", same ? "draws as" : "differs from");
    check(same, "GetCharacterPlacementW's glyphs draw as TextOutW", -5);
    y += 34;
    /* GCP_REORDER alone: shaped all the same (lpOrder the three
     * glyphs'), nGlyphs the string's length. */
    memset(&gcp, 0, sizeof gcp);
    gcp.lStructSize = sizeof gcp;
    gcp.lpOrder = order;
    gcp.lpGlyphs = glyphs;
    gcp.nGlyphs = 16;
    GetCharacterPlacementW(dc, salam, 4, 0, &gcp, GCP_REORDER);
    printf("salam GetCharacterPlacementW(GCP_REORDER): nGlyphs %u order %u %u %u %u\n", gcp.nGlyphs, order[0], order[1], order[2], order[3]);
    check(gcp.nGlyphs == 4 && order[0] == 2 && order[1] == 1 && order[2] == 1 && order[3] == 0, "GCP_REORDER alone: the shaped glyphs' order, nGlyphs the string's length", -5);
    /* ETO_PDY: the characters as they are, not shaped or reordered:
     * pairs of each character's width and 0 draw as ETO_IGNORELANGUAGE
     * with lpDx. */
    int fit = 0, ext[16], pairs[32], widths[16];
    SIZE size;
    GetTextExtentExPointW(dc, salam, 4, 10000, &fit, ext, &size);
    for (int i = 0; i < 4; i++) {
        widths[i] = ext[i] - (i ? ext[i - 1] : 0);
        pairs[i * 2] = widths[i];
        pairs[i * 2 + 1] = 0;
    }
    ExtTextOutW(dc, 10, y, ETO_PDY, 0, salam, 4, pairs);
    ExtTextOutW(ref, 10, y, ETO_IGNORELANGUAGE, 0, salam, 4, widths);
    same = same_rows(y, 30);
    printf("salam: ExtTextOutW(ETO_PDY) %s ExtTextOutW(ETO_IGNORELANGUAGE, lpDx)\n", same ? "draws as" : "differs from");
    check(same, "ETO_PDY draws the characters unshaped, as ETO_IGNORELANGUAGE with lpDx", -5);
    /* And a rise after meem lifts the rest (drawn on the right). */
    pairs[7] = 6;
    ExtTextOutW(dc, 330, y, ETO_PDY, 0, salam, 4, pairs);
    y += 34;
    SelectObject(dc, old_a);
    SelectObject(ref, old_b);
    DeleteObject(tahoma);
    /* #810: ScriptStringOut of Arabic on the System raster font, shaped
     * in TrueType as TextOutW draws it. */
    old_a = SelectObject(dc, GetStockObject(SYSTEM_FONT));
    old_b = SelectObject(ref, GetStockObject(SYSTEM_FONT));
    static const WCHAR *sys_texts[] = {salam, L"ab \x0633\x0644\x0627\x0645.txt"};
    static const char *sys_names[] = {"System salam", "System ab salam.txt"};
    for (int k = 0; k < 2; k++) {
        SCRIPT_STRING_ANALYSIS ssa = analyse(dc, sys_texts[k], SSA_FALLBACK, 0, 0, 0, 0, sys_names[k]);
        if (!ssa)
            continue;
        ScriptStringOut(ssa, 10, y, 0, 0, 0, 0, FALSE);
        TextOutW(ref, 10, y, sys_texts[k], lstrlenW(sys_texts[k]));
        int same = same_rows(y, 30), width = width_of(ssa), e = extent(ref, sys_texts[k]);
        printf("%s: ScriptStringOut %s TextOutW, width %d, GetTextExtentPoint32W %d\n", sys_names[k], same ? "draws as" : "differs from", width, e);
        check(same, "ScriptStringOut of Arabic on a raster font draws as TextOutW", -5);
        check(width == e, "ScriptStringOut of Arabic on a raster font measures as GetTextExtentPoint32W", -5);
        ScriptStringFree(&ssa);
        /* Unshaped, beside it. */
        ExtTextOutW(dc, 330, y, ETO_IGNORELANGUAGE, 0, sys_texts[k], lstrlenW(sys_texts[k]), 0);
        y += 30;
    }
    SelectObject(dc, old_a);
    SelectObject(ref, old_b);
}

/* GetCharacterPlacementW of `s` with these flags (and these preset
 * classes with GCP_CLASSIN): its outputs printed under `what`. */
static DWORD gcp_of(HDC dc, const WCHAR *s, int n, int max, DWORD flags, const char *preset, GCP_RESULTSW *gcp, WCHAR *out, UINT *order, int *dx, int *carets, char *classes, WCHAR *glyphs, const char *what) {
    memset(gcp, 0, sizeof *gcp);
    gcp->lStructSize = sizeof *gcp;
    gcp->lpOutString = out;
    gcp->lpOrder = order;
    gcp->lpDx = dx;
    gcp->lpCaretPos = carets;
    gcp->lpClass = classes;
    gcp->lpGlyphs = glyphs;
    gcp->nGlyphs = 32;
    memset(classes, 0, 32);
    if (preset)
        memcpy(classes, preset, n);
    memset(glyphs, 0, 64);
    DWORD placed = GetCharacterPlacementW(dc, s, n, max, gcp, flags);
    printf("%s: width %lu nGlyphs %u nMaxFit %d order", what, placed & 0xFFFF, gcp->nGlyphs, gcp->nMaxFit);
    for (int i = 0; i < n; i++)
        printf(" %u", order[i]);
    printf(" dx");
    for (UINT g = 0; g < gcp->nGlyphs && g < 32; g++)
        printf(" %d", dx[g]);
    printf(" carets");
    for (int i = 0; i < n; i++)
        printf(" %d", carets[i]);
    printf(" classes");
    for (int i = 0; i < n; i++)
        printf(" %d", (unsigned char)classes[i]);
    printf(" glyphs");
    for (UINT g = 0; g < gcp->nGlyphs && g < 32; g++)
        printf(" %u", glyphs[g]);
    printf(" out");
    for (int i = 0; i < n; i++)
        printf(" %04x", out[i]);
    printf("\n");
    return placed;
}

/* ScriptStringAnalyse(SSA_FALLBACK, as GDI's text takes the linked
 * fonts) with pbInClass: each character's leading edge
 * (ScriptStringCPtoX), printed; 1 when GetCharacterPlacementW's
 * lpCaretPos is the same. */
static int ssa_carets_are(HDC dc, const WCHAR *s, int n, const char *classes, const int *carets, const char *placed, int *xs, const char *what) {
    SCRIPT_STRING_ANALYSIS ssa = 0;
    BYTE in[32];
    memcpy(in, classes, n);
    HRESULT hr = ScriptStringAnalyse(dc, s, n, n * 2 + 16, -1, SSA_GLYPHS | SSA_FALLBACK, 0, 0, 0, 0, 0, in, &ssa);
    if (hr != S_OK || !ssa) {
        printf("%s: ScriptStringAnalyse hr=%08lx\n", what, hr);
        return 0;
    }
    int same = 1;
    printf("%s: ScriptStringCPtoX", what);
    for (int i = 0; i < n; i++) {
        int x = -1;
        ScriptStringCPtoX(ssa, i, FALSE, &x);
        printf(" %d", x);
        xs[i] = x;
        /* A right-to-left character's caret is its right edge less one. */
        same &= carets[i] == x - (placed[i] == GCPCLASS_HEBREW ? 1 : 0);
    }
    ScriptStringFree(&ssa);
    printf(" (GetCharacterPlacementW's lpCaretPos %s)\n", same ? "the same" : "differs");
    return same;
}

/* The columns of row `row` where the two pictures differ: the first and
 * last (-1: none). */
static void differing(int row, int *first, int *last) {
    *first = *last = -1;
    for (int c = 0; c < W; c++)
        if (bits_a[row * W + c] != bits_b[row * W + c]) {
            if (*first < 0)
                *first = c;
            *last = c;
        }
}

static void issue819(HDC dc, HDC ref, int y) {
    WCHAR out[32], glyphs[32];
    UINT order[32];
    int dx[32], carets[32];
    char classes[32];
    GCP_RESULTSW gcp;
    HFONT tahoma = font_of(L"DejaVu Sans", 24);
    HGDIOBJ old_a = SelectObject(dc, tahoma), old_b = SelectObject(ref, tahoma);
    /* GCP_CLASSIN: "ab" given GCPCLASS_HEBREW, so the line is all right
     * to left; then "! shin lamed" with GCPCLASS_PREBOUNDRTL. */
    static const WCHAR ab_heb[] = L"ab \x05e9\x05dc";
    static const char ab_classes[] = {GCPCLASS_HEBREW, GCPCLASS_HEBREW, 0, 0, 0};
    gcp_of(dc, ab_heb, 5, 0, GCP_REORDER | GCP_CLASSIN, ab_classes, &gcp, out, order, dx, carets, classes, glyphs, "CLASSIN ab shin lamed");
    check(order[0] == 4 && order[4] == 0, "GCP_CLASSIN: Latin given GCPCLASS_HEBREW is right to left", -6);
    check(classes[0] == GCPCLASS_HEBREW && classes[1] == GCPCLASS_HEBREW, "GCP_CLASSIN: the preset classes stay", -6);
    int xs[8], xs_none[8];
    check(ssa_carets_are(dc, ab_heb, 5, ab_classes, carets, classes, xs, "pbInClass ab shin lamed"), "GCP_CLASSIN places the carets as pbInClass (a right-to-left one a pixel less)", -6);
    static const WCHAR bang[] = L"! \x05e9\x05dc";
    static const char none[] = {0, 0, 0, 0};
    static const char bound[] = {GCPCLASS_PREBOUNDRTL, 0, 0, 0};
    gcp_of(dc, bang, 4, 0, GCP_REORDER, 0, &gcp, out, order, dx, carets, classes, glyphs, "! shin lamed");
    int plain_bang = order[0];
    check(ssa_carets_are(dc, bang, 4, none, carets, classes, xs_none, "pbInClass none ! shin lamed"), "GetCharacterPlacementW places the carets as ScriptStringAnalyse", -6);
    gcp_of(dc, bang, 4, 0, GCP_REORDER | GCP_CLASSIN, bound, &gcp, out, order, dx, carets, classes, glyphs, "CLASSIN PREBOUNDRTL ! shin lamed");
    printf("'!' at %d, with GCPCLASS_PREBOUNDRTL at %u\n", plain_bang, order[0]);
    check(plain_bang == 0 && order[0] == 3, "GCPCLASS_PREBOUNDRTL binds the leading neutral right to left", -6);
    check(classes[0] == GCPCLASS_HEBREW, "lpClass[0] comes back the character's class, not the bound", -6);
    /* ScriptStringAnalyse's pbInClass takes no bound: its edges are
     * those with no classes. */
    ssa_carets_are(dc, bang, 4, bound, carets, classes, xs, "pbInClass PREBOUNDRTL ! shin lamed");
    check(memcmp(xs, xs_none, 4 * sizeof(int)) == 0, "pbInClass's GCPCLASS_PREBOUNDRTL changes nothing in ScriptStringAnalyse", -6);
    /* GCP_GLYPHSHAPE without GCP_REORDER: salam already in display
     * order is joined as salam reordered is. */
    static const WCHAR salam[] = L"\x0633\x0644\x0627\x0645";
    WCHAR shaped[32];
    int shaped_n;
    gcp_of(dc, salam, 4, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, 0, &gcp, out, order, dx, carets, classes, glyphs, "salam REORDER GLYPHSHAPE LIGATE");
    WCHAR visual[4] = {out[0], out[1], out[2], out[3]};
    shaped_n = gcp.nGlyphs;
    memcpy(shaped, glyphs, sizeof shaped);
    gcp_of(dc, visual, 4, 0, GCP_GLYPHSHAPE, 0, &gcp, out, order, dx, carets, classes, glyphs, "salam in display order GLYPHSHAPE");
    int same_glyphs = (int)gcp.nGlyphs == shaped_n && memcmp(shaped, glyphs, shaped_n * 2) == 0;
    printf("salam GCP_GLYPHSHAPE without GCP_REORDER: glyphs %s the reordered call's, out %s the input\n", same_glyphs ? "are" : "differ from", memcmp(out, visual, 8) == 0 ? "is" : "is not");
    check(same_glyphs, "GCP_GLYPHSHAPE without GCP_REORDER joins display-order text", -6);
    check(memcmp(out, visual, 8) == 0, "without GCP_REORDER lpOutString is the string", -6);
    ExtTextOutW(dc, 10, y, ETO_GLYPH_INDEX, 0, glyphs, gcp.nGlyphs, dx);
    TextOutW(ref, 10, y, salam, 4);
    int same = same_rows(y, 30);
    printf("salam display order: ExtTextOutW(ETO_GLYPH_INDEX) of GCP_GLYPHSHAPE's glyphs %s TextOutW\n", same ? "draws as" : "differs from");
    check(same, "GCP_GLYPHSHAPE's glyphs of display-order text draw as TextOutW", -6);
    y += 34;
    /* GCP_JUSTIFY with GCP_MAXEXTENT: the line, its trailing space with
     * it, widened to nMaxExtent. */
    static const WCHAR olam[] = L"\x05e9\x05dc\x05d5\x05dd \x05e2\x05d5\x05dc\x05dd ";
    int target = extent(ref, L"\x05e9\x05dc\x05d5\x05dd \x05e2\x05d5\x05dc\x05dd") + 21;
    DWORD placed = gcp_of(dc, olam, 10, target, GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT, 0, &gcp, out, order, dx, carets, classes, glyphs, "JUSTIFY shalom olam");
    int sum = 0;
    for (UINT g = 0; g < gcp.nGlyphs; g++)
        sum += dx[g];
    printf("JUSTIFY shalom olam: target %d, lpDx sum %d, width %lu, nMaxFit %d\n", target, sum, placed & 0xFFFF, gcp.nMaxFit);
    check(sum == target && (int)(placed & 0xFFFF) == target, "GCP_JUSTIFY widens lpDx to nMaxExtent", -6);
    check(gcp.nMaxFit == 10 && gcp.nGlyphs == 10, "GCP_JUSTIFY keeps the trailing space", -6);
    ExtTextOutW(dc, 10, y, ETO_IGNORELANGUAGE, 0, out, gcp.nMaxFit, dx);
    static const WCHAR latin[] = L"ab cd ef ";
    target = extent(ref, L"ab cd ef") + 13;
    placed = gcp_of(dc, latin, 9, target, GCP_JUSTIFY | GCP_MAXEXTENT, 0, &gcp, out, order, dx, carets, classes, glyphs, "JUSTIFY ab cd ef");
    sum = 0;
    for (int i = 0; i < gcp.nMaxFit; i++)
        sum += dx[i];
    printf("JUSTIFY ab cd ef: target %d, lpDx sum %d, width %lu, nMaxFit %d\n", target, sum, placed & 0xFFFF, gcp.nMaxFit);
    check(sum == target && gcp.nMaxFit == 9, "GCP_JUSTIFY of Latin widens lpDx to nMaxExtent", -6);
    ExtTextOutW(dc, 330, y, 0, 0, latin, gcp.nMaxFit, dx);
    y += 34;
    /* GCP_DIACRITIC: shin with a dagesh, lamed. */
    static const WCHAR pointed[] = L"\x05e9\x05bc\x05dc";
    gcp_of(dc, pointed, 3, 0, GCP_REORDER, 0, &gcp, out, order, dx, carets, classes, glyphs, "shin dagesh lamed");
    int dagesh = dx[order[1]];
    gcp_of(dc, pointed, 3, 0, GCP_REORDER | GCP_DIACRITIC, 0, &gcp, out, order, dx, carets, classes, glyphs, "shin dagesh lamed DIACRITIC");
    printf("dagesh's lpDx %d, with GCP_DIACRITIC %d\n", dagesh, dx[order[1]]);
    check(dagesh == dx[order[1]] && order[1] == order[0], "GCP_DIACRITIC changes nothing: the point is in its letter's cluster either way", -6);
    /* #820: DrawTextW's prefix underline under shin, the rightmost glyph
     * of "&shalom", with and without DT_RTLREADING. */
    TEXTMETRICW tm;
    for (int k = 0; k < 3; k++) {
        static const char *names[] = {"DejaVu Sans &shalom", "DejaVu Sans &shalom DT_RTLREADING", "System &shalom"};
        if (k == 2) {
            SelectObject(dc, GetStockObject(SYSTEM_FONT));
            SelectObject(ref, GetStockObject(SYSTEM_FONT));
        }
        GetTextMetricsW(ref, &tm);
        UINT rtl = k == 1 ? DT_RTLREADING : 0;
        RECT r;
        SetRect(&r, 10, y, 400, y + 30);
        DrawTextW(dc, L"&\x05e9\x05dc\x05d5\x05dd", 5, &r, DT_SINGLELINE | DT_NOCLIP | rtl);
        DrawTextW(ref, L"\x05e9\x05dc\x05d5\x05dd", 4, &r, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX | rtl);
        int first, last;
        differing(y + tm.tmAscent + 1, &first, &last);
        int width = extent(ref, L"\x05e9\x05dc\x05d5\x05dd"), shin = extent(ref, L"\x05e9");
        printf("%s: underline %d..%d, shin %d..%d\n", names[k], first, last, 10 + width - shin, 10 + width - 1);
        /* Under shin, a pixel to the right of its cell (a right-to-left
         * letter's). On the System font Hebrew is a fallback font's,
         * Windows' and OTW's each their own: printed alone. */
        if (k < 2) {
            check(first == 10 + width - shin + 1 && last == 10 + width, "DrawTextW's prefix underline is under shin, the rightmost glyph, a pixel to the right", -7);
            /* The rest alike: the underline row aside. */
            check(same_rows(y, tm.tmAscent + 1), "DrawTextW of &shalom draws shalom", -7);
        }
        PatBlt(ref, 0, y, W, 30, WHITENESS);
        y += 30;
    }
    /* ETO_PDY on the System font: a rise of 5 after the second character
     * lifts the rest, as TextOutW of the pieces there draws them. */
    static const WCHAR *pdy_texts[] = {L"abcd", L"ab\x0416\x0416"};
    static const char *pdy_names[] = {"System abcd", "System ab zhe zhe"};
    for (int k = 0; k < 2; k++) {
        const WCHAR *s = pdy_texts[k];
        int fit = 0, ext[8], pairs[16];
        SIZE size;
        GetTextExtentExPointW(ref, s, 4, 10000, &fit, ext, &size);
        for (int i = 0; i < 4; i++) {
            pairs[i * 2] = ext[i] - (i ? ext[i - 1] : 0);
            pairs[i * 2 + 1] = i == 1 ? 5 : 0;
        }
        ExtTextOutW(dc, 10, y + 6, ETO_PDY, 0, s, 4, pairs);
        TextOutW(ref, 10, y + 6, s, 2);
        TextOutW(ref, 10 + ext[1], y + 1, s + 2, 2);
        int same = same_rows(y, 30);
        printf("%s: ExtTextOutW(ETO_PDY) with a rise %s TextOutW of the pieces\n", pdy_names[k], same ? "draws as" : "differs from");
        check(same, "ETO_PDY's rise on a bitmap face lifts the rest", -7);
        y += 30;
    }
    /* Hebrew on the System font with a rise after final mem, the
     * leftmost glyph: the rest drawn higher (drawn only). */
    int fit = 0, ext[8], pairs[16];
    SIZE size;
    GetTextExtentExPointW(ref, L"\x05e9\x05dc\x05d5\x05dd", 4, 10000, &fit, ext, &size);
    for (int i = 0; i < 4; i++) {
        pairs[i * 2] = ext[i] - (i ? ext[i - 1] : 0);
        pairs[i * 2 + 1] = i == 3 ? 5 : 0;
    }
    ExtTextOutW(dc, 10, y + 6, ETO_PDY, 0, L"\x05e9\x05dc\x05d5\x05dd", 4, pairs);
    SelectObject(dc, old_a);
    SelectObject(ref, old_b);
    DeleteObject(tahoma);
}

/* #817: a right-to-left paragraph (ETO_RTLREADING, TA_RTLREADING,
 * DT_RTLREADING) of Latin text alone is ordered too: "abc." is drawn
 * ".abc", "(abc)" as it is. #816: the Arabic letter mark, a mark of
 * direction and an embedding draw nothing and take no room in TextOutW;
 * an isolate (a letter to GDI and Uniscribe) has a width. In DejaVu
 * Sans and on the System font. */
static void issue816(HDC dc, HDC ref, int y) {
    HFONT dejavu = font_of(L"DejaVu Sans", 24);
    HGDIOBJ old_a = SelectObject(dc, dejavu), old_b = SelectObject(ref, dejavu);
    for (int k = 0; k < 2; k++) {
        const char *name = k ? "System" : "DejaVu Sans";
        if (k) {
            SelectObject(dc, GetStockObject(SYSTEM_FONT));
            SelectObject(ref, GetStockObject(SYSTEM_FONT));
        }
        RECT r;
        ExtTextOutW(dc, 10, y, ETO_RTLREADING, 0, L"abc.", 4, 0);
        ExtTextOutW(dc, 110, y, ETO_RTLREADING, 0, L"(abc)", 5, 0);
        UINT align = SetTextAlign(dc, TA_RTLREADING);
        TextOutW(dc, 210, y, L"12.", 3);
        SetTextAlign(dc, align);
        SetRect(&r, 310, y, 400, y + 30);
        DrawTextW(dc, L".abc", 4, &r, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX | DT_RTLREADING);
        TextOutW(ref, 10, y, L".abc", 4);
        TextOutW(ref, 110, y, L"(abc)", 5);
        TextOutW(ref, 210, y, L".12", 3);
        TextOutW(ref, 310, y, L"abc.", 4);
        int same = same_rows(y, 30);
        printf("%s: a right-to-left paragraph of abc. (abc) 12. .abc %s .abc (abc) .12 abc.\n", name, same ? "draws as" : "differs from");
        check(same, "a right-to-left paragraph orders Latin text", -8);
        static const WCHAR marks[] = L"a\x061c\x200e\x202a\x202c" L"b";
        TextOutW(dc, 410, y, marks, 6);
        TextOutW(ref, 410, y, L"ab", 2);
        same = same_rows(y, 30);
        int with = extent(ref, marks), without = extent(ref, L"ab"), isolate = extent(ref, L"a\x2067" L"b");
        printf("%s: a ALM LRM LRE PDF b %s ab, width %d (ab %d); a RLI b is wider: %d\n", name, same ? "draws as" : "differs from", with, without, isolate > without);
        check(same && with == without, "the bidi controls draw nothing and take no room", -8);
        check(isolate > without, "an isolate has a width", -8);
        y += 30;
    }
    SelectObject(dc, old_a);
    SelectObject(ref, old_b);
    DeleteObject(dejavu);
}

/* The analysis' logical widths and each character's edges. */
static void measures_of(SCRIPT_STRING_ANALYSIS ssa, int n, int *widths, int *lead, int *trail) {
    ScriptStringGetLogicalWidths(ssa, widths);
    for (int i = 0; i < n; i++) {
        ScriptStringCPtoX(ssa, i, FALSE, &lead[i]);
        ScriptStringCPtoX(ssa, i, TRUE, &trail[i]);
    }
}

static int calc_width(HDC dc, const WCHAR *s, UINT flags) {
    RECT r = {0, 0, 1000, 100};
    DrawTextW(dc, s, lstrlenW(s), &r, DT_CALCRECT | DT_SINGLELINE | flags);
    return r.right - r.left;
}

/* ScriptStringXtoCP at every x of a cluster of `n` characters from
 * `first`, `w` wide, `at` from the string's start (its right end when
 * `rtl`; `total` the string's width): the exact n-th part x is in,
 * trailing from that part's middle on. */
static int cluster_hits(SCRIPT_STRING_ANALYSIS ssa, int first, int n, int at, int w, int total, int rtl) {
    int ok = 1;
    for (int g = rtl ? 1 : 0; g < w; g++) {
        int x = rtl ? total - at - g : at + g, ch = -9, trailing = -9;
        ScriptStringXtoCP(ssa, x, &ch, &trailing);
        int k = g * n / w;
        ok &= ch == first + k && trailing == (2 * n * g >= (2 * k + 1) * w);
    }
    return ok;
}

/* #853, #850, #852. */
static void issue853(HDC dc, HDC ref, int y) {
    HFONT dejavu = font_of(L"DejaVu Sans", 24);
    HGDIOBJ old_a = SelectObject(dc, dejavu), old_b = SelectObject(ref, dejavu);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    int widths[32], lead[32], trail[32];
    RECT r;
    /* DrawTextW of plain Latin text: ScriptStringOut's line (kerned,
     * "office" with its ffi ligature), not TextOutW's. */
    static const WCHAR *plain[] = {L"File", L"AV", L"To", L"office"};
    int x = 10;
    for (int k = 0; k < 4; k++) {
        const WCHAR *s = plain[k];
        SCRIPT_STRING_ANALYSIS ssa = analyse(dc, s, SSA_FALLBACK, 0, 0, 0, 0, "DejaVu Sans plain");
        int shaped = width_of(ssa), gdi = extent(dc, s), calc = calc_width(dc, s, DT_NOPREFIX), calc_prefix = calc_width(dc, s, 0);
        SetRect(&r, x, y, x + 150, y + 30);
        DrawTextW(dc, s, -1, &r, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX);
        ScriptStringFree(&ssa);
        printf("DrawTextW of %ls: DT_CALCRECT %d (without DT_NOPREFIX %d), ScriptString_pSize %d, GetTextExtentPoint32W %d\n", s, calc, calc_prefix, shaped, gdi);
        check(calc == shaped && calc_prefix == shaped, "DrawTextW measures a line as Uniscribe shapes it", -9);
        check(k == 3 ? shaped <= gdi : shaped < gdi, "DrawTextW kerns where GetTextExtentPoint32W does not", -9);
        x += 150;
    }
    /* The reference: ScriptStringOut's lines. */
    x = 10;
    for (int k = 0; k < 4; k++) {
        SCRIPT_STRING_ANALYSIS ssa = analyse(ref, plain[k], SSA_FALLBACK, 0, 0, 0, 0, "DejaVu Sans plain, reference");
        ScriptStringOut(ssa, x, y, 0, 0, 0, 0, FALSE);
        ScriptStringFree(&ssa);
        x += 150;
    }
    int same = same_rows(y, 30);
    printf("DrawTextW of File, AV, To, office %s ScriptStringOut\n", same ? "draws as" : "differs from");
    check(same, "DrawTextW draws a Latin line as ScriptStringOut does", -9);
    PatBlt(ref, 0, y, W, 30, WHITENESS);
    x = 10;
    for (int k = 0; k < 4; k++) {
        TextOutW(ref, x, y, plain[k], lstrlenW(plain[k]));
        x += 150;
    }
    same = same_rows(y, 30);
    printf("DrawTextW of File, AV, To, office %s TextOutW\n", same ? "draws as" : "differs from");
    check(!same, "TextOutW does not kern or ligate as DrawTextW does", -9);
    PatBlt(ref, 0, y, W, 30, WHITENESS);
    y += 30;
    /* A hidden prefix: the line is that of the text without it, the
     * prefix one more character of the cluster after it, the underline
     * from the prefix's leading edge to the letter's trailing one. */
    static const WCHAR *hot[] = {L"&File", L"F&ile", L"T&o", L"o&ffice", L"of&fice", L"off&ice", L"s&alam", L"&\x0633\x0644\x0627\x0645", L"\x0633&\x0644\x0627\x0645", L"\x0633\x0644&\x0627\x0645",
                                 L"&\x05e9\x05bc\x05dc", L"\x05e9&\x05bc\x05dc", L"&\x0628\x064e\x0628", L"\x0628&\x064e\x0628"};
    static const char *hot_names[] = {"&File", "F&ile", "T&o", "o&ffice", "of&fice", "off&ice", "s&alam (Latin)", "&salam", "s&alam", "sa&lam (lam &alef)", "&shin dagesh lamed", "shin &dagesh lamed",
                                      "&beh fatha beh", "beh &fatha beh"};
    /* The cluster the prefix is in: its first character, its count
     * (prefix included), whether its characters share it. */
    static const int cluster_first[] = {0, 1, 1, 1, 1, 1, 1, 0, 1, 1, 0, 0, 0, 0};
    static const int cluster_count[] = {2, 2, 2, 4, 4, 4, 2, 2, 3, 3, 3, 3, 3, 3};
    static const int cluster_whole[] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0};
    for (int k = 0; k < 14; k++) {
        const WCHAR *s = hot[k];
        int n = lstrlenW(s), amp = 0;
        WCHAR bare[32];
        while (s[amp] != '&')
            amp++;
        for (int i = 0, j = 0; i <= n; i++)
            if (i != amp)
                bare[j++] = s[i];
        int rtl = s[amp + 1] >= 0x590;
        SCRIPT_STRING_ANALYSIS ssa = analyse(dc, s, SSA_FALLBACK | SSA_HOTKEY, 0, 0, 0, 0, hot_names[k]);
        SCRIPT_STRING_ANALYSIS plain_ssa = analyse(dc, bare, SSA_FALLBACK, 0, 0, 0, 0, "without the prefix");
        int total = width_of(ssa), without = width_of(plain_ssa), bare_widths[32];
        ScriptStringGetLogicalWidths(plain_ssa, bare_widths);
        ScriptStringFree(&plain_ssa);
        measures_of(ssa, n, widths, lead, trail);
        printf("%s: edges", hot_names[k]);
        for (int i = 0; i < n; i++)
            printf(" %d..%d", lead[i], trail[i]);
        printf("\n");
        check(total == without && calc_width(dc, s, 0) == without, "a hidden prefix does not part the letters around it: the line is as wide as without it", -9);
        /* The cluster's width, and each character's part of it. */
        int first = cluster_first[k], count = cluster_count[k], cw = 0, shares = 1, edges = 1;
        for (int i = first; i < first + count; i++)
            cw += widths[i];
        int bare_cw = 0;
        for (int i = first; i < first + count - 1; i++)
            bare_cw += bare_widths[i];
        check(cw == bare_cw, "the prefix takes its width from the cluster after it", -9);
        int left = rtl ? lead[first] - cw : lead[first];
        for (int i = 0; i < count; i++) {
            shares &= widths[first + i] == (i + 1) * cw / count - i * cw / count;
            if (cluster_whole[k])
                edges &= rtl ? lead[first + i] == left + cw && trail[first + i] == left : lead[first + i] == left && trail[first + i] == left + cw;
            else if (rtl)
                edges &= lead[first + i] == left + (count - i) * cw / count && trail[first + i] == left + (count - i - 1) * cw / count;
            else
                edges &= lead[first + i] == left + i * cw / count && trail[first + i] == left + (i + 1) * cw / count;
        }
        check(shares, "a cluster's logical widths: each character ends at floor((k + 1) W / n)", -9);
        check(edges, cluster_whole[k] ? "a Hebrew cluster's characters all have its edges" : "a shared cluster's edges are at floor(k W / n) from its left", -9);
        /* The underline. */
        SetRect(&r, 10, y, 400, y + 30);
        DrawTextW(dc, s, n, &r, DT_SINGLELINE | DT_NOCLIP);
        DrawTextW(ref, bare, n - 1, &r, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX);
        int from, to;
        differing(y + tm.tmAscent + 1, &from, &to);
        int want_from = rtl ? 10 + trail[amp + 1] + 1 : 10 + lead[amp], want_to = rtl ? 10 + lead[amp] : 10 + trail[amp + 1] - 1;
        printf("%s: underline %d..%d, the prefix's and the letter's edges %d..%d\n", hot_names[k], from, to, want_from, want_to);
        check(from == want_from && to == want_to, "the underline goes from the prefix's leading edge to the letter's trailing one", -9);
        check(same_rows(y, tm.tmAscent + 1), "DrawTextW of a prefixed line draws the line without the prefix", -9);
        /* ScriptStringOut(SSA_HOTKEY) draws the same. */
        PatBlt(ref, 0, y, W, 30, WHITENESS);
        SCRIPT_STRING_ANALYSIS again = analyse(ref, s, SSA_FALLBACK | SSA_HOTKEY, 0, 0, 0, 0, "the reference");
        ScriptStringOut(again, 10, y, 0, 0, 0, 0, FALSE);
        ScriptStringFree(&again);
        check(same_rows(y, 30), "ScriptStringOut(SSA_HOTKEY) draws as DrawTextW", -9);
        /* ScriptStringXtoCP inside the cluster. */
        if (!cluster_whole[k]) {
            int at = rtl ? total - (left + cw) : left;
            check(cluster_hits(ssa, first, count, at, cw, total, rtl), "ScriptStringXtoCP takes the exact n-th part of a shared cluster", -9);
        } else {
            int ch = -9, trailing = -9;
            ScriptStringXtoCP(ssa, left + cw - 1, &ch, &trailing);
            check(ch == first && trailing == 0, "a whole cluster's leading half is its first character", -9);
            ScriptStringXtoCP(ssa, left + 1, &ch, &trailing);
            check(ch == first && trailing > 1, "a whole cluster's trailing half answers its characters' count", -9);
        }
        ScriptStringFree(&ssa);
        PatBlt(ref, 0, y, W, 30, WHITENESS);
        y += 30;
    }
    /* The far edge of a right-to-left line: past the end in Arabic, the
     * last character in Hebrew. */
    {
        int ch = -9, trailing = -9;
        SCRIPT_STRING_ANALYSIS ssa = analyse(dc, L"\x0633\x0644\x0627\x0645", SSA_FALLBACK, 0, 0, 0, 0, "salam");
        ScriptStringXtoCP(ssa, 0, &ch, &trailing);
        printf("salam: x 0 is %d/%d\n", ch, trailing);
        check(ch == 4 && trailing == 0, "x 0 of an Arabic line is past its end", -9);
        measures_of(ssa, 4, widths, lead, trail);
        check(cluster_hits(ssa, 1, 2, width_of(ssa) - lead[1], widths[1] + widths[2], width_of(ssa), 1), "lam-alef's halves in ScriptStringXtoCP", -9);
        ScriptStringFree(&ssa);
        ssa = analyse(dc, L"\x05e9\x05bc\x05dc", SSA_FALLBACK, 0, 0, 0, 0, "shin dagesh lamed");
        ScriptStringXtoCP(ssa, 0, &ch, &trailing);
        printf("shin dagesh lamed: x 0 is %d/%d\n", ch, trailing);
        check(ch == 2 && trailing == 1, "x 0 of a Hebrew line is its last character's trailing half", -9);
        ScriptStringXtoCP(ssa, -1, &ch, &trailing);
        check(ch == 3 && trailing == 0, "x -1 of a Hebrew line is past its end", -9);
        ScriptStringFree(&ssa);
        /* "x acute": a letter and its mark are whole too. */
        ssa = analyse(dc, L"x\x0301", SSA_FALLBACK, 0, 0, 0, 0, "x acute");
        measures_of(ssa, 2, widths, lead, trail);
        ScriptStringXtoCP(ssa, trail[0] - 1, &ch, &trailing);
        printf("x acute: edges %d..%d %d..%d, its last pixel is %d/%d\n", lead[0], trail[0], lead[1], trail[1], ch, trailing);
        check(lead[0] == 0 && lead[1] == 0 && trail[0] == trail[1] && trail[0] == width_of(ssa), "a letter and its combining mark have the cluster's edges", -9);
        check(ch == 0 && trailing == 2, "the cluster's trailing half answers 2 characters", -9);
        check(widths[0] == trail[0] / 2 && widths[0] + widths[1] == trail[0], "its logical widths are halves", -9);
        ScriptStringFree(&ssa);
    }
    /* A mark's fZeroWidth and fDiacritic: DejaVu Sans' GDEF classes the
     * dagesh, the fatha and the acute as marks. */
    {
        static const WCHAR *marked[] = {L"\x05e9\x05bc\x05dc", L"\x0628\x064e\x0628", L"x\x0301"};
        static const char *names[] = {"shin dagesh lamed", "beh fatha beh", "x acute"};
        for (int k = 0; k < 3; k++) {
            SCRIPT_ITEM items[8];
            WORD glyphs[16];
            SCRIPT_VISATTR va[16];
            HRESULT hr;
            int count = items_of(marked[k], 0, 0, items, names[k]);
            int n = shape_one(dc, marked[k], &items[0].a, glyphs, va, &hr);
            int marks = 0, others = 0;
            printf("%s: %d item(s), glyphs", names[k], count);
            for (int g = 0; g < n; g++) {
                printf(" %u(zw %d dia %d cs %d)", glyphs[g], va[g].fZeroWidth, va[g].fDiacritic, va[g].fClusterStart);
                marks += va[g].fZeroWidth && va[g].fDiacritic && !va[g].fClusterStart;
                others += !va[g].fZeroWidth && !va[g].fDiacritic && va[g].fClusterStart;
            }
            printf("\n");
            check(hr == S_OK && marks == 1 && others == n - 1, "a mark's glyph is fZeroWidth and fDiacritic by the font's GDEF, the letters neither", -9);
        }
    }
    /* #852: GetCharacterPlacementW on the System font. */
    {
        WCHAR out[32], glyphs[32];
        UINT order[32];
        int dx[32], carets[32];
        char classes[32];
        GCP_RESULTSW gcp;
        SelectObject(dc, GetStockObject(SYSTEM_FONT));
        int a = extent(dc, L"a"), b = extent(dc, L"b"), c = extent(dc, L"c"), d = extent(dc, L"d"), space = extent(dc, L" ");
        gcp_of(dc, L"a\x0416" L"b", 3, 0, 0, 0, &gcp, out, order, dx, carets, classes, glyphs, "System a zhe b");
        check(glyphs[0] == 'a' && glyphs[1] == 32 && glyphs[2] == 'b', "a raster font's glyphs are its characters, one it lacks the space", -9);
        check(dx[0] == a && dx[1] == 0 && dx[2] == b && carets[1] == a && carets[2] == a, "a character a raster font lacks has no width", -9);
        static const WCHAR mixed[] = L"ab \x05e9\x05dc\x05d5\x05dd cd";
        DWORD placed = gcp_of(dc, mixed, 10, 0, GCP_REORDER, 0, &gcp, out, order, dx, carets, classes, glyphs, "System ab shalom cd REORDER");
        static const UINT want_order[] = {0, 1, 2, 6, 5, 4, 3, 7, 8, 9};
        static const char want_classes[] = {1, 1, 1, 2, 2, 2, 2, 1, 1, 1};
        int blank = 1;
        for (int i = 3; i < 7; i++)
            blank &= glyphs[i] == 32 && dx[i] == 0 && carets[i] == a + b + space - 1;
        check(memcmp(order, want_order, sizeof want_order) == 0 && memcmp(classes, want_classes, 10) == 0, "GCP_REORDER on a raster font orders the line and classes it", -9);
        check(blank && (int)(placed & 0xFFFF) == a + b + 2 * space + c + d, "Hebrew on a raster font: blank glyphs of no width, the extent without them", -9);
        check(out[3] == 0x05dd && out[6] == 0x05e9 && carets[7] == a + b + space && carets[9] == a + b + 2 * space + c, "lpOutString is reordered and the carets are the glyphs' edges", -9);
        static const WCHAR digits[] = L"\x05e9\x05dc 12";
        int one = extent(dc, L"1"), two = extent(dc, L"2");
        gcp_of(dc, digits, 5, 0, GCP_REORDER, 0, &gcp, out, order, dx, carets, classes, glyphs, "System shin lamed 12 REORDER");
        check(order[0] == 4 && order[1] == 3 && order[2] == 2 && order[3] == 0 && order[4] == 1 && classes[0] == 2 && classes[2] == 2 && classes[3] == 4 && classes[4] == 4,
              "digits beside Hebrew: class 4, drawn first from the left", -9);
        check(carets[3] == one - 1 && carets[4] == one + two - 1 && carets[2] == one + two + space - 1 && carets[0] == one + two + space && carets[1] == one + two + space,
              "lpCaretPos takes its side from the class at the glyph's place", -9);
        static const WCHAR shalom[] = L"\x05e9\x05dc\x05d5\x05dd";
        gcp_of(dc, shalom, 4, 70, GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT, 0, &gcp, out, order, dx, carets, classes, glyphs, "System shalom JUSTIFY to 70");
        check(dx[0] == 23 && dx[1] == 23 && dx[2] == 24 && dx[3] == 0 && carets[0] == 69 && carets[3] == 22, "GCP_JUSTIFY on a raster font widens every glyph but the last", -9);
        gcp_of(dc, L"abc", 3, a + b + c + 40, GCP_JUSTIFY | GCP_MAXEXTENT, 0, &gcp, out, order, dx, carets, classes, glyphs, "System abc JUSTIFY +40");
        check(dx[0] == a + 20 && dx[1] == b + 20 && dx[2] == c, "GCP_JUSTIFY on a raster font: Latin letters too", -9);
    }
    /* #851: a sign beside a number at level 2 is in its item; with
     * fDigitSubstitute in a left-to-right paragraph the digits are at
     * level 2, laid out left to right, and a space is not theirs. */
    {
        SCRIPT_ITEM items[17];
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        state.uBidiLevel = 1;
        int count = items_of(L"12$", &control, &state, items, "12$ in a right-to-left paragraph");
        check(count == 1 && items[0].a.s.uBidiLevel == 2, "a currency sign after a number is in the number's item", -10);
        count = items_of(L"$12", &control, &state, items, "$12 in a right-to-left paragraph");
        check(count == 1 && items[0].a.s.uBidiLevel == 2, "a currency sign before a number is in the number's item", -10);
        count = items_of(L"(12)", &control, &state, items, "(12) in a right-to-left paragraph");
        check(count == 3, "brackets are not", -10);
        state.uBidiLevel = 0;
        count = items_of(L"12$", &control, &state, items, "12$");
        check(count == 2, "a number at level 0 keeps its sign apart", -10);
        state.fDigitSubstitute = 1;
        control.uDefaultLanguage = MAKELANGID(LANG_ARABIC, SUBLANG_ARABIC_EGYPT);
        count = items_of(L"123 abc", &control, &state, items, "123 abc with fDigitSubstitute");
        check(count == 2 && items[0].a.s.uBidiLevel == 2 && !items[0].a.fLayoutRTL && items[1].iCharPos == 3 && items[1].a.s.uBidiLevel == 0,
              "fDigitSubstitute's digits are at level 2, left to right, the space after them the next item's", -10);
        count = items_of(L"12 34", &control, &state, items, "12 34 with fDigitSubstitute");
        check(count == 3 && items[1].iCharPos == 2 && items[1].a.s.uBidiLevel == 0 && items[2].iCharPos == 3 && items[2].a.s.uBidiLevel == 2, "a space between substituted numbers is an item at level 0", -10);
        count = items_of(L"12.5", &control, &state, items, "12.5 with fDigitSubstitute");
        check(count == 1 && items[0].a.s.uBidiLevel == 2 && !items[0].a.fLayoutRTL, "a separator between substituted digits is in their item", -10);
    }
    SelectObject(dc, old_a);
    SelectObject(ref, old_b);
    DeleteObject(dejavu);
}

/* #865: how ScriptJustify shares `dx` among glyphs of classes
 * SCRIPT_JUSTIFY_NONE (0), CHARACTER (2) and BLANK (4), as measured on
 * Windows (oracle run 50362900312, uspprobe's `sj` lines): written out
 * here to hold ScriptJustify and GCP_JUSTIFY to it. `flags`: 1 for a
 * glyph with fZeroWidth. */
static void share(int *out, const int *takers, int count, int amount) {
    for (int k = 0; k < count; k++)
        out[takers[k]] += amount / count + (count - k <= amount % count);
}

static void justify_rule(const int *cls, const int *zero, const int *adv, int n, int dx, int *out) {
    int takers[32], blanks[32], chars[32], nt = 0, nb = 0, nc = 0;
    for (int i = 0; i < n; i++)
        out[i] = adv[i];
    if (dx == 0 || n == 0)
        return;
    if (dx < 0) {
        int all[32], less[32] = {0};
        if (n < 2 || cls[0] == 0)
            return;
        for (int i = 0; i < n; i++)
            all[i] = i;
        share(less, all, n, -dx);
        for (int i = 0; i < n; i++)
            out[i] -= less[i];
        return;
    }
    for (int i = 0; i < n - 1; i++) {
        if (cls[i] == 4)
            takers[nt++] = blanks[nb++] = i;
        else if (cls[i] == 2)
            takers[nt++] = chars[nc++] = i;
    }
    if (!nt)
        return;
    if (nb) {
        int sum = 0, counted = 0;
        for (int i = 0; i < n - 1; i++)
            if (!zero[i] && cls[i] != 0) {
                sum += adv[i];
                counted++;
            }
        int average = counted ? sum / counted : 0, limit = 3 * average;
        if (!nc || dx <= limit * nb) {
            share(out, blanks, nb, dx);
            return;
        }
        for (int k = 0; k < nb; k++)
            out[blanks[k]] += limit;
        dx -= limit * nb;
        if (dx / nc < (average + 2) / 4) {
            int odd = dx % nc;
            share(out, takers, nt, dx - odd);
            for (int k = nc - odd; k < nc; k++)
                out[chars[k]]++;
            return;
        }
    }
    share(out, takers, nt, dx);
}

static int justified_as_the_rule(const int *cls, const int *adv, int n, int dx, const char *what) {
    SCRIPT_VISATTR va[32];
    int got[32], want[32], zero[32] = {0}, same = 1;
    memset(va, 0, sizeof va);
    for (int i = 0; i < n; i++) {
        va[i].uJustification = cls[i];
        va[i].fClusterStart = 1;
    }
    HRESULT hr = ScriptJustify(va, adv, n, dx, 1, got);
    justify_rule(cls, zero, adv, n, dx, want);
    for (int i = 0; i < n; i++)
        same &= got[i] == want[i];
    /* S_FALSE and the advances as they were when there is nothing to
     * do for two glyphs or more: no glyph before the last takes width,
     * or narrower and the first glyph is of no class. */
    HRESULT expected = S_OK;
    {
        int takers = 0;
        for (int i = 0; i < n - 1; i++)
            takers += cls[i] == 2 || cls[i] == 4;
        if (n >= 2 && (dx > 0 ? !takers : cls[0] == 0))
            expected = S_FALSE;
    }
    if (!same || hr != expected) {
        printf("ScriptJustify %s by %d: hr=%08lx", what, dx, hr);
        for (int i = 0; i < n; i++)
            printf(" %d:%d>%d(%d)", cls[i], adv[i], got[i], want[i]);
        printf("\n");
    }
    return same && hr == expected;
}

/* #865 (justification past the blanks' limit), #869 (a raster font's
 * precomposed glyphs), #867 (fNumericOverride's items), #868 (letters
 * with a mark are an item). */
static void issue865(HDC dc) {
    /* "ab cd" as the System font has it. */
    static const int ab_cd[] = {2, 2, 4, 2, 2}, widths[] = {8, 8, 4, 7, 8};
    static const int steps[] = {13, 18, 19, 40, -7};
    int all = 1;
    for (int k = 0; k < 5; k++)
        all &= justified_as_the_rule(ab_cd, widths, 5, steps[k], "ab cd");
    check(all, "ScriptJustify widens a blank to three times the average advance, then every glyph but the last", -11);
    {
        SCRIPT_VISATTR va[5];
        int got[5];
        memset(va, 0, sizeof va);
        for (int i = 0; i < 5; i++) {
            va[i].uJustification = ab_cd[i];
            va[i].fClusterStart = 1;
        }
        ScriptJustify(va, widths, 5, 40, 1, got);
        printf("ScriptJustify ab cd by 40: %d %d %d %d %d\n", got[0], got[1], got[2], got[3], got[4]);
        check(got[0] == 13 && got[1] == 13 && got[2] == 28 && got[3] == 13 && got[4] == 8, "ab cd of 8 8 4 7 8 made 40 wider is 13 13 28 13 8", -11);
        ScriptJustify(va, widths, 2, -20, 1, got);
        check(got[0] == -2 && got[1] == -2, "a narrower line's advances go under 0", -11);
    }
    /* Made-up lines. */
    unsigned seed = 865;
    int wrong = 0;
    for (int line = 0; line < 400; line++) {
        static const int kinds[] = {2, 2, 2, 4, 4, 0};
        int cls[9], adv[9], n, dx;
        seed = seed * 1103515245u + 12345u;
        n = 2 + (seed >> 16) % 8;
        for (int i = 0; i < n; i++) {
            seed = seed * 1103515245u + 12345u;
            cls[i] = kinds[(seed >> 16) % 6];
            adv[i] = line % 3 == 0 ? 10 : 1 + (seed >> 20) % 20;
        }
        seed = seed * 1103515245u + 12345u;
        dx = line % 5 == 4 ? -1 - (int)((seed >> 16) % 30) : 1 + (int)((seed >> 16) % 150);
        wrong += !justified_as_the_rule(cls, adv, n, dx, "a made-up line");
    }
    printf("ScriptJustify: %d of 400 made-up lines not as the rule\n", wrong);
    check(wrong == 0, "ScriptJustify shares the width among blanks and characters by the measured rule", -11);
    /* GCP_JUSTIFY on the System font is the same rule. */
    {
        WCHAR out[32], glyphs[32];
        UINT order[32];
        int dx[32], carets[32], cls[32], adv[32], zero[32] = {0}, want[32];
        char classes[32];
        GCP_RESULTSW gcp;
        HGDIOBJ old = SelectObject(dc, GetStockObject(SYSTEM_FONT));
        static const WCHAR *texts[] = {L"ab cd", L"ab cd", L"ab cd ef", L"ab \x05e9\x05dc\x05d5\x05dd cd", L"a b c d e f"};
        static const int more[] = {13, 40, 90, 70, 200};
        all = 1;
        for (int k = 0; k < 5; k++) {
            const WCHAR *s = texts[k];
            int n = lstrlenW(s), total = 0, same = 1;
            for (int i = 0; i < n; i++) {
                int byte = s[i] < 0x100;
                adv[i] = byte ? extent(dc, (WCHAR[]){s[i], 0}) : 0;
                cls[i] = s[i] == ' ' ? 4 : 2;
                total += adv[i];
            }
            justify_rule(cls, zero, adv, n, more[k], want);
            gcp_of(dc, s, n, total + more[k], GCP_JUSTIFY | GCP_MAXEXTENT, 0, &gcp, out, order, dx, carets, classes, glyphs, "System JUSTIFY past the limit");
            for (int i = 0; i < n; i++)
                same &= dx[i] == want[i];
            if (!same) {
                printf("  the rule:");
                for (int i = 0; i < n; i++)
                    printf(" %d", want[i]);
                printf("\n");
            }
            all &= same;
        }
        check(all, "GCP_JUSTIFY on a raster font widens its spaces to the limit, then every glyph but the last", -11);
        /* #869: a letter and its one mark are the precomposed glyph. */
        static const WCHAR e_acute_b[] = L"e\x0301" L"b", two_marks[] = L"a\x0301\x0301", ogonek[] = L"a\x0328";
        int e_acute = extent(dc, L"\x00e9"), b = extent(dc, L"b"), a = extent(dc, L"a");
        gcp_of(dc, e_acute_b, 3, 0, GCP_REORDER | GCP_GLYPHSHAPE, 0, &gcp, out, order, dx, carets, classes, glyphs, "System e acute b GLYPHSHAPE");
        check(gcp.nGlyphs == 2 && glyphs[0] == 0xe9 && glyphs[1] == 'b', "a raster font's letter and mark are the precomposed character's glyph", -11);
        check(order[0] == 0 && order[1] == 0 && order[2] == 1 && dx[0] == e_acute && dx[1] == b && carets[0] == 0 && carets[1] == 0 && carets[2] == e_acute,
              "both characters are at that glyph, as wide as it", -11);
        check(out[0] == 'e' && out[1] == 0x0301 && out[2] == 'b', "lpOutString keeps the letter and the mark", -11);
        gcp_of(dc, e_acute_b, 3, 0, 0, 0, &gcp, out, order, dx, carets, classes, glyphs, "System e acute b");
        check(gcp.nGlyphs == 3 && glyphs[0] == 0xe9 && glyphs[1] == 'b' && order[1] == 0 && order[2] == 1, "without GCP_GLYPHSHAPE nGlyphs is the string's length, the glyphs the same", -11);
        gcp_of(dc, two_marks, 3, 0, GCP_REORDER | GCP_GLYPHSHAPE, 0, &gcp, out, order, dx, carets, classes, glyphs, "System a acute acute");
        check(gcp.nGlyphs == 3 && glyphs[0] == 'a' && glyphs[1] == 32 && glyphs[2] == 32 && dx[0] == a && dx[1] == 0, "a letter with two marks is not composed", -11);
        gcp_of(dc, ogonek, 2, 0, GCP_REORDER | GCP_GLYPHSHAPE, 0, &gcp, out, order, dx, carets, classes, glyphs, "System a ogonek");
        check(gcp.nGlyphs == 2 && glyphs[0] == 'a' && glyphs[1] == 32, "nor a pair whose character the font lacks", -11);
        SelectObject(dc, old);
    }
    /* #868: letters with a combining mark are an item, the letters after
     * the mark the next one. */
    {
        SCRIPT_ITEM items[17];
        int count = items_of(L"abx\x0301" L"cd", 0, 0, items, "abx acute cd");
        check(count == 2 && items[1].iCharPos == 4, "the letters up to a mark are an item, those after it the next", -11);
        count = items_of(L"ab x\x0301 cd", 0, 0, items, "ab x-acute cd");
        check(count == 3 && items[1].iCharPos == 3 && items[2].iCharPos == 6, "a word with a mark is an item between its neighbours", -11);
        count = items_of(L"a\x0301 b\x0301", 0, 0, items, "a-acute b-acute");
        check(count == 1, "two words with marks are one item", -11);
        count = items_of(L"a\x0301" L"b\x0301" L"c", 0, 0, items, "a acute b acute c");
        check(count == 2 && items[1].iCharPos == 4, "the item runs to the last mark", -11);
        count = items_of(L"12a\x0301", 0, 0, items, "12 a acute");
        check(count == 2 && items[1].iCharPos == 2, "digits before the letter are not in it", -11);
        count = items_of(L"ab \x00e9 cd", 0, 0, items, "ab e-acute cd");
        check(count == 1, "a precomposed letter is no such item", -11);
    }
    /* #867: fNumericOverride's digits are letters of their embedding's
     * direction: at paragraph level 1 an item at level 1, right to left,
     * with the space beside them; a sign between them is not theirs;
     * Arabic-Indic digits stay numbers. */
    {
        SCRIPT_ITEM items[17];
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        control.fNumericOverride = 1;
        state.uBidiLevel = 1;
        int count = items_of(L"abc 123", &control, &state, items, "abc 123 (fNumericOverride, level 1)");
        check(count == 2 && items[0].a.s.uBidiLevel == 2 && items[1].iCharPos == 3 && items[1].a.s.uBidiLevel == 1 && items[1].a.fRTL,
              "fNumericOverride in a right-to-left paragraph: the space and the digits one item at level 1", -11);
        count = items_of(L"123 abc", &control, &state, items, "123 abc (fNumericOverride, level 1)");
        check(count == 2 && items[0].a.s.uBidiLevel == 1 && items[0].a.fRTL && items[1].iCharPos == 4 && items[1].a.s.uBidiLevel == 2, "the digits take the space after them", -11);
        count = items_of(L"12.5", &control, &state, items, "12.5 (fNumericOverride, level 1)");
        check(count == 3 && items[2].a.s.uBidiLevel == 1, "a separator between overridden digits is an item of its own", -11);
        count = items_of(L"\x0633 12", &control, &state, items, "seen 12 (fNumericOverride, level 1)");
        check(count == 1, "the digits are in an Arabic letter's item", -11);
        count = items_of(L"\x0661\x0662", &control, &state, items, "Arabic-Indic 12 (fNumericOverride, level 1)");
        check(count == 1 && items[0].a.s.uBidiLevel == 2 && !items[0].a.fRTL, "Arabic-Indic digits stay a number at level 2", -11);
        state.uBidiLevel = 0;
        count = items_of(L"\x05d0 12", &control, &state, items, "alef 12 (fNumericOverride, level 0)");
        check(count == 2 && items[1].iCharPos == 1 && items[1].a.s.uBidiLevel == 0, "after Hebrew in a left-to-right paragraph: the space and the digits one item at level 0", -11);
        count = items_of(L"abc 123", &control, &state, items, "abc 123 (fNumericOverride, level 0)");
        check(count == 2 && items[1].iCharPos == 4, "a left-to-right line keeps its number item", -11);
    }
}

/* #849, #833: Arabic justified by kashidas. ScriptJustify's kashida
 * points (made-up classes: the shares are no font's), then DejaVu
 * Sans' salam: ScriptShape's classes, GetCharacterPlacementW's
 * GCP_KASHIDA glyphs and SSA_FIT's widths, all relative to the font's
 * own advances and kashida glyph. */
static void issue849(HDC dc) {
    static const struct {
        int n, cls[7], adv[7], dx, min, gain[7];
        HRESULT hr;
        const char *what;
    } rows[] = {
        {7, {9, 12, 0, 1, 9, 12, 0}, {24, 7, 7, 8, 24, 7, 7}, 13, 7, {0, 13, 0, 0, 0, 0, 0}, S_OK, "one kashida fits: the first word's point"},
        {7, {9, 12, 0, 1, 9, 12, 0}, {24, 7, 7, 8, 24, 7, 7}, 15, 7, {0, 8, 0, 0, 0, 7, 0}, S_OK, "two fit: a point a word"},
        {7, {9, 12, 0, 1, 9, 12, 0}, {24, 7, 7, 8, 24, 7, 7}, 6, 7, {0, 0, 0, 6, 0, 0, 0}, S_OK, "under a kashida: the blank"},
        {3, {9, 12, 0}, {24, 7, 7}, 5, 7, {1, 2, 2}, S_OK, "under a kashida and no blank: every glyph"},
        {3, {9, 12, 0}, {24, 7, 7}, 5, 0, {0, 0, 0}, S_OK, "iMinKashida 0: no kashida"},
        {3, {0, 7, 14}, {15, 14, 20}, 13, 7, {0, 0, 13}, S_OK, "a SEEN takes its kashida itself"},
        {3, {13, 12, 0}, {10, 7, 7}, 13, 7, {0, 0, 13}, S_OK, "BARA before BA: two glyphs on"},
        {4, {13, 0, 13, 0}, {9, 9, 9, 9}, 8, 4, {0, 0, 0, 8}, S_OK, "the last of equal BARAs"},
        {3, {7, 1, 8}, {10, 5, 7}, 13, 6, {0, 0, 7}, S_OK, "a point whose taker is a blank loses its share"},
        {3, {0, 0, 7}, {7, 7, 7}, 5, 1, {0, 0, 0}, S_FALSE, "the last glyph is no point"},
        {2, {0, 14}, {9, 9}, 8, 4, {0, 8}, S_OK, "but a SEEN that ends the line is"},
        {3, {9, 0x200, 14}, {10, 0, 20}, 13, 7, {0, 13, 0}, S_OK, "a SEEN's kashida goes left of its marks"},
    };
    for (int r = 0; r < (int)(sizeof rows / sizeof rows[0]); r++) {
        SCRIPT_VISATTR va[7];
        int got[7], same = 1;
        memset(va, 0, sizeof va);
        for (int i = 0; i < rows[r].n; i++) {
            va[i].uJustification = rows[r].cls[i] & 15;
            va[i].fDiacritic = (rows[r].cls[i] & 0x200) != 0;
            va[i].fClusterStart = !va[i].fDiacritic;
        }
        HRESULT hr = ScriptJustify(va, rows[r].adv, rows[r].n, rows[r].dx, rows[r].min, got);
        printf("ScriptJustify kashida row %d: hr=%08lx", r, hr);
        for (int i = 0; i < rows[r].n; i++) {
            printf(" %d", got[i] - rows[r].adv[i]);
            same &= got[i] - rows[r].adv[i] == rows[r].gain[i];
        }
        printf("\n");
        check(same && hr == rows[r].hr, rows[r].what, -12);
    }
    HFONT font = font_of(L"DejaVu Sans", 24), old = SelectObject(dc, font);
    static const WCHAR salam[] = L"\x0633\x0644\x0627\x0645";
    /* From the left: meem (alone), lam-alef (the lam medial), seen
     * (initial). */
    SCRIPT_ITEM items[8];
    int count = 0;
    WORD shaped[32];
    SCRIPT_VISATTR va[32];
    memset(va, 0, sizeof va);
    ScriptItemize(salam, 4, 7, 0, 0, items, &count);
    int ng = shape_one(dc, salam, &items[0].a, shaped, va, 0);
    printf("salam: %d glyphs, uJustification %d %d %d\n", ng, va[0].uJustification, va[1].uJustification, va[2].uJustification);
    check(ng == 3 && va[0].uJustification == 0 && va[1].uJustification == 7 && va[2].uJustification == 14, "ScriptShape: an Arabic letter's uJustification is its form's kashida class", -12);
    SCRIPT_CACHE sc = 0;
    SCRIPT_FONTPROPERTIES fp = {sizeof fp};
    ABC abc = {0};
    ScriptGetFontProperties(dc, &sc, &fp);
    ScriptFreeCache(&sc);
    GetCharABCWidthsI(dc, fp.wgKashida, 1, 0, &abc);
    int kw = abc.abcA + (int)abc.abcB + abc.abcC;
    printf("kashida glyph %u, %d wide\n", fp.wgKashida, kw);
    GCP_RESULTSW gcp;
    WCHAR out[32], glyphs[32], plain_glyphs[32];
    UINT order[32], plain_order[32];
    int dx[32], carets[32], plain_dx[32];
    char classes[32];
    DWORD flags = GCP_REORDER | GCP_GLYPHSHAPE;
    DWORD plain = gcp_of(dc, salam, 4, 0, flags, 0, &gcp, out, plain_order, plain_dx, carets, classes, plain_glyphs, "salam placed");
    int natural = plain & 0xFFFF, more = 2 * kw - 1;
    check(gcp.nGlyphs == 3 && kw > 1, "salam is three glyphs and the font has a kashida", -12);
    /* A kashida and most of another wider: two kashida glyphs before
     * the seen, the first the narrower; lpOrder as it was. */
    DWORD wide = gcp_of(dc, salam, 4, natural + more, flags | GCP_JUSTIFY | GCP_KASHIDA | GCP_MAXEXTENT, 0, &gcp, out, order, dx, carets, classes, glyphs, "salam GCP_KASHIDA");
    check((int)(wide & 0xFFFF) == natural + more && gcp.nGlyphs == 5 && gcp.nMaxFit == 4, "GCP_KASHIDA: the line is as wide as asked, two glyphs longer", -12);
    check(glyphs[0] == plain_glyphs[0] && glyphs[1] == plain_glyphs[1] && glyphs[2] == fp.wgKashida && glyphs[3] == fp.wgKashida && glyphs[4] == plain_glyphs[2], "GCP_KASHIDA: kashida glyphs before the seen", -12);
    check(dx[0] == plain_dx[0] && dx[1] == plain_dx[1] && dx[2] == kw - 1 && dx[3] == kw && dx[4] == plain_dx[2], "GCP_KASHIDA: the first kashida the narrower, the letters as wide as before", -12);
    check(!memcmp(order, plain_order, 4 * sizeof order[0]), "GCP_KASHIDA: lpOrder is the line's without the kashidas", -12);
    check(carets[0] == dx[0] + dx[1] + dx[2] - 1, "GCP_KASHIDA: a caret is at the glyph lpOrder names", -12);
    /* Under a kashida's width: nothing to widen, no space. */
    DWORD under = gcp_of(dc, salam, 4, natural + kw - 1, flags | GCP_JUSTIFY | GCP_KASHIDA | GCP_MAXEXTENT, 0, &gcp, out, order, dx, carets, classes, glyphs, "salam GCP_KASHIDA under a kashida");
    check((int)(under & 0xFFFF) == natural && gcp.nGlyphs == 3, "GCP_KASHIDA under a kashida's width leaves the line", -12);
    /* SSA_FIT: the seen's logical width grows by all of it; under a
     * kashida's width every glyph shares. */
    int widths[8] = {0}, fitted[8] = {0};
    SCRIPT_STRING_ANALYSIS ssa = analyse(dc, salam, 0, 0, 0, 0, 0, "salam");
    if (ssa) {
        ScriptStringGetLogicalWidths(ssa, widths);
        ScriptStringFree(&ssa);
    }
    ssa = analyse(dc, salam, SSA_FIT, natural + more, 0, 0, 0, "salam SSA_FIT");
    if (ssa) {
        ScriptStringGetLogicalWidths(ssa, fitted);
        ScriptStringFree(&ssa);
    }
    check(fitted[0] == widths[0] + more && fitted[1] == widths[1] && fitted[2] == widths[2] && fitted[3] == widths[3], "SSA_FIT: the kashida point's letter takes the width", -12);
    ssa = analyse(dc, salam, SSA_FIT, natural + 2, 0, 0, 0, "salam SSA_FIT under a kashida");
    if (ssa) {
        ScriptStringGetLogicalWidths(ssa, fitted);
        ScriptStringFree(&ssa);
    }
    check(fitted[0] + fitted[1] + fitted[2] + fitted[3] == natural + 2 && fitted[0] == widths[0] + 1, "SSA_FIT under a kashida's width: the glyphs share it, the last ones first", -12);
    SelectObject(dc, old);
    DeleteObject(font);
}

/* The fonts OTW ships, beside the program (the checks that print glyph
 * numbers use them, so Windows and OTW shape the same font files). */
static void load_fonts(void) {
    static const WCHAR *files[] = {L"DejaVuSans.ttf", L"Carlito-Regular.ttf"};
    WCHAR path[MAX_PATH + 32];
    DWORD n = GetModuleFileNameW(0, path, MAX_PATH);
    while (n > 0 && path[n - 1] != '\\')
        n--;
    for (int k = 0; k < 2; k++) {
        lstrcpyW(path + n, files[k]);
        printf("AddFontResourceExW(%ls): %d\n", files[k], AddFontResourceExW(path, FR_PRIVATE, 0));
    }
}

int main(void) {
    printf("pointer size %d\n", (int)sizeof(void *));
    load_fonts();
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
    issue799(a, b, 800);
    gdi_complex(a, b, 900);
    issue806(a, 1110);
    issue809(a, b, 1230);
    issue819(a, b, 1440);
    issue816(a, b, 1735);
    issue853(a, b, 1800);
    issue865(a);
    issue849(a);
    save("USP10.BMP", bits_a);
    printf("%d checks, %d failed\n", checks, failures);
    return failures;
}
