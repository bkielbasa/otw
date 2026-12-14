// gs_5_0: D3D11SO's geometry shader: each point becomes a triangle's three corners (position and colour) on stream 0, and its centre and number on stream 1.
struct GSIn { float2 center : POSITION; float4 colour : COLOR; };
struct Corner { float4 pos : SV_Position; float4 colour : COLOR; };
struct Centre { float4 data : DATA; };

[maxvertexcount(4)]
void main(point GSIn p[1], uint id : SV_PrimitiveID, inout PointStream<Corner> corners, inout PointStream<Centre> centres)
{
    Corner c;
    c.colour = p[0].colour;
    c.pos = float4(p[0].center + float2(-0.2, -0.2), 0.5, 1);
    corners.Append(c);
    c.pos = float4(p[0].center + float2(0, 0.2), 0.5, 1);
    corners.Append(c);
    c.pos = float4(p[0].center + float2(0.2, -0.2), 0.5, 1);
    corners.Append(c);
    Centre d;
    d.data = float4(p[0].center, id, 7);
    centres.Append(d);
}
