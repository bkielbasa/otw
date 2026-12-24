// IDWriteTextFormat and IDWriteTextLayout (#1948): which vtable slot MSVC
// calls for each of their methods through the SDK's dwrite_3.h (a fake
// object whose stubs note their index), then what Windows' DirectWrite
// answers: a new format's and layout's properties, the errors of bad
// arguments, metrics, line and cluster metrics of a few strings at a few
// widths in Arial, Courier New and Times New Roman, hit tests, and the
// renderer calls Draw makes with their arguments.
//
// cl /nologo /W3 /EHsc /MT text1948.cpp dwrite.lib
#include <windows.h>
#include <dwrite_3.h>
#include <stdio.h>

// ── Slots ──

static int last = -1;

template <int N> static UINT_PTR STDMETHODCALLTYPE stub(void *)
{
    last = N;
    return 0;
}

template <int N> struct table {
    static void fill(void **v)
    {
        table<N - 1>::fill(v);
        v[N] = (void *)&stub<N>;
    }
};
template <> struct table<0> {
    static void fill(void **v) { v[0] = (void *)&stub<0>; }
};

static void *vtbl[110];
static struct { void **v; } fake = {vtbl};

#define SLOT(name, call)                    \
    do {                                    \
        last = -1;                          \
        call;                               \
        printf("slot %s=%d\n", name, last); \
    } while (0)

static void slots()
{
    table<109>::fill(vtbl);
    IDWriteTextFormat3 *f3 = (IDWriteTextFormat3 *)&fake;
    IDWriteTextFormat2 *f2 = f3;
    IDWriteTextFormat1 *f1 = f3;
    IDWriteTextFormat *f = f3;
    DWRITE_TRIMMING trimming = {};
    IDWriteInlineObject *sign = NULL;
    DWRITE_LINE_SPACING_METHOD method;
    DWRITE_LINE_SPACING spacing = {};
    FLOAT x = 0, y = 0, z = 0;
    WCHAR name[8];
    DWRITE_FONT_AXIS_VALUE axes[1] = {};
    SLOT("format SetTextAlignment", f->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING));
    SLOT("format SetParagraphAlignment", f->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR));
    SLOT("format SetWordWrapping", f->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP));
    SLOT("format SetReadingDirection", f->SetReadingDirection(DWRITE_READING_DIRECTION_LEFT_TO_RIGHT));
    SLOT("format SetFlowDirection", f->SetFlowDirection(DWRITE_FLOW_DIRECTION_TOP_TO_BOTTOM));
    SLOT("format SetIncrementalTabStop", f->SetIncrementalTabStop(1));
    SLOT("format SetTrimming", f->SetTrimming(&trimming, NULL));
    SLOT("format SetLineSpacing", f->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_DEFAULT, 0, 0));
    SLOT("format GetTextAlignment", f->GetTextAlignment());
    SLOT("format GetParagraphAlignment", f->GetParagraphAlignment());
    SLOT("format GetWordWrapping", f->GetWordWrapping());
    SLOT("format GetReadingDirection", f->GetReadingDirection());
    SLOT("format GetFlowDirection", f->GetFlowDirection());
    SLOT("format GetIncrementalTabStop", f->GetIncrementalTabStop());
    SLOT("format GetTrimming", f->GetTrimming(&trimming, &sign));
    SLOT("format GetLineSpacing", f->GetLineSpacing(&method, &x, &y));
    SLOT("format GetFontCollection", f->GetFontCollection(NULL));
    SLOT("format GetFontFamilyNameLength", f->GetFontFamilyNameLength());
    SLOT("format GetFontFamilyName", f->GetFontFamilyName(name, 8));
    SLOT("format GetFontWeight", f->GetFontWeight());
    SLOT("format GetFontStyle", f->GetFontStyle());
    SLOT("format GetFontStretch", f->GetFontStretch());
    SLOT("format GetFontSize", f->GetFontSize());
    SLOT("format GetLocaleNameLength", f->GetLocaleNameLength());
    SLOT("format GetLocaleName", f->GetLocaleName(name, 8));
    SLOT("format SetVerticalGlyphOrientation", f1->SetVerticalGlyphOrientation(DWRITE_VERTICAL_GLYPH_ORIENTATION_DEFAULT));
    SLOT("format GetVerticalGlyphOrientation", f1->GetVerticalGlyphOrientation());
    SLOT("format SetLastLineWrapping", f1->SetLastLineWrapping(TRUE));
    SLOT("format GetLastLineWrapping", f1->GetLastLineWrapping());
    SLOT("format SetOpticalAlignment", f1->SetOpticalAlignment(DWRITE_OPTICAL_ALIGNMENT_NONE));
    SLOT("format GetOpticalAlignment", f1->GetOpticalAlignment());
    SLOT("format SetFontFallback", f1->SetFontFallback(NULL));
    SLOT("format GetFontFallback", f1->GetFontFallback(NULL));
    SLOT("format SetLineSpacing2", f2->SetLineSpacing(&spacing));
    SLOT("format GetLineSpacing2", f2->GetLineSpacing(&spacing));
    SLOT("format SetFontAxisValues", f3->SetFontAxisValues(axes, 1));
    SLOT("format GetFontAxisValueCount", f3->GetFontAxisValueCount());
    SLOT("format GetFontAxisValues", f3->GetFontAxisValues(axes, 1));
    SLOT("format GetAutomaticFontAxes", f3->GetAutomaticFontAxes());
    SLOT("format SetAutomaticFontAxes", f3->SetAutomaticFontAxes(DWRITE_AUTOMATIC_FONT_AXES_NONE));

    IDWriteTextLayout4 *l4 = (IDWriteTextLayout4 *)&fake;
    IDWriteTextLayout3 *l3 = l4;
    IDWriteTextLayout2 *l2 = l4;
    IDWriteTextLayout1 *l1 = l4;
    IDWriteTextLayout *l = l4;
    IDWriteTextFormat *lf = l4;
    DWRITE_TEXT_RANGE range = {0, 1};
    DWRITE_FONT_WEIGHT weight;
    DWRITE_FONT_STYLE style;
    DWRITE_FONT_STRETCH stretch;
    BOOL b;
    UINT32 n;
    IUnknown *unknown;
    IDWriteTypography *typography;
    IDWriteFontCollection *collection;
    DWRITE_TEXT_METRICS metrics;
    DWRITE_TEXT_METRICS1 metrics1;
    DWRITE_OVERHANG_METRICS overhang;
    DWRITE_LINE_METRICS lines[1];
    DWRITE_LINE_METRICS1 lines1[1];
    DWRITE_CLUSTER_METRICS clusters[1];
    DWRITE_HIT_TEST_METRICS hit;
    SLOT("layout SetTextAlignment", lf->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING));
    SLOT("layout GetLocaleName", lf->GetLocaleName(name, 8));
    SLOT("layout GetFontSize", lf->GetFontSize());
    SLOT("layout SetMaxWidth", l->SetMaxWidth(1));
    SLOT("layout SetMaxHeight", l->SetMaxHeight(1));
    SLOT("layout SetFontCollection", l->SetFontCollection(NULL, range));
    SLOT("layout SetFontFamilyName", l->SetFontFamilyName(L"Arial", range));
    SLOT("layout SetFontWeight", l->SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range));
    SLOT("layout SetFontStyle", l->SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range));
    SLOT("layout SetFontStretch", l->SetFontStretch(DWRITE_FONT_STRETCH_NORMAL, range));
    SLOT("layout SetFontSize", l->SetFontSize(10, range));
    SLOT("layout SetUnderline", l->SetUnderline(TRUE, range));
    SLOT("layout SetStrikethrough", l->SetStrikethrough(TRUE, range));
    SLOT("layout SetDrawingEffect", l->SetDrawingEffect(NULL, range));
    SLOT("layout SetInlineObject", l->SetInlineObject(NULL, range));
    SLOT("layout SetTypography", l->SetTypography(NULL, range));
    SLOT("layout SetLocaleName", l->SetLocaleName(L"en-us", range));
    SLOT("layout GetMaxWidth", l->GetMaxWidth());
    SLOT("layout GetMaxHeight", l->GetMaxHeight());
    SLOT("layout GetFontCollectionAt", l->GetFontCollection(0, &collection, &range));
    SLOT("layout GetFontFamilyNameLengthAt", l->GetFontFamilyNameLength(0, &n, &range));
    SLOT("layout GetFontFamilyNameAt", l->GetFontFamilyName(0, name, 8, &range));
    SLOT("layout GetFontWeightAt", l->GetFontWeight(0, &weight, &range));
    SLOT("layout GetFontStyleAt", l->GetFontStyle(0, &style, &range));
    SLOT("layout GetFontStretchAt", l->GetFontStretch(0, &stretch, &range));
    SLOT("layout GetFontSizeAt", l->GetFontSize(0, &x, &range));
    SLOT("layout GetUnderline", l->GetUnderline(0, &b, &range));
    SLOT("layout GetStrikethrough", l->GetStrikethrough(0, &b, &range));
    SLOT("layout GetDrawingEffect", l->GetDrawingEffect(0, &unknown, &range));
    SLOT("layout GetInlineObject", l->GetInlineObject(0, &sign, &range));
    SLOT("layout GetTypography", l->GetTypography(0, &typography, &range));
    SLOT("layout GetLocaleNameLengthAt", l->GetLocaleNameLength(0, &n, &range));
    SLOT("layout GetLocaleNameAt", l->GetLocaleName(0, name, 8, &range));
    SLOT("layout Draw", l->Draw(NULL, NULL, 0, 0));
    SLOT("layout GetLineMetrics", l->GetLineMetrics(lines, 1, &n));
    SLOT("layout GetMetrics", l->GetMetrics(&metrics));
    SLOT("layout GetOverhangMetrics", l->GetOverhangMetrics(&overhang));
    SLOT("layout GetClusterMetrics", l->GetClusterMetrics(clusters, 1, &n));
    SLOT("layout DetermineMinWidth", l->DetermineMinWidth(&x));
    SLOT("layout HitTestPoint", l->HitTestPoint(0, 0, &b, &b, &hit));
    SLOT("layout HitTestTextPosition", l->HitTestTextPosition(0, FALSE, &x, &y, &hit));
    SLOT("layout HitTestTextRange", l->HitTestTextRange(0, 1, 0, 0, &hit, 1, &n));
    SLOT("layout SetPairKerning", l1->SetPairKerning(TRUE, range));
    SLOT("layout GetPairKerning", l1->GetPairKerning(0, &b, &range));
    SLOT("layout SetCharacterSpacing", l1->SetCharacterSpacing(0, 0, 0, range));
    SLOT("layout GetCharacterSpacing", l1->GetCharacterSpacing(0, &x, &y, &z, &range));
    SLOT("layout GetMetrics2", l2->GetMetrics(&metrics1));
    SLOT("layout SetVerticalGlyphOrientation", l2->SetVerticalGlyphOrientation(DWRITE_VERTICAL_GLYPH_ORIENTATION_DEFAULT));
    SLOT("layout GetVerticalGlyphOrientation", l2->GetVerticalGlyphOrientation());
    SLOT("layout SetLastLineWrapping", l2->SetLastLineWrapping(TRUE));
    SLOT("layout GetLastLineWrapping", l2->GetLastLineWrapping());
    SLOT("layout SetOpticalAlignment", l2->SetOpticalAlignment(DWRITE_OPTICAL_ALIGNMENT_NONE));
    SLOT("layout GetOpticalAlignment", l2->GetOpticalAlignment());
    SLOT("layout SetFontFallback", l2->SetFontFallback(NULL));
    SLOT("layout GetFontFallback", l2->GetFontFallback(NULL));
    SLOT("layout InvalidateLayout", l3->InvalidateLayout());
    SLOT("layout SetLineSpacing3", l3->SetLineSpacing(&spacing));
    SLOT("layout GetLineSpacing3", l3->GetLineSpacing(&spacing));
    SLOT("layout GetLineMetrics3", l3->GetLineMetrics(lines1, 1, &n));
    SLOT("layout SetFontAxisValues", l4->SetFontAxisValues(axes, 1, range));
    SLOT("layout GetFontAxisValueCount", l4->GetFontAxisValueCount(0));
    SLOT("layout GetFontAxisValues", l4->GetFontAxisValues(0, axes, 1, &range));
    SLOT("layout GetAutomaticFontAxes", l4->GetAutomaticFontAxes());
    SLOT("layout SetAutomaticFontAxes", l4->SetAutomaticFontAxes(DWRITE_AUTOMATIC_FONT_AXES_NONE));

    IDWriteTypography *t = (IDWriteTypography *)&fake;
    DWRITE_FONT_FEATURE feature = {DWRITE_FONT_FEATURE_TAG_KERNING, 1};
    SLOT("typography AddFontFeature", t->AddFontFeature(feature));
    SLOT("typography GetFontFeatureCount", t->GetFontFeatureCount());
    SLOT("typography GetFontFeature", t->GetFontFeature(0, &feature));
    IDWriteInlineObject *o = (IDWriteInlineObject *)&fake;
    DWRITE_INLINE_OBJECT_METRICS im;
    DWRITE_BREAK_CONDITION before, after;
    SLOT("inline Draw", o->Draw(NULL, NULL, 0, 0, FALSE, FALSE, NULL));
    SLOT("inline GetMetrics", o->GetMetrics(&im));
    SLOT("inline GetOverhangMetrics", o->GetOverhangMetrics(&overhang));
    SLOT("inline GetBreakConditions", o->GetBreakConditions(&before, &after));
}

// ── Behaviour ──

static IDWriteFactory *factory;

static void hr(const char *what, HRESULT h) { printf("hr %s=0x%08lx\n", what, (unsigned long)h); }

static void text(const WCHAR *s, UINT32 n)
{
    putchar('"');
    for (UINT32 i = 0; i < n; i++) {
        if (s[i] >= 0x20 && s[i] < 0x7F && s[i] != '"' && s[i] != '\\')
            putchar((char)s[i]);
        else
            printf("\\u%04x", s[i]);
    }
    putchar('"');
}

static void format_props(const char *tag, IDWriteTextFormat *f)
{
    printf("%s TextAlignment=%d\n", tag, f->GetTextAlignment());
    printf("%s ParagraphAlignment=%d\n", tag, f->GetParagraphAlignment());
    printf("%s WordWrapping=%d\n", tag, f->GetWordWrapping());
    printf("%s ReadingDirection=%d\n", tag, f->GetReadingDirection());
    printf("%s FlowDirection=%d\n", tag, f->GetFlowDirection());
    printf("%s IncrementalTabStop=%.9g\n", tag, f->GetIncrementalTabStop());
    DWRITE_TRIMMING trimming = {(DWRITE_TRIMMING_GRANULARITY)7, 7, 7};
    IDWriteInlineObject *sign = (IDWriteInlineObject *)1;
    HRESULT h = f->GetTrimming(&trimming, &sign);
    printf("%s Trimming=0x%08lx %u %u %u sign=%s\n", tag, (unsigned long)h, trimming.granularity, trimming.delimiter, trimming.delimiterCount, sign ? "set" : "null");
    if (sign)
        sign->Release();
    DWRITE_LINE_SPACING_METHOD method = (DWRITE_LINE_SPACING_METHOD)7;
    FLOAT spacing = -9, baseline = -9;
    h = f->GetLineSpacing(&method, &spacing, &baseline);
    printf("%s LineSpacing=0x%08lx %d %.9g %.9g\n", tag, (unsigned long)h, method, spacing, baseline);
    IDWriteFontCollection *collection = NULL, *system = NULL;
    h = f->GetFontCollection(&collection);
    factory->GetSystemFontCollection(&system, FALSE);
    printf("%s FontCollection=0x%08lx %s\n", tag, (unsigned long)h, !collection ? "null" : collection == system ? "system" : "other");
    if (collection)
        collection->Release();
    if (system)
        system->Release();
    WCHAR name[64];
    UINT32 n = f->GetFontFamilyNameLength();
    h = f->GetFontFamilyName(name, 64);
    printf("%s FontFamilyName=%u 0x%08lx ", tag, n, (unsigned long)h);
    text(name, (UINT32)wcslen(name));
    putchar('\n');
    h = f->GetFontFamilyName(name, n);
    printf("%s FontFamilyNameShort=0x%08lx\n", tag, (unsigned long)h);
    printf("%s FontWeight=%d\n", tag, f->GetFontWeight());
    printf("%s FontStyle=%d\n", tag, f->GetFontStyle());
    printf("%s FontStretch=%d\n", tag, f->GetFontStretch());
    printf("%s FontSize=%.9g\n", tag, f->GetFontSize());
    n = f->GetLocaleNameLength();
    h = f->GetLocaleName(name, 64);
    printf("%s LocaleName=%u 0x%08lx ", tag, n, (unsigned long)h);
    text(name, (UINT32)wcslen(name));
    putchar('\n');
}

static IDWriteTextFormat *format(const WCHAR *family, FLOAT size)
{
    IDWriteTextFormat *f = NULL;
    factory->CreateTextFormat(family, NULL, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, L"en-us", &f);
    return f;
}

static void create_errors()
{
    struct {
        const char *what;
        const WCHAR *family;
        int weight, style, stretch;
        FLOAT size;
        const WCHAR *locale;
    } cases[] = {
        {"ok", L"Arial", 400, 0, 5, 12, L"en-us"},
        {"null_family", NULL, 400, 0, 5, 12, L"en-us"},
        {"empty_family", L"", 400, 0, 5, 12, L"en-us"},
        {"unknown_family", L"No Such Family", 400, 0, 5, 12, L"en-us"},
        {"size_0", L"Arial", 400, 0, 5, 0, L"en-us"},
        {"size_neg", L"Arial", 400, 0, 5, -1, L"en-us"},
        {"size_tiny", L"Arial", 400, 0, 5, 0.001f, L"en-us"},
        {"size_huge", L"Arial", 400, 0, 5, 100000, L"en-us"},
        {"weight_0", L"Arial", 0, 0, 5, 12, L"en-us"},
        {"weight_1", L"Arial", 1, 0, 5, 12, L"en-us"},
        {"weight_999", L"Arial", 999, 0, 5, 12, L"en-us"},
        {"weight_1000", L"Arial", 1000, 0, 5, 12, L"en-us"},
        {"style_3", L"Arial", 400, 3, 5, 12, L"en-us"},
        {"stretch_0", L"Arial", 400, 0, 0, 12, L"en-us"},
        {"stretch_9", L"Arial", 400, 0, 9, 12, L"en-us"},
        {"stretch_10", L"Arial", 400, 0, 10, 12, L"en-us"},
        {"null_locale", L"Arial", 400, 0, 5, 12, NULL},
        {"empty_locale", L"Arial", 400, 0, 5, 12, L""},
    };
    for (auto &c : cases) {
        IDWriteTextFormat *f = (IDWriteTextFormat *)1;
        HRESULT h = factory->CreateTextFormat(c.family, NULL, (DWRITE_FONT_WEIGHT)c.weight, (DWRITE_FONT_STYLE)c.style, (DWRITE_FONT_STRETCH)c.stretch, c.size, c.locale, &f);
        printf("create %s=0x%08lx %s\n", c.what, (unsigned long)h, f == (IDWriteTextFormat *)1 ? "untouched" : f ? "object" : "null");
        if (SUCCEEDED(h) && f && f != (IDWriteTextFormat *)1) {
            if (c.weight != 400 || c.stretch != 5 || c.style != 0 || c.size != 12) {
                printf("create %s props %d %d %d %.9g\n", c.what, f->GetFontWeight(), f->GetFontStyle(), f->GetFontStretch(), f->GetFontSize());
            }
            f->Release();
        }
    }
}

static void setter_errors(IDWriteTextFormat *f, const char *tag)
{
    printf("%s set TextAlignment 3=0x%08lx 4=0x%08lx -1=0x%08lx\n", tag, (unsigned long)f->SetTextAlignment((DWRITE_TEXT_ALIGNMENT)3), (unsigned long)f->SetTextAlignment((DWRITE_TEXT_ALIGNMENT)4), (unsigned long)f->SetTextAlignment((DWRITE_TEXT_ALIGNMENT)-1));
    printf("%s after TextAlignment=%d\n", tag, f->GetTextAlignment());
    f->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    printf("%s set ParagraphAlignment 2=0x%08lx 3=0x%08lx\n", tag, (unsigned long)f->SetParagraphAlignment((DWRITE_PARAGRAPH_ALIGNMENT)2), (unsigned long)f->SetParagraphAlignment((DWRITE_PARAGRAPH_ALIGNMENT)3));
    f->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    printf("%s set WordWrapping 4=0x%08lx 5=0x%08lx\n", tag, (unsigned long)f->SetWordWrapping((DWRITE_WORD_WRAPPING)4), (unsigned long)f->SetWordWrapping((DWRITE_WORD_WRAPPING)5));
    f->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    printf("%s set ReadingDirection 1=0x%08lx 2=0x%08lx 3=0x%08lx 4=0x%08lx\n", tag, (unsigned long)f->SetReadingDirection((DWRITE_READING_DIRECTION)1), (unsigned long)f->SetReadingDirection((DWRITE_READING_DIRECTION)2), (unsigned long)f->SetReadingDirection((DWRITE_READING_DIRECTION)3), (unsigned long)f->SetReadingDirection((DWRITE_READING_DIRECTION)4));
    f->SetReadingDirection(DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
    printf("%s set FlowDirection 1=0x%08lx 2=0x%08lx 3=0x%08lx 4=0x%08lx\n", tag, (unsigned long)f->SetFlowDirection((DWRITE_FLOW_DIRECTION)1), (unsigned long)f->SetFlowDirection((DWRITE_FLOW_DIRECTION)2), (unsigned long)f->SetFlowDirection((DWRITE_FLOW_DIRECTION)3), (unsigned long)f->SetFlowDirection((DWRITE_FLOW_DIRECTION)4));
    f->SetFlowDirection(DWRITE_FLOW_DIRECTION_TOP_TO_BOTTOM);
    printf("%s set IncrementalTabStop 0=0x%08lx -1=0x%08lx 10=0x%08lx\n", tag, (unsigned long)f->SetIncrementalTabStop(0), (unsigned long)f->SetIncrementalTabStop(-1), (unsigned long)f->SetIncrementalTabStop(10));
    printf("%s after IncrementalTabStop=%.9g\n", tag, f->GetIncrementalTabStop());
    printf("%s set LineSpacing uniform0=0x%08lx uniformneg=0x%08lx method3=0x%08lx method4=0x%08lx\n", tag,
           (unsigned long)f->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 0, 0), (unsigned long)f->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, -1, 0),
           (unsigned long)f->SetLineSpacing((DWRITE_LINE_SPACING_METHOD)3, 10, 8), (unsigned long)f->SetLineSpacing((DWRITE_LINE_SPACING_METHOD)4, 10, 8));
    printf("%s set LineSpacing uniform20=0x%08lx\n", tag, (unsigned long)f->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 20, 16));
    DWRITE_LINE_SPACING_METHOD method;
    FLOAT spacing, baseline;
    f->GetLineSpacing(&method, &spacing, &baseline);
    printf("%s after LineSpacing=%d %.9g %.9g\n", tag, method, spacing, baseline);
    f->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_DEFAULT, 0, 0);
    DWRITE_TRIMMING bad = {(DWRITE_TRIMMING_GRANULARITY)3, 0, 0};
    DWRITE_TRIMMING word = {DWRITE_TRIMMING_GRANULARITY_WORD, '\\', 1};
    printf("%s set Trimming bad=0x%08lx null=0x%08lx word=0x%08lx\n", tag, (unsigned long)f->SetTrimming(&bad, NULL), (unsigned long)f->SetTrimming(NULL, NULL), (unsigned long)f->SetTrimming(&word, NULL));
    DWRITE_TRIMMING got = {};
    IDWriteInlineObject *sign = NULL;
    f->GetTrimming(&got, &sign);
    printf("%s after Trimming=%u %u %u\n", tag, got.granularity, got.delimiter, got.delimiterCount);
    DWRITE_TRIMMING none = {};
    f->SetTrimming(&none, NULL);
}

// ── A renderer that prints what Draw calls ──

static IUnknown *effects[2];

static const char *effect_name(IUnknown *e) { return !e ? "none" : e == effects[0] ? "A" : e == effects[1] ? "B" : "other"; }

struct Effect : IUnknown {
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID, void **out) { *out = NULL; return E_NOINTERFACE; }
    ULONG STDMETHODCALLTYPE AddRef() { return 2; }
    ULONG STDMETHODCALLTYPE Release() { return 1; }
};

struct Renderer : IDWriteTextRenderer {
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out)
    {
        if (iid == __uuidof(IUnknown) || iid == __uuidof(IDWritePixelSnapping) || iid == __uuidof(IDWriteTextRenderer)) {
            *out = this;
            return S_OK;
        }
        *out = NULL;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() { return 2; }
    ULONG STDMETHODCALLTYPE Release() { return 1; }
    HRESULT STDMETHODCALLTYPE IsPixelSnappingDisabled(void *ctx, BOOL *out)
    {
        printf("draw IsPixelSnappingDisabled ctx=%p\n", ctx);
        *out = FALSE;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetCurrentTransform(void *ctx, DWRITE_MATRIX *m)
    {
        printf("draw GetCurrentTransform ctx=%p\n", ctx);
        DWRITE_MATRIX identity = {1, 0, 0, 1, 0, 0};
        *m = identity;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetPixelsPerDip(void *ctx, FLOAT *out)
    {
        printf("draw GetPixelsPerDip ctx=%p\n", ctx);
        *out = 1;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE DrawGlyphRun(void *ctx, FLOAT x, FLOAT y, DWRITE_MEASURING_MODE mode, DWRITE_GLYPH_RUN const *run, DWRITE_GLYPH_RUN_DESCRIPTION const *d, IUnknown *effect)
    {
        printf("draw DrawGlyphRun ctx=%p x=%.9g y=%.9g mode=%d em=%.9g count=%u sideways=%d bidi=%u face=%s effect=%s\n", ctx, x, y, mode, run->fontEmSize, run->glyphCount, run->isSideways, run->bidiLevel, run->fontFace ? "set" : "null", effect_name(effect));
        printf("draw  advances");
        for (UINT32 i = 0; i < run->glyphCount; i++)
            printf(" %.9g", run->glyphAdvances ? run->glyphAdvances[i] : -1.0f);
        printf("\ndraw  offsets %s", run->glyphOffsets ? "set" : "null");
        if (run->glyphOffsets)
            for (UINT32 i = 0; i < run->glyphCount; i++)
                printf(" %.9g,%.9g", run->glyphOffsets[i].advanceOffset, run->glyphOffsets[i].ascenderOffset);
        printf("\ndraw  desc %s position=%u length=%u ", d ? "set" : "null", d ? d->textPosition : 0, d ? d->stringLength : 0);
        if (d && d->string)
            text(d->string, d->stringLength);
        printf(" locale=");
        if (d && d->localeName)
            text(d->localeName, (UINT32)wcslen(d->localeName));
        printf(" clusters");
        if (d && d->clusterMap)
            for (UINT32 i = 0; i < d->stringLength; i++)
                printf(" %u", d->clusterMap[i]);
        printf("\n");
        if (run->fontFace) {
            DWRITE_FONT_METRICS m;
            run->fontFace->GetMetrics(&m);
            printf("draw  face simulations=%d unitsPerEm=%u\n", run->fontFace->GetSimulations(), m.designUnitsPerEm);
        }
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE DrawUnderline(void *ctx, FLOAT x, FLOAT y, DWRITE_UNDERLINE const *u, IUnknown *effect)
    {
        printf("draw DrawUnderline ctx=%p x=%.9g y=%.9g width=%.9g thickness=%.9g offset=%.9g runHeight=%.9g rd=%d fd=%d mode=%d effect=%s locale=", ctx, x, y, u->width, u->thickness, u->offset, u->runHeight, u->readingDirection, u->flowDirection, u->measuringMode, effect_name(effect));
        if (u->localeName)
            text(u->localeName, (UINT32)wcslen(u->localeName));
        printf("\n");
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE DrawStrikethrough(void *ctx, FLOAT x, FLOAT y, DWRITE_STRIKETHROUGH const *s, IUnknown *effect)
    {
        printf("draw DrawStrikethrough ctx=%p x=%.9g y=%.9g width=%.9g thickness=%.9g offset=%.9g rd=%d fd=%d mode=%d effect=%s locale=", ctx, x, y, s->width, s->thickness, s->offset, s->readingDirection, s->flowDirection, s->measuringMode, effect_name(effect));
        if (s->localeName)
            text(s->localeName, (UINT32)wcslen(s->localeName));
        printf("\n");
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE DrawInlineObject(void *ctx, FLOAT x, FLOAT y, IDWriteInlineObject *o, BOOL sideways, BOOL rtl, IUnknown *effect)
    {
        DWRITE_INLINE_OBJECT_METRICS m = {};
        if (o)
            o->GetMetrics(&m);
        printf("draw DrawInlineObject ctx=%p x=%.9g y=%.9g sideways=%d rtl=%d effect=%s width=%.9g height=%.9g baseline=%.9g\n", ctx, x, y, sideways, rtl, effect_name(effect), m.width, m.height, m.baseline);
        return S_OK;
    }
};

static Renderer renderer;

static void layout_report(const char *tag, IDWriteTextLayout *l, bool draw)
{
    DWRITE_TEXT_METRICS m = {};
    HRESULT h = l->GetMetrics(&m);
    printf("%s metrics=0x%08lx left=%.9g top=%.9g width=%.9g trailing=%.9g height=%.9g layoutWidth=%.9g layoutHeight=%.9g depth=%u lines=%u\n", tag, (unsigned long)h, m.left, m.top, m.width, m.widthIncludingTrailingWhitespace, m.height, m.layoutWidth, m.layoutHeight, m.maxBidiReorderingDepth, m.lineCount);
    DWRITE_OVERHANG_METRICS o = {};
    l->GetOverhangMetrics(&o);
    printf("%s overhang left=%.9g top=%.9g right=%.9g bottom=%.9g\n", tag, o.left, o.top, o.right, o.bottom);
    DWRITE_LINE_METRICS lines[32];
    UINT32 n = 0;
    h = l->GetLineMetrics(lines, 32, &n);
    for (UINT32 i = 0; i < n && i < 32; i++)
        printf("%s line %u length=%u trailing=%u newline=%u height=%.9g baseline=%.9g trimmed=%d\n", tag, i, lines[i].length, lines[i].trailingWhitespaceLength, lines[i].newlineLength, lines[i].height, lines[i].baseline, lines[i].isTrimmed);
    DWRITE_CLUSTER_METRICS clusters[128];
    h = l->GetClusterMetrics(clusters, 128, &n);
    printf("%s clusters=0x%08lx %u", tag, (unsigned long)h, n);
    for (UINT32 i = 0; i < n && i < 128; i++)
        printf(" %.9g/%u/%d%d%d%d%d", clusters[i].width, clusters[i].length, clusters[i].canWrapLineAfter, clusters[i].isWhitespace, clusters[i].isNewline, clusters[i].isSoftHyphen, clusters[i].isRightToLeft);
    printf("\n");
    FLOAT min = -1;
    h = l->DetermineMinWidth(&min);
    printf("%s minwidth=0x%08lx %.9g\n", tag, (unsigned long)h, min);
    if (draw) {
        h = l->Draw((void *)0x1234, &renderer, 10, 20);
        hr("draw result", h);
    }
}

static IDWriteTextLayout *layout(const WCHAR *s, IDWriteTextFormat *f, FLOAT width, FLOAT height)
{
    IDWriteTextLayout *l = NULL;
    HRESULT h = factory->CreateTextLayout(s, (UINT32)wcslen(s), f, width, height, &l);
    if (FAILED(h))
        hr("layout failed", h);
    return l;
}

static void hit_tests(const char *tag, IDWriteTextLayout *l, UINT32 length)
{
    FLOAT points[][2] = {{-5, 5}, {0, 5}, {3, 5}, {10, 5}, {30, 5}, {33, 5}, {70, 5}, {500, 5}, {10, -5}, {10, 20}, {10, 50}, {10, 200}};
    for (auto &p : points) {
        BOOL trailing = 7, inside = 7;
        DWRITE_HIT_TEST_METRICS m = {};
        HRESULT h = l->HitTestPoint(p[0], p[1], &trailing, &inside, &m);
        printf("%s point %.9g,%.9g=0x%08lx trailing=%d inside=%d pos=%u len=%u left=%.9g top=%.9g width=%.9g height=%.9g bidi=%u text=%d trimmed=%d\n", tag, p[0], p[1], (unsigned long)h, trailing, inside, m.textPosition, m.length, m.left, m.top, m.width, m.height, m.bidiLevel, m.isText, m.isTrimmed);
    }
    UINT32 positions[] = {0, 1, 5, 6, 10, 11, 12, 20, 100};
    for (UINT32 pos : positions) {
        if (pos > length + 1 && pos != 100)
            continue;
        for (int t = 0; t < 2; t++) {
            FLOAT x = -9, y = -9;
            DWRITE_HIT_TEST_METRICS m = {};
            HRESULT h = l->HitTestTextPosition(pos, t, &x, &y, &m);
            printf("%s position %u,%d=0x%08lx x=%.9g y=%.9g pos=%u len=%u left=%.9g top=%.9g width=%.9g height=%.9g bidi=%u text=%d trimmed=%d\n", tag, pos, t, (unsigned long)h, x, y, m.textPosition, m.length, m.left, m.top, m.width, m.height, m.bidiLevel, m.isText, m.isTrimmed);
        }
    }
    UINT32 ranges[][2] = {{0, 11}, {3, 5}, {0, 0}, {5, 1}, {0, 100}, {200, 3}, {6, 20}};
    for (auto &r : ranges) {
        DWRITE_HIT_TEST_METRICS m[8] = {};
        UINT32 n = 99;
        HRESULT h = l->HitTestTextRange(r[0], r[1], 100, 200, m, 8, &n);
        printf("%s range %u,%u=0x%08lx count=%u", tag, r[0], r[1], (unsigned long)h, n);
        for (UINT32 i = 0; i < n && i < 8; i++)
            printf(" [pos=%u len=%u left=%.9g top=%.9g width=%.9g height=%.9g bidi=%u text=%d trimmed=%d]", m[i].textPosition, m[i].length, m[i].left, m[i].top, m[i].width, m[i].height, m[i].bidiLevel, m[i].isText, m[i].isTrimmed);
        printf("\n");
    }
    DWRITE_HIT_TEST_METRICS one;
    UINT32 n = 99;
    HRESULT h = l->HitTestTextRange(0, length, 0, 0, &one, 0, &n);
    printf("%s range none=0x%08lx count=%u\n", tag, (unsigned long)h, n);
}

static void range_getters(const char *tag, IDWriteTextLayout *l)
{
    UINT32 positions[] = {0, 3, 6, 10, 11, 50};
    for (UINT32 pos : positions) {
        DWRITE_TEXT_RANGE r = {77, 77};
        DWRITE_FONT_WEIGHT w = (DWRITE_FONT_WEIGHT)0;
        HRESULT h = l->GetFontWeight(pos, &w, &r);
        printf("%s weight %u=0x%08lx %d range=%u,%u\n", tag, pos, (unsigned long)h, w, r.startPosition, r.length);
        FLOAT size = -1;
        r.startPosition = r.length = 77;
        h = l->GetFontSize(pos, &size, &r);
        printf("%s size %u=0x%08lx %.9g range=%u,%u\n", tag, pos, (unsigned long)h, size, r.startPosition, r.length);
        WCHAR name[64] = L"";
        r.startPosition = r.length = 77;
        h = l->GetFontFamilyName(pos, name, 64, &r);
        printf("%s family %u=0x%08lx ", tag, pos, (unsigned long)h);
        text(name, (UINT32)wcslen(name));
        printf(" range=%u,%u\n", r.startPosition, r.length);
        BOOL u = 7;
        r.startPosition = r.length = 77;
        h = l->GetUnderline(pos, &u, &r);
        printf("%s underline %u=0x%08lx %d range=%u,%u\n", tag, pos, (unsigned long)h, u, r.startPosition, r.length);
        IUnknown *e = (IUnknown *)1;
        r.startPosition = r.length = 77;
        h = l->GetDrawingEffect(pos, &e, &r);
        printf("%s effect %u=0x%08lx %s range=%u,%u\n", tag, pos, (unsigned long)h, e == (IUnknown *)1 ? "untouched" : effect_name(e), r.startPosition, r.length);
        UINT32 n = 77;
        r.startPosition = r.length = 77;
        h = l->GetLocaleNameLength(pos, &n, &r);
        printf("%s localelength %u=0x%08lx %u range=%u,%u\n", tag, pos, (unsigned long)h, n, r.startPosition, r.length);
    }
}

int main(int argc, char **argv)
{
    slots();
    if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory), (IUnknown **)&factory))) {
        printf("no factory\n");
        return 1;
    }
    static Effect a, b;
    effects[0] = &a;
    effects[1] = &b;

    create_errors();
    IDWriteTextFormat *f = format(L"Arial", 12);
    format_props("format", f);
    const IID *iids[] = {&__uuidof(IDWriteTextFormat), &__uuidof(IDWriteTextFormat1), &__uuidof(IDWriteTextFormat2), &__uuidof(IDWriteTextFormat3), &__uuidof(IDWriteTextLayout)};
    const char *iid_names[] = {"Format", "Format1", "Format2", "Format3", "Layout"};
    for (int i = 0; i < 5; i++) {
        void *out = NULL;
        HRESULT h = f->QueryInterface(*iids[i], &out);
        printf("format qi %s=0x%08lx\n", iid_names[i], (unsigned long)h);
        if (out)
            ((IUnknown *)out)->Release();
    }
    IDWriteTextFormat *scratch = format(L"Arial", 12);
    setter_errors(scratch, "format");
    scratch->Release();

    // Layout creation errors.
    IDWriteTextLayout *l = (IDWriteTextLayout *)1;
    hr("layout null_string", factory->CreateTextLayout(NULL, 5, f, 100, 100, &l));
    l = (IDWriteTextLayout *)1;
    HRESULT h = factory->CreateTextLayout(NULL, 0, f, 100, 100, &l);
    printf("hr layout null_string_0=0x%08lx %s\n", (unsigned long)h, l == (IDWriteTextLayout *)1 ? "untouched" : l ? "object" : "null");
    if (SUCCEEDED(h) && l)
        layout_report("layout.null0", l, false), l->Release();
    l = (IDWriteTextLayout *)1;
    h = factory->CreateTextLayout(L"abc", 3, NULL, 100, 100, &l);
    printf("hr layout null_format=0x%08lx %s\n", (unsigned long)h, l == (IDWriteTextLayout *)1 ? "untouched" : l ? "object" : "null");
    l = NULL;
    h = factory->CreateTextLayout(L"abc", 3, f, -1, 100, &l);
    printf("hr layout width_neg=0x%08lx\n", (unsigned long)h);
    if (l) {
        printf("layout width_neg maxwidth=%.9g\n", l->GetMaxWidth());
        l->Release();
    }
    l = NULL;
    h = factory->CreateTextLayout(L"abc", 3, f, 100, -1, &l);
    printf("hr layout height_neg=0x%08lx\n", (unsigned long)h);
    if (l)
        l->Release();

    // A layout's own properties and the format's ones it copied.
    l = layout(L"Hello world", f, 200, 100);
    format_props("layout", l);
    printf("layout MaxWidth=%.9g MaxHeight=%.9g\n", l->GetMaxWidth(), l->GetMaxHeight());
    const IID *liids[] = {&__uuidof(IDWriteTextFormat), &__uuidof(IDWriteTextFormat1), &__uuidof(IDWriteTextLayout), &__uuidof(IDWriteTextLayout1), &__uuidof(IDWriteTextLayout2), &__uuidof(IDWriteTextLayout3), &__uuidof(IDWriteTextLayout4)};
    const char *liid_names[] = {"Format", "Format1", "Layout", "Layout1", "Layout2", "Layout3", "Layout4"};
    for (int i = 0; i < 7; i++) {
        void *out = NULL;
        h = l->QueryInterface(*liids[i], &out);
        printf("layout qi %s=0x%08lx %s\n", liid_names[i], (unsigned long)h, out == (void *)l ? "same" : out ? "other" : "null");
        if (out)
            ((IUnknown *)out)->Release();
    }
    printf("layout set MaxWidth -1=0x%08lx 0=0x%08lx MaxHeight -1=0x%08lx\n", (unsigned long)l->SetMaxWidth(-1), (unsigned long)l->SetMaxWidth(0), (unsigned long)l->SetMaxHeight(-1));
    l->SetMaxWidth(200);
    l->SetMaxHeight(100);
    DWRITE_TEXT_RANGE whole = {0, 11};
    printf("layout set FontSize 0=0x%08lx -1=0x%08lx weight0=0x%08lx weight1000=0x%08lx style3=0x%08lx stretch10=0x%08lx family_null=0x%08lx locale_null=0x%08lx\n",
           (unsigned long)l->SetFontSize(0, whole), (unsigned long)l->SetFontSize(-1, whole), (unsigned long)l->SetFontWeight((DWRITE_FONT_WEIGHT)0, whole),
           (unsigned long)l->SetFontWeight((DWRITE_FONT_WEIGHT)1000, whole), (unsigned long)l->SetFontStyle((DWRITE_FONT_STYLE)3, whole),
           (unsigned long)l->SetFontStretch((DWRITE_FONT_STRETCH)10, whole), (unsigned long)l->SetFontFamilyName(NULL, whole), (unsigned long)l->SetLocaleName(NULL, whole));
    DWRITE_TEXT_RANGE empty = {3, 0}, past = {20, 5}, huge = {5, 0xFFFFFFFF};
    printf("layout set weight empty=0x%08lx past=0x%08lx huge=0x%08lx\n", (unsigned long)l->SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, empty), (unsigned long)l->SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, past), (unsigned long)l->SetFontWeight(DWRITE_FONT_WEIGHT_NORMAL, huge));
    range_getters("layout.fresh", l);
    l->Release();

    // Ranges.
    l = layout(L"Hello world", f, 200, 100);
    DWRITE_TEXT_RANGE world = {6, 5}, hello = {0, 5};
    l->SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, world);
    l->SetFontSize(20, world);
    l->SetFontFamilyName(L"Courier New", hello);
    l->SetUnderline(TRUE, hello);
    l->SetDrawingEffect(effects[0], hello);
    l->SetDrawingEffect(effects[1], world);
    range_getters("layout.ranges", l);
    layout_report("layout.ranges", l, true);
    l->Release();

    // Underline and strikethrough.
    l = layout(L"Hello world", f, 200, 100);
    l->SetUnderline(TRUE, hello);
    l->SetStrikethrough(TRUE, world);
    layout_report("layout.lines", l, true);
    l->Release();

    // Strings at widths.
    struct {
        const char *tag;
        const WCHAR *family;
        FLOAT size;
        const WCHAR *s;
        FLOAT width;
        bool hits;
    } runs[] = {
        {"hello200", L"Arial", 12, L"Hello world", 200, true},
        {"hello40", L"Arial", 12, L"Hello world", 40, true},
        {"hello30", L"Arial", 12, L"Hello world", 30, false},
        {"hello0", L"Arial", 12, L"Hello world", 0, false},
        {"fox100", L"Arial", 12, L"The quick brown fox jumps over the lazy dog", 100, true},
        {"fox1000", L"Arial", 12, L"The quick brown fox jumps over the lazy dog", 1000, false},
        {"breaks", L"Arial", 12, L"a\r\nb\nc\r", 200, true},
        {"empty", L"Arial", 12, L"", 200, true},
        {"spaces200", L"Arial", 12, L"  lead and trail   ", 200, false},
        {"spaces50", L"Arial", 12, L"  lead and trail   ", 50, false},
        {"tab", L"Arial", 12, L"tab\there\tx", 200, false},
        {"hyphen", L"Arial", 12, L"well-known co-op", 40, false},
        {"courier", L"Courier New", 10, L"Hello world", 50, true},
        {"times", L"Times New Roman", 16, L"Hello world", 1000, false},
        {"segoe", L"Segoe UI", 9, L"File Edit Selection", 1000, false},
        {"tahoma", L"Tahoma", 8, L"File Edit Selection", 1000, false},
    };
    for (auto &r : runs) {
        IDWriteTextFormat *rf = format(r.family, r.size);
        IDWriteTextLayout *rl = layout(r.s, rf, r.width, 100);
        char tag[64];
        sprintf_s(tag, "run.%s", r.tag);
        layout_report(tag, rl, true);
        if (r.hits)
            hit_tests(tag, rl, (UINT32)wcslen(r.s));
        rl->Release();
        rf->Release();
    }

    // Alignments, no wrapping, trimming, line spacing.
    const WCHAR *fox = L"The quick brown fox jumps over the lazy dog";
    for (int a = 1; a < 4; a++) {
        IDWriteTextFormat *af = format(L"Arial", 12);
        af->SetTextAlignment((DWRITE_TEXT_ALIGNMENT)a);
        IDWriteTextLayout *al = layout(fox, af, 100, 100);
        char tag[64];
        sprintf_s(tag, "align%d", a);
        layout_report(tag, al, true);
        hit_tests(tag, al, (UINT32)wcslen(fox));
        al->Release();
        af->Release();
    }
    for (int p = 1; p < 3; p++) {
        IDWriteTextFormat *pf = format(L"Arial", 12);
        pf->SetParagraphAlignment((DWRITE_PARAGRAPH_ALIGNMENT)p);
        IDWriteTextLayout *pl = layout(L"Hello world", pf, 200, 100);
        char tag[64];
        sprintf_s(tag, "para%d", p);
        layout_report(tag, pl, true);
        pl->Release();
        pf->Release();
    }
    {
        IDWriteTextFormat *nf = format(L"Arial", 12);
        nf->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        IDWriteTextLayout *nl = layout(fox, nf, 100, 100);
        layout_report("nowrap", nl, true);
        hit_tests("nowrap", nl, (UINT32)wcslen(fox));
        nl->Release();
        IDWriteInlineObject *sign = NULL;
        h = factory->CreateEllipsisTrimmingSign(nf, &sign);
        hr("ellipsis", h);
        if (sign) {
            DWRITE_INLINE_OBJECT_METRICS m = {};
            DWRITE_OVERHANG_METRICS o = {};
            DWRITE_BREAK_CONDITION before = (DWRITE_BREAK_CONDITION)7, after = (DWRITE_BREAK_CONDITION)7;
            sign->GetMetrics(&m);
            sign->GetOverhangMetrics(&o);
            sign->GetBreakConditions(&before, &after);
            printf("ellipsis metrics width=%.9g height=%.9g baseline=%.9g sideways=%d overhang=%.9g,%.9g,%.9g,%.9g break=%d,%d\n", m.width, m.height, m.baseline, m.supportsSideways, o.left, o.top, o.right, o.bottom, before, after);
            for (int g = 1; g < 3; g++) {
                DWRITE_TRIMMING t = {(DWRITE_TRIMMING_GRANULARITY)g, 0, 0};
                nf->SetTrimming(&t, sign);
                IDWriteTextLayout *tl = layout(fox, nf, 100, 100);
                char tag[64];
                sprintf_s(tag, "trim%d", g);
                layout_report(tag, tl, true);
                tl->Release();
            }
            DWRITE_TRIMMING t = {DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
            nf->SetTrimming(&t, NULL);
            IDWriteTextLayout *tl = layout(fox, nf, 100, 100);
            layout_report("trimnosign", tl, true);
            tl->Release();
            sign->Release();
        }
        hr("ellipsis null_format", factory->CreateEllipsisTrimmingSign(NULL, &sign));
        nf->Release();
    }
    {
        IDWriteTextFormat *sf = format(L"Arial", 12);
        sf->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 20, 16);
        IDWriteTextLayout *sl = layout(fox, sf, 100, 100);
        layout_report("spacing", sl, true);
        sl->Release();
        sf->Release();
    }
    {
        IDWriteTextLayout *gl = NULL;
        h = factory->CreateGdiCompatibleTextLayout(L"Hello world", 11, f, 200, 100, 1, NULL, FALSE, &gl);
        hr("gdi1", h);
        if (gl)
            layout_report("gdi1", gl, true), gl->Release();
        gl = NULL;
        h = factory->CreateGdiCompatibleTextLayout(L"Hello world", 11, f, 200, 100, 1.25f, NULL, TRUE, &gl);
        hr("gdi125natural", h);
        if (gl)
            layout_report("gdi125natural", gl, true), gl->Release();
    }
    {
        IDWriteTypography *t = NULL;
        h = factory->CreateTypography(&t);
        hr("typography", h);
        if (t) {
            printf("typography count=%u\n", t->GetFontFeatureCount());
            DWRITE_FONT_FEATURE k = {DWRITE_FONT_FEATURE_TAG_KERNING, 0};
            hr("typography add", t->AddFontFeature(k));
            DWRITE_FONT_FEATURE got = {};
            hr("typography get0", t->GetFontFeature(0, &got));
            printf("typography feature=%08x %u count=%u\n", (unsigned)got.nameTag, got.parameter, t->GetFontFeatureCount());
            hr("typography get1", t->GetFontFeature(1, &got));
            t->Release();
        }
    }
    // Cluster and line buffers too small.
    {
        IDWriteTextLayout *bl = layout(fox, f, 100, 100);
        DWRITE_CLUSTER_METRICS c[2];
        UINT32 n = 99;
        hr("clusters small", bl->GetClusterMetrics(c, 2, &n));
        printf("clusters small count=%u\n", n);
        n = 99;
        hr("clusters null", bl->GetClusterMetrics(NULL, 0, &n));
        printf("clusters null count=%u\n", n);
        DWRITE_LINE_METRICS lm[1];
        n = 99;
        hr("lines small", bl->GetLineMetrics(lm, 1, &n));
        printf("lines small count=%u first=%u\n", n, lm[0].length);
        bl->Release();
    }
    f->Release();
    factory->Release();
    return 0;
}
