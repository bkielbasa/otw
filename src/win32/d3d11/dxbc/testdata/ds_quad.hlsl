// ds_5_0: D3D11TS's domain shader: a point of the quad between its corners (0 top left, 1 top right, 2 bottom left, 3 bottom right), its top edge bulging up by a parabola, in the patch's colour.
struct CP { float2 pos : POSITION; };
struct Constants
{
    float edges[4] : SV_TessFactor;
    float inside[2] : SV_InsideTessFactor;
    float4 colour : COLOR;
};
struct DSOut { float4 pos : SV_Position; float4 colour : COLOR; };

[domain("quad")]
DSOut main(Constants c, float2 uv : SV_DomainLocation, const OutputPatch<CP, 4> patch)
{
    float2 top = lerp(patch[0].pos, patch[1].pos, uv.x);
    float2 bottom = lerp(patch[2].pos, patch[3].pos, uv.x);
    float2 pos = lerp(top, bottom, uv.y);
    pos.y += 0.4 * uv.x * (1 - uv.x) * (1 - uv.y);
    DSOut o;
    o.pos = float4(pos, 0.5, 1);
    o.colour = c.colour;
    return o;
}
