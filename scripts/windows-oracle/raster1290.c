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
