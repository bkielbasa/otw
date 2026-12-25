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

layout(std140) uniform Locals_block_0Vertex { Locals _group_0_binding_0_vs; };

layout(location = 0) in vec2 _p2vs_location0;
layout(location = 1) in vec2 _p2vs_location1;
layout(location = 2) in uint _p2vs_location2;
smooth out vec2 _vs2fs_location0;
smooth out vec4 _vs2fs_location1;

vec4 unpack_color(uint color) {
    return (vec4(float((color & 255u)), float(((color >> 8u) & 255u)), float(((color >> 16u) & 255u)), float(((color >> 24u) & 255u))) / vec4(255.0));
}

vec4 position_from_screen(vec2 screen_pos) {
    float _e7 = _group_0_binding_0_vs.screen_size.x;
    float _e17 = _group_0_binding_0_vs.screen_size.y;
    return vec4((((2.0 * screen_pos.x) / _e7) - 1.0), (1.0 - ((2.0 * screen_pos.y) / _e17)), 0.0, 1.0);
}

void main() {
    vec2 a_pos = _p2vs_location0;
    vec2 a_tex_coord = _p2vs_location1;
    uint a_color = _p2vs_location2;
    VertexOutput out_ = VertexOutput(vec2(0.0), vec4(0.0), vec4(0.0));
    out_.tex_coord = a_tex_coord;
    vec4 _e6 = unpack_color(a_color);
    out_.color = _e6;
    vec4 _e8 = position_from_screen(a_pos);
    out_.position = _e8;
    VertexOutput _e9 = out_;
    _vs2fs_location0 = _e9.tex_coord;
    _vs2fs_location1 = _e9.color;
    gl_Position = _e9.position;
    gl_Position.yz = vec2(-gl_Position.y, gl_Position.z * 2.0 - gl_Position.w);
    gl_PointSize = 1.0;
    return;
}
