// cs_5_0: D3D11SM5's gathers from a 2x2 texture: red, green with an offset (wrapping), red compared with a reference, and alpha, as bytes.
Texture2D t : register(t0);
SamplerState s : register(s0);
SamplerComparisonState sc : register(s1);
RWStructuredBuffer<uint4> o : register(u0);

[numthreads(1, 1, 1)]
void main()
{
    float2 uv = float2(0.5, 0.5);
    o[0] = (uint4)round(t.Gather(s, uv) * 255.0);
    o[1] = (uint4)round(t.GatherGreen(s, uv, int2(1, 0)) * 255.0);
    o[2] = (uint4)t.GatherCmpRed(sc, uv, 40.0 / 255.0);
    o[3] = (uint4)round(t.GatherAlpha(s, uv) * 255.0);
}
