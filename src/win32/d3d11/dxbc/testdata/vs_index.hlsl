// vs_4_0: an immediate constant buffer, an indexable temporary, relative
// constant buffer addressing and a switch.
cbuffer Palette : register(b0)
{
    float4 colors[8];
};

struct Out
{
    float4 pos : SV_Position;
    float4 c : COLOR;
    float4 t : TEX;
    float4 s : S;
};

static const float2 corners[4] = { { -1, -1 }, { 1, -1 }, { -1, 1 }, { 1, 1 } };

Out main(uint id : SV_VertexID, int k : K)
{
    Out o;
    o.pos = float4(corners[id & 3], 0, 1);
    o.c = colors[(id + k) & 7];
    float arr[6];
    [loop] for (int i = 0; i < 6; i++)
        arr[i] = i * k;
    o.t = float4(arr[id % 6], arr[(id + 1) % 6], 0, 0);
    [forcecase] switch (k)
    {
    case 0: o.s = 1; break;
    case 1: o.s = 2; break;
    default: o.s = 3; break;
    }
    return o;
}
