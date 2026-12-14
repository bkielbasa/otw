/* D3D11TRI.EXE: a small Direct3D 11 program (64-bit) for OTW's software
 * device, written against the real d3d11.h (mingw-w64's headers). It
 * creates a device and a swap chain for its window, and draws one frame:
 * a dark blue clear, a smooth shaded triangle (Draw), a quad textured
 * with a 2x2 texture (DrawIndexed, point sampling), and two quads
 * depth-tested against each other (a depth-stencil buffer). The vertex
 * shader takes an offset from a dynamic constant buffer (Map). It checks
 * the back buffer through a staging copy (CopyResource, Map for reading),
 * presents it, and when its window is closed ends with the number of
 * checks that failed (0: all passed; 100+ a step that failed). It lets
 * go of what it bound before drawing, as programs do (the context holds
 * its own references, and VSGetShader hands the shader back), and draws
 * the far quad again with a depth bias, clamped and then not. The
 * shaders (crates/otw-shader/src/dxbc/testdata/tri_*.hlsl) come compiled as
 * DXBC in d3d11tri_shaders.h. */
#define COBJMACROS
#include <windows.h>
#include <initguid.h>
#include <d3d11.h>

#include "d3d11tri_shaders.h"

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

typedef struct {
    float pos[3];
    float color[4];
    float uv[2];
} Vertex;

#define V(x, y, z, r, g, b, u, v) {{x, y, z}, {r, g, b, 1.0f}, {u, v}}

static const Vertex vertices[] = {
    /* 0: the triangle */
    V(-0.5f, -0.9f, 0.5f, 1, 0, 0, 0, 0),
    V(0.0f, 0.4f, 0.5f, 0, 0, 1, 0, 0),
    V(0.5f, -0.9f, 0.5f, 0, 1, 0, 0, 0),
    /* 3: the textured quad (top left) */
    V(-0.95f, 0.95f, 0.5f, 1, 1, 1, 0, 0),
    V(-0.55f, 0.95f, 0.5f, 1, 1, 1, 1, 0),
    V(-0.55f, 0.55f, 0.5f, 1, 1, 1, 1, 1),
    V(-0.95f, 0.55f, 0.5f, 1, 1, 1, 0, 1),
    /* 7: magenta, near */
    V(0.6f, -0.6f, 0.2f, 1, 0, 1, 0, 0),
    V(0.95f, -0.6f, 0.2f, 1, 0, 1, 0, 0),
    V(0.95f, -0.95f, 0.2f, 1, 0, 1, 0, 0),
    V(0.6f, -0.95f, 0.2f, 1, 0, 1, 0, 0),
    /* 11: green, farther, drawn after */
    V(0.5f, -0.5f, 0.6f, 0, 1, 0, 0, 0),
    V(0.9f, -0.5f, 0.6f, 0, 1, 0, 0, 0),
    V(0.9f, -0.9f, 0.6f, 0, 1, 0, 0, 0),
    V(0.5f, -0.9f, 0.6f, 0, 1, 0, 0, 0),
};

static const unsigned short quad[] = {0, 1, 2, 0, 2, 3};

static HWND window;
static int failed;
static unsigned width, height;

static ID3D11Device *device;
static ID3D11DeviceContext *context;
static IDXGISwapChain *swap;
static ID3D11Texture2D *back;

static void check(HRESULT hr, int step) {
    if (FAILED(hr)) ExitProcess(step);
}

static int px(float x) { return (int)((x + 1.0f) * 0.5f * width); }
static int py(float y) { return (int)((1.0f - y) * 0.5f * height); }

/* The back buffer's pixel at (x, y) in [-1, 1], as 0xRRGGBB. */
static unsigned char *mapped;
static unsigned pitch;
static unsigned pixel(float x, float y) {
    unsigned char *p = mapped + py(y) * pitch + px(x) * 4;
    return (p[0] << 16) | (p[1] << 8) | p[2];
}

static void expect(float x, float y, unsigned want) {
    if (pixel(x, y) != want) failed++;
}

static ID3D11ShaderResourceView *texture(unsigned w, unsigned h, const unsigned *texels) {
    D3D11_TEXTURE2D_DESC td;
    memset(&td, 0, sizeof td);
    td.Width = w;
    td.Height = h;
    td.MipLevels = 1;
    td.ArraySize = 1;
    td.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    td.SampleDesc.Count = 1;
    td.Usage = D3D11_USAGE_IMMUTABLE;
    td.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    D3D11_SUBRESOURCE_DATA init = {texels, w * 4, 0};
    ID3D11Texture2D *t;
    check(ID3D11Device_CreateTexture2D(device, &td, &init, &t), 110);
    ID3D11ShaderResourceView *view;
    check(ID3D11Device_CreateShaderResourceView(device, (ID3D11Resource *)t, NULL, &view), 111);
    return view;
}

static void draw(void) {
    ID3D11RenderTargetView *rtv;
    check(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)back, NULL, &rtv), 103);

    D3D11_TEXTURE2D_DESC dd;
    memset(&dd, 0, sizeof dd);
    dd.Width = width;
    dd.Height = height;
    dd.MipLevels = 1;
    dd.ArraySize = 1;
    dd.Format = DXGI_FORMAT_D24_UNORM_S8_UINT;
    dd.SampleDesc.Count = 1;
    dd.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    ID3D11Texture2D *depth;
    ID3D11DepthStencilView *dsv;
    check(ID3D11Device_CreateTexture2D(device, &dd, NULL, &depth), 104);
    check(ID3D11Device_CreateDepthStencilView(device, (ID3D11Resource *)depth, NULL, &dsv), 105);

    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    check(ID3D11Device_CreateVertexShader(device, vs_dxbc, sizeof vs_dxbc, NULL, &vs), 106);
    check(ID3D11Device_CreatePixelShader(device, ps_dxbc, sizeof ps_dxbc, NULL, &ps), 107);
    D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, D3D11_APPEND_ALIGNED_ELEMENT, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, D3D11_APPEND_ALIGNED_ELEMENT, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    ID3D11InputLayout *il;
    check(ID3D11Device_CreateInputLayout(device, layout, 3, vs_dxbc, sizeof vs_dxbc, &il), 108);

    D3D11_BUFFER_DESC bd;
    memset(&bd, 0, sizeof bd);
    bd.ByteWidth = sizeof vertices;
    bd.Usage = D3D11_USAGE_IMMUTABLE;
    bd.BindFlags = D3D11_BIND_VERTEX_BUFFER;
    D3D11_SUBRESOURCE_DATA vinit = {vertices, 0, 0};
    ID3D11Buffer *vb, *ib, *cb;
    check(ID3D11Device_CreateBuffer(device, &bd, &vinit, &vb), 109);
    bd.ByteWidth = sizeof quad;
    bd.BindFlags = D3D11_BIND_INDEX_BUFFER;
    D3D11_SUBRESOURCE_DATA iinit = {quad, 0, 0};
    check(ID3D11Device_CreateBuffer(device, &bd, &iinit, &ib), 112);
    bd.ByteWidth = 16;
    bd.Usage = D3D11_USAGE_DYNAMIC;
    bd.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
    bd.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;
    check(ID3D11Device_CreateBuffer(device, &bd, NULL, &cb), 113);
    D3D11_MAPPED_SUBRESOURCE m;
    check(ID3D11DeviceContext_Map(context, (ID3D11Resource *)cb, 0, D3D11_MAP_WRITE_DISCARD, 0, &m), 114);
    float *offset = m.pData;
    offset[0] = offset[1] = offset[2] = offset[3] = 0.0f;
    ID3D11DeviceContext_Unmap(context, (ID3D11Resource *)cb, 0);

    static const unsigned white[1] = {0xFFFFFFFF};
    /* RGBA bytes in memory: red, green / blue, white. */
    static const unsigned checker[4] = {0xFF0000FF, 0xFF00FF00, 0xFFFF0000, 0xFFFFFFFF};
    ID3D11ShaderResourceView *plain = texture(1, 1, white);
    ID3D11ShaderResourceView *checks = texture(2, 2, checker);

    D3D11_SAMPLER_DESC sd;
    memset(&sd, 0, sizeof sd);
    sd.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT;
    sd.AddressU = sd.AddressV = sd.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
    sd.MaxLOD = D3D11_FLOAT32_MAX;
    ID3D11SamplerState *sampler;
    check(ID3D11Device_CreateSamplerState(device, &sd, &sampler), 115);

    D3D11_RASTERIZER_DESC rd;
    memset(&rd, 0, sizeof rd);
    rd.FillMode = D3D11_FILL_SOLID;
    rd.CullMode = D3D11_CULL_BACK;
    rd.DepthClipEnable = TRUE;
    ID3D11RasterizerState *rs;
    check(ID3D11Device_CreateRasterizerState(device, &rd, &rs), 116);

    D3D11_DEPTH_STENCIL_DESC ds;
    memset(&ds, 0, sizeof ds);
    ds.DepthEnable = TRUE;
    ds.DepthWriteMask = D3D11_DEPTH_WRITE_MASK_ALL;
    ds.DepthFunc = D3D11_COMPARISON_LESS;
    ID3D11DepthStencilState *dss;
    check(ID3D11Device_CreateDepthStencilState(device, &ds, &dss), 117);

    float clear[4] = {0.0f, 0.0f, 0.5f, 1.0f};
    ID3D11DeviceContext_ClearRenderTargetView(context, rtv, clear);
    ID3D11DeviceContext_ClearDepthStencilView(context, dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 1.0f, 0);

    UINT stride = sizeof(Vertex), zero = 0;
    D3D11_VIEWPORT vp = {0.0f, 0.0f, (float)width, (float)height, 0.0f, 1.0f};
    ID3D11DeviceContext_IASetInputLayout(context, il);
    ID3D11DeviceContext_IASetVertexBuffers(context, 0, 1, &vb, &stride, &zero);
    ID3D11DeviceContext_IASetIndexBuffer(context, ib, DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(context, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(context, vs, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(context, 0, 1, &cb);
    ID3D11DeviceContext_PSSetShader(context, ps, NULL, 0);
    ID3D11DeviceContext_PSSetSamplers(context, 0, 1, &sampler);
    ID3D11DeviceContext_RSSetState(context, rs);
    ID3D11DeviceContext_RSSetViewports(context, 1, &vp);
    ID3D11DeviceContext_OMSetDepthStencilState(context, dss, 0);
    ID3D11DeviceContext_OMSetRenderTargets(context, 1, &rtv, dsv);

    /* Bound, the program's own references go: the context keeps them. */
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    ID3D11InputLayout_Release(il);
    ID3D11Buffer_Release(vb);
    ID3D11Buffer_Release(ib);
    ID3D11Buffer_Release(cb);
    ID3D11SamplerState_Release(sampler);
    ID3D11RasterizerState_Release(rs);
    ID3D11DepthStencilState_Release(dss);
    ID3D11DepthStencilView_Release(dsv);
    ID3D11Texture2D_Release(depth);
    ID3D11VertexShader *bound = NULL;
    ID3D11DeviceContext_VSGetShader(context, &bound, NULL, NULL);
    int stale = bound != vs;
    if (bound) ID3D11VertexShader_Release(bound);

    ID3D11DeviceContext_PSSetShaderResources(context, 0, 1, &plain);
    ID3D11DeviceContext_Draw(context, 3, 0);
    ID3D11DeviceContext_PSSetShaderResources(context, 0, 1, &checks);
    ID3D11DeviceContext_DrawIndexed(context, 6, 0, 3);
    ID3D11DeviceContext_PSSetShaderResources(context, 0, 1, &plain);
    ID3D11DeviceContext_DrawIndexed(context, 6, 0, 7);
    ID3D11DeviceContext_DrawIndexed(context, 6, 0, 11);

    /* The green quad (0.6) again, 0.5 nearer by its DepthBias (2^23 steps
     * of the 24-bit depth buffer): clamped to 0.3 by DepthBiasClamp it
     * stays behind magenta (0.2); unclamped, in a scissor rectangle
     * around (0.8, -0.8), it comes in front. */
    rd.DepthBias = -8388608;
    rd.DepthBiasClamp = -0.3f;
    check(ID3D11Device_CreateRasterizerState(device, &rd, &rs), 121);
    ID3D11DeviceContext_RSSetState(context, rs);
    ID3D11RasterizerState_Release(rs);
    ID3D11DeviceContext_DrawIndexed(context, 6, 0, 11);
    rd.DepthBiasClamp = 0.0f;
    rd.ScissorEnable = TRUE;
    check(ID3D11Device_CreateRasterizerState(device, &rd, &rs), 122);
    ID3D11DeviceContext_RSSetState(context, rs);
    ID3D11RasterizerState_Release(rs);
    D3D11_RECT front = {px(0.77f), py(-0.77f), px(0.83f), py(-0.83f)};
    ID3D11DeviceContext_RSSetScissorRects(context, 1, &front);
    ID3D11DeviceContext_DrawIndexed(context, 6, 0, 11);

    /* Check the frame through a staging copy. */
    D3D11_TEXTURE2D_DESC sdesc;
    ID3D11Texture2D_GetDesc(back, &sdesc);
    sdesc.Usage = D3D11_USAGE_STAGING;
    sdesc.BindFlags = 0;
    sdesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    ID3D11Texture2D *staging;
    check(ID3D11Device_CreateTexture2D(device, &sdesc, NULL, &staging), 118);
    ID3D11DeviceContext_CopyResource(context, (ID3D11Resource *)staging, (ID3D11Resource *)back);
    check(ID3D11DeviceContext_Map(context, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &m), 119);
    mapped = m.pData;
    pitch = m.RowPitch;
    failed = stale;
    expect(-0.98f, 0.0f, 0x000080);  /* the clear colour */
    expect(-0.85f, 0.85f, 0xFF0000); /* the texture's four texels */
    expect(-0.65f, 0.85f, 0x00FF00);
    expect(-0.85f, 0.65f, 0x0000FF);
    expect(-0.65f, 0.65f, 0xFFFFFF);
    expect(0.7f, -0.7f, 0xFF00FF);   /* nearer magenta in front of green */
    expect(0.55f, -0.55f, 0x00FF00); /* green where magenta isn't */
    expect(0.8f, -0.8f, 0x00FF00);   /* green biased in front */
    unsigned mid = pixel(0.0f, -0.5f);
    if (!((mid >> 16) & 0xFF) || !((mid >> 8) & 0xFF) || !(mid & 0xFF)) failed++;
    ID3D11DeviceContext_Unmap(context, (ID3D11Resource *)staging, 0);

    check(IDXGISwapChain_Present(swap, 0, 0), 120);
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
    wc.lpszClassName = "D3D11TRI";
    RegisterClassA(&wc);
    window = CreateWindowExA(0, "D3D11TRI", "Direct3D 11 test", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 60, 320, 280, 0, 0,
                             wc.hInstance, 0);

    DXGI_SWAP_CHAIN_DESC sd;
    memset(&sd, 0, sizeof sd);
    sd.BufferDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    sd.SampleDesc.Count = 1;
    sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    sd.BufferCount = 1;
    sd.OutputWindow = window;
    sd.Windowed = TRUE;
    sd.SwapEffect = DXGI_SWAP_EFFECT_DISCARD;
    D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0};
    D3D_FEATURE_LEVEL level;
    check(D3D11CreateDeviceAndSwapChain(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, levels, 2, D3D11_SDK_VERSION, &sd, &swap,
                                        &device, &level, &context),
          101);
    check(IDXGISwapChain_GetBuffer(swap, 0, &IID_ID3D11Texture2D, (void **)&back), 102);
    D3D11_TEXTURE2D_DESC bdesc;
    ID3D11Texture2D_GetDesc(back, &bdesc);
    width = bdesc.Width;
    height = bdesc.Height;
    draw();

    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess((UINT)msg.wParam);
}
