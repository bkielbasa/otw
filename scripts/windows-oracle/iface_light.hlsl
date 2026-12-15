// ps_5_0: one interface, two classes, an interface variable (#418)
interface ILight
{
    float3 Shade(float3 n);
};

class Ambient : ILight
{
    float3 colour;
    float3 Shade(float3 n) { return colour; }
};

class Directional : ILight
{
    float3 direction;
    float3 colour;
    float3 Shade(float3 n) { return colour * saturate(dot(n, direction)); }
};

cbuffer Lights
{
    Ambient g_ambient;
    Directional g_sun;
};

ILight g_light;

float4 main(float3 n : NORMAL) : SV_Target
{
    return float4(g_light.Shade(n), 1);
}
