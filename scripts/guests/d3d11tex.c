/* D3D11TEX.EXE (64-bit) and D3D11TEX32.EXE (32-bit): BC6H textures and
 * anisotropic filtering on OTW's software device (#149).
 *
 * Points become textured quads (vs_point, gs_quad.hlsl, as D3D11GS
 * draws them); the pixel shader (ps_hdr.hlsl) scales what it samples by
 * a constant, so values past 1 and below 0 fit the target:
 *
 * - a BC6H_UF16 texture of four blocks, each one colour of 2.0 (mode 11,
 *   10-bit endpoints), drawn at half: red, green, blue, white;
 * - a BC6H_SF16 block of -2.0 red and -1.0 blue, drawn at minus half:
 *   red and half blue;
 * - a 32x32 texture whose six levels each have a colour, on quads 64
 *   pixels wide and 4 tall: 8 texels down a pixel and half a texel
 *   across. A point-filtered sampler takes level 3 (yellow); an
 *   anisotropic one (MaxAnisotropy 16) takes 16 taps down at level 0
 *   (red).
 *
 * The program checks the frame through a staging copy. */
#define TITLE "Direct3D 11 BC6H and anisotropic filtering test"
#include "d3d11common.h"
#include "d3d11tex_shaders.h"

typedef struct {
    float center[2];
    float half[2];
} Point;

/* Set `count` bits of a little-endian block at bit `at`. */
static void bits(unsigned char *b, int at, unsigned value, int count) {
    for (int i = 0; i < count; i++, at++) {
        if (value >> i & 1) b[at / 8] |= (unsigned char)(1 << (at % 8));
    }
}

/* A BC6H block of mode 11 (10-bit endpoints, one region): both endpoints
 * the colour (10-bit values, two's complement when signed), indices 0. */
static void bc6h(unsigned char *b, const unsigned rgb[3]) {
    memset(b, 0, 16);
    bits(b, 0, 3, 5);
    for (int c = 0; c < 3; c++) {
        bits(b, 5 + 10 * c, rgb[c] & 0x3FF, 10);
        bits(b, 35 + 10 * c, rgb[c] & 0x3FF, 10);
    }
}

static ID3D11ShaderResourceView *view_of(ID3D11Texture2D *t) {
    ID3D11ShaderResourceView *v;
    check(ID3D11Device_CreateShaderResourceView(device, (ID3D11Resource *)t, NULL, &v), 120);
    return v;
}

static ID3D11Texture2D *texture(DXGI_FORMAT format, unsigned side, unsigned levels, D3D11_SUBRESOURCE_DATA *init) {
    D3D11_TEXTURE2D_DESC td;
    memset(&td, 0, sizeof td);
    td.Width = td.Height = side;
    td.MipLevels = levels;
    td.ArraySize = 1;
    td.Format = format;
    td.SampleDesc.Count = 1;
    td.Usage = D3D11_USAGE_IMMUTABLE;
    td.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    ID3D11Texture2D *t;
    check(ID3D11Device_CreateTexture2D(device, &td, init, &t), 121);
    return t;
}

/* 528 unquantizes to the half 0x3FFF (1.999); 247 signed to 0x3BF1
 * (0.993), 264 to 0x400F (2.015). */
#define TWO 528u
static unsigned char hdr[4][16], signed_block[16];
static unsigned levels[6][32 * 32];
static const unsigned level_colours[6] = {0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0x00FFFF, 0xFF00FF};

static ID3D11SamplerState *sampler(D3D11_FILTER filter, unsigned anisotropy) {
    D3D11_SAMPLER_DESC sd;
    memset(&sd, 0, sizeof sd);
    sd.Filter = filter;
    sd.AddressU = sd.AddressV = sd.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
    sd.MaxAnisotropy = anisotropy;
    sd.MaxLOD = D3D11_FLOAT32_MAX;
    ID3D11SamplerState *s;
    check(ID3D11Device_CreateSamplerState(device, &sd, &s), 122);
    return s;
}

/* A quad's point: left, top, width and height in pixels. */
static Point quad(float left, float top, float w, float h) {
    Point p = {{clip_x(left + w / 2), clip_y(top + h / 2)}, {w / (float)width, h / (float)height}};
    return p;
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
        {"SIZE", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 8, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    ID3D11InputLayout *il;
    check(ID3D11Device_CreateInputLayout(device, layout, 2, vs_dxbc, sizeof vs_dxbc, &il), 107);

    /* BC6H_UF16: an 8x8 texture, blocks red, green / blue, white. */
    static const unsigned hdr_colours[4][3] = {{TWO, 0, 0}, {0, TWO, 0}, {0, 0, TWO}, {TWO, TWO, TWO}};
    for (int i = 0; i < 4; i++) bc6h(hdr[i], hdr_colours[i]);
    D3D11_SUBRESOURCE_DATA init = {hdr, 32, 0};
    ID3D11ShaderResourceView *unsigned_view = view_of(texture(DXGI_FORMAT_BC6H_UF16, 8, 1, &init));
    /* BC6H_SF16: one block, red -264 (-2.015), blue -247 (-0.993). */
    static const unsigned negative[3] = {(unsigned)-264, 0, (unsigned)-247};
    bc6h(signed_block, negative);
    D3D11_SUBRESOURCE_DATA signed_init = {signed_block, 16, 0};
    ID3D11ShaderResourceView *signed_view = view_of(texture(DXGI_FORMAT_BC6H_SF16, 4, 1, &signed_init));
    /* 32x32, six levels in six colours. */
    D3D11_SUBRESOURCE_DATA mips[6];
    for (int level = 0; level < 6; level++) {
        unsigned side = 32 >> level, c = level_colours[level];
        for (unsigned i = 0; i < side * side; i++) levels[level][i] = 0xFF000000 | (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16);
        mips[level].pSysMem = levels[level];
        mips[level].SysMemPitch = side * 4;
        mips[level].SysMemSlicePitch = 0;
    }
    ID3D11ShaderResourceView *mip_view = view_of(texture(DXGI_FORMAT_R8G8B8A8_UNORM, 32, 6, mips));

    Point points[4] = {quad(20, 20, 64, 64), quad(110, 20, 32, 32), quad(20, 110, 64, 4), quad(20, 130, 64, 4)};
    ID3D11Buffer *vb = buffer(points, sizeof points, D3D11_BIND_VERTEX_BUFFER);
    float scale[4] = {0.5f, 0, 0, 0};
    ID3D11Buffer *constants = buffer(scale, sizeof scale, D3D11_BIND_CONSTANT_BUFFER);
    ID3D11SamplerState *point = sampler(D3D11_FILTER_MIN_MAG_MIP_POINT, 1);
    ID3D11SamplerState *anisotropic = sampler(D3D11_FILTER_ANISOTROPIC, 16);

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
    ID3D11DeviceContext_PSSetConstantBuffers(context, 0, 1, &constants);
    ID3D11DeviceContext_PSSetSamplers(context, 0, 1, &point);
    ID3D11DeviceContext_RSSetViewports(context, 1, &vp);
    ID3D11DeviceContext_OMSetRenderTargets(context, 1, &rtv, NULL);

    ID3D11DeviceContext_PSSetShaderResources(context, 0, 1, &unsigned_view);
    ID3D11DeviceContext_Draw(context, 1, 0);
    scale[0] = -0.5f;
    ID3D11DeviceContext_UpdateSubresource(context, (ID3D11Resource *)constants, 0, NULL, scale, 0, 0);
    ID3D11DeviceContext_PSSetShaderResources(context, 0, 1, &signed_view);
    ID3D11DeviceContext_Draw(context, 1, 1);
    scale[0] = 1.0f;
    ID3D11DeviceContext_UpdateSubresource(context, (ID3D11Resource *)constants, 0, NULL, scale, 0, 0);
    ID3D11DeviceContext_PSSetShaderResources(context, 0, 1, &mip_view);
    ID3D11DeviceContext_Draw(context, 1, 2);
    ID3D11DeviceContext_PSSetSamplers(context, 0, 1, &anisotropic);
    ID3D11DeviceContext_Draw(context, 1, 3);

    read_back(back);
    expect(2, 2, 0x202020);
    /* BC6H_UF16 at half: 1.999 / 2 is 255. */
    expect(36, 36, 0xFF0000);
    expect(68, 36, 0x00FF00);
    expect(36, 68, 0x0000FF);
    expect(68, 68, 0xFFFFFF);
    /* BC6H_SF16 at minus half: 1.007 (255), 0, 0.496 (127). */
    expect(126, 36, 0xFF007F);
    /* Point filtering: level 3; anisotropic: level 0. */
    expect(52, 111, 0xFFFF00);
    expect(52, 131, 0xFF0000);
    done_reading();
}
