// hs_5_0: D3D11TS's hull shader for points: quad patches split by factors of 3.5 with fractional_even partitioning, output as points, the patch's colour the average of its points'.
struct CP { float2 pos : POSITION; float4 colour : COLOR; };
struct HSOut { float2 pos : POSITION; };
struct Constants
{
    float edges[4] : SV_TessFactor;
    float inside[2] : SV_InsideTessFactor;
    float4 colour : COLOR;
};

Constants constants(InputPatch<CP, 4> patch)
{
    Constants c;
    for (int i = 0; i < 4; i++)
        c.edges[i] = 3.5;
    c.inside[0] = 3.5;
    c.inside[1] = 3.5;
    c.colour = (patch[0].colour + patch[1].colour + patch[2].colour + patch[3].colour) * 0.25;
    return c;
}

[domain("quad")]
[partitioning("fractional_even")]
[outputtopology("point")]
[outputcontrolpoints(4)]
[patchconstantfunc("constants")]
HSOut main(InputPatch<CP, 4> patch, uint i : SV_OutputControlPointID)
{
    HSOut o;
    o.pos = patch[i].pos;
    return o;
}
