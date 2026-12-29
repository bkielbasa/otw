// What a Scintilla program (Notepad4) needs of Direct2D beyond #2003 (#2909):
// window and compatible render targets, rectangles, lines and clips.
//
// Prints: the vtable slot MSVC calls for each method the two targets add,
// their IIDs, what a window target and a compatible target report, and the
// alpha of each pixel of an 8x8 target after one drawing (white, opaque, on
// transparent black).
//
// cl /nologo /W3 /EHsc /MD d2d2909.cpp d2d1.lib windowscodecs.lib ole32.lib user32.lib
#define UNICODE
#include <windows.h>
#include <d2d1.h>
#include <wincodec.h>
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
    ID2D1HwndRenderTarget *h = (ID2D1HwndRenderTarget *)&fake;
    ID2D1BitmapRenderTarget *bt = (ID2D1BitmapRenderTarget *)&fake;
    ID2D1Bitmap *bm;
    D2D1_SIZE_U u = D2D1::SizeU(1, 1);
    SLOT("hwnd CheckWindowState", h->CheckWindowState());
    SLOT("hwnd Resize", h->Resize(&u));
    SLOT("hwnd GetHwnd", h->GetHwnd());
    SLOT("bitmaptarget GetBitmap", bt->GetBitmap(&bm));
    guid("ID2D1HwndRenderTarget", __uuidof(ID2D1HwndRenderTarget));
    guid("ID2D1BitmapRenderTarget", __uuidof(ID2D1BitmapRenderTarget));
    guid("ID2D1Bitmap", __uuidof(ID2D1Bitmap));
}

static ID2D1Factory *factory;
static IWICImagingFactory *wic;

static void report(const char *name, ID2D1RenderTarget *rt)
{
    D2D1_PIXEL_FORMAT f = rt->GetPixelFormat();
    D2D1_SIZE_U p = rt->GetPixelSize();
    D2D1_SIZE_F s = rt->GetSize();
    FLOAT x, y;
    rt->GetDpi(&x, &y);
    printf("target %s format=%u alpha=%u pixels=%ux%u size=%gx%g dpi=%gx%g aa=%d textaa=%d\n", name, (unsigned)f.format,
           (unsigned)f.alphaMode, p.width, p.height, s.width, s.height, x, y, (int)rt->GetAntialiasMode(),
           (int)rt->GetTextAntialiasMode());
}

static void targets()
{
    WNDCLASS c = {};
    c.lpfnWndProc = DefWindowProc;
    c.lpszClassName = L"d2d2909";
    c.hInstance = GetModuleHandle(NULL);
    RegisterClass(&c);
    HWND w = CreateWindow(L"d2d2909", L"", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 300, 200, NULL, NULL, c.hInstance, NULL);
    RECT r;
    GetClientRect(w, &r);
    printf("client %ldx%ld\n", r.right, r.bottom);
    ID2D1HwndRenderTarget *h = NULL;
    HRESULT hr = factory->CreateHwndRenderTarget(D2D1::RenderTargetProperties(), D2D1::HwndRenderTargetProperties(w), &h);
    printf("hwnd-default hr=%08lx\n", (unsigned long)hr);
    if (h) {
        report("hwnd-default", h);
        ID2D1BitmapRenderTarget *b = NULL;
        hr = h->CreateCompatibleRenderTarget(&b);
        printf("compatible-none hr=%08lx\n", (unsigned long)hr);
        if (b) {
            report("compatible-none", b);
            b->Release();
        }
        hr = h->CreateCompatibleRenderTarget(D2D1::SizeF(8, 6), &b);
        printf("compatible-size hr=%08lx\n", (unsigned long)hr);
        if (b) {
            report("compatible-size", b);
            ID2D1Bitmap *bm = NULL;
            b->GetBitmap(&bm);
            D2D1_PIXEL_FORMAT f = bm->GetPixelFormat();
            D2D1_SIZE_U p = bm->GetPixelSize();
            printf("bitmap format=%u alpha=%u pixels=%ux%u\n", (unsigned)f.format, (unsigned)f.alphaMode, p.width, p.height);
            bm->Release();
            b->Release();
        }
        hr = h->CreateCompatibleRenderTarget(D2D1::SizeF(2.5f, 3.25f), &b);
        printf("compatible-fraction hr=%08lx\n", (unsigned long)hr);
        if (b) {
            report("compatible-fraction", b);
            b->Release();
        }
        D2D1_SIZE_U u = D2D1::SizeU(17, 9);
        printf("resize hr=%08lx\n", (unsigned long)h->Resize(&u));
        report("hwnd-resized", h);
        printf("state %u\n", (unsigned)h->CheckWindowState());
        h->Release();
    }
    DestroyWindow(w);
}

typedef void (*drawing)(ID2D1RenderTarget *, ID2D1SolidColorBrush *);

static void draw(const char *name, D2D1_ANTIALIAS_MODE aa, drawing how)
{
    IWICBitmap *bitmap;
    ID2D1RenderTarget *rt;
    ID2D1SolidColorBrush *brush;
    wic->CreateBitmap(8, 8, GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad, &bitmap);
    factory->CreateWicBitmapRenderTarget(bitmap, D2D1::RenderTargetProperties(), &rt);
    rt->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 1), &brush);
    rt->BeginDraw();
    rt->Clear(D2D1::ColorF(0, 0, 0, 0));
    rt->SetAntialiasMode(aa);
    how(rt, brush);
    HRESULT hr = rt->EndDraw();
    BYTE px[8 * 8 * 4];
    bitmap->CopyPixels(NULL, 32, sizeof px, px);
    printf("draw %s %s end=%08lx", name, aa == D2D1_ANTIALIAS_MODE_ALIASED ? "aliased" : "aa", (unsigned long)hr);
    for (int y = 0; y < 8; y++) {
        printf(" ");
        for (int x = 0; x < 8; x++)
            printf("%02x", px[y * 32 + x * 4 + 3]);
    }
    printf("\n");
    brush->Release();
    rt->Release();
    bitmap->Release();
}

#define D(name, body)                                                                    \
    do {                                                                                 \
        drawing how = [](ID2D1RenderTarget *rt, ID2D1SolidColorBrush *b) { body; };      \
        draw(name, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, how);                              \
        draw(name, D2D1_ANTIALIAS_MODE_ALIASED, how);                                    \
    } while (0)

static void drawings()
{
    D("fill-whole", rt->FillRectangle(D2D1::RectF(1, 2, 5, 4), b));
    D("fill-half", rt->FillRectangle(D2D1::RectF(1.5f, 1.5f, 4.5f, 3.5f), b));
    D("fill-quarter", rt->FillRectangle(D2D1::RectF(1.25f, 1.75f, 4.75f, 3.25f), b));
    D("fill-empty", rt->FillRectangle(D2D1::RectF(3, 3, 3, 6), b));
    D("fill-swapped", rt->FillRectangle(D2D1::RectF(5, 4, 1, 2), b));
    D("rect-half", rt->DrawRectangle(D2D1::RectF(1.5f, 1.5f, 5.5f, 4.5f), b, 1));
    D("rect-whole", rt->DrawRectangle(D2D1::RectF(1, 1, 5, 4), b, 1));
    D("rect-wide", rt->DrawRectangle(D2D1::RectF(2, 2, 6, 6), b, 2));
    D("line-h-half", rt->DrawLine(D2D1::Point2F(1, 2.5f), D2D1::Point2F(6, 2.5f), b, 1));
    D("line-h-whole", rt->DrawLine(D2D1::Point2F(1, 3), D2D1::Point2F(6, 3), b, 1));
    D("line-v-half", rt->DrawLine(D2D1::Point2F(2.5f, 1), D2D1::Point2F(2.5f, 6), b, 1));
    D("line-diagonal", rt->DrawLine(D2D1::Point2F(1, 1), D2D1::Point2F(6, 6), b, 1));
    D("line-wide", rt->DrawLine(D2D1::Point2F(1, 4), D2D1::Point2F(6, 4), b, 2));
    D("clip-whole", rt->PushAxisAlignedClip(D2D1::RectF(2, 2, 5, 5), rt->GetAntialiasMode());
      rt->FillRectangle(D2D1::RectF(0, 0, 8, 8), b); rt->PopAxisAlignedClip());
    D("clip-half", rt->PushAxisAlignedClip(D2D1::RectF(1.5f, 1.5f, 4.5f, 4.5f), rt->GetAntialiasMode());
      rt->FillRectangle(D2D1::RectF(0, 0, 8, 8), b); rt->PopAxisAlignedClip());
    D("clip-clear", rt->PushAxisAlignedClip(D2D1::RectF(2, 2, 5, 5), rt->GetAntialiasMode());
      rt->Clear(D2D1::ColorF(1, 1, 1, 1)); rt->PopAxisAlignedClip());
    D("clip-nested", rt->PushAxisAlignedClip(D2D1::RectF(1, 1, 5, 5), rt->GetAntialiasMode());
      rt->PushAxisAlignedClip(D2D1::RectF(3, 0, 8, 8), rt->GetAntialiasMode()); rt->FillRectangle(D2D1::RectF(0, 0, 8, 8), b);
      rt->PopAxisAlignedClip(); rt->PopAxisAlignedClip());
}

// A 4x3 bitmap with its pixels (0,0), (1,0) and (0,1) opaque, drawn with a
// compatible target, filled through a bitmap brush and drawn as it is.
static ID2D1Bitmap *pattern(ID2D1RenderTarget *rt)
{
    ID2D1BitmapRenderTarget *bt;
    ID2D1SolidColorBrush *white;
    ID2D1Bitmap *bitmap;
    rt->CreateCompatibleRenderTarget(D2D1::SizeF(4, 3), &bt);
    bt->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 1), &white);
    bt->BeginDraw();
    bt->Clear(D2D1::ColorF(0, 0, 0, 0));
    bt->FillRectangle(D2D1::RectF(0, 0, 2, 1), white);
    bt->FillRectangle(D2D1::RectF(0, 1, 1, 2), white);
    bt->EndDraw();
    bt->GetBitmap(&bitmap);
    white->Release();
    bt->Release();
    return bitmap;
}

static void tiled(ID2D1RenderTarget *rt, D2D1_EXTEND_MODE mode, D2D1_RECT_F rect)
{
    ID2D1Bitmap *bitmap = pattern(rt);
    ID2D1BitmapBrush *brush;
    rt->CreateBitmapBrush(bitmap, D2D1::BitmapBrushProperties(mode, mode), &brush);
    rt->FillRectangle(rect, brush);
    brush->Release();
    bitmap->Release();
}

static void placed(ID2D1RenderTarget *rt, const D2D1_RECT_F *to, float opacity, const D2D1_RECT_F *from)
{
    ID2D1Bitmap *bitmap = pattern(rt);
    rt->DrawBitmap(bitmap, to, opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, from);
    bitmap->Release();
}

static void bitmaps()
{
    D("brush-wrap", tiled(rt, D2D1_EXTEND_MODE_WRAP, D2D1::RectF(1, 1, 8, 7)));
    D("brush-clamp", tiled(rt, D2D1_EXTEND_MODE_CLAMP, D2D1::RectF(1, 0, 8, 7)));
    D("brush-default", ID2D1Bitmap *bm = pattern(rt); ID2D1BitmapBrush *br; rt->CreateBitmapBrush(bm, &br);
      rt->FillRectangle(D2D1::RectF(0, 0, 8, 8), br); br->Release(); bm->Release());
    D("bitmap-null", placed(rt, NULL, 1.0f, NULL));
    D("bitmap-at", D2D1_RECT_F to = D2D1::RectF(2, 3, 6, 6); placed(rt, &to, 0.5f, NULL));
    D("bitmap-part", D2D1_RECT_F to = D2D1::RectF(3, 3, 5, 5); D2D1_RECT_F from = D2D1::RectF(0, 0, 2, 2);
      placed(rt, &to, 1.0f, &from));
}

int main()
{
    setvbuf(stdout, NULL, _IONBF, 0);
    CoInitialize(NULL);
    D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, &factory);
    CoCreateInstance(CLSID_WICImagingFactory, NULL, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&wic));
    slots();
    targets();
    drawings();
    bitmaps();
    return 0;
}
