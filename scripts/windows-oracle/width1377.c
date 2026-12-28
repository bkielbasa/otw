/* The advance widths and metrics GDI gives Segoe UI, Tahoma and Arial at
 * the sizes programs use (#1377). OTW's stand-ins (Selawik, Wine's Tahoma,
 * Liberation Sans) have other hinted widths: a list view's label of
 * "Item 0" in Segoe UI 9 is 33 on Windows and 32 in Selawik. For each face
 * asked for (name, weight, italic), each lfHeight -6..-36, -40, -48 and
 * each lfQuality (DEFAULT, NONANTIALIASED, ANTIALIASED, CLEARTYPE,
 * CLEARTYPE_NATURAL): TEXTMETRIC, OUTLINETEXTMETRIC's numbers, the number
 * of kerning pairs, GetCharWidth32W of the characters the face has in the
 * Latin, Greek, Cyrillic and punctuation blocks, whether GetCharABCWidthsW
 * sums to those widths, and GetTextExtentPoint32W of a few strings against
 * the widths' sum. Per face: its design advances (GGO_METRICS |
 * GGO_UNHINTED at an em of its units per em) and, for cell heights 6..60,
 * TEXTMETRIC.
 *
 *     cl /nologo /W3 width1377.c gdi32.lib user32.lib comctl32.lib
 *     width1377.exe > width1377.txt
 *     width1377.exe dt > width1377-dt.txt
 *     width1377.exe weights > width1377-weights.txt
 *     width1377.exe kern > width1377-kern.txt
 *     width1377.exe cells > width1377-cells.txt   (#1432, see cells())
 *     width1377.exe 1261 controls > controls.txt  (#1261, see controls())
 *     width1377.exe 1261 comboex > comboex.txt    (#1261, see comboex())
 *     width1377.exe 1261 big > big.txt            (#1261, see big())
 *
 * `dt`: per face and em height, DrawTextW's DT_CALCRECT width of the
 * strings and GetTextExtentPoint32W's ("d H: DT/GTE ..."). `weights`: the
 * face each weight from 100 to 900 selects of Segoe UI, Tahoma and Arial,
 * upright and italic (its full name, and 'a''s width at an em of 2048:
 * one more where Windows emboldens the regular face).
 *
 * Lines:
 *   dpi D smoothing S type T
 *   font "FACE" weight W italic I: face "GOT" tmWeight W tmItalic I em UPEM kp N
 *   design START: ADV ... ("-": no glyph), per block
 *   cell H tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL AVERAGE MAX
 *   h H q Q tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL AVERAGE MAX OVERHANG
 *   otm ASCENT DESCENT LINEGAP CAPH XH BOX(4) MACA MACD MACG MINPPEM
 *       SUB(4) SUP(4) STRIKE(2) UNDER(2) SLOPE(2) ANGLE
 *   w START: WIDTH ... per block ("-": no glyph)
 *   abc MISMATCHES [CP A B C WIDTH]...
 *   x "TEXT" CX CY SUM
 */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <stdlib.h>
#include <math.h>

typedef struct {
    const wchar_t *face;
    int weight;
    int italic;
} FACE;
static const FACE FACES[] = {
    {L"Segoe UI", 400, 0}, {L"Segoe UI", 700, 0}, {L"Segoe UI", 400, 1}, {L"Segoe UI", 700, 1},
    {L"Segoe UI Semibold", 400, 0}, {L"Segoe UI", 600, 0},
    {L"Tahoma", 400, 0}, {L"Tahoma", 700, 0},
    {L"Arial", 400, 0}, {L"Arial", 700, 0}, {L"Arial", 400, 1}, {L"Arial", 700, 1},
};
static const int BLOCKS[][2] = {
    {0x0020, 0x024F}, {0x0370, 0x03FF}, {0x0400, 0x052F}, {0x1E00, 0x1EFF},
    {0x2000, 0x206F}, {0x20A0, 0x20CF}, {0x2100, 0x215F}, {0xFB00, 0xFB06},
};
/* `width1377.exe 1432 [ROUND]` (#1432): the same rounds of Courier New
 * and Times New Roman, each style (the weights round: those two names),
 * at every em height from 6 to 64. */
static const FACE FACES1432[] = {
    {L"Courier New", 400, 0}, {L"Courier New", 700, 0}, {L"Courier New", 400, 1}, {L"Courier New", 700, 1},
    {L"Times New Roman", 400, 0}, {L"Times New Roman", 700, 0}, {L"Times New Roman", 400, 1}, {L"Times New Roman", 700, 1},
};
static const FACE *faces = FACES;
static int nfaces = (int)(sizeof FACES / sizeof FACES[0]);
static int set1432 = 0;
/* `width1377.exe 1261 [ROUND]` (#1261): the same rounds of Microsoft Sans
 * Serif, each style, and MS Shell Dlg, which FontSubstitutes makes it, at
 * every em height from 6 to 64 and at 72, 80, 96 and 128; and `controls`,
 * what a dialog and a toolbar make of the font. */
static const FACE FACES1261[] = {
    {L"Microsoft Sans Serif", 400, 0}, {L"Microsoft Sans Serif", 700, 0}, {L"Microsoft Sans Serif", 400, 1}, {L"Microsoft Sans Serif", 700, 1},
    {L"MS Shell Dlg", 400, 0}, {L"MS Shell Dlg", 700, 0},
};
static int set1261 = 0;

/* Whether the set is measured at this em height. */
static int asked(int h) {
    if (set1261)
        return h <= 64 || h == 72 || h == 80 || h == 96 || h == 128;
    return h <= (set1432 ? 64 : 36) || h == 40 || h == 48;
}
#define NBLOCKS (int)(sizeof BLOCKS / sizeof BLOCKS[0])
static const int QUALITIES[] = {0, 3, 4, 5, 6};
static const wchar_t *TEXTS[] = {
    L"Item 0", L"Item 10", L"Hello, World", L"The quick brown fox jumps over the lazy dog",
    L"AVATAR To Tw Yo", L"\x0395\x03bb\x03bb\x03b7\x03bd\x03b9\x03ba\x03ac \x041a\x0438\x0440\x0438\x043b\x043b\x0438\x0446\x0430",
    L"\x201cQuoted\x201d \x2013 \x2026 \x20ac" L"5",
};

static HFONT make(const FACE *face, int height, int quality) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWeight = face->weight;
    lf.lfItalic = (BYTE)face->italic;
    lf.lfCharSet = DEFAULT_CHARSET;
    lf.lfQuality = (BYTE)quality;
    wcscpy(lf.lfFaceName, face->face);
    return CreateFontIndirectW(&lf);
}

/* Whether the selected font has each character of the block. */
static void present(HDC dc, int first, int last, WORD *out) {
    wchar_t text[0x400];
    int n = last - first + 1;
    for (int i = 0; i < n; i++)
        text[i] = (wchar_t)(first + i);
    GetGlyphIndicesW(dc, text, n, out, GGI_MARK_NONEXISTING_GLYPHS);
}

static void design(HDC dc, const FACE *face, int upem) {
    HFONT font = make(face, -upem, 0);
    HGDIOBJ old = SelectObject(dc, font);
    MAT2 m = {{0, 1}, {0, 0}, {0, 0}, {0, 1}};
    for (int b = 0; b < NBLOCKS; b++) {
        WORD glyphs[0x400];
        present(dc, BLOCKS[b][0], BLOCKS[b][1], glyphs);
        printf("design %04X:", BLOCKS[b][0]);
        for (int c = BLOCKS[b][0]; c <= BLOCKS[b][1]; c++) {
            GLYPHMETRICS gm;
            if (glyphs[c - BLOCKS[b][0]] == 0xFFFF || GetGlyphOutlineW(dc, c, GGO_METRICS | GGO_UNHINTED, &gm, 0, NULL, &m) == GDI_ERROR)
                printf(" -");
            else
                printf(" %d", gm.gmCellIncX);
        }
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(font);
}

static void measure(HDC dc, const FACE *face, int height, int quality) {
    HFONT font = make(face, height, quality);
    HGDIOBJ old = SelectObject(dc, font);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    printf("h %d q %d tm %ld %ld %ld %ld %ld %ld %ld %ld\n", height, quality, tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading,
           tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmOverhang);
    static char buf[4096];
    OUTLINETEXTMETRICW *o = (OUTLINETEXTMETRICW *)buf;
    if (GetOutlineTextMetricsW(dc, sizeof buf, o)) {
        printf("otm %d %d %u %u %d %ld %ld %ld %ld %d %d %u %u %ld %ld %ld %ld %ld %ld %ld %ld %u %d %u %d %d %d %d\n", o->otmAscent,
               o->otmDescent, o->otmLineGap, o->otmsCapEmHeight, o->otmsXHeight, o->otmrcFontBox.left, o->otmrcFontBox.bottom,
               o->otmrcFontBox.right, o->otmrcFontBox.top, o->otmMacAscent, o->otmMacDescent, o->otmMacLineGap, o->otmusMinimumPPEM,
               o->otmptSubscriptSize.x, o->otmptSubscriptSize.y, o->otmptSubscriptOffset.x, o->otmptSubscriptOffset.y,
               o->otmptSuperscriptSize.x, o->otmptSuperscriptSize.y, o->otmptSuperscriptOffset.x, o->otmptSuperscriptOffset.y,
               o->otmsStrikeoutSize, o->otmsStrikeoutPosition, o->otmsUnderscoreSize, o->otmsUnderscorePosition, o->otmsCharSlopeRise,
               o->otmsCharSlopeRun, o->otmItalicAngle);
    }
    int mismatches = 0;
    char bad[512] = "";
    for (int b = 0; b < NBLOCKS; b++) {
        int first = BLOCKS[b][0], last = BLOCKS[b][1], n = last - first + 1;
        WORD glyphs[0x400];
        INT widths[0x400];
        ABC abc[0x400];
        present(dc, first, last, glyphs);
        GetCharWidth32W(dc, first, last, widths);
        GetCharABCWidthsW(dc, first, last, abc);
        printf("w %04X:", first);
        for (int i = 0; i < n; i++) {
            if (glyphs[i] == 0xFFFF) {
                printf(" -");
                continue;
            }
            printf(" %d", widths[i]);
            int sum = abc[i].abcA + (int)abc[i].abcB + abc[i].abcC;
            if (sum != widths[i]) {
                if (mismatches < 8) {
                    char one[64];
                    sprintf(one, " %04X %d %u %d %d", first + i, abc[i].abcA, abc[i].abcB, abc[i].abcC, widths[i]);
                    strcat(bad, one);
                }
                mismatches++;
            }
        }
        printf("\n");
    }
    printf("abc %d%s\n", mismatches, bad);
    for (int t = 0; t < (int)(sizeof TEXTS / sizeof TEXTS[0]); t++) {
        int len = (int)wcslen(TEXTS[t]), sum = 0;
        SIZE size;
        GetTextExtentPoint32W(dc, TEXTS[t], len, &size);
        for (int i = 0; i < len; i++) {
            INT w;
            GetCharWidth32W(dc, TEXTS[t][i], TEXTS[t][i], &w);
            sum += w;
        }
        printf("x %d %ld %ld %d\n", t, size.cx, size.cy, sum);
    }
    SelectObject(dc, old);
    DeleteObject(font);
}

/* `dt`: DrawTextW's DT_CALCRECT width of the strings against
 * GetTextExtentPoint32W's, per face and height. */
static void drawn(HDC dc) {
    for (int f = 0; f < nfaces; f++) {
        printf("font \"%ls\" weight %d italic %d\n", faces[f].face, faces[f].weight, faces[f].italic);
        for (int h = 6; h <= 128; h++) {
            if (!asked(h))
                continue;
            HFONT font = make(&faces[f], -h, 0);
            HGDIOBJ old = SelectObject(dc, font);
            printf("d %d:", -h);
            for (int t = 0; t < (int)(sizeof TEXTS / sizeof TEXTS[0]); t++) {
                RECT r = {0, 0, 0, 0};
                SIZE size;
                int len = (int)wcslen(TEXTS[t]);
                DrawTextW(dc, TEXTS[t], len, &r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                GetTextExtentPoint32W(dc, TEXTS[t], len, &size);
                printf(" %ld/%ld", r.right - r.left, size.cx);
            }
            printf("\n");
            SelectObject(dc, old);
            DeleteObject(font);
        }
    }
}

/* `weights`: the face each weight selects, real or emboldened (its full
 * name and 'a''s advance at an em of 2048). */
static void weights(HDC dc) {
    static const wchar_t *ALL[] = {L"Segoe UI", L"Tahoma", L"Arial"}, *ALL1432[] = {L"Courier New", L"Times New Roman"};
    static const wchar_t *ALL1261[] = {L"Microsoft Sans Serif", L"MS Shell Dlg"};
    const wchar_t **NAMES = set1261 ? ALL1261 : set1432 ? ALL1432 : ALL;
    for (int n = 0; n < (set1432 ? 2 : 3); n++)
        for (int italic = 0; italic < 2; italic++)
            for (int w = 100; w <= 900; w += 50) {
                FACE face = {NAMES[n], w, italic};
                HFONT font = make(&face, -2048, 0);
                HGDIOBJ old = SelectObject(dc, font);
                static char buf[4096];
                OUTLINETEXTMETRICW *o = (OUTLINETEXTMETRICW *)buf;
                INT a = 0;
                GetCharWidth32W(dc, 'a', 'a', &a);
                if (GetOutlineTextMetricsW(dc, sizeof buf, o))
                    printf("weight \"%ls\" %d %d: tmWeight %ld full \"%ls\" a %d\n", NAMES[n], w, italic, o->otmTextMetrics.tmWeight,
                           (wchar_t *)(buf + (size_t)o->otmpFullName), a);
                SelectObject(dc, old);
                DeleteObject(font);
            }
}

/* The selected font's kerning pairs (a buffer of `*count`). */
static KERNINGPAIR *pairs_of(HDC dc, DWORD *count) {
    *count = GetKerningPairsW(dc, 0, NULL);
    KERNINGPAIR *kp = (KERNINGPAIR *)calloc(*count + 1, sizeof(KERNINGPAIR));
    *count = GetKerningPairsW(dc, *count, kp);
    return kp;
}

/* `kern`: each face's kerning pairs at an em of its units per em
 * ("k FIRST SECOND AMOUNT" in hex and units); per em height, how many
 * pairs are not that amount scaled and rounded (and the first few), and
 * per string DrawTextW's width, the extent, and the extent with the
 * pairs of its adjacent characters at that height. */
static void kern(HDC dc) {
    for (int f = 0; f < nfaces; f++) {
        printf("font \"%ls\" weight %d italic %d\n", faces[f].face, faces[f].weight, faces[f].italic);
        HFONT font = make(&faces[f], -2048, 0);
        HGDIOBJ old = SelectObject(dc, font);
        DWORD n;
        KERNINGPAIR *design = pairs_of(dc, &n);
        for (DWORD i = 0; i < n; i++)
            printf("k %04X %04X %d\n", design[i].wFirst, design[i].wSecond, design[i].iKernAmount);
        SelectObject(dc, old);
        DeleteObject(font);
        for (int h = 6; h <= 128; h++) {
            if (!asked(h))
                continue;
            font = make(&faces[f], -h, 0);
            old = SelectObject(dc, font);
            DWORD m;
            KERNINGPAIR *kp = pairs_of(dc, &m);
            int off = 0;
            char bad[256] = "";
            for (DWORD i = 0; i < m && i < n; i++) {
                int scaled = (int)floor(design[i].iKernAmount * (double)h / 2048.0 + 0.5);
                if (kp[i].wFirst != design[i].wFirst || kp[i].wSecond != design[i].wSecond || kp[i].iKernAmount != scaled) {
                    if (off < 6) {
                        char one[48];
                        sprintf(one, " %04X.%04X %d/%d", kp[i].wFirst, kp[i].wSecond, kp[i].iKernAmount, design[i].iKernAmount);
                        strcat(bad, one);
                    }
                    off++;
                }
            }
            printf("kh %d: pairs %lu off %d%s\n", -h, m, off, bad);
            printf("kd %d:", -h);
            for (int t = 0; t < (int)(sizeof TEXTS / sizeof TEXTS[0]); t++) {
                RECT r = {0, 0, 0, 0};
                SIZE size;
                int len = (int)wcslen(TEXTS[t]), sum = 0;
                DrawTextW(dc, TEXTS[t], len, &r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                GetTextExtentPoint32W(dc, TEXTS[t], len, &size);
                for (int i = 0; i + 1 < len; i++)
                    for (DWORD j = 0; j < m; j++)
                        if (kp[j].wFirst == TEXTS[t][i] && kp[j].wSecond == TEXTS[t][i + 1])
                            sum += kp[j].iKernAmount;
                printf(" %ld/%ld/%ld", r.right - r.left, size.cx, size.cx + sum);
            }
            printf("\n");
            free(kp);
            SelectObject(dc, old);
            DeleteObject(font);
        }
        free(design);
    }
}

/* `pairs` (#1420): the kerning DrawTextW gives each pair of characters,
 * DT_CALCRECT's width of the two less their GetCharWidth32W widths, for
 * the characters U+0020..U+007E, U+00A0..U+017F (not the soft hyphen)
 * and common punctuation the face has, in the faces that kern, at em
 * heights 11..16, 20, 24, 32 and 2048 (the design units). `pairs greek`:
 * Arial's four faces with Greek (U+0370..U+03FF) and Cyrillic
 * (U+0400..U+052F) too, at 16, 24 and 2048. Per face and height ("ph H
 * chars N singles S": S characters whose DrawTextW width alone is not
 * their width), a line per first character with its non-zero pairs:
 * "p FIRST: SECOND=AMOUNT ...". */
static void pairs(HDC dc, int greek) {
    static const FACE KERNED[] = {
        {L"Segoe UI", 400, 0}, {L"Segoe UI", 700, 0}, {L"Segoe UI Semibold", 400, 0}, {L"Segoe UI", 600, 0},
        {L"Arial", 400, 0}, {L"Arial", 700, 0}, {L"Arial", 400, 1}, {L"Arial", 700, 1},
    };
    static const int HEIGHTS[] = {11, 12, 13, 14, 15, 16, 20, 24, 32, 2048};
    static const int GREEK_HEIGHTS[] = {16, 24, 2048};
    static const wchar_t PUNCT[] = {0x2013, 0x2014, 0x2018, 0x2019, 0x201A, 0x201C, 0x201D, 0x201E, 0x2020,
                                    0x2021, 0x2022, 0x2026, 0x2030, 0x2039, 0x203A, 0x20AC, 0x2122};
    static wchar_t all[1024], chars[1024];
    static WORD glyphs[1024];
    static INT widths[1024];
    static char line[32768];
    int n = 0;
    for (int c = 0x20; c <= 0x17F; c++)
        if (c < 0x7F || (c >= 0xA0 && c != 0xAD))
            all[n++] = (wchar_t)c;
    for (int i = 0; i < (int)(sizeof PUNCT / sizeof PUNCT[0]); i++)
        all[n++] = PUNCT[i];
    if (greek)
        for (int c = 0x370; c <= 0x52F; c++)
            all[n++] = (wchar_t)c;
    const int *heights = greek ? GREEK_HEIGHTS : HEIGHTS;
    int nheights = greek ? (int)(sizeof GREEK_HEIGHTS / sizeof GREEK_HEIGHTS[0]) : (int)(sizeof HEIGHTS / sizeof HEIGHTS[0]);
    /* #1432: every face of the set, with Greek and Cyrillic too. */
    const FACE *kerned = set1432 ? faces : KERNED;
    int nkerned = set1432 ? nfaces : (int)(sizeof KERNED / sizeof KERNED[0]);
    for (int f = greek && !set1432 ? 4 : 0; f < nkerned; f++) {
        printf("pf \"%ls\" weight %d italic %d\n", kerned[f].face, kerned[f].weight, kerned[f].italic);
        for (int k = 0; k < nheights; k++) {
            HFONT font = make(&kerned[f], -heights[k], 0);
            HGDIOBJ old = SelectObject(dc, font);
            GetGlyphIndicesW(dc, all, n, glyphs, GGI_MARK_NONEXISTING_GLYPHS);
            int m = 0, singles = 0;
            for (int i = 0; i < n; i++) {
                if (glyphs[i] == 0xFFFF)
                    continue;
                chars[m] = all[i];
                GetCharWidth32W(dc, all[i], all[i], &widths[m]);
                RECT r = {0, 0, 0, 0};
                DrawTextW(dc, &chars[m], 1, &r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                if (r.right - r.left != widths[m])
                    singles++;
                m++;
            }
            printf("ph %d chars %d singles %d\n", -heights[k], m, singles);
            for (int a = 0; a < m; a++) {
                int at = sprintf(line, "p %04X:", chars[a]), any = 0;
                for (int b = 0; b < m; b++) {
                    wchar_t two[2] = {chars[a], chars[b]};
                    RECT r = {0, 0, 0, 0};
                    DrawTextW(dc, two, 2, &r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                    int amount = (int)(r.right - r.left) - widths[a] - widths[b];
                    if (amount != 0 && at < (int)sizeof line - 32) {
                        at += sprintf(line + at, " %04X=%d", chars[b], amount);
                        any = 1;
                    }
                }
                if (any)
                    printf("%s\n", line);
            }
            SelectObject(dc, old);
            DeleteObject(font);
        }
    }
}

static unsigned be16(const BYTE *p) { return (unsigned)p[0] << 8 | p[1]; }

/* `cells` (#1432): Courier New and Times New Roman, each style, the cell
 * TEXTMETRIC gives at each em 6..48 and cell 6..60, against the font's own
 * design values (OS/2 usWinAscent/usWinDescent, hhea, head's box) and its
 * VDMX records:
 *   cface "FACE" weight W italic I: win A D hhea A D G box YMIN YMAX upem U
 *   vdmx RATIO: PPEM YMAX YMIN ... (6..60)
 *   e H tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL AVERAGE MAX
 *   c H tm (the same for a cell height) */
static void cells(HDC dc) {
    static const FACE faces[] = {
        {L"Courier New", 400, 0}, {L"Courier New", 700, 0}, {L"Courier New", 400, 1}, {L"Courier New", 700, 1},
        {L"Times New Roman", 400, 0}, {L"Times New Roman", 700, 0}, {L"Times New Roman", 400, 1}, {L"Times New Roman", 700, 1},
    };
    for (int f = 0; f < (int)(sizeof faces / sizeof faces[0]); f++) {
        HFONT font = make(&faces[f], -12, 0);
        HGDIOBJ old = SelectObject(dc, font);
        static BYTE os2[512], hhea[64], head[64], vdmx[65536];
        GetFontData(dc, 0x322F534F, 0, os2, sizeof os2);
        GetFontData(dc, 0x61656868, 0, hhea, sizeof hhea);
        GetFontData(dc, 0x64616568, 0, head, sizeof head);
        printf("cface \"%ls\" weight %d italic %d: win %u %u hhea %d %d %d box %d %d upem %u\n", faces[f].face, faces[f].weight, faces[f].italic,
               be16(os2 + 74), be16(os2 + 76), (short)be16(hhea + 4), (short)be16(hhea + 6), (short)be16(hhea + 8), (short)be16(head + 38),
               (short)be16(head + 42), be16(head + 18));
        DWORD n = GetFontData(dc, 0x584D4456, 0, vdmx, sizeof vdmx);
        if (n != GDI_ERROR && n >= 6) {
            unsigned ratios = be16(vdmx + 4);
            for (unsigned r = 0; r < ratios; r++) {
                const BYTE *ratio = vdmx + 6 + 4 * r;
                const BYTE *group = vdmx + be16(vdmx + 6 + 4 * ratios + 2 * r);
                unsigned recs = be16(group);
                printf("vdmx %u:%u:%u:", ratio[1], ratio[2], ratio[3]);
                for (unsigned i = 0; i < recs; i++) {
                    const BYTE *rec = group + 4 + 6 * i;
                    if (be16(rec) >= 6 && be16(rec) <= 60)
                        printf(" %u %d %d", be16(rec), (short)be16(rec + 2), (short)be16(rec + 4));
                }
                printf("\n");
            }
        } else {
            printf("vdmx none\n");
        }
        SelectObject(dc, old);
        DeleteObject(font);
        for (int pass = 0; pass < 2; pass++) {
            for (int h = 6; h <= (pass ? 60 : 48); h++) {
                TEXTMETRICW tm;
                font = make(&faces[f], pass ? h : -h, 0);
                old = SelectObject(dc, font);
                GetTextMetricsW(dc, &tm);
                printf("%s %d tm %ld %ld %ld %ld %ld %ld %ld\n", pass ? "c" : "e", h, tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading,
                       tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth);
                SelectObject(dc, old);
                DeleteObject(font);
            }
        }
    }
}

static INT_PTR CALLBACK nothing(HWND dialog, UINT message, WPARAM w, LPARAM l) { return 0; }

/* `big` (#1261): Microsoft Sans Serif's TEXTMETRIC (height, ascent,
 * descent, internal and external leading, average and greatest width) at
 * the ems from 1 to 300 and at 2048 ("em E tm ..."), and at the cell
 * heights from 1 to 340 ("cell H tm ..."). */
static void big(HDC dc) {
    FACE face = {L"Microsoft Sans Serif", 400, 0};
    for (int h = -2048; h <= 340; h++) {
        TEXTMETRICW tm;
        if (h == 0 || (h > -2048 && h < -300))
            continue;
        HFONT font = make(&face, h, 0);
        HGDIOBJ old = SelectObject(dc, font);
        GetTextMetricsW(dc, &tm);
        printf("%s %d tm %ld %ld %ld %ld %ld %ld %ld\n", h < 0 ? "em" : "cell", abs(h), tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading,
               tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth);
        DeleteObject(SelectObject(dc, old));
    }
}

/* `comboex` (#1261): a ComboBoxEx32's field (CB_GETITEMHEIGHT -1; comctl32
 * version 5) in a font of each em: "ex "FACE": EM:tmHeight:FIELD ...". */
static void comboex(HDC dc) {
    static const wchar_t *NAMES[] = {L"MS Shell Dlg", L"Microsoft Sans Serif", L"Segoe UI", L"Tahoma", L"System"};
    INITCOMMONCONTROLSEX init = {sizeof init, ICC_USEREX_CLASSES};
    InitCommonControlsEx(&init);
    for (int n = 0; n < 5; n++) {
        HWND ex = CreateWindowExW(0, WC_COMBOBOXEXW, L"", WS_POPUP | CBS_DROPDOWNLIST, 0, 0, 200, 200, NULL, NULL, GetModuleHandleW(NULL), NULL);
        printf("ex \"%ls\":", NAMES[n]);
        for (int h = 6; h <= 48; h++) {
            FACE face = {NAMES[n], 400, 0};
            HFONT font = make(&face, -h, 0);
            TEXTMETRICW tm;
            HGDIOBJ old = SelectObject(dc, font);
            GetTextMetricsW(dc, &tm);
            SelectObject(dc, old);
            SendMessageW(ex, WM_SETFONT, (WPARAM)font, 0);
            printf(" %d:%ld:%d", h, tm.tmHeight, (int)SendMessageW(ex, CB_GETITEMHEIGHT, (WPARAM)-1, 0));
        }
        printf("\n");
        DestroyWindow(ex);
    }
}

/* `controls` (#1261): in MS Shell Dlg, Microsoft Sans Serif and MS Sans
 * Serif at the ems 8 points are at 100, 125 and 150 % (11, 13, 16; as 8,
 * 10 and 12 points at 96 dpi):
 *   units "FACE" POINTS: em H, what MapDialogRect makes of 400 x 800 units
 *     (a hundred base units each way) in a DS_SETFONT dialog
 *   bar "FACE" EM style S: TB_GETITEMRECT of "First", "Second"
 *     (I_IMAGENONE, BTNS_AUTOSIZE) with bitmaps 0 x 0, comctl32 version 5
 *   edit "FACE" EM: EM_GETMARGINS after WM_SETFONT and EM_SETMARGINS
 *     EC_USEFONTINFO */
static void controls(HDC dc) {
    static const wchar_t *NAMES[] = {L"MS Shell Dlg", L"Microsoft Sans Serif", L"MS Sans Serif"};
    static const int POINTS[] = {8, 10, 12};
    INITCOMMONCONTROLSEX init = {sizeof init, ICC_BAR_CLASSES};
    InitCommonControlsEx(&init);
    for (int n = 0; n < 3; n++)
        for (int p = 0; p < 3; p++) {
            static DWORD room[64];
            memset(room, 0, sizeof room);
            DLGTEMPLATE *t = (DLGTEMPLATE *)room;
            t->style = DS_SETFONT | WS_POPUP;
            t->cx = t->cy = 100;
            WORD *w = (WORD *)(t + 1);
            w += 3; /* no menu, the dialog class, no title */
            *w++ = (WORD)POINTS[p];
            wcscpy((wchar_t *)w, NAMES[n]);
            HWND dialog = CreateDialogIndirectParamW(GetModuleHandleW(NULL), t, NULL, nothing, 0);
            RECT r = {0, 0, 400, 800};
            MapDialogRect(dialog, &r);
            LOGFONTW lf = {0};
            GetObjectW((HFONT)SendMessageW(dialog, WM_GETFONT, 0, 0), sizeof lf, &lf);
            printf("units \"%ls\" %d: em %ld, %ld %ld\n", NAMES[n], POINTS[p], lf.lfHeight, r.right, r.bottom);
            FACE face = {NAMES[n], 400, 0};
            int em = -MulDiv(POINTS[p], 96, 72);
            HFONT font = make(&face, em, 0);
            for (int list = 0; list < 2; list++) {
                HWND bar = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | (list ? TBSTYLE_LIST : 0), 0, 0, 300, 40,
                                           dialog, NULL, GetModuleHandleW(NULL), NULL);
                SendMessageW(bar, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
                SendMessageW(bar, WM_SETFONT, (WPARAM)font, 0);
                SendMessageW(bar, TB_SETBITMAPSIZE, 0, 0);
                TBBUTTON b[2] = {{I_IMAGENONE, 1, TBSTATE_ENABLED, BTNS_AUTOSIZE}, {I_IMAGENONE, 2, TBSTATE_ENABLED, BTNS_AUTOSIZE}};
                b[0].iString = (INT_PTR)L"First";
                b[1].iString = (INT_PTR)L"Second";
                SendMessageW(bar, TB_ADDBUTTONSW, 2, (LPARAM)b);
                RECT one = {0}, two = {0};
                SendMessageW(bar, TB_GETITEMRECT, 0, (LPARAM)&one);
                SendMessageW(bar, TB_GETITEMRECT, 1, (LPARAM)&two);
                printf("bar \"%ls\" %d list %d: %ld,%ld..%ld,%ld %ld,%ld..%ld,%ld\n", NAMES[n], em, list, one.left, one.top, one.right, one.bottom, two.left, two.top,
                       two.right, two.bottom);
                DestroyWindow(bar);
            }
            HWND edit = CreateWindowExW(0, L"EDIT", L"", WS_CHILD, 0, 0, 200, 40, dialog, NULL, GetModuleHandleW(NULL), NULL);
            SendMessageW(edit, WM_SETFONT, (WPARAM)font, 0);
            DWORD first = (DWORD)SendMessageW(edit, EM_GETMARGINS, 0, 0);
            SendMessageW(edit, EM_SETMARGINS, EC_LEFTMARGIN | EC_RIGHTMARGIN, MAKELPARAM(EC_USEFONTINFO, EC_USEFONTINFO));
            DWORD second = (DWORD)SendMessageW(edit, EM_GETMARGINS, 0, 0);
            printf("edit \"%ls\" %d: %d %d then %d %d\n", NAMES[n], em, LOWORD(first), HIWORD(first), LOWORD(second), HIWORD(second));
            DestroyWindow(dialog);
            DeleteObject(font);
        }
}

int main(int argc, char **argv) {
    HDC screen = GetDC(NULL);
    HDC dc = CreateCompatibleDC(screen);
    if (argc > 1 && !strcmp(argv[1], "1261")) {
        faces = FACES1261;
        nfaces = (int)(sizeof FACES1261 / sizeof FACES1261[0]);
        set1432 = set1261 = 1;
        argc--;
        argv++;
    }
    if (argc > 1 && !strcmp(argv[1], "big")) {
        big(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "comboex")) {
        comboex(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "controls")) {
        controls(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "1432")) {
        faces = FACES1432;
        nfaces = (int)(sizeof FACES1432 / sizeof FACES1432[0]);
        set1432 = 1;
        argc--;
        argv++;
    }
    if (argc > 1 && !strcmp(argv[1], "cells")) {
        cells(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "pairs")) {
        pairs(dc, argc > 2 && !strcmp(argv[2], "greek"));
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "dt")) {
        drawn(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "kern")) {
        kern(dc);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "weights")) {
        weights(dc);
        return 0;
    }
    UINT smoothing = 0, type = 0;
    SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &smoothing, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, &type, 0);
    printf("dpi %d smoothing %u type %u\n", GetDeviceCaps(dc, LOGPIXELSY), smoothing, type);
    for (int f = 0; f < nfaces; f++) {
        HFONT font = make(&faces[f], -12, 0);
        HGDIOBJ old = SelectObject(dc, font);
        TEXTMETRICW tm;
        GetTextMetricsW(dc, &tm);
        wchar_t got[LF_FACESIZE] = L"";
        GetTextFaceW(dc, LF_FACESIZE, got);
        static char buf[4096];
        OUTLINETEXTMETRICW *o = (OUTLINETEXTMETRICW *)buf;
        int upem = GetOutlineTextMetricsW(dc, sizeof buf, o) ? (int)o->otmEMSquare : 2048;
        DWORD pairs = GetKerningPairsW(dc, 0, NULL);
        printf("font \"%ls\" weight %d italic %d: face \"%ls\" tmWeight %ld tmItalic %d em %d kp %lu\n", faces[f].face, faces[f].weight,
               faces[f].italic, got, tm.tmWeight, tm.tmItalic != 0, upem, pairs);
        SelectObject(dc, old);
        DeleteObject(font);
        design(dc, &faces[f], upem);
        for (int h = 6; h <= 60; h++) {
            font = make(&faces[f], h, 0);
            old = SelectObject(dc, font);
            GetTextMetricsW(dc, &tm);
            printf("cell %d tm %ld %ld %ld %ld %ld %ld %ld\n", h, tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading,
                   tm.tmAveCharWidth, tm.tmMaxCharWidth);
            SelectObject(dc, old);
            DeleteObject(font);
        }
        for (int h = 6; h <= 128; h++) {
            if (!asked(h))
                continue;
            for (int q = 0; q < (int)(sizeof QUALITIES / sizeof QUALITIES[0]); q++)
                measure(dc, &faces[f], -h, QUALITIES[q]);
        }
    }
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}
