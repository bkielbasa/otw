// ps_4_0: screen-space derivatives: ddx and ddy of a computed value, and of a texture coordinate.
float4 main(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target
{
    float v = uv.x * uv.x;
    return float4(ddx(uv.x), ddy(uv.y), ddx(v), ddy(uv.x));
}
