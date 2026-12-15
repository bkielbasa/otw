// ps_5_0: a class that implements two interfaces, an interface in a struct-free global array of one (#418)
interface IScale
{
    float Scale(float x);
};

interface IOffset
{
    float Offset(float x);
};

class Affine : IScale, IOffset
{
    float a;
    float b;
    float Scale(float x) { return a * x; }
    float Offset(float x) { return x + b; }
};

class Twice : IScale
{
    float Scale(float x) { return 2 * x; }
};

Affine g_affine;
Twice g_twice;
IScale g_scale;
IOffset g_offset;

float4 main(float x : TEXCOORD) : SV_Target
{
    return g_offset.Offset(g_scale.Scale(x)).xxxx;
}
