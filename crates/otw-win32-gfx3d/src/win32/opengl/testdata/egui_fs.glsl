#version 330 core
struct VertexOutput {
    vec2 tex_coord;
    vec4 color;
    vec4 position;
};
struct Locals {
    vec2 screen_size;
    uint dithering;
    uint predictable_texture_filtering;
};
const uint TEX_FLAG_NEAREST = 1u;
const uint WRAP_MODE_CLAMP_TO_EDGE = 0u;
const uint WRAP_MODE_REPEAT = 1u;
const uint WRAP_MODE_MIRRORED_REPEAT = 2u;

layout(std140) uniform Locals_block_0Fragment { Locals _group_0_binding_0_fs; };

uniform sampler2D _group_1_binding_0_fs;

layout(std140) uniform type_7_block_1Fragment { uvec4 _group_1_binding_2_fs; };

smooth in vec2 _vs2fs_location0;
smooth in vec4 _vs2fs_location1;
layout(location = 0) out vec4 _fs2p_location0;

float interleaved_gradient_noise(vec2 n) {
    float f = ((0.06711056 * n.x) + (0.00583715 * n.y));
    return fract((52.982918 * fract(f)));
}

vec3 dither_interleaved(vec3 rgb, float levels, vec4 frag_coord) {
    float noise = 0.0;
    float _e4 = interleaved_gradient_noise(frag_coord.xy);
    noise = _e4;
    float _e6 = noise;
    noise = ((_e6 - 0.5) * 0.95);
    float _e11 = noise;
    return (rgb + vec3((_e11 / (levels - 1.0))));
}

ivec2 wrap_texel_coord(ivec2 coord, ivec2 texture_size) {
    uint _e4 = _group_1_binding_2_fs.x;
    uint wrap_mode = (_e4 >> 1u);
    if ((wrap_mode == WRAP_MODE_REPEAT)) {
        return (((coord % texture_size) + texture_size) % texture_size);
    } else {
        if ((wrap_mode == WRAP_MODE_MIRRORED_REPEAT)) {
            ivec2 period = (2 * texture_size);
            ivec2 phase = (((coord % period) + period) % period);
            return min(phase, ((period - ivec2(1, 1)) - phase));
        } else {
            return min(max(coord, ivec2(0, 0)), (texture_size - ivec2(1, 1)));
        }
    }
}

vec4 sample_texture(VertexOutput in_1) {
    uint _e3 = _group_0_binding_0_fs.predictable_texture_filtering;
    if ((_e3 == 0u)) {
        vec4 _e9 = texture(_group_1_binding_0_fs, vec2(in_1.tex_coord));
        return _e9;
    } else {
        ivec2 texture_size_1 = ivec2(uvec2(textureSize(_group_1_binding_0_fs, 0).xy));
        vec2 texture_size_f = vec2(texture_size_1);
        uint _e17 = _group_1_binding_2_fs.x;
        if (((_e17 & TEX_FLAG_NEAREST) != 0u)) {
            ivec2 _e26 = wrap_texel_coord(ivec2(floor((in_1.tex_coord * texture_size_f))), texture_size_1);
            vec4 _e29 = texelFetch(_group_1_binding_0_fs, _e26, 0);
            return _e29;
        }
        vec2 pixel_coord = ((in_1.tex_coord * texture_size_f) - vec2(0.5));
        vec2 pixel_fract = fract(pixel_coord);
        ivec2 pixel_floor = ivec2(floor(pixel_coord));
        ivec2 _e42 = wrap_texel_coord((pixel_floor + ivec2(0, 0)), texture_size_1);
        ivec2 _e47 = wrap_texel_coord((pixel_floor + ivec2(1, 0)), texture_size_1);
        ivec2 _e52 = wrap_texel_coord((pixel_floor + ivec2(0, 1)), texture_size_1);
        ivec2 _e57 = wrap_texel_coord((pixel_floor + ivec2(1, 1)), texture_size_1);
        vec4 tl = texelFetch(_group_1_binding_0_fs, _e42, 0);
        vec4 tr = texelFetch(_group_1_binding_0_fs, _e47, 0);
        vec4 bl = texelFetch(_group_1_binding_0_fs, _e52, 0);
        vec4 br = texelFetch(_group_1_binding_0_fs, _e57, 0);
        vec4 top = mix(tl, tr, pixel_fract.x);
        vec4 bottom = mix(bl, br, pixel_fract.x);
        return mix(top, bottom, pixel_fract.y);
    }
}

void main() {
    VertexOutput in_ = VertexOutput(_vs2fs_location0, _vs2fs_location1, gl_FragCoord);
    vec4 out_color_gamma = vec4(0.0);
    vec4 _e1 = sample_texture(in_);
    out_color_gamma = (in_.color * _e1);
    uint _e7 = _group_0_binding_0_fs.dithering;
    if ((_e7 == 1u)) {
        vec4 _e10 = out_color_gamma;
        vec3 _e14 = dither_interleaved(_e10.xyz, 256.0, in_.position);
        float _e16 = out_color_gamma.w;
        out_color_gamma = vec4(_e14, _e16);
    }
    vec4 _e18 = out_color_gamma;
    _fs2p_location0 = _e18;
    return;
}
