// vs_4_0: D3D11TRI's vertex shader: a position moved by a constant, a colour and texture coordinates passed on.
cbuffer Frame : register(b0)
{
    float4 offset;
};

struct VSIn { float3 pos : POSITION; float4 color : COLOR; float2 uv : TEXCOORD; };
struct VSOut { float4 pos : SV_Position; float4 color : COLOR; float2 uv : TEXCOORD; };

VSOut main(VSIn i)
{
    VSOut o;
    o.pos = float4(i.pos.xy + offset.xy, i.pos.z, 1.0);
    o.color = i.color;
    o.uv = i.uv;
    return o;
}
