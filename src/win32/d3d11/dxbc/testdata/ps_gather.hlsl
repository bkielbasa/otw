// ps_5_0: gather4 by channel and immediate offset, gather4_po, and the comparisons gather4_c and gather4_po_c
Texture2D t : register(t0);
Texture2D t2 : register(t1);
SamplerState s : register(s0);
SamplerComparisonState sc : register(s1);
cbuffer c : register(b0) { int2 off; float ref; };

struct Out
{
    float4 a : SV_Target0;
    float4 b : SV_Target1;
    float4 c : SV_Target2;
    float4 d : SV_Target3;
    float4 e : SV_Target4;
    float4 f : SV_Target5;
};

Out main(float4 uv : TEXCOORD)
{
    Out o;
    o.a = t.Gather(s, uv.xy);
    o.b = t2.GatherGreen(s, uv.xy, int2(1, -1));
    o.c = t.GatherAlpha(s, uv.xy, off);
    o.d = t.GatherCmp(sc, uv.xy, ref);
    o.e = t.GatherCmp(sc, uv.xy, ref, off);
    o.f = t.GatherCmpRed(sc, uv.xy, ref, int2(-2, 3));
    return o;
}
