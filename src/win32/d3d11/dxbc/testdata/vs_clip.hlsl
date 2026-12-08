// vs_4_0: D3D11SO's second pass: what stream output wrote (a clip-space position and a colour), drawn by DrawAuto.
struct VSIn { float4 pos : POSITION; float4 colour : COLOR; };
struct VSOut { float4 pos : SV_Position; float4 colour : COLOR; };

VSOut main(VSIn i)
{
    VSOut o;
    o.pos = i.pos;
    o.colour = i.colour;
    return o;
}
