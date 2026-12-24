// IDWriteBitmapRenderTarget (#1980): which vtable slot MSVC calls for
// each method of IDWriteGdiInterop(1) and IDWriteBitmapRenderTarget(1..3)
// through the SDK's headers (a fake object whose stubs note their index),
// their IIDs, then what Windows' DirectWrite answers: a new target's
// memory DC and the DIB selected into it, its defaults, the errors of bad
// arguments, Resize, and DrawGlyphRun's black box and what it does to the
// pixels (counts and channel relations only: no glyph images).
//
// cl /nologo /W3 /EHsc /MT /DT2 /DT3 bmp1980.cpp dwrite.lib gdi32.lib user32.lib
// (T2, T3: the SDK has IDWriteBitmapRenderTarget2, 3; the workflow tries
// with both, then T2 alone, then neither.)
#define UNICODE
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

static void *vtbl[40];
static struct { void **v; } fake = {vtbl};

#define SLOT(name, call)                    \
    do {                                    \
        last = -1;                          \
        call;                               \
        printf("slot %s=%d\n", name, last); \
    } while (0)

static void guid(const char *name, const GUID &g)
{
    printf("iid %s=%08lx-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x\n", name, g.Data1, g.Data2, g.Data3, g.Data4[0], g.Data4[1],
           g.Data4[2], g.Data4[3], g.Data4[4], g.Data4[5], g.Data4[6], g.Data4[7]);
}

static void slots()
{
    table<39>::fill(vtbl);
    DWRITE_MATRIX m = {};
    SIZE size;
    RECT box;
    LOGFONTW lf = {};
    BOOL b;
    IDWriteFont *font;
    IDWriteFontFace *face;
    IDWriteBitmapRenderTarget *target;
    IDWriteGdiInterop1 *i1 = (IDWriteGdiInterop1 *)&fake;
    IDWriteGdiInterop *i = i1;
    SLOT("interop CreateFontFromLOGFONT", i->CreateFontFromLOGFONT(&lf, &font));
    SLOT("interop ConvertFontToLOGFONT", i->ConvertFontToLOGFONT(NULL, &lf, &b));
    SLOT("interop ConvertFontFaceToLOGFONT", i->ConvertFontFaceToLOGFONT(NULL, &lf));
    SLOT("interop CreateFontFaceFromHdc", i->CreateFontFaceFromHdc(NULL, &face));
    SLOT("interop CreateBitmapRenderTarget", i->CreateBitmapRenderTarget(NULL, 1, 1, &target));
    FONTSIGNATURE sig;
    IDWriteFontSet *set;
    SLOT("interop1 CreateFontFromLOGFONT", i1->CreateFontFromLOGFONT(&lf, NULL, &font));
    SLOT("interop1 GetFontSignature(face)", i1->GetFontSignature((IDWriteFontFace *)NULL, &sig));
    SLOT("interop1 GetFontSignature(font)", i1->GetFontSignature((IDWriteFont *)NULL, &sig));
    SLOT("interop1 GetMatchingFontsByLOGFONT", i1->GetMatchingFontsByLOGFONT(&lf, NULL, &set));
    guid("IDWriteGdiInterop", __uuidof(IDWriteGdiInterop));
    guid("IDWriteGdiInterop1", __uuidof(IDWriteGdiInterop1));

#ifdef T3
    IDWriteBitmapRenderTarget3 *t3 = (IDWriteBitmapRenderTarget3 *)&fake;
    IDWriteBitmapRenderTarget2 *t2 = t3;
#elif defined(T2)
    IDWriteBitmapRenderTarget2 *t2 = (IDWriteBitmapRenderTarget2 *)&fake;
#endif
#ifdef T2
    IDWriteBitmapRenderTarget1 *t1 = t2;
#else
    IDWriteBitmapRenderTarget1 *t1 = (IDWriteBitmapRenderTarget1 *)&fake;
#endif
    IDWriteBitmapRenderTarget *t = t1;
    SLOT("target DrawGlyphRun", t->DrawGlyphRun(0, 0, DWRITE_MEASURING_MODE_NATURAL, NULL, NULL, 0, &box));
    SLOT("target GetMemoryDC", t->GetMemoryDC());
    SLOT("target GetPixelsPerDip", t->GetPixelsPerDip());
    SLOT("target SetPixelsPerDip", t->SetPixelsPerDip(1));
    SLOT("target GetCurrentTransform", t->GetCurrentTransform(&m));
    SLOT("target SetCurrentTransform", t->SetCurrentTransform(&m));
    SLOT("target GetSize", t->GetSize(&size));
    SLOT("target Resize", t->Resize(1, 1));
    SLOT("target1 GetTextAntialiasMode", t1->GetTextAntialiasMode());
    SLOT("target1 SetTextAntialiasMode", t1->SetTextAntialiasMode(DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE));
    guid("IDWriteBitmapRenderTarget", __uuidof(IDWriteBitmapRenderTarget));
    guid("IDWriteBitmapRenderTarget1", __uuidof(IDWriteBitmapRenderTarget1));
#ifdef T2
    DWRITE_BITMAP_DATA_BGRA32 data;
    SLOT("target2 GetBitmapData", t2->GetBitmapData(&data));
    guid("IDWriteBitmapRenderTarget2", __uuidof(IDWriteBitmapRenderTarget2));
#else
    printf("no IDWriteBitmapRenderTarget2 in the headers\n");
#endif
#ifdef T3
    SLOT("target3 GetPaintFeatureLevel", t3->GetPaintFeatureLevel());
    SLOT("target3 DrawPaintGlyphRun", t3->DrawPaintGlyphRun(0, 0, DWRITE_MEASURING_MODE_NATURAL, NULL, DWRITE_GLYPH_IMAGE_FORMATS_NONE, 0, 0, &box));
    SLOT("target3 DrawGlyphRunWithColorSupport", t3->DrawGlyphRunWithColorSupport(0, 0, DWRITE_MEASURING_MODE_NATURAL, NULL, NULL, 0, 0, &box));
    guid("IDWriteBitmapRenderTarget3", __uuidof(IDWriteBitmapRenderTarget3));
#else
    printf("no IDWriteBitmapRenderTarget3 in the headers\n");
#endif
}

// ── What Windows answers ──

static void dib(const char *what, HDC dc)
{
    HGDIOBJ bitmap = GetCurrentObject(dc, OBJ_BITMAP);
    DIBSECTION ds = {};
    int got = GetObjectW(bitmap, sizeof ds, &ds);
    printf("%s: dc=%d bitmap=%d getobject=%d type=%d w=%ld h=%ld widthbytes=%ld planes=%d bpp=%d bits=%d bi.size=%lu bi.w=%ld bi.h=%ld bi.bpp=%d "
           "bi.compression=%lu bi.sizeimage=%lu bi.clrused=%lu masks=%lx,%lx,%lx section=%p offset=%lu\n",
           what, dc != NULL, bitmap != NULL, got, GetObjectType(bitmap), ds.dsBm.bmWidth, ds.dsBm.bmHeight, ds.dsBm.bmWidthBytes,
           ds.dsBm.bmPlanes, ds.dsBm.bmBitsPixel, ds.dsBm.bmBits != NULL, ds.dsBmih.biSize, ds.dsBmih.biWidth, ds.dsBmih.biHeight,
           ds.dsBmih.biBitCount, ds.dsBmih.biCompression, ds.dsBmih.biSizeImage, ds.dsBmih.biClrUsed, ds.dsBitfields[0],
           ds.dsBitfields[1], ds.dsBitfields[2], ds.dshSection, ds.dsOffset);
    printf("%s: dc type=%lu mapmode=%d graphicsmode=%d bkmode=%d textcolor=%06lx bkcolor=%06lx textalign=%u layout=%lu font=%d pen=%d brush=%d\n",
           what, GetObjectType(dc), GetMapMode(dc), GetGraphicsMode(dc), GetBkMode(dc), GetTextColor(dc), GetBkColor(dc), GetTextAlign(dc),
           GetLayout(dc), GetCurrentObject(dc, OBJ_FONT) == GetStockObject(SYSTEM_FONT), GetCurrentObject(dc, OBJ_PEN) == GetStockObject(BLACK_PEN),
           GetCurrentObject(dc, OBJ_BRUSH) == GetStockObject(WHITE_BRUSH));
    if (ds.dsBm.bmBits) {
        DWORD *p = (DWORD *)ds.dsBm.bmBits;
        long n = ds.dsBm.bmWidth * labs(ds.dsBm.bmHeight), nonzero = 0;
        for (long k = 0; k < n; k++)
            nonzero += p[k] != 0;
        printf("%s: pixels=%ld nonzero=%ld first=%08lx\n", what, n, nonzero, n ? p[0] : 0);
    }
}

static DWORD *bits_of(HDC dc, long *w, long *h)
{
    DIBSECTION ds = {};
    GetObjectW(GetCurrentObject(dc, OBJ_BITMAP), sizeof ds, &ds);
    *w = ds.dsBm.bmWidth;
    *h = labs(ds.dsBm.bmHeight);
    return (DWORD *)ds.dsBm.bmBits;
}

// Calls that may fault on a NULL argument: 0xC0000005 for a fault.
static HRESULT guarded_get_transform(IDWriteBitmapRenderTarget *t)
{
    __try {
        return t->GetCurrentTransform(NULL);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return (HRESULT)GetExceptionCode();
    }
}

static HRESULT guarded_get_size(IDWriteBitmapRenderTarget *t)
{
    __try {
        return t->GetSize(NULL);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return (HRESULT)GetExceptionCode();
    }
}

static HRESULT guarded_draw(IDWriteBitmapRenderTarget *t, const DWRITE_GLYPH_RUN *run, IDWriteRenderingParams *params, RECT *box)
{
    __try {
        return t->DrawGlyphRun(4, 30, DWRITE_MEASURING_MODE_NATURAL, run, params, 0, box);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return (HRESULT)GetExceptionCode();
    }
}

static HRESULT guarded_draw_at(IDWriteBitmapRenderTarget *t, float x, float y, DWRITE_MEASURING_MODE mode, const DWRITE_GLYPH_RUN *run,
                               IDWriteRenderingParams *params, COLORREF colour, RECT *box)
{
    __try {
        return t->DrawGlyphRun(x, y, mode, run, params, colour, box);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return (HRESULT)GetExceptionCode();
    }
}

static void state(const char *what, IDWriteBitmapRenderTarget *t)
{
    DWRITE_MATRIX m = {9, 9, 9, 9, 9, 9};
    SIZE s = {-1, -1};
    HRESULT hm = t->GetCurrentTransform(&m), hs = t->GetSize(&s);
    printf("%s: ppd=%g transform=%08lx %g %g %g %g %g %g size=%08lx %ldx%ld\n", what, t->GetPixelsPerDip(), hm, m.m11, m.m12, m.m21, m.m22,
           m.dx, m.dy, hs, s.cx, s.cy);
}

// Pixel relations of a run drawn over a filled bitmap: how many changed,
// inside and outside the black box; their alpha bytes; how many equal the
// text colour as BGRA; whether a changed pixel's channels are all one
// coverage (grey) or differ (sub-pixel).
static void pixels(const char *what, HDC dc, DWORD fill, COLORREF colour, RECT box)
{
    long w, h;
    DWORD *p = bits_of(dc, &w, &h);
    if (!p)
        return;
    DWORD as_bgra = (GetRValue(colour) << 16) | (GetGValue(colour) << 8) | GetBValue(colour);
    long changed = 0, outside = 0, exact = 0, exact_rgb = 0, alpha_kept = 0, alpha_ff = 0, alpha_0 = 0, mixed = 0;
    for (long y = 0; y < h; y++)
        for (long x = 0; x < w; x++) {
            DWORD v = p[y * w + x];
            if (v == fill)
                continue;
            changed++;
            if (x < box.left || x >= box.right || y < box.top || y >= box.bottom)
                outside++;
            exact += v == as_bgra || v == (as_bgra | 0xFF000000);
            exact_rgb += (v & 0xFFFFFF) == as_bgra;
            DWORD a = v >> 24;
            alpha_kept += a == (fill >> 24);
            alpha_ff += a == 0xFF;
            alpha_0 += a == 0;
            // Coverage per channel, from fill to colour.
            int cov[3];
            for (int c = 0; c < 3; c++) {
                int f = (fill >> (c * 8)) & 0xFF, t = (as_bgra >> (c * 8)) & 0xFF, got = (v >> (c * 8)) & 0xFF;
                cov[c] = t == f ? -1 : (got - f) * 255 / (t - f);
            }
            int lo = 255, hi = 0;
            for (int c = 0; c < 3; c++)
                if (cov[c] >= 0) {
                    lo = min(lo, cov[c]);
                    hi = max(hi, cov[c]);
                }
            mixed += hi - lo > 8;
        }
    printf("%s: changed=%ld outside_box=%ld exact=%ld exact_rgb=%ld alpha_kept=%ld alpha_ff=%ld alpha_0=%ld subpixel=%ld\n", what, changed,
           outside, exact, exact_rgb, alpha_kept, alpha_ff, alpha_0, mixed);
}

static void fill(HDC dc, DWORD value)
{
    long w, h;
    DWORD *p = bits_of(dc, &w, &h);
    GdiFlush();
    for (long k = 0; p && k < w * h; k++)
        p[k] = value;
}

static void run(const char *what, IDWriteBitmapRenderTarget *t, IDWriteRenderingParams *params, IDWriteFontFace *face, const WCHAR *text,
                float em, float x, float y, DWRITE_MEASURING_MODE mode, DWORD fillv, COLORREF colour)
{
    UINT32 cps[16];
    UINT16 glyphs[16];
    UINT32 n = (UINT32)wcslen(text);
    for (UINT32 k = 0; k < n; k++)
        cps[k] = text[k];
    face->GetGlyphIndices(cps, n, glyphs);
    DWRITE_GLYPH_RUN gr = {};
    gr.fontFace = face;
    gr.fontEmSize = em;
    gr.glyphCount = n;
    gr.glyphIndices = glyphs;
    HDC dc = t->GetMemoryDC();
    fill(dc, fillv);
    RECT box = {-7, -7, -7, -7};
    HRESULT hr = guarded_draw_at(t, x, y, mode, &gr, params, colour, &box);
    printf("%s: hr=%08lx box=%ld,%ld,%ld,%ld\n", what, hr, box.left, box.top, box.right, box.bottom);
    pixels(what, dc, fillv, colour, box);
}

int main()
{
    setvbuf(stdout, NULL, _IONBF, 0);
    slots();
    IDWriteFactory *factory = NULL;
    if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory), (IUnknown **)&factory))) {
        printf("no factory\n");
        return 1;
    }
    IDWriteGdiInterop *interop = NULL;
    factory->GetGdiInterop(&interop);
    IUnknown *u = NULL;
    printf("interop QI IDWriteGdiInterop1=%08lx\n", interop->QueryInterface(__uuidof(IDWriteGdiInterop1), (void **)&u));
    if (u)
        u->Release();

    // Creation and its errors.
    IDWriteBitmapRenderTarget *t = (IDWriteBitmapRenderTarget *)(UINT_PTR)0x1234;
    HRESULT hr = interop->CreateBitmapRenderTarget(NULL, 0, 0, &t);
    printf("create 0x0: hr=%08lx target=%d\n", hr, t != NULL && t != (void *)0x1234);
    if (SUCCEEDED(hr) && t) {
        dib("0x0", t->GetMemoryDC());
        state("0x0", t);
        t->Release();
    }
    t = (IDWriteBitmapRenderTarget *)(UINT_PTR)0x1234;
    hr = interop->CreateBitmapRenderTarget(NULL, 0, 5, &t);
    printf("create 0x5: hr=%08lx target=%d\n", hr, t != NULL && t != (void *)0x1234);
    if (SUCCEEDED(hr) && t) {
        dib("0x5", t->GetMemoryDC());
        t->Release();
    }
    t = (IDWriteBitmapRenderTarget *)(UINT_PTR)0x1234;
    hr = interop->CreateBitmapRenderTarget(NULL, 0x7FFFFFFF, 0x7FFFFFFF, &t);
    printf("create huge: hr=%08lx target=%d\n", hr, t != NULL && t != (void *)0x1234);
    if (SUCCEEDED(hr) && t)
        t->Release();
    // (A NULL out pointer: Windows writes through it, the process ends.)
    HDC screen = GetDC(NULL);
    t = NULL;
    hr = interop->CreateBitmapRenderTarget(screen, 3, 2, &t);
    printf("create screen dc 3x2: hr=%08lx\n", hr);
    if (t) {
        dib("screen 3x2", t->GetMemoryDC());
        t->Release();
    }
    ReleaseDC(NULL, screen);
    HDC mem = CreateCompatibleDC(NULL);
    SetMapMode(mem, MM_LOMETRIC);
    t = NULL;
    hr = interop->CreateBitmapRenderTarget(mem, 3, 2, &t);
    printf("create lometric dc 3x2: hr=%08lx\n", hr);
    if (t) {
        dib("lometric 3x2", t->GetMemoryDC());
        t->Release();
    }
    DeleteDC(mem);

    // A 2x2 target: its DIB, defaults, QueryInterface.
    t = NULL;
    hr = interop->CreateBitmapRenderTarget(NULL, 2, 2, &t);
    printf("create 2x2: hr=%08lx\n", hr);
    dib("2x2", t->GetMemoryDC());
    state("2x2", t);
    printf("2x2: memory dc again same=%d\n", t->GetMemoryDC() == t->GetMemoryDC());
    const struct {
        const char *name;
        GUID iid;
    } iids[] = {
        {"IDWriteBitmapRenderTarget", __uuidof(IDWriteBitmapRenderTarget)},
        {"IDWriteBitmapRenderTarget1", __uuidof(IDWriteBitmapRenderTarget1)},
#ifdef T2
        {"IDWriteBitmapRenderTarget2", __uuidof(IDWriteBitmapRenderTarget2)},
#endif
#ifdef T3
        {"IDWriteBitmapRenderTarget3", __uuidof(IDWriteBitmapRenderTarget3)},
#endif
    };
    for (auto &q : iids) {
        u = NULL;
        hr = t->QueryInterface(q.iid, (void **)&u);
        printf("target QI %s=%08lx same=%d\n", q.name, hr, u == (IUnknown *)t);
        if (u)
            u->Release();
    }
    IDWriteBitmapRenderTarget1 *t1 = NULL;
    t->QueryInterface(__uuidof(IDWriteBitmapRenderTarget1), (void **)&t1);
    if (t1) {
        printf("antialias default=%d\n", t1->GetTextAntialiasMode());
        printf("antialias set 1=%08lx get=%d\n", t1->SetTextAntialiasMode(DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE), t1->GetTextAntialiasMode());
        printf("antialias set 2=%08lx get=%d\n", t1->SetTextAntialiasMode((DWRITE_TEXT_ANTIALIAS_MODE)2), t1->GetTextAntialiasMode());
        printf("antialias set 0=%08lx get=%d\n", t1->SetTextAntialiasMode(DWRITE_TEXT_ANTIALIAS_MODE_CLEARTYPE), t1->GetTextAntialiasMode());
    }
#ifdef T2
    {
        IDWriteBitmapRenderTarget2 *t2 = NULL;
        t->QueryInterface(__uuidof(IDWriteBitmapRenderTarget2), (void **)&t2);
        if (t2) {
            DWRITE_BITMAP_DATA_BGRA32 data = {};
            hr = t2->GetBitmapData(&data);
            long w, h;
            DWORD *p = bits_of(t->GetMemoryDC(), &w, &h);
            printf("bitmapdata: hr=%08lx %ux%u same_bits=%d\n", hr, data.width, data.height, (void *)data.pixels == (void *)p);
            t2->Release();
        }
    }
#endif

    // Pixels per DIP and transform: their errors and what they keep.
    printf("ppd set 2=%08lx get=%g\n", t->SetPixelsPerDip(2), t->GetPixelsPerDip());
    printf("ppd set 0=%08lx get=%g\n", t->SetPixelsPerDip(0), t->GetPixelsPerDip());
    printf("ppd set -1=%08lx get=%g\n", t->SetPixelsPerDip(-1), t->GetPixelsPerDip());
    printf("ppd set 1.5=%08lx get=%g\n", t->SetPixelsPerDip(1.5f), t->GetPixelsPerDip());
    printf("ppd set 1=%08lx get=%g\n", t->SetPixelsPerDip(1), t->GetPixelsPerDip());
    DWRITE_MATRIX m = {2, 0.5f, 0, 3, 10, 20};
    printf("transform set=%08lx\n", t->SetCurrentTransform(&m));
    state("after transform", t);
    printf("transform set null=%08lx\n", t->SetCurrentTransform(NULL));
    state("after null transform", t);
    DWRITE_MATRIX singular = {0, 0, 0, 0, 1, 1};
    printf("transform set singular=%08lx\n", t->SetCurrentTransform(&singular));
    state("after singular", t);
    t->SetCurrentTransform(NULL);
    printf("gettransform null=%08lx getsize null=%08lx\n", guarded_get_transform(t), guarded_get_size(t));

    // Resize: the DC, the bitmap, the pixels.
    HDC dc_before = t->GetMemoryDC();
    HGDIOBJ bmp_before = GetCurrentObject(dc_before, OBJ_BITMAP);
    fill(dc_before, 0x11223344);
    hr = t->Resize(5, 3);
    HDC dc_after = t->GetMemoryDC();
    printf("resize 5x3: hr=%08lx same_dc=%d same_bitmap=%d old_bitmap_type=%lu\n", hr, dc_after == dc_before,
           GetCurrentObject(dc_after, OBJ_BITMAP) == bmp_before, GetObjectType(bmp_before));
    dib("5x3", dc_after);
    state("5x3", t);
    fill(dc_after, 0x55667788);
    HGDIOBJ bmp53 = GetCurrentObject(dc_after, OBJ_BITMAP);
    hr = t->Resize(5, 3);
    printf("resize same: hr=%08lx same_bitmap=%d\n", hr, GetCurrentObject(t->GetMemoryDC(), OBJ_BITMAP) == bmp53);
    dib("5x3 again", t->GetMemoryDC());
    hr = t->Resize(0, 0);
    printf("resize 0x0: hr=%08lx\n", hr);
    dib("resized 0x0", t->GetMemoryDC());
    state("resized 0x0", t);
    hr = t->Resize(4, 0);
    printf("resize 4x0: hr=%08lx\n", hr);
    hr = t->Resize(0x7FFFFFFF, 0x7FFFFFFF);
    printf("resize huge: hr=%08lx\n", hr);
    state("after huge", t);
    t->Release();

    // DrawGlyphRun.
    IDWriteFontCollection *fonts = NULL;
    factory->GetSystemFontCollection(&fonts);
    UINT32 index = 0;
    BOOL exists = FALSE;
    fonts->FindFamilyName(L"Arial", &index, &exists);
    IDWriteFontFamily *family = NULL;
    fonts->GetFontFamily(index, &family);
    IDWriteFont *font = NULL;
    family->GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, &font);
    IDWriteFontFace *face = NULL;
    font->CreateFontFace(&face);
    IDWriteRenderingParams *params = NULL, *gray = NULL, *aliased = NULL, *natural = NULL;
    factory->CreateRenderingParams(&params);
    printf("params default: gamma=%g contrast=%g cleartype=%g geometry=%d mode=%d\n", params->GetGamma(), params->GetEnhancedContrast(),
           params->GetClearTypeLevel(), params->GetPixelGeometry(), params->GetRenderingMode());
    factory->CreateCustomRenderingParams(1.8f, 0.5f, 0.0f, DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_RENDERING_MODE_NATURAL, &gray);
    factory->CreateCustomRenderingParams(1.0f, 0.0f, 0.0f, DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_RENDERING_MODE_ALIASED, &aliased);
    factory->CreateCustomRenderingParams(1.0f, 0.0f, 1.0f, DWRITE_PIXEL_GEOMETRY_RGB, DWRITE_RENDERING_MODE_NATURAL, &natural);
    DWRITE_FONT_METRICS fm;
    face->GetMetrics(&fm);
    printf("arial upem=%u ascent=%u descent=%u\n", fm.designUnitsPerEm, fm.ascent, fm.descent);

    t = NULL;
    interop->CreateBitmapRenderTarget(NULL, 64, 48, &t);
    const COLORREF colour = RGB(0x10, 0x80, 0xF0);
    run("H 20 at 4,30 default", t, params, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    run("H 20 at 4,30 default over grey", t, params, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0x80808080, colour);
    run("H 20 at 4,30 gray", t, gray, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    run("H 20 at 4,30 aliased", t, aliased, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    run("H 20 at 4,30 natural rgb", t, natural, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    run("H 20 at 4,30 gdi classic", t, params, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_GDI_CLASSIC, 0, colour);
    run("H 20 at 4.5,30.5 default", t, params, face, L"H", 20, 4.5f, 30.5f, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    run("Hi 20 at 4,30 default", t, params, face, L"Hi", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    run("space 20", t, params, face, L" ", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    run("H at -30,30 (outside)", t, params, face, L"H", 20, -30, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    run("H at 55,30 (clipped)", t, params, face, L"H", 20, 55, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    run("H white", t, params, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, RGB(255, 255, 255));
    run("H null params", t, NULL, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    t->SetPixelsPerDip(2);
    run("H 10 ppd 2", t, params, face, L"H", 10, 2, 15, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    t->SetPixelsPerDip(1);
    DWRITE_MATRIX shift = {1, 0, 0, 1, 10, 5};
    t->SetCurrentTransform(&shift);
    run("H 20 transform +10,+5", t, params, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    DWRITE_MATRIX twice = {2, 0, 0, 2, 0, 0};
    t->SetCurrentTransform(&twice);
    run("H 10 transform x2", t, params, face, L"H", 10, 2, 15, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    t->SetCurrentTransform(NULL);
    IDWriteBitmapRenderTarget1 *g1 = NULL;
    t->QueryInterface(__uuidof(IDWriteBitmapRenderTarget1), (void **)&g1);
    if (g1) {
        g1->SetTextAntialiasMode(DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        run("H 20 target grayscale", t, params, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
        run("H 20 target grayscale over grey", t, params, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0x80808080, colour);
        g1->SetTextAntialiasMode(DWRITE_TEXT_ANTIALIAS_MODE_CLEARTYPE);
        g1->Release();
    }
    RECT box;
    printf("draw null run: hr=%08lx\n", guarded_draw(t, NULL, params, &box));
    {
        UINT16 g = 0;
        DWRITE_GLYPH_RUN gr = {};
        gr.fontFace = face;
        gr.fontEmSize = 20;
        gr.glyphCount = 1;
        gr.glyphIndices = &g;
        HRESULT h1 = t->DrawGlyphRun(4, 30, DWRITE_MEASURING_MODE_NATURAL, &gr, params, 0, NULL);
        printf("draw null box: hr=%08lx\n", h1);
        gr.glyphCount = 0;
        box = {-7, -7, -7, -7};
        h1 = t->DrawGlyphRun(4, 30, DWRITE_MEASURING_MODE_NATURAL, &gr, params, 0, &box);
        printf("draw 0 glyphs: hr=%08lx box=%ld,%ld,%ld,%ld\n", h1, box.left, box.top, box.right, box.bottom);
        gr.glyphCount = 1;
        gr.fontFace = NULL;
        box = {-7, -7, -7, -7};
        h1 = guarded_draw(t, &gr, params, &box);
        printf("draw null face: hr=%08lx box=%ld,%ld,%ld,%ld\n", h1, box.left, box.top, box.right, box.bottom);
        gr.fontFace = face;
        gr.fontEmSize = 0;
        box = {-7, -7, -7, -7};
        h1 = t->DrawGlyphRun(4, 30, DWRITE_MEASURING_MODE_NATURAL, &gr, params, 0, &box);
        printf("draw em 0: hr=%08lx box=%ld,%ld,%ld,%ld\n", h1, box.left, box.top, box.right, box.bottom);
    }
    // A 0x0 target drawn into.
    t->Resize(0, 0);
    run("H into 0x0", t, params, face, L"H", 20, 4, 30, DWRITE_MEASURING_MODE_NATURAL, 0, colour);
    t->Release();

    // U+2022 in a few UI fonts: whether each has it, its advance.
    const WCHAR *families[] = {L"Segoe UI", L"Tahoma", L"Arial", L"Consolas", L"Microsoft Sans Serif", L"MS Sans Serif"};
    for (auto name : families) {
        fonts->FindFamilyName(name, &index, &exists);
        if (!exists) {
            printf("bullet %ls: no family\n", name);
            continue;
        }
        IDWriteFontFamily *fam = NULL;
        fonts->GetFontFamily(index, &fam);
        IDWriteFont *f = NULL;
        fam->GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, &f);
        BOOL has = FALSE;
        f->HasCharacter(0x2022, &has);
        printf("bullet %ls: has=%d\n", name, has);
        f->Release();
        fam->Release();
    }
    // The caption font's: GDI's glyph of U+2022 in it.
    NONCLIENTMETRICSW ncm = {sizeof ncm};
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
    HDC sdc = CreateCompatibleDC(NULL);
    HFONT cf = CreateFontIndirectW(&ncm.lfCaptionFont);
    SelectObject(sdc, cf);
    WORD gi[2] = {};
    DWORD got = GetGlyphIndicesW(sdc, L"\x2022x", 2, gi, GGI_MARK_NONEXISTING_GLYPHS);
    WCHAR fname[64] = {};
    GetTextFaceW(sdc, 64, fname);
    printf("caption font %ls height=%ld: glyphs=%lu bullet=%04x x=%04x\n", fname, ncm.lfCaptionFont.lfHeight, got, gi[0], gi[1]);
    DeleteObject(cf);
    DeleteDC(sdc);
    return 0;
}
