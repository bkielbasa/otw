// ps_4_0: D3D11GS's pixel shader: a texture sampled at the level its screen size picks (implicit LOD), premultiplied by its alpha.
Texture2D tex : register(t0);
SamplerState samp : register(s0);

float4 main(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target
{
    float4 c = tex.Sample(samp, uv);
    return float4(c.rgb * c.a, 1.0);
}
