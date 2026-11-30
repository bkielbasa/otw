// ps_4_0: a texture sample times the interpolated colour.
Texture2D tex : register(t0);
SamplerState samp : register(s0);

float4 main(float4 pos : SV_Position, float4 color : COLOR, float2 uv : TEXCOORD0) : SV_Target
{
    return tex.Sample(samp, uv) * color;
}
