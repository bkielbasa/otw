// ps_4_0: D3D11TEX's pixel shader: a texture sample scaled by a constant (BC6H's values past 1 and below 0 brought into the target's range).
cbuffer Scale : register(b0)
{
    float4 scale;
};
Texture2D tex : register(t0);
SamplerState samp : register(s0);

float4 main(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target
{
    return float4(tex.Sample(samp, uv).rgb * scale.x, 1);
}
