// hs_5_0: a loop filling a local struct's array of factors by a run-time index: an indexable temporary indexed by a register, not a chain of ifs (#393).
struct CP { float3 pos : POSITION; float f : F; };
struct Constants
{
    float edges[4] : SV_TessFactor;
    float inside[2] : SV_InsideTessFactor;
};
cbuffer K : register(b0) { uint n; float4 scale[4]; };

Constants constants(InputPatch<CP, 4> patch)
{
    Constants c;
    for (uint i = 0; i < n; i++)
        c.edges[i] = patch[i].f * scale[i].x;
    c.inside[0] = 2;
    c.inside[1] = 3;
    return c;
}

[domain("quad")]
[partitioning("integer")]
[outputtopology("triangle_cw")]
[outputcontrolpoints(4)]
[patchconstantfunc("constants")]
CP main(InputPatch<CP, 4> patch, uint i : SV_OutputControlPointID)
{
    return patch[i];
}
