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
    ULONG refs = 1;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID, void** out) override { *out = this; return S_OK; }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override { return --refs; }
    HRESULT STDMETHODCALLTYPE GetTextAtPosition(UINT32 position, WCHAR const** text_out, UINT32* count) override {
        printf("  source GetTextAtPosition %u\n", position);
        if (position >= length) { *text_out = nullptr; *count = 0; return S_OK; }
        *text_out = text + position;
        *count = length - position;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetTextBeforePosition(UINT32 position, WCHAR const** text_out, UINT32* count) override {
        printf("  source GetTextBeforePosition %u\n", position);
        if (position == 0 || position > length) { *text_out = nullptr; *count = 0; return S_OK; }
        *text_out = text;
        *count = position;
        return S_OK;
    }
    DWRITE_READING_DIRECTION STDMETHODCALLTYPE GetParagraphReadingDirection() override {
        printf("  source GetParagraphReadingDirection\n");
        return direction;
    }
    HRESULT STDMETHODCALLTYPE GetLocaleName(UINT32 position, UINT32* count, WCHAR const** locale) override {
        printf("  source GetLocaleName %u\n", position);
        *count = length - position;
        *locale = L"en-us";
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetNumberSubstitution(UINT32 position, UINT32* count, IDWriteNumberSubstitution** out) override {
        printf("  source GetNumberSubstitution %u\n", position);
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
    return 0;
}
