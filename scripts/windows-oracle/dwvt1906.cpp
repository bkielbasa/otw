// Which vtable slot MSVC calls for IDWriteFontFace4's two
// GetGlyphImageFormats overloads and the methods around them, as code
// built against the SDK's dwrite_3.h calls them (#1906: Qt 6.11 in
// qBittorrent 5.3.1 calls the one without arguments).
//
// A fake object whose vtable is 80 stubs, each noting its index, is
// called through the SDK's interfaces; nothing of DirectWrite runs.
// x64 only: the stubs take no arguments, which the x64 convention lets
// any call make (an x86 __stdcall callee pops its caller's arguments).
//
// cl /nologo /W3 /EHsc /MT dwvt1906.cpp
#include <windows.h>
#include <dwrite_3.h>
#include <stdio.h>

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

static void *vtbl[80];
static struct { void **v; } fake = {vtbl};

#define SLOT(name, call)                                   \
    do {                                                   \
        last = -1;                                         \
        call;                                              \
        printf("slot %s=%d\n", name, last);                \
    } while (0)

int main()
{
    table<79>::fill(vtbl);
    IDWriteFontFace5 *f = (IDWriteFontFace5 *)&fake;
    DWRITE_GLYPH_IMAGE_FORMATS formats;
    DWRITE_GLYPH_IMAGE_DATA data;
    void *context;
    BOOL local;
    UINT16 glyph = 1;
    SLOT("GetType", f->GetType());
    SLOT("GetGdiCompatibleGlyphMetrics", f->GetGdiCompatibleGlyphMetrics(10, 1, NULL, FALSE, &glyph, 1, NULL, FALSE));
    SLOT("IDWriteFontFace1::GetMetrics", f->GetMetrics((DWRITE_FONT_METRICS1 *)NULL));
    SLOT("IDWriteFontFace1::GetRecommendedRenderingMode",
         ((IDWriteFontFace1 *)f)->GetRecommendedRenderingMode(10, 96, 96, NULL, FALSE, DWRITE_OUTLINE_THRESHOLD_ANTIALIASED, DWRITE_MEASURING_MODE_NATURAL, (DWRITE_RENDERING_MODE *)NULL));
    SLOT("HasVerticalGlyphVariants", f->HasVerticalGlyphVariants());
    SLOT("IsColorFont", f->IsColorFont());
    SLOT("IDWriteFontFace2::GetRecommendedRenderingMode",
         ((IDWriteFontFace2 *)f)->GetRecommendedRenderingMode(10, 96, 96, NULL, FALSE, DWRITE_OUTLINE_THRESHOLD_ANTIALIASED, DWRITE_MEASURING_MODE_NATURAL, NULL, (DWRITE_RENDERING_MODE *)NULL, (DWRITE_GRID_FIT_MODE *)NULL));
    SLOT("GetFontFaceReference", f->GetFontFaceReference(NULL));
    SLOT("HasCharacter", f->HasCharacter(65));
    SLOT("IDWriteFontFace3::GetRecommendedRenderingMode",
         f->GetRecommendedRenderingMode(10, 96, 96, NULL, FALSE, DWRITE_OUTLINE_THRESHOLD_ANTIALIASED, DWRITE_MEASURING_MODE_NATURAL, NULL, (DWRITE_RENDERING_MODE1 *)NULL, (DWRITE_GRID_FIT_MODE *)NULL));
    SLOT("AreGlyphsLocal", f->AreGlyphsLocal(&glyph, 1, FALSE, &local));
    SLOT("GetGlyphImageFormats()", f->GetGlyphImageFormats());
    SLOT("GetGlyphImageFormats(glyph)", f->GetGlyphImageFormats(1, 0, 0xFFFFFFFF, &formats));
    SLOT("GetGlyphImageData", f->GetGlyphImageData(1, 10, DWRITE_GLYPH_IMAGE_FORMATS_PNG, &data, &context));
    SLOT("ReleaseGlyphImageData", f->ReleaseGlyphImageData(NULL));
    SLOT("GetFontAxisValueCount", f->GetFontAxisValueCount());
    SLOT("Equals", f->Equals(NULL));
    return 0;
}
