/* D3D11SM5.EXE (64-bit) and D3D11SM532.EXE (32-bit): shader model 5's
 * gathers, doubles and interfaces on OTW's software device (#185).
 *
 * Three compute shaders write what they computed into a structured buffer
 * that the program reads back and checks:
 *   - cs_gather.hlsl gathers a 2x2 texture's red, green (with an offset
 *     that wraps), red compared with a reference, and alpha;
 *   - a program of double-precision instructions, assembled here (vkd3d's
 *     HLSL compiler does not emit them): 2^24 + 1 - 2^24, which a float
 *     would round to 0, a division, a comparison of a float made double,
 *     a fused multiply-add;
 *   - a program with an interface (dynamic linkage), assembled here too
 *     with its IFCE chunk: one call site, two classes, A whose method
 *     returns (1, 2, 3, 4) and B whose method returns its constants. It
 *     runs with an A and a B made by CreateClassInstance, the B the shader
 *     declares (GetClassInstance), and no instance at all (the call does
 *     nothing); CSGetShader then hands back the instances it was set
 *     with (#217).
 * The window is then cleared green when every check passed, red if not. */
#define TITLE "Direct3D 11 shader model 5 test"
#include "d3d11common.h"
#include "d3d11sm5_shaders.h"

/* ── A DXBC container of an IFCE chunk (optional) and a SHEX one ───── */

static unsigned char container[1024];

static unsigned build(const unsigned *program, unsigned words, const unsigned char *ifce, unsigned ifce_size) {
    unsigned chunks = ifce ? 2 : 1;
    unsigned at = 32 + 4 * chunks, total = at + (ifce ? 8 + ifce_size : 0) + 8 + 4 * words;
    unsigned *head = (unsigned *)container;
    memset(container, 0, sizeof container);
    memcpy(container, "DXBC", 4);
    head[5] = 1;
    head[6] = total;
    head[7] = chunks;
    unsigned k = 8;
    if (ifce) {
        head[k++] = at;
        memcpy(container + at, "IFCE", 4);
        memcpy(container + at + 4, &ifce_size, 4);
        memcpy(container + at + 8, ifce, ifce_size);
        at += 8 + ifce_size;
    }
    head[k] = at;
    unsigned size = 4 * words;
    memcpy(container + at, "SHEX", 4);
    memcpy(container + at + 4, &size, 4);
    memcpy(container + at + 8, program, size);
    memcpy(container + at + 12, &words, 4); /* the program's length */
    return total;
}

/* Operand tokens. */
#define R(mask) (0x00100002u | ((mask) << 4))  /* r#.mask */
#define RXYZW 0x00100E46u                       /* r#.xyzw */
#define RXYXY 0x00100446u                       /* r#.xyxy */
#define IMM1 0x00004001u                        /* l(a) */
#define IMM4 0x00004E46u                        /* l(a, b, c, d) */
#define IMM64 0x00005E46u                       /* d(a, b) */
#define U0XYZW 0x0011E0F2u, 0                   /* u0.xyzw */
#define OP(code, length) ((code) | ((length) << 24))
/* A double as two dwords, low first, for d(a, a). */
#define D(lo, hi) IMM64, lo, hi, lo, hi

/* cs_5_0, thread group 1x1x1:
 *   dadd r0.xy, d(2^24), d(1); dadd r0.xy, r0.xyxy, d(-2^24);
 *   dtoi r1.x, r0.xyxy                                   1
 *   ddiv r0.xy, d(7), d(2); dmul r0.xy, r0.xyxy, d(2);
 *   dtoi r1.y, r0.xyxy                                   7
 *   ftod r0.xy, l(0.1f); dlt r1.z, d(0.1), r0.xyxy        ~0 (0.1f > 0.1)
 *   dfma r0.xy, d(3), d(4), d(5); dtou r1.w, r0.xyxy      17
 *   store_structured u0.xyzw, l(0), l(0), r1.xyzw */
static const unsigned doubles[] = {
    0x00050050, 0,
    OP(106, 1) | (3 << 11),            /* dcl_globalFlags: doubles */
    OP(158, 4), 0x0011E000, 0, 16,     /* dcl_uav_structured u0, 16 */
    OP(104, 2), 2,                     /* dcl_temps 2 */
    OP(155, 4), 1, 1, 1,               /* dcl_thread_group 1, 1, 1 */
    OP(191, 13), R(3), 0, D(0, 0x41700000), D(0, 0x3FF00000),
    OP(191, 10), R(3), 0, RXYXY, 0, D(0, 0xC1700000),
    OP(214, 5), R(1), 1, RXYXY, 0,
    OP(210, 13), R(3), 0, D(0, 0x401C0000), D(0, 0x40000000),
    OP(194, 10), R(3), 0, RXYXY, 0, D(0, 0x40000000),
    OP(214, 5), R(2), 1, RXYXY, 0,
    OP(202, 5), R(3), 0, IMM1, 0x3DCCCCCD,
    OP(197, 10), R(4), 1, D(0x9999999A, 0x3FB99999), RXYXY, 0,
    OP(211, 18), R(3), 0, D(0, 0x40080000), D(0, 0x40100000), D(0, 0x40140000),
    OP(215, 5), R(8), 1, RXYXY, 0,
    OP(168, 9), U0XYZW, IMM1, 0, IMM1, 0, RXYZW, 1,
    OP(62, 1),
};

/* cs_5_0 with an interface fp0[1][1] = {ft0, ft1}, ft0 = {fb0} (class A),
 * ft1 = {fb1} (class B):
 *   mov r0, l(9, 9, 9, 9); fcall fp0[0][0];
 *   store_structured u0.xyzw, l(0), l(0), r0; ret
 *   label fb0: mov r0, l(1, 2, 3, 4); ret
 *   label fb1: mov r0, cb[this[0].x][this[0].y]; ret */
static const unsigned interfaces[] = {
    0x00050050, 0,
    OP(89, 4) | (1 << 11), 0x00208E46, 0, 2, /* dcl_constantbuffer cb0[2], dynamicIndexed */
    OP(158, 4), 0x0011E000, 0, 16,
    OP(144, 2), 0,                     /* dcl_function_body fb0 */
    OP(144, 2), 1,
    OP(145, 4), 0, 1, 0,               /* dcl_function_table ft0 = {fb0} */
    OP(145, 4), 1, 1, 1,
    OP(146, 6), 0, 1, (1 << 16) | 2, 0, 1, /* dcl_interface fp0[1][1] = {ft0, ft1} */
    OP(104, 2), 1,
    OP(155, 4), 1, 1, 1,
    OP(54, 8), R(15), 0, IMM4, 9, 9, 9, 9,
    OP(120, 5), 0, 0x00213000, 0, 0,   /* fcall fp0[0][0] */
    OP(168, 9), U0XYZW, IMM1, 0, IMM1, 0, RXYZW, 0,
    OP(62, 1),
    OP(44, 3), 0x00111000, 0,          /* label fb0 */
    OP(54, 8), R(15), 0, IMM4, 1, 2, 3, 4,
    OP(62, 1),
    OP(44, 3), 0x00111000, 1,          /* label fb1 */
    /* cb[this[0].x][this[0].y + 0]: both indices relative. */
    OP(54, 9), R(15), 0, 0x00208E46 | (2u << 22) | (3u << 25), 0x0011D00A, 0, 0, 0x0011D01A, 0,
    OP(62, 1),
};

/* Its classes: types A (0) and B (1), an instance b of B with its data in
 * cb0 from register 1, and slot 0 calling ft0 for A and ft1 for B. */
static const unsigned char ifce[] = {
    1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, /* instances, types, slot records, slots */
    0, 0, 0, 0, 32, 0, 0, 0, 72, 0, 0, 0, 0, 0, 0, 0, /* -, types at 32, slot records at 72 */
    100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,          /* type A: name at 100 */
    102, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,          /* type B */
    104, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0xFF, 0xFF, 0xFF, 0xFF, /* b: B, cb0, register 1 */
    1, 0, 0, 0, 2, 0, 0, 0, 88, 0, 0, 0, 92, 0, 0, 0, /* slot record: types at 88, tables at 92 */
    0, 0, 1, 0,                                     /* types 0, 1 */
    0, 0, 0, 0, 1, 0, 0, 0,                         /* tables 0, 1 */
    'A', 0, 'B', 0, 'b', 0, 0, 0,
};

/* ── Running them ──────────────────────────────────────────────────── */

static ID3D11Buffer *out_buffer;
static ID3D11UnorderedAccessView *out_view;

static void run(ID3D11ComputeShader *cs, ID3D11ClassInstance **instances, unsigned count, unsigned *got) {
    unsigned zero[16];
    memset(zero, 0, sizeof zero);
    ID3D11DeviceContext_UpdateSubresource(context, (ID3D11Resource *)out_buffer, 0, NULL, zero, 0, 0);
    ID3D11DeviceContext_CSSetShader(context, cs, instances, count);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(context, 0, 1, &out_view, NULL);
    ID3D11DeviceContext_Dispatch(context, 1, 1, 1);
    read_buffer(out_buffer, got, 64);
}

/* Which checks failed, a bit each (shown in the window when any did). */
static unsigned failures, checks;

static void expect4(const unsigned *got, unsigned a, unsigned b, unsigned c, unsigned d) {
    if (got[0] != a || got[1] != b || got[2] != c || got[3] != d) {
        failed++;
        failures |= 1u << checks;
    }
    checks++;
}

static void draw(void) {
    /* d3d11common.h's pixel checks: not needed here. */
    (void)expect;
    (void)read_back;
    (void)done_reading;
    D3D11_BUFFER_DESC bd;
    memset(&bd, 0, sizeof bd);
    bd.ByteWidth = 64;
    bd.Usage = D3D11_USAGE_DEFAULT;
    bd.BindFlags = D3D11_BIND_UNORDERED_ACCESS;
    bd.MiscFlags = D3D11_RESOURCE_MISC_BUFFER_STRUCTURED;
    bd.StructureByteStride = 16;
    check(ID3D11Device_CreateBuffer(device, &bd, NULL, &out_buffer), 104);
    check(ID3D11Device_CreateUnorderedAccessView(device, (ID3D11Resource *)out_buffer, NULL, &out_view), 105);
    unsigned got[16];

    /* Gathers. Texels (red, green, -, alpha): (0, 0) 10, 11, 100;
     * (1, 0) 30, 31, 101; (0, 1) 50, 51, 102; (1, 1) 70, 71, 103. */
    static const unsigned char texels[16] = {10, 11, 0, 100, 30, 31, 0, 101, 50, 51, 0, 102, 70, 71, 0, 103};
    D3D11_TEXTURE2D_DESC td;
    memset(&td, 0, sizeof td);
    td.Width = 2;
    td.Height = 2;
    td.MipLevels = 1;
    td.ArraySize = 1;
    td.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    td.SampleDesc.Count = 1;
    td.Usage = D3D11_USAGE_DEFAULT;
    td.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    D3D11_SUBRESOURCE_DATA init = {texels, 8, 0};
    ID3D11Texture2D *texture;
    check(ID3D11Device_CreateTexture2D(device, &td, &init, &texture), 106);
    ID3D11ShaderResourceView *srv;
    check(ID3D11Device_CreateShaderResourceView(device, (ID3D11Resource *)texture, NULL, &srv), 107);
    D3D11_SAMPLER_DESC sd;
    memset(&sd, 0, sizeof sd);
    sd.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT;
    sd.AddressU = sd.AddressV = sd.AddressW = D3D11_TEXTURE_ADDRESS_WRAP;
    sd.MaxLOD = 1000.0f;
    ID3D11SamplerState *samplers[2];
    check(ID3D11Device_CreateSamplerState(device, &sd, &samplers[0]), 108);
    sd.Filter = D3D11_FILTER_COMPARISON_MIN_MAG_MIP_POINT;
    sd.ComparisonFunc = D3D11_COMPARISON_LESS;
    check(ID3D11Device_CreateSamplerState(device, &sd, &samplers[1]), 109);
    ID3D11ComputeShader *gather;
    check(ID3D11Device_CreateComputeShader(device, cs_gather_dxbc, sizeof cs_gather_dxbc, NULL, &gather), 110);
    ID3D11DeviceContext_CSSetShaderResources(context, 0, 1, &srv);
    ID3D11DeviceContext_CSSetSamplers(context, 0, 2, samplers);
    run(gather, NULL, 0, got);
    /* (x0, y1), (x1, y1), (x1, y0), (x0, y0); green one texel right
     * (wrapping); red against 40: LESS passes where 40 < the texel. */
    expect4(got, 50, 70, 30, 10);
    expect4(got + 4, 71, 51, 11, 31);
    expect4(got + 8, 1, 1, 0, 0);
    expect4(got + 12, 102, 103, 101, 100);

    /* Doubles. */
    ID3D11ComputeShader *dcs;
    unsigned size = build(doubles, sizeof doubles / 4, NULL, 0);
    check(ID3D11Device_CreateComputeShader(device, container, size, NULL, &dcs), 111);
    run(dcs, NULL, 0, got);
    expect4(got, 1, 7, 0xFFFFFFFF, 17);

    /* Interfaces. */
    ID3D11ClassLinkage *linkage;
    check(ID3D11Device_CreateClassLinkage(device, &linkage), 112);
    size = build(interfaces, sizeof interfaces / 4, ifce, sizeof ifce);
    ID3D11ComputeShader *ics;
    check(ID3D11Device_CreateComputeShader(device, container, size, linkage, &ics), 113);
    ID3D11ClassInstance *a, *b, *named;
    check(ID3D11ClassLinkage_CreateClassInstance(linkage, "A", 0, 0, 0, 0, &a), 114);
    check(ID3D11ClassLinkage_CreateClassInstance(linkage, "B", 0, 1, 0, 0, &b), 115);
    check(ID3D11ClassLinkage_GetClassInstance(linkage, "b", 0, &named), 119);
    unsigned constants[8] = {0, 0, 0, 0, 5, 6, 7, 8};
    ID3D11Buffer *cb = buffer(constants, sizeof constants, D3D11_BIND_CONSTANT_BUFFER);
    ID3D11DeviceContext_CSSetConstantBuffers(context, 0, 1, &cb);
    run(ics, &a, 1, got);
    expect4(got, 1, 2, 3, 4);
    run(ics, &b, 1, got);
    expect4(got, 5, 6, 7, 8);
    run(ics, &named, 1, got);
    expect4(got, 5, 6, 7, 8);
    ID3D11ClassInstance *none = NULL;
    run(ics, &none, 1, got);
    expect4(got, 9, 9, 9, 9);
    /* The declared instance knows its class. */
    char name[8];
    SIZE_T length = sizeof name;
    ID3D11ClassInstance_GetTypeName(named, name, &length);
    unsigned type_ok = name[0] == 'B' && name[1] == 0;
    D3D11_CLASS_INSTANCE_DESC desc;
    ID3D11ClassInstance_GetDesc(named, &desc);
    unsigned desc_ok = desc.ConstantBuffer == 0 && desc.BaseConstantBufferOffset == 1 && !desc.Created;
    got[0] = type_ok;
    got[1] = desc_ok;
    expect4(got, 1, 1, got[2], got[3]);
    /* CSGetShader gives back the shader and its instances (#217): bound
     * with A and the declared b, room for four, two come back. */
    ID3D11ClassInstance *pair[2] = {a, named}, *back_instances[4] = {NULL, NULL, NULL, NULL};
    ID3D11ComputeShader *back_shader = NULL;
    UINT back_count = 4;
    ID3D11DeviceContext_CSSetShader(context, ics, pair, 2);
    ID3D11DeviceContext_CSGetShader(context, &back_shader, back_instances, &back_count);
    got[0] = back_shader == ics;
    got[1] = back_count;
    got[2] = back_instances[0] == a;
    got[3] = back_instances[1] == named && back_instances[2] == NULL;
    expect4(got, 1, 2, 1, 1);
    if (back_shader)
        ID3D11ComputeShader_Release(back_shader);
    for (unsigned i = 0; i < 2; i++)
        if (back_instances[i])
            ID3D11ClassInstance_Release(back_instances[i]);

    /* What the checks found, in the window: green, or red with the
     * failed checks' bits (1: the first gather .. 1 << 9: the class
     * instance's name and description, 1 << 10: CSGetShader's) in green
     * and blue. */
    ID3D11RenderTargetView *rtv;
    check(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)back, NULL, &rtv), 103);
    float green[4] = {0.0f, 1.0f, 0.0f, 1.0f};
    float red[4] = {1.0f, (float)(failures & 0xFF) / 255.0f, (float)(failures >> 8) / 255.0f, 1.0f};
    ID3D11DeviceContext_ClearRenderTargetView(context, rtv, failed ? red : green);
}
