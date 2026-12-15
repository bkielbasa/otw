// ps_5_0: uniforms with initialisers: their default values in RDEF, a matrix's in fxc's order, and bindings flagged user packed where the program placed them (#381).
float scale = 1.5;
int2 offset = int2(-3, 7);
float4x4 m = { 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16 };
float arr[3] = { 0.5, 0.25, 0.125 };
uint plain;
cbuffer Tint : register(b1)
{
    float4 tint = float4(1, 0.5, 0.25, 1);
    float gain;
    bool on = true;
};
Texture2D tex;
SamplerState samp : register(s2);

float4 main(float2 uv : TEXCOORD0) : SV_Target
{
    return tex.Sample(samp, uv) * tint * scale * gain + float4(offset, plain, on) + m[1] + arr[plain % 3];
}
