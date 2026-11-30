// ps_4_0: float arithmetic.
float4 main(float4 pos : SV_Position, float4 a : A) : SV_Target
{
    float4 r;
    r.x = sin(a.x) + cos(a.y);
    r.y = exp2(a.z) + log2(a.w) + frac(a.x);
    r.z = round(a.y) + floor(a.z) + ceil(a.w) + trunc(-a.x);
    r.w = rsqrt(a.w) + sqrt(a.z) + saturate(a.x * 3) + (a.x > a.y ? 5 : 7) + max(a.x, a.y)
        + min(a.z, a.w) + abs(-a.x) + dot(a.xyz, a.yzw) + a.x / a.w;
    return r;
}
