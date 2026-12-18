/* DWBIDI.EXE / DWBIDI32.EXE: DirectWrite's IDWriteTextAnalyzer::AnalyzeBidi
 * (#808, #813) on Hebrew, Arabic and Latin text with the directional
 * marks (LRM, RLM, ALM), the explicit embeddings and overrides (RLE, LRE,
 * RLO, PDF), an isolate (RLI ... PDI, which Windows' DirectWrite takes as
 * neutrals) and paired brackets (UAX #9 rule N0).
 *
 * For each string it prints the sink's SetBidiLevel calls (position,
 * length, explicit level, resolved level) and checks every code unit's
 * levels against what Windows answers (Wine's dwrite tests, which pass on
 * Windows) or what UAX #9 gives. Then it orders each line for display by
 * the resolved levels (rule L2, brackets mirrored at odd levels, the
 * format characters left out), draws that with ExtTextOutW
 * (ETO_IGNORELANGUAGE: no reordering of GDI's own) and, for the lines
 * without Arabic (GDI would shape it) or isolates (Uniscribe has them),
 * checks that GDI's TextOutW of the logical text (through Uniscribe's
 * itemizer) draws the same pixels. The picture is saved as DWBIDI.BMP
 * beside the program: AnalyzeBidi's order on the left, TextOutW on the
 * right.
 *
 * Exit code: the number of failed checks; each prints a FAIL line.
 * Built by scripts/build-dwbidi-guest.sh; a program to run by hand
 * (`otw-vm --run`) and on Windows. OTW's tests hold its lines without it:
 * dwrite/analyzer.rs's dwbidi_lines_get_windows_levels_in_32_and_64_bit_programs
 * and usp10/gdi_tests.rs's
 * analyze_bidis_order_draws_as_gdi_draws_the_logical_text
 * (crates/otw-win32-dwrite/src/win32).
 */
#define COBJMACROS
#include <windows.h>
#include <dwrite.h>
#include <stdio.h>
#include <string.h>

static const GUID IID_Factory = {0xb859ee5a, 0xd838, 0x4b5b, {0xa2, 0xe8, 0x1a, 0xdc, 0x7d, 0x93, 0xdb, 0x48}};

#define MAX_TEXT 64

/* ── The program's text source ── */

typedef struct {
    IDWriteTextAnalysisSource iface;
    const WCHAR *text;
    UINT32 length;
    BOOL rtl;
} Source;

static HRESULT STDMETHODCALLTYPE src_qi(IDWriteTextAnalysisSource *This, REFIID riid, void **out) {
    (void)riid;
    *out = This;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE src_addref(IDWriteTextAnalysisSource *This) {
    (void)This;
    return 2;
}
static ULONG STDMETHODCALLTYPE src_release(IDWriteTextAnalysisSource *This) {
    (void)This;
    return 1;
}
static HRESULT STDMETHODCALLTYPE src_text_at(IDWriteTextAnalysisSource *This, UINT32 position, const WCHAR **text, UINT32 *count) {
    Source *s = (Source *)This;
    if (position >= s->length) {
        *text = NULL;
        *count = 0;
    } else {
        *text = s->text + position;
        *count = s->length - position;
    }
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE src_text_before(IDWriteTextAnalysisSource *This, UINT32 position, const WCHAR **text, UINT32 *count) {
    Source *s = (Source *)This;
    if (position == 0 || position > s->length) {
        *text = NULL;
        *count = 0;
    } else {
        *text = s->text;
        *count = position;
    }
    return S_OK;
}
static DWRITE_READING_DIRECTION STDMETHODCALLTYPE src_direction(IDWriteTextAnalysisSource *This) {
    return ((Source *)This)->rtl ? DWRITE_READING_DIRECTION_RIGHT_TO_LEFT : DWRITE_READING_DIRECTION_LEFT_TO_RIGHT;
}
static HRESULT STDMETHODCALLTYPE src_locale(IDWriteTextAnalysisSource *This, UINT32 position, UINT32 *count, const WCHAR **locale) {
    Source *s = (Source *)This;
    *count = s->length - position;
    *locale = L"en-us";
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE src_numbers(IDWriteTextAnalysisSource *This, UINT32 position, UINT32 *count, IDWriteNumberSubstitution **substitution) {
    Source *s = (Source *)This;
    *count = s->length - position;
    *substitution = NULL;
    return S_OK;
}

static IDWriteTextAnalysisSourceVtbl source_vtbl = {
    src_qi, src_addref, src_release, src_text_at, src_text_before, src_direction, src_locale, src_numbers,
};

/* ── The program's sink: every code unit's levels ── */

typedef struct {
    IDWriteTextAnalysisSink iface;
    UINT8 explicit_levels[MAX_TEXT];
    UINT8 resolved[MAX_TEXT];
    int calls;
    int bad;
} Sink;

static HRESULT STDMETHODCALLTYPE sink_qi(IDWriteTextAnalysisSink *This, REFIID riid, void **out) {
    (void)riid;
    *out = This;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE sink_addref(IDWriteTextAnalysisSink *This) {
    (void)This;
    return 2;
}
static ULONG STDMETHODCALLTYPE sink_release(IDWriteTextAnalysisSink *This) {
    (void)This;
    return 1;
}
static HRESULT STDMETHODCALLTYPE sink_script(IDWriteTextAnalysisSink *This, UINT32 position, UINT32 length, const DWRITE_SCRIPT_ANALYSIS *sa) {
    (void)This, (void)position, (void)length, (void)sa;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE sink_breaks(IDWriteTextAnalysisSink *This, UINT32 position, UINT32 length, const DWRITE_LINE_BREAKPOINT *bp) {
    (void)This, (void)position, (void)length, (void)bp;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE sink_bidi(IDWriteTextAnalysisSink *This, UINT32 position, UINT32 length, UINT8 explicit_level, UINT8 resolved) {
    Sink *s = (Sink *)This;
    printf(" [%u %u %u %u]", position, length, explicit_level, resolved);
    if (position + length > MAX_TEXT) {
        s->bad = 1;
        return E_FAIL;
    }
    memset(s->explicit_levels + position, explicit_level, length);
    memset(s->resolved + position, resolved, length);
    s->calls++;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE sink_numbers(IDWriteTextAnalysisSink *This, UINT32 position, UINT32 length, IDWriteNumberSubstitution *ns) {
    (void)This, (void)position, (void)length, (void)ns;
    return S_OK;
}

static IDWriteTextAnalysisSinkVtbl sink_vtbl = {
    sink_qi, sink_addref, sink_release, sink_script, sink_breaks, sink_bidi, sink_numbers,
};

/* ── The lines ── */

typedef struct {
    const char *name;
    const WCHAR *text;
    BOOL rtl;
    /* The levels per code unit, as digits. */
    const char *explicit_levels;
    const char *resolved;
    /* Drawn by TextOutW too (no Arabic, no isolates). */
    BOOL compare;
} Line;

static const Line lines[] = {
    /* #808: RLM after "!" holds it with the Hebrew before it. */
    {"Hebrew ! RLM ltr", L"\x05d0\x05d1\x05d2!\x200f", FALSE, "00000", "11111", TRUE},
    {"Hebrew ! ltr", L"\x05d0\x05d1\x05d2!", FALSE, "0000", "1110", TRUE},
    /* LRM after "!" holds it with the Latin before it. */
    {"abc ! LRM rtl", L"abc!\x200e", TRUE, "11111", "22222", TRUE},
    /* Not drawn against TextOutW: OTW's ExtTextOutW(ETO_RTLREADING) leaves
     * text with no complex script left to right. */
    {"abc ! rtl", L"abc!", TRUE, "1111", "2221", FALSE},
    /* ALM: Arabic, so the digits after it are Arabic numbers. */
    {"ALM 12 ltr", L"\x061c" L"12", FALSE, "000", "122", FALSE},
    /* Embeddings and overrides (X1-X8). */
    {"a RLE b c PDF d ltr", L"a\x202b" L"b c\x202c" L"d", FALSE, "0111110", "0022220", TRUE},
    {"x RLO abc PDF y ltr", L"x\x202e" L"abc\x202c" L"y", FALSE, "0111110", "0011110", TRUE},
    {"Hebrew LRE Hebrew 1 PDF rtl", L"\x05d0\x202a\x05d1 1\x202c", TRUE, "122222", "113344", TRUE},
    /* Wine's test_AnalyzeBidi, as Windows answers it. */
    {"LRE a b PDF ltr", L"\x202a" L"ab\x202c", FALSE, "2222", "0222", TRUE},
    {"a RLE PDF b rtl", L"a\x202b\x202c" L"b", TRUE, "1331", "2222", TRUE},
    {"RLI a b PDI ltr", L"\x2067" L"ab\x2069", FALSE, "0000", "0000", FALSE},
    {"a RLI b PDI c ltr", L"a \x2067" L"b\x2069 c", FALSE, "0000000", "0000000", FALSE},
    /* #813: paired brackets take the direction of what they hold. */
    {"a (b Hebrew) Hebrew ltr", L"a (b \x05d0) \x05d1", FALSE, "000000000", "000001001", TRUE},
    {"AB(CD[&ef]!)gh rtl", L"\x05d0\x05d1(\x05d2\x05d3[&ef]!)gh", TRUE, "11111111111111", "11111112211122", TRUE},
    {"Arabic book(s) rtl", L"\x0627\x0644 book(s)", TRUE, "1111111111", "1112222222", FALSE},
    {"Hebrew (Hebrew) abc ltr", L"\x05d0 (\x05d1) abc", FALSE, "000000000", "111110000", TRUE},
};
#define LINES (sizeof lines / sizeof lines[0])

static int failures;

static void fail(const char *what, const char *name) {
    printf("FAIL %s: %s\n", name, what);
    failures++;
}

/* ── Pictures ── */

#define W 360
#define ROW 28
#define H (ROW * (int)LINES + 8)

static DWORD *bits_a, *bits_b;

static void save_bmp(const char *path) {
    BITMAPFILEHEADER fh = {0};
    BITMAPINFOHEADER ih = {0};
    ih.biSize = sizeof ih;
    ih.biWidth = 2 * W;
    ih.biHeight = -H;
    ih.biPlanes = 1;
    ih.biBitCount = 32;
    fh.bfType = 0x4D42;
    fh.bfOffBits = sizeof fh + sizeof ih;
    fh.bfSize = fh.bfOffBits + 2 * W * H * 4;
    FILE *f = fopen(path, "wb");
    if (!f)
        return;
    fwrite(&fh, sizeof fh, 1, f);
    fwrite(&ih, sizeof ih, 1, f);
    for (int y = 0; y < H; y++) {
        fwrite(bits_a + y * W, 4, W, f);
        fwrite(bits_b + y * W, 4, W, f);
    }
    fclose(f);
}

static int same_rows(int y, int h) {
    return memcmp(bits_a + y * W, bits_b + y * W, (size_t)h * W * 4) == 0;
}

static HDC dib(DWORD **bits) {
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -H;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)bits, NULL, 0);
    SelectObject(dc, bmp);
    PatBlt(dc, 0, 0, W, H, WHITENESS);
    return dc;
}

static BOOL is_format(WCHAR c) {
    return c == 0x200e || c == 0x200f || c == 0x061c || (c >= 0x202a && c <= 0x202e) || (c >= 0x2066 && c <= 0x2069);
}

static WCHAR mirrored(WCHAR c) {
    switch (c) {
    case '(': return ')';
    case ')': return '(';
    case '[': return ']';
    case ']': return '[';
    default: return c;
    }
}

/* Rule L2: from the highest level down to the lowest odd one, every run
 * at that level or above reversed; brackets at odd levels mirrored, the
 * format characters left out. */
static int visual(const WCHAR *text, const UINT8 *levels, int n, WCHAR *out) {
    int order[MAX_TEXT];
    int high = 0, low_odd = 255;
    for (int i = 0; i < n; i++) {
        order[i] = i;
        if (levels[i] > high)
            high = levels[i];
        if ((levels[i] & 1) && levels[i] < low_odd)
            low_odd = levels[i];
    }
    for (int level = high; level >= low_odd && level > 0; level--) {
        for (int i = 0; i < n;) {
            if (levels[order[i]] < level) {
                i++;
                continue;
            }
            int j = i;
            while (j < n && levels[order[j]] >= level)
                j++;
            for (int a = i, b = j - 1; a < b; a++, b--) {
                int t = order[a];
                order[a] = order[b];
                order[b] = t;
            }
            i = j;
        }
    }
    int m = 0;
    for (int i = 0; i < n; i++) {
        WCHAR c = text[order[i]];
        if (is_format(c))
            continue;
        out[m++] = (levels[order[i]] & 1) ? mirrored(c) : c;
    }
    return m;
}

int main(void) {
    printf("DWBIDI pointer size %d\n", (int)sizeof(void *));
    IDWriteFactory *factory = NULL;
    HRESULT hr = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, &IID_Factory, (IUnknown **)&factory);
    printf("DWriteCreateFactory hr=%08lx\n", (unsigned long)hr);
    if (FAILED(hr))
        return 100;
    IDWriteTextAnalyzer *analyzer = NULL;
    hr = IDWriteFactory_CreateTextAnalyzer(factory, &analyzer);
    printf("CreateTextAnalyzer hr=%08lx\n", (unsigned long)hr);
    if (FAILED(hr))
        return 100;

    HDC a = dib(&bits_a), b = dib(&bits_b);
    HFONT font = CreateFontW(-20, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"DejaVu Sans");
    SelectObject(a, font);
    SelectObject(b, font);
    SetBkMode(a, TRANSPARENT);
    SetBkMode(b, TRANSPARENT);

    for (size_t k = 0; k < LINES; k++) {
        const Line *line = &lines[k];
        Source source = {{&source_vtbl}, line->text, (UINT32)wcslen(line->text), line->rtl};
        Sink sink = {{&sink_vtbl}, {0}, {0}, 0, 0};
        memset(sink.explicit_levels, 0xFF, sizeof sink.explicit_levels);
        memset(sink.resolved, 0xFF, sizeof sink.resolved);
        printf("bidi %s:", line->name);
        hr = IDWriteTextAnalyzer_AnalyzeBidi(analyzer, &source.iface, 0, source.length, &sink.iface);
        printf(" hr=%08lx\n", (unsigned long)hr);
        char explicit_levels[MAX_TEXT + 1], resolved[MAX_TEXT + 1];
        int n = (int)source.length;
        for (int i = 0; i < n; i++) {
            explicit_levels[i] = (char)('0' + sink.explicit_levels[i]);
            resolved[i] = (char)('0' + sink.resolved[i]);
        }
        explicit_levels[n] = resolved[n] = 0;
        printf("levels %s: explicit %s resolved %s\n", line->name, explicit_levels, resolved);
        if (FAILED(hr) || sink.bad)
            fail("AnalyzeBidi failed", line->name);
        if (strcmp(explicit_levels, line->explicit_levels) != 0)
            fail("explicit levels", line->name), printf("  want %s\n", line->explicit_levels);
        if (strcmp(resolved, line->resolved) != 0)
            fail("resolved levels", line->name), printf("  want %s\n", line->resolved);

        WCHAR shown[MAX_TEXT];
        int m = visual(line->text, sink.resolved, n, shown);
        int y = 4 + ROW * (int)k;
        ExtTextOutW(a, 4, y, ETO_IGNORELANGUAGE, NULL, shown, (UINT)m, NULL);
        ExtTextOutW(b, 4, y, line->rtl ? ETO_RTLREADING : 0, NULL, line->text, (UINT)n, NULL);
        if (line->compare) {
            GdiFlush();
            if (same_rows(y - 2, ROW))
                printf("line %s: AnalyzeBidi's order draws as TextOutW\n", line->name);
            else
                fail("AnalyzeBidi's order does not draw as TextOutW", line->name);
        }
    }

    char path[MAX_PATH];
    DWORD len = GetModuleFileNameA(NULL, path, MAX_PATH);
    while (len > 0 && path[len - 1] != '\\')
        len--;
    strcpy(path + len, "DWBIDI.BMP");
    save_bmp(path);
    printf("saved %s\n", path);
    IDWriteTextAnalyzer_Release(analyzer);
    IDWriteFactory_Release(factory);
    printf("DWBIDI done, %d failed\n", failures);
    return failures;
}
