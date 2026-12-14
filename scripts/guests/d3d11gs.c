/* D3D11GS.EXE (64-bit) and D3D11GS32.EXE (32-bit): Direct3D 11's
 * geometry stage and block-compressed, mipmapped textures on OTW's
 * software device, written against mingw-w64's d3d11.h.
 *
 * Points go in (a centre and a half size each); the geometry shader
 * (crates/otw-shader/src/dxbc/testdata/gs_quad.hlsl) makes each a quad with
 * texture coordinates 0..1, and the pixel shader (ps_mip.hlsl) samples a
 * 32x32 texture with an implicit level of detail. Each of the texture's
 * six levels has its own colour, so a quad's colour on screen tells
 * which level its size picked: quads of 32, 16, 8 and 4 pixels show
 * levels 0 to 3. One row of quads per format: BC1 (its levels filled by
 * UpdateSubresource), BC2, BC3, BC4, BC5 and BC7. The program checks the
 * frame through a staging copy, presents it, and when its window is
 * closed ends with the number of checks that failed (0: all passed;
 * 100+ a step that failed). */
#define COBJMACROS
#include <windows.h>
#include <initguid.h>
#include <d3d11.h>

#include "d3d11gs_shaders.h"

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

/* The levels' colours, 0xRRGGBB: red, green, blue, yellow, cyan, magenta. */
static const unsigned colours[6] = {0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0x00FFFF, 0xFF00FF};
/* One-channel formats (BC4, BC5's red): a value per level. */
static const unsigned char values[6] = {255, 200, 150, 100, 50, 25};

#define LEVELS 6
#define SIZE 32
static unsigned char levels[LEVELS][1024];

static unsigned short rgb565(unsigned c) {
    return (unsigned short)((((c >> 16) & 0xFF) >> 3) << 11 | (((c >> 8) & 0xFF) >> 2) << 5 | ((c & 0xFF) >> 3));
}

/* A BC1 block of one colour (both endpoints the colour, indices 0). */
static void bc1(unsigned char *b, unsigned c) {
    unsigned short v = rgb565(c);
    b[0] = b[2] = (unsigned char)v;
    b[1] = b[3] = (unsigned char)(v >> 8);
    b[4] = b[5] = b[6] = b[7] = 0;
}

/* One channel: the value as the first endpoint, 0 the second, indices 0. */
static void bc4(unsigned char *b, unsigned char v) {
    memset(b, 0, 8);
    b[0] = v;
}

/* Set `count` bits of a little-endian block at bit `at`. */
static void bits(unsigned char *b, int at, unsigned value, int count) {
    for (int i = 0; i < count; i++, at++) {
        if (value >> i & 1) b[at / 8] |= (unsigned char)(1 << (at % 8));
    }
}

static void block(DXGI_FORMAT format, unsigned char *b, int level) {
    unsigned c = colours[level];
    switch (format) {
    case DXGI_FORMAT_BC1_UNORM:
        bc1(b, c);
        break;
    case DXGI_FORMAT_BC2_UNORM:
        /* Explicit alpha, all 15 (opaque), then the colour. */
        memset(b, 0xFF, 8);
        bc1(b + 8, c);
        break;
    case DXGI_FORMAT_BC3_UNORM:
        /* Alpha endpoints 0 and 255, every index 1: opaque. */
        memset(b, 0, 8);
        b[1] = 255;
        for (int i = 0; i < 16; i++) bits(b + 2, 3 * i, 1, 3);
        bc1(b + 8, c);
        break;
    case DXGI_FORMAT_BC4_UNORM:
        bc4(b, values[level]);
        break;
    case DXGI_FORMAT_BC5_UNORM:
        bc4(b, values[level]);
        bc4(b + 8, (unsigned char)(255 - values[level]));
        break;
    default: {
        /* BC7 mode 6: 7-bit endpoints (both the colour, alpha 127) and
         * P-bits 1, so 255 stays 255 (and 0 reads as 1); indices 0. */
        unsigned channels[4] = {(c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF, 0xFF};
        memset(b, 0, 16);
        b[0] = 1 << 6;
        for (int i = 0; i < 4; i++) {
            bits(b, 7 + 14 * i, channels[i] >> 1, 7);
            bits(b, 14 + 14 * i, channels[i] >> 1, 7);
        }
        bits(b, 63, 1, 1);
        bits(b, 64, 1, 1);
    }
    }
}

static unsigned block_bytes(DXGI_FORMAT format) {
    return format == DXGI_FORMAT_BC1_UNORM || format == DXGI_FORMAT_BC4_UNORM ? 8 : 16;
}

/* What a level of `format` shows as 0xRRGGBB (the pixel shader returns
 * rgb times alpha). */
static unsigned expected(DXGI_FORMAT format, int level) {
    unsigned v = values[level];
    switch (format) {
    case DXGI_FORMAT_BC4_UNORM:
        return v << 16;
    case DXGI_FORMAT_BC5_UNORM:
        return v << 16 | (255 - v) << 8;
    case DXGI_FORMAT_BC7_UNORM: {
        unsigned c = colours[level], out = 0;
        for (int shift = 0; shift < 24; shift += 8) out |= (((c >> shift) & 0xFF) | 1) << shift;
        return out;
    }
    default:
        return colours[level];
    }
}

/* A SIZE x SIZE texture of `format`, its levels coloured; BC1's filled by
 * UpdateSubresource, the others' given at creation. */
static ID3D11ShaderResourceView *texture(DXGI_FORMAT format) {
    unsigned size = block_bytes(format);
    D3D11_SUBRESOURCE_DATA init[LEVELS];
    for (int level = 0; level < LEVELS; level++) {
        unsigned side = SIZE >> level, across = (side + 3) / 4;
        for (unsigned i = 0; i < across * across; i++) block(format, levels[level] + i * size, level);
        init[level].pSysMem = levels[level];
        init[level].SysMemPitch = across * size;
        init[level].SysMemSlicePitch = 0;
    }
    int update = format == DXGI_FORMAT_BC1_UNORM;
    D3D11_TEXTURE2D_DESC td;
    memset(&td, 0, sizeof td);
    td.Width = td.Height = SIZE;
    td.MipLevels = LEVELS;
    td.ArraySize = 1;
    td.Format = format;
    td.SampleDesc.Count = 1;
    td.Usage = update ? D3D11_USAGE_DEFAULT : D3D11_USAGE_IMMUTABLE;
    td.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    ID3D11Texture2D *t;
    check(ID3D11Device_CreateTexture2D(device, &td, update ? NULL : init, &t), 110);
    if (update) {
        for (int level = 0; level < LEVELS; level++)
            ID3D11DeviceContext_UpdateSubresource(context, (ID3D11Resource *)t, level, NULL, levels[level], init[level].SysMemPitch, 0);
    }
    ID3D11ShaderResourceView *view;
    check(ID3D11Device_CreateShaderResourceView(device, (ID3D11Resource *)t, NULL, &view), 111);
    return view;
}

static const DXGI_FORMAT formats[6] = {DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_BC2_UNORM, DXGI_FORMAT_BC3_UNORM,
                                       DXGI_FORMAT_BC4_UNORM, DXGI_FORMAT_BC5_UNORM, DXGI_FORMAT_BC7_UNORM};
/* Each row's quads: left edge and side in pixels (side 32 >> k shows
 * level k). */
static const int lefts[4] = {8, 48, 72, 88};
static const int sides[4] = {32, 16, 8, 4};
static int top(int row) { return 8 + row * 40; }

typedef struct {
    float center[2];
    float half[2];
} Point;

static Point points[24];

static unsigned char *mapped;
static unsigned pitch;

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

static void draw(void) {
    ID3D11RenderTargetView *rtv;
    check(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)back, NULL, &rtv), 103);

    ID3D11VertexShader *vs;
    ID3D11GeometryShader *gs;
    ID3D11PixelShader *ps;
    check(ID3D11Device_CreateVertexShader(device, vs_dxbc, sizeof vs_dxbc, NULL, &vs), 104);
    check(ID3D11Device_CreateGeometryShader(device, gs_dxbc, sizeof gs_dxbc, NULL, &gs), 105);
    check(ID3D11Device_CreatePixelShader(device, ps_dxbc, sizeof ps_dxbc, NULL, &ps), 106);
    D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"SIZE", 0, DXGI_FORMAT_R32G32_FLOAT, 0, D3D11_APPEND_ALIGNED_ELEMENT, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    ID3D11InputLayout *il;
    check(ID3D11Device_CreateInputLayout(device, layout, 2, vs_dxbc, sizeof vs_dxbc, &il), 107);

    /* The points, in pixels to clip space. */
    for (int row = 0; row < 6; row++) {
        for (int k = 0; k < 4; k++) {
            Point *p = &points[row * 4 + k];
            float side = (float)sides[k];
            p->center[0] = ((float)lefts[k] + side * 0.5f) / (float)width * 2.0f - 1.0f;
            p->center[1] = 1.0f - ((float)top(row) + side * 0.5f) / (float)height * 2.0f;
            p->half[0] = side / (float)width;
            p->half[1] = side / (float)height;
        }
    }
    D3D11_BUFFER_DESC bd;
    memset(&bd, 0, sizeof bd);
    bd.ByteWidth = sizeof points;
    bd.Usage = D3D11_USAGE_IMMUTABLE;
    bd.BindFlags = D3D11_BIND_VERTEX_BUFFER;
    D3D11_SUBRESOURCE_DATA vinit = {points, 0, 0};
    ID3D11Buffer *vb;
    check(ID3D11Device_CreateBuffer(device, &bd, &vinit, &vb), 108);

    ID3D11ShaderResourceView *views[6];
    for (int row = 0; row < 6; row++) views[row] = texture(formats[row]);

    D3D11_SAMPLER_DESC sd;
    memset(&sd, 0, sizeof sd);
    sd.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT;
    sd.AddressU = sd.AddressV = sd.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
    sd.MaxLOD = D3D11_FLOAT32_MAX;
    ID3D11SamplerState *sampler;
    check(ID3D11Device_CreateSamplerState(device, &sd, &sampler), 112);

    D3D11_RASTERIZER_DESC rd;
    memset(&rd, 0, sizeof rd);
    rd.FillMode = D3D11_FILL_SOLID;
    rd.CullMode = D3D11_CULL_NONE;
    rd.DepthClipEnable = TRUE;
    ID3D11RasterizerState *rs;
    check(ID3D11Device_CreateRasterizerState(device, &rd, &rs), 113);

    float clear[4] = {0.125f, 0.125f, 0.125f, 1.0f};
    ID3D11DeviceContext_ClearRenderTargetView(context, rtv, clear);

    UINT stride = sizeof(Point), zero = 0;
    D3D11_VIEWPORT vp = {0.0f, 0.0f, (float)width, (float)height, 0.0f, 1.0f};
    ID3D11DeviceContext_IASetInputLayout(context, il);
    ID3D11DeviceContext_IASetVertexBuffers(context, 0, 1, &vb, &stride, &zero);
    ID3D11DeviceContext_IASetPrimitiveTopology(context, D3D11_PRIMITIVE_TOPOLOGY_POINTLIST);
    ID3D11DeviceContext_VSSetShader(context, vs, NULL, 0);
    ID3D11DeviceContext_GSSetShader(context, gs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(context, ps, NULL, 0);
    ID3D11DeviceContext_PSSetSamplers(context, 0, 1, &sampler);
    ID3D11DeviceContext_RSSetState(context, rs);
    ID3D11DeviceContext_RSSetViewports(context, 1, &vp);
    ID3D11DeviceContext_OMSetRenderTargets(context, 1, &rtv, NULL);
    for (int row = 0; row < 6; row++) {
        ID3D11DeviceContext_PSSetShaderResources(context, 0, 1, &views[row]);
        ID3D11DeviceContext_Draw(context, 4, row * 4);
    }
    /* What was set comes back. */
    ID3D11GeometryShader *bound = NULL;
    ID3D11DeviceContext_GSGetShader(context, &bound, NULL, NULL);
    if (bound != gs) failed++;

    /* Check the frame through a staging copy. */
    D3D11_TEXTURE2D_DESC sdesc;
    ID3D11Texture2D_GetDesc(back, &sdesc);
    sdesc.Usage = D3D11_USAGE_STAGING;
    sdesc.BindFlags = 0;
    sdesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    ID3D11Texture2D *staging;
    check(ID3D11Device_CreateTexture2D(device, &sdesc, NULL, &staging), 114);
    ID3D11DeviceContext_CopyResource(context, (ID3D11Resource *)staging, (ID3D11Resource *)back);
    D3D11_MAPPED_SUBRESOURCE m;
    check(ID3D11DeviceContext_Map(context, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &m), 115);
    mapped = m.pData;
    pitch = m.RowPitch;
    failed = 0;
    if (pixel(2, 2) != 0x202020) failed++; /* the clear colour */
    for (int row = 0; row < 6; row++) {
        for (int k = 0; k < 4; k++) {
            /* The quad's middle, and its corners: one level all over. */
            int x = lefts[k], y = top(row), s = sides[k];
            unsigned want = expected(formats[row], k);
            if (!close_to(pixel(x + s / 2, y + s / 2), want)) failed++;
            if (!close_to(pixel(x, y), want) || !close_to(pixel(x + s - 1, y + s - 1), want)) failed++;
        }
    }
    ID3D11DeviceContext_Unmap(context, (ID3D11Resource *)staging, 0);

    check(IDXGISwapChain_Present(swap, 0, 0), 116);
}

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
    wc.lpszClassName = "D3D11GS";
    RegisterClassA(&wc);
    HWND window = CreateWindowExA(0, "D3D11GS", "Direct3D 11 geometry shader test", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 80, 40, 360,
                                  340, 0, 0, wc.hInstance, 0);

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
    check(IDXGISwapChain_GetBuffer(swap, 0, &IID_ID3D11Texture2D, (void **)&back), 102);
    D3D11_TEXTURE2D_DESC bdesc;
    ID3D11Texture2D_GetDesc(back, &bdesc);
    width = bdesc.Width;
    height = bdesc.Height;
    if (width < 120 || height < 260) ExitProcess(117);
    draw();

    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess((UINT)msg.wParam);
}
