/* Characters a raster font lacks, call by call (#1290): for MS Sans
 * Serif, System, Courier, MS Serif, Fixedsys and Terminal, asked for with
 * six charsets, which font the mapper gives and, for wide strings of
 * Latin, Latin-1, Greek, Cyrillic, CJK, symbols and U+FFFD (and mixes of
 * them), what each text call draws and measures: the font's own glyph,
 * its default character, '?', or another font's glyph.
 *
 *     cl /nologo /W3 raster1290.c gdi32.lib user32.lib
 *     raster1290.exe > raster1290.txt
 *     raster1290.exe map1394 > map1394.txt
 *
 * Round map1394 (#1394) prints only:
 *   map "FACE" cs CHARSET h HEIGHT w WEIGHT i ITALIC prec OUTPRECISION
 *       q QUALITY got "FACE" tmcs N ptf N def N tm HEIGHT ASCENT INTERNAL
 *       AVE MAX wt WEIGHT it ITALIC info N csb HEX
 *       (the raster names, Small Fonts, Helv, Tms Rmn, a name no font has
 *        and no name at 19 charsets and four heights, then at five
 *        charsets bold, italic, four output precisions, four qualities)
 *
 * Round out1415 (#1415), `raster1290.exe out1415`, prints only:
 *   out "FACE" cs CHARSET h HEIGHT prec OUTPRECISION got "FACE" tmcs N
 *       ptf N tm HEIGHT ASCENT INTERNAL AVE MAX wt WEIGHT it ITALIC
 *       obj SIZEW SIZEA lf HEIGHT WIDTH ESC ORIENT WEIGHT ITALIC UNDERLINE
 *       STRIKE CHARSET OUTPREC CLIPPREC QUALITY PITCHFAMILY "FACE"
 *       a OUTPREC CLIPPREC QUALITY PITCHFAMILY "FACE"
 *       (19 names, raster, TrueType, vector and none, at ANSI, DEFAULT
 *        and EASTEUROPE charsets, lfHeight 0 and -11, lfOutPrecision 0 to
 *        10; lf is GetObjectW's LOGFONTW of the HFONT, a GetObjectA's)
 *   back ... (the same, the other fields at odd values)
 *   stock N obj SIZE lf ...   (GetObjectW of GetStockObject(10..17))
 *   ncm N lf ... / icon lf ... (SPI_GETNONCLIENTMETRICS' five fonts,
 *        SPI_GETICONTITLELOGFONT)
 *   enumof "FACE" then enum type N lf ... (EnumFontFamiliesExW at
 *        DEFAULT_CHARSET: each callback's LOGFONTW and font type)
 *
 * Round enum1427 (#1427), `raster1290.exe enum1427`, prints only:
 *   ex "FACE" cs CHARSET (EnumFontFamiliesExW), fam "FACE"
 *   (EnumFontFamiliesW), fonts "FACE" (EnumFontsW), then per callback
 *   e type N lf ... [full "FULL" style "STYLE"] [script "SCRIPT"]
 *       tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL AVE MAX WEIGHT ITALIC
 *       UNDERLINED STRUCK FIRST LAST DEFAULT BREAK PITCHFAMILY CHARSET
 *       OVERHANG [ntm FLAGS [SIZEEM CELLHEIGHT AVGWIDTH] [usb 4 x HEX
 *       csb 2 x HEX]], and ret RESULT calls N
 *   exa: EnumFontFamiliesExA's ENUMLOGFONTEXA for Arial
 *   stop N ret R / stopfam: the callback returns 0 on its Nth call, else R
 *   all cs N / allfam / allfonts: every family (an empty name, a NULL
 *       one): f type N "FACE" cs N wt N it N style "S" script "S"
 *
 * Round stock1425 (#1425), `raster1290.exe stock1425`, prints only, for
 * GetStockObject(10..17) but 15 selected into a screen DC, then (after
 * `memdc`) into a memory DC:
 *   real N got "FACE" tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL AVE MAX
 *       wt WEIGHT it ITALIC cs CHARSET ptf N ext CX CY x CX CY obj SIZE lf ...
 *       (GetTextFaceW, TEXTMETRICW, GetTextExtentPoint32W of
 *        "Hello, World" and "X", GetObjectW's LOGFONTW)
 *   copy N ... (the same of CreateFontIndirectW of the stock font's own
 *        LOGFONTW)
 *
 * Lines:
 *   cp ACP OEMCP
 *   font "FACE" cs CHARSET h HEIGHT got "FACE" tmcs N ptf N first N last N
 *        def N brk N tm HEIGHT ASCENT AVE MAX info N csb HEX
 *       (GetTextFaceW, TEXTMETRICW's charset, pitch and family, first,
 *        last, default and break characters, height, ascent, average and
 *        maximum width; GetTextCharsetInfo and its fsCsb[0])
 *   s NAME ext CX exex E1 .. En cw W1 .. Wn gi G1 .. Gn gcp CX dx D1 ..
 *        Dn gl G1 .. Gn
 *       (GetTextExtentPoint32W; GetTextExtentExPointW's extents;
 *        GetCharWidth32W of each code unit; GetGlyphIndicesW with
 *        GGI_MARK_NONEXISTING_GLYPHS; GetCharacterPlacementW (GCP_
 *        flags 0): its width, lpDx and lpGlyphs)
 *   c CALL NAME w WIDTH box L T R B cells CLASSES | same
 *       (the call's ink drawn at (X0, Y0) on white, black text, box
 *        relative to (X0, Y0); WIDTH what the call returns as the width
 *        where it does, else -; "same" when every pixel is TextOutW's;
 *        CLASSES one letter per code unit, its cell the columns
 *        GetTextExtentExPointW gives it, the cell's rows tmHeight:
 *        D the default character's pixels (tmDefaultChar drawn alone by
 *        TextOutA), Q '?''s, E empty, G grey pixels (an antialiased
 *        outline font), O other black pixels, then :HASH of the cell)
 *   CALL: tow TextOutW, etow ExtTextOutW, etowil ETO_IGNORELANGUAGE,
 *        etowgi ETO_GLYPH_INDEX of GetGlyphIndicesW's indices (missing
 *        ones 0xFFFF as given), dtw DrawTextW (w: DT_CALCRECT's width),
 *        ttow TabbedTextOutW (w: its extent)
 *   a NAME ext CX exex .. c toa box .. cells ..
 *       (the same for TextOutA and GetTextExtentExPointA of bytes)
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static const wchar_t *FACES[] = {L"MS Sans Serif", L"System", L"Courier", L"MS Serif", L"Fixedsys", L"Terminal"};
static const int CHARSETS[] = {ANSI_CHARSET, DEFAULT_CHARSET, GREEK_CHARSET, RUSSIAN_CHARSET, EASTEUROPE_CHARSET, OEM_CHARSET};
static const int HEIGHTS[] = {0, -11};

typedef struct {
    const char *name;
    const wchar_t *text;
} STR;

static const STR STRS[] = {
    {"latin", L"Ab cd"},
    {"latin1", L"A\x00E9 \x00F1\x00FC\x00FF"},
    {"greek", L"Ab \x03B1\x03B2\x03B3 cd"},
    {"cyrillic", L"Ab \x0436\x0438\x043B cd"},
    {"cjk", L"Ab \x6F22\x5B57 cd"},
    {"bullet", L"Ab \x2022\x20AC cd"},
    {"star", L"Ab \x2605\x2192 cd"},
    {"fffd", L"Ab \xFFFD cd"},
    {"onlygreek", L"\x03B1\x03B2\x03B3"},
    {"onlycyr", L"\x0436\x0438\x043B"},
    {"only", L"\x03B1\x0436\x6F22\x2605"},
    {"greekcjk", L"Ab \x03B1 \x6F22 cd"},
    {"cjkgreek", L"Ab \x6F22 \x03B1 cd"},
    {"greekstar", L"Ab \x03B1 \x2605 cd"},
    {"greekadjcjk", L"Ab \x03B1\x6F22 cd"},
    {"cjkadjgreek", L"\x6F22\x03B1 cd"},
    {"greekfirst", L"\x03B1 cd"},
    {"greekfffd", L"Ab \x03B1\xFFFD cd"},
};

typedef struct {
    const char *name;
    const char *bytes;
} ASTR;

static const ASTR ASTRS[] = {
    {"high", "A\x80\x95\xA4 \xC1\xE9\xFF"},
    {"cp1253", "A\xE1\xE2\xE3 d"},
    {"cp1251", "A\xE6\xE8\xEB d"},
};

#define DW 900
#define DH 120
#define X0 20
#define Y0 20
static DWORD *bits;
static DWORD tow_bits[DW * DH];
static DWORD def_bits[DW * DH];
static DWORD q_bits[DW * DH];
static int def_w, q_w, cell_h;

static void clear(void) {
    memset(bits, 0xFF, DW * DH * 4);
    GdiFlush();
}

static int black(DWORD p) {
    return (p & 0xFFFFFF) != 0xFFFFFF;
}

static void box(void) {
    int l = DW, t = DH, r = -1, b = -1;
    GdiFlush();
    for (int y = 0; y < DH; y++)
        for (int x = 0; x < DW; x++)
            if (black(bits[y * DW + x])) {
                if (x < l) l = x;
                if (x > r) r = x;
                if (y < t) t = y;
                if (y > b) b = y;
            }
    if (r < 0)
        printf(" box none");
    else
        printf(" box %d %d %d %d", l - X0, t - Y0, r + 1 - X0, b + 1 - Y0);
}

/* Whether the cell [x, x + w) of `bits` has the pixels of `ref`'s cell
 * at X0 of the same width. */
static int cell_is(const DWORD *ref, int ref_w, int x, int w) {
    if (w != ref_w)
        return 0;
    for (int y = Y0; y < Y0 + cell_h && y < DH; y++)
        for (int i = 0; i < w; i++)
            if (black(bits[y * DW + x + i]) != black(ref[y * DW + X0 + i]))
                return 0;
    return 1;
}

static void cells(const int *ext, int n) {
    printf(" cells ");
    int start = 0;
    unsigned hashes[64];
    for (int i = 0; i < n; i++) {
        int end = ext[i];
        int x = X0 + start, w = end - start;
        int any = 0, grey = 0;
        unsigned h = 2166136261u;
        for (int y = Y0; y < Y0 + cell_h && y < DH; y++)
            for (int c = 0; c < w; c++) {
                DWORD p = bits[y * DW + x + c] & 0xFFFFFF;
                if (p != 0xFFFFFF) {
                    any = 1;
                    if (p != 0)
                        grey = 1;
                    h = (h ^ (unsigned)((y - Y0) * 64 + c)) * 16777619u;
                }
            }
        hashes[i] = h;
        char k = !any ? 'E' : grey ? 'G' : cell_is(def_bits, def_w, x, w) ? 'D' : cell_is(q_bits, q_w, x, w) ? 'Q' : 'O';
        putchar(k);
        start = end;
    }
    for (int i = 0; i < n; i++)
        printf(":%04x", hashes[i] & 0xFFFF);
}

static void after(const char *call, const char *name, long w, const int *ext, int n, int compare) {
    GdiFlush();
    printf("c %s %s w ", call, name);
    if (w == -1)
        printf("-");
    else
        printf("%ld", w);
    box();
    if (compare && !memcmp(bits, tow_bits, sizeof tow_bits)) {
        printf(" same\n");
        return;
    }
    cells(ext, n);
    printf("\n");
}

static void wide(HDC dc, const STR *s) {
    const wchar_t *t = s->text;
    int n = (int)wcslen(t);
    SIZE size = {0}, ex_size = {0};
    INT ext[64] = {0};
    GetTextExtentPoint32W(dc, t, n, &size);
    GetTextExtentExPointW(dc, t, n, 0, NULL, ext, &ex_size);
    printf("s %s ext %ld exex", s->name, size.cx);
    for (int i = 0; i < n; i++)
        printf(" %d", ext[i]);
    printf(" cw");
    for (int i = 0; i < n; i++) {
        INT w = -1;
        if (!GetCharWidth32W(dc, t[i], t[i], &w))
            w = -1;
        printf(" %d", w);
    }
    WORD gi[64] = {0};
    DWORD got = GetGlyphIndicesW(dc, t, n, gi, GGI_MARK_NONEXISTING_GLYPHS);
    printf(" gi");
    if (got == GDI_ERROR)
        printf(" error");
    else
        for (int i = 0; i < n; i++)
            printf(" %d", gi[i]);
    GCP_RESULTSW r = {0};
    INT dx[64] = {0};
    WCHAR gl[64] = {0};
    r.lStructSize = sizeof r;
    r.lpDx = dx;
    r.lpGlyphs = gl;
    r.nGlyphs = 64;
    DWORD placed = GetCharacterPlacementW(dc, t, n, 0, &r, 0);
    printf(" gcp %lu dx", (unsigned long)LOWORD(placed));
    for (unsigned i = 0; i < r.nGlyphs && i < 64; i++)
        printf(" %d", dx[i]);
    printf(" gl");
    for (unsigned i = 0; i < r.nGlyphs && i < 64; i++)
        printf(" %d", gl[i]);
    printf("\n");

    clear();
    TextOutW(dc, X0, Y0, t, n);
    GdiFlush();
    memcpy(tow_bits, bits, sizeof tow_bits);
    after("tow", s->name, -1, ext, n, 0);

    clear();
    ExtTextOutW(dc, X0, Y0, 0, NULL, t, n, NULL);
    after("etow", s->name, -1, ext, n, 1);
    clear();
    ExtTextOutW(dc, X0, Y0, ETO_IGNORELANGUAGE, NULL, t, n, NULL);
    after("etowil", s->name, -1, ext, n, 1);
    if (got != GDI_ERROR) {
        clear();
        ExtTextOutW(dc, X0, Y0, ETO_GLYPH_INDEX, NULL, (LPCWSTR)gi, n, NULL);
        after("etowgi", s->name, -1, ext, n, 1);
    }
    RECT rc = {X0, Y0, DW, DH};
    clear();
    DrawTextW(dc, t, n, &rc, DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP | DT_LEFT | DT_TOP);
    RECT calc = {0, 0, 0, 0};
    DrawTextW(dc, t, n, &calc, DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT);
    after("dtw", s->name, calc.right - calc.left, ext, n, 1);
    clear();
    LONG tab = TabbedTextOutW(dc, X0, Y0, t, n, 0, NULL, 0);
    after("ttow", s->name, LOWORD(tab), ext, n, 1);
}

static void ansi(HDC dc, const ASTR *s) {
    int n = (int)strlen(s->bytes);
    SIZE size = {0}, ex_size = {0};
    INT ext[64] = {0};
    GetTextExtentPoint32A(dc, s->bytes, n, &size);
    GetTextExtentExPointA(dc, s->bytes, n, 0, NULL, ext, &ex_size);
    printf("a %s ext %ld exex", s->name, size.cx);
    for (int i = 0; i < n; i++)
        printf(" %d", ext[i]);
    printf(" cw");
    for (int i = 0; i < n; i++) {
        INT w = -1;
        UINT b = (unsigned char)s->bytes[i];
        if (!GetCharWidth32A(dc, b, b, &w))
            w = -1;
        printf(" %d", w);
    }
    printf("\n");
    clear();
    TextOutA(dc, X0, Y0, s->bytes, n);
    after("toa", s->name, -1, ext, n, 0);
}

static void reference(HDC dc, BYTE c, DWORD *into, int *w) {
    SIZE size = {0};
    clear();
    TextOutA(dc, X0, Y0, (LPCSTR)&c, 1);
    GdiFlush();
    memcpy(into, bits, sizeof tow_bits);
    GetTextExtentPoint32A(dc, (LPCSTR)&c, 1, &size);
    *w = size.cx;
}

/* `raster1290.exe chars`: which characters a raster font links. For
 * each sample code point C, in System and MS Sans Serif with no height:
 *   x HEX alone W CLASS:HASH with A CLASS W
 * (C's advance and its cell in TextOutW of "Ab C cd"; then, in TextOutW
 * of "Ab \x03B1 C cd", the class and advance of the alpha: D when C
 * leaves the line unlinked, G when it makes GDI link it.) */
static const unsigned SAMPLES[] = {
    0x0100, 0x0105, 0x0141, 0x017C, 0x0192, 0x0218, 0x0250, 0x02BC, 0x02D8, 0x0301, 0x0386, 0x0391, 0x03C9,
    0x0401, 0x0490, 0x0531, 0x05D0, 0x0627, 0x0905, 0x0E01, 0x10D0, 0x1E00, 0x1EA0, 0x2002, 0x2010, 0x2015,
    0x2021, 0x2032, 0x2044, 0x207F, 0x20A9, 0x20AA, 0x2103, 0x2116, 0x2122, 0x2153, 0x2160, 0x2190, 0x21D2,
    0x2200, 0x221E, 0x2260, 0x2264, 0x2302, 0x2460, 0x2500, 0x2550, 0x2591, 0x25A0, 0x25CF, 0x2640, 0x2660,
    0x266A, 0x2713, 0x3000, 0x3001, 0x3042, 0x30A2, 0x3131, 0x4E00, 0xAC00, 0xE000, 0xF8FF, 0xF900, 0xFB01,
    0xFE30, 0xFF01, 0xFF21, 0xFF61, 0xFFE5, 0xFFFD, 0x1F600,
};

static int chars_cell(HDC dc, const wchar_t *t, int n, int from, int at, unsigned *hash, char *k) {
    INT ext[16] = {0};
    SIZE size;
    GetTextExtentExPointW(dc, t, n, 0, NULL, ext, &size);
    clear();
    TextOutW(dc, X0, Y0, t, n);
    GdiFlush();
    int start = from ? ext[from - 1] : 0, w = ext[at] - start, x = X0 + start;
    int any = 0, grey = 0;
    unsigned h = 2166136261u;
    for (int y = Y0; y < Y0 + cell_h && y < DH; y++)
        for (int c = 0; c < w; c++) {
            DWORD p = bits[y * DW + x + c] & 0xFFFFFF;
            if (p != 0xFFFFFF) {
                any = 1;
                if (p != 0)
                    grey = 1;
                h = (h ^ (unsigned)((y - Y0) * 64 + c)) * 16777619u;
            }
        }
    *hash = h & 0xFFFF;
    *k = !any ? 'E' : grey ? 'G' : cell_is(def_bits, def_w, x, w) ? 'D' : cell_is(q_bits, q_w, x, w) ? 'Q' : 'O';
    return w;
}

static void chars(HDC dc) {
    static const wchar_t *faces[] = {L"System", L"MS Sans Serif"};
    for (int f = 0; f < 2; f++) {
        LOGFONTW lf = {0};
        lf.lfWeight = 400;
        lf.lfCharSet = DEFAULT_CHARSET;
        wcscpy(lf.lfFaceName, faces[f]);
        HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
        TEXTMETRICW tm;
        TEXTMETRICA tma;
        GetTextMetricsW(dc, &tm);
        GetTextMetricsA(dc, &tma);
        cell_h = tm.tmHeight;
        reference(dc, tma.tmDefaultChar, def_bits, &def_w);
        reference(dc, '?', q_bits, &q_w);
        printf("font \"%ls\" def %d\n", faces[f], tm.tmDefaultChar);
        for (int i = 0; i < (int)(sizeof SAMPLES / sizeof SAMPLES[0]); i++) {
            unsigned cp = SAMPLES[i];
            wchar_t c[2];
            int m = 1;
            if (cp > 0xFFFF) {
                c[0] = (wchar_t)(0xD800 + ((cp - 0x10000) >> 10));
                c[1] = (wchar_t)(0xDC00 + ((cp - 0x10000) & 0x3FF));
                m = 2;
            } else
                c[0] = (wchar_t)cp;
            wchar_t a[16], b[16];
            int n = 0;
            a[n++] = 'A'; a[n++] = 'b'; a[n++] = ' ';
            for (int j = 0; j < m; j++) a[n++] = c[j];
            a[n++] = ' '; a[n++] = 'c'; a[n++] = 'd';
            int nb = 0;
            b[nb++] = 'A'; b[nb++] = 'b'; b[nb++] = ' '; b[nb++] = 0x03B1; b[nb++] = ' ';
            for (int j = 0; j < m; j++) b[nb++] = c[j];
            b[nb++] = ' '; b[nb++] = 'c'; b[nb++] = 'd';
            unsigned h1, h2;
            char k1, k2;
            /* (A pair's cell is both its units'.) */
            int w1 = chars_cell(dc, a, n, 3, 3 + m - 1, &h1, &k1);
            int w2 = chars_cell(dc, b, nb, 3, 3, &h2, &k2);
            printf("x %04X alone %d %c:%04x with A %c %d\n", cp, w1, k1, h1, k2, w2);
        }
        DeleteObject(SelectObject(dc, old));
    }
}

/* `raster1290.exe scan`: every code point C (surrogates as pairs) in
 * GetTextExtentExPointW of "\x03B1C" in System and MS Sans Serif with no
 * height, whether the alpha's advance is the default character's (the
 * line not linked) or not (C makes GDI link it):
 *   font "FACE" alpha ALONE
 *   t FIRST LAST       (hex: a run of code points that link the line)
 */
static void scan(HDC dc) {
    static const wchar_t *faces[] = {L"System", L"MS Sans Serif"};
    for (int f = 0; f < 2; f++) {
        LOGFONTW lf = {0};
        lf.lfWeight = 400;
        lf.lfCharSet = DEFAULT_CHARSET;
        wcscpy(lf.lfFaceName, faces[f]);
        HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
        wchar_t t[3] = {0x03B1, 0, 0};
        INT ext[3];
        SIZE size;
        GetTextExtentExPointW(dc, t, 1, 0, NULL, ext, &size);
        int alone = ext[0];
        printf("font \"%ls\" alpha %d\n", faces[f], alone);
        long first = -1;
        for (unsigned cp = 0; cp <= 0x110000; cp++) {
            int linked = 0;
            if (cp < 0x110000 && (cp < 0xD800 || cp > 0xDFFF)) {
                int n = 2;
                if (cp > 0xFFFF) {
                    t[1] = (wchar_t)(0xD800 + ((cp - 0x10000) >> 10));
                    t[2] = (wchar_t)(0xDC00 + ((cp - 0x10000) & 0x3FF));
                    n = 3;
                } else
                    t[1] = (wchar_t)cp;
                GetTextExtentExPointW(dc, t, n, 0, NULL, ext, &size);
                linked = ext[0] != alone;
            }
            if (linked && first < 0)
                first = (long)cp;
            if (!linked && first >= 0) {
                printf("t %04lX %04X\n", (unsigned long)first, cp - 1);
                first = -1;
            }
        }
        DeleteObject(SelectObject(dc, old));
    }
}

/* Round map1394: the face the mapper gives each raster name (and a name
 * no font has) at every charset and four heights, then at a few charsets
 * bold, italic, and with other output precisions and qualities. */
static void map_line(HDC dc, const wchar_t *face, int cs, int h, int weight, int italic, int prec, int qual) {
    LOGFONTW lf = {0};
    lf.lfHeight = h;
    lf.lfWeight = weight;
    lf.lfItalic = (BYTE)italic;
    lf.lfCharSet = (BYTE)cs;
    lf.lfOutPrecision = (BYTE)prec;
    lf.lfQuality = (BYTE)qual;
    wcscpy(lf.lfFaceName, face);
    HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
    WCHAR got[LF_FACESIZE] = {0};
    GetTextFaceW(dc, LF_FACESIZE, got);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    FONTSIGNATURE fs = {0};
    int info = GetTextCharsetInfo(dc, &fs, 0);
    printf("map \"%ls\" cs %d h %d w %d i %d prec %d q %d got \"%ls\" tmcs %d ptf %d def %d tm %ld %ld %ld %ld %ld wt %ld it %d info %d csb %08lx\n",
           face, cs, h, weight, italic, prec, qual, got, tm.tmCharSet, tm.tmPitchAndFamily, tm.tmDefaultChar, tm.tmHeight,
           tm.tmAscent, tm.tmInternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmWeight, tm.tmItalic, info,
           (unsigned long)fs.fsCsb[0]);
    DeleteObject(SelectObject(dc, old));
}

static void map1394(HDC dc) {
    static const wchar_t *faces[] = {L"MS Sans Serif", L"System", L"Courier", L"MS Serif", L"Fixedsys", L"Terminal", L"Small Fonts", L"Helv", L"Tms Rmn", L"No Such Face", L""};
    static const int all[] = {0, 1, 2, 77, 128, 129, 130, 134, 136, 161, 162, 163, 177, 178, 186, 204, 222, 238, 255};
    static const int heights[] = {0, -11, -13, -16};
    static const int some[] = {0, 1, 161, 238, 255};
    static const int precs[] = {OUT_RASTER_PRECIS, OUT_TT_PRECIS, OUT_DEVICE_PRECIS, OUT_TT_ONLY_PRECIS};
    static const int quals[] = {NONANTIALIASED_QUALITY, ANTIALIASED_QUALITY, PROOF_QUALITY, CLEARTYPE_QUALITY};
    for (int f = 0; f < (int)(sizeof faces / sizeof faces[0]); f++) {
        for (int c = 0; c < (int)(sizeof all / sizeof all[0]); c++)
            for (int h = 0; h < (int)(sizeof heights / sizeof heights[0]); h++)
                map_line(dc, faces[f], all[c], heights[h], 400, 0, 0, 0);
        for (int c = 0; c < (int)(sizeof some / sizeof some[0]); c++) {
            map_line(dc, faces[f], some[c], -11, 700, 0, 0, 0);
            map_line(dc, faces[f], some[c], -11, 400, 1, 0, 0);
            for (int p = 0; p < (int)(sizeof precs / sizeof precs[0]); p++)
                map_line(dc, faces[f], some[c], -11, 400, 0, precs[p], 0);
            for (int q = 0; q < (int)(sizeof quals / sizeof quals[0]); q++)
                map_line(dc, faces[f], some[c], -11, 400, 0, 0, quals[q]);
        }
    }
}

/* Round out1415: a LOGFONT's every byte field as GetObjectW gives it
 * back, and what each output precision maps a name to. */
static void print_lf(const LOGFONTW *lf) {
    printf("lf %ld %ld %ld %ld %ld %d %d %d %d %d %d %d %d \"%ls\"", lf->lfHeight, lf->lfWidth, lf->lfEscapement, lf->lfOrientation,
           lf->lfWeight, lf->lfItalic, lf->lfUnderline, lf->lfStrikeOut, lf->lfCharSet, lf->lfOutPrecision, lf->lfClipPrecision,
           lf->lfQuality, lf->lfPitchAndFamily, lf->lfFaceName);
}

static void out_line(HDC dc, const char *tag, const LOGFONTW *asked) {
    HFONT font = CreateFontIndirectW(asked);
    HGDIOBJ old = SelectObject(dc, font);
    WCHAR got[LF_FACESIZE] = {0};
    GetTextFaceW(dc, LF_FACESIZE, got);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    LOGFONTW back = {0};
    int size = GetObjectW(font, sizeof back, &back);
    LOGFONTA back_a = {0};
    int size_a = GetObjectA(font, sizeof back_a, &back_a);
    printf("%s \"%ls\" cs %d h %ld prec %d got \"%ls\" tmcs %d ptf %d tm %ld %ld %ld %ld %ld wt %ld it %d obj %d %d ", tag, asked->lfFaceName,
           asked->lfCharSet, asked->lfHeight, asked->lfOutPrecision, got, tm.tmCharSet, tm.tmPitchAndFamily, tm.tmHeight, tm.tmAscent,
           tm.tmInternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmWeight, tm.tmItalic, size, size_a);
    print_lf(&back);
    printf(" a %d %d %d %d \"%s\"\n", back_a.lfOutPrecision, back_a.lfClipPrecision, back_a.lfQuality, back_a.lfPitchAndFamily,
           back_a.lfFaceName);
    DeleteObject(SelectObject(dc, old));
}

static int CALLBACK enum_proc(const LOGFONTW *lf, const TEXTMETRICW *tm, DWORD type, LPARAM seen) {
    (void)tm;
    printf("enum type %lu ", type);
    print_lf(lf);
    printf("\n");
    (void)seen;
    return 1;
}

static void out1415(HDC dc) {
    static const wchar_t *faces[] = {L"MS Sans Serif", L"System", L"Courier", L"MS Serif", L"Fixedsys", L"Terminal", L"Small Fonts",
                                     L"Helv", L"Tms Rmn", L"Arial", L"Times New Roman", L"Courier New", L"Tahoma", L"MS Shell Dlg",
                                     L"Modern", L"Roman", L"Script", L"No Such Face", L""};
    static const int charsets[] = {ANSI_CHARSET, DEFAULT_CHARSET, EASTEUROPE_CHARSET};
    static const int heights[] = {0, -11};
    for (int f = 0; f < (int)(sizeof faces / sizeof faces[0]); f++)
        for (int c = 0; c < 3; c++)
            for (int h = 0; h < 2; h++)
                for (int p = 0; p <= 10; p++) {
                    LOGFONTW lf = {0};
                    lf.lfHeight = heights[h];
                    lf.lfWeight = 400;
                    lf.lfCharSet = (BYTE)charsets[c];
                    lf.lfOutPrecision = (BYTE)p;
                    wcscpy(lf.lfFaceName, faces[f]);
                    out_line(dc, "out", &lf);
                }
    /* Odd values of the other fields, read back. */
    static const int odd[][9] = {
        {450, 900, 1, 1, 1, 3, 2, 5, 0x31},   {0, 900, 2, 255, 7, 7, 0x10, 6, 0x22}, {900, 0, 0, 0, 0, 10, 0x40, 4, 0x12},
        {0, 0, 0, 0, 0, 11, 0x80, 7, 0xFF},   {0, 0, 0, 0, 0, 255, 0xFF, 255, 0x03}, {0, 0, 0, 0, 0, 8, 3, 1, 0x42},
        {0, 0, 0, 0, 0, 9, 1, 2, 0x50},
    };
    static const wchar_t *back_faces[] = {L"MS Sans Serif", L"Arial", L"No Such Face"};
    for (int f = 0; f < 3; f++)
        for (int o = 0; o < (int)(sizeof odd / sizeof odd[0]); o++) {
            LOGFONTW lf = {0};
            lf.lfHeight = -13;
            lf.lfWidth = 5;
            lf.lfEscapement = odd[o][0];
            lf.lfOrientation = odd[o][1];
            lf.lfWeight = 700;
            lf.lfItalic = (BYTE)odd[o][2];
            lf.lfUnderline = (BYTE)odd[o][3];
            lf.lfStrikeOut = (BYTE)odd[o][4];
            lf.lfOutPrecision = (BYTE)odd[o][5];
            lf.lfClipPrecision = (BYTE)odd[o][6];
            lf.lfQuality = (BYTE)odd[o][7];
            lf.lfPitchAndFamily = (BYTE)odd[o][8];
            wcscpy(lf.lfFaceName, back_faces[f]);
            out_line(dc, "back", &lf);
        }
    for (int s = 10; s <= 17; s++) {
        LOGFONTW lf = {0};
        int size = GetObjectW(GetStockObject(s), sizeof lf, &lf);
        printf("stock %d obj %d ", s, size);
        print_lf(&lf);
        printf("\n");
    }
    NONCLIENTMETRICSW ncm = {0};
    ncm.cbSize = sizeof ncm;
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
    const LOGFONTW *nc[] = {&ncm.lfCaptionFont, &ncm.lfSmCaptionFont, &ncm.lfMenuFont, &ncm.lfStatusFont, &ncm.lfMessageFont};
    for (int i = 0; i < 5; i++) {
        printf("ncm %d ", i);
        print_lf(nc[i]);
        printf("\n");
    }
    LOGFONTW icon = {0};
    SystemParametersInfoW(SPI_GETICONTITLELOGFONT, sizeof icon, &icon, 0);
    printf("icon ");
    print_lf(&icon);
    printf("\n");
    static const wchar_t *enum_faces[] = {L"Arial", L"Courier New", L"MS Sans Serif", L"Times New Roman", L"System", L"Wingdings",
                                          L"Terminal", L"Courier", L"Modern", L"Small Fonts", L"Fixedsys"};
    for (int f = 0; f < (int)(sizeof enum_faces / sizeof enum_faces[0]); f++) {
        LOGFONTW lf = {0};
        lf.lfCharSet = DEFAULT_CHARSET;
        wcscpy(lf.lfFaceName, enum_faces[f]);
        printf("enumof \"%ls\"\n", enum_faces[f]);
        EnumFontFamiliesExW(dc, &lf, enum_proc, 0, 0);
    }
}

/* Round enum1427 (#1427): what each enumeration call gives back, callback
 * by callback. The callback's lparam says which structures it gets. */
typedef struct {
    int kind; /* 0 EnumFontFamiliesExW, 1 EnumFontFamiliesW, 2 EnumFontsW, 3 all-families (short lines) */
    int calls;
    int stop_after; /* return 0 on this callback (1-based), else return `ret` */
    int ret;
} ENUMCTX;

static int CALLBACK enum1427_proc(const LOGFONTW *lf, const TEXTMETRICW *tm, DWORD type, LPARAM param) {
    ENUMCTX *c = (ENUMCTX *)param;
    c->calls++;
    if (c->kind >= 3) {
        /* 3 EnumFontFamiliesExW, 4 EnumFontFamiliesW, 5 EnumFontsW. */
        const ENUMLOGFONTEXW *elf = (const ENUMLOGFONTEXW *)lf;
        printf("f type %lu \"", type);
        for (const wchar_t *p = lf->lfFaceName; *p; p++)
            printf(*p < 0x80 ? "%c" : "\\u%04x", *p);
        printf("\" cs %d wt %ld it %d h %ld w %ld", lf->lfCharSet, lf->lfWeight, lf->lfItalic, lf->lfHeight, lf->lfWidth);
        if (c->kind <= 4) {
            printf(" style \"");
            for (const wchar_t *p = elf->elfStyle; *p && p < elf->elfStyle + LF_FACESIZE; p++)
                printf(*p < 0x80 ? "%c" : "\\u%04x", *p);
            printf("\"");
        }
        if (c->kind == 3) {
            printf(" script \"");
            for (const wchar_t *p = elf->elfScript; *p && p < elf->elfScript + LF_FACESIZE; p++)
                printf(*p < 0x80 ? "%c" : "\\u%04x", *p);
            printf("\"");
        }
        printf("\n");
    } else {
        printf("e type %lu ", type);
        print_lf(lf);
        if (c->kind <= 1) {
            const ENUMLOGFONTW *elf = (const ENUMLOGFONTW *)lf;
            printf(" full \"%ls\" style \"%ls\"", elf->elfFullName, elf->elfStyle);
        }
        if (c->kind == 0)
            printf(" script \"%ls\"", ((const ENUMLOGFONTEXW *)lf)->elfScript);
        printf(" tm %ld %ld %ld %ld %ld %ld %ld %ld %d %d %d %d %d %d %d %d %d %d", tm->tmHeight, tm->tmAscent, tm->tmDescent,
               tm->tmInternalLeading, tm->tmExternalLeading, tm->tmAveCharWidth, tm->tmMaxCharWidth, tm->tmWeight, tm->tmItalic,
               tm->tmUnderlined, tm->tmStruckOut, tm->tmFirstChar, tm->tmLastChar, tm->tmDefaultChar, tm->tmBreakChar,
               tm->tmPitchAndFamily, tm->tmCharSet, (int)tm->tmOverhang);
        if (c->kind <= 1 && (type & TRUETYPE_FONTTYPE)) {
            const NEWTEXTMETRICEXW *n = (const NEWTEXTMETRICEXW *)tm;
            printf(" ntm %08lx %u %u %u", n->ntmTm.ntmFlags, n->ntmTm.ntmSizeEM, n->ntmTm.ntmCellHeight, n->ntmTm.ntmAvgWidth);
            if (c->kind == 0)
                printf(" usb %08lx %08lx %08lx %08lx csb %08lx %08lx", n->ntmFontSig.fsUsb[0], n->ntmFontSig.fsUsb[1], n->ntmFontSig.fsUsb[2],
                       n->ntmFontSig.fsUsb[3], n->ntmFontSig.fsCsb[0], n->ntmFontSig.fsCsb[1]);
        } else if (c->kind <= 1) {
            const NEWTEXTMETRICW *n = (const NEWTEXTMETRICW *)tm;
            printf(" ntm %08lx", n->ntmFlags);
        }
        printf("\n");
    }
    if (c->stop_after && c->calls == c->stop_after)
        return 0;
    return c->ret;
}

static int CALLBACK enum1427_a(const LOGFONTA *lf, const TEXTMETRICA *tm, DWORD type, LPARAM param) {
    ENUMCTX *c = (ENUMCTX *)param;
    const ENUMLOGFONTEXA *elf = (const ENUMLOGFONTEXA *)lf;
    c->calls++;
    printf("ea type %lu \"%s\" cs %d wt %ld full \"%s\" style \"%s\" script \"%s\" tm %ld %ld\n", type, lf->lfFaceName, lf->lfCharSet,
           lf->lfWeight, (const char *)elf->elfFullName, (const char *)elf->elfStyle, (const char *)elf->elfScript, tm->tmHeight,
           tm->tmAveCharWidth);
    return 1;
}

static void enum1427(HDC dc) {
    static const wchar_t *faces[] = {L"Arial", L"Tahoma", L"Segoe UI", L"Courier New", L"Times New Roman", L"Microsoft Sans Serif",
                                     L"Symbol", L"Marlett", L"Wingdings", L"Webdings", L"MS Shell Dlg", L"MS Shell Dlg 2", L"MS Sans Serif",
                                     L"System", L"Terminal", L"Fixedsys", L"Courier", L"Modern", L"Calibri", L"Consolas",
                                     L"Segoe UI Symbol", L"Lucida Console", L"Verdana", L"Georgia", L"No Such Face"};
    static const int charsets[] = {DEFAULT_CHARSET, ANSI_CHARSET, SYMBOL_CHARSET, OEM_CHARSET, RUSSIAN_CHARSET};
    for (int f = 0; f < (int)(sizeof faces / sizeof faces[0]); f++) {
        for (int s = 0; s < (int)(sizeof charsets / sizeof charsets[0]); s++) {
            LOGFONTW lf = {0};
            lf.lfCharSet = (BYTE)charsets[s];
            wcscpy(lf.lfFaceName, faces[f]);
            ENUMCTX c = {0, 0, 0, 1};
            printf("ex \"%ls\" cs %d\n", faces[f], charsets[s]);
            int r = EnumFontFamiliesExW(dc, &lf, (FONTENUMPROCW)enum1427_proc, (LPARAM)&c, 0);
            printf("ret %d calls %d\n", r, c.calls);
        }
        ENUMCTX c = {1, 0, 0, 1};
        printf("fam \"%ls\"\n", faces[f]);
        int r = EnumFontFamiliesW(dc, faces[f], (FONTENUMPROCW)enum1427_proc, (LPARAM)&c);
        printf("ret %d calls %d\n", r, c.calls);
        ENUMCTX d = {2, 0, 0, 1};
        printf("fonts \"%ls\"\n", faces[f]);
        r = EnumFontsW(dc, faces[f], (FONTENUMPROCW)enum1427_proc, (LPARAM)&d);
        printf("ret %d calls %d\n", r, d.calls);
    }
    /* The other Windows names OTW has a font standing in for: each style
     * and charset, and whether it is enumerated at OEM_CHARSET. */
    static const wchar_t *more[] = {L"Calibri Light", L"Cambria", L"Cambria Math", L"Segoe UI Light", L"Segoe UI Semilight",
                                    L"Segoe UI Semibold", L"Segoe UI Black", L"Trebuchet MS", L"Lucida Sans Unicode", L"Segoe UI Emoji",
                                    L"MS Gothic", L"MS PGothic", L"MS UI Gothic", L"MS Mincho", L"MS PMincho", L"Meiryo", L"Meiryo UI",
                                    L"Yu Gothic", L"Yu Gothic UI", L"Yu Mincho", L"SimSun", L"NSimSun", L"SimHei", L"Microsoft YaHei",
                                    L"Microsoft YaHei UI", L"DengXian", L"PMingLiU", L"MingLiU", L"Microsoft JhengHei",
                                    L"Microsoft JhengHei UI", L"Malgun Gothic", L"Gulim", L"Dotum", L"Batang", L"Segoe Fluent Icons",
                                    L"Segoe MDL2 Assets", L"Roman", L"Script", L"Small Fonts", L"MS Serif", L"Helv", L"Tms Rmn"};
    static const int more_cs[] = {DEFAULT_CHARSET, OEM_CHARSET};
    for (int f = 0; f < (int)(sizeof more / sizeof more[0]); f++)
        for (int s = 0; s < 2; s++) {
            LOGFONTW lf = {0};
            lf.lfCharSet = (BYTE)more_cs[s];
            wcscpy(lf.lfFaceName, more[f]);
            ENUMCTX c = {0, 0, 0, 1};
            printf("ex \"%ls\" cs %d\n", more[f], more_cs[s]);
            int r = EnumFontFamiliesExW(dc, &lf, (FONTENUMPROCW)enum1427_proc, (LPARAM)&c, 0);
            printf("ret %d calls %d\n", r, c.calls);
        }
    /* The A call's ENUMLOGFONTEXA. */
    {
        LOGFONTA lf = {0};
        lf.lfCharSet = DEFAULT_CHARSET;
        strcpy(lf.lfFaceName, "Arial");
        ENUMCTX c = {0, 0, 0, 1};
        printf("exa \"Arial\" cs 1\n");
        int r = EnumFontFamiliesExA(dc, &lf, (FONTENUMPROCA)enum1427_a, (LPARAM)&c, 0);
        printf("ret %d calls %d\n", r, c.calls);
    }
    /* What the callback's return value does. */
    static const int stops[][2] = {{1, 1}, {3, 1}, {0, 7}, {0, -1}, {0, 0}};
    for (int k = 0; k < 5; k++) {
        LOGFONTW lf = {0};
        lf.lfCharSet = DEFAULT_CHARSET;
        wcscpy(lf.lfFaceName, L"Arial");
        ENUMCTX c = {3, 0, stops[k][0], stops[k][1]};
        printf("stop %d ret %d\n", stops[k][0], stops[k][1]);
        int r = EnumFontFamiliesExW(dc, &lf, (FONTENUMPROCW)enum1427_proc, (LPARAM)&c, 0);
        printf("ret %d calls %d\n", r, c.calls);
        ENUMCTX d = {4, 0, stops[k][0], stops[k][1]};
        printf("stopfam %d ret %d\n", stops[k][0], stops[k][1]);
        r = EnumFontFamiliesW(dc, L"Arial", (FONTENUMPROCW)enum1427_proc, (LPARAM)&d);
        printf("ret %d calls %d\n", r, d.calls);
    }
    /* Every family: an empty name at four charsets, a NULL name to the
     * older calls. */
    static const int all_cs[] = {DEFAULT_CHARSET, ANSI_CHARSET, SYMBOL_CHARSET, OEM_CHARSET};
    for (int s = 0; s < 4; s++) {
        LOGFONTW lf = {0};
        lf.lfCharSet = (BYTE)all_cs[s];
        ENUMCTX c = {3, 0, 0, 1};
        printf("all cs %d\n", all_cs[s]);
        int r = EnumFontFamiliesExW(dc, &lf, (FONTENUMPROCW)enum1427_proc, (LPARAM)&c, 0);
        printf("ret %d calls %d\n", r, c.calls);
    }
    ENUMCTX c = {4, 0, 0, 1};
    printf("allfam\n");
    int r = EnumFontFamiliesW(dc, NULL, (FONTENUMPROCW)enum1427_proc, (LPARAM)&c);
    printf("ret %d calls %d\n", r, c.calls);
    ENUMCTX d = {5, 0, 0, 1};
    printf("allfonts\n");
    r = EnumFontsW(dc, NULL, (FONTENUMPROCW)enum1427_proc, (LPARAM)&d);
    printf("ret %d calls %d\n", r, d.calls);
}

/* Round stock1425: what each stock font realizes to on a screen DC, and
 * what a font created from its own LOGFONT realizes to. */
static void stock_tm(HDC dc, const char *tag, int s, HFONT font) {
    HGDIOBJ old = SelectObject(dc, font);
    WCHAR got[LF_FACESIZE] = {0};
    GetTextFaceW(dc, LF_FACESIZE, got);
    TEXTMETRICW tm = {0};
    GetTextMetricsW(dc, &tm);
    SIZE hello = {0}, x = {0};
    GetTextExtentPoint32W(dc, L"Hello, World", 12, &hello);
    GetTextExtentPoint32W(dc, L"X", 1, &x);
    LOGFONTW lf = {0};
    int size = GetObjectW(font, sizeof lf, &lf);
    printf("%s %d got \"%ls\" tm %ld %ld %ld %ld %ld %ld %ld wt %ld it %d cs %d ptf %d ext %ld %ld x %ld %ld obj %d ", tag, s, got,
           tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth,
           tm.tmWeight, tm.tmItalic, tm.tmCharSet, tm.tmPitchAndFamily, hello.cx, hello.cy, x.cx, x.cy, size);
    print_lf(&lf);
    printf("\n");
    SelectObject(dc, old);
}

static void stock1425(HDC dc) {
    for (int s = 10; s <= 17; s++) {
        HFONT stock = (HFONT)GetStockObject(s);
        if (s == 15)
            continue; /* DEFAULT_PALETTE */
        stock_tm(dc, "real", s, stock);
        LOGFONTW lf = {0};
        GetObjectW(stock, sizeof lf, &lf);
        HFONT copy = CreateFontIndirectW(&lf);
        stock_tm(dc, "copy", s, copy);
        DeleteObject(copy);
    }
}

static void def1395(HDC dc);
static void fix1455(HDC dc);
static void fix1455b(HDC dc);

int main(int argc, char **argv) {
    HDC screen = GetDC(NULL);
    if (argc > 1 && !strcmp(argv[1], "stock1425")) {
        printf("cp %u %u\n", GetACP(), GetOEMCP());
        stock1425(screen);
        HDC mem = CreateCompatibleDC(screen);
        printf("memdc\n");
        stock1425(mem);
        DeleteDC(mem);
        ReleaseDC(NULL, screen);
        return 0;
    }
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
    printf("cp %u %u\n", GetACP(), GetOEMCP());
    if (argc > 1 && !strcmp(argv[1], "chars")) {
        chars(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "scan")) {
        scan(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "map1394")) {
        map1394(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "out1415")) {
        out1415(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "enum1427")) {
        enum1427(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "def1395")) {
        def1395(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "fix1455")) {
        fix1455(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "fix1455b")) {
        fix1455b(dc);
        return 0;
    }

    for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++)
        for (int c = 0; c < (int)(sizeof CHARSETS / sizeof CHARSETS[0]); c++)
            for (int h = 0; h < (int)(sizeof HEIGHTS / sizeof HEIGHTS[0]); h++) {
                LOGFONTW lf = {0};
                lf.lfHeight = HEIGHTS[h];
                lf.lfWeight = 400;
                lf.lfCharSet = (BYTE)CHARSETS[c];
                wcscpy(lf.lfFaceName, FACES[f]);
                HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
                WCHAR got[LF_FACESIZE] = {0};
                GetTextFaceW(dc, LF_FACESIZE, got);
                TEXTMETRICW tm;
                TEXTMETRICA tma;
                GetTextMetricsW(dc, &tm);
                GetTextMetricsA(dc, &tma);
                FONTSIGNATURE fs = {0};
                int info = GetTextCharsetInfo(dc, &fs, 0);
                printf("font \"%ls\" cs %d h %d got \"%ls\" tmcs %d ptf %d first %d last %d def %d brk %d tm %ld %ld %ld %ld info %d csb %08lx\n",
                       FACES[f], CHARSETS[c], HEIGHTS[h], got, tm.tmCharSet, tm.tmPitchAndFamily, tm.tmFirstChar, tm.tmLastChar,
                       tm.tmDefaultChar, tm.tmBreakChar, tm.tmHeight, tm.tmAscent, tm.tmAveCharWidth, tm.tmMaxCharWidth, info,
                       (unsigned long)fs.fsCsb[0]);
                cell_h = tm.tmHeight;
                reference(dc, tma.tmDefaultChar, def_bits, &def_w);
                reference(dc, '?', q_bits, &q_w);
                for (int s = 0; s < (int)(sizeof STRS / sizeof STRS[0]); s++)
                    wide(dc, &STRS[s]);
                for (int s = 0; s < (int)(sizeof ASTRS / sizeof ASTRS[0]); s++)
                    ansi(dc, &ASTRS[s]);
                DeleteObject(SelectObject(dc, old));
            }
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}

/* Round def1395 (#1395), `raster1290.exe def1395`: each raster face's
 * default character at cell heights 0 and 8 to 58 (lfHeight positive:
 * the cell), MS Sans Serif regular and bold:
 *   d "FACE" wt WEIGHT h H tm HEIGHT ASCENT AVE MAX OVERHANG
 *       a FIRST LAST DEFAULT BREAK (TEXTMETRICA)
 *       w FIRST LAST DEFAULT BREAK (TEXTMETRICW)
 *       cwa W80 W81 W95 WDEF (GetCharWidthA of 0x80, 0x81, 0x95 and
 *        TEXTMETRICA's tmDefaultChar)
 *       cww W0081 W2022 W20AC W03B1 (GetCharWidth32W)
 *       def box L T R B | none (TextOutA of tmDefaultChar alone, its ink
 *        box from the origin), x95, x81, x80 the same of those bytes,
 *       wa box (TextOutW of U+03B1 alone)
 *       same FLAGS (bytes 0x7F to 0xA0: D where TextOutA of the byte
 *        has the default character's width and pixels, . where not) */
static void def1395(HDC dc) {
    static const wchar_t *faces[] = {L"MS Sans Serif", L"MS Sans Serif", L"System", L"Courier", L"MS Serif", L"Fixedsys", L"Small Fonts", L"Terminal"};
    static const int weights[] = {400, 700, 400, 400, 400, 400, 400, 400};
    static const int heights[] = {0,  8,  10, 11, 12, 13, 15, 16, 18, 19, 20, 21, 23, 24, 25,
                                  26, 27, 29, 32, 33, 35, 36, 37, 39, 40, 43, 46, 48, 52, 58};
    for (int f = 0; f < (int)(sizeof faces / sizeof faces[0]); f++)
        for (int h = 0; h < (int)(sizeof heights / sizeof heights[0]); h++) {
            LOGFONTW lf = {0};
            lf.lfHeight = heights[h];
            lf.lfWeight = weights[f];
            lf.lfCharSet = DEFAULT_CHARSET;
            wcscpy(lf.lfFaceName, faces[f]);
            HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
            TEXTMETRICW tm;
            TEXTMETRICA tma;
            GetTextMetricsW(dc, &tm);
            GetTextMetricsA(dc, &tma);
            cell_h = tm.tmHeight;
            printf("d \"%ls\" wt %d h %d tm %ld %ld %ld %ld %ld a %d %d %d %d w %d %d %d %d", faces[f], weights[f], heights[h], tm.tmHeight,
                   tm.tmAscent, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmOverhang, tma.tmFirstChar, tma.tmLastChar, tma.tmDefaultChar,
                   tma.tmBreakChar, tm.tmFirstChar, tm.tmLastChar, tm.tmDefaultChar, tm.tmBreakChar);
            INT cw = 0;
            printf(" cwa");
            const UINT bytes[] = {0x80, 0x81, 0x95, (BYTE)tma.tmDefaultChar};
            for (int k = 0; k < 4; k++) {
                GetCharWidthA(dc, bytes[k], bytes[k], &cw);
                printf(" %d", cw);
            }
            printf(" cww");
            const UINT units[] = {0x81, 0x2022, 0x20AC, 0x3B1};
            for (int k = 0; k < 4; k++) {
                GetCharWidth32W(dc, units[k], units[k], &cw);
                printf(" %d", cw);
            }
            reference(dc, (BYTE)tma.tmDefaultChar, def_bits, &def_w);
            const char *names[] = {"def", "x95", "x81", "x80"};
            for (int k = 0; k < 4; k++) {
                BYTE c = k == 0 ? (BYTE)tma.tmDefaultChar : (BYTE)bytes[k == 1 ? 2 : k == 2 ? 1 : 0];
                clear();
                TextOutA(dc, X0, Y0, (LPCSTR)&c, 1);
                printf(" %s", names[k]);
                box();
            }
            clear();
            TextOutW(dc, X0, Y0, L"\x03B1", 1);
            printf(" wa");
            box();
            printf(" same ");
            for (int b = 0x7F; b <= 0xA0; b++) {
                BYTE c = (BYTE)b;
                SIZE size = {0};
                clear();
                TextOutA(dc, X0, Y0, (LPCSTR)&c, 1);
                GdiFlush();
                GetTextExtentPoint32A(dc, (LPCSTR)&c, 1, &size);
                printf("%c", cell_is(def_bits, def_w, X0, size.cx) ? 'D' : '.');
            }
            printf("\n");
            DeleteObject(SelectObject(dc, old));
        }
}

/* Round fix1455 (#1455, #1514), `raster1290.exe fix1455`: the fixed
 * pitch raster faces (Terminal, Courier, Fixedsys) and MS Serif's and
 * Small Fonts' default characters:
 *   fe "FACE" cs CHARSET lf HEIGHT WIDTH WEIGHT tm HEIGHT ASCENT DESCENT
 *       INTERNAL AVE MAX WEIGHT OVERHANG ASPECTX ASPECTY FIRST LAST
 *       DEFAULT BREAK PITCHFAMILY (EnumFontFamiliesExW's every callback)
 *   f "FACE" wt WEIGHT h H w W tm HEIGHT ASCENT DESCENT INTERNAL AVE MAX
 *       WEIGHT OVERHANG ASPECTX ASPECTY DEFAULT (TEXTMETRICA's)
 *       ext CX (GetTextExtentPoint32A of "Hello, World")
 *       cw A i W 0x01 0xB0 0xDB 0x80 (GetCharWidthA)
 *       H box L T R B, g box ..., def box ... (TextOutA of 'H', 'g' and
 *        tmDefaultChar alone, the ink box from the origin)
 *   (Terminal, Courier and Fixedsys at DEFAULT_CHARSET, heights -60 to
 *    100, weights 400 and 700; Terminal with widths 1 to 40 at heights
 *    0, 8, 12 and 32; MS Serif and Small Fonts at heights 1 to 60) */
static int CALLBACK fix1455_enum(const LOGFONTW *lf, const TEXTMETRICW *tm, DWORD type, LPARAM param) {
    (void)type;
    (void)param;
    printf("fe \"%ls\" cs %d lf %ld %ld %ld tm %ld %ld %ld %ld %ld %ld %ld %ld %ld %ld %d %d %d %d %d\n", lf->lfFaceName, lf->lfCharSet,
           lf->lfHeight, lf->lfWidth, lf->lfWeight, tm->tmHeight, tm->tmAscent, tm->tmDescent, tm->tmInternalLeading, tm->tmAveCharWidth,
           tm->tmMaxCharWidth, tm->tmWeight, tm->tmOverhang, tm->tmDigitizedAspectX, tm->tmDigitizedAspectY, tm->tmFirstChar,
           tm->tmLastChar, tm->tmDefaultChar, tm->tmBreakChar, tm->tmPitchAndFamily);
    return 1;
}

static void fix1455_ink(HDC dc, const char *name, BYTE c) {
    clear();
    TextOutA(dc, X0, Y0, (LPCSTR)&c, 1);
    printf(" %s", name);
    box();
}

static void fix1455_line(HDC dc, const wchar_t *face, int weight, int height, int width) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWidth = width;
    lf.lfWeight = weight;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, face);
    HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
    TEXTMETRICA tm;
    GetTextMetricsA(dc, &tm);
    SIZE size = {0};
    GetTextExtentPoint32A(dc, "Hello, World", 12, &size);
    printf("f \"%ls\" wt %d h %d w %d tm %ld %ld %ld %ld %ld %ld %ld %ld %ld %ld %d ext %ld cw", face, weight, height, width, tm.tmHeight,
           tm.tmAscent, tm.tmDescent, tm.tmInternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmWeight, tm.tmOverhang,
           tm.tmDigitizedAspectX, tm.tmDigitizedAspectY, (BYTE)tm.tmDefaultChar, size.cx);
    const UINT bytes[] = {'A', 'i', 'W', 0x01, 0xB0, 0xDB, 0x80};
    for (int k = 0; k < 7; k++) {
        INT cw = 0;
        GetCharWidthA(dc, bytes[k], bytes[k], &cw);
        printf(" %d", cw);
    }
    fix1455_ink(dc, "H", 'H');
    fix1455_ink(dc, "g", 'g');
    fix1455_ink(dc, "def", (BYTE)tm.tmDefaultChar);
    printf("\n");
    DeleteObject(SelectObject(dc, old));
}

static void fix1455(HDC dc) {
    static const wchar_t *fixed[] = {L"Terminal", L"Courier", L"Fixedsys"};
    static const int sets[] = {OEM_CHARSET, DEFAULT_CHARSET, DEFAULT_CHARSET};
    for (int f = 0; f < 3; f++) {
        LOGFONTW lf = {0};
        lf.lfCharSet = (BYTE)sets[f];
        wcscpy(lf.lfFaceName, fixed[f]);
        EnumFontFamiliesExW(dc, &lf, (FONTENUMPROCW)fix1455_enum, 0, 0);
    }
    for (int f = 0; f < 3; f++)
        for (int weight = 400; weight <= 700; weight += 300)
            for (int h = -60; h <= 100; h++)
                fix1455_line(dc, fixed[f], weight, h, 0);
    static const int wheights[] = {0, 8, 12, 32};
    for (int k = 0; k < 4; k++)
        for (int w = 1; w <= 40; w++)
            fix1455_line(dc, L"Terminal", 400, wheights[k], w);
    static const wchar_t *serif[] = {L"MS Serif", L"Small Fonts"};
    for (int f = 0; f < 2; f++)
        for (int h = 1; h <= 60; h++)
            fix1455_line(dc, serif[f], 400, h, 0);
}

/* Round fix1455b (#1455), `raster1290.exe fix1455b`: Terminal at a height
 * and width that pick each of its strikes:
 *   t h H w W tm HEIGHT AVE a FIRST LAST DEFAULT BREAK (TEXTMETRICA)
 *       w FIRST LAST DEFAULT BREAK (TEXTMETRICW) def box ... (TextOutA of
 *       tmDefaultChar) wa box ... (TextOutW of U+03B1, a character it
 *       lacks) wd box ... (TextOutW of tmDefaultChar)
 *   (twice each, the second after drawing 'H') */
static void fix1455b(HDC dc) {
    static const int asked[][2] = {{6, 0}, {8, 0}, {12, 0}, {16, 0}, {18, 0}, {12, 1}, {12, 7}, {8, 7}, {8, 12}, {12, 12}, {24, 0}, {36, 0}};
    for (int k = 0; k < (int)(sizeof asked / sizeof asked[0]); k++)
        for (int pass = 0; pass < 2; pass++) {
            LOGFONTW lf = {0};
            lf.lfHeight = asked[k][0];
            lf.lfWidth = asked[k][1];
            lf.lfWeight = 400;
            lf.lfCharSet = DEFAULT_CHARSET;
            wcscpy(lf.lfFaceName, L"Terminal");
            HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
            TEXTMETRICA tma;
            TEXTMETRICW tm;
            GetTextMetricsA(dc, &tma);
            GetTextMetricsW(dc, &tm);
            if (pass) {
                clear();
                TextOutA(dc, X0, Y0, "H", 1);
                GdiFlush();
            }
            printf("t h %d w %d tm %ld %ld a %d %d %d %d w %d %d %d %d", asked[k][0], asked[k][1], tm.tmHeight, tm.tmAveCharWidth,
                   (BYTE)tma.tmFirstChar, (BYTE)tma.tmLastChar, (BYTE)tma.tmDefaultChar, (BYTE)tma.tmBreakChar, tm.tmFirstChar,
                   tm.tmLastChar, tm.tmDefaultChar, tm.tmBreakChar);
            BYTE c = (BYTE)tma.tmDefaultChar;
            clear();
            TextOutA(dc, X0, Y0, (LPCSTR)&c, 1);
            printf(" def");
            box();
            clear();
            TextOutW(dc, X0, Y0, L"\x03B1", 1);
            printf(" wa");
            box();
            WCHAR d = tm.tmDefaultChar;
            clear();
            TextOutW(dc, X0, Y0, &d, 1);
            printf(" wd");
            box();
            printf("\n");
            DeleteObject(SelectObject(dc, old));
        }
}
