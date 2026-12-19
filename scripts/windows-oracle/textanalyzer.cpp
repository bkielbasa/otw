// What DirectWrite's text analyzer says of a few strings (#439): the
// script runs AnalyzeScript reports (script number and shapes), the bidi
// levels of AnalyzeBidi, the line breakpoints of AnalyzeLineBreakpoints,
// what AnalyzeNumberSubstitution hands the sink, and for LiberationSans
// (OTW's fonts/, the same file on both sides) GetGlyphs' cluster map,
// text and glyph properties, and the advances and offsets of
// GetGlyphPlacements and GetGdiCompatibleGlyphPlacements; GetScriptProperties
// and GetTextComplexity of IDWriteTextAnalyzer1. WPF measures all its text
// through these (DirectWriteForwarder).
//
// And AnalyzeBidi at length (#834, `bidi834`, after the rest): the
// explicit and resolved levels of LRO, the isolates, unmatched PDFs,
// embeddings to and past the depth limit, bracket pairs with every kind
// of text before, inside and after them, and parts of a text given with
// a position (with what the source is asked for them). Its lines,
// condensed, are crates/otw-win32-dwrite/src/win32/dwrite/testdata/
// analyzebidi-windows.txt.
//
// Build: cl /nologo /EHsc textanalyzer.cpp dwrite.lib
// Run:   textanalyzer.exe PATH\LiberationSans-Regular.ttf
#include <windows.h>
#include <dwrite_1.h>
#include <stdio.h>
#include <string>
#include <vector>

struct Source : IDWriteTextAnalysisSource {
    const wchar_t* text;
    UINT32 length;
    DWRITE_READING_DIRECTION direction;
    IDWriteNumberSubstitution* substitution;
    bool quiet = false;
    ULONG refs = 1;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID, void** out) override { *out = this; return S_OK; }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override { return --refs; }
    HRESULT STDMETHODCALLTYPE GetTextAtPosition(UINT32 position, WCHAR const** text_out, UINT32* count) override {
        if (!quiet) printf("  source GetTextAtPosition %u\n", position);
        if (position >= length) { *text_out = nullptr; *count = 0; return S_OK; }
        *text_out = text + position;
        *count = length - position;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetTextBeforePosition(UINT32 position, WCHAR const** text_out, UINT32* count) override {
        if (!quiet) printf("  source GetTextBeforePosition %u\n", position);
        if (position == 0 || position > length) { *text_out = nullptr; *count = 0; return S_OK; }
        *text_out = text;
        *count = position;
        return S_OK;
    }
    DWRITE_READING_DIRECTION STDMETHODCALLTYPE GetParagraphReadingDirection() override {
        if (!quiet) printf("  source GetParagraphReadingDirection\n");
        return direction;
    }
    HRESULT STDMETHODCALLTYPE GetLocaleName(UINT32 position, UINT32* count, WCHAR const** locale) override {
        if (!quiet) printf("  source GetLocaleName %u\n", position);
        *count = length - position;
        *locale = L"en-us";
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetNumberSubstitution(UINT32 position, UINT32* count, IDWriteNumberSubstitution** out) override {
        if (!quiet) printf("  source GetNumberSubstitution %u\n", position);
        *count = length - position;
        *out = substitution;
        if (substitution) substitution->AddRef();
        return S_OK;
    }
};

struct Sink : IDWriteTextAnalysisSink {
    ULONG refs = 1;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID, void** out) override { *out = this; return S_OK; }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override { return --refs; }
    HRESULT STDMETHODCALLTYPE SetScriptAnalysis(UINT32 position, UINT32 length, DWRITE_SCRIPT_ANALYSIS const* sa) override {
        printf("  script %u %u script=%u shapes=%u\n", position, length, sa->script, sa->shapes);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetLineBreakpoints(UINT32 position, UINT32 length, DWRITE_LINE_BREAKPOINT const* bp) override {
        printf("  breakpoints %u %u:", position, length);
        for (UINT32 i = 0; i < length; i++)
            printf(" %u%u%c%c", bp[i].breakConditionBefore, bp[i].breakConditionAfter, bp[i].isWhitespace ? 'w' : '-', bp[i].isSoftHyphen ? 's' : '-');
        printf("\n");
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetBidiLevel(UINT32 position, UINT32 length, UINT8 explicit_level, UINT8 resolved) override {
        printf("  bidi %u %u explicit=%u resolved=%u\n", position, length, explicit_level, resolved);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetNumberSubstitution(UINT32 position, UINT32 length, IDWriteNumberSubstitution* ns) override {
        printf("  numbers %u %u %s\n", position, length, ns ? "object" : "null");
        return S_OK;
    }
};

static const wchar_t* STRINGS[] = {
    L"Hello from WPF",
    L"Clicks: 0",
    L"a b\r\nc\td",
    L"abc 123 \x05E9\x05DC\x05D5\x05DD!",
    L"\x65E5\x672C\x8A9E\x30C6\x30AD\x30B9\x30C8.",
    L"x-y (z) \"q\", 3.5%",
    L"e\x0301 \xD83D\xDE00 A",
    L"\x0391\x03B2\x03B3 \x0416\x0436 \x0627\x0644",
    L"\x00AD\x200B\x00A0 \x2028z",
    // #808, #813: directional marks, embeddings, an override, an
    // isolate and paired brackets (AnalyzeBidi's explicit and resolved
    // levels).
    L"\x05D0\x05D1\x05D2!\x200F",
    L"abc!\x200E",
    L"\x061C" L"12",
    L"a\x202B" L"b c\x202C" L"d",
    L"x\x202E" L"abc\x202C" L"y",
    L"\x05D0\x202A\x05D1 1\x202C",
    L"a \x2067" L"b\x2069 c",
    L"a (b \x05D0) \x05D1",
    L"\x05D0\x05D1(\x05D2\x05D3[&ef]!)gh",
    L"\x0627\x0644 book(s)",
    L"",
};

static void hr_line(const char* what, HRESULT hr) { printf("  %s hr=0x%08lx\n", what, (unsigned long)hr); }

// #834: AnalyzeBidi alone, of what #818's run left out. H is a Hebrew
// letter; the codes by name.
#define LRE L"\x202A"
#define RLE L"\x202B"
#define PDF L"\x202C"
#define LRO L"\x202D"
#define RLO L"\x202E"
#define LRI L"\x2066"
#define RLI L"\x2067"
#define FSI L"\x2068"
#define PDI L"\x2069"
#define H1 L"\x05D0"
#define H2 L"\x05D1"
#define H3 L"\x05D2"

struct BidiCase { const char* name; std::wstring text; };
struct BidiPart { const char* name; std::wstring text; UINT32 position, length; };

static std::wstring repeat(const std::wstring& unit, int n) {
    std::wstring out;
    for (int i = 0; i < n; i++) out += unit;
    return out;
}

static void bidi_of(IDWriteTextAnalyzer* analyzer, IDWriteNumberSubstitution* substitution, const std::wstring& text, UINT32 position, UINT32 length, bool quiet) {
    printf("text");
    for (wchar_t c : text) printf(" %04x", c);
    printf("\n");
    for (int rtl = 0; rtl < 2; rtl++) {
        Source source;
        source.text = text.c_str();
        source.length = (UINT32)text.size();
        source.direction = rtl ? DWRITE_READING_DIRECTION_RIGHT_TO_LEFT : DWRITE_READING_DIRECTION_LEFT_TO_RIGHT;
        source.substitution = rtl ? substitution : nullptr;
        source.quiet = quiet;
        Sink sink;
        printf(" paragraph %s\n", rtl ? "rtl" : "ltr");
        hr_line("AnalyzeBidi", analyzer->AnalyzeBidi(&source, position, length, &sink));
    }
}

// A pattern's text: a letter is itself, H a Hebrew letter, N an
// Arabic-Indic digit, M a combining acute, E RLE, e LRE, O RLO, o LRO,
// P PDF, I RLI, i PDI; the rest as written.
static std::wstring decode(const char* pattern) {
    std::wstring out;
    for (const char* p = pattern; *p; p++) {
        switch (*p) {
        case 'H': out += L'\x05D0'; break;
        case 'N': out += L'\x0661'; break;
        case 'M': out += L'\x0301'; break;
        case 'E': out += L'\x202B'; break;
        case 'e': out += L'\x202A'; break;
        case 'O': out += L'\x202E'; break;
        case 'o': out += L'\x202D'; break;
        case 'P': out += L'\x202C'; break;
        case 'I': out += L'\x2067'; break;
        case 'i': out += L'\x2069'; break;
        default: out += (wchar_t)*p; break;
        }
    }
    return out;
}

static void bidi834(IDWriteTextAnalyzer* analyzer, IDWriteNumberSubstitution* substitution) {
    std::vector<BidiCase> cases = {
        // LRO itself.
        {"a LRO H H PDF b", L"a" LRO H1 H2 PDF L"b"},
        {"LRO H H PDF", LRO H1 H2 PDF},
        {"H LRO a H PDF H", H1 LRO L"a" H2 PDF H3},
        {"LRO H 1 PDF", LRO H1 L" 1" PDF},
        // LRI, RLI and FSI.
        {"a LRI H H PDI b", L"a " LRI H1 H2 PDI L" b"},
        {"a RLI H H PDI b", L"a " RLI H1 H2 PDI L" b"},
        {"a FSI H H PDI b", L"a " FSI H1 H2 PDI L" b"},
        {"a FSI b H PDI c", L"a " FSI L"b" H1 PDI L" c"},
        {"H LRI a PDI H", H1 L" " LRI L"a" PDI L" " H2},
        {"H RLI a PDI H", H1 L" " RLI L"a" PDI L" " H2},
        {"H FSI a PDI H", H1 L" " FSI L"a" PDI L" " H2},
        {"LRI a b PDI", LRI L"ab" PDI},
        {"FSI a b PDI", FSI L"ab" PDI},
        {"FSI H H PDI", FSI H1 H2 PDI},
        {"RLI H H PDI", RLI H1 H2 PDI},
        {"LRI H H PDI", LRI H1 H2 PDI},
        {"a LRIH PDIb (no spaces)", L"a" LRI H1 PDI L"b"},
        {"a RLIH PDIb (no spaces)", L"a" RLI H1 PDI L"b"},
        {"H LRIa PDIH (no spaces)", H1 LRI L"a" PDI H2},
        {"H RLI 1 PDI a", H1 RLI L"1" PDI L"a"},
        {"a RLI 1 PDI H", L"a" RLI L"1" PDI H1},
        // Unmatched isolates.
        {"a PDI b", L"a" PDI L"b"},
        {"a PDI H", L"a" PDI H1},
        {"a RLI b", L"a" RLI L"b"},
        {"H LRI H", H1 LRI H2},
        {"a RLI H", L"a" RLI H1},
        {"a RLI", L"a" RLI},
        // A PDF with nothing to close.
        {"PDF a b", PDF L"ab"},
        {"a PDF H", L"a" PDF H1},
        {"H PDF a", H1 PDF L"a"},
        {"a PDF PDF b", L"a" PDF PDF L"b"},
        {"a RLE b PDF PDF c", L"a" RLE L"b" PDF PDF L"c"},
        {"a RLE b PDF PDF H", L"a" RLE L"b" PDF PDF H1},
        {"a LRE H PDF PDF RLE b PDF c", L"a" LRE H1 PDF PDF RLE L"b" PDF L"c"},
        // Nested embeddings, overrides inside embeddings and the other
        // way round.
        {"RLE LRE a PDF PDF b", RLE LRE L"a" PDF PDF L"b"},
        {"a RLE b LRE c PDF d PDF e", L"a" RLE L"b" LRE L"c" PDF L"d" PDF L"e"},
        {"a RLE H LRE H PDF H PDF H", L"a" RLE H1 LRE H2 PDF H3 PDF H1},
        {"RLE a LRO H b PDF c PDF", RLE L"a" LRO H1 L"b" PDF L"c" PDF},
        {"LRE RLO a b c PDF H PDF", LRE RLO L"abc" PDF H1 PDF},
        {"RLO a LRE b PDF c PDF d", RLO L"a" LRE L"b" PDF L"c" PDF L"d"},
        {"LRO H RLE H a PDF H PDF H", LRO H1 RLE H2 L"a" PDF H3 PDF H1},
        {"RLO a RLO b PDF c PDF d", RLO L"a" RLO L"b" PDF L"c" PDF L"d"},
        {"RLO a LRO b PDF c PDF d", RLO L"a" LRO L"b" PDF L"c" PDF L"d"},
        {"RLE RLE RLE a PDF b PDF c PDF d", RLE RLE RLE L"a" PDF L"b" PDF L"c" PDF L"d"},
        {"LRE LRE a PDF b PDF c", LRE LRE L"a" PDF L"b" PDF L"c"},
        // Overrides and embeddings across isolates.
        {"RLO a RLI b PDI c PDF d", RLO L"a" RLI L"b" PDI L"c" PDF L"d"},
        {"RLI RLO a b PDI c d", RLI RLO L"ab" PDI L"cd"},
        {"RLE a RLI b PDF c PDI d", RLE L"a" RLI L"b" PDF L"c" PDI L"d"},
        {"a LRI RLE b PDI c PDF d", L"a" LRI RLE L"b" PDI L"c" PDF L"d"},
        // Brackets under an override.
        {"RLO (a) PDF", RLO L"(a)" PDF},
        {"a RLO (b H) PDF H", L"a " RLO L"(b " H1 L")" PDF L" " H2},
        {"LRO H (H) PDF", LRO H1 L" (" H2 L")" PDF},
        {"H LRO (a) PDF H", H1 L" " LRO L"(a)" PDF L" " H2},
        {"a ( RLO b H ) PDF H: the pair across an override", L"a (" RLO L"b " H1 L")" PDF L" " H2},
        {"a RLE (b H) PDF H", L"a " RLE L"(b " H1 L")" PDF L" " H2},
        {"a ( RLE b H PDF ) H: the pair round an embedding", L"a (" RLE L"b " H1 PDF L") " H2},
        // U+2329/U+232A against U+3008/U+3009.
        {"a 2329 b H 232A H", L"a \x2329" L"b " H1 L"\x232A " H2},
        {"a 3008 b H 3009 H", L"a \x3008" L"b " H1 L"\x3009 " H2},
        {"a 2329 b H 3009 H", L"a \x2329" L"b " H1 L"\x3009 " H2},
        {"a 3008 b H 232A H", L"a \x3008" L"b " H1 L"\x232A " H2},
        {"a ( b H ] H: no pair", L"a (b " H1 L"] " H2},
        {"a [ b H ) H: no pair", L"a [b " H1 L") " H2},
        {"a ( [ b H ) ] H", L"a ([b " H1 L")] " H2},
        {"a [ ( b H ] ) H", L"a [(b " H1 L"]) " H2},
        // A bracket followed by a combining mark.
        {"H (H) 0301 a", H1 L" (" H2 L")\x0301" L"a"},
        {"a (b) 0301 H", L"a (b)\x0301" H1},
        {"H ( 0301 H) a", H1 L" (\x0301" H2 L")a"},
        {"a (b H) 0301 H", L"a (b " H1 L")\x0301 " H2},
        {"H (H) a: no mark", H1 L" (" H2 L")a"},
        {"a (b) H: no mark", L"a (b)" H1},
        {"H 0301 ! a", H1 L"\x0301!a"},
        {"a ! 0301 H", L"a!\x0301" H1},
        {"H ! 0301 H in ltr", H1 L"!\x0301" H2},
        // Second round: neutrals and brackets beside an embedding.
        {"a ( RLE b PDF ) c", L"a (" RLE L"b" PDF L") c"},
        {"a ( RLE H PDF ) c", L"a (" RLE H1 PDF L") c"},
        {"a ( RLE PDF ) c", L"a (" RLE PDF L") c"},
        {"a ( RLE PDF ) H", L"a (" RLE PDF L") " H1},
        {"a ( LRE H PDF ) c", L"a (" LRE H1 PDF L") c"},
        {"a ( LRE b PDF ) H", L"a (" LRE L"b" PDF L") " H1},
        {"a ( RLE b H PDF ] H: no pair", L"a (" RLE L"b " H1 PDF L"] " H2},
        {"a ( RLE b H PDF: no closing bracket", L"a (" RLE L"b " H1 PDF},
        {"a ! RLE b H PDF ! H", L"a !" RLE L"b " H1 PDF L"! " H2},
        {"a ! RLE b PDF ! c", L"a !" RLE L"b" PDF L"! c"},
        {"a sp RLE b PDF sp c", L"a " RLE L"b" PDF L" c"},
        {"a sp ! RLE b PDF ! sp c", L"a !" RLE L"b" PDF L"! c"},
        {"a ! sp RLE b PDF sp ! c", L"a ! " RLE L"b" PDF L" ! c"},
        {"a ! ! RLE b PDF ! ! c", L"a !!" RLE L"b" PDF L"!! c"},
        {"a ( sp RLE b H PDF sp ) H", L"a ( " RLE L"b " H1 PDF L" ) " H2},
        {"a ( RLE b PDF c ) H", L"a (" RLE L"b" PDF L"c) " H1},
        {"a ( c RLE b PDF ) H", L"a (c" RLE L"b" PDF L") " H1},
        {"H ( LRE a H PDF ) a", H1 L" (" LRE L"a " H2 PDF L") a"},
        {"H ! LRE a PDF ! H", H1 L" !" LRE L"a" PDF L"! " H2},
        {"a ! RLO b PDF ! c", L"a !" RLO L"b" PDF L"! c"},
        {"a ! LRE b PDF ! c", L"a !" LRE L"b" PDF L"! c"},
        {"H ! LRE H PDF ! H in ltr", H1 L"!" LRE H2 PDF L"!" H3},
        {"a 1 RLE b PDF 1 c", L"a1" RLE L"b" PDF L"1c"},
        {"H 1 LRE b PDF 1 H", H1 L"1" LRE L"b" PDF L"1" H2},
        {"a ! RLE PDF ! c: an empty embedding", L"a!" RLE PDF L"!c"},
        {"a ! RLE PDF ! H: an empty embedding", L"a!" RLE PDF L"!" H1},
        {"a ! RLE RLE b PDF PDF ! c", L"a!" RLE RLE L"b" PDF PDF L"!c"},
        {"a ! RLE LRE b PDF PDF ! c", L"a!" RLE LRE L"b" PDF PDF L"!c"},
        {"a ! RLE ! b ! PDF ! c", L"a!" RLE L"!b!" PDF L"!c"},
        {"a ! RLE ! H ! PDF ! c", L"a!" RLE L"!" H1 L"!" PDF L"!c"},
        {"a ! LRE ! H ! PDF ! c", L"a!" LRE L"!" H1 L"!" PDF L"!c"},
        {"! RLE b PDF !", L"!" RLE L"b" PDF L"!"},
        {"! LRE H PDF !", L"!" LRE H1 PDF L"!"},
        {"a ! PDF ! H: a PDF with nothing to close", L"a!" PDF L"!" H1},
        {"a ! RLI b PDI ! c", L"a!" RLI L"b" PDI L"!c"},
        {"a ( RLI b H PDI ) H", L"a (" RLI L"b " H1 PDI L") " H2},
        // N0 with nothing of the embedding's direction inside.
        {"a (H) b", L"a (" H1 L") b"},
        {"a (H) H", L"a (" H1 L") " H2},
        {"H (a) H", H1 L" (a) " H2},
        {"H (a) b", H1 L" (a) b"},
        {"a (1) H", L"a (1) " H1},
        {"H (1) a", H1 L" (1) a"},
        {"(H) a", L"(" H1 L") a"},
        {"(a) H", L"(a) " H1},
        {"a (!) H", L"a (!) " H1},
    };
    // Codes past the depth limit: N RLE, then N alternating RLE and LRE.
    static const int rle_counts[] = {29, 30, 31, 32, 59, 60, 61, 62, 63, 64, 65, 70};
    static const int alt_counts[] = {58, 59, 60, 61, 62, 63, 64, 121, 122, 123, 124, 125, 126, 127, 128, 130};
    static char names[96][64];
    int named = 0;
    for (int n : rle_counts) {
        sprintf(names[named], "x %d RLE a %d PDF y", n, n);
        cases.push_back({names[named++], L"x" + repeat(RLE, n) + L"a" + repeat(PDF, n) + L"y"});
    }
    for (int n : alt_counts) {
        sprintf(names[named], "x %d RLE LRE alternating a %d PDF y", n, n);
        std::wstring codes;
        for (int i = 0; i < n; i++) codes += (i % 2 == 0) ? RLE : LRE;
        cases.push_back({names[named++], L"x" + codes + L"a" + repeat(PDF, n) + L"y"});
    }
    for (int n : {60, 61, 62, 63}) {
        sprintf(names[named], "x %d LRE a %d PDF y", n, n);
        cases.push_back({names[named++], L"x" + repeat(LRE, n) + L"a" + repeat(PDF, n) + L"y"});
    }
    for (int n : {61, 62, 63, 64}) {
        // An override past the limit, and an embedding after overflowing ones closed.
        sprintf(names[named], "x %d RLE RLO a PDF b %d PDF y", n, n);
        cases.push_back({names[named++], L"x" + repeat(RLE, n) + RLO L"a" PDF L"b" + repeat(PDF, n) + L"y"});
    }
    // Brackets nested deeper than the pairing stack.
    for (int n : {15, 16, 17, 31, 32, 33, 62, 63, 64, 65, 100, 126, 127, 128, 129, 255, 256, 257, 600}) {
        sprintf(names[named], "a %d ( b H %d ) H", n, n);
        cases.push_back({names[named++], L"a " + repeat(L"(", n) + L"b " H1 + repeat(L")", n) + L" " H2});
    }
    for (const BidiCase& c : cases) {
        printf("bidi834 %s\n", c.name);
        bidi_of(analyzer, substitution, c.text, 0, (UINT32)c.text.size(), true);
    }
    // Third round: a bracket pair with every kind of text before it,
    // inside it and after it, by pattern (see `decode`).
    {
        static const char* const outside[] = {"", "a", "H", "1"};
        static const char* const inside[] = {"", "a", "H", "1", "!", "aH", "Ha", "a1", "1a", "H1", "1H", "N", "a!H", "H!a"};
        std::vector<std::string> patterns;
        for (const char* x : outside)
            for (const char* y : inside)
                for (const char* z : outside)
                    patterns.push_back(std::string(x) + "(" + y + ")" + z);
        // The same with "!" for the brackets: neutrals that are no pair.
        for (const char* x : outside)
            for (const char* y : {"", "a", "H", "1", "N"})
                for (const char* z : outside)
                    patterns.push_back(std::string(x) + "!" + y + "!" + z);
        // An embedding inside the pair, or the pair's brackets in two
        // embeddings.
        static const char* const embedded[] = {"EaP", "EHP", "eaP", "eHP", "EP", "eP", "OaP", "oHP", "cEaP", "EaPc", "HeaP", "eaPH", "cEHP", "HeHP", "IaHi", "E1P", "e1P"};
        for (const char* x : {"a", "H"})
            for (const char* y : embedded)
                for (const char* z : {"a", "H"})
                    patterns.push_back(std::string(x) + "(" + y + ")" + z);
        for (const char* t : {"aE(PbE)Pc", "aE(PHE)Pc", "He(Pbe)PH", "He(PHe)PH", "aE(P)c", "a(E)Pc", "aE(bPc)d", "a(bEc)Pd", "HE(aP)H", "H(aE)PH"})
            patterns.push_back(t);
        // Nested and crossing pairs.
        for (const char* x : {"a", "H"})
            for (const char* y1 : {"", "a", "H"})
                for (const char* y2 : {"a", "H", ""})
                    for (const char* y3 : {"", "a", "H"})
                        for (const char* z : {"a", "H"})
                            patterns.push_back(std::string(x) + "(" + y1 + "[" + y2 + "]" + y3 + ")" + z);
        for (const char* t : {"a(H[b)H]c", "H(a[H)a]H", "a(H)[H]b", "a(H)(b)H", "H(a)(H)a", "a(H))H", "a((H)H", "a)H(b", "H)a(H", "a(H]H", "a[H)H",
                              "a (H) H", "a ( H ) H", "a( H )H", "H (1) a", "H ( 1 ) a", "H(N)a", "H (N) a", "a(1)H", "a(N)H", "1(H)1", "1(a)1", "N(a)N", "N(H)a",
                              "a(HM)H", "a(H)MH", "a(MH)H", "H(a)Mb", "(H)", "(a)", "(1)", "()", "(H", "H)", "a(H", "H)a", "a(H)", "(H)a"})
            patterns.push_back(t);
        for (const std::string& pattern : patterns) {
            printf("bidi834 pattern %s\n", pattern.c_str());
            std::wstring text = decode(pattern.c_str());
            bidi_of(analyzer, substitution, text, 0, (UINT32)text.size(), true);
        }
    }
    // A part of a text (position > 0): inside an embedding, after an
    // Arabic letter, inside a bracket pair, after an override.
    std::vector<BidiPart> parts = {
        {"a RLE b c PDF d: b c", L"a" RLE L"b c" PDF L"d", 2, 3},
        {"a RLE b c PDF d: c PDF d", L"a" RLE L"b c" PDF L"d", 4, 3},
        {"a RLE b c PDF d: RLE on", L"a" RLE L"b c" PDF L"d", 1, 6},
        {"x RLO a b c PDF y: b c", L"x" RLO L"abc" PDF L"y", 3, 2},
        {"x RLO a b c PDF y: PDF y", L"x" RLO L"abc" PDF L"y", 5, 2},
        {"ARABIC 1 2: the digits", L"\x0627 12", 2, 2},
        {"ARABIC 1 2: from the space", L"\x0627 12", 1, 3},
        {"H 1 2: the digits", H1 L" 12", 2, 2},
        {"H ! a: from the mark", H1 L"!a", 1, 2},
        {"H H ! : the mark alone", H1 H2 L"!", 2, 1},
        {"a (b H) H: from b", L"a (b " H1 L") " H2, 3, 6},
        {"a (b H) H: from the closing bracket", L"a (b " H1 L") " H2, 6, 3},
        {"a b LF H c: the second paragraph", L"ab\n" H1 L"c", 3, 2},
        {"a RLI H PDI b: inside", L"a" RLI H1 PDI L"b", 2, 3},
        {"LRE H a PDF: inside", LRE H1 L"a" PDF, 1, 2},
    };
    for (const BidiPart& p : parts) {
        printf("bidi834 part %u %u of %s\n", p.position, p.length, p.name);
        bidi_of(analyzer, substitution, p.text, p.position, p.length, false);
    }
}

int wmain(int argc, wchar_t** argv) {
    IDWriteFactory* factory = nullptr;
    if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory), (IUnknown**)&factory))) return 1;
    IDWriteTextAnalyzer* analyzer = nullptr;
    hr_line("CreateTextAnalyzer", factory->CreateTextAnalyzer(&analyzer));
    IDWriteTextAnalyzer1* analyzer1 = nullptr;
    hr_line("QueryInterface IDWriteTextAnalyzer1", analyzer->QueryInterface(__uuidof(IDWriteTextAnalyzer1), (void**)&analyzer1));
    IDWriteNumberSubstitution* substitution = nullptr;
    hr_line("CreateNumberSubstitution", factory->CreateNumberSubstitution(DWRITE_NUMBER_SUBSTITUTION_METHOD_FROM_CULTURE, L"en-us", FALSE, &substitution));
    IDWriteFontFace* face = nullptr;
    if (argc > 1) {
        IDWriteFontFile* file = nullptr;
        hr_line("CreateFontFileReference", factory->CreateFontFileReference(argv[1], nullptr, &file));
        if (file) hr_line("CreateFontFace", factory->CreateFontFace(DWRITE_FONT_FACE_TYPE_TRUETYPE, 1, &file, 0, DWRITE_FONT_SIMULATIONS_NONE, &face));
    }
    for (const wchar_t* text : STRINGS) {
        UINT32 length = (UINT32)wcslen(text);
        printf("text");
        for (UINT32 i = 0; i < length; i++) printf(" %04x", text[i]);
        printf("\n");
        for (int rtl = 0; rtl < 2; rtl++) {
            Source source;
            source.text = text;
            source.length = length;
            source.direction = rtl ? DWRITE_READING_DIRECTION_RIGHT_TO_LEFT : DWRITE_READING_DIRECTION_LEFT_TO_RIGHT;
            source.substitution = rtl ? substitution : nullptr;
            Sink sink;
            printf(" paragraph %s\n", rtl ? "rtl" : "ltr");
            if (!rtl) {
                hr_line("AnalyzeScript", analyzer->AnalyzeScript(&source, 0, length, &sink));
                hr_line("AnalyzeLineBreakpoints", analyzer->AnalyzeLineBreakpoints(&source, 0, length, &sink));
            }
            hr_line("AnalyzeBidi", analyzer->AnalyzeBidi(&source, 0, length, &sink));
            hr_line("AnalyzeNumberSubstitution", analyzer->AnalyzeNumberSubstitution(&source, 0, length, &sink));
        }
        if (length > 2) {
            // A part of the text: positions are the text's.
            Source source;
            source.text = text;
            source.length = length;
            source.direction = DWRITE_READING_DIRECTION_LEFT_TO_RIGHT;
            source.substitution = nullptr;
            Sink sink;
            printf(" part 1 %u\n", length - 2);
            hr_line("AnalyzeScript", analyzer->AnalyzeScript(&source, 1, length - 2, &sink));
            hr_line("AnalyzeLineBreakpoints", analyzer->AnalyzeLineBreakpoints(&source, 1, length - 2, &sink));
        }
        if (analyzer1) {
            BOOL simple = FALSE;
            UINT32 simple_length = 0;
            std::vector<UINT16> indices(length + 1);
            HRESULT hr = face ? analyzer1->GetTextComplexity(text, length, face, &simple, &simple_length, indices.data()) : E_FAIL;
            printf("  GetTextComplexity hr=0x%08lx simple=%d length=%u\n", (unsigned long)hr, simple, simple_length);
        }
        if (!face || length == 0) continue;
        for (int rtl = 0; rtl < 2; rtl++) {
            DWRITE_SCRIPT_ANALYSIS sa = {};
            // The script of the first run, as AnalyzeScript gives it.
            struct First : Sink {
                DWRITE_SCRIPT_ANALYSIS* out; bool set = false;
                HRESULT STDMETHODCALLTYPE SetScriptAnalysis(UINT32, UINT32, DWRITE_SCRIPT_ANALYSIS const* s) override { if (!set) { *out = *s; set = true; } return S_OK; }
            } first;
            first.out = &sa;
            Source source;
            source.text = text; source.length = length; source.direction = DWRITE_READING_DIRECTION_LEFT_TO_RIGHT; source.substitution = nullptr;
            analyzer->AnalyzeScript(&source, 0, length, &first);
            UINT32 max = length * 3 / 2 + 16, count = 0;
            std::vector<UINT16> clusters(length), glyphs(max);
            std::vector<DWRITE_SHAPING_TEXT_PROPERTIES> tprops(length);
            std::vector<DWRITE_SHAPING_GLYPH_PROPERTIES> gprops(max);
            HRESULT hr = analyzer->GetGlyphs(text, length, face, FALSE, rtl, &sa, nullptr, nullptr, nullptr, nullptr, 0, max, clusters.data(), tprops.data(), glyphs.data(), gprops.data(), &count);
            printf(" GetGlyphs %s script=%u hr=0x%08lx count=%u\n", rtl ? "rtl" : "ltr", sa.script, (unsigned long)hr, count);
            if (FAILED(hr)) continue;
            printf("  clusters"); for (UINT32 i = 0; i < length; i++) printf(" %u", clusters[i]); printf("\n");
            printf("  textprops"); for (UINT32 i = 0; i < length; i++) printf(" %04x", *(UINT16*)&tprops[i]); printf("\n");
            printf("  glyphs"); for (UINT32 i = 0; i < count; i++) printf(" %u", glyphs[i]); printf("\n");
            printf("  glyphprops"); for (UINT32 i = 0; i < count; i++) printf(" %04x", *(UINT16*)&gprops[i]); printf("\n");
            if (count > 0) {
                UINT32 fewer = 0;
                HRESULT hs = analyzer->GetGlyphs(text, length, face, FALSE, rtl, &sa, nullptr, nullptr, nullptr, nullptr, 0, count - 1, clusters.data(), tprops.data(), glyphs.data(), gprops.data(), &fewer);
                printf("  GetGlyphs with room for %u hr=0x%08lx\n", count - 1, (unsigned long)hs);
                analyzer->GetGlyphs(text, length, face, FALSE, rtl, &sa, nullptr, nullptr, nullptr, nullptr, 0, max, clusters.data(), tprops.data(), glyphs.data(), gprops.data(), &count);
            }
            std::vector<FLOAT> advances(count);
            std::vector<DWRITE_GLYPH_OFFSET> offsets(count);
            hr = analyzer->GetGlyphPlacements(text, clusters.data(), tprops.data(), length, glyphs.data(), gprops.data(), count, face, 24.0f, FALSE, rtl, &sa, nullptr, nullptr, nullptr, 0, advances.data(), offsets.data());
            printf("  GetGlyphPlacements 24 hr=0x%08lx\n  advances", (unsigned long)hr);
            for (UINT32 i = 0; i < count; i++) printf(" %.4f", advances[i]);
            printf("\n  offsets"); for (UINT32 i = 0; i < count; i++) printf(" %.4f,%.4f", offsets[i].advanceOffset, offsets[i].ascenderOffset); printf("\n");
            for (int natural = 0; natural < 2; natural++) {
                hr = analyzer->GetGdiCompatibleGlyphPlacements(text, clusters.data(), tprops.data(), length, glyphs.data(), gprops.data(), count, face, 13.0f, 1.25f, nullptr, natural, FALSE, rtl, &sa, nullptr, nullptr, nullptr, 0, advances.data(), offsets.data());
                printf("  GetGdiCompatibleGlyphPlacements 13 x1.25 natural=%d hr=0x%08lx\n  advances", natural, (unsigned long)hr);
                for (UINT32 i = 0; i < count; i++) printf(" %.4f", advances[i]);
                printf("\n");
            }
            if (analyzer1) {
                DWRITE_SCRIPT_PROPERTIES props = {};
                hr = analyzer1->GetScriptProperties(sa, &props);
                printf("  GetScriptProperties hr=0x%08lx isoCode=%08x isoNumber=%u lookahead=%u justification=%04x restrict=%u ws=%u disc=%u blank=%u dist=%u wsj=%u\n",
                       (unsigned long)hr, props.isoScriptCode, props.isoScriptNumber, props.clusterLookahead, props.justificationCharacter,
                       props.restrictCaretToClusters, props.usesWordDividers, props.isDiscreteWriting, props.isBlockWriting,
                       props.isDistributedWithinCluster, props.isConnectedWriting);
            }
        }
    }
    bidi834(analyzer, substitution);
    return 0;
}
