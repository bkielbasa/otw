// ps_4_0: discard, a loop with a break, and if/else.
cbuffer C : register(b0)
{
    int count;
    float threshold;
};

float4 main(float4 pos : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    if (uv.x < threshold)
        discard;
    float acc = 0;
    [loop] for (int i = 0; i < count; i++)
    {
        acc += uv.y;
        if (acc > 10)
            break;
    }
    float4 r = float4(acc, 0, 0, 1);
    [branch] if (uv.y > 0.5)
        r.g = 1;
    else
        r.g = 0.25;
    return r;
}
