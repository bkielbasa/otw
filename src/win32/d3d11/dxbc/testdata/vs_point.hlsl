// vs_4_0: D3D11GS's vertex shader: a point's centre and half size, passed on to the geometry shader.
struct VSIn { float2 center : POSITION; float2 size : SIZE; };
struct VSOut { float2 center : POSITION; float2 size : SIZE; };

VSOut main(VSIn i)
{
    VSOut o;
    o.center = i.center;
    o.size = i.size;
    return o;
}
