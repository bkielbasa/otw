/* D3D11CS.EXE (64-bit) and D3D11CS32.EXE (32-bit): Direct3D 11's compute
 * stage on OTW's software device (#149).
 *
 * A compute shader (crates/otw-shader/src/dxbc/testdata/cs_image.hlsl) runs in
 * groups of 8x8 threads over a texture the size of the window: each
 * group's first row puts values in group-shared memory, all of them wait
 * at a barrier, then each thread paints its pixel (red from the shared
 * values, mirrored; green a checkerboard of the groups; blue 0.5) through
 * an unordered access view, and counts itself with atomics into a
 * structured buffer cleared to 5 first (ClearUnorderedAccessViewUint).
 * The texture is copied to the back buffer and both are checked. */
#define TITLE "Direct3D 11 compute shader test"
#include "d3d11common.h"
#include "d3d11cs_shaders.h"

/* The colour of pixel (x, y): see cs_image.hlsl. */
static unsigned colour(unsigned x, unsigned y) {
    unsigned red = (7 - x % 8) * 32, green = ((x / 8 + y / 8) & 1) ? 255 : 0;
    return red << 16 | green << 8 | 128;
}

static void draw(void) {
    ID3D11ComputeShader *cs;
    check(ID3D11Device_CreateComputeShader(device, cs_dxbc, sizeof cs_dxbc, NULL, &cs), 104);

    D3D11_TEXTURE2D_DESC td;
    memset(&td, 0, sizeof td);
    td.Width = width;
    td.Height = height;
    td.MipLevels = 1;
    td.ArraySize = 1;
    td.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    td.SampleDesc.Count = 1;
    td.Usage = D3D11_USAGE_DEFAULT;
    td.BindFlags = D3D11_BIND_UNORDERED_ACCESS | D3D11_BIND_SHADER_RESOURCE;
    ID3D11Texture2D *image;
    check(ID3D11Device_CreateTexture2D(device, &td, NULL, &image), 105);
    ID3D11UnorderedAccessView *views[2];
    check(ID3D11Device_CreateUnorderedAccessView(device, (ID3D11Resource *)image, NULL, &views[0]), 106);

    /* Two counts, structured (stride 4), viewed whole. */
    D3D11_BUFFER_DESC bd;
    memset(&bd, 0, sizeof bd);
    bd.ByteWidth = 8;
    bd.Usage = D3D11_USAGE_DEFAULT;
    bd.BindFlags = D3D11_BIND_UNORDERED_ACCESS;
    bd.MiscFlags = D3D11_RESOURCE_MISC_BUFFER_STRUCTURED;
    bd.StructureByteStride = 4;
    ID3D11Buffer *counts;
    check(ID3D11Device_CreateBuffer(device, &bd, NULL, &counts), 107);
    check(ID3D11Device_CreateUnorderedAccessView(device, (ID3D11Resource *)counts, NULL, &views[1]), 108);
    UINT five[4] = {5, 5, 5, 5};
    ID3D11DeviceContext_ClearUnorderedAccessViewUint(context, views[1], five);

    unsigned size[4] = {width, height, 0, 0};
    ID3D11Buffer *constants = buffer(size, sizeof size, D3D11_BIND_CONSTANT_BUFFER);

    ID3D11DeviceContext_CSSetShader(context, cs, NULL, 0);
    ID3D11DeviceContext_CSSetConstantBuffers(context, 0, 1, &constants);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(context, 0, 2, views, NULL);
    unsigned gx = (width + 7) / 8, gy = (height + 7) / 8;
    ID3D11DeviceContext_Dispatch(context, gx, gy, 1);

    /* What was set comes back. */
    ID3D11UnorderedAccessView *bound[2] = {NULL, NULL};
    ID3D11DeviceContext_CSGetUnorderedAccessViews(context, 0, 2, bound);
    if (bound[0] != views[0] || bound[1] != views[1]) failed++;
    ID3D11ComputeShader *bound_cs = NULL;
    ID3D11DeviceContext_CSGetShader(context, &bound_cs, NULL, NULL);
    if (bound_cs != cs) failed++;
    /* Unbound before the texture is copied. */
    ID3D11UnorderedAccessView *none[2] = {NULL, NULL};
    ID3D11DeviceContext_CSSetUnorderedAccessViews(context, 0, 2, none, NULL);

    /* Every thread counted once; the last group's number plus one. */
    unsigned got[2];
    read_buffer(counts, got, sizeof got);
    if (got[0] != 5 + gx * gy * 64) failed++;
    if (got[1] != (gx - 1) + (gy - 1) * 64 + 1) failed++;

    ID3D11DeviceContext_CopyResource(context, (ID3D11Resource *)back, (ID3D11Resource *)image);
    read_back(back);
    static const unsigned spots[][2] = {{0, 0}, {7, 0}, {8, 0}, {12, 3}, {15, 8}, {100, 50}, {161, 133}};
    for (unsigned i = 0; i < sizeof spots / sizeof spots[0]; i++) expect(spots[i][0], spots[i][1], colour(spots[i][0], spots[i][1]));
    expect(width - 1, height - 1, colour(width - 1, height - 1));
    done_reading();
}
