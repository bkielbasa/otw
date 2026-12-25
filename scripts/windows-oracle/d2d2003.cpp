// What Inkscape 1.4's cairo (MSYS2's 1.18.4 with its "glyph bitmap with
// D2D" patch) needs of Direct2D and the UCRT (#2003): cairo draws each
// glyph into a WIC bitmap through ID2D1Factory::CreateWicBitmapRenderTarget
// (A8 for aliased and grayscale text, PBGRA for ClearType), and GTK's
// text classifies with wctype/iswctype.
//
// Prints: the vtable slot MSVC calls for each method used (a fake object
// whose stubs note their index), the IIDs, D2D1CreateFactory's answers,
// CreateWicBitmapRenderTarget's for bitmap and pixel format pairs, a new
// target's defaults, EndDraw out of turn, and what Clear and DrawGlyphRun
// leave in the bitmap (counts, boxes and channel relations only: no glyph
// images); then wctype's masks.
//
// cl /nologo /W3 /EHsc /MD d2d2003.cpp d2d1.lib dwrite.lib windowscodecs.lib ole32.lib
#define UNICODE
#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wincodec.h>
#include <wctype.h>
#include <stdio.h>
#include <string.h>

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
    table<79>::fill(vtbl);
    ID2D1Factory *f = (ID2D1Factory *)&fake;
    ID2D1RenderTarget *rt = (ID2D1RenderTarget *)&fake;
    ID2D1SolidColorBrush *b = (ID2D1SolidColorBrush *)&fake;
    ID2D1RenderTarget *made;
    ID2D1SolidColorBrush *brush;
    D2D1_RENDER_TARGET_PROPERTIES props = D2D1::RenderTargetProperties();
    D2D1_COLOR_F c = D2D1::ColorF(0, 0);
    D2D1_MATRIX_3X2_F m = D2D1::Matrix3x2F::Identity();
    DWRITE_GLYPH_RUN run = {};
    FLOAT x, y;
    SLOT("factory CreateWicBitmapRenderTarget", f->CreateWicBitmapRenderTarget(NULL, &props, &made));
    SLOT("factory GetDesktopDpi", f->GetDesktopDpi(&x, &y));
    SLOT("factory CreateDCRenderTarget", f->CreateDCRenderTarget(&props, (ID2D1DCRenderTarget **)&made));
    SLOT("target GetFactory", rt->GetFactory((ID2D1Factory **)&made));
    SLOT("target CreateSolidColorBrush", rt->CreateSolidColorBrush(c, &brush));
    SLOT("target DrawGlyphRun", rt->DrawGlyphRun(D2D1::Point2F(), &run, b));
    SLOT("target SetTransform", rt->SetTransform(m));
    SLOT("target GetTransform", rt->GetTransform(&m));
    SLOT("target SetAntialiasMode", rt->SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED));
    SLOT("target GetAntialiasMode", rt->GetAntialiasMode());
    SLOT("target SetTextAntialiasMode", rt->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_ALIASED));
    SLOT("target GetTextAntialiasMode", rt->GetTextAntialiasMode());
    SLOT("target Flush", rt->Flush());
    SLOT("target Clear", rt->Clear(c));
    SLOT("target BeginDraw", rt->BeginDraw());
    SLOT("target EndDraw", rt->EndDraw());
    SLOT("target SetDpi", rt->SetDpi(96, 96));
    SLOT("target GetDpi", rt->GetDpi(&x, &y));
    SLOT("target IsSupported", rt->IsSupported(&props));
    SLOT("brush GetOpacity", b->GetOpacity());
    SLOT("brush SetColor", b->SetColor(c));
    guid("ID2D1Factory", __uuidof(ID2D1Factory));
    guid("ID2D1Resource", __uuidof(ID2D1Resource));
    guid("ID2D1RenderTarget", __uuidof(ID2D1RenderTarget));
    guid("ID2D1Brush", __uuidof(ID2D1Brush));
    guid("ID2D1SolidColorBrush", __uuidof(ID2D1SolidColorBrush));
}

static ID2D1Factory *factory;
static IWICImagingFactory *wic;
static IDWriteFontFace *face;

static IWICBitmap *bitmap(const GUID &format, UINT w, UINT h)
{
    IWICBitmap *b = NULL;
    HRESULT hr = wic->CreateBitmap(w, h, format, WICBitmapCacheOnLoad, &b);
    if (FAILED(hr))
        printf("wic CreateBitmap hr=%08lx\n", hr);
    return b;
}

static void creation()
{
    D2D1_FACTORY_OPTIONS options = {D2D1_DEBUG_LEVEL_NONE};
    void *out = (void *)1;
    HRESULT hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(IUnknown), &options, &out);
    printf("create iunknown hr=%08lx out=%d\n", hr, out != NULL);
    if (SUCCEEDED(hr))
        ((IUnknown *)out)->Release();
    out = (void *)1;
    hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(IDWriteFactory), &options, &out);
    printf("create other hr=%08lx out=%d\n", hr, out != NULL);
    out = (void *)1;
    hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(ID2D1Factory), NULL, &out);
    printf("create nooptions hr=%08lx out=%d\n", hr, out != NULL);
    if (SUCCEEDED(hr))
        ((IUnknown *)out)->Release();
    out = (void *)1;
    hr = D2D1CreateFactory((D2D1_FACTORY_TYPE)7, __uuidof(ID2D1Factory), NULL, &out);
    printf("create badtype hr=%08lx out=%d\n", hr, out != NULL);
    hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(ID2D1Factory), &options, (void **)&factory);
    printf("create factory hr=%08lx\n", hr);
    IUnknown *q = NULL;
    hr = factory->QueryInterface(__uuidof(ID2D1Resource), (void **)&q);
    printf("factory qi resource hr=%08lx\n", hr);
    if (q)
        q->Release();
}

struct Pair {
    const char *name;
    const GUID *wic;
    DXGI_FORMAT format;
    D2D1_ALPHA_MODE alpha;
};

static void targets()
{
    static const Pair pairs[] = {
        {"a8/a8-premul", &GUID_WICPixelFormat8bppAlpha, DXGI_FORMAT_A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED},
        {"a8/unknown", &GUID_WICPixelFormat8bppAlpha, DXGI_FORMAT_UNKNOWN, D2D1_ALPHA_MODE_UNKNOWN},
        {"a8/a8-straight", &GUID_WICPixelFormat8bppAlpha, DXGI_FORMAT_A8_UNORM, D2D1_ALPHA_MODE_STRAIGHT},
        {"a8/bgra-premul", &GUID_WICPixelFormat8bppAlpha, DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED},
        {"pbgra/bgra-premul", &GUID_WICPixelFormat32bppPBGRA, DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED},
        {"pbgra/unknown", &GUID_WICPixelFormat32bppPBGRA, DXGI_FORMAT_UNKNOWN, D2D1_ALPHA_MODE_UNKNOWN},
        {"pbgra/bgra-ignore", &GUID_WICPixelFormat32bppPBGRA, DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE},
        {"pbgra/a8-premul", &GUID_WICPixelFormat32bppPBGRA, DXGI_FORMAT_A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED},
        {"bgra/bgra-premul", &GUID_WICPixelFormat32bppBGRA, DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED},
        {"bgr/bgra-ignore", &GUID_WICPixelFormat32bppBGR, DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE},
    };
    for (const Pair &p : pairs) {
        IWICBitmap *b = bitmap(*p.wic, 8, 8);
        ID2D1RenderTarget *rt = (ID2D1RenderTarget *)1;
        D2D1_RENDER_TARGET_PROPERTIES props =
            D2D1::RenderTargetProperties(D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1::PixelFormat(p.format, p.alpha));
        HRESULT hr = factory->CreateWicBitmapRenderTarget(b, props, &rt);
        printf("target %s hr=%08lx out=%d", p.name, hr, rt != NULL);
        if (SUCCEEDED(hr)) {
            D2D1_PIXEL_FORMAT pf = rt->GetPixelFormat();
            D2D1_SIZE_U px = rt->GetPixelSize();
            D2D1_SIZE_F sz = rt->GetSize();
            FLOAT dx, dy;
            rt->GetDpi(&dx, &dy);
            printf(" format=%d alpha=%d pixels=%ux%u size=%gx%g dpi=%g,%g aa=%d textaa=%d", pf.format, pf.alphaMode, px.width,
                   px.height, sz.width, sz.height, dx, dy, rt->GetAntialiasMode(), rt->GetTextAntialiasMode());
            rt->Release();
        }
        printf("\n");
        if (b)
            b->Release();
    }
    // (A NULL bitmap is not asked: Windows' d2d1.dll reads through it and
    // the process ends with an access violation, run 51805382770.)
}

// The bitmap's bytes after a draw: the inked box, counts and values.
static void report(const char *name, IWICBitmap *b, UINT w, UINT h, UINT bpp, HRESULT hr)
{
    BYTE px[64 * 64 * 4];
    UINT stride = w * bpp;
    WICRect r = {0, 0, (INT)w, (INT)h};
    HRESULT copied = b->CopyPixels(&r, stride, stride * h, px);
    int l = w, t = h, rr = -1, bb = -1, ink = 0, full = 0, levels = 0, fringe = 0, alpha_min = 255, alpha_max = 0;
    bool seen[256] = {};
    for (UINT y = 0; y < h; y++)
        for (UINT x = 0; x < w; x++) {
            BYTE *p = px + y * stride + x * bpp;
            // A8: the byte; PBGRA (drawn black on white): 255 - green.
            int v = bpp == 1 ? p[0] : 255 - p[1];
            if (bpp == 4) {
                if (p[0] != p[1] || p[1] != p[2])
                    fringe++;
                alpha_min = min(alpha_min, (int)p[3]);
                alpha_max = max(alpha_max, (int)p[3]);
            }
            if (v) {
                ink++;
                if (v == 255)
                    full++;
                if (!seen[v])
                    levels++;
                seen[v] = true;
                l = min(l, (int)x), t = min(t, (int)y), rr = max(rr, (int)x + 1), bb = max(bb, (int)y + 1);
            }
        }
    printf("draw %s end=%08lx copy=%08lx box=%d,%d,%d,%d ink=%d full=%d levels=%d", name, hr, copied, ink ? l : 0, ink ? t : 0,
           ink ? rr : 0, ink ? bb : 0, ink, full, levels);
    if (bpp == 4)
        printf(" fringe=%d alpha=%d-%d corner=%02x%02x%02x%02x", fringe, alpha_min, alpha_max, px[3], px[2], px[1], px[0]);
    printf("\n");
}

// One glyph as cairo draws it: em size 1 under a scaling transform, the
// origin moved by the glyph offset.
static void draw(const char *name, const GUID &format, DXGI_FORMAT dxgi, D2D1_TEXT_ANTIALIAS_MODE mode, bool white, bool begin)
{
    const UINT w = 16, h = 16, bpp = dxgi == DXGI_FORMAT_A8_UNORM ? 1 : 4;
    IWICBitmap *b = bitmap(format, w, h);
    ID2D1RenderTarget *rt = NULL;
    HRESULT hr = factory->CreateWicBitmapRenderTarget(
        b, D2D1::RenderTargetProperties(D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1::PixelFormat(dxgi, D2D1_ALPHA_MODE_PREMULTIPLIED)), &rt);
    if (FAILED(hr)) {
        printf("draw %s target hr=%08lx\n", name, hr);
        return;
    }
    ID2D1SolidColorBrush *brush = NULL;
    hr = rt->CreateSolidColorBrush(D2D1::ColorF(D2D1::ColorF::Black, 1.0), &brush);
    D2D1_COLOR_F got = brush->GetColor();
    if (!strcmp(name, "a8-gray"))
        printf("brush hr=%08lx color=%g,%g,%g,%g opacity=%g\n", hr, got.r, got.g, got.b, got.a, brush->GetOpacity());
    UINT16 index = 0;
    UINT32 cp = 'H';
    face->GetGlyphIndices(&cp, 1, &index);
    FLOAT advance = 0;
    DWRITE_GLYPH_OFFSET offset = {2.0f / 12, -13.0f / 12};
    DWRITE_GLYPH_RUN run = {face, 1.0f, 1, &index, &advance, &offset, FALSE, 0};
    rt->SetTextAntialiasMode(mode);
    if (begin)
        rt->BeginDraw();
    rt->Clear(white ? D2D1::ColorF(D2D1::ColorF::White, 1.0) : D2D1::ColorF(D2D1::ColorF::Black, 0.0));
    rt->SetTransform(D2D1::Matrix3x2F::Scale(12, 12));
    rt->DrawGlyphRun(D2D1::Point2F(0, 0), &run, brush, DWRITE_MEASURING_MODE_NATURAL);
    hr = rt->EndDraw();
    report(name, b, w, h, bpp, hr);
    brush->Release();
    rt->Release();
    b->Release();
}

static void drawing()
{
    IDWriteFactory *dw = NULL;
    DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory), (IUnknown **)&dw);
    IDWriteFontCollection *fonts = NULL;
    dw->GetSystemFontCollection(&fonts);
    UINT32 i = 0;
    BOOL found = FALSE;
    fonts->FindFamilyName(L"Arial", &i, &found);
    IDWriteFontFamily *family = NULL;
    fonts->GetFontFamily(i, &family);
    IDWriteFont *font = NULL;
    family->GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, &font);
    font->CreateFontFace(&face);
    draw("a8-aliased", GUID_WICPixelFormat8bppAlpha, DXGI_FORMAT_A8_UNORM, D2D1_TEXT_ANTIALIAS_MODE_ALIASED, false, true);
    draw("a8-gray", GUID_WICPixelFormat8bppAlpha, DXGI_FORMAT_A8_UNORM, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, false, true);
    draw("a8-cleartype", GUID_WICPixelFormat8bppAlpha, DXGI_FORMAT_A8_UNORM, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, false, true);
    draw("a8-default", GUID_WICPixelFormat8bppAlpha, DXGI_FORMAT_A8_UNORM, D2D1_TEXT_ANTIALIAS_MODE_DEFAULT, false, true);
    draw("pbgra-cleartype", GUID_WICPixelFormat32bppPBGRA, DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, true, true);
    draw("pbgra-gray", GUID_WICPixelFormat32bppPBGRA, DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, true, true);
    draw("pbgra-cleartype-clear", GUID_WICPixelFormat32bppPBGRA, DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, false, true);
    draw("a8-nobegin", GUID_WICPixelFormat8bppAlpha, DXGI_FORMAT_A8_UNORM, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, false, false);
    // EndDraw twice, and BeginDraw twice.
    IWICBitmap *b = bitmap(GUID_WICPixelFormat8bppAlpha, 4, 4);
    ID2D1RenderTarget *rt = NULL;
    factory->CreateWicBitmapRenderTarget(b, D2D1::RenderTargetProperties(), &rt);
    rt->BeginDraw();
    HRESULT first = rt->EndDraw();
    HRESULT second = rt->EndDraw();
    rt->BeginDraw();
    rt->BeginDraw();
    HRESULT nested = rt->EndDraw();
    HRESULT after = rt->EndDraw();
    printf("enddraw first=%08lx second=%08lx nested=%08lx after=%08lx\n", first, second, nested, after);
    rt->SetTextAntialiasMode((D2D1_TEXT_ANTIALIAS_MODE)9);
    printf("textaa bad=%d\n", rt->GetTextAntialiasMode());
    rt->Release();
    b->Release();
}

static void wctypes()
{
    static const char *names[] = {"alnum", "alpha", "blank", "cntrl", "digit", "graph", "lower", "print",
                                  "punct", "space", "upper", "xdigit", "", "Alpha", "ALPHA", "foo", "alpha "};
    for (const char *n : names) {
        wctype_t t = wctype(n);
        printf("wctype \"%s\"=%04x A=%x a=%x 1=%x space=%x !=%x\n", n, (unsigned)t, iswctype(L'A', t), iswctype(L'a', t),
               iswctype(L'1', t), iswctype(L' ', t), iswctype(L'!', t));
    }
}

int main()
{
    setvbuf(stdout, NULL, _IONBF, 0);
    slots();
    CoInitialize(NULL);
    CoCreateInstance(CLSID_WICImagingFactory, NULL, CLSCTX_INPROC_SERVER, __uuidof(IWICImagingFactory), (void **)&wic);
    creation();
    targets();
    drawing();
    wctypes();
    printf("done\n");
    return 0;
}
