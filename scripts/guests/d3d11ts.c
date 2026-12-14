/* D3D11TS.EXE (64-bit) and D3D11TS32.EXE (32-bit): Direct3D 11's
 * tessellation stages on OTW's software device (#149).
 *
 * Two patches of four control points (4_CONTROL_POINT_PATCHLIST) go
 * through a hull shader (crates/otw-shader/src/dxbc/testdata/hs_quad.hlsl) that
 * splits each edge and the inside of a quad domain in eight and averages
 * the corners' colours into a patch constant, and a domain shader
 * (ds_quad.hlsl) that places each point between the corners and bulges
 * the top edge up by a parabola. Two triangles could not draw that
 * curve: the program checks pixels above the straight edge, inside the
 * bulge and beyond it, with the default rasterizer state (back faces
 * culled, so the tessellator's triangles must face the front).
 *
 * Then a patch is tessellated into points (outputtopology("point")) with
 * every factor 3.5, by fractional_odd (hs_odd.hlsl) and fractional_even
 * (hs_even.hlsl) partitioning, into a texture of its own: along the
 * patch's bottom and left edges (where the domain shader adds no bulge)
 * the points must sit where D3D11's reference tessellator puts them (#184),
 * not where a whole number of segments would. */
#define TITLE "Direct3D 11 tessellation test"
#include "d3d11common.h"
#include "d3d11ts_shaders.h"

typedef struct {
    float pos[2];
    float colour[4];
} ControlPoint;

static ControlPoint points[8];

/* The patches' rectangles in pixels: left, top, right, bottom. */
static const float rects[2][4] = {{30, 120, 150, 200}, {170, 90, 290, 190}};
/* Their corners' colours (r, g, b), averaging to 0xFF8000 and 0x0080FF. */
static const float corner_colours[2][4][3] = {
    {{1, 0, 0}, {1, 1, 0}, {1, 1, 0}, {1, 0, 0}},
    {{0, 0.5f, 1}, {0, 0.5f, 1}, {0, 0.5f, 1}, {0, 0.5f, 1}},
};
static const unsigned patch_colours[2] = {0xFF8000, 0x0080FF};

/* A 160-pixel patch of points whose bottom and left edges have points at
 * `at` and none at `not_at` (pixels from the patch's corner). */
static ID3D11VertexShader *vs;
static ID3D11DomainShader *ds;
static ID3D11PixelShader *ps;
static ID3D11InputLayout *il;

static void fractional(const unsigned char *hs_bytes, unsigned size, const int *at, int n_at, const int *not_at, int n_not) {
    ID3D11HullShader *hs;
    check(ID3D11Device_CreateHullShader(device, hs_bytes, size, NULL, &hs), 120);
    D3D11_TEXTURE2D_DESC td;
    memset(&td, 0, sizeof td);
    td.Width = width;
    td.Height = height;
    td.MipLevels = 1;
    td.ArraySize = 1;
    td.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    td.SampleDesc.Count = 1;
    td.Usage = D3D11_USAGE_DEFAULT;
    td.BindFlags = D3D11_BIND_RENDER_TARGET;
    ID3D11Texture2D *target;
    check(ID3D11Device_CreateTexture2D(device, &td, NULL, &target), 121);
    ID3D11RenderTargetView *rtv;
    check(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)target, NULL, &rtv), 122);

    /* Pixel centres: the corners at 20.5 and 180.5. */
    ControlPoint patch[4];
    for (int i = 0; i < 4; i++) {
        patch[i].pos[0] = clip_x(i & 1 ? 180.5f : 20.5f);
        patch[i].pos[1] = clip_y(i & 2 ? 180.5f : 20.5f);
        for (int k = 0; k < 3; k++) patch[i].colour[k] = corner_colours[0][i][k];
        patch[i].colour[3] = 1.0f;
    }
    ID3D11Buffer *vb = buffer(patch, sizeof patch, D3D11_BIND_VERTEX_BUFFER);
    float clear[4] = {0.125f, 0.125f, 0.125f, 1.0f};
    ID3D11DeviceContext_ClearRenderTargetView(context, rtv, clear);
    UINT stride = sizeof(ControlPoint), zero = 0;
    ID3D11DeviceContext_IASetVertexBuffers(context, 0, 1, &vb, &stride, &zero);
    ID3D11DeviceContext_HSSetShader(context, hs, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(context, 1, &rtv, NULL);
    ID3D11DeviceContext_Draw(context, 4, 0);

    read_back(target);
    for (int i = 0; i < n_at; i++) {
        expect(20 + at[i], 180, patch_colours[0]);
        expect(20, 20 + at[i], patch_colours[0]);
    }
    for (int i = 0; i < n_not; i++) {
        expect(20 + not_at[i], 180, 0x202020);
        expect(20, 20 + not_at[i], 0x202020);
    }
    done_reading();
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(target);
    ID3D11Buffer_Release(vb);
    ID3D11HullShader_Release(hs);
}

static void draw(void) {
    ID3D11RenderTargetView *rtv;
    check(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)back, NULL, &rtv), 103);

    ID3D11HullShader *hs;
    check(ID3D11Device_CreateVertexShader(device, vs_dxbc, sizeof vs_dxbc, NULL, &vs), 104);
    check(ID3D11Device_CreateHullShader(device, hs_dxbc, sizeof hs_dxbc, NULL, &hs), 105);
    check(ID3D11Device_CreateDomainShader(device, ds_dxbc, sizeof ds_dxbc, NULL, &ds), 106);
    check(ID3D11Device_CreatePixelShader(device, ps_dxbc, sizeof ps_dxbc, NULL, &ps), 107);
    D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 8, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    check(ID3D11Device_CreateInputLayout(device, layout, 2, vs_dxbc, sizeof vs_dxbc, &il), 108);

    /* Corners: top left, top right, bottom left, bottom right. */
    for (int p = 0; p < 2; p++) {
        for (int i = 0; i < 4; i++) {
            ControlPoint *c = &points[p * 4 + i];
            c->pos[0] = clip_x(rects[p][i & 1 ? 2 : 0]);
            c->pos[1] = clip_y(rects[p][i & 2 ? 3 : 1]);
            for (int k = 0; k < 3; k++) c->colour[k] = corner_colours[p][i][k];
            c->colour[3] = 1.0f;
        }
    }
    ID3D11Buffer *vb = buffer(points, sizeof points, D3D11_BIND_VERTEX_BUFFER);

    float clear[4] = {0.125f, 0.125f, 0.125f, 1.0f};
    ID3D11DeviceContext_ClearRenderTargetView(context, rtv, clear);
    UINT stride = sizeof(ControlPoint), zero = 0;
    D3D11_VIEWPORT vp = {0.0f, 0.0f, (float)width, (float)height, 0.0f, 1.0f};
    ID3D11DeviceContext_IASetInputLayout(context, il);
    ID3D11DeviceContext_IASetVertexBuffers(context, 0, 1, &vb, &stride, &zero);
    ID3D11DeviceContext_IASetPrimitiveTopology(context, D3D11_PRIMITIVE_TOPOLOGY_4_CONTROL_POINT_PATCHLIST);
    ID3D11DeviceContext_VSSetShader(context, vs, NULL, 0);
    ID3D11DeviceContext_HSSetShader(context, hs, NULL, 0);
    ID3D11DeviceContext_DSSetShader(context, ds, NULL, 0);
    ID3D11DeviceContext_PSSetShader(context, ps, NULL, 0);
    ID3D11DeviceContext_RSSetViewports(context, 1, &vp);
    ID3D11DeviceContext_OMSetRenderTargets(context, 1, &rtv, NULL);
    ID3D11DeviceContext_Draw(context, 8, 0);
    /* What was set comes back. */
    ID3D11HullShader *bound_hs = NULL;
    ID3D11DomainShader *bound_ds = NULL;
    ID3D11DeviceContext_HSGetShader(context, &bound_hs, NULL, NULL);
    ID3D11DeviceContext_DSGetShader(context, &bound_ds, NULL, NULL);
    if (bound_hs != hs || bound_ds != ds) failed++;

    read_back(back);
    expect(2, 2, 0x202020);
    /* The bulge's height in the middle of the top edge: 0.1 in clip
     * space. */
    int bulge = (int)(0.1f * (float)height / 2.0f);
    for (int p = 0; p < 2; p++) {
        int left = (int)rects[p][0], top = (int)rects[p][1], right = (int)rects[p][2], bottom = (int)rects[p][3];
        int middle = (left + right) / 2;
        unsigned c = patch_colours[p];
        expect(middle, (top + bottom) / 2, c);
        expect(left + 2, bottom - 2, c);
        /* Above the straight edge, inside the bulge. */
        expect(middle, top - bulge / 2, c);
        /* Above the bulge, and above the corners (where it is flat). */
        expect(middle, top - bulge - 3, 0x202020);
        expect(left + 2, top - bulge / 2, 0x202020);
        expect(right - 2, top - bulge / 2, 0x202020);
        expect(middle, bottom + 3, 0x202020);
    }
    done_reading();

    /* Factors of 3.5: fractional_odd splits 160 pixels at 48, 56, 104 and
     * 112 (two short segments growing out of the middle one);
     * fractional_even at 50, 80 and 110. A whole 4 would split at 40, 80
     * and 120. */
    static const int odd_at[] = {0, 48, 56, 104, 112, 160}, odd_not[] = {40, 50, 80, 120};
    static const int even_at[] = {0, 50, 80, 110, 160}, even_not[] = {40, 48, 56, 120};
    fractional(hs_odd_dxbc, sizeof hs_odd_dxbc, odd_at, 6, odd_not, 4);
    fractional(hs_even_dxbc, sizeof hs_even_dxbc, even_at, 5, even_not, 4);
    ID3D11DeviceContext_HSSetShader(context, hs, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(context, 1, &rtv, NULL);
}
