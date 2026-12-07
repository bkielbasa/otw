// gs_4_0: D3D11GS's geometry shader: each point becomes a quad (a strip of two triangles) with texture coordinates 0..1.
struct GSIn { float2 center : POSITION; float2 size : SIZE; };
struct PSIn { float4 pos : SV_Position; float2 uv : TEXCOORD; };

[maxvertexcount(4)]
void main(point GSIn p[1], inout TriangleStream<PSIn> strip)
{
    PSIn o;
    o.pos = float4(p[0].center + float2(-1, 1) * p[0].size, 0.5, 1);
    o.uv = float2(0, 0);
    strip.Append(o);
    o.pos = float4(p[0].center + float2(1, 1) * p[0].size, 0.5, 1);
    o.uv = float2(1, 0);
    strip.Append(o);
    o.pos = float4(p[0].center + float2(-1, -1) * p[0].size, 0.5, 1);
    o.uv = float2(0, 1);
    strip.Append(o);
    o.pos = float4(p[0].center + float2(1, -1) * p[0].size, 0.5, 1);
    o.uv = float2(1, 1);
    strip.Append(o);
    strip.RestartStrip();
}
