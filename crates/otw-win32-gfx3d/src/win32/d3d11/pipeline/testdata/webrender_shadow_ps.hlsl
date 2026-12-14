// A WebRender box-shadow pixel shader as Firefox 161's ANGLE hands it to
// D3DCompile (kept by OTW_DUMP_HLSL; WebRender is MPL-2.0).
// entry main, target ps_5_0
// define ANGLE_ENABLE_LOOP_FLATTEN=1
struct PS_INPUT
{
    float4 dx_Position : SV_Position;
    float4 gl_Position : TEXCOORD13;
    nointerpolation float4 v0 : TEXCOORD0;
    nointerpolation float4 v1 : TEXCOORD1;
    nointerpolation int4 v2 : TEXCOORD2;
    float4 v3 : TEXCOORD3;
    nointerpolation float4 v4 : TEXCOORD4;
    nointerpolation float4 v5 : TEXCOORD5;
    nointerpolation float4 v6 : TEXCOORD6;
    nointerpolation float4 v7 : TEXCOORD7;
    nointerpolation float4 v8 : TEXCOORD8;
    nointerpolation float4 v9 : TEXCOORD9;
    nointerpolation float4 v10 : TEXCOORD10;
    nointerpolation float4 v11 : TEXCOORD11;
    float2 v12 : TEXCOORD12;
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
static  float4 _uv_shadow_pos_local_pos = {0, 0, 0, 0};
static nointerpolation float4 _uv_uv_scale_inset = {0, 0, 0, 0};
static nointerpolation float4 _uv_edge = {0, 0, 0, 0};
static nointerpolation float4 _uv_uv_rect = {0, 0, 0, 0};
static nointerpolation float4 _uv_uv_bounds = {0, 0, 0, 0};
static nointerpolation float4 _uvElemCenter_Radius_TL = {0, 0, 0, 0};
static nointerpolation float4 _uvElemCenter_Radius_TR = {0, 0, 0, 0};
static nointerpolation float4 _uvElemCenter_Radius_BR = {0, 0, 0, 0};
static nointerpolation float4 _uvElemCenter_Radius_BL = {0, 0, 0, 0};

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
    _uv_shadow_pos_local_pos = input.v3;
    _uv_uv_scale_inset = input.v4;
    _uv_edge = input.v5;
    _uv_uv_rect = input.v6;
    _uv_uv_bounds = input.v7;
    _uvElemCenter_Radius_TL = input.v8;
    _uvElemCenter_Radius_TR = input.v9;
    _uvElemCenter_Radius_BR = input.v10;
    _uvElemCenter_Radius_BL = input.v11;
    _uvLocalPos = input.v12.xy;

float4 _toutput_color_1_3017 = {0, 0, 0, 0};
float4 _tbase_color_2_3018 = {0, 0, 0, 0};
(_tbase_color_2_3018 = _uv_color);
float _talpha_3_3019 = {0};
(_talpha_3_3019 = 1.0);
if ((_uv_flags.w != 0))
{
float2 _ttmpvar_4_3020 = {0, 0};
(_ttmpvar_4_3020 = (max((_uvTransformBounds.xy - _uvLocalPos), (_uvLocalPos - _uvTransformBounds.zw)) / (abs(ddx(_uvLocalPos)) + abs(ddy(_uvLocalPos)))));
(_talpha_3_3019 = min(max((0.5 - max(_ttmpvar_4_3020.x, _ttmpvar_4_3020.y)), 0.0), 1.0));
}
(_tbase_color_2_3018 = (_uv_color * _talpha_3_3019));
float4 _ttmpvar_5_3021 = {0, 0, 0, 0};
float _taa_range_6_3022 = {0};
float _talpha_7_3023 = {0};
float2 _tuv_8_3024 = {0, 0};
float2 _ttmpvar_9_3025 = {0, 0};
(_ttmpvar_9_3025 = (_uv_shadow_pos_local_pos.xy * _uv_uv_scale_inset.xy));
(_tuv_8_3024 = (min(max(_ttmpvar_9_3025, float2(0.0, 0.0)), _uv_edge.xy) + max(float2(0.0, 0.0), (_ttmpvar_9_3025 - _uv_edge.zw))));
float2 _ttmpvar_10_3026 = {0, 0};
(_ttmpvar_10_3026 = min(max(lerp(_uv_uv_rect.xy, _uv_uv_rect.zw, _tuv_8_3024), _uv_uv_bounds.xy), _uv_uv_bounds.zw));
(_tuv_8_3024 = _ttmpvar_10_3026);
float4 _ttmpvar_11_3027 = {0, 0, 0, 0};
(_ttmpvar_11_3027 = gl_texture2D(_usColor0, _ttmpvar_10_3026));
(_talpha_7_3023 = lerp(_ttmpvar_11_3027.x, (1.0 - _ttmpvar_11_3027.x), _uv_uv_scale_inset.z));
float2 _ttmpvar_12_3028 = {0, 0};
(_ttmpvar_12_3028 = (abs(ddx(_uv_shadow_pos_local_pos.zw)) + abs(ddy(_uv_shadow_pos_local_pos.zw))));
(_taa_range_6_3022 = rsqrt((0.5 * dot(_ttmpvar_12_3028, _ttmpvar_12_3028))));
float2 _ttmpvar_13_3029 = {0, 0};
(_ttmpvar_13_3029 = _uvElemCenter_Radius_TL.xy);
float2 _ttmpvar_14_3030 = {0, 0};
(_ttmpvar_14_3030 = _uvElemCenter_Radius_TR.xy);
float2 _ttmpvar_15_3031 = {0, 0};
(_ttmpvar_15_3031 = _uvElemCenter_Radius_BR.xy);
float2 _ttmpvar_16_3032 = {0, 0};
(_ttmpvar_16_3032 = _uvElemCenter_Radius_BL.xy);
float2 _ttmpvar_17_3033 = {0, 0};
(_ttmpvar_17_3033 = (-_uvElemCenter_Radius_TL.wz));
float2 _ttmpvar_18_3034 = {0, 0};
(_ttmpvar_18_3034.x = _uvElemCenter_Radius_TR.w);
(_ttmpvar_18_3034.y = (-_uvElemCenter_Radius_TR.z));
float2 _ttmpvar_19_3035 = {0, 0};
(_ttmpvar_19_3035.x = (-_uvElemCenter_Radius_BL.w));
(_ttmpvar_19_3035.y = _uvElemCenter_Radius_BL.z);
float2 _ttmpvar_20_3036 = {0, 0};
(_ttmpvar_20_3036.x = (_uvElemCenter_Radius_TL.x - _uvElemCenter_Radius_TL.z));
(_ttmpvar_20_3036.y = _ttmpvar_13_3029.y);
float _ttmpvar_21_3037 = {0};
(_ttmpvar_21_3037 = dot(_ttmpvar_17_3033, _ttmpvar_20_3036));
float2 _ttmpvar_22_3038 = {0, 0};
(_ttmpvar_22_3038.x = _ttmpvar_14_3030.x);
(_ttmpvar_22_3038.y = (_uvElemCenter_Radius_TR.y - _uvElemCenter_Radius_TR.w));
float _ttmpvar_23_3039 = {0};
(_ttmpvar_23_3039 = dot(_ttmpvar_18_3034, _ttmpvar_22_3038));
float2 _ttmpvar_24_3040 = {0, 0};
(_ttmpvar_24_3040.x = (_uvElemCenter_Radius_BR.x + _uvElemCenter_Radius_BR.z));
(_ttmpvar_24_3040.y = _ttmpvar_15_3031.y);
float _ttmpvar_25_3041 = {0};
(_ttmpvar_25_3041 = dot(_uvElemCenter_Radius_BR.wz, _ttmpvar_24_3040));
float2 _ttmpvar_26_3042 = {0, 0};
(_ttmpvar_26_3042.x = _ttmpvar_16_3032.x);
(_ttmpvar_26_3042.y = (_uvElemCenter_Radius_BL.y + _uvElemCenter_Radius_BL.w));
float _ttmpvar_27_3043 = {0};
(_ttmpvar_27_3043 = dot(_ttmpvar_19_3035, _ttmpvar_26_3042));
float4 _ttmpvar_28_3044 = {0, 0, 0, 0};
(_ttmpvar_28_3044.xy = (_uvElemCenter_Radius_TL.xy - _uvElemCenter_Radius_TL.zw));
(_ttmpvar_28_3044.zw = (_uvElemCenter_Radius_BR.xy + _uvElemCenter_Radius_BR.zw));
float4 _ttmpvar_29_3045 = {0, 0, 0, 0};
(_ttmpvar_29_3045.xy = _ttmpvar_13_3029);
(_ttmpvar_29_3045.zw = (1.0 / max((_uvElemCenter_Radius_TL.zw * _uvElemCenter_Radius_TL.zw), 9.99999997e-07)));
float4 _ttmpvar_30_3046 = {0, 0, 0, 0};
(_ttmpvar_30_3046.xy = _ttmpvar_14_3030);
(_ttmpvar_30_3046.zw = (1.0 / max((_uvElemCenter_Radius_TR.zw * _uvElemCenter_Radius_TR.zw), 9.99999997e-07)));
float4 _ttmpvar_31_3047 = {0, 0, 0, 0};
(_ttmpvar_31_3047.xy = _ttmpvar_15_3031);
(_ttmpvar_31_3047.zw = (1.0 / max((_uvElemCenter_Radius_BR.zw * _uvElemCenter_Radius_BR.zw), 9.99999997e-07)));
float4 _ttmpvar_32_3048 = {0, 0, 0, 0};
(_ttmpvar_32_3048.xy = _ttmpvar_16_3032);
(_ttmpvar_32_3048.zw = (1.0 / max((_uvElemCenter_Radius_BL.zw * _uvElemCenter_Radius_BL.zw), 9.99999997e-07)));
float4 _ttmpvar_33_3049 = {0, 0, 0, 0};
(_ttmpvar_33_3049.zw = _ttmpvar_29_3045.zw);
float4 _ttmpvar_34_3050 = {0, 0, 0, 0};
(_ttmpvar_34_3050.zw = _ttmpvar_30_3046.zw);
float4 _ttmpvar_35_3051 = {0, 0, 0, 0};
(_ttmpvar_35_3051.zw = _ttmpvar_31_3047.zw);
float4 _ttmpvar_36_3052 = {0, 0, 0, 0};
(_ttmpvar_36_3052.zw = _ttmpvar_32_3048.zw);
float4 _tcorner_37_3053 = {0, 0, 0, 0};
(_tcorner_37_3053 = float4(9.99999997e-07, 9.99999997e-07, 1.0, 1.0));
(_ttmpvar_33_3049.xy = (_uvElemCenter_Radius_TL.xy - _uv_shadow_pos_local_pos.zw));
(_ttmpvar_34_3050.xy = ((_uvElemCenter_Radius_TR.xy - _uv_shadow_pos_local_pos.zw) * float2(-1.0, 1.0)));
(_ttmpvar_35_3051.xy = (_uv_shadow_pos_local_pos.zw - _uvElemCenter_Radius_BR.xy));
(_ttmpvar_36_3052.xy = ((_uvElemCenter_Radius_BL.xy - _uv_shadow_pos_local_pos.zw) * float2(1.0, -1.0)));
float _ttmpvar_38_3054 = {0};
(_ttmpvar_38_3054 = dot(_uv_shadow_pos_local_pos.zw, _ttmpvar_17_3033));
if ((_ttmpvar_21_3037 < _ttmpvar_38_3054))
{
(_tcorner_37_3053 = _ttmpvar_33_3049);
}
float _ttmpvar_39_3055 = {0};
(_ttmpvar_39_3055 = dot(_uv_shadow_pos_local_pos.zw, _ttmpvar_18_3034));
if ((_ttmpvar_23_3039 < _ttmpvar_39_3055))
{
(_tcorner_37_3053 = _ttmpvar_34_3050);
}
float _ttmpvar_40_3056 = {0};
(_ttmpvar_40_3056 = dot(_uv_shadow_pos_local_pos.zw, _uvElemCenter_Radius_BR.wz));
if ((_ttmpvar_25_3041 < _ttmpvar_40_3056))
{
(_tcorner_37_3053 = _ttmpvar_35_3051);
}
float _ttmpvar_41_3057 = {0};
(_ttmpvar_41_3057 = dot(_uv_shadow_pos_local_pos.zw, _ttmpvar_19_3035));
if ((_ttmpvar_27_3043 < _ttmpvar_41_3057))
{
(_tcorner_37_3053 = _ttmpvar_36_3052);
}
float2 _ttmpvar_42_3058 = {0, 0};
(_ttmpvar_42_3058 = (_tcorner_37_3053.xy * _tcorner_37_3053.zw));
float2 _ttmpvar_43_3059 = {0, 0};
(_ttmpvar_43_3059 = (2.0 * _ttmpvar_42_3058));
float2 _ttmpvar_44_3060 = {0, 0};
(_ttmpvar_44_3060 = max((_ttmpvar_28_3044.xy - _uv_shadow_pos_local_pos.zw), (_uv_shadow_pos_local_pos.zw - _ttmpvar_28_3044.zw)));
float _ttmpvar_45_3061 = {0};
(_ttmpvar_45_3061 = max(((dot(_tcorner_37_3053.xy, _ttmpvar_42_3058) - 1.0) * rsqrt(dot(_ttmpvar_43_3059, _ttmpvar_43_3059))), max(_ttmpvar_44_3060.x, _ttmpvar_44_3060.y)));
(_ttmpvar_5_3021 = ((_tbase_color_2_3018 * _talpha_7_3023) * min(max((0.5 - (lerp((-_ttmpvar_45_3061), _ttmpvar_45_3061, _uv_uv_scale_inset.z) * _taa_range_6_3022)), 0.0), 1.0)));
(_toutput_color_1_3017 = _ttmpvar_5_3021);
if ((_uv_flags.z != 0))
{
(_toutput_color_1_3017 = _ttmpvar_5_3021.xxxx);
}
(out_oFragColor = _toutput_color_1_3017);
return generateOutput();
}
