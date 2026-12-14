// cs_5_0: D3D11CS's compute shader: 8x8 groups paint a texture (red from group-shared memory after a barrier, green a checkerboard of the groups) and count their threads with atomics.
RWTexture2D<float4> image : register(u0);
RWStructuredBuffer<uint> counts : register(u1);
cbuffer Size : register(b0)
{
    uint2 size;
};
groupshared uint reds[8];

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID, uint3 local : SV_GroupThreadID, uint3 group : SV_GroupID, uint index : SV_GroupIndex)
{
    // One row writes what all of them read.
    if (local.y == 0)
        reds[local.x] = local.x * 32;
    GroupMemoryBarrierWithGroupSync();
    if (id.x < size.x && id.y < size.y)
        image[id.xy] = float4(reds[7 - local.x] / 255.0, (group.x + group.y) & 1, 0.5, 1);
    InterlockedAdd(counts[0], 1);
    // The last thread of each group: the largest group number plus one.
    if (index == 63)
        InterlockedMax(counts[1], group.x + group.y * 64 + 1);
}
