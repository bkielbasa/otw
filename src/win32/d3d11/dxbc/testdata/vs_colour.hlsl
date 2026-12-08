// vs_4_0: a 2D position and a colour passed on (D3D11SO's points, D3D11TS's control points).
struct VSIn { float2 pos : POSITION; float4 colour : COLOR; };
struct VSOut { float2 pos : POSITION; float4 colour : COLOR; };

VSOut main(VSIn i)
{
    VSOut o;
    o.pos = i.pos;
    o.colour = i.colour;
    return o;
}
