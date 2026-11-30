// ps_4_1: sample_l, ld, resinfo and sample_c_lz.
Texture2D t0 : register(t0);
SamplerState s0 : register(s0);
SamplerComparisonState sc : register(s1);

float4 main(float4 pos : SV_Position, float2 uv : UV) : SV_Target
{
    uint w, h;
    t0.GetDimensions(w, h);
    float4 a = t0.SampleLevel(s0, uv, 2);
    float4 b = t0.Load(int3(pos.xy, 0));
    float c = t0.SampleCmpLevelZero(sc, uv, 0.5);
    return a + b + c + float4(w, h, 0, 0);
}
