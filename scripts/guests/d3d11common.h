/* What the Direct3D 11 test programs of #149 (d3d11cs.c, d3d11so.c,
 * d3d11ts.c, d3d11tex.c) share, written against mingw-w64's d3d11.h: no
 * C library (memset, memcpy here), a window with a device and a swap
 * chain, reading a texture back through a staging copy, and the message
 * loop that ends the program with the number of checks that failed (0:
 * all passed; 100+ a step that failed).
 *
 * A program defines TITLE (its window's title) and `static void
 * draw(void)`, which draws and checks a frame, then includes this. */
#define COBJMACROS
#include <windows.h>
#include <initguid.h>
#include <d3d11.h>

int _fltused;

void *memset(void *d, int c, size_t n) {
    unsigned char *p = d;
    while (n--) *p++ = (unsigned char)c;
    return d;
}

void *memcpy(void *d, const void *s, size_t n) {
    unsigned char *p = d;
    const unsigned char *q = s;
    while (n--) *p++ = *q++;
    return d;
}

static int failed;
static unsigned width, height;

static ID3D11Device *device;
static ID3D11DeviceContext *context;
static IDXGISwapChain *swap;
static ID3D11Texture2D *back;

static void check(HRESULT hr, int step) {
    if (FAILED(hr)) ExitProcess(step);
}

/* A texture's top level, read through a staging copy. */
static unsigned char *mapped;
static unsigned pitch;
static ID3D11Texture2D *staging;

static void read_back(ID3D11Texture2D *texture) {
    D3D11_TEXTURE2D_DESC d;
    ID3D11Texture2D_GetDesc(texture, &d);
    d.Usage = D3D11_USAGE_STAGING;
    d.BindFlags = 0;
    d.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    d.MiscFlags = 0;
    check(ID3D11Device_CreateTexture2D(device, &d, NULL, &staging), 190);
    ID3D11DeviceContext_CopyResource(context, (ID3D11Resource *)staging, (ID3D11Resource *)texture);
    D3D11_MAPPED_SUBRESOURCE m;
    check(ID3D11DeviceContext_Map(context, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &m), 191);
    mapped = m.pData;
    pitch = m.RowPitch;
}

static void done_reading(void) {
    ID3D11DeviceContext_Unmap(context, (ID3D11Resource *)staging, 0);
    ID3D11Texture2D_Release(staging);
}

/* A pixel of what read_back read (R8G8B8A8) as 0xRRGGBB. */
static unsigned pixel(int x, int y) {
    unsigned char *p = mapped + y * pitch + x * 4;
    return (p[0] << 16) | (p[1] << 8) | p[2];
}

static int close_to(unsigned a, unsigned b) {
    for (int shift = 0; shift < 24; shift += 8) {
        int d = (int)((a >> shift) & 0xFF) - (int)((b >> shift) & 0xFF);
        if (d < -3 || d > 3) return 0;
    }
    return 1;
}

static void expect(int x, int y, unsigned want) {
    if (!close_to(pixel(x, y), want)) failed++;
}

/* A buffer's bytes, through a staging copy (read into `out`). */
static inline void read_buffer(ID3D11Buffer *buffer, void *out, unsigned size) {
    D3D11_BUFFER_DESC d;
    memset(&d, 0, sizeof d);
    d.ByteWidth = size;
    d.Usage = D3D11_USAGE_STAGING;
    d.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    ID3D11Buffer *copy;
    check(ID3D11Device_CreateBuffer(device, &d, NULL, &copy), 192);
    D3D11_BOX box = {0, 0, 0, size, 1, 1};
    ID3D11DeviceContext_CopySubresourceRegion(context, (ID3D11Resource *)copy, 0, 0, 0, 0, (ID3D11Resource *)buffer, 0, &box);
    D3D11_MAPPED_SUBRESOURCE m;
    check(ID3D11DeviceContext_Map(context, (ID3D11Resource *)copy, 0, D3D11_MAP_READ, 0, &m), 193);
    memcpy(out, m.pData, size);
    ID3D11DeviceContext_Unmap(context, (ID3D11Resource *)copy, 0);
    ID3D11Buffer_Release(copy);
}

/* A buffer of `size` bytes, bound as `bind`, from `data` (or zeros). */
static ID3D11Buffer *buffer(const void *data, unsigned size, unsigned bind) {
    D3D11_BUFFER_DESC d;
    memset(&d, 0, sizeof d);
    d.ByteWidth = size;
    d.Usage = D3D11_USAGE_DEFAULT;
    d.BindFlags = bind;
    D3D11_SUBRESOURCE_DATA init = {data, 0, 0};
    ID3D11Buffer *b;
    check(ID3D11Device_CreateBuffer(device, &d, data ? &init : NULL, &b), 194);
    return b;
}

/* Pixels to clip space. */
static inline float clip_x(float x) { return x / (float)width * 2.0f - 1.0f; }
static inline float clip_y(float y) { return 1.0f - y / (float)height * 2.0f; }

static void draw(void);

static LRESULT WINAPI proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_DESTROY) {
        PostQuitMessage(failed);
        return 0;
    }
    return DefWindowProcA(h, m, w, l);
}

void start(void) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "D3D11TEST";
    RegisterClassA(&wc);
    HWND window = CreateWindowExA(0, "D3D11TEST", TITLE, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 80, 40, 360, 340, 0, 0, wc.hInstance, 0);

    DXGI_SWAP_CHAIN_DESC sd;
    memset(&sd, 0, sizeof sd);
    sd.BufferDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    sd.SampleDesc.Count = 1;
    sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    sd.BufferCount = 1;
    sd.OutputWindow = window;
    sd.Windowed = TRUE;
    sd.SwapEffect = DXGI_SWAP_EFFECT_DISCARD;
    D3D_FEATURE_LEVEL level;
    check(D3D11CreateDeviceAndSwapChain(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &sd, &swap, &device,
                                        &level, &context),
          101);
    if (level < D3D_FEATURE_LEVEL_11_0) ExitProcess(118);
    check(IDXGISwapChain_GetBuffer(swap, 0, &IID_ID3D11Texture2D, (void **)&back), 102);
    D3D11_TEXTURE2D_DESC bdesc;
    ID3D11Texture2D_GetDesc(back, &bdesc);
    width = bdesc.Width;
    height = bdesc.Height;
    if (width < 300 || height < 220) ExitProcess(117);
    draw();
    check(IDXGISwapChain_Present(swap, 0, 0), 116);

    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess((UINT)msg.wParam);
}
