// ps_5_0: an interface array, two interfaces, a derived class, a class with a texture (#418)
interface ILight
{
    float3 Shade(float3 n);
};

interface IMaterial
{
    float4 Colour(float2 uv);
};

class Directional : ILight
{
    float3 direction;
    float3 colour;
    float3 Shade(float3 n) { return colour * saturate(dot(n, direction)); }
};

class Spot : Directional
{
    float cone;
    float3 Shade(float3 n) { return colour * cone * saturate(dot(n, direction)); }
};

class Plain : IMaterial
{
    float4 colour;
    float4 Colour(float2 uv) { return colour; }
};

class Textured : IMaterial
{
    Texture2D tex;
    SamplerState samp;
    float4 tint;
    float4 Colour(float2 uv) { return tex.Sample(samp, uv) * tint; }
};

cbuffer Classes
{
    Directional g_dir;
    Spot g_spot;
    Plain g_plain;
    Textured g_textured;
};

ILight g_lights[3];
IMaterial g_material;

float4 main(float3 n : NORMAL, float2 uv : TEXCOORD) : SV_Target
{
    float3 l = 0;
    [unroll] for (int i = 0; i < 3; i++)
        l += g_lights[i].Shade(n);
    return float4(l, 1) * g_material.Colour(uv);
}
