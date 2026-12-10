// WebRender's brush_image pixel shader as Firefox 161's ANGLE hands it to
// D3DCompile (kept by OTW_DUMP_HLSL; WebRender is MPL-2.0).
// entry main, target ps_5_0
// define ANGLE_ENABLE_LOOP_FLATTEN=1
struct PS_INPUT
{
    float4 dx_Position : SV_Position;
    float4 gl_Position : TEXCOORD6;
    nointerpolation float4 v0 : TEXCOORD0;
    nointerpolation float4 v1 : TEXCOORD1;
    nointerpolation int4 v2 : TEXCOORD2;
    nointerpolation float4 v3 : TEXCOORD3;
    float2 v4 : TEXCOORD4;
    float2 v5 : TEXCOORD5;
};

#pragma warning( disable: 3081 3556 3557 3571 )
// Uniforms

static const uint _usColor0 = 0;
uniform Texture2D<float4> textures2D[1] : register(t0);
uniform SamplerState samplers2D[1] : register(s0);
#ifdef ANGLE_ENABLE_LOOP_FLATTEN
#define LOOP [loop]
#define FLATTEN [flatten]
#else
#define LOOP
#define FLATTEN
#endif
// Varyings
static nointerpolation float4 _uvTransformBounds = {0, 0, 0, 0};
static nointerpolation float4 _uv_color = {0, 0, 0, 0};
static nointerpolation int4 _uv_flags = {0, 0, 0, 0};
static  float2 _uvLocalPos = {0, 0};
static nointerpolation float4 _uv_uv0_sample_bounds = {0, 0, 0, 0};
static  float2 _uv_uv0 = {0, 0};

static float4 out_oFragColor = {0, 0, 0, 0};

cbuffer DriverConstants : register(b1)
{
    uint dx_Misc : packoffset(c2.w);
    struct SamplerMetadata
    {
        int baseLevel;
        int wrapModes;
        int2 padding;
        int4 intBorderColor;
    };
    SamplerMetadata samplerMetadata[1] : packoffset(c4);
};

float4 gl_texture2D(uint samplerIndex, float2 t)
{
    return textures2D[samplerIndex].Sample(samplers2D[samplerIndex], float2(t.x, t.y));
}

struct PS_OUTPUT
{
    float4 out_oFragColor : SV_TARGET0;
};

PS_OUTPUT generateOutput()
{
    PS_OUTPUT output;
    output.out_oFragColor = out_oFragColor;
    return output;
}


PS_OUTPUT main(PS_INPUT input){
    _uvTransformBounds = input.v0;
    _uv_color = input.v1;
    _uv_flags = input.v2;
    _uv_uv0_sample_bounds = input.v3;
    _uvLocalPos = input.v4.xy;
    _uv_uv0 = input.v5.xy;

float4 _toutput_color_1_3010 = {0, 0, 0, 0};
float4 _tbase_color_2_3011 = {0, 0, 0, 0};
(_tbase_color_2_3011 = _uv_color);
float _talpha_3_3012 = {0};
(_talpha_3_3012 = 1.0);
if ((_uv_flags.w != 0))
{
float2 _ttmpvar_4_3013 = {0, 0};
(_ttmpvar_4_3013 = (max((_uvTransformBounds.xy - _uvLocalPos), (_uvLocalPos - _uvTransformBounds.zw)) / (abs(ddx(_uvLocalPos)) + abs(ddy(_uvLocalPos)))));
(_talpha_3_3012 = min(max((0.5 - max(_ttmpvar_4_3013.x, _ttmpvar_4_3013.y)), 0.0), 1.0));
}
(_tbase_color_2_3011 = (_uv_color * _talpha_3_3012));
float4 _ttmpvar_5_3014 = {0, 0, 0, 0};
(_ttmpvar_5_3014 = _tbase_color_2_3011);
if ((_uv_flags.x != 0))
{
float4 _ttexel_6_3015 = {0, 0, 0, 0};
float4 _ttmpvar_7_3016 = {0, 0, 0, 0};
(_ttmpvar_7_3016 = gl_texture2D(_usColor0, min(max(_uv_uv0, _uv_uv0_sample_bounds.xy), _uv_uv0_sample_bounds.zw)));
(_ttexel_6_3015 = _ttmpvar_7_3016);
if ((_uv_flags.x == 2))
{
(_ttexel_6_3015 = _ttmpvar_7_3016.wwww);
}
(_ttmpvar_5_3014 = (_tbase_color_2_3011 * _ttexel_6_3015));
}
(_toutput_color_1_3010 = _ttmpvar_5_3014);
if ((_uv_flags.z != 0))
{
(_toutput_color_1_3010 = _ttmpvar_5_3014.xxxx);
}
(out_oFragColor = _toutput_color_1_3010);
return generateOutput();
}
