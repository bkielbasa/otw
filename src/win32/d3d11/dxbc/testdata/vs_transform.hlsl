// vs_4_0: a matrix from a constant buffer, and a colour passed on.
cbuffer Transform : register(b0)
{
    float4x4 world_view_proj;
    float4 tint;
};

struct VSIn { float3 pos : POSITION; float4 color : COLOR; };
struct VSOut { float4 pos : SV_Position; float4 color : COLOR; };

VSOut main(VSIn i)
{
    VSOut o;
    o.pos = mul(float4(i.pos, 1.0), world_view_proj);
    o.color = i.color * tint;
    return o;
}
