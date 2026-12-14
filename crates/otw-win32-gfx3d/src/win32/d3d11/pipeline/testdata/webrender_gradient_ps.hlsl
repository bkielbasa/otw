// A WebRender gradient pixel shader as Firefox 161's ANGLE hands it to
// D3DCompile (kept by OTW_DUMP_HLSL; WebRender is MPL-2.0).
// entry main, target ps_5_0
// define ANGLE_ENABLE_LOOP_FLATTEN=1
struct PS_INPUT
{
    float4 dx_Position : SV_Position;
    float4 gl_Position : TEXCOORD10;
    float4 gl_FragCoord : TEXCOORD11;
    nointerpolation float4 v0 : TEXCOORD0;
    nointerpolation float4 v1 : TEXCOORD1;
    nointerpolation int4 v2 : TEXCOORD2;
    nointerpolation int4 v3 : TEXCOORD3;
    float4 v4 : TEXCOORD4;
    nointerpolation float4 v5 : TEXCOORD5;
    nointerpolation float4 v6 : TEXCOORD6;
    nointerpolation float4 v7 : TEXCOORD7;
    nointerpolation float4 v8 : TEXCOORD8;
    float2 v9 : TEXCOORD9;
};

#pragma warning( disable: 3081 3556 3557 3571 )
float float_ctor(bool x0)
{
    return float(x0);
}
float float_ctor_int(int x0)
{
    return float(x0);
}
float2 vec2_ctor(float x0, float x1)
{
    return float2(x0, x1);
}
float4 vec4_ctor_int(float x0, float x1, float x2, int x3)
{
    return float4(x0, x1, x2, x3);
}
int2 ivec2_ctor(float2 x0)
{
    return int2(x0);
}
int2 ivec2_ctor_uint_uint(uint x0, uint x1)
{
    return int2(x0, x1);
}
uint uint_ctor_int(int x0)
{
    return uint(x0);
}
// Uniforms

static const uint _usGpuBufferF = 0;
static const uint _usDither = 1;
uniform Texture2D<float4> textures2D[2] : register(t0);
uniform SamplerState samplers2D[2] : register(s0);

// Assignment functions

void angle_assign_2_float4(out float4 a[2], float4 b[2])
{
    for (int i = 0; i < 2; ++i)
    {
        (a[i] = b[i]);
    }
}


// Array constructor functions

void angle_construct_into_2_float4(out float4 a[2], float4 b0, float4 b1)
{
    (a[0] = b0);
    (a[1] = b1);
}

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
static nointerpolation int4 _uv_gradient_header = {0, 0, 0, 0};
static  float4 _uv_interpolated_data = {0, 0, 0, 0};
static nointerpolation float4 _uv_flat_data = {0, 0, 0, 0};
static nointerpolation float4 _uv_stop_offsets = {0, 0, 0, 0};
static nointerpolation float4 _uv_color0 = {0, 0, 0, 0};
static nointerpolation float4 _uv_color1 = {0, 0, 0, 0};

static float4 out_oFragColor = {0, 0, 0, 0};
static float4 gl_FragCoord = float4(0, 0, 0, 0);

cbuffer DriverConstants : register(b1)
{
    float4 dx_ViewCoords : packoffset(c1);
    float2 dx_FragCoordOffset : packoffset(c3);
    float3 dx_DepthFront : packoffset(c2);
    float2 dx_ViewScale : packoffset(c3.z);
    uint dx_Misc : packoffset(c2.w);
    struct SamplerMetadata
    {
        int baseLevel;
        int wrapModes;
        int2 padding;
        int4 intBorderColor;
    };
    SamplerMetadata samplerMetadata[2] : packoffset(c4);
};

float4 gl_texture2DFetch(uint samplerIndex, int2 t, int mip)
{
    return textures2D[samplerIndex].Load(int3(t.x, t.y, mip));
}

#define GL_USES_FRAG_COORD
float2 f_compute_aa_range_xy(in float2 _tposition_3010)
{
return fwidth(_tposition_3010);
}
float f_distance_aa_xy(in float2 _taa_range_3015, in float2 _tsigned_distance_3016)
{
float2 _tdist_3017 = (_tsigned_distance_3016 / _taa_range_3015);
return clamp((0.5 - max(_tdist_3017.x, _tdist_3017.y)), 0.0, 1.0);
}
float2 f_signed_distance_rect_xy(in float2 _tpos_3033, in float2 _tp0_3034, in float2 _tp1_3035)
{
return max((_tp0_3034 - _tpos_3033), (_tpos_3033 - _tp1_3035));
}
float f_rectangle_aa_fragment(in float2 _tlocal_pos_3056)
{
float2 _td_3057 = f_signed_distance_rect_xy(_tlocal_pos_3056, _uvTransformBounds.xy, _uvTransformBounds.zw);
float2 _taa_range_3058 = f_compute_aa_range_xy(_tlocal_pos_3056);
return f_distance_aa_xy(_taa_range_3058, _td_3057);
}
int2 f_get_gpu_buffer_uv_int(in int _taddress_3064)
{
return ivec2_ctor_uint_uint((uint_ctor_int(_taddress_3064) % 1024), (uint_ctor_int(_taddress_3064) / 1024));
}
void f_fetch_from_gpu_buffer_2f_direct_int2(in int2 _tuv_3066, inout float4 angle_return[2])
{
float4 sc66[2] = {0, 0, 0, 0, 0, 0, 0, 0};
angle_construct_into_2_float4(sc66, gl_texture2DFetch(_usGpuBufferF, (_tuv_3066 + int2(0, 0)), 0), gl_texture2DFetch(_usGpuBufferF, (_tuv_3066 + int2(1, 0)), 0));
angle_assign_2_float4(angle_return, sc66);
return;
}
float4 f_fetch_from_gpu_buffer_1f_int(in int _taddress_3076)
{
int2 _tuv_3077 = f_get_gpu_buffer_uv_int(_taddress_3076);
return gl_texture2DFetch(_usGpuBufferF, _tuv_3077, 0);
}
void f_fetch_from_gpu_buffer_2f_int(in int _taddress_3079, inout float4 angle_return[2])
{
int2 _tuv_3080 = f_get_gpu_buffer_uv_int(_taddress_3079);
float4 sc67[2] = {0, 0, 0, 0, 0, 0, 0, 0};
f_fetch_from_gpu_buffer_2f_direct_int2(_tuv_3080, sc67);
angle_assign_2_float4(angle_return, sc67);
return;
}
float4 f_pattern_fragment_float4(in float4 _tcolor_3167);
;
float f_antialiasing_fragment()
{
float _talpha_3104 = {1.0};
if ((_uv_flags.w != 0))
{
(_talpha_3104 = f_rectangle_aa_fragment(_uvLocalPos));
}
return _talpha_3104;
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
    float rhw = 1.0 / input.gl_FragCoord.w;
    gl_FragCoord.x = input.dx_Position.x - dx_FragCoordOffset.x;
    gl_FragCoord.y = input.dx_Position.y - dx_FragCoordOffset.y;
    gl_FragCoord.z = input.dx_Position.z;
    gl_FragCoord.w = rhw;
    _uvTransformBounds = input.v0;
    _uv_color = input.v1;
    _uv_flags = input.v2;
    _uv_gradient_header = input.v3;
    _uv_interpolated_data = input.v4;
    _uv_flat_data = input.v5;
    _uv_stop_offsets = input.v6;
    _uv_color0 = input.v7;
    _uv_color1 = input.v8;
    _uvLocalPos = input.v9.xy;

float4 _tbase_color_3106 = _uv_color;
(_tbase_color_3106 *= f_antialiasing_fragment());
float4 _toutput_color_3107 = f_pattern_fragment_float4(_tbase_color_3106);
if ((_uv_flags.z != 0))
{
(_toutput_color_3107 = _toutput_color_3107.xxxx);
}
(out_oFragColor = _toutput_color_3107);
return generateOutput();
}
float4 f_dither_float4(in float4 _tcolor_3110)
{
int2 _tpos_3112 = (ivec2_ctor(gl_FragCoord.xy) & int2(7, 7));
float _tnoise_normalized_3113 = ((gl_texture2DFetch(_usDither, _tpos_3112, 0).x * 255.0) / 64.0);
float _tnoise_3114 = (((_tnoise_normalized_3113 - 0.5) / 256.0) * 0.870000005);
return (_tcolor_3110 + vec4_ctor_int(_tnoise_3114, _tnoise_3114, _tnoise_3114, 0));
}
float f_approx_atan2(in float _ty_3122, in float _tx_3123)
{
float2 _ta_3124 = abs(vec2_ctor(_tx_3123, _ty_3122));
float _tslope_3125 = (min(_ta_3124.x, _ta_3124.y) / max(_ta_3124.x, _ta_3124.y));
float _ts2_3126 = (_tslope_3125 * _tslope_3125);
float _tr_3127 = (((((((-0.0464964733 * _ts2_3126) + 0.159314215) * _ts2_3126) - 0.327622771) * _ts2_3126) * _tslope_3125) + _tslope_3125);
(_tr_3127 = lerp(_tr_3127, (1.57079637 - _tr_3127), float_ctor((_ta_3124.y > _ta_3124.x))));
(_tr_3127 = lerp(_tr_3127, (3.14159274 - _tr_3127), float_ctor((_tx_3123 < 0.0))));
float sc65 = {0};
if ((_ty_3122 < 0.0))
{
(sc65 = (-_tr_3127));
}
else
{
(sc65 = _tr_3127);
}
(_tr_3127 = sc65);
return _tr_3127;
}
float f_apply_extend_mode(in float _toffset_3129)
{
float _tmode_3130 = float_ctor_int(_uv_gradient_header.z);
(_toffset_3129 -= (floor(_toffset_3129) * _tmode_3130));
return _toffset_3129;
}
float4 f_sample_gradient_stops_tree(in float _toffset_3132)
{
int _tcount_3133 = _uv_gradient_header.y;
int _tcolors_addr_3134 = _uv_gradient_header.w;
int _tlevel_base_addr_3135 = (_tcolors_addr_3134 + _tcount_3133);
int _tlevel_stride_3136 = {1};
int _toffset_in_level_3137 = {0};
int _tindex_3138 = {0};
int _tindex_stride_3139 = {1};
{ for(; ((_tindex_stride_3139 * 5) <= _tcount_3133); )
{
(_tindex_stride_3139 *= 5);
}
}
float _tprev_offset_3140 = {1.0};
float _tnext_offset_3141 = {0.0};
float4 _tcurrent_stops_3142 = _uv_stop_offsets;
{ for(; (_tindex_stride_3139 > 0); )
{
int _tnext_partition_3143 = {4};
if ((_tcurrent_stops_3142.x > _toffset_3132))
{
(_tnext_partition_3143 = 0);
(_tnext_offset_3141 = _tcurrent_stops_3142.x);
}
else
{
if ((_tcurrent_stops_3142.y > _toffset_3132))
{
(_tnext_partition_3143 = 1);
(_tprev_offset_3140 = _tcurrent_stops_3142.x);
(_tnext_offset_3141 = _tcurrent_stops_3142.y);
}
else
{
if ((_tcurrent_stops_3142.z > _toffset_3132))
{
(_tnext_partition_3143 = 2);
(_tprev_offset_3140 = _tcurrent_stops_3142.y);
(_tnext_offset_3141 = _tcurrent_stops_3142.z);
}
else
{
if ((_tcurrent_stops_3142.w > _toffset_3132))
{
(_tnext_partition_3143 = 3);
(_tprev_offset_3140 = _tcurrent_stops_3142.z);
(_tnext_offset_3141 = _tcurrent_stops_3142.w);
}
else
{
(_tprev_offset_3140 = _tcurrent_stops_3142.w);
}
}
}
}
(_tindex_3138 += (_tnext_partition_3143 * _tindex_stride_3139));
if ((_tindex_stride_3139 == 1))
{
break;
}
(_tindex_stride_3139 /= 5);
(_tlevel_base_addr_3135 += _tlevel_stride_3136);
(_tlevel_stride_3136 *= 5);
(_toffset_in_level_3137 = ((_toffset_in_level_3137 * 5) + _tnext_partition_3143));
(_tcurrent_stops_3142 = f_fetch_from_gpu_buffer_1f_int((_tlevel_base_addr_3135 + _toffset_in_level_3137)));
}
}
float _td_3144 = (_tnext_offset_3141 - _tprev_offset_3140);
float _tfactor_3145 = {0.0};
if ((_tindex_3138 >= _tcount_3133))
{
(_tfactor_3145 = 1.0);
}
else
{
if ((_td_3144 > 0.0))
{
(_tfactor_3145 = clamp(((_toffset_3132 - _tprev_offset_3140) / _td_3144), 0.0, 1.0));
}
}
if ((_tindex_3138 < 1))
{
(_tindex_3138 = 1);
}
else
{
if ((_tindex_3138 > (_tcount_3133 - 1)))
{
(_tindex_3138 = (_tcount_3133 - 1));
}
}
int _tcolor_pair_address_3146 = ((_tcolors_addr_3134 + _tindex_3138) - 1);
float4 _tcolor_pair_3147[2] = {0, 0, 0, 0, 0, 0, 0, 0};
f_fetch_from_gpu_buffer_2f_int(_tcolor_pair_address_3146, _tcolor_pair_3147);
return lerp(_tcolor_pair_3147[0], _tcolor_pair_3147[1], _tfactor_3145);
}
float4 f_sample_gradient_stops_fast(in float _toffset_3149)
{
float _td_3150 = (_uv_stop_offsets.y - _uv_stop_offsets.x);
float _tfactor_3151 = {0.0};
if ((_toffset_3149 < _uv_stop_offsets.x))
{
(_tfactor_3151 = 0.0);
(_td_3150 = 1.0);
}
else
{
if ((_toffset_3149 > _uv_stop_offsets.y))
{
(_tfactor_3151 = 1.0);
(_td_3150 = 1.0);
}
else
{
if ((_td_3150 > 0.0))
{
(_tfactor_3151 = clamp(((_toffset_3149 - _uv_stop_offsets.x) / _td_3150), 0.0, 1.0));
}
}
}
return lerp(_uv_color0, _uv_color1, _tfactor_3151);
}
float f_linear_gradient_fragment()
{
float2 _tpos_3153 = _uv_interpolated_data.xy;
float2 _tscale_dir_3154 = _uv_flat_data.xy;
float _tstart_offset_3155 = _uv_flat_data.z;
float _toffset_3156 = (dot(_tpos_3153, _tscale_dir_3154) - _tstart_offset_3155);
return (_toffset_3156 + 9.99999997e-07);
}
float f_radial_gradient_fragment()
{
float2 _tpos_3158 = _uv_interpolated_data.xy;
float _tstart_radius_3159 = _uv_flat_data.x;
return (length(_tpos_3158) - _tstart_radius_3159);
}
float f_conic_gradient_fragment()
{
float2 _tcurrent_dir_3161 = _uv_interpolated_data.xy;
float _tstart_offset_3162 = _uv_interpolated_data.z;
float _toffset_scale_3163 = _uv_interpolated_data.w;
float _tangle_3164 = _uv_flat_data.x;
float _tcurrent_angle_3165 = (f_approx_atan2(_tcurrent_dir_3161.y, _tcurrent_dir_3161.x) + _tangle_3164);
return ((frac((_tcurrent_angle_3165 / 6.28318548)) * _toffset_scale_3163) - _tstart_offset_3162);
}
float4 f_pattern_fragment_float4(in float4 _tcolor_3167)
{
float _toffset_3168 = {0.0};
switch (_uv_gradient_header.x) {
case (0):
{
(_toffset_3168 = f_linear_gradient_fragment());
break;
}
case (1):
{
(_toffset_3168 = f_radial_gradient_fragment());
break;
}
case (2):
{
(_toffset_3168 = f_conic_gradient_fragment());
break;
}
default:
{
break;
}
}
(_toffset_3168 = f_apply_extend_mode(_toffset_3168));
int _tstop_count_3169 = _uv_gradient_header.y;
float4 _tstop_color_3170 = {0, 0, 0, 0};
if ((_tstop_count_3169 <= 2))
{
(_tstop_color_3170 = f_sample_gradient_stops_fast(_toffset_3168));
}
else
{
(_tstop_color_3170 = f_sample_gradient_stops_tree(_toffset_3168));
}
(_tstop_color_3170.xyz *= lerp(1.0, _tstop_color_3170.w, _uv_flat_data.w));
return f_dither_float4((_tcolor_3167 * _tstop_color_3170));
}
