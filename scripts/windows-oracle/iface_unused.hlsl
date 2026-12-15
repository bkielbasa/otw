// ps_5_0: an interface and a class declared but no interface variable used (#418)
interface IShade
{
    float4 Shade();
};

class Flat : IShade
{
    float4 colour;
    float4 Shade() { return colour; }
};

cbuffer Params
{
    Flat g_flat;
    float4 g_tint;
};

float4 main() : SV_Target
{
    return g_flat.Shade() * g_tint;
}
