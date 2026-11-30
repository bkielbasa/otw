// ps_5_0: integer and bit operations.
struct In
{
    float4 pos : SV_Position;
    nointerpolation uint4 a : A;
    nointerpolation int2 b : B;
};

uint4 main(In i) : SV_Target
{
    uint4 r;
    r.x = countbits(i.a.x) + firstbithigh(i.a.y);
    r.y = (i.a.x ^ i.a.y) >> 2;
    r.z = (i.a.z << 3) + firstbitlow(i.a.z);
    r.w = (uint)(i.b.x * i.b.y + (i.b.x >> 1)) + i.a.w / 3 + i.a.w % 3;
    return r;
}
