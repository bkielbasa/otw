// hs_5_0: a patch constant function with work shared between constants and constants made of others: the inside factor and a user constant from the edges, a shared sum (#393).
struct CP { float3 pos : POSITION; float w : WEIGHT; };
struct Constants
{
    float edges[3] : SV_TessFactor;
    float inside : SV_InsideTessFactor;
    float spread : SPREAD;
    float2 centre : CENTRE;
};

Constants constants(InputPatch<CP, 3> patch, uint id : SV_PrimitiveID)
{
    Constants c;
    float total = patch[0].w + patch[1].w + patch[2].w;
    for (int i = 0; i < 3; i++)
        c.edges[i] = 1 + patch[i].w * 4 / total;
    c.inside = (c.edges[0] + c.edges[1] + c.edges[2]) / 3;
    c.spread = max(c.edges[0], max(c.edges[1], c.edges[2])) - min(c.edges[0], min(c.edges[1], c.edges[2])) + id;
    c.centre = (patch[0].pos.xy + patch[1].pos.xy + patch[2].pos.xy) * total;
    return c;
}

[domain("tri")]
[partitioning("fractional_even")]
[outputtopology("triangle_cw")]
[outputcontrolpoints(3)]
[patchconstantfunc("constants")]
CP main(InputPatch<CP, 3> patch, uint i : SV_OutputControlPointID)
{
    return patch[i];
}
