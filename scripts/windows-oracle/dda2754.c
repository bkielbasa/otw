/* What DXGI's desktop duplication answers (#2754):
 * IDXGIOutput1::DuplicateOutput, IDXGIOutput5::DuplicateOutput1 and every
 * method of IDXGIOutputDuplication, on a machine without a GPU: which
 * devices it takes, a second duplication, the frames a still and a
 * changing desktop give, the pointer, a window with a display affinity,
 * and what a change of the display mode leaves.
 *
 * Each line is `section case: values`. Pointers and times are never
 * printed, only whether they were set or equal another.
 *
 * cl /nologo /W3 /MT dda2754.c   (x64 and x86); dda2754 SECTION
 * A section that is not done in 60 s ends itself with `stuck`.
 */
#define _CRT_SECURE_NO_WARNINGS
#define COBJMACROS
#define INITGUID
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_6.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "d3d11.lib")
#pragma comment(lib, "dxguid.lib")

#ifndef WDA_EXCLUDEFROMCAPTURE
#define WDA_EXCLUDEFROMCAPTURE 0x11
#endif

static IDXGIFactory1 *factory;
static IDXGIAdapter1 *adapter;
static IDXGIOutput *output;
static IDXGIOutput1 *output1;
static IDXGIOutput5 *output5;
static ID3D11Device *device;
static ID3D11DeviceContext *context;
static const char *section;

static DWORD WINAPI watchdog(void *p)
{
    (void)p;
    Sleep(60000);
    printf("stuck\n");
    fflush(stdout);
    ExitProcess(9);
    return 0;
}

static void pump(DWORD ms)
{
    DWORD end = GetTickCount() + ms;
    MSG m;
    for (;;) {
        DWORD now = GetTickCount();
        if ((LONG)(end - now) <= 0) return;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
    }
}

static COLORREF colour = RGB(10, 200, 30);

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (m == WM_PAINT) {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(h, &ps);
        HBRUSH b = CreateSolidBrush(colour);
        FillRect(dc, &ps.rcPaint, b);
        DeleteObject(b);
        EndPaint(h, &ps);
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

static HWND window_at(int x, int y, int cx, int cy, DWORD style)
{
    static int made;
    HWND h;
    if (!made) {
        WNDCLASSW c = {0};
        c.lpfnWndProc = proc;
        c.hInstance = GetModuleHandleW(NULL);
        c.hCursor = LoadCursorW(NULL, (LPCWSTR)IDC_ARROW);
        c.lpszClassName = L"dda2754";
        RegisterClassW(&c);
        made = 1;
    }
    h = CreateWindowExW(WS_EX_TOPMOST, L"dda2754", L"dda2754", style | WS_VISIBLE, x, y, cx, cy, NULL, NULL, GetModuleHandleW(NULL), NULL);
    UpdateWindow(h);
    return h;
}

static HRESULT device_on(IDXGIAdapter *a, D3D_DRIVER_TYPE type, ID3D11Device **d, ID3D11DeviceContext **c)
{
    return D3D11CreateDevice(a, type, NULL, D3D11_CREATE_DEVICE_BGRA_SUPPORT, NULL, 0, D3D11_SDK_VERSION, d, NULL, c);
}

static int start(void)
{
    HRESULT hr = CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory);
    if (FAILED(hr)) { printf("%s no factory %08lx\n", section, hr); return 0; }
    hr = IDXGIFactory1_EnumAdapters1(factory, 0, &adapter);
    if (FAILED(hr)) { printf("%s no adapter %08lx\n", section, hr); return 0; }
    hr = IDXGIAdapter1_EnumOutputs(adapter, 0, &output);
    if (FAILED(hr)) { printf("%s no output %08lx\n", section, hr); return 0; }
    hr = IDXGIOutput_QueryInterface(output, &IID_IDXGIOutput1, (void **)&output1);
    if (FAILED(hr)) { printf("%s no output1 %08lx\n", section, hr); return 0; }
    hr = IDXGIOutput_QueryInterface(output, &IID_IDXGIOutput5, (void **)&output5);
    if (FAILED(hr)) printf("%s no output5 %08lx\n", section, hr);
    hr = device_on((IDXGIAdapter *)adapter, D3D_DRIVER_TYPE_UNKNOWN, &device, &context);
    if (FAILED(hr)) { printf("%s no device %08lx\n", section, hr); return 0; }
    return 1;
}

static ULONG refs(void *p)
{
    IUnknown *u = (IUnknown *)p;
    IUnknown_AddRef(u);
    return IUnknown_Release(u);
}

#define UNSET ((void *)(ULONG_PTR)0x5A5A5A5A)

static const char *what(void *p)
{
    return p == UNSET ? "untouched" : p ? "set" : "null";
}

static HRESULT dup(IUnknown *d, IDXGIOutputDuplication **out, const char *name)
{
    HRESULT hr;
    *out = UNSET;
    hr = IDXGIOutput1_DuplicateOutput(output1, d, out);
    printf("%s %s: %08lx %s\n", section, name, hr, what(*out));
    if (FAILED(hr)) *out = NULL;
    return hr;
}

static void drop(IDXGIOutputDuplication *d, const char *name)
{
    if (d) printf("%s release %s: %lu\n", section, name, IDXGIOutputDuplication_Release(d));
}

static void show_desc(IDXGIOutputDuplication *d, const char *name)
{
    DXGI_OUTDUPL_DESC s;
    memset(&s, 0x5A, sizeof s);
    IDXGIOutputDuplication_GetDesc(d, &s);
    printf("%s %s desc: size %u mode %ux%u refresh %u/%u format %u scan %u scaling %u rotation %u memory %d\n", section, name,
           (unsigned)sizeof s, s.ModeDesc.Width, s.ModeDesc.Height, s.ModeDesc.RefreshRate.Numerator, s.ModeDesc.RefreshRate.Denominator,
           s.ModeDesc.Format, s.ModeDesc.ScanlineOrdering, s.ModeDesc.Scaling, s.Rotation, s.DesktopImageInSystemMemory);
}

/* The start: adapters, outputs and what a device of each may duplicate. */
static void s_create(void)
{
    IDXGIOutputDuplication *a, *b, *c, *many[6];
    ID3D11Device *d2, *warp;
    ID3D11DeviceContext *c2, *cw;
    IDXGIDevice *dxgi;
    IDXGIAdapter1 *second;
    HRESULT hr;
    int i;
    if (!start()) return;
    if (dup((IUnknown *)device, &a, "first") == S_OK) {
        IUnknown *u;
        const IID *ids[] = {&IID_IUnknown, &IID_IDXGIObject, &IID_IDXGIDeviceSubObject, &IID_IDXGIOutputDuplication, &IID_ID3D11Device, &IID_IDXGIOutput};
        const char *names[] = {"IUnknown", "IDXGIObject", "IDXGIDeviceSubObject", "IDXGIOutputDuplication", "ID3D11Device", "IDXGIOutput"};
        const IID *parents[] = {&IID_IDXGIOutput, &IID_IDXGIAdapter, &IID_IDXGIFactory, &IID_IDXGIDevice, &IID_ID3D11Device};
        const char *parent_names[] = {"IDXGIOutput", "IDXGIAdapter", "IDXGIFactory", "IDXGIDevice", "ID3D11Device"};
        printf("%s refs: %lu\n", section, refs(a));
        show_desc(a, "first");
        for (i = 0; i < 6; i++) {
            hr = IDXGIOutputDuplication_QueryInterface(a, ids[i], (void **)&u);
            printf("%s query %s: %08lx same %d\n", section, names[i], hr, u == (IUnknown *)a);
            if (u) IUnknown_Release(u);
        }
        for (i = 0; i < 5; i++) {
            u = NULL;
            hr = IDXGIOutputDuplication_GetParent(a, parents[i], (void **)&u);
            printf("%s parent %s: %08lx %s output %d\n", section, parent_names[i], hr, what(u), u == (IUnknown *)output);
            if (u) IUnknown_Release(u);
        }
        dup((IUnknown *)device, &b, "second, same device");
        drop(b, "second");
        if (device_on((IDXGIAdapter *)adapter, D3D_DRIVER_TYPE_UNKNOWN, &d2, &c2) == S_OK) {
            dup((IUnknown *)d2, &c, "second, another device");
            if (c) {
                DXGI_OUTDUPL_FRAME_INFO info;
                IDXGIResource *r = NULL;
                hr = IDXGIOutputDuplication_AcquireNextFrame(a, 0, &info, &r);
                printf("%s the first then: %08lx\n", section, hr);
                if (r) IDXGIResource_Release(r);
            }
            drop(c, "second, another device");
        }
    }
    drop(a, "first");
    ID3D11Device_QueryInterface(device, &IID_IDXGIDevice, (void **)&dxgi);
    dup((IUnknown *)dxgi, &b, "IDXGIDevice");
    drop(b, "IDXGIDevice's");
    dup((IUnknown *)context, &b, "the context");
    drop(b, "the context's");
    dup((IUnknown *)output, &b, "the output as device");
    drop(b, "the output's");
    dup(NULL, &b, "no device");
    hr = IDXGIOutput1_DuplicateOutput(output1, (IUnknown *)device, NULL);
    printf("%s nowhere to write: %08lx\n", section, hr);
    if (device_on(NULL, D3D_DRIVER_TYPE_WARP, &warp, &cw) == S_OK) {
        dup((IUnknown *)warp, &b, "WARP device");
        drop(b, "WARP's");
    }
    if (device_on(NULL, D3D_DRIVER_TYPE_HARDWARE, &warp, &cw) == S_OK) {
        dup((IUnknown *)warp, &b, "default hardware device");
        drop(b, "hardware's");
    }
    if (IDXGIFactory1_EnumAdapters1(factory, 1, &second) == S_OK && device_on((IDXGIAdapter *)second, D3D_DRIVER_TYPE_UNKNOWN, &warp, &cw) == S_OK) {
        dup((IUnknown *)warp, &b, "second adapter's device");
        drop(b, "second adapter's");
    }
    /* Many at once, a device each. */
    for (i = 0; i < 6; i++) {
        char name[32];
        many[i] = NULL;
        if (device_on((IDXGIAdapter *)adapter, D3D_DRIVER_TYPE_UNKNOWN, &d2, &c2) != S_OK) break;
        sprintf(name, "device %d of many", i + 1);
        dup((IUnknown *)d2, &many[i], name);
    }
    for (i = 0; i < 6; i++) if (many[i]) IDXGIOutputDuplication_Release(many[i]);
    /* Released with a frame held: a new one. */
    if (dup((IUnknown *)device, &a, "again") == S_OK) {
        DXGI_OUTDUPL_FRAME_INFO info;
        IDXGIResource *r = NULL;
        hr = IDXGIOutputDuplication_AcquireNextFrame(a, 500, &info, &r);
        printf("%s its frame: %08lx %s\n", section, hr, what(r));
        drop(a, "with a frame held");
        if (r) printf("%s the frame's refs after: %lu\n", section, refs(r));
        dup((IUnknown *)device, &b, "after that");
        drop(b, "after that");
        if (r) IDXGIResource_Release(r);
    }
}

/* DuplicateOutput1's formats and flags. */
static void s_formats(void)
{
    static const struct { const char *name; UINT count; DXGI_FORMAT f[3]; UINT flags; } cases[] = {
        {"BGRA8", 1, {87}, 0},
        {"RGBA8", 1, {28}, 0},
        {"RGBA16F", 1, {10}, 0},
        {"RGB10A2", 1, {24}, 0},
        {"BGRA8 sRGB", 1, {91}, 0},
        {"RGBA16F BGRA8", 2, {10, 87}, 0},
        {"BGRA8 RGBA16F", 2, {87, 10}, 0},
        {"RGB10A2 RGBA16F BGRA8", 3, {24, 10, 87}, 0},
        {"BGRX8", 1, {88}, 0},
        {"unknown", 1, {0}, 0},
        {"R8", 1, {61}, 0},
        {"BC1", 1, {71}, 0},
        {"unknown BGRA8", 2, {0, 87}, 0},
        {"BGRA8 flags 1", 1, {87}, 1},
        {"no formats", 0, {87}, 0},
    };
    HMODULE u = GetModuleHandleW(L"user32.dll");
    typedef DPI_AWARENESS_CONTEXT(WINAPI *Set)(DPI_AWARENESS_CONTEXT);
    Set set = (Set)GetProcAddress(u, "SetThreadDpiAwarenessContext");
    int round, i;
    IDXGIOutputDuplication *d;
    HRESULT hr;
    if (!start() || !output5) return;
    for (round = 0; round < 3; round++) {
        const char *aware = round == 0 ? "as started" : round == 1 ? "system aware" : "per monitor v2";
        if (round == 1) set((DPI_AWARENESS_CONTEXT)-2);
        if (round == 2) set((DPI_AWARENESS_CONTEXT)-4);
        for (i = 0; i < (int)(sizeof cases / sizeof *cases); i++) {
            d = UNSET;
            hr = IDXGIOutput5_DuplicateOutput1(output5, (IUnknown *)device, cases[i].flags, cases[i].count, cases[i].f, &d);
            printf("%s %s, %s: %08lx %s\n", section, aware, cases[i].name, hr, what(d));
            if (SUCCEEDED(hr) && d) {
                show_desc(d, cases[i].name);
                IDXGIOutputDuplication_Release(d);
            }
        }
        d = UNSET;
        hr = IDXGIOutput5_DuplicateOutput1(output5, (IUnknown *)device, 0, 1, NULL, &d);
        printf("%s %s, a count and no array: %08lx %s\n", section, aware, hr, what(d));
        if (SUCCEEDED(hr) && d) IDXGIOutputDuplication_Release(d);
        d = UNSET;
        hr = IDXGIOutput5_DuplicateOutput1(output5, NULL, 0, 1, cases[0].f, &d);
        printf("%s %s, no device: %08lx %s\n", section, aware, hr, what(d));
        dup((IUnknown *)device, &d, aware);
        if (d) {
            IDXGIOutputDuplication *e = UNSET;
            hr = IDXGIOutput5_DuplicateOutput1(output5, (IUnknown *)device, 0, 1, cases[0].f, &e);
            printf("%s %s, over a living one: %08lx %s\n", section, aware, hr, what(e));
            if (SUCCEEDED(hr) && e) IDXGIOutputDuplication_Release(e);
            IDXGIOutputDuplication_Release(d);
        }
    }
}

static void show_info(const char *name, HRESULT hr, DXGI_OUTDUPL_FRAME_INFO *f, IDXGIResource *r, DWORD took)
{
    printf("%s %s: %08lx %s present %d mouse %d frames %u coalesced %d protected %d pointer %ld,%ld visible %d metadata %u shape %u took %s\n", section, name, hr,
           what(r), f->LastPresentTime.QuadPart != 0, f->LastMouseUpdateTime.QuadPart != 0, f->AccumulatedFrames, f->RectsCoalesced,
           f->ProtectedContentMaskedOut, f->PointerPosition.Position.x, f->PointerPosition.Position.y, f->PointerPosition.Visible,
           f->TotalMetadataBufferSize, f->PointerShapeBufferSize, took < 40 ? "none" : took < 400 ? "some" : took < 700 ? "about 500" : took < 1400 ? "about 1000" : "long");
}

static HRESULT next(IDXGIOutputDuplication *d, UINT wait, DXGI_OUTDUPL_FRAME_INFO *f, IDXGIResource **r, const char *name)
{
    DWORD t = GetTickCount();
    HRESULT hr;
    memset(f, 0x5A, sizeof *f);
    *r = UNSET;
    hr = IDXGIOutputDuplication_AcquireNextFrame(d, wait, f, r);
    show_info(name, hr, f, *r, GetTickCount() - t);
    if (*r == UNSET) *r = NULL;
    return hr;
}

static void meta(IDXGIOutputDuplication *d, const char *name)
{
    static BYTE buf[65536];
    UINT need, i, n;
    HRESULT hr;
    need = 0x5A5A5A5A;
    hr = IDXGIOutputDuplication_GetFrameDirtyRects(d, sizeof buf, (RECT *)buf, &need);
    printf("%s %s dirty: %08lx need %u", section, name, hr, need);
    if (hr == S_OK) for (i = 0, n = need / sizeof(RECT); i < n && i < 12; i++) {
        RECT *r = (RECT *)buf + i;
        printf(" [%ld,%ld,%ld,%ld]", r->left, r->top, r->right, r->bottom);
    }
    printf("\n");
    need = 0x5A5A5A5A;
    hr = IDXGIOutputDuplication_GetFrameMoveRects(d, sizeof buf, (DXGI_OUTDUPL_MOVE_RECT *)buf, &need);
    printf("%s %s moves: %08lx need %u", section, name, hr, need);
    if (hr == S_OK) for (i = 0, n = need / sizeof(DXGI_OUTDUPL_MOVE_RECT); i < n && i < 12; i++) {
        DXGI_OUTDUPL_MOVE_RECT *m = (DXGI_OUTDUPL_MOVE_RECT *)buf + i;
        printf(" [%ld,%ld -> %ld,%ld,%ld,%ld]", m->SourcePoint.x, m->SourcePoint.y, m->DestinationRect.left, m->DestinationRect.top, m->DestinationRect.right, m->DestinationRect.bottom);
    }
    printf("\n");
}

static void shape(IDXGIOutputDuplication *d, const char *name, UINT size)
{
    static BYTE buf[262144];
    DXGI_OUTDUPL_POINTER_SHAPE_INFO i;
    UINT need = 0x5A5A5A5A, k, first = 0;
    HRESULT hr;
    memset(&i, 0x5A, sizeof i);
    memset(buf, 0x5A, sizeof buf);
    hr = IDXGIOutputDuplication_GetFramePointerShape(d, size, size ? buf : NULL, &need, &i);
    for (k = 0; k < sizeof buf; k++) if (buf[k] != 0x5A) { first = 1; break; }
    printf("%s %s shape %u: %08lx need %u type %u %ux%u pitch %u hot %ld,%ld written %u\n", section, name, size, hr, need, i.Type, i.Width, i.Height, i.Pitch,
           i.HotSpot.x, i.HotSpot.y, first);
}

/* The pixel of the frame's texture at x, y (0xAARRGGBB). */
static UINT pixel(IDXGIResource *r, int x, int y)
{
    ID3D11Texture2D *t, *s;
    D3D11_TEXTURE2D_DESC d;
    D3D11_MAPPED_SUBRESOURCE m;
    UINT v = 0xDEAD;
    HRESULT hr = IDXGIResource_QueryInterface(r, &IID_ID3D11Texture2D, (void **)&t);
    if (FAILED(hr)) return hr;
    ID3D11Texture2D_GetDesc(t, &d);
    d.Usage = D3D11_USAGE_STAGING;
    d.BindFlags = 0;
    d.MiscFlags = 0;
    d.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    hr = ID3D11Device_CreateTexture2D(device, &d, NULL, &s);
    if (FAILED(hr)) { ID3D11Texture2D_Release(t); return hr; }
    ID3D11DeviceContext_CopyResource(context, (ID3D11Resource *)s, (ID3D11Resource *)t);
    if (SUCCEEDED(ID3D11DeviceContext_Map(context, (ID3D11Resource *)s, 0, D3D11_MAP_READ, 0, &m))) {
        v = *(UINT *)((BYTE *)m.pData + y * m.RowPitch + x * 4);
        ID3D11DeviceContext_Unmap(context, (ID3D11Resource *)s, 0);
    }
    ID3D11Texture2D_Release(s);
    ID3D11Texture2D_Release(t);
    return v;
}

/* Take the frames there are until none comes for `quiet` ms. */
static void drain(IDXGIOutputDuplication *d, UINT quiet)
{
    int i;
    for (i = 0; i < 100; i++) {
        DXGI_OUTDUPL_FRAME_INFO f;
        IDXGIResource *r = NULL;
        HRESULT hr = IDXGIOutputDuplication_AcquireNextFrame(d, quiet, &f, &r);
        if (r) IDXGIResource_Release(r);
        if (hr != S_OK) return;
        IDXGIOutputDuplication_ReleaseFrame(d);
    }
}

static void s_frames(void)
{
    IDXGIOutputDuplication *d;
    DXGI_OUTDUPL_FRAME_INFO f;
    IDXGIResource *r, *r2, *kept;
    ID3D11Texture2D *t;
    HRESULT hr;
    HWND w;
    if (!start()) return;
    SetCursorPos(700, 500);
    w = window_at(100, 100, 300, 200, WS_POPUP);
    pump(500);
    if (dup((IUnknown *)device, &d, "made") != S_OK) return;
    printf("%s release before any: %08lx\n", section, IDXGIOutputDuplication_ReleaseFrame(d));
    meta(d, "before any");
    shape(d, "before any", 65536);
    hr = next(d, 0, &f, &r, "first at once");
    if (hr != S_OK) hr = next(d, 1000, &f, &r, "first waited");
    if (hr != S_OK) return;
    meta(d, "first");
    shape(d, "first", 65536);
    if (IDXGIResource_QueryInterface(r, &IID_ID3D11Texture2D, (void **)&t) == S_OK) {
        D3D11_TEXTURE2D_DESC s;
        ID3D11Device *of;
        DXGI_USAGE usage = 0;
        HANDLE shared = NULL;
        ID3D11Texture2D_GetDesc(t, &s);
        ID3D11Texture2D_GetDevice(t, &of);
        printf("%s texture: %ux%u mips %u array %u format %u samples %u,%u usage %u bind %x cpu %x misc %x device %d\n", section, s.Width, s.Height, s.MipLevels,
               s.ArraySize, s.Format, s.SampleDesc.Count, s.SampleDesc.Quality, s.Usage, s.BindFlags, s.CPUAccessFlags, s.MiscFlags, of == device);
        hr = IDXGIResource_GetUsage(r, &usage);
        printf("%s its usage: %08lx %x\n", section, hr, usage);
        hr = IDXGIResource_GetSharedHandle(r, &shared);
        printf("%s its shared handle: %08lx %d\n", section, hr, shared != NULL);
        ID3D11Texture2D_Release(t);
    }
    printf("%s refs of the frame: %lu\n", section, refs(r));
    printf("%s window pixel: %08x corner %08x\n", section, pixel(r, 200, 200), pixel(r, 5, 5));
    printf("%s pointer pixel: %08x beside %08x\n", section, pixel(r, 702, 506), pixel(r, 690, 506));
    hr = next(d, 0, &f, &r2, "a second before the release");
    if (r2) IDXGIResource_Release(r2);
    kept = r;
    printf("%s release: %08lx\n", section, IDXGIOutputDuplication_ReleaseFrame(d));
    printf("%s release again: %08lx\n", section, IDXGIOutputDuplication_ReleaseFrame(d));
    meta(d, "after the release");
    shape(d, "after the release", 65536);
    printf("%s the frame kept: refs %lu pixel %08x\n", section, refs(kept), pixel(kept, 200, 200));
    drain(d, 700);
    hr = next(d, 0, &f, &r, "still, at once");
    hr = next(d, 500, &f, &r, "still, 500 ms");
    colour = RGB(200, 30, 10);
    InvalidateRect(w, NULL, FALSE);
    UpdateWindow(w);
    hr = next(d, 1000, &f, &r, "a window drew");
    if (hr == S_OK) {
        meta(d, "a window drew");
        printf("%s drawn: %08x same texture %d kept one %08x\n", section, pixel(r, 200, 200), r == kept, pixel(kept, 200, 200));
        IDXGIResource_Release(r);
        IDXGIOutputDuplication_ReleaseFrame(d);
    }
    IDXGIResource_Release(kept);
    drain(d, 700);
    {
        /* Two changes before the frame is taken. */
        colour = RGB(1, 2, 3);
        InvalidateRect(w, NULL, FALSE);
        UpdateWindow(w);
        pump(200);
        colour = RGB(4, 5, 6);
        InvalidateRect(w, NULL, FALSE);
        UpdateWindow(w);
        pump(200);
        hr = next(d, 1000, &f, &r, "two drawings");
        if (hr == S_OK) {
            meta(d, "two drawings");
            IDXGIResource_Release(r);
            IDXGIOutputDuplication_ReleaseFrame(d);
        }
        drain(d, 700);
    }
    {
        /* Drawn over while the frame is held. */
        colour = RGB(7, 8, 9);
        InvalidateRect(w, NULL, FALSE);
        UpdateWindow(w);
        hr = next(d, 1000, &f, &r, "held");
        if (hr == S_OK) {
            colour = RGB(70, 80, 90);
            InvalidateRect(w, NULL, FALSE);
            UpdateWindow(w);
            pump(300);
            printf("%s held after more drawing: %08x\n", section, pixel(r, 200, 200));
            IDXGIResource_Release(r);
            printf("%s release: %08lx\n", section, IDXGIOutputDuplication_ReleaseFrame(d));
            hr = next(d, 1000, &f, &r, "after held");
            if (hr == S_OK) {
                printf("%s after held: %08x\n", section, pixel(r, 200, 200));
                meta(d, "after held");
                IDXGIResource_Release(r);
                IDXGIOutputDuplication_ReleaseFrame(d);
            }
        }
        drain(d, 700);
    }
    /* A part of the window, and the window moved. */
    {
        RECT part = {20, 30, 60, 50};
        colour = RGB(100, 100, 0);
        InvalidateRect(w, &part, FALSE);
        UpdateWindow(w);
        hr = next(d, 1000, &f, &r, "a part drawn");
        if (hr == S_OK) { meta(d, "a part drawn"); IDXGIResource_Release(r); IDXGIOutputDuplication_ReleaseFrame(d); }
        drain(d, 700);
        SetWindowPos(w, NULL, 140, 130, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        hr = next(d, 1000, &f, &r, "moved");
        if (hr == S_OK) { meta(d, "moved"); IDXGIResource_Release(r); IDXGIOutputDuplication_ReleaseFrame(d); }
        drain(d, 700);
    }
    /* Arguments. */
    hr = IDXGIOutputDuplication_AcquireNextFrame(d, 0, NULL, &r);
    printf("%s acquire without info: %08lx\n", section, hr);
    hr = IDXGIOutputDuplication_AcquireNextFrame(d, 0, &f, NULL);
    printf("%s acquire without resource: %08lx\n", section, hr);
    colour = RGB(100, 100, 100);
    InvalidateRect(w, NULL, FALSE);
    UpdateWindow(w);
    hr = next(d, 1000, &f, &r, "for the arguments");
    if (hr == S_OK) {
        UINT need;
        RECT one[1];
        DXGI_MAPPED_RECT m;
        IDXGIResource_Release(r);
        need = 0x5A5A5A5A;
        hr = IDXGIOutputDuplication_GetFrameDirtyRects(d, 0, NULL, &need);
        printf("%s dirty with 0 bytes: %08lx need %u\n", section, hr, need);
        need = 0x5A5A5A5A;
        hr = IDXGIOutputDuplication_GetFrameDirtyRects(d, 15, one, &need);
        printf("%s dirty with 15 bytes: %08lx need %u\n", section, hr, need);
        hr = IDXGIOutputDuplication_GetFrameDirtyRects(d, 16, one, NULL);
        printf("%s dirty without the need: %08lx\n", section, hr);
        need = 0x5A5A5A5A;
        hr = IDXGIOutputDuplication_GetFrameDirtyRects(d, 16, NULL, &need);
        printf("%s dirty without a buffer: %08lx need %u\n", section, hr, need);
        need = 0x5A5A5A5A;
        hr = IDXGIOutputDuplication_GetFrameMoveRects(d, 0, NULL, &need);
        printf("%s moves with 0 bytes: %08lx need %u\n", section, hr, need);
        m.pBits = UNSET;
        m.Pitch = 0x5A5A5A5A;
        hr = IDXGIOutputDuplication_MapDesktopSurface(d, &m);
        printf("%s map: %08lx pitch %d %s\n", section, hr, m.Pitch, what(m.pBits));
        if (hr == S_OK) printf("%s mapped pixel %08x\n", section, *(UINT *)(m.pBits + 200 * m.Pitch + 200 * 4));
        hr = IDXGIOutputDuplication_MapDesktopSurface(d, &m);
        printf("%s map again: %08lx\n", section, hr);
        printf("%s unmap: %08lx\n", section, IDXGIOutputDuplication_UnMapDesktopSurface(d));
        printf("%s unmap again: %08lx\n", section, IDXGIOutputDuplication_UnMapDesktopSurface(d));
        IDXGIOutputDuplication_ReleaseFrame(d);
        printf("%s map without a frame: %08lx\n", section, IDXGIOutputDuplication_MapDesktopSurface(d, &m));
    }
    drop(d, "end");
}

static void s_pointer(void)
{
    IDXGIOutputDuplication *d;
    DXGI_OUTDUPL_FRAME_INFO f;
    IDXGIResource *r;
    HRESULT hr;
    HWND w;
    int i;
    static const struct { const char *name; LPCWSTR id; } shapes[] = {
        {"ibeam", (LPCWSTR)IDC_IBEAM}, {"hand", (LPCWSTR)IDC_HAND}, {"cross", (LPCWSTR)IDC_CROSS}, {"none", NULL}, {"arrow", (LPCWSTR)IDC_ARROW},
    };
    static BYTE and_bits[128], xor_bits[128];
    if (!start()) return;
    w = window_at(100, 100, 300, 200, WS_POPUP);
    SetCursorPos(200, 200);
    pump(500);
    if (dup((IUnknown *)device, &d, "made") != S_OK) return;
    hr = next(d, 1000, &f, &r, "first");
    if (hr == S_OK) {
        shape(d, "first", 65536);
        if (f.PointerShapeBufferSize) {
            shape(d, "first, short", f.PointerShapeBufferSize - 1);
            shape(d, "first, none", 0);
            shape(d, "first, exact", f.PointerShapeBufferSize);
        }
        IDXGIResource_Release(r);
        IDXGIOutputDuplication_ReleaseFrame(d);
    }
    drain(d, 700);
    SetCursorPos(240, 230);
    pump(100);
    hr = next(d, 1000, &f, &r, "moved");
    if (hr == S_OK) {
        meta(d, "moved");
        shape(d, "moved", 65536);
        printf("%s moved pixel: %08x\n", section, pixel(r, 150, 150));
        IDXGIResource_Release(r);
        IDXGIOutputDuplication_ReleaseFrame(d);
    }
    drain(d, 700);
    for (i = 0; i < 5; i++) {
        HCURSOR c = shapes[i].id ? LoadCursorW(NULL, shapes[i].id) : NULL;
        SetClassLongPtrW(w, GCLP_HCURSOR, (LONG_PTR)c);
        SetCursorPos(240 + i % 2, 230);
        SetCursor(c);
        pump(200);
        hr = next(d, 1000, &f, &r, shapes[i].name);
        if (hr == S_OK) {
            shape(d, shapes[i].name, 65536);
            IDXGIResource_Release(r);
            IDXGIOutputDuplication_ReleaseFrame(d);
        }
        drain(d, 500);
    }
    memset(and_bits, 0xFF, sizeof and_bits);
    memset(xor_bits, 0xF0, sizeof xor_bits);
    {
        HCURSOR c = CreateCursor(GetModuleHandleW(NULL), 5, 6, 32, 32, and_bits, xor_bits);
        SetClassLongPtrW(w, GCLP_HCURSOR, (LONG_PTR)c);
        SetCursorPos(250, 230);
        SetCursor(c);
        pump(200);
        hr = next(d, 1000, &f, &r, "one-bit");
        if (hr == S_OK) { shape(d, "one-bit", 65536); IDXGIResource_Release(r); IDXGIOutputDuplication_ReleaseFrame(d); }
    }
    drop(d, "end");
}

static void affinity_look(IDXGIOutputDuplication **d, HWND w, const char *name)
{
    DXGI_OUTDUPL_FRAME_INFO f;
    IDXGIResource *r;
    InvalidateRect(w, NULL, FALSE);
    UpdateWindow(w);
    pump(400);
    if (!*d && dup((IUnknown *)device, d, name) != S_OK) return;
    if (next(*d, 1000, &f, &r, name) == S_OK) {
        printf("%s %s: edge %08x inside %08x middle %08x caption %08x outside %08x over it %08x\n", section, name, pixel(r, 210, 250), pixel(r, 213, 250), pixel(r, 350, 300), pixel(r, 350, 212),
               pixel(r, 205, 250), pixel(r, 280, 300));
        meta(*d, name);
        IDXGIResource_Release(r);
        IDXGIOutputDuplication_ReleaseFrame(*d);
    }
    drain(*d, 500);
}

static void s_affinity(void)
{
    static const DWORD values[] = {0, 1, 0x11, 0x10, 3, 0xFFFFFFFF, 0};
    IDXGIOutputDuplication *d = NULL;
    HWND behind, w, over;
    HDC dc;
    int i;
    if (!start()) return;
    SetCursorPos(900, 700);
    colour = RGB(0, 0, 250);
    behind = window_at(150, 150, 500, 400, WS_POPUP);
    pump(200);
    colour = RGB(10, 200, 30);
    w = window_at(203, 203, 300, 200, WS_OVERLAPPEDWINDOW);
    over = window_at(260, 280, 40, 40, WS_POPUP);
    pump(300);
    for (i = 0; i < 7; i++) {
        char name[32];
        BOOL ok = SetWindowDisplayAffinity(w, values[i]);
        sprintf(name, "affinity %lx", values[i]);
        printf("%s set %lx: %d\n", section, values[i], ok);
        affinity_look(&d, w, name);
        dc = GetDC(NULL);
        printf("%s %s, GetPixel: %06lx\n", section, name, GetPixel(dc, 350, 300));
        ReleaseDC(NULL, dc);
    }
    (void)behind;
    (void)over;
    drop(d, "end");
}

static LONG mode(DWORD cx, DWORD cy)
{
    DEVMODEW m;
    memset(&m, 0, sizeof m);
    m.dmSize = sizeof m;
    m.dmPelsWidth = cx;
    m.dmPelsHeight = cy;
    m.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
    return ChangeDisplaySettingsW(&m, 0);
}

static void after_lost(IDXGIOutputDuplication *d, const char *name)
{
    DXGI_OUTDUPL_FRAME_INFO f;
    DXGI_MAPPED_RECT m;
    IDXGIResource *r;
    next(d, 0, &f, &r, name);
    if (r) IDXGIResource_Release(r);
    next(d, 500, &f, &r, name);
    if (r) IDXGIResource_Release(r);
    printf("%s %s release: %08lx\n", section, name, IDXGIOutputDuplication_ReleaseFrame(d));
    meta(d, name);
    shape(d, name, 65536);
    printf("%s %s map: %08lx\n", section, name, IDXGIOutputDuplication_MapDesktopSurface(d, &m));
    printf("%s %s unmap: %08lx\n", section, name, IDXGIOutputDuplication_UnMapDesktopSurface(d));
    show_desc(d, name);
}

static void s_mode(void)
{
    IDXGIOutputDuplication *d, *e;
    DXGI_OUTDUPL_FRAME_INFO f;
    IDXGIResource *r;
    HRESULT hr;
    int cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
    int nx = cx == 800 ? 1024 : 800, ny = cx == 800 ? 768 : 600;
    if (!start()) return;
    printf("%s screen %dx%d\n", section, cx, cy);
    if (dup((IUnknown *)device, &d, "made") != S_OK) return;
    drain(d, 500);
    printf("%s to %dx%d: %ld\n", section, nx, ny, mode(nx, ny));
    pump(1000);
    after_lost(d, "after the change");
    dup((IUnknown *)device, &e, "a new one beside it");
    drop(e, "the new one");
    drop(d, "the lost one");
    if (dup((IUnknown *)device, &d, "after the release") != S_OK) return;
    show_desc(d, "after the release");
    hr = next(d, 1000, &f, &r, "its first");
    printf("%s back: %ld\n", section, mode(cx, cy));
    pump(1000);
    if (hr == S_OK) {
        printf("%s release of the frame held over the change: %08lx\n", section, IDXGIOutputDuplication_ReleaseFrame(d));
        IDXGIResource_Release(r);
    }
    after_lost(d, "after the way back");
    drop(d, "end");
}

typedef struct { IDXGIOutputDuplication *d; } Waiting;
static DWORD WINAPI waiter(void *p)
{
    DXGI_OUTDUPL_FRAME_INFO f;
    IDXGIResource *r;
    next(((Waiting *)p)->d, 3000, &f, &r, "waited over a mode change");
    if (r) IDXGIResource_Release(r);
    return 0;
}

static void s_wait(void)
{
    Waiting w;
    HANDLE t;
    int cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
    if (!start()) return;
    SetCursorPos(500, 500);
    if (dup((IUnknown *)device, &w.d, "made") != S_OK) return;
    drain(w.d, 700);
    t = CreateThread(NULL, 0, waiter, &w, 0, NULL);
    pump(500);
    printf("%s release from another thread: %08lx\n", section, IDXGIOutputDuplication_ReleaseFrame(w.d));
    printf("%s change: %ld\n", section, mode(cx == 800 ? 1024 : 800, cx == 800 ? 768 : 600));
    WaitForSingleObject(t, 5000);
    printf("%s back: %ld\n", section, mode(cx, cy));
    pump(500);
    drop(w.d, "end");
}

/* Round 2: more formats, per-monitor awareness version 1, several
 * processes at once, the output's own modes, and a mode change while a
 * frame is held, looked at before that frame's release. */
static void s_more(void)
{
    static const struct { const char *name; DXGI_FORMAT f; } formats[] = {
        {"RGBA8 sRGB", 29}, {"RGB10 XR", 89}, {"BGRA8 typeless", 90}, {"RGBA8 typeless", 27}, {"RGB10A2 typeless", 23}, {"RGBA16F typeless", 9},
        {"BGRX8 sRGB", 93}, {"RGBA32F", 2}, {"RGBA16", 11}, {"B5G6R5", 85}, {"NV12", 103},
    };
    typedef DPI_AWARENESS_CONTEXT(WINAPI *Set)(DPI_AWARENESS_CONTEXT);
    Set set = (Set)GetProcAddress(GetModuleHandleW(L"user32.dll"), "SetThreadDpiAwarenessContext");
    static const DXGI_FORMAT bgra[1] = {87};
    IDXGIOutputDuplication *d;
    IDXGIResource *r;
    DXGI_OUTDUPL_FRAME_INFO f;
    DXGI_MODE_DESC modes[256];
    DXGI_MAPPED_RECT m;
    HRESULT hr;
    HANDLE children[6] = {0};
    char self[MAX_PATH];
    int i, cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
    UINT n = 256;
    if (!start() || !output5) return;
    hr = IDXGIOutput_GetDisplayModeList(output, 87, 0, &n, modes);
    printf("%s modes: %08lx %u", section, hr, n);
    for (i = 0; hr == S_OK && i < (int)n && i < 3; i++) printf(" [%ux%u %u/%u scan %u scaling %u]", modes[i].Width, modes[i].Height, modes[i].RefreshRate.Numerator, modes[i].RefreshRate.Denominator, modes[i].ScanlineOrdering, modes[i].Scaling);
    printf("\n");
    set((DPI_AWARENESS_CONTEXT)-3);
    d = UNSET;
    hr = IDXGIOutput5_DuplicateOutput1(output5, (IUnknown *)device, 0, 1, bgra, &d);
    printf("%s per monitor v1: %08lx %s\n", section, hr, what(d));
    if (SUCCEEDED(hr) && d) IDXGIOutputDuplication_Release(d);
    set((DPI_AWARENESS_CONTEXT)-4);
    for (i = 0; i < (int)(sizeof formats / sizeof *formats); i++) {
        d = UNSET;
        hr = IDXGIOutput5_DuplicateOutput1(output5, (IUnknown *)device, 0, 1, &formats[i].f, &d);
        printf("%s %s: %08lx %s\n", section, formats[i].name, hr, what(d));
        if (SUCCEEDED(hr) && d) IDXGIOutputDuplication_Release(d);
    }
    /* Five more processes, each holding one for some seconds. */
    if (dup((IUnknown *)device, &d, "the parent's") != S_OK) return;
    GetModuleFileNameA(NULL, self, sizeof self);
    for (i = 0; i < 6; i++) {
        STARTUPINFOA si = {sizeof si};
        PROCESS_INFORMATION pi;
        char line[MAX_PATH + 32];
        sprintf(line, "\"%s\" child %d", self, i + 1);
        if (CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) children[i] = pi.hProcess;
        Sleep(1000);
    }
    hr = next(d, 1000, &f, &r, "the parent's still");
    if (r) IDXGIResource_Release(r);
    if (hr == S_OK) IDXGIOutputDuplication_ReleaseFrame(d);
    for (i = 0; i < 6; i++) if (children[i]) WaitForSingleObject(children[i], 15000);
    drop(d, "the parent's");
    /* A frame held over a mode change. */
    if (dup((IUnknown *)device, &d, "to be lost") != S_OK) return;
    hr = next(d, 1000, &f, &r, "held");
    printf("%s change: %ld\n", section, mode(cx == 800 ? 1024 : 800, cx == 800 ? 768 : 600));
    pump(1000);
    if (hr == S_OK) {
        meta(d, "held and lost");
        printf("%s held and lost map: %08lx\n", section, IDXGIOutputDuplication_MapDesktopSurface(d, &m));
        printf("%s held and lost unmap: %08lx\n", section, IDXGIOutputDuplication_UnMapDesktopSurface(d));
        IDXGIResource_Release(r);
        hr = next(d, 0, &f, &r, "held and lost");
        printf("%s held and lost release: %08lx\n", section, IDXGIOutputDuplication_ReleaseFrame(d));
        printf("%s held and lost release again: %08lx\n", section, IDXGIOutputDuplication_ReleaseFrame(d));
        hr = next(d, 0, &f, &r, "released and lost");
    }
    drop(d, "the lost one");
    printf("%s back: %ld\n", section, mode(cx, cy));
}

static void s_child(const char *which)
{
    IDXGIOutputDuplication *d;
    DXGI_OUTDUPL_FRAME_INFO f;
    IDXGIResource *r;
    char name[32];
    if (!start()) return;
    sprintf(name, "process %s", which);
    if (dup((IUnknown *)device, &d, name) != S_OK) return;
    next(d, 1000, &f, &r, name);
    Sleep(8000);
    IDXGIOutputDuplication_Release(d);
}

int main(int argc, char **argv)
{
    section = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    if (!strcmp(section, "create")) s_create();
    else if (!strcmp(section, "formats")) s_formats();
    else if (!strcmp(section, "frames")) s_frames();
    else if (!strcmp(section, "pointer")) s_pointer();
    else if (!strcmp(section, "affinity")) s_affinity();
    else if (!strcmp(section, "mode")) s_mode();
    else if (!strcmp(section, "wait")) s_wait();
    else if (!strcmp(section, "more")) s_more();
    else if (!strcmp(section, "child")) { s_child(argc > 2 ? argv[2] : ""); return 0; }
    else return 2;
    printf("%s done\n", section);
    return 0;
}
