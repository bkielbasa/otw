/* D3D11SO.EXE (64-bit) and D3D11SO32.EXE (32-bit): Direct3D 11's stream
 * output on OTW's software device (#149).
 *
 * Four points (a centre and a colour each) go through a geometry shader
 * with two streams (crates/otw-shader/src/dxbc/testdata/gs_streams.hlsl): on
 * stream 0 it emits a triangle's three corners, on stream 1 the point's
 * centre and number. CreateGeometryShaderWithStreamOutput sends stream 0
 * into one buffer and stream 1 into another, and rasterizes neither. Two
 * draws fill them: the second appends (SOSetTargets with offsets of -1).
 * Then DrawAuto draws stream 0's buffer as a triangle list: four
 * triangles, one per point, in its colour. The program checks the
 * frame and stream 1's buffer. */
#define TITLE "Direct3D 11 stream output test"
#include "d3d11common.h"
#include "d3d11so_shaders.h"

typedef struct {
    float center[2];
    float colour[4];
} Point;

static const unsigned colours[4] = {0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00};
static Point points[4];
/* The points' centres in pixels. */
static const float spots[4][2] = {{70, 70}, {190, 70}, {70, 180}, {190, 180}};

static void draw(void) {
    ID3D11RenderTargetView *rtv;
    check(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)back, NULL, &rtv), 103);

    ID3D11VertexShader *vs, *vs_clip;
    ID3D11GeometryShader *gs;
    ID3D11PixelShader *ps;
    check(ID3D11Device_CreateVertexShader(device, vs_dxbc, sizeof vs_dxbc, NULL, &vs), 104);
    check(ID3D11Device_CreateVertexShader(device, vs_clip_dxbc, sizeof vs_clip_dxbc, NULL, &vs_clip), 105);
    check(ID3D11Device_CreatePixelShader(device, ps_dxbc, sizeof ps_dxbc, NULL, &ps), 106);
    D3D11_SO_DECLARATION_ENTRY decl[] = {
        {0, "SV_POSITION", 0, 0, 4, 0},
        {0, "COLOR", 0, 0, 4, 0},
        {1, "DATA", 0, 0, 4, 1},
    };
    UINT strides[2] = {32, 16};
    check(ID3D11Device_CreateGeometryShaderWithStreamOutput(device, gs_dxbc, sizeof gs_dxbc, decl, 3, strides, 2,
                                                           D3D11_SO_NO_RASTERIZED_STREAM, NULL, &gs),
          107);

    D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 8, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    ID3D11InputLayout *il;
    check(ID3D11Device_CreateInputLayout(device, layout, 2, vs_dxbc, sizeof vs_dxbc, &il), 108);
    D3D11_INPUT_ELEMENT_DESC clip_layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    ID3D11InputLayout *clip_il;
    check(ID3D11Device_CreateInputLayout(device, clip_layout, 2, vs_clip_dxbc, sizeof vs_clip_dxbc, &clip_il), 109);

    for (int i = 0; i < 4; i++) {
        points[i].center[0] = clip_x(spots[i][0]);
        points[i].center[1] = clip_y(spots[i][1]);
        for (int c = 0; c < 3; c++) points[i].colour[c] = (float)((colours[i] >> (16 - 8 * c)) & 0xFF) / 255.0f;
        points[i].colour[3] = 1.0f;
    }
    ID3D11Buffer *vb = buffer(points, sizeof points, D3D11_BIND_VERTEX_BUFFER);
    /* Stream 0: 12 corners of 32 bytes; stream 1: 4 centres of 16. */
    ID3D11Buffer *so[2];
    so[0] = buffer(NULL, 12 * 32, D3D11_BIND_STREAM_OUTPUT | D3D11_BIND_VERTEX_BUFFER);
    so[1] = buffer(NULL, 4 * 16, D3D11_BIND_STREAM_OUTPUT);

    float clear[4] = {0.125f, 0.125f, 0.125f, 1.0f};
    ID3D11DeviceContext_ClearRenderTargetView(context, rtv, clear);
    D3D11_VIEWPORT vp = {0.0f, 0.0f, (float)width, (float)height, 0.0f, 1.0f};
    ID3D11DeviceContext_RSSetViewports(context, 1, &vp);
    ID3D11DeviceContext_OMSetRenderTargets(context, 1, &rtv, NULL);

    /* The first pass: two points, then two more appended. */
    UINT stride = sizeof(Point), zero = 0;
    ID3D11DeviceContext_IASetInputLayout(context, il);
    ID3D11DeviceContext_IASetVertexBuffers(context, 0, 1, &vb, &stride, &zero);
    ID3D11DeviceContext_IASetPrimitiveTopology(context, D3D11_PRIMITIVE_TOPOLOGY_POINTLIST);
    ID3D11DeviceContext_VSSetShader(context, vs, NULL, 0);
    ID3D11DeviceContext_GSSetShader(context, gs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(context, ps, NULL, 0);
    UINT offsets[2] = {0, 0};
    ID3D11DeviceContext_SOSetTargets(context, 2, so, offsets);
    ID3D11DeviceContext_Draw(context, 2, 0);
    UINT append[2] = {(UINT)-1, (UINT)-1};
    ID3D11DeviceContext_SOSetTargets(context, 2, so, append);
    ID3D11DeviceContext_Draw(context, 2, 2);
    /* What was set comes back. */
    ID3D11Buffer *bound[2] = {NULL, NULL};
    ID3D11DeviceContext_SOGetTargets(context, 2, bound);
    if (bound[0] != so[0] || bound[1] != so[1]) failed++;
    ID3D11Buffer *nothing[2] = {NULL, NULL};
    ID3D11DeviceContext_SOSetTargets(context, 2, nothing, offsets);

    /* The second pass: what stream 0 wrote, as many vertices as it
     * wrote. */
    UINT clip_stride = 32;
    ID3D11DeviceContext_IASetInputLayout(context, clip_il);
    ID3D11DeviceContext_IASetVertexBuffers(context, 0, 1, &so[0], &clip_stride, &zero);
    ID3D11DeviceContext_IASetPrimitiveTopology(context, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(context, vs_clip, NULL, 0);
    ID3D11DeviceContext_GSSetShader(context, NULL, NULL, 0);
    ID3D11DeviceContext_DrawAuto(context);

    /* Stream 1: each point's centre, its number in its draw, 7. */
    float centres[16];
    read_buffer(so[1], centres, sizeof centres);
    for (int i = 0; i < 4; i++) {
        float *c = centres + 4 * i;
        float dx = c[0] - points[i].center[0], dy = c[1] - points[i].center[1];
        if (dx < -1e-6f || dx > 1e-6f || dy < -1e-6f || dy > 1e-6f) failed++;
        if (c[2] != (float)(i % 2) || c[3] != 7.0f) failed++;
    }

    read_back(back);
    expect(2, 2, 0x202020);
    for (int i = 0; i < 4; i++) {
        /* Inside the triangle, just below its centre; beside it, the clear
         * colour. */
        expect((int)spots[i][0], (int)spots[i][1] + 5, colours[i]);
        expect((int)spots[i][0] - (int)(0.3f * width / 2), (int)spots[i][1], 0x202020);
    }
    done_reading();
}
