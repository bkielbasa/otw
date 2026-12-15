// hs_5_0: a patch constant function whose constants vkd3d-shader packs as fxc does: the factors each in .x of a register of their own, A, B, C, D and E in the space beside them (#393).
struct CP { float3 pos : POSITION; };
struct Constants
{
    float edges[3] : SV_TessFactor;
    float inside : SV_InsideTessFactor;
    float a : A;
    float2 b : B;
    float3 c : C;
    float d : D;
    float2 e : E;
};

Constants constants(InputPatch<CP, 3> patch)
{
    Constants o;
    for (int i = 0; i < 3; i++)
        o.edges[i] = patch[i].pos.x;
    o.inside = (o.edges[0] + o.edges[1] + o.edges[2]) / 3;
    o.a = patch[0].pos.y;
    o.b = patch[1].pos.xy;
    o.c = patch[2].pos;
    o.d = 4;
    o.e = patch[0].pos.zx;
    return o;
}

[domain("tri")]
[partitioning("fractional_odd")]
[outputtopology("triangle_cw")]
[outputcontrolpoints(3)]
[patchconstantfunc("constants")]
CP main(InputPatch<CP, 3> patch, uint i : SV_OutputControlPointID)
{
    return patch[i];
}
