// ps_4_0: D3D11TRI's pixel shader: the interpolated colour times a texture.
Texture2D tex : register(t0);
SamplerState samp : register(s0);

float4 main(float4 pos : SV_Position, float4 color : COLOR, float2 uv : TEXCOORD) : SV_Target
{
    return color * tex.Sample(samp, uv);
}
