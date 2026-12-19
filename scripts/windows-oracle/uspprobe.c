/* What Windows' Uniscribe and GDI do where OTW had only guessed (#829,
 * #816, #817, #833): ScriptShapeOpenType's arguments, SSA_FIT, the items
 * of isolates and embeddings, ScriptShape of the bidi controls, GDI's
 * TextOutW of them, ExtTextOutW(ETO_RTLREADING) of Latin text, and
 * GetCharacterPlacementW's flags. Run by the windows-oracle workflow:
 *
 *     cl /nologo /W3 uspprobe.c usp10.lib gdi32.lib user32.lib
 *     uspprobe.exe REPO\fonts
 *
 * The fonts OTW ships (DejaVu Sans, Carlito, Caladea, Liberation Sans)
 * are loaded from the folder given, so the glyph numbers printed are
 * those OTW's tests can ask for; Tahoma, Segoe UI and the System font
 * are Windows' own. */
#include <windows.h>
#include <usp10.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

#define W 420
#define H 48
static DWORD *bits;
static HDC dc;

#define TAG(a, b, c, d) ((OPENTYPE_TAG)((a) | (b) << 8 | (c) << 16 | (DWORD)(d) << 24))

static void clear(void) {
    PatBlt(dc, 0, 0, W, H, WHITENESS);
}

/* The picture: a hash of its pixels and the first and last inked column. */
typedef struct { unsigned hash; int left, right, top, bottom; } SHOT;
static SHOT shot(void) {
    SHOT s = {2166136261u, -1, -1, -1, -1};
    for (int y = 0; y < H; y++)
        for (int x = 0; x < W; x++) {
            DWORD p = bits[y * W + x] & 0xFFFFFF;
            s.hash = (s.hash ^ p) * 16777619u;
            if (p != 0xFFFFFF) {
                if (s.left < 0 || x < s.left)
                    s.left = x;
                if (x > s.right)
                    s.right = x;
                if (s.top < 0)
                    s.top = y;
                s.bottom = y;
            }
        }
    return s;
}

/* The pixels kept, and where the picture differs from them now. */
static DWORD kept[W * H];
static void keep(void) {
    memcpy(kept, bits, sizeof kept);
}
static void print_changed(void) {
    int l = -1, r = -1, t = -1, b = -1, n = 0;
    for (int y = 0; y < H; y++)
        for (int x = 0; x < W; x++)
            if ((bits[y * W + x] ^ kept[y * W + x]) & 0xFFFFFF) {
                n++;
                if (l < 0 || x < l)
                    l = x;
                if (x > r)
                    r = x;
                if (t < 0)
                    t = y;
                b = y;
            }
    printf("%d pixels changed, columns %d..%d rows %d..%d", n, l, r, t, b);
}

static HFONT font_of(const WCHAR *face, int height, int charset) {
    return CreateFontW(-height, 0, 0, 0, FW_NORMAL, 0, 0, 0, charset, 0, 0, 0, 0, face);
}

static int extent(const WCHAR *s, int n) {
    SIZE e = {0, 0};
    GetTextExtentPoint32W(dc, s, n, &e);
    return e.cx;
}

static void hex(const WCHAR *s, int n) {
    for (int i = 0; i < n; i++)
        printf("%s%04x", i ? " " : "", s[i]);
}

static void print_items(const char *what, const WCHAR *s, SCRIPT_CONTROL *c, SCRIPT_STATE *st) {
    SCRIPT_ITEM items[32];
    int count = 0;
    HRESULT hr = ScriptItemize(s, lstrlenW(s), 31, c, st, items, &count);
    printf("items %s: hr=%08lx", what, hr);
    for (int i = 0; i < count; i++)
        printf(" [%d level %d rtl %d layoutrtl %d override %d digits %d]", items[i].iCharPos, items[i].a.s.uBidiLevel, items[i].a.fRTL, items[i].a.fLayoutRTL,
               items[i].a.s.fOverrideDirection, items[i].a.s.fDigitSubstitute);
    printf("\n");
}

/* Every item of `s` shaped and placed in the DC's font. */
static void shape(const char *what, const WCHAR *s, SCRIPT_CONTROL *c, SCRIPT_STATE *st, int inhibit_swap, int inhibit_ligate) {
    SCRIPT_ITEM items[32];
    int count = 0, n = lstrlenW(s);
    SCRIPT_CACHE sc = 0;
    ScriptItemize(s, n, 31, c, st, items, &count);
    for (int k = 0; k < count; k++) {
        int start = items[k].iCharPos, len = items[k + 1].iCharPos - start, ng = 0, adv[64];
        WORD glyphs[64], clusters[64];
        SCRIPT_VISATTR va[64];
        GOFFSET off[64];
        ABC abc;
        SCRIPT_ANALYSIS a = items[k].a;
        a.s.fInhibitSymSwap = inhibit_swap;
        a.s.fInhibitLigate = inhibit_ligate;
        HRESULT hr = ScriptShape(dc, &sc, s + start, len, 64, &a, glyphs, clusters, va, &ng);
        printf("shape %s item %d (", what, k);
        hex(s + start, len);
        printf(") level %d rtl %d noglyphindex %d hr=%08lx glyphs", a.s.uBidiLevel, a.fRTL, a.fNoGlyphIndex, hr);
        if (FAILED(hr)) {
            printf("\n");
            continue;
        }
        for (int g = 0; g < ng; g++)
            printf(" %u", glyphs[g]);
        printf(" zerowidth");
        for (int g = 0; g < ng; g++)
            printf(" %d", va[g].fZeroWidth);
        printf(" diacritic");
        for (int g = 0; g < ng; g++)
            printf(" %d", va[g].fDiacritic);
        printf(" clusters");
        for (int i = 0; i < len; i++)
            printf(" %u", clusters[i]);
        hr = ScriptPlace(dc, &sc, glyphs, ng, va, &a, adv, off, &abc);
        printf(" place hr=%08lx advances", hr);
        for (int g = 0; g < ng; g++)
            printf(" %d", adv[g]);
        printf(" offsets");
        for (int g = 0; g < ng; g++)
            printf(" %ld,%ld", (long)off[g].du, (long)off[g].dv);
        printf("\n");
    }
    ScriptFreeCache(&sc);
}

static void font_props(const char *what) {
    SCRIPT_CACHE sc = 0;
    SCRIPT_FONTPROPERTIES fp = {sizeof fp};
    WCHAR face[64] = {0};
    TEXTMETRICW tm;
    GetTextFaceW(dc, 64, face);
    GetTextMetricsW(dc, &tm);
    HRESULT hr = ScriptGetFontProperties(dc, &sc, &fp);
    printf("font %s: face \"%ls\" charset %d pitch %02x height %ld; props hr=%08lx blank %u default %u invalid %u kashida %u; GetFontLanguageInfo %08lx\n", what, face,
           tm.tmCharSet, tm.tmPitchAndFamily, tm.tmHeight, hr, fp.wgBlank, fp.wgDefault, fp.wgInvalid, fp.wgKashida, GetFontLanguageInfo(dc));
    ScriptFreeCache(&sc);
}

/* ScriptShapeOpenType and ScriptPlaceOpenType: which arguments Windows
 * takes. */
static void opentype(const char *face_name) {
    static const WCHAR office[] = L"office", av[] = L"AV";
    SCRIPT_ITEM items[4];
    OPENTYPE_TAG item_tags[4] = {0};
    int count = 0;
    SCRIPT_CACHE sc = 0;
    ScriptItemize(office, 6, 3, 0, 0, items, &count);
    SCRIPT_ANALYSIS plain = items[0].a;
    HRESULT hr = ScriptItemizeOpenType(office, 6, 3, 0, 0, items, item_tags, &count);
    printf("ot %s: ScriptItemizeOpenType hr=%08lx tag %.4s, analysis %s ScriptItemize's\n", face_name, hr, (char *)&item_tags[0],
           memcmp(&plain, &items[0].a, sizeof plain) ? "differs from" : "is");
    OPENTYPE_FEATURE_RECORD liga_off = {TAG('l', 'i', 'g', 'a'), 0}, liga_on = {TAG('l', 'i', 'g', 'a'), 1}, kern_off = {TAG('k', 'e', 'r', 'n'), 0};
    TEXTRANGE_PROPERTIES r_off = {&liga_off, 1}, r_on = {&liga_on, 1}, r_none = {0, 0}, r_kern = {&kern_off, 1};
    TEXTRANGE_PROPERTIES *p_off[1] = {&r_off}, *p_on[1] = {&r_on}, *p_none[1] = {&r_none}, *p_kern[1] = {&r_kern};
    int six[1] = {6}, two[1] = {2};
    struct { const char *what; OPENTYPE_TAG script, lang; int *lengths; TEXTRANGE_PROPERTIES **ranges; int nranges, max; } v[] = {
        {"script 0, lang 0, liga off, 16 glyphs (the guest's)", 0, 0, six, p_off, 1, 16},
        {"script 0, lang 0, liga off, 64 glyphs", 0, 0, six, p_off, 1, 64},
        {"latn, lang 0, liga off, 16 glyphs", TAG('l', 'a', 't', 'n'), 0, six, p_off, 1, 16},
        {"latn, lang 0, liga off, 64 glyphs", TAG('l', 'a', 't', 'n'), 0, six, p_off, 1, 64},
        {"latn, dflt, liga off, 64 glyphs", TAG('l', 'a', 't', 'n'), TAG('d', 'f', 'l', 't'), six, p_off, 1, 64},
        {"latn, lang 0, liga on, 64 glyphs", TAG('l', 'a', 't', 'n'), 0, six, p_on, 1, 64},
        {"latn, lang 0, a range of no features, 64 glyphs", TAG('l', 'a', 't', 'n'), 0, six, p_none, 1, 64},
        {"latn, lang 0, no ranges, 64 glyphs", TAG('l', 'a', 't', 'n'), 0, 0, 0, 0, 64},
        {"latn, lang 0, no ranges, 16 glyphs", TAG('l', 'a', 't', 'n'), 0, 0, 0, 0, 16},
        {"latn, lang 0, no ranges, 6 glyphs", TAG('l', 'a', 't', 'n'), 0, 0, 0, 0, 6},
        {"script 0, lang 0, no ranges, 64 glyphs", 0, 0, 0, 0, 0, 64},
        {"script 0, lang 0, no ranges, 16 glyphs", 0, 0, 0, 0, 0, 16},
        {"the item's tag, lang 0, liga off, 64 glyphs", 1, 0, six, p_off, 1, 64},
    };
    WORD glyphs[64], clusters[64];
    SCRIPT_CHARPROP cp[64];
    SCRIPT_GLYPHPROP gp[64];
    for (int k = 0; k < (int)(sizeof v / sizeof v[0]); k++) {
        int n = -1;
        memset(glyphs, 0, sizeof glyphs);
        OPENTYPE_TAG script = v[k].script == 1 ? item_tags[0] : v[k].script;
        hr = ScriptShapeOpenType(dc, &sc, &items[0].a, script, v[k].lang, v[k].lengths, v[k].ranges, v[k].nranges, office, 6, v[k].max, clusters, cp, glyphs, gp, &n);
        printf("ot %s: office ScriptShapeOpenType(%s) hr=%08lx glyphs %d:", face_name, v[k].what, hr, n);
        for (int g = 0; g < n && g < 64; g++)
            printf(" %u", glyphs[g]);
        printf("\n");
    }
    /* With the plain ScriptItemize's analysis. */
    {
        int n = -1;
        hr = ScriptShapeOpenType(dc, &sc, &plain, TAG('l', 'a', 't', 'n'), 0, six, p_off, 1, office, 6, 64, clusters, cp, glyphs, gp, &n);
        printf("ot %s: office ScriptShapeOpenType(ScriptItemize's analysis, latn, liga off) hr=%08lx glyphs %d\n", face_name, hr, n);
    }
    struct { const char *what; OPENTYPE_TAG script; int *lengths; TEXTRANGE_PROPERTIES **ranges; int nranges; } pv[] = {
        {"script 0, kern off", 0, two, p_kern, 1},
        {"latn, kern off", TAG('l', 'a', 't', 'n'), two, p_kern, 1},
        {"latn, no ranges", TAG('l', 'a', 't', 'n'), 0, 0, 0},
        {"script 0, no ranges", 0, 0, 0, 0},
    };
    for (int k = 0; k < 4; k++) {
        int n = -1, adv[8] = {-1, -1, -1, -1};
        GOFFSET goff[8];
        ABC abc;
        HRESULT shr = ScriptShapeOpenType(dc, &sc, &items[0].a, TAG('l', 'a', 't', 'n'), 0, 0, 0, 0, av, 2, 64, clusters, cp, glyphs, gp, &n);
        hr = ScriptPlaceOpenType(dc, &sc, &items[0].a, pv[k].script, 0, pv[k].lengths, pv[k].ranges, pv[k].nranges, av, clusters, cp, 2, glyphs, gp, n, adv, goff, &abc);
        printf("ot %s: AV shape hr=%08lx glyphs %d, ScriptPlaceOpenType(%s) hr=%08lx advances %d %d\n", face_name, shr, n, pv[k].what, hr, adv[0], adv[1]);
    }
    /* What a range leaves of the default features. */
    {
        OPENTYPE_FEATURE_RECORD kern_on = {TAG('k', 'e', 'r', 'n'), 1};
        TEXTRANGE_PROPERTIES r_kern_on = {&kern_on, 1};
        TEXTRANGE_PROPERTIES *p_kern_on[1] = {&r_kern_on};
        struct { const char *what; TEXTRANGE_PROPERTIES **ranges; } rv[] = {{"kern on alone", p_kern_on}, {"no features", p_none}, {"liga on", p_on}, {"liga off", p_off}};
        for (int k = 0; k < 4; k++) {
            int n = -1, adv[8] = {-1, -1, -1, -1};
            GOFFSET goff[8];
            ABC abc;
            hr = ScriptShapeOpenType(dc, &sc, &items[0].a, TAG('l', 'a', 't', 'n'), 0, six, rv[k].ranges, 1, office, 6, 64, clusters, cp, glyphs, gp, &n);
            printf("ot %s: office with a range of %s: hr=%08lx glyphs %d;", face_name, rv[k].what, hr, n);
            ScriptShapeOpenType(dc, &sc, &items[0].a, TAG('l', 'a', 't', 'n'), 0, 0, 0, 0, av, 2, 64, clusters, cp, glyphs, gp, &n);
            hr = ScriptPlaceOpenType(dc, &sc, &items[0].a, TAG('l', 'a', 't', 'n'), 0, two, rv[k].ranges, 1, av, clusters, cp, 2, glyphs, gp, n, adv, goff, &abc);
            printf(" AV placed with it: hr=%08lx advances %d %d\n", hr, adv[0], adv[1]);
        }
    }
    ScriptFreeCache(&sc);
}

static void fit(const char *face_name) {
    static const WCHAR text[] = L"Fit this line";
    int n = 13, natural = extent(text, n);
    int widths_for[] = {0, natural + 40, natural - 10};
    for (int k = 0; k < 3; k++) {
        SCRIPT_STRING_ANALYSIS ssa = 0;
        HRESULT hr = ScriptStringAnalyse(dc, text, n, 64, -1, SSA_GLYPHS | (k ? SSA_FIT : 0), widths_for[k], 0, 0, 0, 0, 0, &ssa);
        if (hr != S_OK) {
            printf("fit %s: hr=%08lx\n", face_name, hr);
            continue;
        }
        int widths[16] = {0}, sum = 0, end = -1, dx[16] = {0};
        ScriptStringGetLogicalWidths(ssa, widths);
        ScriptStringCPtoX(ssa, n - 1, TRUE, &end);
        clear();
        ScriptStringOut(ssa, 10, 4, 0, 0, 0, 0, FALSE);
        SHOT s = shot();
        printf("fit %s: natural %d, iReqWidth %d%s: size %ld, end of the last character %d, ink %d..%d, logical widths", face_name, natural, widths_for[k],
               k ? " SSA_FIT" : "", ScriptString_pSize(ssa)->cx, end, s.left, s.right);
        for (int i = 0; i < n; i++) {
            printf(" %d", widths[i]);
            sum += widths[i];
        }
        printf(" (sum %d)\n", sum);
        (void)dx;
        ScriptStringFree(&ssa);
    }
}

/* GDI's text of a string with a format character in it, against the
 * string without. */
static void gdi_control(const char *face_name) {
    static const WCHAR controls[] = {0x2066, 0x2067, 0x2068, 0x2069, 0x061c, 0x200e, 0x200f, 0x202a, 0x202b, 0x202c, 0x202d, 0x202e, 0x200b, 0x200c, 0x200d, 0x2060, 0xfeff, 0x00ad, 0x206a, 0x206f, 0};
    clear();
    TextOutW(dc, 10, 4, L"ab", 2);
    SHOT plain = shot();
    int plain_w = extent(L"ab", 2);
    WORD idx[4];
    for (int k = 0; controls[k]; k++) {
        WCHAR s[3] = {'a', controls[k], 'b'};
        clear();
        TextOutW(dc, 10, 4, s, 3);
        SHOT with = shot();
        DWORD got = GetGlyphIndicesW(dc, &controls[k], 1, idx, GGI_MARK_NONEXISTING_GLYPHS);
        int alone = extent(&controls[k], 1);
        clear();
        ExtTextOutW(dc, 10, 4, ETO_IGNORELANGUAGE, 0, s, 3, 0);
        SHOT raw = shot();
        printf("gdi %s: a U+%04X b: extent %d (ab %d), alone %d, TextOutW %s ab's pixels (ink %d..%d, ab %d..%d), ETO_IGNORELANGUAGE %s; GetGlyphIndices %ld -> %u\n", face_name,
               controls[k], extent(s, 3), plain_w, alone, with.hash == plain.hash ? "draws" : "does not draw", with.left, with.right, plain.left, plain.right,
               raw.hash == plain.hash ? "draws ab's pixels" : "does not", (long)got, idx[0]);
    }
    /* The strings of #816. */
    static const WCHAR *with[] = {L"a \x2067" L"b\x2069 c", L"\x061c" L"12", L"\x05d0\x2067" L"b\x2069\x05d1"};
    static const WCHAR *without[] = {L"a b c", L"12", L"\x05d0" L"b\x05d1"};
    for (int k = 0; k < 3; k++) {
        clear();
        TextOutW(dc, 10, 4, with[k], lstrlenW(with[k]));
        SHOT a = shot();
        clear();
        TextOutW(dc, 10, 4, without[k], lstrlenW(without[k]));
        SHOT b = shot();
        printf("gdi %s: (", face_name);
        hex(with[k], lstrlenW(with[k]));
        printf(") extent %d, without the controls %d, TextOutW %s the pixels of the text without (ink %d..%d, %d..%d)\n", extent(with[k], lstrlenW(with[k])),
               extent(without[k], lstrlenW(without[k])), a.hash == b.hash ? "draws" : "does not draw", a.left, a.right, b.left, b.right);
    }
}

/* ExtTextOutW(ETO_RTLREADING), TextOutW after SetTextAlign(TA_RTLREADING)
 * and DrawTextW(DT_RTLREADING) of text with no right-to-left letter,
 * against the plain call and against the text as a right-to-left
 * paragraph would order it. */
static void rtl_reading(const char *face_name) {
    static const WCHAR *texts[] = {L"abc", L"abc.", L"abc!", L"a b.", L"12.", L"abc. def", L"(abc)", L"abc...", L".abc", L"\x05d0" L"bc.", L"abc \x05d0."};
    static const WCHAR *moved[] = {L"abc", L".abc", L"!abc", L".a b", L".12", L"abc. def", L"(abc)", L"...abc", L"abc.", L"bc.\x05d0", L".\x05d0 abc"};
    for (int k = 0; k < (int)(sizeof texts / sizeof texts[0]); k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s);
        RECT r = {10, 4, 400, 44};
        clear();
        TextOutW(dc, 10, 4, s, n);
        SHOT plain = shot();
        clear();
        ExtTextOutW(dc, 10, 4, ETO_RTLREADING, 0, s, n, 0);
        SHOT eto = shot();
        clear();
        UINT align = SetTextAlign(dc, TA_RTLREADING);
        TextOutW(dc, 10, 4, s, n);
        SetTextAlign(dc, align);
        SHOT ta = shot();
        clear();
        DrawTextW(dc, s, n, &r, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX | DT_RTLREADING);
        SHOT dt = shot();
        clear();
        ExtTextOutW(dc, 10, 4, ETO_IGNORELANGUAGE, 0, moved[k], n, 0);
        SHOT mv = shot();
        clear();
        SCRIPT_STRING_ANALYSIS ssa = 0;
        SHOT ss = {0, -1, -1, -1, -1};
        if (ScriptStringAnalyse(dc, s, n, 64, -1, SSA_GLYPHS | SSA_RTL | SSA_FALLBACK, 0, 0, 0, 0, 0, 0, &ssa) == S_OK) {
            ScriptStringOut(ssa, 10, 4, 0, 0, 0, 0, FALSE);
            ss = shot();
            ScriptStringFree(&ssa);
        }
        printf("rtlreading %s: (", face_name);
        hex(s, n);
#define REL(x) ((x).hash == plain.hash ? "plain" : (x).hash == mv.hash ? "moved" : "other")
        printf(") ETO_RTLREADING %s (ink %d..%d), TA_RTLREADING %s, DT_RTLREADING %s, ScriptStringOut(SSA_RTL) %s (ink %d..%d); plain ink %d..%d, moved %s\n", REL(eto),
               eto.left, eto.right, REL(ta), REL(dt), REL(ss), ss.left, ss.right, plain.left, plain.right, mv.hash == plain.hash ? "is plain" : "differs from plain");
    }
}

static void gcp(const char *what, const WCHAR *s, int n, int max, DWORD flags, int glyph0) {
    WCHAR out[32], glyphs[32];
    UINT order[32];
    int dx[32], carets[32];
    char classes[32];
    GCP_RESULTSW r = {sizeof r, out, order, dx, carets, classes, glyphs, 32, 0};
    memset(out, 0, sizeof out);
    memset(glyphs, 0, sizeof glyphs);
    memset(order, 0xEE, sizeof order);
    memset(dx, 0xEE, sizeof dx);
    memset(carets, 0xEE, sizeof carets);
    memset(classes, 0, sizeof classes);
    glyphs[0] = (WCHAR)glyph0;
    SetLastError(0);
    DWORD placed = GetCharacterPlacementW(dc, s, n, max, &r, flags);
    printf("gcp %s: flags %06lx lpGlyphs[0] in %04x: ret %08lx nGlyphs %u nMaxFit %d order", what, flags, glyph0, placed, r.nGlyphs, r.nMaxFit);
    for (int i = 0; i < n; i++)
        printf(" %d", (int)order[i]);
    printf(" dx");
    for (UINT g = 0; g < r.nGlyphs && g < 32; g++)
        printf(" %d", dx[g]);
    printf(" carets");
    for (int i = 0; i < n; i++)
        printf(" %d", carets[i]);
    printf(" classes");
    for (int i = 0; i < n; i++)
        printf(" %d", (unsigned char)classes[i]);
    printf(" glyphs");
    for (UINT g = 0; g < r.nGlyphs && g < 32; g++)
        printf(" %u", glyphs[g]);
    printf(" out");
    for (int i = 0; i < n; i++)
        printf(" %04x", out[i]);
    printf("\n");
}

static void placement(const char *face_name) {
    static const WCHAR salam[] = L"\x0633\x0644\x0627\x0645", visual[] = L"\x0645\x0627\x0644\x0633", seen[] = L"\x0633";
    static const WCHAR pointed[] = L"\x05e9\x05bc\x05dc", alaykum[] = L"\x0633\x0644\x0627\x0645 \x0639\x0644\x064a\x0643\x0645";
    static const WCHAR mixed[] = L"a\x65e5" L"b", fatha[] = L"\x0628\x064e\x0628";
    char what[96];
    WORD idx[16];
#define GCPX(name, s, n, max, flags, g0) (sprintf(what, "%s %s", face_name, name), gcp(what, s, n, max, flags, g0))
    GetGlyphIndicesW(dc, salam, 4, idx, GGI_MARK_NONEXISTING_GLYPHS);
    printf("gcp %s: GetGlyphIndices of salam %u %u %u %u, extent %d\n", face_name, idx[0], idx[1], idx[2], idx[3], extent(salam, 4));
    GCPX("salam", salam, 4, 0, 0, 0);
    GCPX("salam REORDER", salam, 4, 0, GCP_REORDER, 0);
    GCPX("salam REORDER GLYPHSHAPE", salam, 4, 0, GCP_REORDER | GCP_GLYPHSHAPE, 0);
    GCPX("salam REORDER GLYPHSHAPE LIGATE", salam, 4, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, 0);
    GCPX("salam REORDER LIGATE", salam, 4, 0, GCP_REORDER | GCP_LIGATE, 0);
    GCPX("salam GLYPHSHAPE", salam, 4, 0, GCP_GLYPHSHAPE, 0);
    GCPX("salam GLYPHSHAPE LIGATE", salam, 4, 0, GCP_GLYPHSHAPE | GCP_LIGATE, 0);
    GCPX("salam in display order", visual, 4, 0, 0, 0);
    GCPX("salam in display order GLYPHSHAPE", visual, 4, 0, GCP_GLYPHSHAPE, 0);
    GCPX("salam in display order GLYPHSHAPE LIGATE", visual, 4, 0, GCP_GLYPHSHAPE | GCP_LIGATE, 0);
    GCPX("salam REORDER GLYPHSHAPE LIGATE limit 1", salam, 4, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, 1);
    GCPX("salam REORDER GLYPHSHAPE LIGATE limit 2", salam, 4, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, 2);
    GCPX("salam REORDER GLYPHSHAPE LIGATE LINKBEFORE", salam, 4, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, GCPGLYPH_LINKBEFORE);
    GCPX("salam REORDER GLYPHSHAPE LIGATE LINKAFTER", salam, 4, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, GCPGLYPH_LINKAFTER);
    GCPX("seen REORDER GLYPHSHAPE", seen, 1, 0, GCP_REORDER | GCP_GLYPHSHAPE, 0);
    GCPX("seen REORDER GLYPHSHAPE LINKBEFORE", seen, 1, 0, GCP_REORDER | GCP_GLYPHSHAPE, GCPGLYPH_LINKBEFORE);
    GCPX("seen REORDER GLYPHSHAPE LINKAFTER", seen, 1, 0, GCP_REORDER | GCP_GLYPHSHAPE, GCPGLYPH_LINKAFTER);
    GCPX("seen REORDER GLYPHSHAPE LINKBEFORE LINKAFTER", seen, 1, 0, GCP_REORDER | GCP_GLYPHSHAPE, GCPGLYPH_LINKBEFORE | GCPGLYPH_LINKAFTER);
    printf("gcp %s: extents: shin %d, dagesh %d, lamed %d, shin dagesh %d, shin dagesh lamed %d\n", face_name, extent(pointed, 1), extent(pointed + 1, 1), extent(pointed + 2, 1),
           extent(pointed, 2), extent(pointed, 3));
    GCPX("shin dagesh lamed", pointed, 3, 0, 0, 0);
    GCPX("shin dagesh lamed REORDER", pointed, 3, 0, GCP_REORDER, 0);
    GCPX("shin dagesh lamed REORDER DIACRITIC", pointed, 3, 0, GCP_REORDER | GCP_DIACRITIC, 0);
    GCPX("shin dagesh lamed REORDER GLYPHSHAPE", pointed, 3, 0, GCP_REORDER | GCP_GLYPHSHAPE, 0);
    GCPX("shin dagesh lamed REORDER GLYPHSHAPE DIACRITIC", pointed, 3, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_DIACRITIC, 0);
    GCPX("beh fatha beh REORDER GLYPHSHAPE", fatha, 3, 0, GCP_REORDER | GCP_GLYPHSHAPE, 0);
    GCPX("beh fatha beh REORDER GLYPHSHAPE DIACRITIC", fatha, 3, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_DIACRITIC, 0);
    int wide = extent(alaykum, 10) + 40;
    printf("gcp %s: salam alaykum extent %d, justified to %d\n", face_name, wide - 40, wide);
    GCPX("salam alaykum REORDER GLYPHSHAPE LIGATE", alaykum, 10, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, 0);
    GCPX("salam alaykum JUSTIFY", alaykum, 10, wide, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE | GCP_JUSTIFY | GCP_MAXEXTENT, 0);
    GCPX("salam alaykum JUSTIFY KASHIDA", alaykum, 10, wide, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE | GCP_JUSTIFY | GCP_KASHIDA | GCP_MAXEXTENT, 0);
    GCPX("salam alaykum KASHIDA", alaykum, 10, wide, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE | GCP_KASHIDA | GCP_MAXEXTENT, 0);
    GCPX("salam JUSTIFY KASHIDA", salam, 4, extent(salam, 4) + 40, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE | GCP_JUSTIFY | GCP_KASHIDA | GCP_MAXEXTENT, 0);
    GCPX("salam JUSTIFY", salam, 4, extent(salam, 4) + 40, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE | GCP_JUSTIFY | GCP_MAXEXTENT, 0);
    GetGlyphIndicesW(dc, mixed, 3, idx, GGI_MARK_NONEXISTING_GLYPHS);
    printf("gcp %s: GetGlyphIndices of a U+65E5 b: %u %u %u, extent %d\n", face_name, idx[0], idx[1], idx[2], extent(mixed, 3));
    GCPX("a U+65E5 b", mixed, 3, 0, 0, 0);
    GCPX("a U+65E5 b REORDER", mixed, 3, 0, GCP_REORDER, 0);
    GCPX("a U+65E5 b REORDER GLYPHSHAPE", mixed, 3, 0, GCP_REORDER | GCP_GLYPHSHAPE, 0);
}

static void misc(HFONT dejavu, HFONT tahoma, HFONT caladea, HFONT carlito, HFONT liberation, HFONT verdana) {
    SCRIPT_ITEM items[8];
    SCRIPT_LOGATTR la[8];
    int count = 0;
    /* Thai vowels with no consonant. */
    static const WCHAR *thai[] = {L" \x0e34", L"\x0e34", L"\x0e01\x0e34\x0e34", L"\x0e01\x0e48\x0e34", L"a\x0e34", L"\x0e01\x0e34"};
    for (int k = 0; k < 6; k++) {
        int n = lstrlenW(thai[k]);
        ScriptItemize(thai[k], n, 7, 0, 0, items, &count);
        printf("thai (");
        hex(thai[k], n);
        printf(") %d items; fInvalid by each item's analysis:", count);
        for (int i = 0; i < count; i++) {
            int start = items[i].iCharPos, len = items[i + 1].iCharPos - start;
            ScriptBreak(thai[k] + start, len, &items[i].a, la);
            for (int c = 0; c < len; c++)
                printf(" %d", la[c].fInvalid);
        }
        ScriptItemize(L"\x0e01", 1, 7, 0, 0, items, &count);
        ScriptBreak(thai[k], n, &items[0].a, la);
        printf("; by a Thai item's:");
        for (int c = 0; c < n; c++)
            printf(" %d", la[c].fInvalid);
        printf(" char stops");
        for (int c = 0; c < n; c++)
            printf(" %d", la[c].fCharStop);
        printf("\n");
    }
    /* Digits: fContextDigits with and without fArabicNumContext, by the
     * control's language. */
    static const WCHAR *digit_texts[] = {L"12 ab 34", L"12 \x0633 34", L"ab 12", L"\x0633 12", L"12"};
    SelectObject(dc, dejavu);
    for (int lang = 0; lang < 2; lang++)
        for (int context = 0; context < 2; context++)
            for (int arabic = 0; arabic < 2; arabic++)
                for (int level = 0; level < 2; level++)
                    for (int k = 0; k < 5; k++) {
                        SCRIPT_CONTROL control = {0};
                        SCRIPT_STATE state = {0};
                        char what[128];
                        control.uDefaultLanguage = lang ? LANG_ARABIC : 0;
                        control.fContextDigits = context;
                        state.fDigitSubstitute = 1;
                        state.fArabicNumContext = arabic;
                        state.uBidiLevel = level;
                        sprintf(what, "digits lang %s fContextDigits %d fArabicNumContext %d level %d text %d", lang ? "Arabic" : "0", context, arabic, level, k);
                        print_items(what, digit_texts[k], &control, &state);
                        shape(what, digit_texts[k], &control, &state, 0, 0);
                    }
    /* ScriptRecordDigitSubstitution's own values through ScriptApply. */
    {
        SCRIPT_DIGITSUBSTITUTE sds;
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        HRESULT hr = ScriptRecordDigitSubstitution(MAKELCID(MAKELANGID(LANG_ARABIC, SUBLANG_ARABIC_EGYPT), SORT_DEFAULT), &sds);
        HRESULT hr2 = ScriptApplyDigitSubstitution(&sds, &control, &state);
        printf("digits ar-EG: record hr=%08lx national %u traditional %u substitute %u; apply hr=%08lx language %u context %d substitute %d\n", hr, sds.NationalDigitLanguage,
               sds.TraditionalDigitLanguage, sds.DigitSubstitute, hr2, control.uDefaultLanguage, control.fContextDigits, state.fDigitSubstitute);
    }
    /* A font without Arabic. */
    struct { HFONT f; const char *name; } fonts[] = {{caladea, "Caladea"}, {carlito, "Carlito"}, {liberation, "Liberation Sans"}, {dejavu, "DejaVu Sans"}, {tahoma, "Tahoma"}, {verdana, "Verdana"}};
    for (int k = 0; k < 6; k++) {
        char what[64];
        SelectObject(dc, fonts[k].f);
        font_props(fonts[k].name);
        sprintf(what, "%s salam", fonts[k].name);
        shape(what, L"\x0633\x0644\x0627\x0645", 0, 0, 0, 0);
        sprintf(what, "%s salam fInhibitLigate", fonts[k].name);
        shape(what, L"\x0633\x0644\x0627\x0645", 0, 0, 0, 1);
        sprintf(what, "%s shalom", fonts[k].name);
        shape(what, L"\x05e9\x05dc\x05d5\x05dd", 0, 0, 0, 0);
        sprintf(what, "%s alef ( bet", fonts[k].name);
        shape(what, L"\x05d0(\x05d1", 0, 0, 0, 0);
        sprintf(what, "%s alef ( bet fInhibitSymSwap", fonts[k].name);
        shape(what, L"\x05d0(\x05d1", 0, 0, 1, 0);
        sprintf(what, "%s acutes", fonts[k].name);
        shape(what, L"a\x0301 A\x0301 x\x0301 e\x0301\x0301", 0, 0, 0, 0);
        sprintf(what, "%s office AV", fonts[k].name);
        shape(what, L"office AV", 0, 0, 0, 0);
        sprintf(what, "%s shin dagesh lamed", fonts[k].name);
        shape(what, L"\x05e9\x05bc\x05dc", 0, 0, 0, 0);
        WORD g[8];
        SCRIPT_CACHE sc = 0;
        HRESULT hr = ScriptGetCMap(dc, &sc, L"()a\x00e1\x0301\x0633\x05d0", 7, 0, g);
        printf("cmap %s: hr=%08lx ( %u ) %u a %u a-acute %u acute %u seen %u alef %u\n", fonts[k].name, hr, g[0], g[1], g[2], g[3], g[4], g[5], g[6]);
        ScriptFreeCache(&sc);
    }
}

/* The second round (#829): justification, ETO_PDY, DrawTextW's prefix
 * underline, the inhibit flags through ScriptItemize, characters the font
 * lacks in GetCharacterPlacementW, more Thai. */
static void justification(const char *face_name) {
    static const WCHAR *texts[] = {L"ab cd ef", L"abcdef", L"\x05e9\x05dc\x05d5\x05dd \x05e2\x05d5\x05dc\x05dd", L"\x05e9\x05dc\x05d5\x05dd", L"\x0633\x0644\x0627\x0645 \x0639\x0644\x064a\x0643\x0645",
                                   L"ab cd ef ", L"\x05e9\x05dc\x05d5\x05dd \x05e2\x05d5\x05dc\x05dd ", L"ab \x05e9\x05dc\x05d5\x05dd cd"};
    static const char *names[] = {"ab cd ef", "abcdef", "shalom olam", "shalom", "salam alaykum", "ab cd ef + space", "shalom olam + space", "ab shalom cd"};
    for (int k = 0; k < 8; k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s), count = 0, natural = extent(s, n);
        SCRIPT_ITEM items[16];
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        SCRIPT_CACHE sc = 0;
        ScriptItemize(s, n, 15, &control, &state, items, &count);
        for (int i = 0; i < count; i++) {
            int start = items[i].iCharPos, len = items[i + 1].iCharPos - start, ng = 0, adv[32], out[32];
            WORD glyphs[32], clusters[32];
            SCRIPT_VISATTR va[32];
            GOFFSET off[32];
            ABC abc;
            if (FAILED(ScriptShape(dc, &sc, s + start, len, 32, &items[i].a, glyphs, clusters, va, &ng)))
                continue;
            ScriptPlace(dc, &sc, glyphs, ng, va, &items[i].a, adv, off, &abc);
            printf("justify %s %s item %d rtl %d: uJustification", face_name, names[k], i, items[i].a.fRTL);
            for (int g = 0; g < ng; g++)
                printf(" %d", va[g].uJustification);
            printf(" advances");
            for (int g = 0; g < ng; g++)
                printf(" %d", adv[g]);
            for (int pass = 0; pass < 2; pass++) {
                int dx = pass ? -5 : 13;
                HRESULT hr = ScriptJustify(va, adv, ng, dx, 1, out);
                printf("; ScriptJustify(%d) hr=%08lx", dx, hr);
                for (int g = 0; g < ng; g++)
                    printf(" %d", out[g]);
            }
            printf("\n");
        }
        ScriptFreeCache(&sc);
        for (int pass = 0; pass < 2; pass++) {
            SCRIPT_STRING_ANALYSIS ssa = 0;
            int want = natural + (pass ? -5 : 13), widths[32] = {0};
            if (ScriptStringAnalyse(dc, s, n, 64, -1, SSA_GLYPHS | SSA_FIT | SSA_FALLBACK, want, &control, &state, 0, 0, 0, &ssa) != S_OK)
                continue;
            ScriptStringGetLogicalWidths(ssa, widths);
            printf("justify %s %s: natural %d SSA_FIT to %d: size %ld logical widths", face_name, names[k], natural, want, ScriptString_pSize(ssa)->cx);
            for (int i = 0; i < n; i++)
                printf(" %d", widths[i]);
            printf("\n");
            ScriptStringFree(&ssa);
        }
        char what[96];
        sprintf(what, "%s %s JUSTIFY +13", face_name, names[k]);
        gcp(what, s, n, natural + 13, GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT, 0);
        sprintf(what, "%s %s JUSTIFY -5", face_name, names[k]);
        gcp(what, s, n, natural - 5, GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT, 0);
        sprintf(what, "%s %s MAXEXTENT -5", face_name, names[k]);
        gcp(what, s, n, natural - 5, GCP_REORDER | GCP_MAXEXTENT, 0);
        sprintf(what, "%s %s REORDER", face_name, names[k]);
        gcp(what, s, n, 0, GCP_REORDER, 0);
    }
}

static void pdy(const char *face_name) {
    static const WCHAR *texts[] = {L"abcd", L"\x0633\x0644\x0627\x0645", L"ab\x0416\x0416", L"\x05e9\x05dc\x05d5\x05dd"};
    static const char *names[] = {"abcd", "salam", "ab zhe zhe", "shalom"};
    for (int k = 0; k < 4; k++) {
        const WCHAR *s = texts[k];
        int fit_n = 0, ext[8], pairs[16], widths[8];
        SIZE size;
        GetTextExtentExPointW(dc, s, 4, 10000, &fit_n, ext, &size);
        for (int i = 0; i < 4; i++) {
            widths[i] = ext[i] - (i ? ext[i - 1] : 0);
            pairs[i * 2] = widths[i];
            pairs[i * 2 + 1] = 0;
        }
        clear();
        ExtTextOutW(dc, 10, 14, ETO_PDY, 0, s, 4, pairs);
        SHOT a = shot();
        clear();
        ExtTextOutW(dc, 10, 14, 0, 0, s, 4, widths);
        SHOT b = shot();
        clear();
        TextOutW(dc, 10, 14, s, 4);
        SHOT c = shot();
        clear();
        ExtTextOutW(dc, 10, 14, ETO_IGNORELANGUAGE, 0, s, 4, widths);
        SHOT d = shot();
        clear();
        ExtTextOutW(dc, 10, 14, ETO_IGNORELANGUAGE | ETO_PDY, 0, s, 4, pairs);
        SHOT e = shot();
        printf("pdy %s %s: widths %d %d %d %d; ETO_PDY with no rise (ink %d..%d rows %d..%d) %s lpDx's pixels (ink %d..%d), %s TextOutW's (ink %d..%d), %s ETO_IGNORELANGUAGE lpDx's (ink %d..%d), %s ETO_IGNORELANGUAGE ETO_PDY's\n",
               face_name, names[k], widths[0], widths[1], widths[2], widths[3], a.left, a.right, a.top, a.bottom, a.hash == b.hash ? "is" : "is not", b.left, b.right,
               a.hash == c.hash ? "is" : "is not", c.left, c.right, a.hash == d.hash ? "is" : "is not", d.left, d.right, a.hash == e.hash ? "is" : "is not");
        /* A rise of 5 after the second character. */
        for (int which = 0; which < 4; which++) {
            for (int i = 0; i < 4; i++)
                pairs[i * 2 + 1] = i == which ? 5 : 0;
            clear();
            ExtTextOutW(dc, 10, 14, ETO_PDY, 0, s, 4, pairs);
            SHOT r = shot();
            clear();
            ExtTextOutW(dc, 10, 14, ETO_IGNORELANGUAGE | ETO_PDY, 0, s, 4, pairs);
            SHOT ri = shot();
            /* The pieces: the characters after `which` 5 higher, or 5 lower. */
            SHOT cand[2];
            for (int down = 0; down < 2; down++) {
                clear();
                ExtTextOutW(dc, 10, 14, ETO_IGNORELANGUAGE, 0, s, which + 1, widths);
                if (which < 3)
                    ExtTextOutW(dc, 10 + ext[which], 14 + (down ? 5 : -5), ETO_IGNORELANGUAGE, 0, s + which + 1, 3 - which, widths + which + 1);
                cand[down] = shot();
            }
            printf("pdy %s %s: a rise of 5 after character %d: rows %d..%d ink %d..%d (no rise: rows %d..%d): %s; with ETO_IGNORELANGUAGE rows %d..%d: %s\n", face_name, names[k], which, r.top,
                   r.bottom, r.left, r.right, a.top, a.bottom,
                   r.hash == a.hash ? "as with no rise" : r.hash == cand[0].hash ? "the rest 5 higher" : r.hash == cand[1].hash ? "the rest 5 lower" : "something else", ri.top, ri.bottom,
                   ri.hash == e.hash ? "as with no rise" : ri.hash == cand[0].hash ? "the rest 5 higher" : ri.hash == cand[1].hash ? "the rest 5 lower" : "something else");
        }
    }
}

static void underline(const char *face_name) {
    static const WCHAR *texts[] = {L"&File", L"F&ile", L"&\x05e9\x05dc\x05d5\x05dd", L"\x05e9&\x05dc\x05d5\x05dd", L"ab &\x05e9\x05dc", L"\x05e9\x05dc &ab", L"&\x0633\x0644\x0627\x0645", L"\x0633&\x0644\x0627\x0645"};
    static const char *names[] = {"&File", "F&ile", "&shalom", "sh&alom", "ab &shin lamed", "shin lamed &ab", "&salam", "s&alam"};
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    for (int k = 0; k < 8; k++)
        for (int rtl = 0; rtl < 2; rtl++) {
            WCHAR plain[16];
            int n = lstrlenW(texts[k]), m = 0, amp = 0, fit_n = 0, ext[16];
            SIZE size;
            RECT r = {10, 4, 400, 44};
            for (int i = 0; i < n; i++)
                if (texts[k][i] == '&')
                    amp = i;
                else
                    plain[m++] = texts[k][i];
            UINT flags = DT_SINGLELINE | DT_NOCLIP | (rtl ? DT_RTLREADING : 0);
            clear();
            DrawTextW(dc, plain, m, &r, flags | DT_NOPREFIX);
            keep();
            SHOT base = shot();
            clear();
            DrawTextW(dc, texts[k], n, &r, flags);
            GetTextExtentExPointW(dc, plain, m, 10000, &fit_n, ext, &size);
            printf("underline %s %s%s: ascent %ld height %ld, ink %d..%d, extents", face_name, names[k], rtl ? " DT_RTLREADING" : "", tm.tmAscent, tm.tmHeight, base.left, base.right);
            for (int i = 0; i < m; i++)
                printf(" %d", ext[i]);
            printf(", the prefixed character %d: ", amp);
            print_changed();
            /* Uniscribe's own. */
            SCRIPT_STRING_ANALYSIS ssa = 0;
            SCRIPT_CONTROL control = {0};
            SCRIPT_STATE state = {0};
            if (ScriptStringAnalyse(dc, texts[k], n, 64, -1, SSA_GLYPHS | SSA_FALLBACK | SSA_HOTKEY | (rtl ? SSA_RTL : 0), 0, &control, &state, 0, 0, 0, &ssa) == S_OK) {
                int x0 = -1, x1 = -1;
                ScriptStringCPtoX(ssa, amp + 1, FALSE, &x0);
                ScriptStringCPtoX(ssa, amp + 1, TRUE, &x1);
                SHOT drawn = shot();
                clear();
                ScriptStringOut(ssa, 10, 4, 0, 0, 0, 0, FALSE);
                SHOT u = shot();
                printf("; SSA_HOTKEY: CPtoX of it %d..%d, ScriptStringOut %s DrawTextW's pixels, ", x0, x1, u.hash == drawn.hash ? "draws" : "does not draw");
                print_changed();
                ScriptStringFree(&ssa);
            }
            printf("\n");
        }
}

static void second(HFONT tahoma, HFONT dejavu, HFONT system_font, HFONT carlito) {
    struct { HFONT f; const char *name; } fonts[] = {{tahoma, "Tahoma"}, {dejavu, "DejaVu Sans"}, {system_font, "System"}};
    for (int f = 0; f < 3; f++) {
        SelectObject(dc, fonts[f].f);
        if (f < 2)
            justification(fonts[f].name);
        pdy(fonts[f].name);
        underline(fonts[f].name);
    }
    /* The inhibit flags through ScriptItemize's SCRIPT_STATE. */
    SelectObject(dc, dejavu);
    for (int flag = 0; flag < 3; flag++) {
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        state.uBidiLevel = 1;
        state.fInhibitSymSwap = flag == 1;
        state.fInhibitLigate = flag == 2;
        const char *what = flag == 0 ? "state plain" : flag == 1 ? "state fInhibitSymSwap" : "state fInhibitLigate";
        print_items(what, L"\x05d0(\x05d1", &control, &state);
        shape(what, L"\x05d0(\x05d1", &control, &state, flag == 1, flag == 2);
        shape(what, L"\x0633\x0644\x0627\x0645", &control, &state, flag == 1, flag == 2);
        clear();
        SCRIPT_STRING_ANALYSIS ssa = 0;
        if (ScriptStringAnalyse(dc, L"\x05d0(\x05d1", 3, 64, -1, SSA_GLYPHS | SSA_RTL, 0, &control, &state, 0, 0, 0, &ssa) == S_OK) {
            ScriptStringOut(ssa, 10, 4, 0, 0, 0, 0, FALSE);
            ScriptStringFree(&ssa);
        }
        SHOT a = shot();
        printf("%s: ScriptStringOut of alef ( bet hash %08x\n", what, a.hash);
    }
    /* Marks' clusters: an Arabic and a Hebrew one, and through
     * ScriptStringAnalyse's edges. */
    {
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        static const WCHAR *marked[] = {L"\x0628\x064e\x0628", L"\x05e9\x05bc\x05dc", L"\x0628\x064e\x0651\x0628"};
        static const char *marked_names[] = {"marks beh fatha beh", "marks shin dagesh lamed", "marks beh fatha shadda beh"};
        for (int k = 0; k < 3; k++) {
            int n = lstrlenW(marked[k]);
            shape(marked_names[k], marked[k], &control, &state, 0, 0);
            SCRIPT_STRING_ANALYSIS ssa = 0;
            if (ScriptStringAnalyse(dc, marked[k], n, 64, -1, SSA_GLYPHS, 0, &control, &state, 0, 0, 0, &ssa) == S_OK) {
                SCRIPT_LOGATTR const *la = ScriptString_pLogAttr(ssa);
                printf("%s: CPtoX", marked_names[k]);
                for (int i = 0; i < n; i++) {
                    int x0 = -1, x1 = -1;
                    ScriptStringCPtoX(ssa, i, FALSE, &x0);
                    ScriptStringCPtoX(ssa, i, TRUE, &x1);
                    printf(" %d..%d", x0, x1);
                }
                printf(" char stops");
                for (int i = 0; i < n && la; i++)
                    printf(" %d", la[i].fCharStop);
                printf("\n");
                ScriptStringFree(&ssa);
            }
        }
    }
    /* GetCharacterPlacementW's GCP_SYMSWAPOFF and characters the font lacks. */
    gcp("DejaVu Sans alef ( bet REORDER", L"\x05d0(\x05d1", 3, 0, GCP_REORDER, 0);
    gcp("DejaVu Sans alef ( bet REORDER SYMSWAPOFF", L"\x05d0(\x05d1", 3, 0, GCP_REORDER | GCP_SYMSWAPOFF, 0);
    gcp("DejaVu Sans abc", L"abc", 3, 0, 0, 0);
    gcp("DejaVu Sans abc REORDER GLYPHSHAPE", L"abc", 3, 0, GCP_REORDER | GCP_GLYPHSHAPE, 0);
    gcp("DejaVu Sans ab shalom REORDER", L"ab \x05e9\x05dc\x05d5\x05dd", 7, 0, GCP_REORDER, 0);
    gcp("DejaVu Sans ab shalom", L"ab \x05e9\x05dc\x05d5\x05dd", 7, 0, 0, 0);
    gcp("DejaVu Sans office REORDER GLYPHSHAPE LIGATE", L"office", 6, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, 0);
    gcp("DejaVu Sans a acute b", L"a\x0301" L"b", 3, 0, GCP_REORDER, 0);
    gcp("DejaVu Sans a acute b DIACRITIC", L"a\x0301" L"b", 3, 0, GCP_REORDER | GCP_DIACRITIC, 0);
    gcp("DejaVu Sans x acute b", L"x\x0301" L"b", 3, 0, GCP_REORDER, 0);
    gcp("DejaVu Sans x acute b DIACRITIC", L"x\x0301" L"b", 3, 0, GCP_REORDER | GCP_DIACRITIC, 0);
    SelectObject(dc, carlito);
    {
        WORD idx[4];
        static const WCHAR snow[] = L"a\x2603" L"b", thai[] = L"a\x0e01" L"b", heb[] = L"a\x05d0" L"b";
        GetGlyphIndicesW(dc, snow, 3, idx, GGI_MARK_NONEXISTING_GLYPHS);
        printf("gcp Carlito: GetGlyphIndices of a U+2603 b: %u %u %u, extents %d %d %d\n", idx[0], idx[1], idx[2], extent(snow, 3), extent(thai, 3), extent(heb, 3));
        gcp("Carlito a U+2603 b", snow, 3, 0, 0, 0);
        gcp("Carlito a U+2603 b REORDER", snow, 3, 0, GCP_REORDER, 0);
        gcp("Carlito a U+0E01 b REORDER", thai, 3, 0, GCP_REORDER, 0);
        gcp("Carlito a alef b REORDER", heb, 3, 0, GCP_REORDER, 0);
        gcp("Carlito a alef b", heb, 3, 0, 0, 0);
    }
    /* More Thai, by a Thai item's analysis. */
    static const WCHAR *thai[] = {L"\x0e01\x0e48\x0e48", L"1\x0e34", L".\x0e34", L"\x0e01\x0e38\x0e34", L"\x0e01\x0e34\x0e48\x0e34", L"\x0e01\x0e31\x0e34", L"\x0e01\x0e4c\x0e48", L"\x0e40\x0e34", L"\x0e01\x0e34\x0e4d",
                                  L"\x0e01\x0e47\x0e34"};
    SCRIPT_ITEM items[4];
    SCRIPT_LOGATTR la[8];
    int count = 0;
    ScriptItemize(L"\x0e01", 1, 3, 0, 0, items, &count);
    for (int k = 0; k < 10; k++) {
        int n = lstrlenW(thai[k]);
        ScriptBreak(thai[k], n, &items[0].a, la);
        printf("thai2 (");
        hex(thai[k], n);
        printf(") fInvalid");
        for (int c = 0; c < n; c++)
            printf(" %d", la[c].fInvalid);
        printf(" char stops");
        for (int c = 0; c < n; c++)
            printf(" %d", la[c].fCharStop);
        printf("\n");
    }
    /* Arabic with a range, in DejaVu Sans: the joining forms stay. */
    SelectObject(dc, dejavu);
    {
        static const WCHAR salam[] = L"\x0633\x0644\x0627\x0645";
        SCRIPT_ITEM it[4];
        OPENTYPE_TAG tags[4] = {0};
        SCRIPT_CACHE sc = 0;
        WORD glyphs[32], clusters[32];
        SCRIPT_CHARPROP cp[32];
        SCRIPT_GLYPHPROP gp[32];
        TEXTRANGE_PROPERTIES none = {0, 0};
        TEXTRANGE_PROPERTIES *p_none[1] = {&none};
        int four[1] = {4}, n = -1;
        ScriptItemizeOpenType(salam, 4, 3, 0, 0, it, tags, &count);
        HRESULT hr = ScriptShapeOpenType(dc, &sc, &it[0].a, tags[0], 0, 0, 0, 0, salam, 4, 32, clusters, cp, glyphs, gp, &n);
        printf("ot DejaVu Sans: salam tag %.4s, no ranges hr=%08lx glyphs %d:", (char *)&tags[0], hr, n);
        for (int g = 0; g < n; g++)
            printf(" %u", glyphs[g]);
        n = -1;
        hr = ScriptShapeOpenType(dc, &sc, &it[0].a, tags[0], 0, four, p_none, 1, salam, 4, 32, clusters, cp, glyphs, gp, &n);
        printf("; a range of no features hr=%08lx glyphs %d:", hr, n);
        for (int g = 0; g < n; g++)
            printf(" %u", glyphs[g]);
        printf("\n");
        ScriptFreeCache(&sc);
    }
}

/* The third round (#853, #850, #852, #851, #849, #833): kerning across a
 * hidden prefix, the edges inside clusters, raster fonts in
 * GetCharacterPlacementW, items around digits, and kashida. */
static void diff(const char *what, SHOT a, SHOT b) {
    printf(" %s %s", what, a.hash == b.hash ? "same" : "differs");
}

static void kern(const char *face_name) {
    static const WCHAR *texts[] = {L"File", L"AV", L"office", L"&File", L"F&ile", L"&AV", L"A&V", L"o&ffice", L"of&fice", L"Fi&le", L"&&File", L"T&o", L"&To"};
    for (int k = 0; k < 13; k++) {
        WCHAR plain[16];
        int n = lstrlenW(texts[k]), m = 0, amp = -1, fit_n = 0, ext[16], widths[16];
        SIZE size;
        RECT r = {10, 4, 400, 44}, rc = {10, 4, 400, 44}, rn = {10, 4, 400, 44};
        for (int i = 0; i < n; i++)
            if (texts[k][i] == '&' && amp < 0 && texts[k][i + 1] != '&')
                amp = i;
            else if (texts[k][i] == '&' && texts[k][i + 1] == '&')
                plain[m++] = texts[k][i++];
            else
                plain[m++] = texts[k][i];
        UINT flags = DT_SINGLELINE | DT_NOCLIP;
        GetTextExtentExPointW(dc, plain, m, 10000, &fit_n, ext, &size);
        DrawTextW(dc, texts[k], n, &rc, flags | DT_CALCRECT);
        DrawTextW(dc, plain, m, &rn, flags | DT_CALCRECT | DT_NOPREFIX);
        printf("kern %s (", face_name);
        hex(texts[k], n);
        printf("): extents");
        for (int i = 0; i < m; i++)
            printf(" %d", ext[i]);
        printf(", DT_CALCRECT %ld, of the plain text with DT_NOPREFIX %ld;", rc.right - rc.left, rn.right - rn.left);
        clear();
        TextOutW(dc, 10, 4, plain, m);
        SHOT t = shot();
        clear();
        DrawTextW(dc, plain, m, &r, flags | DT_NOPREFIX);
        SHOT np = shot();
        clear();
        DrawTextW(dc, texts[k], n, &r, flags | DT_HIDEPREFIX);
        SHOT hide = shot();
        clear();
        DrawTextW(dc, texts[k], n, &r, flags);
        SHOT d = shot();
        printf(" ink: TextOutW %d..%d, DrawTextW(DT_NOPREFIX) %d..%d, DrawTextW %d..%d;", t.left, t.right, np.left, np.right, d.left, d.right);
        diff("DT_NOPREFIX/TextOutW", np, t);
        diff("DT_HIDEPREFIX/TextOutW", hide, t);
        diff("DT_HIDEPREFIX/DT_NOPREFIX", hide, np);
        diff("DrawTextW/TextOutW", d, t);
        /* DrawTextW against TextOutW of the plain text: what changed. */
        clear();
        TextOutW(dc, 10, 4, plain, m);
        keep();
        clear();
        DrawTextW(dc, texts[k], n, &r, flags);
        printf("; DrawTextW against TextOutW: ");
        print_changed();
        clear();
        DrawTextW(dc, texts[k], n, &r, flags | DT_PREFIXONLY);
        SHOT only = shot();
        printf("; DT_PREFIXONLY ink %d..%d rows %d..%d", only.left, only.right, only.top, only.bottom);
        for (int mode = 0; mode < 4; mode++) {
            static const DWORD modes[] = {0, SSA_HOTKEY, SSA_HIDEHOTKEY, SSA_HOTKEYONLY};
            static const char *names[] = {"plain", "SSA_HOTKEY", "SSA_HIDEHOTKEY", "SSA_HOTKEYONLY"};
            SCRIPT_STRING_ANALYSIS ssa = 0;
            const WCHAR *s = mode ? texts[k] : plain;
            int len = mode ? n : m;
            if (ScriptStringAnalyse(dc, s, len, 64, -1, SSA_GLYPHS | SSA_FALLBACK | modes[mode], 0, 0, 0, 0, 0, 0, &ssa) != S_OK)
                continue;
            ScriptStringGetLogicalWidths(ssa, widths);
            printf("; %s: size %ld widths", names[mode], ScriptString_pSize(ssa)->cx);
            for (int i = 0; i < len; i++)
                printf(" %d", widths[i]);
            clear();
            ScriptStringOut(ssa, 10, 4, 0, 0, 0, 0, FALSE);
            SHOT u = shot();
            printf(" ink %d..%d", u.left, u.right);
            diff("/TextOutW", u, t);
            diff("/DrawTextW", u, d);
            ScriptStringFree(&ssa);
        }
        printf("\n");
    }
}

/* The edges of characters inside clusters, by ScriptStringCPtoX and by
 * ScriptCPtoX, and their logical widths. */
static void edges(const char *face_name) {
    static const WCHAR *texts[] = {L"\x0628\x064e\x0628", L"\x05e9\x05bc\x05dc", L"\x0628\x064e\x0651\x0628", L"x\x0301" L"b", L"a\x0301" L"b", L"\x0644\x064e\x0627", L"\x0633\x0644\x0627\x0645",
                                   L"\x0e01\x0e34\x0e48\x0e01", L"\x05e9\x05bc\x05b8\x05dc", L"office", L"\x0915\x094d\x0937", L"e\x0301\x0301", L"\x0644\x0627\x064e", L"\x05d1\x05bc", L"\x0628\x064e"};
    static const char *names[] = {"beh fatha beh", "shin dagesh lamed", "beh fatha shadda beh", "x acute b", "a acute b", "lam fatha alef", "salam", "ko kai i mai-ek ko kai", "shin dagesh qamats lamed",
                                  "office", "ksha", "e acute acute", "lam alef fatha", "bet dagesh", "beh fatha"};
    for (int k = 0; k < 15; k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s), count = 0, widths[32];
        SCRIPT_ITEM items[16];
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        SCRIPT_CACHE sc = 0;
        SCRIPT_STRING_ANALYSIS ssa = 0;
        if (ScriptStringAnalyse(dc, s, n, 64, -1, SSA_GLYPHS | SSA_FALLBACK, 0, &control, &state, 0, 0, 0, &ssa) == S_OK) {
            printf("edges %s %s: size %ld ScriptStringCPtoX", face_name, names[k], ScriptString_pSize(ssa)->cx);
            for (int i = 0; i < n; i++) {
                int x0 = -1, x1 = -1;
                ScriptStringCPtoX(ssa, i, FALSE, &x0);
                ScriptStringCPtoX(ssa, i, TRUE, &x1);
                printf(" %d..%d", x0, x1);
            }
            ScriptStringGetLogicalWidths(ssa, widths);
            printf(" logical widths");
            for (int i = 0; i < n; i++)
                printf(" %d", widths[i]);
            printf(" XtoCP");
            for (int x = -1; x <= ScriptString_pSize(ssa)->cx; x++) {
                int cp = -9, trailing = -9;
                ScriptStringXtoCP(ssa, x, &cp, &trailing);
                printf(" %d/%d", cp, trailing);
            }
            printf("\n");
            ScriptStringFree(&ssa);
        }
        ScriptItemize(s, n, 15, &control, &state, items, &count);
        for (int i = 0; i < count; i++) {
            int start = items[i].iCharPos, len = items[i + 1].iCharPos - start, ng = 0, adv[32];
            WORD glyphs[32], clusters[32];
            SCRIPT_VISATTR va[32];
            GOFFSET off[32];
            ABC abc;
            if (FAILED(ScriptShape(dc, &sc, s + start, len, 32, &items[i].a, glyphs, clusters, va, &ng)))
                continue;
            ScriptPlace(dc, &sc, glyphs, ng, va, &items[i].a, adv, off, &abc);
            printf("edges %s %s item %d script %d rtl %d: glyphs", face_name, names[k], i, items[i].a.eScript, items[i].a.fRTL);
            for (int g = 0; g < ng; g++)
                printf(" %u", glyphs[g]);
            printf(" clusters");
            for (int c = 0; c < len; c++)
                printf(" %u", clusters[c]);
            printf(" advances");
            for (int g = 0; g < ng; g++)
                printf(" %d", adv[g]);
            printf(" clusterstart");
            for (int g = 0; g < ng; g++)
                printf(" %d", va[g].fClusterStart);
            printf(" diacritic");
            for (int g = 0; g < ng; g++)
                printf(" %d", va[g].fDiacritic);
            printf(" zerowidth");
            for (int g = 0; g < ng; g++)
                printf(" %d", va[g].fZeroWidth);
            printf(" ScriptCPtoX");
            for (int c = 0; c < len; c++) {
                int x0 = -1, x1 = -1;
                ScriptCPtoX(c, FALSE, len, ng, clusters, va, adv, &items[i].a, &x0);
                ScriptCPtoX(c, TRUE, len, ng, clusters, va, adv, &items[i].a, &x1);
                printf(" %d..%d", x0, x1);
            }
            ScriptGetLogicalWidths(&items[i].a, len, ng, adv, clusters, va, widths);
            printf(" ScriptGetLogicalWidths");
            for (int c = 0; c < len; c++)
                printf(" %d", widths[c]);
            printf(" ScriptXtoCP");
            for (int x = -1; x <= abc.abcA + (int)abc.abcB + abc.abcC; x++) {
                int cp = -9, trailing = -9;
                ScriptXtoCP(x, len, ng, clusters, va, adv, &items[i].a, &cp, &trailing);
                printf(" %d/%d", cp, trailing);
            }
            SCRIPT_LOGATTR la[32];
            ScriptBreak(s + start, len, &items[i].a, la);
            printf(" char stops");
            for (int c = 0; c < len; c++)
                printf(" %d", la[c].fCharStop);
            printf("\n");
        }
        ScriptFreeCache(&sc);
    }
    /* A prefix inside a cluster. */
    static const WCHAR *pre[] = {L"&\x0644\x0627", L"\x0644&\x0627", L"\x0633\x0644&\x0627\x0645", L"&\x05e9\x05bc\x05dc", L"\x05e9&\x05bc\x05dc", L"o&ffice", L"of&fice", L"off&ice", L"&\x0628\x064e\x0628",
                                 L"\x0628&\x064e\x0628", L"\x0628\x064e&\x0628", L"&x\x0301", L"\x0633&\x0644\x0627\x0645", L"&\x0633\x0644\x0627\x0645", L"\x0633\x0644\x0627&\x0645"};
    static const char *pre_names[] = {"&lam alef", "lam &alef", "seen lam &alef meem", "&shin dagesh lamed", "shin &dagesh lamed", "o&ffice", "of&fice", "off&ice", "&beh fatha beh", "beh &fatha beh",
                                      "beh fatha &beh", "&x acute", "s&alam", "&salam", "sala&m"};
    for (int k = 0; k < 15; k++) {
        WCHAR plain[16];
        int n = lstrlenW(pre[k]), m = 0, amp = 0, widths[16];
        RECT r = {10, 4, 400, 44};
        for (int i = 0; i < n; i++)
            if (pre[k][i] == '&')
                amp = i;
            else
                plain[m++] = pre[k][i];
        clear();
        DrawTextW(dc, plain, m, &r, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX);
        keep();
        clear();
        DrawTextW(dc, pre[k], n, &r, DT_SINGLELINE | DT_NOCLIP);
        SHOT drawn = shot();
        printf("prefix %s %s: extent %d, DrawTextW against DT_NOPREFIX: ", face_name, pre_names[k], extent(plain, m));
        print_changed();
        SCRIPT_STRING_ANALYSIS ssa = 0;
        if (ScriptStringAnalyse(dc, pre[k], n, 64, -1, SSA_GLYPHS | SSA_FALLBACK | SSA_HOTKEY, 0, 0, 0, 0, 0, 0, &ssa) == S_OK) {
            printf("; SSA_HOTKEY size %ld CPtoX", ScriptString_pSize(ssa)->cx);
            for (int i = 0; i < n; i++) {
                int x0 = -1, x1 = -1;
                ScriptStringCPtoX(ssa, i, FALSE, &x0);
                ScriptStringCPtoX(ssa, i, TRUE, &x1);
                printf(" %d..%d", x0, x1);
            }
            ScriptStringGetLogicalWidths(ssa, widths);
            printf(" widths");
            for (int i = 0; i < n; i++)
                printf(" %d", widths[i]);
            clear();
            ScriptStringOut(ssa, 10, 4, 0, 0, 0, 0, FALSE);
            SHOT u = shot();
            printf(", ScriptStringOut %s DrawTextW's pixels (prefix at %d)", u.hash == drawn.hash ? "draws" : "does not draw", amp);
            ScriptStringFree(&ssa);
        }
        printf("\n");
    }
}

static int gcp_hash;
static void gcp_wide(const char *what, const WCHAR *s, int n, int max, DWORD flags) {
    WCHAR out[96], glyphs[96];
    UINT order[96];
    int dx[96], carets[96];
    char classes[96];
    GCP_RESULTSW r = {sizeof r, out, order, dx, carets, classes, glyphs, 96, 0};
    memset(out, 0, sizeof out);
    memset(glyphs, 0, sizeof glyphs);
    memset(order, 0xEE, sizeof order);
    memset(dx, 0xEE, sizeof dx);
    memset(carets, 0xEE, sizeof carets);
    memset(classes, 0, sizeof classes);
    DWORD placed = GetCharacterPlacementW(dc, s, n, max, &r, flags);
    printf("gcp %s: flags %06lx max %d: ret %08lx nGlyphs %u nMaxFit %d order", what, flags, max, placed, r.nGlyphs, r.nMaxFit);
    for (int i = 0; i < n; i++)
        printf(" %d", (int)order[i]);
    printf(" dx");
    for (UINT g = 0; g < r.nGlyphs && g < 96; g++)
        printf(" %d", dx[g]);
    printf(" carets");
    for (int i = 0; i < n; i++)
        printf(" %d", carets[i]);
    printf(" classes");
    for (int i = 0; i < n; i++)
        printf(" %d", (unsigned char)classes[i]);
    printf(" glyphs");
    for (UINT g = 0; g < r.nGlyphs && g < 96; g++)
        printf(" %u", glyphs[g]);
    printf(" out");
    for (int i = 0; i < n; i++)
        printf(" %04x", out[i]);
    /* Drawn by its glyphs against TextOutW of the text. */
    if (r.nGlyphs && r.nGlyphs < 96 && (flags & GCP_REORDER)) {
        clear();
        ExtTextOutW(dc, 10, 4, ETO_GLYPH_INDEX, 0, glyphs, r.nGlyphs, dx);
        SHOT a = shot();
        printf(" ink of the glyphs %d..%d", a.left, a.right);
        if (gcp_hash)
            printf(" hash %08x", a.hash);
    }
    printf("\n");
}

static void kashida(const char *face_name, int full) {
    static const WCHAR *words[] = {L"\x0633\x0644\x0627\x0645", L"\x0639\x0644\x064a\x0643\x0645", L"\x0645\x062d\x0645\x062f", L"\x0643\x062a\x0627\x0628", L"\x0628\x064a\x062a", L"\x0628\x064a\x0631",
                                   L"\x0628\x0631", L"\x0645\x062f\x0631\x0633\x0629", L"\x0627\x0644\x0644\x0647", L"\x0634\x0645\x0633", L"\x0635\x0628\x0627\x062d", L"\x0641\x064a",
                                   L"\x0639\x0644\x0649", L"\x062f\x0627\x0631", L"\x0645\x0646", L"\x0643\x0644", L"\x0647\x0630\x0647", L"\x0637\x0627\x0644\x0628", L"\x0642\x0644\x0645",
                                   L"\x0646\x0648\x0631", L"\x0645\x0639", L"\x062d\x0642", L"\x0628\x0640\x062a", L"\x0645\x0633\x0644\x0645", L"\x062e\x0628\x0632", L"\x062a\x0645\x0631",
                                   L"\x064a\x0648\x0645", L"\x0644\x0627", L"\x0643\x0644\x0627\x0645", L"\x0628\x0628", L"\x0628\x0628\x0628", L"\x0628\x0628\x0628\x0628", L"\x0628\x0628\x0628\x0628\x0628",
                                   L"\x0633\x0633\x0633", L"\x0628\x0633\x0628", L"\x0628\x0647", L"\x0628\x0627", L"\x0628\x062f", L"\x0628\x0643", L"\x0628\x0644", L"\x0628\x0648", L"\x0628\x0639",
                                   L"\x0628\x0629", L"\x0628\x0649", L"\x0628\x064a", L"\x0628\x0637", L"\x0628\x0628\x064a", L"\x0628\x0628\x0631", L"\x0633\x0628\x0631", L"\x0635\x0628",
                                   L"\x0628\x0635\x0628", L"\x0628\x064e\x0628\x064e\x0628", L"\x0633\x0644\x0627\x0645 \x0639\x0644\x064a\x0643\x0645", L"\x0645\x0646 \x062f\x0627\x0631", L"\x062f\x0627\x0631 \x062f\x0648\x0631",
                                   L"\x0643\x062a\x0627\x0628 \x0645\x062d\x0645\x062f \x062c\x0645\x064a\x0644", L"\x0628\x0628 \x0628\x0628 \x0628\x0628", L"ab \x0628\x0628\x0628 cd", L"\x0628\x0628\x0628 12 \x0628\x0628\x0628",
                                   L" \x0628\x0628\x0628 ", L"\x0628\x0633\x0645 \x0627\x0644\x0644\x0647 \x0627\x0644\x0631\x062d\x0645\x0646 \x0627\x0644\x0631\x062d\x064a\x0645"};
    int count_words = sizeof words / sizeof words[0];
    for (int k = 0; k < count_words; k++) {
        const WCHAR *s = words[k];
        int n = lstrlenW(s), count = 0, natural = extent(s, n);
        SCRIPT_ITEM items[16];
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        SCRIPT_CACHE sc = 0;
        if (!full && k != 0 && k != 1 && k != 52 && k != 55)
            continue;
        ScriptItemize(s, n, 15, &control, &state, items, &count);
        for (int i = 0; i < count; i++) {
            int start = items[i].iCharPos, len = items[i + 1].iCharPos - start, ng = 0, adv[64], out[64];
            WORD glyphs[64], clusters[64];
            SCRIPT_VISATTR va[64];
            GOFFSET off[64];
            ABC abc;
            if (FAILED(ScriptShape(dc, &sc, s + start, len, 64, &items[i].a, glyphs, clusters, va, &ng)))
                continue;
            ScriptPlace(dc, &sc, glyphs, ng, va, &items[i].a, adv, off, &abc);
            printf("kashida %s (", face_name);
            hex(s, n);
            printf(") item %d rtl %d: glyphs", i, items[i].a.fRTL);
            for (int g = 0; g < ng; g++)
                printf(" %u", glyphs[g]);
            printf(" clusters");
            for (int c = 0; c < len; c++)
                printf(" %u", clusters[c]);
            printf(" uJustification");
            for (int g = 0; g < ng; g++)
                printf(" %d", va[g].uJustification);
            printf(" advances");
            for (int g = 0; g < ng; g++)
                printf(" %d", adv[g]);
            static const int tries[][2] = {{13, 1}, {40, 1}, {3, 1}, {1, 1}, {100, 1}, {13, 7}, {13, 13}, {13, 14}, {40, 20}, {40, 21}, {13, 0}, {40, 0}, {13, -1}};
            for (int t = 0; t < 13; t++) {
                HRESULT hr = ScriptJustify(va, adv, ng, tries[t][0], tries[t][1], out);
                printf("; ScriptJustify(%d, min %d) hr=%08lx", tries[t][0], tries[t][1], hr);
                for (int g = 0; g < ng; g++)
                    printf(" %d", out[g] - adv[g]);
            }
            printf("\n");
        }
        ScriptFreeCache(&sc);
        static const int more[] = {13, 14, 40, 5, 100, 1, 7};
        for (int pass = 0; pass < 7; pass++) {
            SCRIPT_STRING_ANALYSIS ssa = 0;
            int want = natural + more[pass], widths[64] = {0};
            if (ScriptStringAnalyse(dc, s, n, 96, -1, SSA_GLYPHS | SSA_FIT | SSA_FALLBACK, want, &control, &state, 0, 0, 0, &ssa) != S_OK)
                continue;
            ScriptStringGetLogicalWidths(ssa, widths);
            printf("kashida %s (", face_name);
            hex(s, n);
            printf("): natural %d SSA_FIT +%d: logical widths", natural, more[pass]);
            for (int i = 0; i < n; i++)
                printf(" %d", widths[i]);
            clear();
            ScriptStringOut(ssa, 10, 4, 0, 0, 0, 0, FALSE);
            SHOT a = shot();
            printf(" ink %d..%d hash %08x\n", a.left, a.right, a.hash);
            ScriptStringFree(&ssa);
        }
        char what[160], *p = what;
        p += sprintf(p, "%s (", face_name);
        for (int i = 0; i < n; i++)
            p += sprintf(p, "%s%04x", i ? " " : "", s[i]);
        static const int gmore[] = {13, 40, 3, 100};
        for (int pass = 0; pass < 4; pass++) {
            sprintf(p, ") JUSTIFY KASHIDA +%d", gmore[pass]);
            gcp_wide(what, s, n, natural + gmore[pass], GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE | GCP_JUSTIFY | GCP_KASHIDA | GCP_MAXEXTENT);
        }
        sprintf(p, ") JUSTIFY +40");
        gcp_wide(what, s, n, natural + 40, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE | GCP_JUSTIFY | GCP_MAXEXTENT);
        sprintf(p, ") JUSTIFY KASHIDA +40 without GLYPHSHAPE");
        gcp_wide(what, s, n, natural + 40, GCP_REORDER | GCP_JUSTIFY | GCP_KASHIDA | GCP_MAXEXTENT);
        sprintf(p, ") JUSTIFY KASHIDA -5");
        gcp_wide(what, s, n, natural - 5, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE | GCP_JUSTIFY | GCP_KASHIDA | GCP_MAXEXTENT);
        sprintf(p, ") plain");
        gcp_wide(what, s, n, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE);
        /* The same picture? TextOutW with SetTextJustification. */
        clear();
        TextOutW(dc, 10, 4, s, n);
        SHOT plain = shot();
        printf("kashida %s (", face_name);
        hex(s, n);
        printf("): TextOutW ink %d..%d hash %08x\n", plain.left, plain.right, plain.hash);
    }
    /* Each letter alone, first, in the middle and last (beside behs). */
    if (!full)
        return;
    for (WCHAR c = 0x0621; c <= 0x06d5; c++) {
        if (c >= 0x063b && c <= 0x063f)
            continue;
        if (c >= 0x064b && c <= 0x0670)
            continue;
        if (c > 0x064a && c != 0x0671 && c != 0x067e && c != 0x0686 && c != 0x0698 && c != 0x06a9 && c != 0x06af && c != 0x06cc && c != 0x06c1 && c != 0x06d2 && c != 0x06d5 && c != 0x0679 && c != 0x0688 &&
            c != 0x0691 && c != 0x06ba && c != 0x06be)
            continue;
        WCHAR forms[5][4] = {{c, 0}, {c, 0x0628, 0}, {0x0628, c, 0x0628, 0}, {0x0628, c, 0}, {0x0644, c, 0}};
        printf("letter %s %04x:", face_name, c);
        for (int f = 0; f < 5; f++) {
            SCRIPT_ITEM items[8];
            int count = 0, n = lstrlenW(forms[f]), ng = 0;
            WORD glyphs[16], clusters[16];
            SCRIPT_VISATTR va[16];
            SCRIPT_CACHE sc = 0;
            ScriptItemize(forms[f], n, 7, 0, 0, items, &count);
            static const char *fn[] = {"alone", "first", "middle", "last", "after lam"};
            printf(" %s", fn[f]);
            if (count != 1 || FAILED(ScriptShape(dc, &sc, forms[f], n, 16, &items[0].a, glyphs, clusters, va, &ng))) {
                printf(" (%d items)", count);
                ScriptFreeCache(&sc);
                continue;
            }
            for (int g = 0; g < ng; g++)
                printf(" %d", va[g].uJustification);
            printf(" (clusters");
            for (int i = 0; i < n; i++)
                printf(" %u", clusters[i]);
            printf(")");
            ScriptFreeCache(&sc);
        }
        printf("\n");
    }
}

static void items_with(const char *what, const WCHAR *s, int level, int digit_substitute, int numeric_override, int with_control) {
    SCRIPT_CONTROL control = {0};
    SCRIPT_STATE state = {0};
    SCRIPT_ITEM items[32];
    int count = 0;
    state.uBidiLevel = level;
    state.fDigitSubstitute = digit_substitute;
    control.fNumericOverride = numeric_override;
    if (digit_substitute)
        control.uDefaultLanguage = MAKELANGID(LANG_ARABIC, SUBLANG_ARABIC_EGYPT);
    HRESULT hr = ScriptItemize(s, lstrlenW(s), 31, with_control ? &control : 0, with_control ? &state : 0, items, &count);
    printf("items3 %s (", what);
    hex(s, lstrlenW(s));
    printf(") %s level %d substitute %d numericoverride %d: hr=%08lx", with_control ? "control" : "no control", level, digit_substitute, numeric_override, hr);
    for (int i = 0; i < count; i++)
        printf(" [%d script %d level %d rtl %d layoutrtl %d override %d digits %d]", items[i].iCharPos, items[i].a.eScript, items[i].a.s.uBidiLevel, items[i].a.fRTL, items[i].a.fLayoutRTL,
               items[i].a.s.fOverrideDirection, items[i].a.s.fDigitSubstitute);
    printf("\n");
}

static void third(HFONT tahoma, HFONT dejavu, HFONT system_font, HFONT carlito) {
    struct { HFONT f; const char *name; } fonts[] = {{dejavu, "DejaVu Sans"}, {tahoma, "Tahoma"}, {carlito, "Carlito"}, {system_font, "System"}};
    for (int f = 0; f < 4; f++) {
        SelectObject(dc, fonts[f].f);
        kern(fonts[f].name);
        if (f != 2)
            edges(fonts[f].name);
        if (f < 2)
            kashida(fonts[f].name, 1);
        if (f == 3)
            kashida(fonts[f].name, 0);
    }
    /* A raster font in GetCharacterPlacementW. */
    SelectObject(dc, system_font);
    {
        static const WCHAR *texts[] = {L"abc", L"ab \x05e9\x05dc\x05d5\x05dd cd", L"\x05e9\x05dc\x05d5\x05dd", L"a\x0301" L"b", L"a\x0e01\x0e34" L"b", L"\x05e9\x05dc 12", L"a\x0416" L"b", L"a\x200f" L"b",
                                       L"ab \x0633\x0644\x0627\x0645 cd", L"a\x00e9\x0142" L"b"};
        static const char *names[] = {"abc", "ab shalom cd", "shalom", "a acute b", "a ko-kai i b", "shin lamed 12", "a zhe b", "a RLM b", "ab salam cd", "a e-acute l-stroke b"};
        for (int k = 0; k < 10; k++) {
            char what[96];
            int n = lstrlenW(texts[k]);
            WORD idx[16];
            GetGlyphIndicesW(dc, texts[k], n, idx, GGI_MARK_NONEXISTING_GLYPHS);
            printf("gcp System %s: extent %d, GetGlyphIndices", names[k], extent(texts[k], n));
            for (int i = 0; i < n; i++)
                printf(" %u", idx[i]);
            printf("\n");
            sprintf(what, "System %s plain", names[k]);
            gcp_wide(what, texts[k], n, 0, 0);
            sprintf(what, "System %s REORDER", names[k]);
            gcp_wide(what, texts[k], n, 0, GCP_REORDER);
            sprintf(what, "System %s REORDER GLYPHSHAPE", names[k]);
            gcp_wide(what, texts[k], n, 0, GCP_REORDER | GCP_GLYPHSHAPE);
            sprintf(what, "System %s JUSTIFY +40", names[k]);
            gcp_wide(what, texts[k], n, extent(texts[k], n) + 40, GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT);
            sprintf(what, "System %s MAXEXTENT -5", names[k]);
            gcp_wide(what, texts[k], n, extent(texts[k], n) - 5, GCP_REORDER | GCP_MAXEXTENT);
        }
    }
    /* GCP_JUSTIFY on a raster font, lines of several kinds (#852). */
    {
        static const WCHAR *texts[] = {L"ab cd", L"ab cd ef", L"a b", L"ab \x05e9\x05dc", L"\x05e9\x05dc cd", L"ab\x05e9\x05dc" L"cd", L"ab \x05e9\x05dc\x05d5\x05dd cd", L"a\x0416 b", L"\x0416\x0416 \x0416\x0416",
                                       L"\x05e9\x05dc \x05d5\x05dd", L"a \x05e9 b", L"ab 12", L"a\x200f" L"b", L"a\x200f\x200f" L"b", L"ab\x200f" L"cd", L"abcd\x05e9", L"\x05e9" L"abcd"};
        static const char *names[] = {"ab cd", "ab cd ef", "a b", "ab shin lamed", "shin lamed cd", "ab shin lamed cd (no spaces)", "ab shalom cd", "a zhe b (space after zhe)", "zhe zhe zhe zhe", "shin lamed vav mem",
                                      "a shin b", "ab 12", "a RLM b", "a RLM RLM b", "ab RLM cd", "abcd shin", "shin abcd"};
        static const int extras[] = {1, 7, 13, 40, 100};
        for (int k = 0; k < 17; k++) {
            int n = lstrlenW(texts[k]);
            for (int e = 0; e < 5; e++) {
                char what[96];
                sprintf(what, "System justify %s +%d", names[k], extras[e]);
                gcp_wide(what, texts[k], n, extent(texts[k], n) + extras[e], GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT);
            }
            char what[96];
            sprintf(what, "System justify %s +40 without REORDER", names[k]);
            gcp_wide(what, texts[k], n, extent(texts[k], n) + 40, GCP_JUSTIFY | GCP_MAXEXTENT);
        }
    }
    /* Items around digits and the Arabic letter mark. */
    static const WCHAR *digit_texts[] = {L"abc 123", L"123", L"123 abc", L"abc 123 def", L"\x05d0 123", L"\x05d0 12", L"12 \x05d0", L"\x05d0 12 \x05d1", L"a 12", L"12$", L"$12", L"12 34", L"a 12$", L"12.5",
                                         L"12%", L"\x05d0 12$", L"\x05d0" L"12", L"12", L"1", L"\x05d0\x061c" L"12", L"\x061c", L"\x0633\x061c", L"a\x061c" L"b", L"\x0633 12", L"\x0633" L"12", L"12 \x0633",
                                         L"\x05d0\x2067" L"1\x2069\x05d1", L"\x05d0\x2067" L"12 a\x2069\x05d1", L"\x2067" L"12\x2069", L"a\x2067" L"12\x2069" L"b", L"\x05d0 12 34 \x05d1", L"\x05d0 1+2 \x05d1",
                                         L"\x05d0 12,5 \x05d1", L"12 a", L"12 \x05d0 34", L"\x0661\x0662", L"a \x0661\x0662", L"\x05d0 \x0661\x0662", L"12-34", L"(12)"};
    static const char *digit_names[] = {"abc 123", "123", "123 abc", "abc 123 def", "alef 123", "alef 12", "12 alef", "alef 12 bet", "a 12", "12$", "$12", "12 34", "a 12$", "12.5", "12%", "alef 12$", "alef12",
                                        "12", "1", "alef ALM 12", "ALM", "seen ALM", "a ALM b", "seen 12", "seen12", "12 seen", "alef RLI 1 PDI bet", "alef RLI 12 a PDI bet", "RLI 12 PDI", "a RLI 12 PDI b",
                                        "alef 12 34 bet", "alef 1+2 bet", "alef 12,5 bet", "12 a", "12 alef 34", "arabic 12", "a arabic 12", "alef arabic 12", "12-34", "(12)"};
    for (int k = 0; k < 40; k++) {
        items_with(digit_names[k], digit_texts[k], 0, 0, 0, 0);
        for (int level = 0; level < 2; level++) {
            items_with(digit_names[k], digit_texts[k], level, 0, 0, 1);
            items_with(digit_names[k], digit_texts[k], level, 1, 0, 1);
            items_with(digit_names[k], digit_texts[k], level, 0, 1, 1);
        }
    }
}

/* The fourth round (#865, #849, #833, #869, #867, #868): ScriptJustify as
 * the pure function it is (made-up SCRIPT_VISATTRs and advances, so the
 * rule shows without a font), kashida drawn, a raster font's composed
 * letters, fNumericOverride drawn, the items of letters with marks. */
static void sj(const char *what, const int *classes, const int *adv, int n, int dx, int min_kashida) {
    SCRIPT_VISATTR va[32];
    int out[32];
    memset(va, 0, sizeof va);
    for (int g = 0; g < n; g++) {
        va[g].uJustification = classes[g] & 15;
        va[g].fClusterStart = !(classes[g] & 0x100);
        va[g].fDiacritic = (classes[g] & 0x200) != 0;
        va[g].fZeroWidth = (classes[g] & 0x400) != 0;
    }
    HRESULT hr = ScriptJustify(va, adv, n, dx, min_kashida, out);
    printf("sj %s c", what);
    for (int g = 0; g < n; g++)
        printf(" %d", classes[g]);
    printf(" a");
    for (int g = 0; g < n; g++)
        printf(" %d", adv[g]);
    printf(" dx %d min %d hr=%lx:", dx, min_kashida, hr);
    for (int g = 0; g < n; g++)
        printf(" %d", out[g] - adv[g]);
    printf("\n");
}

static unsigned lcg_state = 12345;
static unsigned lcg(void) {
    lcg_state = lcg_state * 1103515245u + 12345u;
    return (lcg_state >> 16) & 0x7fff;
}

static void justify_rules(void) {
    /* Blanks and characters (#865). */
    static const struct { const char *name; int n; int c[10]; int a[10]; } lines[] = {
        {"ab cd", 5, {2, 2, 4, 2, 2}, {8, 8, 4, 7, 8}},
        {"ab cd wide space", 5, {2, 2, 4, 2, 2}, {8, 8, 8, 7, 8}},
        {"ab cd space 20", 5, {2, 2, 4, 2, 2}, {8, 8, 20, 7, 8}},
        {"ab cd space 0", 5, {2, 2, 4, 2, 2}, {8, 8, 0, 7, 8}},
        {"ab cd space 1", 5, {2, 2, 4, 2, 2}, {8, 8, 1, 7, 8}},
        {"ab cd wide letters", 5, {2, 2, 4, 2, 2}, {20, 20, 4, 20, 20}},
        {"ab cd narrow letters", 5, {2, 2, 4, 2, 2}, {3, 3, 4, 3, 3}},
        {"ab cd zero letters", 5, {2, 2, 4, 2, 2}, {0, 0, 4, 0, 0}},
        {"a b", 3, {2, 4, 2}, {8, 4, 8}},
        {"ab cd ef", 8, {2, 2, 4, 2, 2, 4, 2, 2}, {8, 8, 4, 7, 8, 4, 8, 4}},
        {"ab cd ef gh", 10, {2, 2, 4, 2, 2, 4, 2, 2, 4, 2}, {8, 8, 4, 7, 8, 4, 8, 4, 4, 8}},
        {"ab  cd", 6, {2, 2, 4, 4, 2, 2}, {8, 8, 4, 4, 7, 8}},
        {"ab cd unequal spaces", 8, {2, 2, 4, 2, 2, 4, 2, 2}, {8, 8, 4, 7, 8, 10, 8, 4}},
        {"abcd", 4, {2, 2, 2, 2}, {8, 8, 7, 8}},
        {"abcd ", 5, {2, 2, 2, 2, 4}, {8, 8, 7, 8, 4}},
        {" abcd", 5, {4, 2, 2, 2, 2}, {4, 8, 8, 7, 8}},
        {"a", 1, {2}, {8}},
        {" ", 1, {4}, {4}},
        {"none none", 5, {0, 0, 4, 0, 0}, {8, 8, 4, 7, 8}},
        {"all none", 4, {0, 0, 0, 0}, {8, 8, 7, 8}},
        {"arabic blank among characters", 5, {2, 2, 1, 2, 2}, {8, 8, 4, 7, 8}},
        {"blank among arabic normal", 5, {7, 7, 4, 7, 7}, {8, 8, 4, 7, 8}},
        {"arabic blank among arabic normal", 5, {7, 7, 1, 7, 7}, {8, 8, 4, 7, 8}},
        {"reserved 3 5 6", 5, {3, 5, 4, 6, 2}, {8, 8, 4, 7, 8}},
        {"mark not a cluster start", 5, {2, 0x102, 4, 2, 2}, {8, 0, 4, 7, 8}},
        {"diacritic zero width", 5, {2, 0x602, 4, 2, 2}, {8, 0, 4, 7, 8}},
        {"zero width character", 5, {2, 0x402, 4, 2, 2}, {8, 0, 4, 7, 8}},
    };
    for (int k = 0; k < (int)(sizeof lines / sizeof lines[0]); k++) {
        for (int dx = 1; dx <= 64; dx++)
            sj(lines[k].name, lines[k].c, lines[k].a, lines[k].n, dx, 1);
        static const int more[] = {80, 100, 150, 200, 400, 1000};
        for (int m = 0; m < 6; m++)
            sj(lines[k].name, lines[k].c, lines[k].a, lines[k].n, more[m], 1);
        for (int dx = -1; dx >= -40; dx--)
            sj(lines[k].name, lines[k].c, lines[k].a, lines[k].n, dx, 1);
    }
    /* Kashida (#849): every line of up to four glyphs over the classes,
     * all 10 wide, widened by 13 (a kashida 7 or less). */
    static const int cls[] = {0, 1, 2, 4, 7, 8, 9, 10, 11, 12, 13, 14, 15};
    int ten[8] = {10, 10, 10, 10, 10, 10, 10, 10};
    for (int n = 1; n <= 4; n++) {
        int total = 1;
        for (int i = 0; i < n; i++)
            total *= 13;
        for (int code = 0; code < total; code++) {
            int c[4], v = code, any = 0;
            for (int i = 0; i < n; i++) {
                c[i] = cls[v % 13];
                v /= 13;
                any |= c[i] >= 7;
            }
            if (any)
                sj("k", c, ten, n, 13, 1);
        }
    }
    /* Longer lines, other amounts and widths, by chance. */
    for (int k = 0; k < 6000; k++) {
        int n = 5 + lcg() % 5, c[10], a[10];
        for (int i = 0; i < n; i++) {
            unsigned r = lcg() % 20;
            c[i] = r < 13 ? cls[r] : r < 16 ? 7 : r < 18 ? 0 : 1;
            a[i] = k % 3 == 0 ? 10 : 1 + lcg() % 20;
        }
        static const int dxs[] = {13, 40, 3, 100, 7, 1};
        static const int mins[] = {1, 7, 0, 14, 41, 2};
        sj("r", c, a, n, dxs[k % 6], mins[(k / 6) % 6]);
    }
    /* The amount and the least kashida. */
    static const int words[][6] = {{9, 12, 0, -1}, {7, 7, 14, -1}, {0, 9, 12, 14, -1}, {7, 7, 12, 7, 0, -1}, {7, 7, 12, 7, 0, 1}, {13, 12, 0, -1}, {12, 1, 12, 1, 12, -1}, {14, 1, 9, 1, 12, 0}};
    for (int k = 0; k < 8; k++) {
        int n = 0;
        while (n < 6 && words[k][n] >= 0)
            n++;
        for (int dx = 1; dx <= 40; dx++)
            for (int min = 0; min <= 16; min += 4)
                sj("w", words[k], ten, n, dx, min ? min - 1 : 0);
        for (int dx = -1; dx >= -12; dx--)
            sj("w", words[k], ten, n, dx, 1);
    }
}

/* How a justified item is drawn: ScriptTextOut with piJustify against
 * the advances widened, and GetCharacterPlacementW's kashidas. */
static void kashida_drawn(const char *face_name) {
    static const WCHAR *words[] = {L"\x0628\x0628\x0628", L"\x0633\x0644\x0627\x0645", L"\x0645\x062d\x0645\x062f", L"\x0628\x0633\x0628", L"\x0633\x0644\x0627\x0645 \x0639\x0644\x064a\x0643\x0645"};
    for (int k = 0; k < 5; k++) {
        const WCHAR *s = words[k];
        int n = lstrlenW(s), count = 0;
        SCRIPT_ITEM items[16];
        SCRIPT_CACHE sc = 0;
        ScriptItemize(s, n, 15, 0, 0, items, &count);
        for (int i = 0; i < count; i++) {
            int start = items[i].iCharPos, len = items[i + 1].iCharPos - start, ng = 0, adv[64], out[64];
            WORD glyphs[64], clusters[64];
            SCRIPT_VISATTR va[64];
            GOFFSET off[64];
            ABC abc;
            if (FAILED(ScriptShape(dc, &sc, s + start, len, 64, &items[i].a, glyphs, clusters, va, &ng)))
                continue;
            ScriptPlace(dc, &sc, glyphs, ng, va, &items[i].a, adv, off, &abc);
            static const int dxs[] = {13, 40, 3};
            for (int d = 0; d < 3; d++) {
                ScriptJustify(va, adv, ng, dxs[d], 1, out);
                clear();
                ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[i].a, 0, 0, glyphs, ng, adv, out, off);
                SHOT a = shot();
                clear();
                ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[i].a, 0, 0, glyphs, ng, out, 0, off);
                SHOT b = shot();
                clear();
                ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[i].a, 0, 0, glyphs, ng, adv, 0, off);
                SHOT c = shot();
                printf("kashida drawn %s (", face_name);
                hex(s + start, len);
                printf(") item %d +%d: justify", i, dxs[d]);
                for (int g = 0; g < ng; g++)
                    printf(" %d", out[g] - adv[g]);
                printf("; ScriptTextOut with piJustify ink %d..%d hash %08x; widened advances alone ink %d..%d hash %08x; natural ink %d..%d hash %08x; rows of piJustify", a.left, a.right, a.hash,
                       b.left, b.right, b.hash, c.left, c.right, c.hash);
                /* The inked columns of each row that differs. */
                clear();
                ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[i].a, 0, 0, glyphs, ng, adv, out, off);
                keep();
                clear();
                ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[i].a, 0, 0, glyphs, ng, out, 0, off);
                printf(" ");
                print_changed();
                printf("\n");
            }
        }
        ScriptFreeCache(&sc);
    }
}

/* A raster font's letters with combining marks (#869). */
static void raster_marks(const char *face_name) {
    static const WCHAR *texts[] = {L"a\x0301", L"x\x0301", L"a\x0308", L"e\x0301" L"b", L"A\x030a", L"a\x0301\x0301", L"a\x0328", L"\x0301", L" \x0301", L"ba\x0301", L"n\x0303", L"c\x0327", L"o\x0302",
                                   L"a\x0300", L"a\x0302\x0301", L"y\x0308", L"Y\x0308", L"s\x030c", L"a\x0301" L"e\x0301", L"\x00e1", L"a\x200d\x0301", L"\x0416\x0301", L"a\x0301 b", L"1\x0301", L"a\x0303\x0308"};
    static const char *names[] = {"a acute", "x acute", "a diaeresis", "e acute b", "A ring", "a acute acute", "a ogonek", "acute alone", "space acute", "b a acute", "n tilde", "c cedilla", "o circumflex",
                                  "a grave", "a circumflex acute", "y diaeresis", "Y diaeresis", "s caron", "a acute e acute", "precomposed a acute", "a ZWJ acute", "zhe acute", "a acute space b", "1 acute",
                                  "a tilde diaeresis"};
    for (int k = 0; k < 25; k++) {
        const WCHAR *s = texts[k];
        char what[96];
        int n = lstrlenW(s), count = 0;
        WORD idx[16];
        SCRIPT_ITEM items[16];
        SCRIPT_CACHE sc = 0;
        GetGlyphIndicesW(dc, s, n, idx, GGI_MARK_NONEXISTING_GLYPHS);
        clear();
        TextOutW(dc, 10, 4, s, n);
        SHOT t = shot();
        clear();
        ExtTextOutW(dc, 10, 4, 0, 0, s, n, 0);
        SHOT e = shot();
        clear();
        RECT r = {10, 4, W, H};
        DrawTextW(dc, s, n, &r, DT_NOPREFIX | DT_SINGLELINE | DT_NOCLIP);
        SHOT d = shot();
        printf("marks %s %s: extent %d GetGlyphIndices", face_name, names[k], extent(s, n));
        for (int i = 0; i < n; i++)
            printf(" %u", idx[i]);
        printf(" TextOutW ink %d..%d rows %d..%d hash %08x ExtTextOutW hash %08x DrawTextW hash %08x\n", t.left, t.right, t.top, t.bottom, t.hash, e.hash, d.hash);
        sprintf(what, "%s marks %s plain", face_name, names[k]);
        gcp_wide(what, s, n, 0, 0);
        sprintf(what, "%s marks %s REORDER", face_name, names[k]);
        gcp_wide(what, s, n, 0, GCP_REORDER);
        sprintf(what, "%s marks %s REORDER GLYPHSHAPE", face_name, names[k]);
        gcp_wide(what, s, n, 0, GCP_REORDER | GCP_GLYPHSHAPE);
        sprintf(what, "%s marks %s GLYPHSHAPE", face_name, names[k]);
        gcp_wide(what, s, n, 0, GCP_GLYPHSHAPE);
        sprintf(what, "%s marks %s DIACRITIC", face_name, names[k]);
        gcp_wide(what, s, n, 0, GCP_REORDER | GCP_DIACRITIC);
        /* The glyphs drawn, as a program that asked for them draws them. */
        {
            WCHAR out[32], glyphs[32];
            int dx[32];
            GCP_RESULTSW res = {sizeof res, out, 0, dx, 0, 0, glyphs, 32, 0};
            if (GetCharacterPlacementW(dc, s, n, 0, &res, GCP_REORDER | GCP_GLYPHSHAPE) && res.nGlyphs) {
                clear();
                ExtTextOutW(dc, 10, 4, ETO_GLYPH_INDEX, 0, glyphs, res.nGlyphs, dx);
                SHOT g = shot();
                printf("marks %s %s: glyphs drawn hash %08x (%s TextOutW)\n", face_name, names[k], g.hash, g.hash == t.hash ? "as" : "not as");
            }
        }
        sprintf(what, "marks %s in %s", names[k], face_name);
        shape(what, s, 0, 0, 0, 0);
        ScriptItemize(s, n, 15, 0, 0, items, &count);
        printf("marks %s %s: %d items, scripts", face_name, names[k], count);
        for (int i = 0; i < count; i++)
            printf(" [%d script %d]", items[i].iCharPos, items[i].a.eScript);
        SCRIPT_STRING_ANALYSIS ssa = 0;
        if (ScriptStringAnalyse(dc, s, n, 64, -1, SSA_GLYPHS | SSA_FALLBACK, 0, 0, 0, 0, 0, 0, &ssa) == S_OK) {
            int widths[32];
            ScriptStringGetLogicalWidths(ssa, widths);
            printf(" ScriptString size %ld logical widths", ScriptString_pSize(ssa)->cx);
            for (int i = 0; i < n; i++)
                printf(" %d", widths[i]);
            clear();
            ScriptStringOut(ssa, 10, 4, 0, 0, 0, 0, FALSE);
            SHOT o = shot();
            printf(" ScriptStringOut hash %08x (%s TextOutW)", o.hash, o.hash == t.hash ? "as" : "not as");
            ScriptStringFree(&ssa);
        }
        printf("\n");
        ScriptFreeCache(&sc);
    }
    /* The picture of the precomposed letter, to compare. */
    static const WCHAR *whole[] = {L"\x00e1", L"\x00e4", L"\x00e9" L"b", L"\x00c5", L"\x00f1", L"\x00e7", L"\x00f4", L"\x00e0", L"\x00ff", L"\x0178", L"\x0161", L"\x00e1\x00e9", L"a", L"x", L"b\x00e1", L"\x00e1 b"};
    for (int k = 0; k < 16; k++) {
        clear();
        TextOutW(dc, 10, 4, whole[k], lstrlenW(whole[k]));
        SHOT t = shot();
        printf("marks %s whole (", face_name);
        hex(whole[k], lstrlenW(whole[k]));
        printf("): extent %d TextOutW ink %d..%d rows %d..%d hash %08x\n", extent(whole[k], lstrlenW(whole[k])), t.left, t.right, t.top, t.bottom, t.hash);
    }
}

/* fNumericOverride drawn (#867). */
static void numeric_override(const char *face_name) {
    static const WCHAR *texts[] = {L"123", L"abc 123", L"123 abc", L"\x05d0 12", L"12 \x05d0", L"12 34", L"abc 123 def", L"12.5", L"\x05d0 12 \x05d1", L"1"};
    static const char *names[] = {"123", "abc 123", "123 abc", "alef 12", "12 alef", "12 34", "abc 123 def", "12.5", "alef 12 bet", "1"};
    for (int k = 0; k < 10; k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s);
        clear();
        TextOutW(dc, 10, 4, s, n);
        SHOT plain = shot();
        clear();
        ExtTextOutW(dc, 10, 4, ETO_RTLREADING, 0, s, n, 0);
        SHOT rtl = shot();
        printf("numeric %s %s: TextOutW hash %08x ink %d..%d; ETO_RTLREADING hash %08x ink %d..%d\n", face_name, names[k], plain.hash, plain.left, plain.right, rtl.hash, rtl.left, rtl.right);
        for (int level = 0; level < 2; level++)
            for (int over = 0; over < 2; over++) {
                SCRIPT_CONTROL control = {0};
                SCRIPT_STATE state = {0};
                SCRIPT_STRING_ANALYSIS ssa = 0;
                char what[96];
                control.fNumericOverride = over;
                state.uBidiLevel = level;
                sprintf(what, "numeric %s level %d override %d in %s", names[k], level, over, face_name);
                shape(what, s, &control, &state, 0, 0);
                if (ScriptStringAnalyse(dc, s, n, 64, -1, SSA_GLYPHS | SSA_FALLBACK | (level ? SSA_RTL : 0), 0, &control, &state, 0, 0, 0, &ssa) == S_OK) {
                    int widths[32], order[32];
                    ScriptStringGetLogicalWidths(ssa, widths);
                    ScriptStringGetOrder(ssa, (UINT *)order);
                    clear();
                    ScriptStringOut(ssa, 10, 4, 0, 0, 0, 0, FALSE);
                    SHOT o = shot();
                    printf("numeric %s %s level %d override %d: ScriptStringOut hash %08x ink %d..%d (%s) size %ld order", face_name, names[k], level, over, o.hash, o.left, o.right,
                           o.hash == plain.hash ? "TextOutW's" : o.hash == rtl.hash ? "ETO_RTLREADING's" : "neither", ScriptString_pSize(ssa)->cx);
                    for (int i = 0; i < n; i++)
                        printf(" %d", order[i]);
                    printf(" CPtoX");
                    for (int i = 0; i < n; i++) {
                        int x0 = -1, x1 = -1;
                        ScriptStringCPtoX(ssa, i, FALSE, &x0);
                        ScriptStringCPtoX(ssa, i, TRUE, &x1);
                        printf(" %d..%d", x0, x1);
                    }
                    printf("\n");
                    ScriptStringFree(&ssa);
                }
            }
    }
    /* The digits as other strings draw them, to tell the orders apart. */
    static const WCHAR *refs[] = {L"321", L"abc 321", L"321 abc", L"21", L"43 21", L"5.21"};
    for (int k = 0; k < 6; k++) {
        clear();
        TextOutW(dc, 10, 4, refs[k], lstrlenW(refs[k]));
        SHOT t = shot();
        printf("numeric %s reference (", face_name);
        hex(refs[k], lstrlenW(refs[k]));
        printf("): TextOutW hash %08x ink %d..%d\n", t.hash, t.left, t.right);
    }
}

/* The items of letters with combining marks (#868), and their edges. */
static void mark_items(const char *face_name) {
    static const WCHAR *texts[] = {L"x\x0301", L"ab x\x0301 cd", L"abx\x0301" L"cd", L"x\x0301y", L"ab\x0301", L"\x00e9", L"ab \x00e9 cd", L"\x0436\x0301", L"ab \x0436\x0301 cd", L"\x03b1\x0301", L"1\x0301",
                                   L" \x0301", L"\x0301", L"\x0301" L"a", L"a\x0301\x0301" L"b", L"a\x0301" L"b\x0301" L"c", L"a\x0301 b\x0301", L"x\x0301 \x05d0", L"\x05d0 x\x0301", L"a\x200d" L"b",
                                   L"a\x0301" L"12", L"12a\x0301", L"a.\x0301", L"a\x20dd" L"b", L"a\x0483" L"b", L"\x0436\x0483", L"a\x05b0" L"b", L"a\x064e" L"b", L"abcx\x0301", L"x\x0301" L"abc",
                                   L"a b\x0301", L"a\xfe20" L"b", L"a\x1dc0" L"b", L"ab", L"a b", L"\x0436", L"a\x0436", L"a\x0436\x0301"};
    static const char *names[] = {"x acute", "ab x acute cd", "abx acute cd", "x acute y", "ab acute", "e-acute", "ab e-acute cd", "zhe acute", "ab zhe acute cd", "alpha acute", "1 acute", "space acute",
                                  "acute", "acute a", "a acute acute b", "a acute b acute c", "a acute space b acute", "x acute space alef", "alef space x acute", "a ZWJ b", "a acute 12", "12 a acute",
                                  "a dot acute", "a enclosing circle b", "a titlo b", "zhe titlo", "a sheva b", "a fatha b", "abcx acute", "x acute abc", "a space b acute", "a half mark b", "a 1dc0 b", "ab",
                                  "a b", "zhe", "a zhe", "a zhe acute"};
    for (int k = 0; k < 38; k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s);
        for (int level = 0; level < 2; level++)
            items_with(names[k], s, level, 0, 0, 1);
        items_with(names[k], s, 0, 0, 0, 0);
        SCRIPT_STRING_ANALYSIS ssa = 0;
        if (ScriptStringAnalyse(dc, s, n, 64, -1, SSA_GLYPHS | SSA_FALLBACK, 0, 0, 0, 0, 0, 0, &ssa) == S_OK) {
            int widths[32];
            printf("markitems %s %s: size %ld ScriptStringCPtoX", face_name, names[k], ScriptString_pSize(ssa)->cx);
            for (int i = 0; i < n; i++) {
                int x0 = -1, x1 = -1;
                ScriptStringCPtoX(ssa, i, FALSE, &x0);
                ScriptStringCPtoX(ssa, i, TRUE, &x1);
                printf(" %d..%d", x0, x1);
            }
            ScriptStringGetLogicalWidths(ssa, widths);
            printf(" logical widths");
            for (int i = 0; i < n; i++)
                printf(" %d", widths[i]);
            printf(" XtoCP");
            for (int x = -1; x <= ScriptString_pSize(ssa)->cx; x++) {
                int cp = -9, trailing = -9;
                ScriptStringXtoCP(ssa, x, &cp, &trailing);
                printf(" %d/%d", cp, trailing);
            }
            printf("\n");
            ScriptStringFree(&ssa);
        }
        char what[96];
        sprintf(what, "markitems %s in %s", names[k], face_name);
        shape(what, s, 0, 0, 0, 0);
    }
    /* Every script's properties, as numbered here. */
    const SCRIPT_PROPERTIES **props = 0;
    int count = 0;
    ScriptGetProperties(&props, &count);
    printf("scripts %d:", count);
    for (int i = 0; i < count; i++)
        printf(" [%d lang %d numeric %d complex %d wordbreak %d caretpos %d charset %d control %d private %d justify %d invalidglyph %d invalidlogattr %d cdm %d ambiguous %d cluster %d rejectinvalid %d]", i,
               (int)props[i]->langid, props[i]->fNumeric, props[i]->fComplex, props[i]->fNeedsWordBreaking, props[i]->fNeedsCaretInfo, props[i]->bCharSet, props[i]->fControl, props[i]->fPrivateUseArea,
               props[i]->fNeedsCharacterJustify, props[i]->fInvalidGlyph, props[i]->fInvalidLogAttr, props[i]->fCDM, props[i]->fAmbiguousCharSet, props[i]->fClusterSizeVaries, props[i]->fRejectInvalid);
    printf("\n");
}

/* GCP_JUSTIFY and SSA_FIT by every amount (#865). */
static void justify_sweep(const char *face_name) {
    static const WCHAR *texts[] = {L"ab cd", L"a b", L"ab cd ef", L"abcd", L"ab \x05e9\x05dc cd", L"\x05e9\x05dc \x05d5\x05dd"};
    static const char *names[] = {"ab cd", "a b", "ab cd ef", "abcd", "ab shin lamed cd", "shin lamed vav mem"};
    for (int k = 0; k < 6; k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s), natural = extent(s, n);
        for (int more = 1; more <= 130; more += more < 48 ? 1 : 9) {
            WCHAR glyphs[32];
            int dx[32], widths[32] = {0};
            GCP_RESULTSW res = {sizeof res, 0, 0, dx, 0, 0, glyphs, 32, 0};
            SCRIPT_STRING_ANALYSIS ssa = 0;
            DWORD placed = GetCharacterPlacementW(dc, s, n, natural + more, &res, GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT);
            printf("sweep %s %s natural %d +%d: gcp %08lx dx", face_name, names[k], natural, more, placed);
            for (UINT g = 0; g < res.nGlyphs && g < 32; g++)
                printf(" %d", dx[g]);
            if (ScriptStringAnalyse(dc, s, n, 64, -1, SSA_GLYPHS | SSA_FIT | SSA_FALLBACK, natural + more, 0, 0, 0, 0, 0, &ssa) == S_OK) {
                ScriptStringGetLogicalWidths(ssa, widths);
                printf(" SSA_FIT");
                for (int i = 0; i < n; i++)
                    printf(" %d", widths[i]);
                ScriptStringFree(&ssa);
            }
            printf("\n");
        }
    }
}

static void fourth(HFONT tahoma, HFONT dejavu, HFONT system_font, HFONT carlito) {
    justify_rules();
    struct { HFONT f; const char *name; } fonts[] = {{dejavu, "DejaVu Sans"}, {tahoma, "Tahoma"}, {system_font, "System"}, {(HFONT)GetStockObject(ANSI_VAR_FONT), "ANSI_VAR_FONT"},
                                                     {(HFONT)GetStockObject(OEM_FIXED_FONT), "OEM_FIXED_FONT"}, {font_of(L"Courier", 13, ANSI_CHARSET), "Courier"}};
    for (int f = 0; f < 6; f++) {
        SelectObject(dc, fonts[f].f);
        font_props(fonts[f].name);
        if (f < 2)
            kashida_drawn(fonts[f].name);
        if (f >= 2)
            raster_marks(fonts[f].name);
        if (f < 3) {
            numeric_override(fonts[f].name);
            justify_sweep(fonts[f].name);
        }
        if (f == 0 || f == 2)
            mark_items(fonts[f].name);
    }
    (void)carlito;
}

/* ScriptShape's clusters with SCRIPT_STATE's fGcpClusters (#812): each
   item shaped with the flag off and on, in visual and logical order, by
   ScriptShape and ScriptShapeOpenType, beside GetCharacterPlacementW's
   lpOrder for the same text. */
static void gcp_clusters(const char *face_name) {
    static const WCHAR *texts[] = {L"\x05e9\x05b0\x05dc", L"\x05e9\x05bc\x05dc", L"\x05e9\x05c1\x05bc", L"\x05e9\x05c1\x05b8\x05dc\x05d5\x05b9\x05dd", L"\x05e9\x05dc\x05d5\x05dd",
                                   L"\x0633\x0644\x0627\x0645", L"\x0644\x0627", L"\x0644\x064e\x0627", L"\x0644\x0627\x064e", L"\x0644\x0627\x0651\x064e",
                                   L"\x0633\x064e\x0644\x064e\x0627\x0645", L"\x0628\x0650\x0633\x0652\x0645\x0650", L"\x0627\x0644\x0644\x0647", L"\x0633\x0651\x064e",
                                   L"\x0644\x0627\x0644\x0627", L"\x0633\x0644\x0627\x0645 12", L"\x05e9\x05dc\x05d5\x05dd abc", L"x\x0301y", L"\x0e01\x0e34\x0e48", L"\x0915\x094d\x0937",
                                   L"\x064e", L"\x05b0", L"\x0633", L"\x05d0", L"\x0633\x0644\x0627\x0645 \x0639\x0644\x064a\x0643\x0645", L"\x05d0\x05b7\x05d1\x05bc\x05b8 \x05d2",
                                   L"\x0661\x0662", L"abc"};
    static const char *names[] = {"shin sheva lamed", "shin dagesh lamed", "shin shindot dagesh", "shalom pointed", "shalom", "salam", "lam alef", "lam fatha alef", "lam alef fatha",
                                  "lam alef shadda fatha", "salam harakat", "bismi", "allah", "seen shadda fatha", "lam alef lam alef", "salam 12", "shalom abc", "x acute y", "ko mai-ek",
                                  "ka virama ssa", "fatha", "sheva", "seen", "alef", "salam alaykum", "abba gimel", "arabic-indic 12", "abc"};
    for (int k = 0; k < 28; k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s);
        for (int level = 0; level < 2; level++) {
            SCRIPT_CONTROL control = {0};
            SCRIPT_STATE state = {0};
            SCRIPT_ITEM items[32];
            OPENTYPE_TAG tags[32] = {0};
            int count = 0;
            SCRIPT_CACHE sc = 0;
            state.uBidiLevel = level;
            state.fGcpClusters = 1;
            HRESULT hr = ScriptItemizeOpenType(s, n, 31, &control, &state, items, tags, &count);
            printf("gcpitems %s (", names[k]);
            hex(s, n);
            printf(") level %d fGcpClusters 1: hr=%08lx", level, hr);
            for (int i = 0; i < count; i++)
                printf(" [%d script %d level %d rtl %d gcpclusters %d tag %.4s]", items[i].iCharPos, items[i].a.eScript, items[i].a.s.uBidiLevel, items[i].a.fRTL, items[i].a.s.fGcpClusters, (char *)&tags[i]);
            printf("\n");
            for (int i = 0; i < count; i++) {
                int start = items[i].iCharPos, len = items[i + 1].iCharPos - start;
                for (int mode = 0; mode < 6; mode++) {
                    int ng = 0, adv[64];
                    WORD glyphs[64], clusters[64];
                    SCRIPT_VISATTR va[64];
                    SCRIPT_CHARPROP cp[64];
                    SCRIPT_GLYPHPROP gp[64];
                    GOFFSET off[64];
                    ABC abc;
                    SCRIPT_ANALYSIS a = items[i].a;
                    int ot = mode >= 4;
                    a.s.fGcpClusters = mode & 1;
                    a.fLogicalOrder = !ot && (mode & 2) != 0;
                    memset(clusters, 0xEE, sizeof clusters);
                    if (ot) {
                        hr = ScriptShapeOpenType(dc, &sc, &a, tags[i], 0, 0, 0, 0, s + start, len, 64, clusters, cp, glyphs, gp, &ng);
                        for (int g = 0; g < ng && g < 64; g++)
                            va[g] = gp[g].sva;
                    } else {
                        hr = ScriptShape(dc, &sc, s + start, len, 64, &a, glyphs, clusters, va, &ng);
                    }
                    printf("gcpshape %s %s level %d item %d (", face_name, names[k], level, i);
                    hex(s + start, len);
                    printf(") rtl %d gcp %d logical %d %s hr=%08lx glyphs", a.fRTL, a.s.fGcpClusters, a.fLogicalOrder, ot ? "ScriptShapeOpenType" : "ScriptShape", hr);
                    if (FAILED(hr)) {
                        printf("\n");
                        continue;
                    }
                    for (int g = 0; g < ng; g++)
                        printf(" %u", glyphs[g]);
                    printf(" clusterstart");
                    for (int g = 0; g < ng; g++)
                        printf(" %d", va[g].fClusterStart);
                    printf(" diacritic");
                    for (int g = 0; g < ng; g++)
                        printf(" %d", va[g].fDiacritic);
                    printf(" zerowidth");
                    for (int g = 0; g < ng; g++)
                        printf(" %d", va[g].fZeroWidth);
                    printf(" justification");
                    for (int g = 0; g < ng; g++)
                        printf(" %d", va[g].uJustification);
                    printf(" clusters");
                    for (int c = 0; c < len; c++)
                        printf(" %u", clusters[c]);
                    if (ot)
                        hr = ScriptPlaceOpenType(dc, &sc, &a, tags[i], 0, 0, 0, 0, s + start, clusters, cp, len, glyphs, gp, ng, adv, off, &abc);
                    else
                        hr = ScriptPlace(dc, &sc, glyphs, ng, va, &a, adv, off, &abc);
                    printf(" place hr=%08lx advances", hr);
                    for (int g = 0; g < ng; g++)
                        printf(" %d", adv[g]);
                    printf(" offsets");
                    for (int g = 0; g < ng; g++)
                        printf(" %ld,%ld", (long)off[g].du, (long)off[g].dv);
                    printf(" CPtoX");
                    for (int c = 0; c < len; c++) {
                        int x0 = -9, x1 = -9;
                        ScriptCPtoX(c, FALSE, len, ng, clusters, va, adv, &a, &x0);
                        ScriptCPtoX(c, TRUE, len, ng, clusters, va, adv, &a, &x1);
                        printf(" %d..%d", x0, x1);
                    }
                    printf("\n");
                }
            }
            ScriptFreeCache(&sc);
        }
        static const DWORD flags[] = {0, GCP_REORDER, GCP_GLYPHSHAPE, GCP_REORDER | GCP_GLYPHSHAPE, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, GCP_REORDER | GCP_GLYPHSHAPE | GCP_DIACRITIC,
                                      GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE | GCP_DIACRITIC, GCP_GLYPHSHAPE | GCP_LIGATE | GCP_DIACRITIC, GCP_REORDER | GCP_LIGATE | GCP_DIACRITIC};
        for (int f = 0; f < 9; f++) {
            char what[96];
            sprintf(what, "clusters %s %s", face_name, names[k]);
            gcp_wide(what, s, n, 0, flags[f]);
        }
    }
}

/* One text's items for the marks of #889: with a SCRIPT_CONTROL at
   paragraph level 0 and 1, without one, and their OpenType tags. */
static int tags_only;
static void mark_row(const char *name, const WCHAR *s, int shaped) {
    SCRIPT_CONTROL control = {0};
    SCRIPT_STATE state = {0};
    SCRIPT_ITEM items[32];
    OPENTYPE_TAG tags[32] = {0};
    int count = 0, n = lstrlenW(s);
    char what[96];
    if (tags_only) {
        /* The ninth round (#911): ScriptItemizeOpenType's items alone,
           with their levels. */
        for (int level = 0; level < 2; level++) {
            memset(tags, 0, sizeof tags);
            state.uBidiLevel = level;
            HRESULT hr = ScriptItemizeOpenType(s, n, 31, &control, &state, items, tags, &count);
            printf("tags9 %s (", name);
            hex(s, n);
            printf(") level %d: hr=%08lx", level, hr);
            for (int i = 0; i < count; i++) {
                DWORD t = tags[i];
                printf(" [%d script %d level %d rtl %d tag %c%c%c%c]", items[i].iCharPos, items[i].a.eScript, items[i].a.s.uBidiLevel, items[i].a.fRTL, t & 0xff ? (int)(t & 0xff) : '-',
                       t >> 8 & 0xff ? (int)(t >> 8 & 0xff) : '-', t >> 16 & 0xff ? (int)(t >> 16 & 0xff) : '-', t >> 24 ? (int)(t >> 24) : '-');
            }
            printf("\n");
        }
        return;
    }
    sprintf(what, "marks5 %s", name);
    for (int level = 0; level < 2; level++)
        items_with(what, s, level, 0, 0, 1);
    items_with(what, s, 0, 0, 0, 0);
    for (int level = 0; level < 2; level++) {
        state.uBidiLevel = level;
        HRESULT hr = ScriptItemizeOpenType(s, n, 31, &control, &state, items, tags, &count);
        printf("tags5 %s (", name);
        hex(s, n);
        printf(") level %d: hr=%08lx", level, hr);
        for (int i = 0; i < count; i++)
            printf(" [%d script %d tag %.4s]", items[i].iCharPos, items[i].a.eScript, (char *)&tags[i]);
        printf("\n");
    }
    if (shaped) {
        state.uBidiLevel = 0;
        sprintf(what, "marks5 %s", name);
        shape(what, s, &control, &state, 0, 0);
    }
}

/* The rest of the marks' items (#889): what a mark does with no letter
   before it at each paragraph level, the Cyrillic titlo and its
   neighbours, Arabic and Hebrew marks after letters of other scripts,
   and marks of other blocks. */
static void more_marks(void) {
    static const WCHAR *texts[] = {L" a", L" 1", L"1", L".", L"a.", L"1.", L"a 1", L"1\x0301" L"a", L"1\x0301 a", L"\x0301 \x0301", L"a \x0301", L"a \x0301" L"b", L"\x05d0\x0301",
                                   L"\x05d0 \x0301", L"\x05d0" L"1\x0301", L"\x05d0.\x0301", L"\x05d0\x0301" L"a", L"1\x0301" L"2", L"12\x0301", L".\x0301", L".\x0301" L"a", L" \x0301" L"a",
                                   L"a  \x0301", L",\x0301", L"-\x0301", L"(\x0301", L"\x0633\x0301", L"\x0633\x0301\x0633", L"1\x0301\x05d0", L"\x0301\x05d0", L" \x0301\x05d0",
                                   L"\x0301 \x05d0", L"\x0301\x0301", L"\x0301" L"1", L"a\x0301\x05d0", L"\x0436\x0483\x0436", L"a\x0436\x0483", L"\x0483", L" \x0483", L"1\x0483",
                                   L"a\x0483\x0301" L"b", L"a\x0301\x0483" L"b", L"\x0436\x0301\x0483", L"\x0436\x0483\x0301", L"\x0436\x0483 \x0436", L"\x064e", L" \x064e", L"1\x064e",
                                   L"a.\x064e", L"\x0633\x064e" L"a", L"a\x064e\x0633", L"a\x064e\x064e" L"b", L"a\x064e\x0301" L"b", L"a\x0301\x064e" L"b", L"\x0436\x064e", L"ab\x064e" L"cd",
                                   L"a \x064e" L"b", L"\x05d0\x064e", L"\x064e" L"a", L"\x0633\x064e", L"\x05b0", L"1\x05b0", L" \x05b0", L"a\x05b0", L"\x05b0" L"a", L"\x05d0\x05b0",
                                   L"\x0633\x05b0", L"ab\x05b0" L"cd", L"a\x05b0\x05b0" L"b", L"a\x05b0\x0301" L"b", L"a\x0301\x05b0" L"b"};
    static const char *names[] = {"space a", "space 1", "1", "dot", "a dot", "1 dot", "a space 1", "1 acute a", "1 acute space a", "acute space acute", "a space acute", "a space acute b",
                                  "alef acute", "alef space acute", "alef 1 acute", "alef dot acute", "alef acute a", "1 acute 2", "12 acute", "dot acute", "dot acute a", "space acute a",
                                  "a space space acute", "comma acute", "hyphen acute", "paren acute", "seen acute", "seen acute seen", "1 acute alef", "acute alef", "space acute alef",
                                  "acute space alef", "acute acute", "acute 1", "a acute alef", "zhe titlo zhe", "a zhe titlo", "titlo", "space titlo", "1 titlo", "a titlo acute b",
                                  "a acute titlo b", "zhe acute titlo", "zhe titlo acute", "zhe titlo space zhe", "fatha", "space fatha", "1 fatha", "a dot fatha", "seen fatha a",
                                  "a fatha seen", "a fatha fatha b", "a fatha acute b", "a acute fatha b", "zhe fatha", "ab fatha cd", "a space fatha b", "alef fatha", "fatha a", "seen fatha",
                                  "sheva", "1 sheva", "space sheva", "a sheva", "sheva a", "alef sheva", "seen sheva", "ab sheva cd", "a sheva sheva b", "a sheva acute b", "a acute sheva b"};
    for (int k = 0; k < 71; k++)
        mark_row(names[k], texts[k], 1);
    /* "a" + each mark + "b", and the mark after its own script's letter. */
    static const WCHAR marks[] = {0x0300, 0x0345, 0x034f, 0x036f, 0x0483, 0x0484, 0x0485, 0x0486, 0x0487, 0x0488, 0x0489, 0x0591, 0x05b0, 0x05bc, 0x05bf, 0x05c1, 0x05c7, 0x0610, 0x0615,
                                  0x064b, 0x064e, 0x0651, 0x0652, 0x0653, 0x0654, 0x065f, 0x0670, 0x06d6, 0x06dc, 0x06e4, 0x06ea, 0x0711, 0x07a6, 0x093c, 0x0e31, 0x0e47, 0x1ab0, 0x1dc0,
                                  0x1dff, 0x20d0, 0x20dd, 0x2de0, 0x302a, 0x3099, 0xa66f, 0xfe00, 0xfe20, 0xfe2f};
    for (int k = 0; k < (int)(sizeof marks / sizeof marks[0]); k++) {
        WCHAR s[8];
        char name[64];
        s[0] = 'a', s[1] = marks[k], s[2] = 'b', s[3] = 0;
        sprintf(name, "a %04x b", marks[k]);
        mark_row(name, s, 0);
        s[0] = 0x0436, s[1] = marks[k], s[2] = 0;
        sprintf(name, "zhe %04x", marks[k]);
        mark_row(name, s, 0);
        s[0] = 0x0436, s[1] = marks[k], s[2] = 0x0436, s[3] = 0;
        sprintf(name, "zhe %04x zhe", marks[k]);
        mark_row(name, s, 0);
        s[0] = '1', s[1] = marks[k], s[2] = 0;
        sprintf(name, "1 %04x", marks[k]);
        mark_row(name, s, 0);
        s[0] = marks[k], s[1] = 0;
        sprintf(name, "%04x", marks[k]);
        mark_row(name, s, 0);
    }
    if (tags_only)
        return;
    const SCRIPT_PROPERTIES **props = 0;
    int count = 0;
    ScriptGetProperties(&props, &count);
    printf("scripts5 %d:", count);
    for (int i = 0; i < count; i++)
        printf(" [%d lang %d numeric %d complex %d wordbreak %d caretpos %d charset %d control %d private %d justify %d invalidglyph %d invalidlogattr %d cdm %d ambiguous %d cluster %d rejectinvalid %d]", i,
               (int)props[i]->langid, props[i]->fNumeric, props[i]->fComplex, props[i]->fNeedsWordBreaking, props[i]->fNeedsCaretInfo, props[i]->bCharSet, props[i]->fControl, props[i]->fPrivateUseArea,
               props[i]->fNeedsCharacterJustify, props[i]->fInvalidGlyph, props[i]->fInvalidLogAttr, props[i]->fCDM, props[i]->fAmbiguousCharSet, props[i]->fClusterSizeVaries, props[i]->fRejectInvalid);
    printf("\n");
}

/* The fifth round: fGcpClusters (#812) and the rest of the marks' items
   (#889). */
static void fifth(HFONT tahoma, HFONT dejavu, HFONT system_font, HFONT liberation) {
    struct { HFONT f; const char *name; } fonts[] = {{dejavu, "DejaVu Sans"}, {tahoma, "Tahoma"}, {liberation, "Liberation Sans"}, {system_font, "System"}};
    for (int f = 0; f < 4; f++) {
        SelectObject(dc, fonts[f].f);
        font_props(fonts[f].name);
        gcp_clusters(fonts[f].name);
    }
    SelectObject(dc, dejavu);
    more_marks();
}

/* ScriptItemize with each SCRIPT_STATE flag alone (#812): the items and
   the state each one carries (the SCRIPT_STATE as its WORD). */
static void state_items(void) {
    static const WCHAR *texts[] = {L"abc", L"x\x0301y", L"\x05e9\x05dc\x05d5\x05dd abc", L"\x0633\x0644\x0627\x0645", L"12", L"a 12", L"\x05e9\x05b0\x05dc", L"a.b", L"ab cd"};
    static const char *names[] = {"abc", "x acute y", "shalom abc", "salam", "12", "a 12", "shin sheva lamed", "a dot b", "ab cd"};
    static const char *flags[] = {"none", "fOverrideDirection", "fInhibitSymSwap", "fCharShape", "fDigitSubstitute", "fInhibitLigate", "fDisplayZWG", "fArabicNumContext", "fGcpClusters"};
    for (int k = 0; k < 9; k++)
        for (int level = 0; level < 2; level++)
            for (int f = 0; f < 9; f++)
                for (int ot = 0; ot < 2; ot++) {
                    SCRIPT_CONTROL control = {0};
                    SCRIPT_STATE state = {0};
                    SCRIPT_ITEM items[32];
                    OPENTYPE_TAG tags[32] = {0};
                    int count = 0, n = lstrlenW(texts[k]);
                    state.uBidiLevel = level;
                    if (f)
                        *(WORD *)&state |= (WORD)(1 << (4 + f));
                    HRESULT hr = ot ? ScriptItemizeOpenType(texts[k], n, 31, &control, &state, items, tags, &count) : ScriptItemize(texts[k], n, 31, &control, &state, items, &count);
                    printf("stateitems %s (", names[k]);
                    hex(texts[k], n);
                    printf(") level %d %s state %04x %s: hr=%08lx", level, flags[f], *(WORD *)&state, ot ? "ScriptItemizeOpenType" : "ScriptItemize", hr);
                    for (int i = 0; i < count; i++)
                        printf(" [%d script %d rtl %d layoutrtl %d state %04x]", items[i].iCharPos, items[i].a.eScript, items[i].a.fRTL, items[i].a.fLayoutRTL, *(WORD *)&items[i].a.s);
                    printf("\n");
                }
}

/* One line of a text's items: (position script level) at paragraph level
   0 and 1 with a SCRIPT_CONTROL, and without one. */
static void compact_items(const WCHAR *s) {
    for (int mode = 0; mode < 3; mode++) {
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        SCRIPT_ITEM items[32];
        int count = 0;
        state.uBidiLevel = mode == 1;
        HRESULT hr = ScriptItemize(s, lstrlenW(s), 31, mode < 2 ? &control : 0, mode < 2 ? &state : 0, items, &count);
        printf(" %s", mode == 0 ? "level0" : mode == 1 ? "level1" : "nocontrol");
        if (hr)
            printf(" hr=%08lx", hr);
        for (int i = 0; i < count; i++)
            printf(" [%d %d %d]", items[i].iCharPos, items[i].a.eScript, items[i].a.s.uBidiLevel);
    }
}

/* Every mark of the blocks that matter to #889: its items after "a"
   (and before "b"), alone, after a space, after "1", and after zhe. */
static void mark_classes(void) {
    static const int ranges[][2] = {{0x0300, 0x036f}, {0x0483, 0x0489}, {0x0591, 0x05c7}, {0x0610, 0x061a}, {0x064b, 0x065f}, {0x0670, 0x0670}, {0x06d6, 0x06ed}, {0x08d3, 0x08ff},
                                    {0x1ab0, 0x1aff}, {0x1dc0, 0x1dff}, {0x20d0, 0x20f0}, {0x2de0, 0x2dff}, {0xa66f, 0xa67d}, {0xa69e, 0xa69f}, {0xfe00, 0xfe0f}, {0xfe20, 0xfe2f}};
    for (int r = 0; r < (int)(sizeof ranges / sizeof ranges[0]); r++)
        for (int c = ranges[r][0]; c <= ranges[r][1]; c++) {
            WCHAR s[8];
            s[0] = 'a', s[1] = (WCHAR)c, s[2] = 'b', s[3] = 0;
            printf("markclass %04x: a_b", c);
            compact_items(s);
            s[0] = (WCHAR)c, s[1] = 0;
            printf(" alone");
            compact_items(s);
            s[0] = ' ', s[1] = (WCHAR)c, s[2] = 0;
            printf(" space_");
            compact_items(s);
            s[0] = '1', s[1] = (WCHAR)c, s[2] = 0;
            printf(" 1_");
            compact_items(s);
            s[0] = 0x0436, s[1] = (WCHAR)c, s[2] = 0x0436, s[3] = 0;
            printf(" zhe_zhe");
            compact_items(s);
            printf("\n");
        }
}

/* More texts of marks (#889): bases of other scripts, and what a mark's
   item with no letter in it follows. */
static void marks_again(void) {
    static const WCHAR *texts[] = {L"\x05d0\x0301\x05d1", L"\x0e01\x0301\x0e01", L"\x0915\x0301\x0915", L"\x4e00\x0301\x4e00", L"\x3042\x0301\x3042", L"\x0561\x0301\x0561", L"\x10d0\x0301\x10d0",
                                   L"\xac00\x0301\xac00", L"\x03b1\x0301\x03b1", L"\x05d0" L"12\x0301", L"\x05d0" L"1\x064e", L"\x05d0.\x064e", L"\x0633" L"1\x0301", L"\x0633.\x0301",
                                   L"a\x05d0.\x0301", L"\x05d0" L"a.\x0301", L"\x05d0 .\x0301", L"..\x0301", L"1.\x0301", L"a1\x0301", L"a1\x0301" L"b", L"  \x0301", L"\t\x0301",
                                   L"\x00a0\x0301", L"a \x0483", L"\x05d0 \x0483", L" \x034f", L" \xfe20", L" \x064e" L"a", L"x\xfe00\x0301y", L"x\x0301\xfe00y", L"\x05d0\x034f",
                                   L".\x034f", L"\x05d0 1\x0301", L"\x05d0 a\x0301", L"\x05d0\x0301 \x05d1", L"1\x0301 \x05d0", L"\x05d0 1\x0301 \x05d1", L"\x05d0 .\x0301 \x05d1",
                                   L"a .\x0301 b", L"\x0661\x0301", L"\x05d0\x0661\x0301", L"$\x0301", L"\x05d0$\x0301", L"+\x0301", L"\x05d0+\x0301", L"\x200d\x0301", L"a\x200d\x0301" L"b",
                                   L"\x0301\x0483", L" \x0301\x0483", L"a\x0301 \x0301" L"b", L"\x05d0\x0301\x0301", L"\x0633\x0301 a", L"a\x064e", L"a \x064e", L"a\x064e \x0633",
                                   L"\x0436\x0483\x0301\x0436", L"1\x0301.", L"1.\x0301" L"2", L"1,\x0301" L"2", L"a\x0301" L"1", L"a\x0301."};
    static const char *names[] = {"alef acute bet", "ko acute ko", "ka acute ka", "han acute han", "hiragana acute hiragana", "armenian acute armenian", "georgian acute georgian",
                                  "hangul acute hangul", "alpha acute alpha", "alef 12 acute", "alef 1 fatha", "alef dot fatha", "seen 1 acute", "seen dot acute", "a alef dot acute",
                                  "alef a dot acute", "alef space dot acute", "dot dot acute", "1 dot acute", "a 1 acute", "a 1 acute b", "space space acute", "tab acute", "nbsp acute",
                                  "a space titlo", "alef space titlo", "space cgj", "space fe20", "space fatha a", "x vs1 acute y", "x acute vs1 y", "alef cgj", "dot cgj", "alef space 1 acute",
                                  "alef space a acute", "alef acute space bet", "1 acute space alef", "alef space 1 acute space bet", "alef space dot acute space bet", "a space dot acute space b",
                                  "arabic-indic 1 acute", "alef arabic-indic 1 acute", "dollar acute", "alef dollar acute", "plus acute", "alef plus acute", "zwj acute", "a zwj acute b",
                                  "acute titlo", "space acute titlo", "a acute space acute b", "alef acute acute", "seen acute space a", "a fatha", "a space fatha", "a fatha space seen",
                                  "zhe titlo acute zhe", "1 acute dot", "1 dot acute 2", "1 comma acute 2", "a acute 1", "a acute dot"};
    for (int k = 0; k < 62; k++) {
        printf("marks6 %s (", names[k]);
        hex(texts[k], lstrlenW(texts[k]));
        printf("):");
        compact_items(texts[k]);
        printf("\n");
    }
}

/* The sixth round: the state's flags in the items (#812), and the marks'
   classes and more of their items (#889). */
static void sixth(void) {
    state_items();
    mark_classes();
    marks_again();
}

/* The seventh round (#849, #833): ScriptJustify of lines that mix Arabic
 * classes with blanks and characters where no kashida is used (iMinKashida
 * 0 or more than iDx), to find which glyphs the blanks' limit averages;
 * and random lines of every kind with other counts and amounts. (Its
 * lines with fDiacritic, fZeroWidth and glyphs that start no cluster
 * never ended: ScriptJustify itself does not return for some of them,
 * see the eighth round.) */
static const int cls5[] = {0, 1, 2, 4, 7, 8, 9, 10, 11, 12, 13, 14, 15};

static int class5(void) {
    unsigned r = lcg() % 24;
    return r < 13 ? cls5[r] : r < 16 ? 7 : r < 18 ? 0 : r < 20 ? 1 : r < 22 ? 2 : 4;
}

static void seventh_rules(void) {
    lcg_state = 849;
    /* One glyph at a time twice as wide as the others. */
    for (int k = 0; k < 2000; k++) {
        int n, c[10], a[10];
        for (;;) {
            int blank = 0, character = 0, arabic = 0;
            n = 4 + lcg() % 6;
            for (int i = 0; i < n; i++) {
                c[i] = class5();
                if (i < n - 1) {
                    blank |= c[i] == 1 || c[i] == 4;
                    character |= c[i] == 2;
                }
                arabic |= c[i] >= 7;
            }
            if (blank && character && arabic)
                break;
        }
        for (int mode = 0; mode < 2; mode++)
            for (int wide = -1; wide < n; wide++) {
                for (int i = 0; i < n; i++)
                    a[i] = i == wide ? 2000 : 1000;
                sj(mode ? "v5 less" : "v5 zero", c, a, n, 60000, mode ? 60001 : 0);
            }
    }
    /* By chance. */
    for (int k = 0; k < 14000; k++) {
        static const int dxs[] = {1, 3, 7, 13, 40, 100, 250};
        int n = 2 + lcg() % 10, c[12], a[12], dx, min;
        for (int i = 0; i < n; i++) {
            c[i] = class5();
            a[i] = k % 4 == 0 ? 10 : 1 + lcg() % 30;
        }
        dx = k % 8 == 7 ? 1 + (int)(lcg() % 300) : dxs[k % 8 % 7];
        switch (k % 7) {
        case 0:
        case 1:
            min = 0;
            break;
        case 2:
        case 3:
            min = dx + 1 + (int)(lcg() % 5);
            break;
        case 4:
        case 5:
            min = 1 + (int)(lcg() % 60);
            break;
        default:
            min = -1 - (int)(lcg() % 5);
        }
        sj("r5", c, a, n, dx, min);
    }
}

/* SSA_FIT and GCP_JUSTIFY | GCP_KASHIDA of Arabic words by every amount. */
static void kashida_sweep(const char *face_name) {
    static const WCHAR *texts[] = {L"\x0633\x0644\x0627\x0645", L"\x0633\x0644\x0627\x0645 \x0639\x0644\x064a\x0643\x0645", L"\x0628\x0628\x0628", L"ab \x0628\x0628\x0628 cd",
                                   L"\x0643\x062a\x0627\x0628 \x0645\x062d\x0645\x062f \x062c\x0645\x064a\x0644", L" \x0628\x0628\x0628 ", L"\x062f\x0627\x0631 \x062f\x0648\x0631",
                                   L"\x0628\x0633\x0645 \x0627\x0644\x0644\x0647 \x0627\x0644\x0631\x062d\x0645\x0646 \x0627\x0644\x0631\x062d\x064a\x0645"};
    for (int k = 0; k < 8; k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s), natural = extent(s, n);
        for (int more = 1; more <= 120; more += more < 40 ? 1 : 16) {
            int widths[64] = {0};
            char what[200], *p = what;
            SCRIPT_STRING_ANALYSIS ssa = 0;
            p += sprintf(p, "sweep5 %s (", face_name);
            for (int i = 0; i < n; i++)
                p += sprintf(p, "%s%04x", i ? " " : "", s[i]);
            sprintf(p, ") natural %d +%d", natural, more);
            if (ScriptStringAnalyse(dc, s, n, 96, -1, SSA_GLYPHS | SSA_FIT | SSA_FALLBACK, natural + more, 0, 0, 0, 0, 0, &ssa) == S_OK) {
                ScriptStringGetLogicalWidths(ssa, widths);
                printf("%s: SSA_FIT", what);
                for (int i = 0; i < n; i++)
                    printf(" %d", widths[i]);
                clear();
                ScriptStringOut(ssa, 10, 4, 0, 0, 0, 0, FALSE);
                SHOT a = shot();
                printf(" ink %d..%d hash %08x\n", a.left, a.right, a.hash);
                ScriptStringFree(&ssa);
            }
            strcat(what, " KASHIDA");
            gcp_hash = 1;
            gcp_wide(what, s, n, natural + more, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE | GCP_JUSTIFY | GCP_KASHIDA | GCP_MAXEXTENT);
        }
    }
}

static void seventh(void) {
    seventh_rules();
}

/* The eighth round (#849, #833). ScriptJustify with fDiacritic, fZeroWidth
 * and glyphs that start no cluster, each line in a child process that is
 * ended when the call does not return (`sj6 ... HANG`); narrower lines;
 * every Arabic letter's uJustification; SSA_FIT and GCP_KASHIDA by every
 * amount; and what ScriptTextOut draws for a widened glyph. */
static unsigned mix(unsigned k, unsigned salt) {
    unsigned x = k * 2654435761u + salt * 40503u + 12345u;
    x ^= x >> 15;
    x *= 2246822519u;
    x ^= x >> 13;
    x *= 3266489917u;
    x ^= x >> 16;
    return x;
}

/* Line `k` of kind `kind` (0: any flags, 1: fDiacritic alone on one or
 * two glyphs). */
static void flagged_line(int kind, int k) {
    static const int mins[] = {1, 0, 200, 7, 1};
    int c[12], a[12], out[12], salt = kind * 1000;
    int n = kind ? 3 + mix(k, salt + 1) % 5 : 2 + mix(k, salt + 1) % 8;
    int dx = 1 + (int)(mix(k, salt + 2) % 120), min = mins[k % 5];
    SCRIPT_VISATTR va[12];
    memset(va, 0, sizeof va);
    for (int i = 0; i < n; i++) {
        unsigned flags = mix(k, salt + 10 + i), r = mix(k, salt + 30 + i) % 24;
        c[i] = (kind == 0 && k % 2 == 0) ? cls5[r % 4] : r < 13 ? cls5[r] : r < 16 ? 7 : r < 18 ? 0 : r < 20 ? 1 : r < 22 ? 2 : 4;
        a[i] = 1 + mix(k, salt + 50 + i) % 20;
        if (kind == 0) {
            if (flags % 6 == 0)
                c[i] |= 0x100;
            if ((flags >> 4) % 8 == 0)
                c[i] |= 0x200;
            if ((flags >> 8) % 5 == 0) {
                c[i] |= 0x400;
                if ((flags >> 12) % 2)
                    a[i] = 0;
            }
        }
    }
    if (kind == 1) {
        c[mix(k, salt + 3) % n] |= 0x200;
        if (k % 3 == 0)
            c[mix(k, salt + 4) % n] |= 0x200;
    }
    for (int g = 0; g < n; g++) {
        va[g].uJustification = c[g] & 15;
        va[g].fClusterStart = !(c[g] & 0x100);
        va[g].fDiacritic = (c[g] & 0x200) != 0;
        va[g].fZeroWidth = (c[g] & 0x400) != 0;
    }
    printf("sj6 %s %d c", kind ? "d" : "z", k);
    for (int g = 0; g < n; g++)
        printf(" %d", c[g]);
    printf(" a");
    for (int g = 0; g < n; g++)
        printf(" %d", a[g]);
    printf(" dx %d min %d", dx, min);
    fflush(stdout);
    HRESULT hr = ScriptJustify(va, a, n, dx, min, out);
    printf(" hr=%lx:", hr);
    for (int g = 0; g < n; g++)
        printf(" %d", out[g] - a[g]);
    printf("\n");
    fflush(stdout);
}

/* The child: lines from `first` on, the one at work written to a file. */
static void flagged_child(int kind, int first, int count, const char *state) {
    for (int k = first; k < count; k++) {
        FILE *f = fopen(state, "w");
        if (f) {
            fprintf(f, "%d\n", k);
            fclose(f);
        }
        flagged_line(kind, k);
    }
}

static void flagged(const char *self, const char *fonts, int kind, int count) {
    char state[MAX_PATH];
    int first = 0, hangs = 0;
    snprintf(state, sizeof state, "sj6-%d.state", kind);
    while (first < count && hangs < 400) {
        char command[2 * MAX_PATH + 64];
        STARTUPINFOA si = {sizeof si};
        PROCESS_INFORMATION pi;
        snprintf(command, sizeof command, "\"%s\" \"%s\" sj6child %d %d %d %s", self, fonts, kind, first, count, state);
        fflush(stdout);
        if (!CreateProcessA(0, command, 0, 0, TRUE, 0, 0, 0, &si, &pi)) {
            printf("sj6 CreateProcess failed %lu\n", GetLastError());
            return;
        }
        /* A child that makes no progress for 20 s is stuck in the call. */
        int at = -1, still = 0;
        for (;;) {
            if (WaitForSingleObject(pi.hProcess, 2000) == WAIT_OBJECT_0)
                break;
            int now = -1;
            FILE *f = fopen(state, "r");
            if (f) {
                if (fscanf(f, "%d", &now) != 1)
                    now = -1;
                fclose(f);
            }
            still = now == at ? still + 1 : 0;
            at = now;
            if (still >= 10)
                break;
        }
        if (WaitForSingleObject(pi.hProcess, 0) == WAIT_OBJECT_0) {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            break;
        }
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 5000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        printf(" HANG\n");
        fflush(stdout);
        hangs++;
        first = at + 1;
    }
    printf("sj6 %s: %d lines, %d did not return\n", kind ? "d" : "z", count, hangs);
}

/* Each Arabic letter's uJustification alone, first, in the middle and
 * last beside behs, and after lam. */
static void letters6(const char *face_name) {
    for (int c = 0x0600; c <= 0x08ff; c++) {
        if (c > 0x06ff && c < 0x0750)
            continue;
        if (c > 0x077f && c < 0x08a0)
            continue;
        WCHAR forms[5][4] = {{(WCHAR)c, 0}, {(WCHAR)c, 0x0628, 0}, {0x0628, (WCHAR)c, 0x0628, 0}, {0x0628, (WCHAR)c, 0}, {0x0644, (WCHAR)c, 0}};
        printf("letter6 %s %04x:", face_name, c);
        for (int f = 0; f < 5; f++) {
            SCRIPT_ITEM items[8];
            int count = 0, n = lstrlenW(forms[f]), ng = 0;
            WORD glyphs[16], clusters[16];
            SCRIPT_VISATTR va[16];
            SCRIPT_CACHE sc = 0;
            static const char *fn[] = {"alone", "first", "middle", "last", "after lam"};
            ScriptItemize(forms[f], n, 7, 0, 0, items, &count);
            printf(" %s", fn[f]);
            if (count != 1 || FAILED(ScriptShape(dc, &sc, forms[f], n, 16, &items[0].a, glyphs, clusters, va, &ng))) {
                printf(" (%d items)", count);
                ScriptFreeCache(&sc);
                continue;
            }
            for (int g = 0; g < ng; g++)
                printf(" %d%s%s", va[g].uJustification, va[g].fDiacritic ? "d" : "", va[g].fZeroWidth ? "z" : "");
            printf(" (clusters");
            for (int i = 0; i < n; i++)
                printf(" %u", clusters[i]);
            printf(")");
            ScriptFreeCache(&sc);
        }
        printf("\n");
    }
}

/* The items of a string: each one's glyphs' uJustification. */
static void classes6(const char *face_name) {
    static const WCHAR *texts[] = {L"\x0628\x0644\x0627", L"\x0628\x0644\x0627\x0628", L"\x0644\x0627\x0628", L"\x0628\x0644\x0644\x0647", L"\x0628\x060c\x0628", L"\x0628\x061f", L"\x0628\x061b \x0628",
                                   L"\x0628\x0661\x0662\x0628", L"\x0628!\x0628", L"\x0628-\x0628", L"\x0628.\x0628", L"\x0628\x200d", L"\x200d\x0628", L"\x0628\x200c\x0628", L"\x0628\x200d\x0628",
                                   L"\x0628\x0640\x0628", L"\x0640\x0640", L"\x0628\x064e\x0651\x0628", L"\x0633\x064e\x0633\x064e\x0633", L"\x0628  \x0628", L"\x0628\x00a0\x0628", L"(\x0628)",
                                   L"\x0628\x0628\x0628\x0628\x0628\x0628", L"\x0644\x0644\x0644", L"\x0645\x0645\x0645", L"\x0647\x0647\x0647", L"\x0639\x0639\x0639", L"\x0643\x0643\x0643",
                                   L"\x0646\x0646\x0646", L"\x064a\x064a\x064a", L"\x0628\x0631\x0628\x0631", L"\x0628\x064a\x0631\x0628\x064a\x0631", L"\x0633\x0631", L"\x0628\x0627\x0628\x0627",
                                   L"\x05e9\x05dc\x05d5\x05dd \x05e2\x05d5\x05dc\x05dd", L"\x0633 \x0633", L"\x0633\x0020", L"\x0020\x0633"};
    for (int k = 0; k < (int)(sizeof texts / sizeof texts[0]); k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s), count = 0;
        SCRIPT_ITEM items[16];
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        SCRIPT_CACHE sc = 0;
        ScriptItemize(s, n, 15, &control, &state, items, &count);
        printf("classes6 %s (", face_name);
        hex(s, n);
        printf("):");
        for (int i = 0; i < count; i++) {
            int start = items[i].iCharPos, len = items[i + 1].iCharPos - start, ng = 0;
            WORD glyphs[64], clusters[64];
            SCRIPT_VISATTR va[64];
            printf(" [%d script %d rtl %d", start, items[i].a.eScript, items[i].a.fRTL);
            if (FAILED(ScriptShape(dc, &sc, s + start, len, 64, &items[i].a, glyphs, clusters, va, &ng))) {
                printf(" failed]");
                continue;
            }
            printf(" glyphs");
            for (int g = 0; g < ng; g++)
                printf(" %u", glyphs[g]);
            printf(" classes");
            for (int g = 0; g < ng; g++)
                printf(" %d%s%s", va[g].uJustification, va[g].fDiacritic ? "d" : "", va[g].fZeroWidth ? "z" : "");
            printf(" clusters");
            for (int c = 0; c < len; c++)
                printf(" %u", clusters[c]);
            printf("]");
        }
        printf("\n");
        ScriptFreeCache(&sc);
    }
}

/* Rows of the picture, a character a pixel. */
static void rows(const char *what, int top, int bottom, int left, int right) {
    for (int y = top; y <= bottom; y++) {
        printf("%s row %2d: ", what, y);
        for (int x = left; x <= right; x++)
            putchar((bits[y * W + x] & 0xFFFFFF) == 0xFFFFFF ? '.' : '#');
        printf("\n");
    }
}

/* ScriptTextOut with piJustify: one glyph of an item `more` wider. Against
 * the same glyphs with the font's kashida glyphs put before it as
 * GetCharacterPlacementW's GCP_KASHIDA lists them (the first one
 * narrower), and against the glyph at the left and at the right of its
 * wider cell with nothing more drawn. */
static void drawn6(const char *face_name) {
    static const WCHAR *words[] = {L"\x0628\x0628\x0628", L"\x0633\x0644\x0627\x0645", L"\x0645\x062d\x0645\x062f", L"\x0628\x064e\x0628\x064e\x0628", L"abc", L"\x05e9\x05dc\x05d5\x05dd"};
    SCRIPT_CACHE fc = 0;
    SCRIPT_FONTPROPERTIES fp = {sizeof fp};
    ScriptGetFontProperties(dc, &fc, &fp);
    ScriptFreeCache(&fc);
    int kashida_width = 0;
    if (fp.wgKashida != 0xFFFF) {
        ABC abc = {0};
        GetCharABCWidthsI(dc, fp.wgKashida, 1, 0, &abc);
        kashida_width = abc.abcA + (int)abc.abcB + abc.abcC;
    }
    printf("drawn6 %s: kashida glyph %u width %d\n", face_name, fp.wgKashida, kashida_width);
    for (int k = 0; k < 6; k++) {
        const WCHAR *s = words[k];
        int n = lstrlenW(s), count = 0, ng = 0, adv[32], just[32];
        SCRIPT_ITEM items[8];
        SCRIPT_CACHE sc = 0;
        WORD glyphs[32], clusters[32];
        SCRIPT_VISATTR va[32];
        GOFFSET off[32];
        ABC abc;
        ScriptItemize(s, n, 7, 0, 0, items, &count);
        if (count != 1 || FAILED(ScriptShape(dc, &sc, s, n, 32, &items[0].a, glyphs, clusters, va, &ng)))
            continue;
        ScriptPlace(dc, &sc, glyphs, ng, va, &items[0].a, adv, off, &abc);
        for (int target = 0; target < ng; target++) {
            for (int more = 1; more <= 30; more += more < 16 ? 1 : 7) {
                for (int g = 0; g < ng; g++)
                    just[g] = adv[g] + (g == target ? more : 0);
                clear();
                ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[0].a, 0, 0, glyphs, ng, adv, just, off);
                SHOT a = shot();
                keep();
                /* The glyph at the left of its cell: the advances widened. */
                clear();
                ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[0].a, 0, 0, glyphs, ng, just, 0, off);
                SHOT left = shot();
                /* At the right: the glyph before it widened instead. */
                SHOT right = {0};
                if (target > 0) {
                    int moved[32];
                    for (int g = 0; g < ng; g++)
                        moved[g] = adv[g] + (g == target - 1 ? more : 0);
                    clear();
                    ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[0].a, 0, 0, glyphs, ng, moved, 0, off);
                    right = shot();
                }
                /* With kashida glyphs before it. */
                SHOT with = {0};
                int kashidas = 0;
                if (kashida_width > 0) {
                    WORD list[96];
                    int dx[96], offs = 0, m = 0;
                    GOFFSET goff[96];
                    kashidas = (more + kashida_width - 1) / kashida_width;
                    for (int g = 0; g < ng; g++) {
                        if (g == target)
                            for (int j = 0; j < kashidas; j++) {
                                list[m] = fp.wgKashida;
                                goff[m].du = goff[m].dv = 0;
                                dx[m++] = j == 0 ? more - (kashidas - 1) * kashida_width : kashida_width;
                            }
                        list[m] = glyphs[g];
                        goff[m] = off[g];
                        dx[m++] = adv[g];
                    }
                    (void)offs;
                    clear();
                    ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[0].a, 0, 0, list, m, dx, 0, goff);
                    with = shot();
                }
                printf("drawn6 %s (", face_name);
                hex(s, n);
                printf(") glyph %d class %d of %d +%d: ink %d..%d hash %08x; at the left %08x%s; at the right %08x%s; with %d kashidas %08x%s\n", target, va[target].uJustification, ng, more, a.left,
                       a.right, a.hash, left.hash, left.hash == a.hash ? " same" : "", right.hash, right.hash == a.hash ? " same" : "", kashidas, with.hash, with.hash == a.hash ? " same" : "");
                if (a.hash != left.hash && a.hash != right.hash && a.hash != with.hash && k < 2 && (more <= 15 || more == 30)) {
                    char what[96];
                    snprintf(what, sizeof what, "drawn6 %s word %d glyph %d +%d justified", face_name, k, target, more);
                    memcpy(bits, kept, sizeof kept);
                    rows(what, a.top, a.bottom, 0, a.right + 2);
                }
            }
        }
        ScriptFreeCache(&sc);
    }
}

static void eighth(const char *self, const char *fonts, HFONT tahoma, HFONT dejavu, HFONT segoe) {
    /* Narrower. */
    for (int k = 0; k < 1500; k++) {
        int n = 1 + mix(k, 7001) % 9, c[12], a[12];
        static const int mins[] = {1, 0, 7, 50};
        for (int i = 0; i < n; i++) {
            unsigned r = mix(k, 7100 + i) % 24;
            c[i] = r < 13 ? cls5[r] : r < 16 ? 7 : r < 18 ? 0 : r < 20 ? 1 : r < 22 ? 2 : 4;
            a[i] = 1 + mix(k, 7200 + i) % 20;
        }
        sj("n6", c, a, n, -1 - (int)(mix(k, 7002) % 60), mins[k % 4]);
    }
    struct { HFONT f; const char *name; } faces[] = {{dejavu, "DejaVu Sans"}, {tahoma, "Tahoma"}, {segoe, "Segoe UI"}};
    for (int f = 0; f < 3; f++) {
        SelectObject(dc, faces[f].f);
        font_props(faces[f].name);
        kashida_sweep(faces[f].name);
        classes6(faces[f].name);
        if (f < 2) {
            letters6(faces[f].name);
            drawn6(faces[f].name);
        }
    }
    fflush(stdout);
    flagged(self, fonts, 1, 4000);
    flagged(self, fonts, 0, 6000);
}

/* The ninth round (#913): where ScriptShape puts a dotted circle under a
   mark that has no letter. Each item of each text, ScriptShape in visual
   and in logical order, ScriptPlace's advances and offsets. */
static void circles(const char *face_name) {
    static const WCHAR *texts[] = {L"\x064e", L"\x05b0", L"\x0301", L"\x0483", L"\x0e31", L"\x093c", L"\x0651\x064e", L"\x064e\x064e", L"\x05b0\x05bc", L"\x0670", L"\x0653",
                                   L"\x064e\x0628", L"\x05b0\x05d0", L"\x0301" L"a", L" \x064e", L" \x05b0", L" \x0301", L"\x0628 \x064e", L"\x05d0 \x05b0", L"\x0628 \x064e\x0628",
                                   L"\x00a0\x064e", L"\x25cc\x064e", L"\x25cc\x05b0", L"\x0640\x064e", L"\x200d\x064e", L"\x200c\x064e", L"\x0628\x200c\x064e", L"\x0661\x064e",
                                   L"\x060c\x064e", L"\x0644\x0627\x064e\x0628", L"\x0644\x0627\x064e\x064e", L"\x0628\x064e", L"\x0628\x064e\x064e", L"\x05d0\x05b0", L"\x0e01\x0e31",
                                   L"\x0e31\x0e01", L"\x0627\x0644\x0644\x0647\x064e", L"\x0644\x0627\x0651", L"\x0644\x0644\x0627\x064e", L"\x0628\x0644\x0627\x064e", L"\x05d0\x064e",
                                   L"\x0628\x05b0", L"\x06dd", L"\x06de", L"\x0628\x0301", L"\x00a0\x05b0", L"\x200d\x05b0", L"\x05be\x05b0", L"\x05d0\x200d\x05b0", L"\x05f3\x05b0",
                                   L"\x05f0\x05b0", L"\xfb2a\x05b0", L"\x05d0\x05b0\x05bc", L"\x05d0 \x05b0\x05bc", L"\x05d0\x05be\x05b0", L"\x064e \x064e", L"\x05d0\x0301\x05b0",
                                   L"\x05c3\x05b0", L"\x05d0\x200c\x05b0", L"\x05c0\x05b0", L"\x05d0\x05c6\x05b0"};
    static const char *names[] = {"fatha", "sheva", "acute", "titlo", "mai han-akat", "nukta", "shadda fatha", "fatha fatha", "sheva dagesh", "superscript alef", "maddah",
                                  "fatha beh", "sheva alef", "acute a", "space fatha", "space sheva", "space acute", "beh space fatha", "alef space sheva", "beh space fatha beh",
                                  "nbsp fatha", "circle fatha", "circle sheva", "tatweel fatha", "zwj fatha", "zwnj fatha", "beh zwnj fatha", "arabic-indic 1 fatha",
                                  "arabic comma fatha", "lam alef fatha beh", "lam alef fatha fatha", "beh fatha", "beh fatha fatha", "alef sheva", "ko kai mai han-akat",
                                  "mai han-akat ko kai", "allah fatha", "lam alef shadda", "lam lam alef fatha", "beh lam alef fatha", "alef fatha", "beh sheva", "end of ayah",
                                  "rub el hizb", "beh acute", "nbsp sheva", "zwj sheva", "maqaf sheva", "alef zwj sheva", "geresh sheva", "double vav sheva", "shin with dot sheva",
                                  "alef sheva dagesh", "alef space sheva dagesh", "alef maqaf sheva", "fatha space fatha", "alef acute sheva", "sof pasuq sheva", "alef zwnj sheva",
                                  "paseq sheva", "alef nun hafukha sheva"};
    WORD circle[2] = {0, 0};
    GetGlyphIndicesW(dc, L"\x25cc ", 2, circle, GGI_MARK_NONEXISTING_GLYPHS);
    printf("circle9 %s: the dotted circle is glyph %u, the space %u\n", face_name, circle[0], circle[1]);
    {
        /* The scripts the font has OpenType tables for. */
        SCRIPT_CACHE sc = 0;
        OPENTYPE_TAG tags[128];
        int count = 0;
        HRESULT hr = ScriptGetFontScriptTags(dc, &sc, 0, 128, tags, &count);
        printf("scripts9 %s: hr=%08lx", face_name, hr);
        for (int i = 0; i < count && SUCCEEDED(hr); i++)
            printf(" %.4s", (char *)&tags[i]);
        printf("\n");
        ScriptFreeCache(&sc);
    }
    for (int k = 0; k < (int)(sizeof texts / sizeof texts[0]); k++) {
        const WCHAR *s = texts[k];
        int n = lstrlenW(s);
        for (int level = 0; level < 2; level++) {
            SCRIPT_CONTROL control = {0};
            SCRIPT_STATE state = {0};
            SCRIPT_ITEM items[32];
            int count = 0;
            SCRIPT_CACHE sc = 0;
            state.uBidiLevel = level;
            HRESULT hr = ScriptItemize(s, n, 31, &control, &state, items, &count);
            if (FAILED(hr)) {
                printf("circle9 %s %s level %d: ScriptItemize hr=%08lx\n", face_name, names[k], level, hr);
                continue;
            }
            for (int i = 0; i < count; i++) {
                int start = items[i].iCharPos, len = items[i + 1].iCharPos - start;
                for (int logical = 0; logical < 2; logical++) {
                    int ng = 0, adv[64];
                    WORD glyphs[64], clusters[64];
                    SCRIPT_VISATTR va[64];
                    GOFFSET off[64];
                    ABC abc;
                    SCRIPT_ANALYSIS a = items[i].a;
                    a.fLogicalOrder = logical;
                    memset(clusters, 0xEE, sizeof clusters);
                    hr = ScriptShape(dc, &sc, s + start, len, 64, &a, glyphs, clusters, va, &ng);
                    printf("circle9 %s %s level %d item %d (", face_name, names[k], level, i);
                    hex(s + start, len);
                    printf(") script %d rtl %d logical %d ScriptShape hr=%08lx glyphs", a.eScript, a.fRTL, a.fLogicalOrder, hr);
                    if (FAILED(hr)) {
                        printf("\n");
                        continue;
                    }
                    for (int g = 0; g < ng; g++)
                        printf(" %u", glyphs[g]);
                    printf(" clusterstart");
                    for (int g = 0; g < ng; g++)
                        printf(" %d", va[g].fClusterStart);
                    printf(" diacritic");
                    for (int g = 0; g < ng; g++)
                        printf(" %d", va[g].fDiacritic);
                    printf(" zerowidth");
                    for (int g = 0; g < ng; g++)
                        printf(" %d", va[g].fZeroWidth);
                    printf(" justification");
                    for (int g = 0; g < ng; g++)
                        printf(" %d", va[g].uJustification);
                    printf(" clusters");
                    for (int c = 0; c < len; c++)
                        printf(" %u", clusters[c]);
                    hr = ScriptPlace(dc, &sc, glyphs, ng, va, &a, adv, off, &abc);
                    printf(" place hr=%08lx advances", hr);
                    for (int g = 0; g < ng; g++)
                        printf(" %d", adv[g]);
                    printf(" offsets");
                    for (int g = 0; g < ng; g++)
                        printf(" %ld,%ld", (long)off[g].du, (long)off[g].dv);
                    printf("\n");
                }
            }
            ScriptFreeCache(&sc);
        }
    }
}

/* The ninth round: ScriptItemizeOpenType's items of the marks' texts
   (#911) and the dotted circle (#913). */
static void ninth(HFONT tahoma, HFONT dejavu, HFONT liberation) {
    struct { HFONT f; const char *name; } fonts[] = {{dejavu, "DejaVu Sans"}, {tahoma, "Tahoma"}, {liberation, "Liberation Sans"}};
    for (int f = 0; f < 3; f++) {
        SelectObject(dc, fonts[f].f);
        circles(fonts[f].name);
    }
    SelectObject(dc, dejavu);
    tags_only = 1;
    more_marks();
    static const WCHAR *more[] = {L"x\x0301y", L"a\x0301", L"a\x0301 b", L"ab\x0301" L"cd", L"a\x0301" L"b\x0301" L"c", L"a \x0301", L"12a\x0301", L"a.\x0301", L"a\x0436\x0301",
                                  L"\x0301" L"a", L"\x03b1\x0301\x03b2", L"\x0436\x0301\x0436", L"a\x0301\x0436", L"\x05d0\x0301\x05d1", L"\x0e01\x0301", L"\x0661\x0301",
                                  L"a\x200d\x0301" L"b", L"\x200d\x0301", L"a\xfe00" L"b", L"x\x0301\xfe00y", L"\x202b" L"a\x0301\x202c", L"a\x0301\x05d0", L"1\x0301.", L"a\x0301" L"1",
                                  L"$\x0301" L"a", L"a\x0301-b", L"\x0561\x0301\x0562", L"\x10d0\x0301\x10d1"};
    static const char *more_names[] = {"x acute y", "a acute", "a acute space b", "ab acute cd", "a acute b acute c", "a space acute", "12 a acute", "a dot acute", "a zhe acute", "acute a",
                                       "alpha acute beta", "zhe acute zhe", "a acute zhe", "alef acute bet", "ko kai acute", "arabic-indic 1 acute", "a zwj acute b", "zwj acute",
                                       "a vs1 b", "x acute vs1 y", "RLE a acute PDF", "a acute alef", "1 acute dot", "a acute 1", "dollar acute a", "a acute hyphen b", "ayb acute ben",
                                       "an acute ban"};
    for (int k = 0; k < (int)(sizeof more / sizeof more[0]); k++)
        mark_row(more_names[k], more[k], 0);
    /* Joiners before marks (#912), by ScriptItemize and by
       ScriptItemizeOpenType. */
    static const WCHAR *joiners[] = {L"a\x200c\x0301" L"b", L"ab\x200d\x0301" L"c", L"a\x200d\x0301", L"1\x200d\x0301", L".\x200d\x0301", L"\x0436\x200d\x0301\x0436",
                                     L"a\x0301\x200d\x0301" L"b", L"a\x200d\x200d\x0301" L"b", L"\x200d\x0301" L"a", L"a\x200d\x064e" L"b", L"\x05d0\x200d\x0301",
                                     L"a\x200b\x0301" L"b", L" \x200d\x0301", L"a\x200d" L"b", L"\x200d" L"a", L"\x200d", L"a\x200d\x0483", L"\x200d\x064e", L"\x200d\x05b0",
                                     L"a \x200d\x0301", L"\x200c\x0301", L"\x200d\x0301\x0301", L"\x200d\x200d\x0301", L"a\x200d", L"\x0633\x200d\x0301", L"a\x200d\x0301 b",
                                     L"a b\x200d\x0301", L"\x200d\x0301\x200d\x0301"};
    static const char *joiner_names[] = {"a zwnj acute b", "ab zwj acute c", "a zwj acute", "1 zwj acute", "dot zwj acute", "zhe zwj acute zhe", "a acute zwj acute b", "a zwj zwj acute b",
                                         "zwj acute a", "a zwj fatha b", "alef zwj acute", "a zwsp acute b", "space zwj acute", "a zwj b", "zwj a", "zwj", "a zwj titlo", "zwj fatha",
                                         "zwj sheva", "a space zwj acute", "zwnj acute", "zwj acute acute", "zwj zwj acute", "a zwj", "seen zwj acute", "a zwj acute space b",
                                         "a space b zwj acute", "zwj acute zwj acute"};
    for (int k = 0; k < (int)(sizeof joiners / sizeof joiners[0]); k++) {
        mark_row(joiner_names[k], joiners[k], 0);
        printf("marks9 %s (", joiner_names[k]);
        hex(joiners[k], lstrlenW(joiners[k]));
        printf("):");
        compact_items(joiners[k]);
        printf("\n");
    }
    tags_only = 0;
}

/* The round `justify60` (#929, #930, #931). The uJustification ScriptShape
 * gives zero-width characters in Latin, Hebrew and other items; lines of
 * ScriptJustify with a blank or a character that is a diacritic before a
 * KASHIDA, SEEN or SEEN_M glyph (each in a child process, see `flagged`);
 * and where ScriptTextOut with piJustify puts three kashidas or more.
 * `narrow60`: narrower lines with fDiacritic and fZeroWidth. */
static void line60(int k) {
    static const int mins[] = {0, 200, 7, 1, 0, 200};
    static const int own[] = {8, 14, 15}, taker[] = {1, 2, 4, 2, 4, 1, 0, 7};
    int c[12], a[12], out[12], salt = 60000;
    int n = 3 + mix(k, salt + 1) % 6, at = 1 + mix(k, salt + 5) % (n - 1);
    int dx = 1 + (int)(mix(k, salt + 2) % 120), min = mins[k % 6];
    SCRIPT_VISATTR va[12];
    memset(va, 0, sizeof va);
    for (int i = 0; i < 9; i++) {
        unsigned r = mix(k, salt + 30 + i) % 24;
        c[i] = r < 13 ? cls5[r] : r < 16 ? 7 : r < 18 ? 0 : r < 20 ? 1 : r < 22 ? 2 : 4;
        a[i] = 1 + mix(k, salt + 50 + i) % 20;
        if (mix(k, salt + 70 + i) % 9 == 0)
            c[i] |= 0x400;
    }
    if (k < 2400) {
        c[at] = own[mix(k, salt + 6) % 3];
        c[at - 1] = taker[mix(k, salt + 7) % 8] | 0x200;
        if (at > 1 && mix(k, salt + 8) % 3 == 0)
            c[at - 2] |= 0x200;
    } else {
        /* From line 2400 on (`narrow60`): narrower, any flags. */
        n = 1 + mix(k, salt + 1) % 8;
        dx = -1 - (int)(mix(k, salt + 2) % 60);
        for (int i = 0; i < n; i++) {
            unsigned flags = mix(k, salt + 90 + i);
            if (flags % 6 == 0)
                c[i] |= 0x200;
            if ((flags >> 4) % 3 == 0)
                c[i] |= 0x400;
            if ((flags >> 8) % 4 == 0)
                a[i] = 0;
        }
    }
    for (int g = 0; g < n; g++) {
        va[g].uJustification = c[g] & 15;
        va[g].fClusterStart = 1;
        va[g].fDiacritic = (c[g] & 0x200) != 0;
        va[g].fZeroWidth = (c[g] & 0x400) != 0;
    }
    printf("sj60 %d c", k);
    for (int g = 0; g < n; g++)
        printf(" %d", c[g]);
    printf(" a");
    for (int g = 0; g < n; g++)
        printf(" %d", a[g]);
    printf(" dx %d min %d", dx, min);
    fflush(stdout);
    HRESULT hr = ScriptJustify(va, a, n, dx, min, out);
    printf(" hr=%lx:", hr);
    for (int g = 0; g < n; g++)
        printf(" %d", out[g] - a[g]);
    printf("\n");
    fflush(stdout);
}

static void child60(int first, int count, const char *state) {
    for (int k = first; k < count; k++) {
        FILE *f = fopen(state, "w");
        if (f) {
            fprintf(f, "%d\n", k);
            fclose(f);
        }
        line60(k);
    }
}

/* As `flagged`, a stuck child ended after a second without progress (one
 * that has not started its first line yet is given twenty). */
static void flagged60(const char *self, const char *fonts, int first, int count) {
    const char *state = "sj60.state";
    int hangs = 0;
    DeleteFileA(state);
    while (first < count && hangs < 700) {
        char command[2 * MAX_PATH + 64];
        STARTUPINFOA si = {sizeof si};
        PROCESS_INFORMATION pi;
        snprintf(command, sizeof command, "\"%s\" \"%s\" sj60child %d %d %s", self, fonts, first, count, state);
        fflush(stdout);
        if (!CreateProcessA(0, command, 0, 0, TRUE, 0, 0, 0, &si, &pi)) {
            printf("sj60 CreateProcess failed %lu\n", GetLastError());
            return;
        }
        int at = -1, still = 0, waited = 0, done = 0;
        for (;;) {
            if (WaitForSingleObject(pi.hProcess, 250) == WAIT_OBJECT_0) {
                done = 1;
                break;
            }
            int now = -1;
            FILE *f = fopen(state, "r");
            if (f) {
                if (fscanf(f, "%d", &now) != 1)
                    now = -1;
                fclose(f);
            }
            if (now < first) {
                if (++waited >= 80)
                    break;
                continue;
            }
            still = now == at ? still + 1 : 0;
            at = now;
            if (still >= 4)
                break;
        }
        if (done) {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            break;
        }
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 5000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        if (at < first) {
            printf("sj60 child did not start\n");
            return;
        }
        printf(" HANG\n");
        fflush(stdout);
        hangs++;
        first = at + 1;
    }
    printf("sj60: lines to %d, %d did not return\n", count, hangs);
}

/* Each item's glyphs with their uJustification, fDiacritic (d) and
 * fZeroWidth (z), at paragraph level 0 and 1. */
static void zero60(const char *face_name) {
    static const WCHAR *texts[] = {
        L"a\x200d" L"b", L"a\x200c" L"b", L"a\x200b" L"b", L"a\x200e" L"b", L"a\x200f" L"b", L"\x200d" L"a", L"a\x200d", L"\x200d", L"\x200c", L"\x200b", L"\x200e", L"\x200f",
        L"a\x00ad" L"b", L"a\x2060" L"b", L"a\xfeff" L"b", L"a\x034f" L"b", L"a\x061c" L"b", L"a\x180e" L"b", L"a\xfe0f" L"b", L"a\x202a" L"b\x202c" L"c", L"a\x2066" L"b\x2069" L"c",
        L"a\x202e" L"b\x202c", L"a\x206a" L"b", L"a\x206f" L"b", L"a\tb", L"a\x0001" L"b", L"a\x001f" L"b", L"a\x007f" L"b", L"a\x0085" L"b", L"a\x2028" L"b", L"a\x2029" L"b",
        L"a \x200d b", L"a\x200d \x200d" L"b", L"a\x0301" L"b", L"\x0301", L" \x0301", L"a\x200d\x0301" L"b", L"a\x00a0" L"b", L"a\x2003" L"b", L"a\x3000" L"b", L"a\x2009" L"b",
        L"\x05d0\x200d\x05d1", L"\x05d0\x200c\x05d1", L"\x05d0\x200b\x05d1", L"\x05d0\x200e\x05d1", L"\x05d0\x200f\x05d1", L"\x200f\x05d0", L"\x05d0\x200f", L"\x05d0\x200d",
        L"\x05d0\x05b8\x05d1", L"\x05d0\x00ad\x05d1", L"\x05d0\x034f\x05d1", L"\x05d0\x2060\x05d1", L"\x05d0\x202a\x05d1\x202c", L"\x05d0\t\x05d1", L"\x05d0 \x05d1", L"\x05d0\x00a0\x05d1",
        L"\x0628\x200b\x0628", L"\x0628\x200e\x0628", L"\x0628\x200f\x0628", L"\x0628\x061c\x0628", L"\x0628\x00ad\x0628", L"\x0628\x034f\x0628", L"\x0628\x2060\x0628", L"\x0628\t\x0628",
        L"\x0431\x200d\x0432", L"\x0431\x200c\x0432", L"\x03b1\x200d\x03b2", L"\x0e01\x200d\x0e02", L"\x0e01\x200b\x0e02", L"\x0e01\x0e31\x0e02", L"1\x200d" L"2", L"1\x200e" L"2", L".\x200d.",
        L"\x4e00\x200d\x4e01", L"\x0915\x200d\x0916", L"\x0915\x094d\x200d\x0916", L"\x0915\x094d\x200c\x0916"};
    for (int level = 0; level < 2; level++)
        for (int k = 0; k < (int)(sizeof texts / sizeof texts[0]); k++) {
            const WCHAR *s = texts[k];
            int n = lstrlenW(s), count = 0;
            SCRIPT_ITEM items[16];
            SCRIPT_CONTROL control = {0};
            SCRIPT_STATE state = {0};
            SCRIPT_CACHE sc = 0;
            state.uBidiLevel = level;
            ScriptItemize(s, n, 15, &control, &state, items, &count);
            printf("zero60 %s level %d (", face_name, level);
            hex(s, n);
            printf("):");
            for (int i = 0; i < count; i++) {
                int start = items[i].iCharPos, len = items[i + 1].iCharPos - start, ng = 0, adv[64];
                WORD glyphs[64], clusters[64];
                SCRIPT_VISATTR va[64];
                GOFFSET off[64];
                ABC abc;
                HRESULT hr;
                printf(" [%d script %d rtl %d", start, items[i].a.eScript, items[i].a.fRTL);
                if (FAILED(hr = ScriptShape(dc, &sc, s + start, len, 64, &items[i].a, glyphs, clusters, va, &ng))) {
                    printf(" failed %08lx]", hr);
                    continue;
                }
                ScriptPlace(dc, &sc, glyphs, ng, va, &items[i].a, adv, off, &abc);
                printf(" glyphs");
                for (int g = 0; g < ng; g++)
                    printf(" %u", glyphs[g]);
                printf(" classes");
                for (int g = 0; g < ng; g++)
                    printf(" %d%s%s%s", va[g].uJustification, va[g].fDiacritic ? "d" : "", va[g].fZeroWidth ? "z" : "", va[g].fClusterStart ? "" : "n");
                printf(" adv");
                for (int g = 0; g < ng; g++)
                    printf(" %d", adv[g]);
                printf(" clusters");
                for (int c = 0; c < len; c++)
                    printf(" %u", clusters[c]);
                printf("]");
            }
            printf("\n");
            ScriptFreeCache(&sc);
        }
}

/* Rows of the picture, a hexadecimal digit of darkness a pixel. */
static void dark_rows(const char *what, int top, int bottom, int left, int right) {
    for (int y = top; y <= bottom; y++) {
        printf("%s row %2d: ", what, y);
        for (int x = left; x <= right; x++) {
            int g = (bits[y * W + x] >> 8) & 0xFF;
            putchar(g == 0xFF ? '.' : "0123456789abcdef"[(255 - g) >> 4]);
        }
        printf("\n");
    }
}

/* ScriptTextOut with piJustify, one glyph `more` wider, against the same
 * glyphs with kashida glyphs before it in each of several layouts. */
static void drawn60(const char *face_name) {
    static const WCHAR *words[] = {L"\x0628\x0628\x0628", L"\x0633\x0644\x0627\x0645", L"\x0628 \x0628\x0628", L"\x0628\x0640\x0628"};
    SCRIPT_CACHE fc = 0;
    SCRIPT_FONTPROPERTIES fp = {sizeof fp};
    ScriptGetFontProperties(dc, &fc, &fp);
    ScriptFreeCache(&fc);
    int kw = 0;
    ABC kabc = {0};
    if (fp.wgKashida != 0xFFFF) {
        GetCharABCWidthsI(dc, fp.wgKashida, 1, 0, &kabc);
        kw = kabc.abcA + (int)kabc.abcB + kabc.abcC;
    }
    printf("drawn60 %s: kashida glyph %u width %d abc %d %u %d\n", face_name, fp.wgKashida, kw, kabc.abcA, kabc.abcB, kabc.abcC);
    if (kw <= 0)
        return;
    for (int k = 0; k < 4; k++) {
        const WCHAR *s = words[k];
        int n = lstrlenW(s), count = 0, ng = 0, adv[32], just[32];
        SCRIPT_ITEM items[8];
        SCRIPT_CACHE sc = 0;
        WORD glyphs[32], clusters[32];
        SCRIPT_VISATTR va[32];
        GOFFSET off[32];
        ABC abc;
        ScriptItemize(s, n, 7, 0, 0, items, &count);
        if (count != 1 || FAILED(ScriptShape(dc, &sc, s, n, 32, &items[0].a, glyphs, clusters, va, &ng))) {
            printf("drawn60 %s word %d: %d items\n", face_name, k, count);
            continue;
        }
        ScriptPlace(dc, &sc, glyphs, ng, va, &items[0].a, adv, off, &abc);
        printf("drawn60 %s word %d (", face_name, k);
        hex(s, n);
        printf("): glyphs");
        for (int g = 0; g < ng; g++)
            printf(" %u/%d/%d", glyphs[g], va[g].uJustification, adv[g]);
        printf("\n");
        for (int target = 0; target < ng; target++) {
            for (int more = k ? 13 : 1; more <= (k ? 31 : 64); more += (k && more < 15) ? 2 : 1) {
                for (int g = 0; g < ng; g++)
                    just[g] = adv[g] + (g == target ? more : 0);
                clear();
                ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[0].a, 0, 0, glyphs, ng, adv, just, off);
                SHOT a = shot();
                keep();
                clear();
                ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[0].a, 0, 0, glyphs, ng, just, 0, off);
                SHOT left = shot();
                printf("drawn60 %s word %d glyph %d class %d +%d: ink %d..%d hash %08x;%s", face_name, k, target, va[target].uJustification, more, a.left, a.right, a.hash,
                       left.hash == a.hash ? " the wider cell;" : "");
                /* Layouts: `c` kashidas, the one at `odd` taking what is
                 * left (or less), or all of them sharing evenly (odd = c:
                 * the first ones one more; c + 1: the last ones). */
                int found = 0, first_c = (more + kw - 1) / kw;
                for (int c = first_c > 1 ? first_c - 1 : 1; c <= first_c + 1 && left.hash != a.hash; c++)
                    for (int odd = 0; odd <= c + 1; odd++) {
                        WORD list[96];
                        int dx[96], m = 0, bad = 0;
                        GOFFSET goff[96];
                        if (c + ng > 90)
                            continue;
                        for (int g = 0; g < ng; g++) {
                            if (g == target)
                                for (int j = 0; j < c; j++) {
                                    int w = odd < c ? (j == odd ? more - (c - 1) * kw : kw) : more / c + (odd == c ? j < more % c : j >= c - more % c);
                                    if (w < 0)
                                        bad = 1;
                                    list[m] = fp.wgKashida;
                                    goff[m].du = goff[m].dv = 0;
                                    dx[m++] = w;
                                }
                            list[m] = glyphs[g];
                            goff[m] = off[g];
                            dx[m++] = adv[g];
                        }
                        if (bad)
                            continue;
                        clear();
                        ScriptTextOut(dc, &sc, 10, 4, 0, 0, &items[0].a, 0, 0, list, m, dx, 0, goff);
                        SHOT with = shot();
                        if (with.hash == a.hash) {
                            printf(" %d kashidas", c);
                            if (odd < c)
                                printf(" the odd one %d (%d wide)", odd, more - (c - 1) * kw);
                            else
                                printf(" even %s", odd == c ? "first more" : "last more");
                            printf(";");
                            found = 1;
                        } else if (c == first_c && odd == 0 && (more == 15 || more == 16 || more == 23 || more == 30) && k == 0 && target == 1) {
                            char what[96];
                            printf(" (first narrower: ");
                            print_changed();
                            printf(")");
                            snprintf(what, sizeof what, "\ndrawn60 %s +%d first narrower", face_name, more);
                            dark_rows(what, a.top, a.bottom, 0, a.right + 2);
                        }
                    }
                printf("%s\n", found || left.hash == a.hash ? "" : " NONE");
                if (!found && left.hash != a.hash && k == 0 && target == 1 && more <= 31) {
                    char what[96];
                    snprintf(what, sizeof what, "drawn60 %s +%d justified", face_name, more);
                    memcpy(bits, kept, sizeof kept);
                    dark_rows(what, a.top, a.bottom, 0, a.right + 2);
                }
            }
        }
        ScriptFreeCache(&sc);
    }
}

/* Fonts with Arabic letters and no kashida glyph: SSA_FIT and GCP_KASHIDA. */
static void no_kashida60(void) {
    static const WCHAR *faces[] = {L"Arial", L"Times New Roman", L"Courier New", L"Microsoft Sans Serif", L"Segoe UI", L"Calibri", L"Cambria", L"Consolas", L"Verdana", L"Georgia",
                                   L"Trebuchet MS", L"Sylfaen", L"Lucida Sans Unicode", L"Lucida Console", L"Arial Unicode MS", L"Nirmala UI", L"Ebrima", L"Gadugi", L"Leelawadee UI",
                                   L"Malgun Gothic", L"Microsoft YaHei", L"Yu Gothic", L"MS Gothic", L"SimSun", L"Segoe UI Historic", L"Segoe UI Symbol", L"Arabic Typesetting",
                                   L"Simplified Arabic", L"Traditional Arabic", L"Andalus", L"Aldhabi", L"Sakkal Majalla", L"Urdu Typesetting", L"Microsoft Uighur", L"Courier", L"MS Sans Serif",
                                   L"System", L"Fixedsys", L"Terminal", L"Liberation Sans", L"Caladea", L"Carlito"};
    int swept = 0;
    for (int f = 0; f < (int)(sizeof faces / sizeof faces[0]); f++) {
        HFONT font = font_of(faces[f], 24, DEFAULT_CHARSET);
        HGDIOBJ old = SelectObject(dc, font);
        WCHAR face[64] = {0};
        WORD beh = 0xFFFF;
        SCRIPT_CACHE sc = 0;
        SCRIPT_FONTPROPERTIES fp = {sizeof fp};
        char name[80];
        GetTextFaceW(dc, 64, face);
        GetGlyphIndicesW(dc, L"\x0628", 1, &beh, GGI_MARK_NONEXISTING_GLYPHS);
        ScriptGetFontProperties(dc, &sc, &fp);
        ScriptFreeCache(&sc);
        snprintf(name, sizeof name, "%ls", faces[f]);
        printf("nokashida60 %s: face \"%ls\" beh %u kashida %u\n", name, face, beh, fp.wgKashida);
        if (!lstrcmpiW(face, faces[f]) && beh != 0xFFFF && fp.wgKashida == 0xFFFF && swept < 2) {
            swept++;
            kashida_sweep(name);
        }
        SelectObject(dc, old);
        DeleteObject(font);
    }
}

static void justify60(const char *self, const char *fonts, HFONT tahoma, HFONT dejavu, HFONT segoe) {
    struct { HFONT f; const char *name; } faces[] = {{dejavu, "DejaVu Sans"}, {tahoma, "Tahoma"}, {segoe, "Segoe UI"}};
    for (int f = 0; f < 3; f++) {
        SelectObject(dc, faces[f].f);
        zero60(faces[f].name);
        if (f < 2)
            drawn60(faces[f].name);
    }
    no_kashida60();
    fflush(stdout);
    flagged60(self, fonts, 0, 2400);
}

/* ── bidi60 (#920, #914): ScriptItemize's levels through embeddings past
   the depth limit and bracket pairs (the texts of textanalyzer.cpp's
   bidi834 part, as patterns), and numbers with fDigitSubstitute or
   fOverrideDirection by language. ── */

/* A pattern's text: H a Hebrew letter, A an Arabic one, N an
   Arabic-Indic digit, M a combining acute, E RLE, e LRE, O RLO, o LRO,
   P PDF, I RLI, L LRI, F FSI, i PDI, J U+2329, j U+232A, K U+3008,
   k U+3009; the rest as written. */
static int decode60(const char *pattern, WCHAR *out) {
    int n = 0;
    for (const char *p = pattern; *p; p++) {
        WCHAR c;
        switch (*p) {
        case 'H': c = 0x05D0; break;
        case 'A': c = 0x0627; break;
        case 'N': c = 0x0661; break;
        case 'M': c = 0x0301; break;
        case 'E': c = 0x202B; break;
        case 'e': c = 0x202A; break;
        case 'O': c = 0x202E; break;
        case 'o': c = 0x202D; break;
        case 'P': c = 0x202C; break;
        case 'I': c = 0x2067; break;
        case 'L': c = 0x2066; break;
        case 'F': c = 0x2068; break;
        case 'i': c = 0x2069; break;
        case 'J': c = 0x2329; break;
        case 'j': c = 0x232A; break;
        case 'K': c = 0x3008; break;
        case 'k': c = 0x3009; break;
        default: c = (WCHAR)*p; break;
        }
        out[n++] = c;
    }
    return n;
}

static int standards60 = 2;
static void pattern60(const char *pattern) {
    static WCHAR text[4096];
    static SCRIPT_ITEM items[4100];
    int n = decode60(pattern, text);
    for (int level = 0; level < 2; level++)
        for (int standard = 0; standard < standards60; standard++) {
            SCRIPT_CONTROL control = {0};
            SCRIPT_STATE state = {0};
            int count = 0;
            control.fUseStandardBidi = standard;
            state.uBidiLevel = level;
            HRESULT hr = ScriptItemize(text, n, 4096, &control, &state, items, &count);
            printf("bidi60 level %d standard %d <%s>: hr=%08lx", level, standard, pattern, hr);
            for (int i = 0; i < count; i++)
                printf(" [%d script %d level %d rtl %d layoutrtl %d override %d]", items[i].iCharPos, items[i].a.eScript, items[i].a.s.uBidiLevel, items[i].a.fRTL, items[i].a.fLayoutRTL,
                       items[i].a.s.fOverrideDirection);
            printf("\n");
        }
}

static char *repeat60(char *at, const char *what, int times) {
    for (int i = 0; i < times; i++)
        for (const char *p = what; *p; p++)
            *at++ = *p;
    *at = 0;
    return at;
}

static void state60(void) {
    static const WCHAR *texts[] = {L"12", L"a 12", L"12 a", L"12.5", L"12$", L"$12", L"abc 123 def", L"12 34", L"\x05d0 12", L"12 \x05d0", L"a 12 \x05d0", L"\x05d0 a 12", L"a \x05d0 12",
                                   L"\x0627 12", L"12 \x0627", L"a! 12", L"a 12 b", L"1", L"a1", L"a 12.5 b", L"12, 34", L"a (12) b", L"\x0660\x0661 12", L"a \x0661\x0662", L"a", L"a b",
                                   L"a 12 \x0e01", L"\x0e01 12"};
    static const int langs[] = {0, LANG_ENGLISH, LANG_ARABIC, LANG_THAI, LANG_HEBREW};
    static const WORD states[] = {0x100, 0x101, 0x120, 0x121, 0x020, 0x021, 0x000, 0x001};
    for (int k = 0; k < (int)(sizeof texts / sizeof *texts); k++)
        for (int s = 0; s < 8; s++)
            for (int l = 0; l < 5; l++)
                for (int context = 0; context < 2; context++) {
                    SCRIPT_CONTROL control = {0};
                    SCRIPT_STATE state = {0};
                    SCRIPT_ITEM items[64];
                    int count = 0, n = lstrlenW(texts[k]);
                    if ((l || context) && !(states[s] & 0x100))
                        continue;
                    control.uDefaultLanguage = langs[l];
                    control.fContextDigits = context;
                    *(WORD *)&state = states[s];
                    HRESULT hr = ScriptItemize(texts[k], n, 63, &control, &state, items, &count);
                    printf("state60 (");
                    hex(texts[k], n);
                    printf(") lang %d context %d state %04x: hr=%08lx", langs[l], context, states[s], hr);
                    for (int i = 0; i < count; i++)
                        printf(" [%d script %d rtl %d layoutrtl %d state %04x]", items[i].iCharPos, items[i].a.eScript, items[i].a.fRTL, items[i].a.fLayoutRTL, *(WORD *)&items[i].a.s);
                    printf("\n");
                }
}

static void bidi60(void) {
    static const char *cases[] = {
        /* LRO itself. */
        "aoHHPb", "oHHP", "HoaHPH", "oH 1P",
        /* LRI, RLI and FSI. */
        "a LHHi b", "a IHHi b", "a FHHi b", "a FbHi c", "H Lai H", "H Iai H", "H Fai H", "Labi", "Fabi", "FHHi", "IHHi", "LHHi", "aLHib", "aIHib", "HLaiH", "HI1ia", "aI1iH",
        /* Unmatched isolates. */
        "aib", "aiH", "aIb", "HLH", "aIH", "aI",
        /* A PDF with nothing to close. */
        "Pab", "aPH", "HPa", "aPPb", "aEbPPc", "aEbPPH", "aeHPPEbPc",
        /* Nested embeddings and overrides. */
        "EeaPPb", "aEbecPdPe", "aEHeHPHPH", "EaoHbPcP", "eOabcPHP", "OaebPcPd", "oHEHaPHPH", "OaObPcPd", "OaobPcPd", "EEEaPbPcPd", "eeaPbPc",
        /* Overrides and embeddings across isolates. */
        "OaIbicPd", "IOabicd", "EaIbPcid", "aLEbicPd",
        /* Brackets under an override, across and round an embedding. */
        "O(a)P", "a O(b H)P H", "oH (H)P", "H o(a)P H", "a (Ob H)P H", "a E(b H)P H", "a (Eb HP) H",
        /* U+2329/U+232A against U+3008/U+3009. */
        "a Jb Hj H", "a Kb Hk H", "a Jb Hk H", "a Kb Hj H", "a (b H] H", "a [b H) H", "a ([b H)] H", "a [(b H]) H",
        "HJHja", "HKHka", "HJHka", "HKHja", "aJHjH", "aJHkH", "aKHjH",
        /* A bracket followed by a combining mark. */
        "H (H)Ma", "a (b)MH", "H (MH)a", "a (b H)M H", "H (H)a", "a (b)H", "HM!a", "a!MH", "H!MH",
        /* Neutrals and brackets beside an embedding. */
        "a (EbP) c", "a (EHP) c", "a (EP) c", "a (EP) H", "a (eHP) c", "a (ebP) H", "a (Eb HP] H", "a (Eb HP", "a !Eb HP! H", "a !EbP! c", "a EbP c", "a ! EbP ! c", "a !!EbP!! c",
        "a ( Eb HP ) H", "a (EbPc) H", "a (cEbP) H", "H (ea HP) a", "H !eaP! H", "a !ObP! c", "a !ebP! c", "H!eHP!H", "a1EbP1c", "H1ebP1H", "a!EP!c", "a!EP!H", "a!EEbPP!c", "a!EebPP!c",
        "a!E!b!P!c", "a!E!H!P!c", "a!e!H!P!c", "!EbP!", "!eHP!", "a!P!H", "a!Ibi!c", "a (Ib Hi) H",
        /* N0 with nothing of the embedding's direction inside. */
        "a (H) b", "a (H) H", "H (a) H", "H (a) b", "a (1) H", "H (1) a", "(H) a", "(a) H", "a (!) H",
        /* Pairs across embeddings, nested and crossing pairs. */
        "aE(PbE)Pc", "aE(PHE)Pc", "He(Pbe)PH", "He(PHe)PH", "aE(P)c", "a(E)Pc", "aE(bPc)d", "a(bEc)Pd", "HE(aP)H", "H(aE)PH",
        "a(H[b)H]c", "H(a[H)a]H", "a(H)[H]b", "a(H)(b)H", "H(a)(H)a", "a(H))H", "a((H)H", "a)H(b", "H)a(H", "a(H]H", "a[H)H",
        "a (H) H", "a ( H ) H", "a( H )H", "H (1) a", "H ( 1 ) a", "H(N)a", "H (N) a", "a(1)H", "a(N)H", "1(H)1", "1(a)1", "N(a)N", "N(H)a",
        "a(HM)H", "a(H)MH", "a(MH)H", "H(a)Mb", "(H)", "(a)", "(1)", "()", "(H", "H)", "a(H", "H)a", "a(H)", "(H)a",
        /* Other pairs of BidiBrackets.txt, and brackets that are none. */
        "a{b H} H", "H{a}H", "a<b H> H", "H<a>H",
    };
    static char pattern[4096];
    static const int rle_counts[] = {1, 2, 3, 5, 8, 12, 13, 14, 15, 16, 17, 18, 28, 29, 30, 31, 32, 33, 59, 60, 61, 62, 63, 64, 65, 70, 124, 125, 126, 127};
    static const int alt_counts[] = {2, 3, 4, 13, 14, 15, 16, 17, 18, 29, 30, 31, 32, 33, 58, 59, 60, 61, 62, 63, 64, 121, 122, 123, 124, 125, 126, 127, 128, 130};
    static const int lre_counts[] = {1, 2, 7, 8, 14, 15, 16, 30, 31, 32, 60, 61, 62, 63};
    static const int over_counts[] = {13, 14, 15, 16, 29, 30, 31, 32, 61, 62, 63, 64};
    static const int nest_counts[] = {1, 2, 3, 7, 8, 9, 15, 16, 17, 31, 32, 33, 62, 63, 64, 65, 100, 126, 127, 128, 129, 255, 256, 257, 600};
    static const char *const outside[] = {"", "a", "H", "1"};
    static const char *const inside[] = {"", "a", "H", "1", "!", "aH", "Ha", "a1", "1a", "H1", "1H", "N", "a!H", "H!a"};
    static const char *const plain[] = {"", "a", "H", "1", "N"};
    static const char *const embedded[] = {"EaP", "EHP", "eaP", "eHP", "EP", "eP", "OaP", "oHP", "cEaP", "EaPc", "HeaP", "eaPH", "cEHP", "HeHP", "IaHi", "E1P", "e1P"};
    static const char *const ah[] = {"a", "H"};
    static const char *const eah[] = {"", "a", "H"};
    state60();
    for (int k = 0; k < (int)(sizeof cases / sizeof *cases); k++)
        pattern60(cases[k]);
    /* Codes past the depth limit: N RLE, N alternating RLE and LRE, N
       LRE, an override past N RLE and an embedding after them. */
    for (int k = 0; k < (int)(sizeof rle_counts / sizeof *rle_counts); k++) {
        char *at = repeat60(pattern, "x", 1);
        at = repeat60(at, "E", rle_counts[k]);
        at = repeat60(at, "a", 1);
        at = repeat60(at, "P", rle_counts[k]);
        repeat60(at, "y", 1);
        pattern60(pattern);
        /* The same with a Hebrew letter inside. */
        at = repeat60(pattern, "x", 1);
        at = repeat60(at, "E", rle_counts[k]);
        at = repeat60(at, "H", 1);
        at = repeat60(at, "P", rle_counts[k]);
        repeat60(at, "y", 1);
        pattern60(pattern);
    }
    for (int k = 0; k < (int)(sizeof alt_counts / sizeof *alt_counts); k++) {
        char *at = repeat60(pattern, "x", 1);
        for (int i = 0; i < alt_counts[k]; i++)
            at = repeat60(at, i % 2 == 0 ? "E" : "e", 1);
        at = repeat60(at, "a", 1);
        at = repeat60(at, "P", alt_counts[k]);
        repeat60(at, "y", 1);
        pattern60(pattern);
    }
    for (int k = 0; k < (int)(sizeof lre_counts / sizeof *lre_counts); k++) {
        char *at = repeat60(pattern, "x", 1);
        at = repeat60(at, "e", lre_counts[k]);
        at = repeat60(at, "a", 1);
        at = repeat60(at, "P", lre_counts[k]);
        repeat60(at, "y", 1);
        pattern60(pattern);
    }
    for (int k = 0; k < (int)(sizeof over_counts / sizeof *over_counts); k++) {
        char *at = repeat60(pattern, "x", 1);
        at = repeat60(at, "E", over_counts[k]);
        at = repeat60(at, "OaPb", 1);
        at = repeat60(at, "P", over_counts[k]);
        repeat60(at, "y", 1);
        pattern60(pattern);
    }
    /* Each closing PDF's text: what level it returns to. */
    for (int k = 0; k < (int)(sizeof over_counts / sizeof *over_counts); k++) {
        char *at = repeat60(pattern, "x", 1);
        at = repeat60(at, "E", over_counts[k]);
        at = repeat60(at, "a", 1);
        at = repeat60(at, "Pb", over_counts[k]);
        repeat60(at, "y", 1);
        pattern60(pattern);
    }
    /* Brackets nested deeper than the pairing stack. */
    for (int k = 0; k < (int)(sizeof nest_counts / sizeof *nest_counts); k++) {
        char *at = repeat60(pattern, "a ", 1);
        at = repeat60(at, "(", nest_counts[k]);
        at = repeat60(at, "b H", 1);
        at = repeat60(at, ")", nest_counts[k]);
        repeat60(at, " H", 1);
        pattern60(pattern);
    }
    /* A bracket pair with every kind of text before, inside and after. */
    for (int x = 0; x < 4; x++)
        for (int y = 0; y < 14; y++)
            for (int z = 0; z < 4; z++) {
                sprintf(pattern, "%s(%s)%s", outside[x], inside[y], outside[z]);
                pattern60(pattern);
            }
    for (int x = 0; x < 4; x++)
        for (int y = 0; y < 5; y++)
            for (int z = 0; z < 4; z++) {
                sprintf(pattern, "%s!%s!%s", outside[x], plain[y], outside[z]);
                pattern60(pattern);
            }
    for (int x = 0; x < 2; x++)
        for (int y = 0; y < 17; y++)
            for (int z = 0; z < 2; z++) {
                sprintf(pattern, "%s(%s)%s", ah[x], embedded[y], ah[z]);
                pattern60(pattern);
            }
    for (int x = 0; x < 2; x++)
        for (int y1 = 0; y1 < 3; y1++)
            for (int y2 = 0; y2 < 3; y2++)
                for (int y3 = 0; y3 < 3; y3++)
                    for (int z = 0; z < 2; z++) {
                        sprintf(pattern, "%s(%s[%s]%s)%s", ah[x], eah[y1], eah[y2], eah[y3], ah[z]);
                        pattern60(pattern);
                    }
}

/* ── bidi60b (#920): what each embedding code and PDF does to the level.
   Every sequence of up to five of RLE, LRE, RLO, LRO and PDF, with "aH"
   (a Latin and a Hebrew letter, which show the level exactly) after
   each code, and with it only after the last; then long nests. ── */
static void bidi60b(void) {
    static const char codes[] = "EeOoP";
    static char pattern[4096];
    static const char *const nests[] = {"E", "e", "O", "o", "Ee", "eE", "Oo", "oO", "EO", "eo", "Eo", "eO"};
    standards60 = 1;
    for (int len = 1; len <= 5; len++) {
        int total = 1;
        for (int i = 0; i < len; i++)
            total *= 5;
        for (int k = 0; k < total; k++) {
            char seq[8];
            int v = k;
            for (int i = 0; i < len; i++) {
                seq[i] = codes[v % 5];
                v /= 5;
            }
            seq[len] = 0;
            char *at = repeat60(pattern, "aH", 1);
            for (int i = 0; i < len; i++) {
                char one[2] = {seq[i], 0};
                at = repeat60(at, one, 1);
                at = repeat60(at, "aH", 1);
            }
            pattern60(pattern);
            at = repeat60(pattern, "aH", 1);
            at = repeat60(at, seq, 1);
            repeat60(at, "aH", 1);
            pattern60(pattern);
        }
    }
    /* Nests of 70 pairs of codes, text after each, then as many PDFs. */
    for (int k = 0; k < (int)(sizeof nests / sizeof *nests); k++) {
        int times = nests[k][1] ? 70 : 140;
        char *at = repeat60(pattern, "aH", 1);
        for (int i = 0; i < times; i++)
            for (const char *c = nests[k]; *c; c++) {
                char one[2] = {*c, 0};
                at = repeat60(at, one, 1);
                at = repeat60(at, "aH", 1);
            }
        repeat60(at, "PaH", 140);
        pattern60(pattern);
    }
}

/* ── bidi60c (#920): how deep brackets pair, neutrals and numbers beside
   an embedding code, empty and deeper nested pairs, numbers beside a
   pair. ── */
static void bidi60c(void) {
    static char pattern[4096];
    static const char *const more[] = {
        "H([])H", "H(())H", "H([()])H", "H(()())H", "H([]!)H", "H(![])H", "H([!])H", "1([])1", "H([])1", "a([])a", "H(()[])H", "H([]())H", "H([1])H", "H(1[])H", "H([]1)H",
        "H1(H)a", "H1(a)H", "a1(H)H", "a1(H)a", "H1()H", "H1(a)a", "aN(H)a", "HN(a)a", "N(a)a", "N(H)H", "a(a)N", "a(H)N", "H(a)N", "(a)N", "(H)N",
        "a(H)(H)a", "H(a)(a)H", "a(H)[a](H)H", "a(H(H)a)H", "a(H[H{H}])H", "H(a[a{a}])H", "a([{}])H", "H([{}])H", "H([{H}])H", "H([{a}])H", "a([{H}])a",
        "H([][])H", "H([a][])H", "H([][a])H", "a([][])a", "a([H][])a", "H(([]))H", "a(([]))a", "H([])a", "a([])H", "H( [] )H", "H([ ])H",
        "aN!a", "aN!H", "HN!a", "HN!H", "N!a", "N!H", "a1!H", "H1!a", "aN1", "aN1!H", "aN!1", "aN 1 H", "aNa", "1N!a", "N1!a", "aN!N!a", "a!N", "H!N", "aN", "HN!", "aN!",
        "a 1 ! H", "H 1 ! a", "a N ! H", "H N ! a", "a!1!N!H", "H!N!1!a",
    };
    static const char *const forms[] = {"%c%c!%cP!%c", "%c!%c%c!P%c", "%c%c!%c!P%c", "%c!%c!%cP%c", "%c %c %c P %c", "%c%c1%cP%c", "%c1%c1%cP1%c", "%c%c!%c!P!%c", "%c!%c!%c!P!%c",
                                        "%c%c%c!P%c", "%c%c!%cP%c", "%c!%c%cP%c", "%c%c%cP!%c", "%c%c(%c)P%c", "%c(%c%c)P%c", "%c(%c%cP)%c"};
    standards60 = 2;
    for (int n = 101; n <= 126; n++) {
        char *at = repeat60(pattern, "a ", 1);
        at = repeat60(at, "(", n);
        at = repeat60(at, "b H", 1);
        at = repeat60(at, ")", n);
        repeat60(at, " H", 1);
        pattern60(pattern);
    }
    for (int k = 0; k < (int)(sizeof more / sizeof *more); k++)
        pattern60(more[k]);
    for (int f = 0; f < (int)(sizeof forms / sizeof *forms); f++)
        for (int x = 0; x < 2; x++)
            for (int c = 0; c < 4; c++)
                for (int y = 0; y < 4; y++)
                    for (int z = 0; z < 2; z++) {
                        sprintf(pattern, forms[f], "aH"[x], "EeOo"[c], "aH1N"[y], "aH"[z]);
                        pattern60(pattern);
                    }
    /* An embedding in an embedding, neutrals round each code. */
    for (int x = 0; x < 2; x++)
        for (int c = 0; c < 2; c++)
            for (int d = 0; d < 2; d++)
                for (int y = 0; y < 2; y++)
                    for (int z = 0; z < 2; z++) {
                        sprintf(pattern, "%c!%c!%c!%c!P!P!%c", "aH"[x], "Ee"[c], "Ee"[d], "aH"[y], "aH"[z]);
                        pattern60(pattern);
                        sprintf(pattern, "%c!%c!%c!%c!%c!P!%c!P!%c", "aH"[x], "Ee"[c], "aH"[y], "Ee"[d], "aH"[z], "aH"[y], "aH"[z]);
                        pattern60(pattern);
                    }
}

/* The round `r945` (#943, #946, #948, #949, #950, #974; named after the
 * first of them). */

/* Each item of `s` at paragraph level 1 shaped by ScriptShape in the DC's
 * font, in the `circle9` lines' form with the prefix `tag`. */
static void shape945(const char *tag, const char *face_name, const char *name, const WCHAR *s, int logical_too) {
    int n = lstrlenW(s);
    SCRIPT_CONTROL control = {0};
    SCRIPT_STATE state = {0};
    SCRIPT_ITEM items[32];
    int count = 0;
    SCRIPT_CACHE sc = 0;
    state.uBidiLevel = 1;
    HRESULT hr = ScriptItemize(s, n, 31, &control, &state, items, &count);
    if (FAILED(hr)) {
        printf("%s %s %s level 1: ScriptItemize hr=%08lx\n", tag, face_name, name, hr);
        return;
    }
    for (int i = 0; i < count; i++) {
        int start = items[i].iCharPos, len = items[i + 1].iCharPos - start;
        for (int logical = 0; logical < 1 + logical_too; logical++) {
            int ng = 0, adv[64];
            WORD glyphs[64], clusters[64];
            SCRIPT_VISATTR va[64];
            GOFFSET off[64];
            ABC abc;
            SCRIPT_ANALYSIS a = items[i].a;
            a.fLogicalOrder = logical;
            memset(clusters, 0xEE, sizeof clusters);
            hr = ScriptShape(dc, &sc, s + start, len, 64, &a, glyphs, clusters, va, &ng);
            printf("%s %s %s level 1 item %d (", tag, face_name, name, i);
            hex(s + start, len);
            printf(") script %d rtl %d logical %d ScriptShape hr=%08lx glyphs", a.eScript, a.fRTL, a.fLogicalOrder, hr);
            if (FAILED(hr)) {
                printf("\n");
                continue;
            }
            for (int g = 0; g < ng; g++)
                printf(" %u", glyphs[g]);
            printf(" clusterstart");
            for (int g = 0; g < ng; g++)
                printf(" %d", va[g].fClusterStart);
            printf(" diacritic");
            for (int g = 0; g < ng; g++)
                printf(" %d", va[g].fDiacritic);
            printf(" zerowidth");
            for (int g = 0; g < ng; g++)
                printf(" %d", va[g].fZeroWidth);
            printf(" justification");
            for (int g = 0; g < ng; g++)
                printf(" %d", va[g].uJustification);
            printf(" clusters");
            for (int c = 0; c < len; c++)
                printf(" %u", clusters[c]);
            hr = ScriptPlace(dc, &sc, glyphs, ng, va, &a, adv, off, &abc);
            printf(" place hr=%08lx advances", hr);
            for (int g = 0; g < ng; g++)
                printf(" %d", adv[g]);
            printf(" offsets");
            for (int g = 0; g < ng; g++)
                printf(" %ld,%ld", (long)off[g].du, (long)off[g].dv);
            printf("\n");
        }
    }
    ScriptFreeCache(&sc);
}

/* #948: bet with every two Hebrew points (and a few accents), in order. */
static const WCHAR points945[] = {0x05B0, 0x05B1, 0x05B2, 0x05B3, 0x05B4, 0x05B5, 0x05B6, 0x05B7, 0x05B8, 0x05B9, 0x05BA, 0x05BB, 0x05BC, 0x05BD,
                                  0x05BF, 0x05C1, 0x05C2, 0x05C4, 0x05C5, 0x05C7, 0x0591, 0x05A5, 0x05AB};
static void marks945(const char *face_name) {
    int count = sizeof points945 / sizeof *points945;
    WORD circle = 0;
    GetGlyphIndicesW(dc, L"\x25cc", 1, &circle, GGI_MARK_NONEXISTING_GLYPHS);
    printf("marks945 %s: the dotted circle is glyph %u\n", face_name, circle);
    for (int a = 0; a < count; a++) {
        WCHAR one[3] = {0x05D1, points945[a], 0};
        char name[32];
        sprintf(name, "bet %04x", points945[a]);
        shape945("marks945", face_name, name, one, 1);
    }
    for (int a = 0; a < count; a++)
        for (int b = 0; b < count; b++) {
            WCHAR two[4] = {0x05D1, points945[a], points945[b], 0};
            char name[32];
            if (a == b)
                continue;
            sprintf(name, "bet %04x %04x", points945[a], points945[b]);
            shape945("marks945", face_name, name, two, 1);
        }
    /* Three: a dagesh, a shin dot and a vowel; and with no letter. */
    static const WCHAR *more[] = {L"\x05e9\x05b8\x05bc\x05c1", L"\x05e9\x05bc\x05b8\x05c1", L"\x05e9\x05b8\x05c1\x05bc", L"\x05e9\x05c1\x05b8\x05bc", L"\x05e9\x05bc\x05c1\x05b8",
                                  L"\x05e9\x05c1\x05bc\x05b8", L"\x05b0\x05bc", L"\x05bc\x05b0", L"\x05d0\x05b0\x05bc", L"\x05d1\x05b0\x05bc\x05d2", L"\x05d1\x05b0\x200d\x05bc",
                                  L"\x05d1\x05b0\x0301\x05bc", L"\x05d1\x0591\x05b0\x05bc"};
    static const char *more_names[] = {"shin qamats dagesh shin-dot", "shin dagesh qamats shin-dot", "shin qamats shin-dot dagesh", "shin shin-dot qamats dagesh",
                                       "shin dagesh shin-dot qamats", "shin shin-dot dagesh qamats", "sheva dagesh", "dagesh sheva", "alef sheva dagesh", "bet sheva dagesh gimel",
                                       "bet sheva zwj dagesh", "bet sheva acute dagesh", "bet etnahta sheva dagesh"};
    for (int k = 0; k < (int)(sizeof more / sizeof *more); k++)
        shape945("marks945", face_name, more_names[k], more[k], 1);
}

/* #949: what each font with Hebrew has, and how it shapes points with no
 * letter. */
static void fonts945(const WCHAR *face) {
    static const WCHAR *texts[] = {L"\x05b0", L"\x05b0\x05bc", L" \x05b0", L"\x00a0\x05b0", L"\x05be\x05b0", L"\x05d0\x05b0", L"\x05d0 \x05b0", L"\x200d\x05b0", L"\x05c0\x05b0",
                                   L"\x05f3\x05b0", L"\x05d0\x05b0\x05bc", L"\x25cc\x05b0", L"\x05d0\x200d\x05b1", L"\x0591", L"\x05d1\x05bc"};
    static const char *names[] = {"sheva", "sheva dagesh", "space sheva", "nbsp sheva", "maqaf sheva", "alef sheva", "alef space sheva", "zwj sheva", "paseq sheva", "geresh sheva",
                                  "alef sheva dagesh", "circle sheva", "alef zwj hataf-segol", "etnahta", "bet dagesh"};
    HFONT font = font_of(face, 24, DEFAULT_CHARSET);
    HGDIOBJ old = SelectObject(dc, font);
    WCHAR got[64] = {0};
    char name[64];
    GetTextFaceW(dc, 64, got);
    snprintf(name, sizeof name, "%ls", face);
    if (lstrcmpiW(got, face)) {
        printf("fonts945 %s: not installed (%ls)\n", name, got);
        SelectObject(dc, old);
        DeleteObject(font);
        return;
    }
    WORD glyphs[3] = {0, 0, 0};
    GetGlyphIndicesW(dc, L"\x25cc\x05d0\x05b0", 3, glyphs, GGI_MARK_NONEXISTING_GLYPHS);
    printf("fonts945 %s: circle %u alef %u sheva %u tables", name, glyphs[0], glyphs[1], glyphs[2]);
    static const char tables[][5] = {"GSUB", "GPOS", "GDEF", "kern", "cmap", "OS/2"};
    for (int t = 0; t < 6; t++) {
        DWORD tag = (DWORD)tables[t][0] | (DWORD)tables[t][1] << 8 | (DWORD)tables[t][2] << 16 | (DWORD)tables[t][3] << 24;
        DWORD size = GetFontData(dc, tag, 0, 0, 0);
        printf(" %s %ld", tables[t], size == GDI_ERROR ? -1L : (long)size);
    }
    {
        SCRIPT_CACHE sc = 0;
        OPENTYPE_TAG tags[128];
        int count = 0;
        HRESULT hr = ScriptGetFontScriptTags(dc, &sc, 0, 128, tags, &count);
        printf(" scripts hr=%08lx", hr);
        for (int i = 0; i < count && SUCCEEDED(hr); i++)
            printf(" %.4s", (char *)&tags[i]);
        hr = ScriptGetFontFeatureTags(dc, &sc, 0, TAG('h', 'e', 'b', 'r'), 0, 128, tags, &count);
        printf(" hebr features hr=%08lx", hr);
        for (int i = 0; i < count && SUCCEEDED(hr); i++)
            printf(" %.4s", (char *)&tags[i]);
        SCRIPT_FONTPROPERTIES fp = {sizeof fp};
        ScriptGetFontProperties(dc, &sc, &fp);
        printf(" blank %u default %u invalid %u kashida %u", fp.wgBlank, fp.wgDefault, fp.wgInvalid, fp.wgKashida);
        ScriptFreeCache(&sc);
    }
    printf("\n");
    for (int k = 0; k < (int)(sizeof texts / sizeof *texts); k++)
        shape945("fonts945", name, names[k], texts[k], 0);
    SelectObject(dc, old);
    DeleteObject(font);
}

/* #974: bracket pairs two and three embeddings deep, and pairs round
 * overrides. */
static void brackets945(void) {
    static char pattern[256];
    static const char *const two[] = {"%c%c%c(%c)PP%c", "%c%c!%c(%c)P!P%c", "%c%c(%c%c)PP%c", "%c(%c%c%c)PP%c", "%c%c(%c%cP)P%c", "%c(%c%c%cPP)%c", "%c%c %c( %c )P P%c"};
    standards60 = 1;
    for (int f = 0; f < (int)(sizeof two / sizeof *two); f++)
        for (int x = 0; x < 2; x++)
            for (int c = 0; c < 4; c++)
                for (int d = 0; d < 4; d++)
                    for (int y = 0; y < 2; y++)
                        for (int z = 0; z < 2; z++) {
                            sprintf(pattern, two[f], "aH"[x], "EeOo"[c], "EeOo"[d], "aH"[y], "aH"[z]);
                            pattern60(pattern);
                        }
    for (int x = 0; x < 2; x++)
        for (int c = 0; c < 2; c++)
            for (int d = 0; d < 2; d++)
                for (int e = 0; e < 2; e++)
                    for (int y = 0; y < 2; y++)
                        for (int z = 0; z < 2; z++) {
                            sprintf(pattern, "%c%c%c%c(%c)PPP%c", "aH"[x], "Ee"[c], "Ee"[d], "Ee"[e], "aH"[y], "aH"[z]);
                            pattern60(pattern);
                            sprintf(pattern, "%c%c%c%c!(%c)!PPP%c", "aH"[x], "Ee"[c], "Ee"[d], "Ee"[e], "aH"[y], "aH"[z]);
                            pattern60(pattern);
                        }
    static const char *const over[] = {"%c(%c%cP)%c", "%c!(%c%cP)!%c", "%c (%c%cP) %c", "%c(!%c%cP!)%c", "%c(%c%c)P%c", "%c%c(%c)(P%c"};
    for (int f = 0; f < (int)(sizeof over / sizeof *over); f++)
        for (int x = 0; x < 2; x++)
            for (int c = 0; c < 4; c++)
                for (int y = 0; y < 2; y++)
                    for (int z = 0; z < 2; z++) {
                        sprintf(pattern, over[f], "aH"[x], "OoEe"[c], "aH"[y], "aH"[z]);
                        pattern60(pattern);
                    }
}

/* #950 (and the table of Windows' script numbers): every script's
 * SCRIPT_PROPERTIES, and the items and glyphs of variation selectors. */
static void props945(void) {
    const SCRIPT_PROPERTIES **props = 0;
    int count = 0;
    HRESULT hr = ScriptGetProperties(&props, &count);
    printf("props945 hr=%08lx count %d\n", hr, count);
    for (int i = 0; i < count && SUCCEEDED(hr); i++) {
        DWORD words[2];
        memcpy(words, props[i], sizeof words);
        printf("props945 script %d: %08lx %08lx\n", i, words[0], words[1]);
    }
    static const WCHAR *texts[] = {L"\xfe00", L"\xfe0f", L"\xfe00" L"a", L"a\xfe00", L" \xfe00", L"\xfe00\xfe01", L"\x05d0\xfe00", L"\x0628\xfe00", L"\xfe00\x05d0", L"\x202b\xfe00\x202c",
                                   L"\x0e01\xfe00", L"1\xfe00"};
    static const char *names[] = {"vs1", "vs16", "vs1 a", "a vs1", "space vs1", "vs1 vs2", "alef vs1", "beh vs1", "vs1 alef", "RLE vs1 PDF", "ko kai vs1", "1 vs1"};
    for (int k = 0; k < (int)(sizeof texts / sizeof *texts); k++) {
        int n = lstrlenW(texts[k]);
        for (int level = 0; level < 2; level++) {
            SCRIPT_CONTROL control = {0};
            SCRIPT_STATE state = {0};
            SCRIPT_ITEM items[16];
            OPENTYPE_TAG tags[16];
            int c = 0;
            state.uBidiLevel = level;
            hr = ScriptItemizeOpenType(texts[k], n, 15, &control, &state, items, tags, &c);
            printf("vs945 %s (", names[k]);
            hex(texts[k], n);
            printf(") level %d: hr=%08lx", level, hr);
            for (int i = 0; i < c && SUCCEEDED(hr); i++)
                printf(" [%d script %d level %d rtl %d tag %.4s]", items[i].iCharPos, items[i].a.eScript, items[i].a.s.uBidiLevel, items[i].a.fRTL, tags[i] ? (char *)&tags[i] : "----");
            hr = ScriptItemize(texts[k], n, 15, &control, &state, items, &c);
            printf("; ScriptItemize hr=%08lx", hr);
            for (int i = 0; i < c && SUCCEEDED(hr); i++)
                printf(" [%d script %d level %d rtl %d]", items[i].iCharPos, items[i].a.eScript, items[i].a.s.uBidiLevel, items[i].a.fRTL);
            printf("\n");
        }
        shape945("vs945", "DejaVu Sans", names[k], texts[k], 0);
    }
}

/* #943: ScriptJustify with two diacritics before a KASHIDA, SEEN or
 * SEEN_M glyph, every class of the glyphs about them (each line in a
 * child process, see `flagged60`). */
/* `sj945b` (from LINES945 on): every class of the glyph before the two
 * diacritics and of the first diacritic, iDx 81, iMinKashida 1. */
static int line945b(int k, int *c, int *a, int *dx, int *min) {
    static const int cls[] = {0, 1, 2, 4, 7, 8, 9, 10, 11, 12, 13, 14, 15}, d2_[] = {1, 2, 4}, k_[] = {8, 14, 15}, y_[] = {-1, 2, 7};
    int i = k, n = 0;
    int y = y_[i % 3];
    i /= 3;
    int kk = k_[i % 3];
    i /= 3;
    int d2 = d2_[i % 3];
    i /= 3;
    int d1 = cls[i % 13];
    i /= 13;
    int w = cls[i % 13];
    c[n] = w, a[n++] = 13;
    c[n] = d1 | 0x200, a[n++] = 5;
    c[n] = d2 | 0x200, a[n++] = 6;
    c[n] = kk, a[n++] = 12;
    if (y >= 0)
        c[n] = y, a[n++] = 9;
    *dx = 81;
    *min = 1;
    return n;
}

#define LINES945B (13 * 13 * 3 * 3 * 3)
#define LINES945 (4 * 5 * 3 * 3 * 4 * 2 * 2 * 3)

static void line945(int k) {
    static const int w_[] = {2, 4, 7, 14}, d1_[] = {0, 2, 4, 7, 11}, d2_[] = {1, 2, 4}, k_[] = {8, 14, 15}, y_[] = {-1, 2, 4, 7}, p_[] = {-1, 7}, dx_[] = {16, 94}, min_[] = {0, 1, 7};
    int i = k;
    int min = min_[i % 3];
    i /= 3;
    int dx = dx_[i % 2];
    i /= 2;
    int p = p_[i % 2];
    i /= 2;
    int y = y_[i % 4];
    i /= 4;
    int kk = k_[i % 3];
    i /= 3;
    int d2 = d2_[i % 3];
    i /= 3;
    int d1 = d1_[i % 5];
    i /= 5;
    int w = w_[i % 4];
    int c[8], a[8], out[8], n = 0;
    SCRIPT_VISATTR va[8];
    if (k >= LINES945) {
        n = line945b(k - LINES945, c, a, &dx, &min);
    } else {
        if (p >= 0)
            c[n] = p, a[n++] = 11;
        c[n] = w, a[n++] = 13;
        c[n] = d1 | 0x200, a[n++] = 5;
        c[n] = d2 | 0x200, a[n++] = 6;
        c[n] = kk, a[n++] = 12;
        if (y >= 0)
            c[n] = y, a[n++] = 9;
    }
    memset(va, 0, sizeof va);
    for (int g = 0; g < n; g++) {
        va[g].uJustification = c[g] & 15;
        va[g].fClusterStart = 1;
        va[g].fDiacritic = (c[g] & 0x200) != 0;
    }
    printf("sj945 %d c", k);
    for (int g = 0; g < n; g++)
        printf(" %d", c[g]);
    printf(" a");
    for (int g = 0; g < n; g++)
        printf(" %d", a[g]);
    printf(" dx %d min %d", dx, min);
    fflush(stdout);
    HRESULT hr = ScriptJustify(va, a, n, dx, min, out);
    printf(" hr=%lx:", hr);
    for (int g = 0; g < n; g++)
        printf(" %d", out[g] - a[g]);
    printf("\n");
    fflush(stdout);
}

static void child945(int first, int count, const char *state) {
    for (int k = first; k < count; k++) {
        FILE *f = fopen(state, "w");
        if (f) {
            fprintf(f, "%d\n", k);
            fclose(f);
        }
        line945(k);
    }
}

/* `flagged60` for `line945`. */
static void flagged945(const char *self, const char *fonts, int first, int count) {
    const char *state = "sj945.state";
    int hangs = 0;
    DeleteFileA(state);
    while (first < count && hangs < 3000) {
        char command[2 * MAX_PATH + 64];
        STARTUPINFOA si = {sizeof si};
        PROCESS_INFORMATION pi;
        snprintf(command, sizeof command, "\"%s\" \"%s\" sj945child %d %d %s", self, fonts, first, count, state);
        fflush(stdout);
        if (!CreateProcessA(0, command, 0, 0, TRUE, 0, 0, 0, &si, &pi)) {
            printf("sj945 CreateProcess failed %lu\n", GetLastError());
            return;
        }
        int at = -1, still = 0, waited = 0, done = 0;
        for (;;) {
            if (WaitForSingleObject(pi.hProcess, 250) == WAIT_OBJECT_0) {
                done = 1;
                break;
            }
            int now = -1;
            FILE *f = fopen(state, "r");
            if (f) {
                if (fscanf(f, "%d", &now) != 1)
                    now = -1;
                fclose(f);
            }
            if (now < first) {
                if (++waited >= 80)
                    break;
                continue;
            }
            still = now == at ? still + 1 : 0;
            at = now;
            if (still >= 4)
                break;
        }
        if (done) {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            break;
        }
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 5000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        if (at < first) {
            printf("sj945 child did not start\n");
            return;
        }
        printf(" HANG\n");
        fflush(stdout);
        hangs++;
        first = at + 1;
    }
    printf("sj945: lines to %d, %d did not return\n", count, hangs);
}

/* The round `sj1002` (#943): ScriptJustify with two diacritics before a
 * KASHIDA, SEEN or SEEN_M glyph whose taker another word's point shares:
 * a point X right before the diacritics (mode 0: a letter whose taker is
 * the first diacritic; mode 1: the first diacritic itself of X's class),
 * every class of the diacritics, the letter, the glyph before and after;
 * iDx 89, iMinKashida 1 and 7. Each line in a child process, as
 * `flagged945` runs `line945`. */
#define LINES1002 (7 * 4 * 4 * 3 * 5 * 3 * 2 + 7 * 4 * 3 * 5 * 3 * 2)
/* `sj1002b` (from LINES1002 on): the first diacritic of an Arabic
 * letter's class too, and a third point after the letter (a BA and a
 * character: the BA gives its width to the last glyph; or a KASHIDA). */
#define LINES1002B (7 * 8 * 4 * 3 * 4 * 2 * 2)

/* `sj1002c` (from LINES1002 + LINES1002B on): words after the letter
 * that have no point (a character and a NORMAL, a character and a glyph
 * of no class, ...), iDx 89 and 34, iMinKashida 1. */
#define LINES1002C (4 * 4 * 3 * 2 * 8 * 2 * 2)

static int line1002c(int k, int *c, int *a, int *dx) {
    static const int x_[] = {7, 10, 13, 14}, d1_[] = {0, 7, 8, 15}, d_[] = {1, 2, 4}, l_[] = {8, 14}, dx_[] = {89, 34};
    static const int after_[8][4] = {{2, 7, -1}, {2, 0, 7, -1}, {2, 0, -1}, {0x402, 0, 7, -1}, {4, 7, -1}, {2, 12, -1}, {7, 2, 0, -1}, {2, -1}};
    int i = k, n = 0;
    *dx = dx_[i % 2];
    i /= 2;
    int before = i % 2;
    i /= 2;
    int after = i % 8;
    i /= 8;
    int l = l_[i % 2];
    i /= 2;
    int d2 = d_[i % 3];
    i /= 3;
    int d1 = d1_[i % 4];
    i /= 4;
    int x = x_[i % 4];
    if (before)
        c[n] = 2, a[n++] = 11;
    c[n] = x, a[n++] = 13;
    c[n] = d1 | 0x200, a[n++] = 5;
    c[n] = d2 | 0x200, a[n++] = 6;
    c[n] = l, a[n++] = 12;
    for (int j = 0; after_[after][j] >= 0; j++)
        c[n] = after_[after][j], a[n++] = 7 + j;
    return n;
}

static int line1002b(int k, int *c, int *a, int *min) {
    static const int x_[] = {7, 13, 10, 11, 8, 14, 15}, d1_[] = {0, 7, 8, 10, 11, 13, 14, 15}, d_[] = {0, 1, 2, 4}, l_[] = {8, 14, 15}, before_[] = {-1, 2}, min_[] = {1, 7};
    int i = k, n = 0;
    *min = min_[i % 2];
    i /= 2;
    int before = before_[i % 2];
    i /= 2;
    int after = i % 4;
    i /= 4;
    int l = l_[i % 3];
    i /= 3;
    int d2 = d_[i % 4];
    i /= 4;
    int d1 = d1_[i % 8];
    i /= 8;
    int x = x_[i % 7];
    if (before >= 0)
        c[n] = before, a[n++] = 11;
    c[n] = x, a[n++] = 13;
    c[n] = d1 | 0x200, a[n++] = 5;
    c[n] = d2 | 0x200, a[n++] = 6;
    c[n] = l, a[n++] = 12;
    if (after == 1)
        c[n] = 2, a[n++] = 9;
    if (after == 2)
        c[n] = 4, a[n++] = 9, c[n] = 12, a[n++] = 7, c[n] = 2, a[n++] = 10;
    if (after == 3)
        c[n] = 2, a[n++] = 9, c[n] = 8, a[n++] = 7, c[n] = 2, a[n++] = 10;
    return n;
}

static void line1012(int k);

static void line1002(int k) {
    static const int x_[] = {7, 13, 10, 11, 8, 14, 15}, d_[] = {0, 1, 2, 4}, l_[] = {8, 14, 15}, after_[] = {-1, 2, 4, 7, 0}, before_[] = {-1, 2, 4}, min_[] = {1, 7};
    int i = k, mode = 0;
    if (i >= 7 * 4 * 4 * 3 * 5 * 3 * 2) {
        i -= 7 * 4 * 4 * 3 * 5 * 3 * 2;
        mode = 1;
    }
    int min = min_[i % 2];
    i /= 2;
    int before = before_[i % 3];
    i /= 3;
    int after = after_[i % 5];
    i /= 5;
    int l = l_[i % 3];
    i /= 3;
    int d2 = d_[i % 4];
    i /= 4;
    int d1 = 0;
    if (!mode) {
        d1 = d_[i % 4];
        i /= 4;
    }
    int x = x_[i % 7];
    int c[12], a[12], out[12], n = 0, dx = 89;
    SCRIPT_VISATTR va[12];
    if (k >= LINES1002 + LINES1002B) {
        n = line1002c(k - LINES1002 - LINES1002B, c, a, &dx);
        min = 1;
        goto run;
    }
    if (k >= LINES1002) {
        n = line1002b(k - LINES1002, c, a, &min);
        goto run;
    }
    if (before >= 0)
        c[n] = before, a[n++] = 11;
    if (mode) {
        c[n] = x | 0x200, a[n++] = 5;
    } else {
        c[n] = x, a[n++] = 13;
        c[n] = d1 | 0x200, a[n++] = 5;
    }
    c[n] = d2 | 0x200, a[n++] = 6;
    c[n] = l, a[n++] = 12;
    if (after >= 0)
        c[n] = after, a[n++] = 9;
run:
    memset(va, 0, sizeof va);
    for (int g = 0; g < n; g++) {
        va[g].uJustification = c[g] & 15;
        va[g].fClusterStart = 1;
        va[g].fDiacritic = (c[g] & 0x200) != 0;
        va[g].fZeroWidth = (c[g] & 0x400) != 0;
    }
    printf("sj1002 %d c", k);
    for (int g = 0; g < n; g++)
        printf(" %d%s%s", c[g] & 15, c[g] & 0x200 ? "d" : "", c[g] & 0x400 ? "z" : "");
    printf(" a");
    for (int g = 0; g < n; g++)
        printf(" %d", a[g]);
    printf(" dx %d min %d", dx, min);
    fflush(stdout);
    HRESULT hr = ScriptJustify(va, a, n, dx, min, out);
    printf(" hr=%lx:", hr);
    for (int g = 0; g < n; g++)
        printf(" %d", out[g] - a[g]);
    printf("\n");
    fflush(stdout);
}

static void child1002(int first, int count, const char *state, void (*line)(int)) {
    for (int k = first; k < count; k++) {
        FILE *f = fopen(state, "w");
        if (f) {
            fprintf(f, "%d\n", k);
            fclose(f);
        }
        line(k);
    }
}

/* `flagged945` for `line1002` (round "sj1002") and `line1012` ("sj1012"). */
static void flagged1002(const char *self, const char *fonts, int first, int count, const char *round) {
    char state[32];
    snprintf(state, sizeof state, "%s.state", round);
    int hangs = 0;
    DeleteFileA(state);
    while (first < count && hangs < 3000) {
        char command[2 * MAX_PATH + 64];
        STARTUPINFOA si = {sizeof si};
        PROCESS_INFORMATION pi;
        snprintf(command, sizeof command, "\"%s\" \"%s\" %schild %d %d %s", self, fonts, round, first, count, state);
        fflush(stdout);
        if (!CreateProcessA(0, command, 0, 0, TRUE, 0, 0, 0, &si, &pi)) {
            printf("%s CreateProcess failed %lu\n", round, GetLastError());
            return;
        }
        int at = -1, still = 0, waited = 0, done = 0;
        for (;;) {
            if (WaitForSingleObject(pi.hProcess, 250) == WAIT_OBJECT_0) {
                done = 1;
                break;
            }
            int now = -1;
            FILE *f = fopen(state, "r");
            if (f) {
                if (fscanf(f, "%d", &now) != 1)
                    now = -1;
                fclose(f);
            }
            if (now < first) {
                if (++waited >= 80)
                    break;
                continue;
            }
            still = now == at ? still + 1 : 0;
            at = now;
            if (still >= 4)
                break;
        }
        if (done) {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            break;
        }
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 5000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        if (at < first) {
            printf("%s child did not start\n", round);
            return;
        }
        printf(" HANG\n");
        fflush(stdout);
        hangs++;
        first = at + 1;
    }
    printf("%s: lines to %d, %d did not return\n", round, count, hangs);
}

/* The round `sj1012` (#943): ScriptJustify with no kashida used
 * (iMinKashida 0 or 200) of random lines in which a diacritic with a
 * blank's class (even k) or a character's (odd k), one or two before a
 * KASHIDA, SEEN or SEEN_M, takes that letter's kashida: blanks and
 * characters around it (none in the even lines), other glyphs of every
 * class, iDx from 1 to 400 (past the blanks' limit too). Every line has
 * another blank or character than the diacritic before its last glyph,
 * so none should hang; each in a child process all the same. */
#define LINES1012 6000

static unsigned rand1012(unsigned *s) {
    *s = *s * 1103515245u + 12345u;
    return (*s >> 16) & 0x7FFF;
}

static int glyph1012(unsigned *s, int characters) {
    static const int other[] = {0, 7, 8, 9, 10, 11, 12, 13, 14, 15};
    unsigned r = rand1012(s) % 10;
    if (r < 4)
        return rand1012(s) % 2 ? 4 : 1;
    if (r < 6 && characters)
        return 2;
    return other[rand1012(s) % 10];
}

static void line1012(int k) {
    static const int letter[] = {8, 14, 15};
    unsigned s = 1012u + (unsigned)k * 2654435761u;
    int characters = k % 2, c[16], a[16], out[16], n = 0, taker = 0;
    SCRIPT_VISATTR va[16];
    int before = rand1012(&s) % 4, after = 1 + rand1012(&s) % 3, two = rand1012(&s) % 2;
    /* A blank (or character) that stays one. */
    c[n] = characters && rand1012(&s) % 2 ? 2 : 4;
    a[n++] = 1 + rand1012(&s) % 20;
    for (int i = 0; i < before; i++)
        c[n] = glyph1012(&s, characters), a[n++] = 1 + rand1012(&s) % 20;
    taker = n;
    c[n] = (characters ? 2 : (rand1012(&s) % 2 ? 4 : 1)) | 0x200;
    a[n++] = 1 + rand1012(&s) % 20;
    if (two) {
        static const int second[] = {0, 1, 2, 4};
        int d = second[rand1012(&s) % 4];
        if (!characters && d == 2)
            d = 0;
        c[n] = d | 0x200, a[n++] = 1 + rand1012(&s) % 20;
    }
    c[n] = letter[rand1012(&s) % 3], a[n++] = 1 + rand1012(&s) % 20;
    for (int i = 0; i < after; i++)
        c[n] = glyph1012(&s, characters), a[n++] = 1 + rand1012(&s) % 20;
    if (rand1012(&s) % 4 == 0)
        c[n] = 0x400 | (characters ? 2 : 4), a[n++] = 0;
    int dx = rand1012(&s) % 2 ? 1 + rand1012(&s) % 300 : 100 + rand1012(&s) % 300;
    int min = rand1012(&s) % 2 ? 0 : 200;
    (void)taker;
    memset(va, 0, sizeof va);
    for (int g = 0; g < n; g++) {
        va[g].uJustification = c[g] & 15;
        va[g].fClusterStart = 1;
        va[g].fDiacritic = (c[g] & 0x200) != 0;
        va[g].fZeroWidth = (c[g] & 0x400) != 0;
    }
    printf("sj1012 %d c", k);
    for (int g = 0; g < n; g++)
        printf(" %d", c[g]);
    printf(" a");
    for (int g = 0; g < n; g++)
        printf(" %d", a[g]);
    printf(" dx %d min %d", dx, min);
    fflush(stdout);
    HRESULT hr = ScriptJustify(va, a, n, dx, min, out);
    printf(" hr=%lx:", hr);
    for (int g = 0; g < n; g++)
        printf(" %d", out[g] - a[g]);
    printf("\n");
    fflush(stdout);
}

/* #946: SSA_FIT and GCP_KASHIDA in a font with Arabic and no kashida
 * glyph: DejaVu Sans with U+0640 taken out of its cmap and its family
 * renamed "OTW NoKashida" (made by the workflow), at `path`. */
static void kashida945(const char *path) {
    printf("kashida945 AddFontResourceExA: %d\n", AddFontResourceExA(path, FR_PRIVATE, 0));
    HFONT font = font_of(L"OTW NoKashida", 24, DEFAULT_CHARSET);
    HGDIOBJ old = SelectObject(dc, font);
    WCHAR face[64] = {0};
    WORD beh = 0xFFFF, tatweel = 0xFFFF;
    SCRIPT_CACHE sc = 0;
    SCRIPT_FONTPROPERTIES fp = {sizeof fp};
    GetTextFaceW(dc, 64, face);
    GetGlyphIndicesW(dc, L"\x0628", 1, &beh, GGI_MARK_NONEXISTING_GLYPHS);
    GetGlyphIndicesW(dc, L"\x0640", 1, &tatweel, GGI_MARK_NONEXISTING_GLYPHS);
    ScriptGetFontProperties(dc, &sc, &fp);
    ScriptFreeCache(&sc);
    printf("kashida945 face \"%ls\" beh %u tatweel %u kashida %u\n", face, beh, tatweel, fp.wgKashida);
    if (!lstrcmpiW(face, L"OTW NoKashida")) {
        kashida("OTW NoKashida", 0);
        kashida_sweep("OTW NoKashida");
    }
    SelectObject(dc, old);
    DeleteObject(font);
}

static void r945(const char *self, const char *fonts, const char *no_kashida, HFONT dejavu, HFONT liberation, HFONT tahoma) {
    struct { HFONT f; const char *name; } ours[] = {{dejavu, "DejaVu Sans"}, {liberation, "Liberation Sans"}, {tahoma, "Tahoma"}};
    for (int f = 0; f < 3; f++) {
        SelectObject(dc, ours[f].f);
        marks945(ours[f].name);
    }
    static const WCHAR *faces[] = {L"Arial", L"Times New Roman", L"Segoe UI"};
    for (int f = 0; f < 3; f++) {
        HFONT font = font_of(faces[f], 24, DEFAULT_CHARSET);
        HGDIOBJ old = SelectObject(dc, font);
        char name[64];
        snprintf(name, sizeof name, "%ls", faces[f]);
        marks945(name);
        SelectObject(dc, old);
        DeleteObject(font);
    }
    static const WCHAR *hebrew[] = {L"Tahoma", L"Arial", L"Times New Roman", L"Segoe UI", L"Courier New", L"Microsoft Sans Serif", L"David", L"Miriam", L"Calibri", L"Gisha",
                                    L"Arial Unicode MS", L"Lucida Sans Unicode", L"DejaVu Sans", L"Liberation Sans", L"Verdana", L"Segoe UI Historic", L"Ebrima"};
    for (int f = 0; f < (int)(sizeof hebrew / sizeof *hebrew); f++)
        fonts945(hebrew[f]);
    SelectObject(dc, dejavu);
    props945();
    brackets945();
    if (no_kashida)
        kashida945(no_kashida);
    SelectObject(dc, dejavu);
    flagged945(self, fonts, 0, LINES945);
}

/* The round `r949` (#949): DejaVu Sans with a `rlig`, a `dlig` or no
 * feature added to its Hebrew script and its family renamed (made by
 * rlig949.py in the workflow), shaped as `fonts945` shapes the Windows
 * fonts: argv[3..] are "FAMILY=PATH". */
static void r949(int count, char **files) {
    for (int k = 0; k < count; k++) {
        char family[64];
        const char *eq = strchr(files[k], '=');
        if (!eq || eq - files[k] >= (int)sizeof family)
            continue;
        memcpy(family, files[k], eq - files[k]);
        family[eq - files[k]] = 0;
        printf("r949 %s AddFontResourceExA: %d\n", family, AddFontResourceExA(eq + 1, FR_PRIVATE, 0));
        WCHAR face[64];
        MultiByteToWideChar(CP_ACP, 0, family, -1, face, 64);
        fonts945(face);
    }
}

/* The round `r1002` (#949): fonts made by circle1002.py, each Tahoma,
 * Arial, Segoe UI, DejaVu Sans or Liberation Sans with one thing changed and its
 * family renamed, shaped as `fonts945` shapes the Windows fonts; `list`
 * is a file of "FAMILY=PATH" lines. */
static void r1002(const char *list) {
    char line[MAX_PATH + 128];
    FILE *f = fopen(list, "r");
    if (!f) {
        printf("r1002 cannot open %s\n", list);
        return;
    }
    while (fgets(line, sizeof line, f)) {
        char *end = line + strlen(line);
        while (end > line && (end[-1] == '\n' || end[-1] == '\r'))
            *--end = 0;
        char *eq = strchr(line, '=');
        if (!eq || eq - line >= 64)
            continue;
        *eq = 0;
        printf("r1002 %s AddFontResourceExA: %d\n", line, AddFontResourceExA(eq + 1, FR_PRIVATE, 0));
        WCHAR face[64];
        MultiByteToWideChar(CP_ACP, 0, line, -1, face, 64);
        fonts945(face);
        fflush(stdout);
    }
    fclose(f);
}

int main(int argc, char **argv) {
    static const char *files[] = {"DejaVuSans.ttf", "Carlito-Regular.ttf", "Caladea-Regular.ttf", "LiberationSans-Regular.ttf"};
    OSVERSIONINFOW version = {sizeof version};
    if (argc > 6 && !strcmp(argv[2], "sj6child")) {
        flagged_child(atoi(argv[3]), atoi(argv[4]), atoi(argv[5]), argv[6]);
        return 0;
    }
    if (argc > 5 && !strcmp(argv[2], "sj60child")) {
        child60(atoi(argv[3]), atoi(argv[4]), argv[5]);
        return 0;
    }
    if (argc > 5 && !strcmp(argv[2], "sj1002child")) {
        child1002(atoi(argv[3]), atoi(argv[4]), argv[5], line1002);
        return 0;
    }
    if (argc > 5 && !strcmp(argv[2], "sj1012child")) {
        child1002(atoi(argv[3]), atoi(argv[4]), argv[5], line1012);
        return 0;
    }
    if (argc > 5 && !strcmp(argv[2], "sj945child")) {
        child945(atoi(argv[3]), atoi(argv[4]), argv[5]);
        return 0;
    }
    for (int k = 0; k < 4 && argc > 1; k++) {
        char path[MAX_PATH];
        snprintf(path, sizeof path, "%s\\%s", argv[1], files[k]);
        printf("AddFontResourceExA(%s): %d\n", files[k], AddFontResourceExA(path, FR_PRIVATE, 0));
    }
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -H;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    dc = CreateCompatibleDC(0);
    SelectObject(dc, CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0));
    SetBkMode(dc, TRANSPARENT);
    HFONT tahoma = font_of(L"Tahoma", 24, DEFAULT_CHARSET), dejavu = font_of(L"DejaVu Sans", 24, DEFAULT_CHARSET), segoe = font_of(L"Segoe UI", 24, DEFAULT_CHARSET);
    HFONT calibri = font_of(L"Calibri", 32, DEFAULT_CHARSET), carlito = font_of(L"Carlito", 32, DEFAULT_CHARSET), caladea = font_of(L"Caladea", 24, DEFAULT_CHARSET);
    HFONT liberation = font_of(L"Liberation Sans", 24, DEFAULT_CHARSET), verdana = font_of(L"Verdana", 24, DEFAULT_CHARSET);
    HFONT tahoma_hebrew = font_of(L"Tahoma", 24, HEBREW_CHARSET), tahoma_ansi = font_of(L"Tahoma", 24, ANSI_CHARSET);
    HFONT system_font = (HFONT)GetStockObject(SYSTEM_FONT), gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    struct { HFONT f; const char *name; } all[] = {{tahoma, "Tahoma"}, {dejavu, "DejaVu Sans"}, {segoe, "Segoe UI"}, {system_font, "System"}, {gui, "DEFAULT_GUI_FONT"},
                                                   {tahoma_hebrew, "Tahoma HEBREW_CHARSET"}, {tahoma_ansi, "Tahoma ANSI_CHARSET"}, {liberation, "Liberation Sans"}};
    (void)version;
    printf("GetVersion %08lx\n", GetVersion());
    if (argc > 3 && !strcmp(argv[2], "r1002")) {
        r1002(argv[3]);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "sj1002c")) {
        flagged1002(argv[0], argv[1], LINES1002 + LINES1002B, LINES1002 + LINES1002B + LINES1002C, "sj1002");
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "sj1002b")) {
        flagged1002(argv[0], argv[1], LINES1002, LINES1002 + LINES1002B, "sj1002");
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "sj1002")) {
        flagged1002(argv[0], argv[1], 0, LINES1002, "sj1002");
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "sj1012")) {
        flagged1002(argv[0], argv[1], 0, LINES1012, "sj1012");
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "r949")) {
        r949(argc - 3, argv + 3);
        flagged945(argv[0], argv[1], LINES945, LINES945 + LINES945B);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "r945")) {
        r945(argv[0], argv[1], argc > 3 ? argv[3] : 0, dejavu, liberation, tahoma);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "narrow60")) {
        flagged60(argv[0], argv[1], 2400, 3400);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "justify60")) {
        justify60(argv[0], argv[1], tahoma, dejavu, segoe);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "bidi60c")) {
        bidi60c();
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "bidi60b")) {
        bidi60b();
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "bidi60")) {
        bidi60();
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "seventh")) {
        seventh();
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "eighth")) {
        eighth(argv[0], argv[1], tahoma, dejavu, segoe);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "ninth")) {
        ninth(tahoma, dejavu, liberation);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "fourth")) {
        fourth(tahoma, dejavu, system_font, carlito);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "fifth")) {
        fifth(tahoma, dejavu, system_font, liberation);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "sixth")) {
        sixth();
        return 0;
    }
    for (int k = 0; k < 8; k++) {
        SelectObject(dc, all[k].f);
        font_props(all[k].name);
    }
    SelectObject(dc, calibri);
    opentype("Calibri");
    SelectObject(dc, carlito);
    opentype("Carlito");
    SelectObject(dc, segoe);
    fit("Segoe UI");
    SelectObject(dc, dejavu);
    fit("DejaVu Sans");
    /* Items of the format characters. */
    static const WCHAR *item_texts[] = {L"a \x2067" L"b\x2069 c", L"x\x2068\x05d0\x2069y", L"a\x2066\x05d0\x2069" L"b", L"\x05d0\x2067" L"a\x2069\x05d1", L"\x05d0\x2066" L"a\x2069\x05d1",
                                        L"\x05d0\x2067" L"1\x2069\x05d1", L"\x202e" L"abc\x202c", L"a\x202b" L"b\x202c" L"c", L"a\x200e" L"b", L"a\x200f" L"b", L"\x05d0\x061c" L"12",
                                        L"\x061c" L"12", L"a\x061c" L"12", L"\x202d\x05d0\x05d1\x202c", L"a\x202a" L"b\x202c" L"c", L"\x05d0\x202a\x05d1\x202c\x05d2", L"a\x200d" L"b",
                                        L"\x0633\x061c\x0633", L"\x0633\x200f\x0633", L"\x0633\x2067\x0633"};
    static const char *item_names[] = {"a RLI b PDI c", "x FSI alef PDI y", "a LRI alef PDI b", "alef RLI a PDI bet", "alef LRI a PDI bet", "alef RLI 1 PDI bet", "RLO abc PDF", "a RLE b PDF c",
                                       "a LRM b", "a RLM b", "alef ALM 12", "ALM 12", "a ALM 12", "LRO alef bet PDF", "a LRE b PDF c", "alef LRE bet PDF gimel", "a ZWJ b", "seen ALM seen",
                                       "seen RLM seen", "seen RLI seen"};
    for (int k = 0; k < 20; k++) {
        char what[96];
        for (int mode = 0; mode < 4; mode++) {
            SCRIPT_CONTROL control = {0};
            SCRIPT_STATE state = {0};
            control.fUseStandardBidi = mode == 2;
            state.uBidiLevel = mode == 3;
            sprintf(what, "%s (%s)", item_names[k], mode == 0 ? "no control" : mode == 1 ? "control" : mode == 2 ? "fUseStandardBidi" : "level 1");
            print_items(what, item_texts[k], mode ? &control : 0, mode ? &state : 0);
        }
        for (int f = 0; f < 4; f++) {
            SCRIPT_CONTROL control = {0};
            SCRIPT_STATE state = {0};
            SelectObject(dc, all[f].f);
            sprintf(what, "%s in %s", item_names[k], all[f].name);
            shape(what, item_texts[k], &control, &state, 0, 0);
        }
    }
    for (int f = 0; f < 8; f++) {
        SelectObject(dc, all[f].f);
        gdi_control(all[f].name);
        rtl_reading(all[f].name);
    }
    SelectObject(dc, system_font);
    {
        SCRIPT_CONTROL control = {0};
        SCRIPT_STATE state = {0};
        shape("Raster chain in System", L"Raster chain", 0, 0, 0, 0);
        shape("salam in System", L"\x0633\x0644\x0627\x0645", &control, &state, 0, 0);
        shape("zhe in System", L"\x0416", &control, &state, 0, 0);
    }
    for (int f = 0; f < 4; f++) {
        SelectObject(dc, all[f].f);
        placement(all[f].name);
    }
    misc(dejavu, tahoma, caladea, carlito, liberation, verdana);
    second(tahoma, dejavu, system_font, carlito);
    third(tahoma, dejavu, system_font, carlito);
    fourth(tahoma, dejavu, system_font, carlito);
    fifth(tahoma, dejavu, system_font, liberation);
    sixth();
    seventh();
    eighth(argv[0], argv[1], tahoma, dejavu, segoe);
    ninth(tahoma, dejavu, liberation);
    return 0;
}
