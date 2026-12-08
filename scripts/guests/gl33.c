/* GL33.EXE (64-bit) and GL3332.EXE (32-bit): an OpenGL 3.3 core-profile
 * program. It makes a context the way programs do on Windows: a legacy
 * one first, for wglGetProcAddress("wglCreateContextAttribsARB"), then a
 * 3.3 core one in its place. With GLSL 3.30 shaders, vertex array
 * objects, a vertex and an element buffer it draws into a framebuffer
 * object (a 64x64 texture and a depth renderbuffer): green, with a red
 * left half. Back on the window it draws that texture onto a quad on
 * the left, and a small blue square twice with one instanced draw
 * (gl_InstanceID moves the second). On the right, small squares check
 * multiple render targets, cube, 3D, array, float and integer textures,
 * a shared context, queries and mip levels (#155, below), and a row
 * for #175: glCopyTexSubImage3D into a 3D texture's slice and an
 * array's layer, and a multisample texture drawn into, read by
 * texelFetch of a sample and resolved by glBlitFramebuffer. A row for
 * #199 and #196: a triangle drawn into a renderbuffer of four samples a
 * pixel, whose edge resolves to the share of samples covered (half
 * green on the diagonal); the same with glSampleMaski letting one sample
 * in four through; a multisample texture averaged by a shader's own
 * texelFetch of each sample; and a square cut in half by
 * gl_ClipDistance. For #209, a framebuffer of four samples with a
 * stencil buffer of as many: a triangle marks the stencil, then a blue
 * square is drawn where it is marked, and its edge resolves half blue
 * (each sample's stencil value its own). It checks the frame with
 * glReadPixels and when its window is closed ends with the number of
 * checks that failed. */
#include "glext.h"

typedef HGLRC(WINAPI *CreateContextAttribs)(HDC, HGLRC, const int *);

static const char *vs_color =
    "#version 330 core\n"
    "layout(location = 0) in vec2 pos;\n"
    "layout(location = 1) in vec3 col;\n"
    "uniform vec2 offset;\n"
    "out vec3 v;\n"
    "void main() {\n"
    "    v = col;\n"
    "    gl_Position = vec4(pos + offset + vec2(float(gl_InstanceID) * 0.5, 0.0), 0.0, 1.0);\n"
    "}\n";
static const char *fs_color =
    "#version 330 core\n"
    "in vec3 v;\n"
    "out vec4 frag;\n"
    "void main() { frag = vec4(v, 1.0); }\n";

static const char *vs_texture =
    "#version 330 core\n"
    "layout(location = 0) in vec2 pos;\n"
    "out vec2 uv;\n"
    "void main() {\n"
    "    uv = pos * 0.5 + 0.5;\n"
    "    gl_Position = vec4(pos * 0.5 - vec2(0.5, 0.0), 0.0, 1.0);\n"
    "}\n";
static const char *fs_texture =
    "#version 330 core\n"
    "uniform sampler2D tex;\n"
    "in vec2 uv;\n"
    "out vec4 o;\n"
    "void main() { o = texture(tex, uv); }\n";

/* x, y, r, g, b. */
static const float red_half[20] = {
    -1, -1, 1, 0, 0, 0, -1, 1, 0, 0, 0, 1, 1, 0, 0, -1, 1, 1, 0, 0,
};
static const unsigned short indices[6] = {0, 1, 2, 2, 3, 0};
static const float whole[8] = {-1, -1, 1, -1, -1, 1, 1, 1};
static const float small[20] = {
    0, 0, 0, 0, 1, 0.2f, 0, 0, 0, 1, 0, 0.2f, 0, 0, 1, 0.2f, 0.2f, 0, 0, 1,
};

static unsigned p_color, p_texture, vao_red, vao_whole, vao_small, fbo, target;

static unsigned vertex_array(const float *data, int bytes, int colours) {
    unsigned vao, vbo;
    glGenVertexArrays(1, &vao);
    glBindVertexArray(vao);
    glGenBuffers(1, &vbo);
    glBindBuffer(GL_ARRAY_BUFFER, vbo);
    glBufferData(GL_ARRAY_BUFFER, bytes, data, GL_STATIC_DRAW);
    int stride = colours ? 20 : 8;
    glVertexAttribPointer(0, 2, GL_FLOAT, 0, stride, (void *)0);
    glEnableVertexAttribArray(0);
    if (colours) {
        glVertexAttribPointer(1, 3, GL_FLOAT, 0, stride, (void *)8);
        glEnableVertexAttribArray(1);
    }
    return vao;
}

/* ── #155: more render targets and texture kinds ─────────────────────
 * Small squares on the right of the window, each read back: the two
 * targets of a framebuffer drawn at once, a cube map by two directions,
 * a 3D texture's slice, an array's layer, a float and an integer
 * texture, a texture made in a shared context, a draw an occlusion
 * query found hidden skipped by conditional rendering, and a texture's
 * mip level chosen by its size on the screen (by a sampler object). */
#define GL_TEXTURE_3D 0x806F
#define GL_TEXTURE_CUBE_MAP 0x8513
#define GL_TEXTURE_CUBE_MAP_POSITIVE_X 0x8515
#define GL_TEXTURE_2D_ARRAY 0x8C1A
#define GL_RGBA8 0x8058
#define GL_RGBA32F 0x8814
#define GL_R32I 0x8235
#define GL_RED_INTEGER 0x8D94
#define GL_INT 0x1404
#define GL_COLOR_ATTACHMENT1 0x8CE1
#define GL_NEAREST_MIPMAP_NEAREST 0x2700
#define GL_SAMPLES_PASSED 0x8914
#define GL_QUERY_RESULT 0x8866
#define GL_QUERY_WAIT 0x8E13

GLFN(void, glDrawBuffers, (int, const unsigned *))
GLFN(void, glTexImage3D, (unsigned, int, int, int, int, int, int, unsigned, unsigned, const void *))
GLFN(void, glGenSamplers, (int, unsigned *))
GLFN(void, glBindSampler, (unsigned, unsigned))
GLFN(void, glSamplerParameteri, (unsigned, unsigned, int))
GLFN(void, glGenQueries, (int, unsigned *))
GLFN(void, glBeginQuery, (unsigned, unsigned))
GLFN(void, glEndQuery, (unsigned))
GLFN(void, glGetQueryObjectuiv, (unsigned, unsigned, unsigned *))
GLFN(void, glBeginConditionalRender, (unsigned, unsigned))
GLFN(void, glEndConditionalRender, (void))
GLFN(void, glUniform3f, (int, float, float, float))
GLFN(void, glCopyTexSubImage3D, (unsigned, int, int, int, int, int, int, int, int))
GLFN(void, glTexImage2DMultisample, (unsigned, int, unsigned, int, int, BYTE))
GLFN(void, glBlitFramebuffer, (int, int, int, int, int, int, int, int, unsigned, unsigned))
IMPORT void WINAPI glGetTexLevelParameteriv(unsigned, int, unsigned, int *);
GLFN(void, glRenderbufferStorageMultisample, (unsigned, int, unsigned, int, int))
GLFN(void, glSampleMaski, (unsigned, unsigned))

#define GL_SAMPLE_MASK 0x8E51
#define GL_SAMPLES 0x80A9
#define GL_CLIP_DISTANCE0 0x3000
#define GL_DEPTH24_STENCIL8 0x88F0
#define GL_DEPTH_STENCIL_ATTACHMENT 0x821A
#define GL_STENCIL_BUFFER_BIT 0x0400
#define GL_STENCIL_TEST 0x0B90
#define GL_ALWAYS 0x0207
#define GL_EQUAL 0x0202
#define GL_KEEP 0x1E00
#define GL_REPLACE 0x1E01
IMPORT void WINAPI glClearStencil(int);
IMPORT void WINAPI glStencilFunc(unsigned, int, unsigned);
IMPORT void WINAPI glStencilOp(unsigned, unsigned, unsigned);
IMPORT void WINAPI glColorMask(BYTE, BYTE, BYTE, BYTE);

#define GL_TEXTURE_2D_MULTISAMPLE 0x9100
#define GL_TEXTURE_SAMPLES 0x9106
#define GL_READ_FRAMEBUFFER 0x8CA8
#define GL_DRAW_FRAMEBUFFER 0x8CA9

static const char *vs_square =
    "#version 330 core\n"
    "layout(location = 0) in vec2 pos;\n"
    "uniform vec4 at;\n"
    "out vec2 uv;\n"
    "void main() { uv = pos; gl_Position = vec4(at.xy + pos * at.zw, 0.0, 1.0); }\n";
static const char *fs_show =
    "#version 330 core\n"
    "uniform sampler2D tex;\n"
    "in vec2 uv;\n"
    "out vec4 o;\n"
    "void main() { o = texture(tex, uv); }\n";
static const char *fs_solid =
    "#version 330 core\n"
    "uniform vec4 colour;\n"
    "out vec4 o;\n"
    "void main() { o = colour; }\n";
static const char *fs_targets =
    "#version 330 core\n"
    "layout(location = 0) out vec4 a;\n"
    "layout(location = 1) out vec4 b;\n"
    "void main() { a = vec4(1.0, 1.0, 0.0, 1.0); b = vec4(0.0, 1.0, 1.0, 1.0); }\n";
static const char *fs_cube =
    "#version 330 core\n"
    "uniform samplerCube cube;\n"
    "uniform vec3 dir;\n"
    "out vec4 o;\n"
    "void main() { o = texture(cube, dir); }\n";
static const char *fs_volume =
    "#version 330 core\n"
    "uniform sampler3D volume;\n"
    "out vec4 o;\n"
    "void main() { o = texture(volume, vec3(0.5, 0.5, 0.75)); }\n";
static const char *fs_layers =
    "#version 330 core\n"
    "uniform sampler2DArray layers;\n"
    "out vec4 o;\n"
    "void main() { o = texture(layers, vec3(0.5, 0.5, 1.0)); }\n";
static const char *fs_float =
    "#version 330 core\n"
    "uniform sampler2D tex;\n"
    "out vec4 o;\n"
    "void main() { o = texture(tex, vec2(0.5)) * 0.25; }\n";
static const char *fs_integer =
    "#version 330 core\n"
    "uniform isampler2D tex;\n"
    "out vec4 o;\n"
    "void main() { o = vec4(float(texelFetch(tex, ivec2(0, 0), 0).r) / 255.0, 0.0, 0.0, 1.0); }\n";

static const char *fs_ms =
    "#version 330 core\n"
    "uniform sampler2DMS ms;\n"
    "out vec4 o;\n"
    "void main() { ivec2 n = textureSize(ms); o = texelFetch(ms, ivec2(n.x / 2, n.y / 2), 3); }\n";

static const char *fs_ms_average =
    "#version 330 core\n"
    "uniform sampler2DMS ms;\n"
    "out vec4 o;\n"
    "void main() { vec4 sum = vec4(0.0); for (int i = 0; i < 4; i++) sum += texelFetch(ms, ivec2(3, 4), i); o = sum / 4.0; }\n";
static const char *vs_clipped =
    "#version 330 core\n"
    "layout(location = 0) in vec2 pos;\n"
    "uniform vec4 at;\n"
    "void main() { gl_Position = vec4(at.xy + pos * at.zw, 0.0, 1.0); gl_ClipDistance[0] = 0.5 - pos.x; }\n";

static const float unit_square[8] = {0, 0, 1, 0, 0, 1, 1, 1};
static unsigned fbo_stencil;
static unsigned p_ms_average, p_clipped, fbo_aa, fbo_aa_resolved, aa_resolved, ms_edges, fbo_ms_edges;
static unsigned p_ms, copy_volume, copy_layers, ms_texture, fbo_ms, resolved, fbo_resolved;

static unsigned p_show, p_solid, p_targets, p_cube, p_volume, p_layers, p_float, p_integer;
static unsigned vao_unit, fbo_two, target_a, target_b, cube, volume, layers, float_texture, int_texture;
static unsigned mipmapped, sampler, shared_texture, queries[2];
static int extras_missing;

static unsigned nearest_texture(unsigned target) {
    unsigned name;
    glGenTextures(1, &name);
    glBindTexture(target, name);
    glTexParameteri(target, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
    glTexParameteri(target, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    return name;
}

/* A square of `prog` at (x, y), `w` x `h` (NDC). */
static void square(unsigned prog, float x, float y, float w, float h) {
    glUseProgram(prog);
    glUniform4f(glGetUniformLocation(prog, "at"), x, y, w, h);
    glBindVertexArray(vao_unit);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
}

/* The colour in the middle of a square checked. */
static void expect_square(float x, float y, float w, float h, unsigned want) {
    expect(x + w * 0.5f, y + h * 0.5f, want);
}

static void setup_extras(CreateContextAttribs create, HGLRC rc, const int *attribs) {
    GLLOAD(glDrawBuffers);
    GLLOAD(glTexImage3D);
    GLLOAD(glGenSamplers);
    GLLOAD(glBindSampler);
    GLLOAD(glSamplerParameteri);
    GLLOAD(glGenQueries);
    GLLOAD(glBeginQuery);
    GLLOAD(glEndQuery);
    GLLOAD(glGetQueryObjectuiv);
    GLLOAD(glBeginConditionalRender);
    GLLOAD(glEndConditionalRender);
    GLLOAD(glUniform3f);
    if (missing) ExitProcess(108);
    p_show = program(vs_square, fs_show, 0);
    p_solid = program(vs_square, fs_solid, 0);
    p_targets = program(vs_square, fs_targets, 0);
    p_cube = program(vs_square, fs_cube, 0);
    p_volume = program(vs_square, fs_volume, 0);
    p_layers = program(vs_square, fs_layers, 0);
    p_float = program(vs_square, fs_float, 0);
    p_integer = program(vs_square, fs_integer, 0);
    if (!p_show || !p_solid || !p_targets || !p_cube || !p_volume || !p_layers || !p_float || !p_integer) ExitProcess(109);
    vao_unit = vertex_array(unit_square, sizeof unit_square, 0);
    glBindVertexArray(0);

    /* Two 8x8 targets of one framebuffer. */
    target_a = nearest_texture(GL_TEXTURE_2D);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, 8, 8, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0);
    target_b = nearest_texture(GL_TEXTURE_2D);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, 8, 8, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0);
    glGenFramebuffers(1, &fbo_two);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_two);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, target_a, 0);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT1, GL_TEXTURE_2D, target_b, 0);
    static const unsigned both[2] = {GL_COLOR_ATTACHMENT0, GL_COLOR_ATTACHMENT1};
    glDrawBuffers(2, both);
    if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) ExitProcess(110);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);

    /* A cube map: +X red, -X green, +Y blue, -Y yellow, +Z cyan, -Z
     * magenta. */
    static const unsigned char faces[6][4] = {
        {255, 0, 0, 255}, {0, 255, 0, 255}, {0, 0, 255, 255}, {255, 255, 0, 255}, {0, 255, 255, 255}, {255, 0, 255, 255},
    };
    cube = nearest_texture(GL_TEXTURE_CUBE_MAP);
    for (int face = 0; face < 6; face++)
        glTexImage2D(GL_TEXTURE_CUBE_MAP_POSITIVE_X + face, 0, GL_RGBA8, 1, 1, 0, GL_RGBA, GL_UNSIGNED_BYTE, faces[face]);

    /* A 3D texture of two slices (red, blue), an array of three layers
     * (red, green, blue). */
    static const unsigned char slices[8] = {255, 0, 0, 255, 0, 0, 255, 255};
    volume = nearest_texture(GL_TEXTURE_3D);
    glTexImage3D(GL_TEXTURE_3D, 0, GL_RGBA8, 1, 1, 2, 0, GL_RGBA, GL_UNSIGNED_BYTE, slices);
    static const unsigned char three[12] = {255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255};
    layers = nearest_texture(GL_TEXTURE_2D_ARRAY);
    glTexImage3D(GL_TEXTURE_2D_ARRAY, 0, GL_RGBA8, 1, 1, 3, 0, GL_RGBA, GL_UNSIGNED_BYTE, three);

    /* Float texels past one, an integer texel. */
    static const float big[4] = {2.0f, 1.0f, 0.5f, 1.0f};
    float_texture = nearest_texture(GL_TEXTURE_2D);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA32F, 1, 1, 0, GL_RGBA, GL_FLOAT, big);
    static const int two_hundred = 200;
    int_texture = nearest_texture(GL_TEXTURE_2D);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_R32I, 1, 1, 0, GL_RED_INTEGER, GL_INT, &two_hundred);

    /* 16x16 whose levels are red, green, blue, yellow, white; sampled by
     * its own GL_NEAREST (the base level only) or a sampler object's
     * GL_NEAREST_MIPMAP_NEAREST. */
    static unsigned char level[16 * 16 * 4];
    static const unsigned char colours[5][3] = {{255, 0, 0}, {0, 255, 0}, {0, 0, 255}, {255, 255, 0}, {255, 255, 255}};
    mipmapped = nearest_texture(GL_TEXTURE_2D);
    for (int l = 0, size = 16; l < 5; l++, size /= 2) {
        for (int i = 0; i < size * size; i++) {
            level[i * 4] = colours[l][0];
            level[i * 4 + 1] = colours[l][1];
            level[i * 4 + 2] = colours[l][2];
            level[i * 4 + 3] = 255;
        }
        glTexImage2D(GL_TEXTURE_2D, l, GL_RGBA8, size, size, 0, GL_RGBA, GL_UNSIGNED_BYTE, level);
    }
    glGenSamplers(1, &sampler);
    glSamplerParameteri(sampler, GL_TEXTURE_MIN_FILTER, GL_NEAREST_MIPMAP_NEAREST);
    glSamplerParameteri(sampler, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    glGenQueries(2, queries);

    /* A context sharing this one's objects makes a texture (magenta). */
    HGLRC other = create(dc, rc, attribs);
    if (!other || !wglMakeCurrent(dc, other)) ExitProcess(111);
    static const unsigned char magenta[4] = {255, 0, 255, 255};
    shared_texture = nearest_texture(GL_TEXTURE_2D);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, 1, 1, 0, GL_RGBA, GL_UNSIGNED_BYTE, magenta);
    if (!wglMakeCurrent(dc, rc)) ExitProcess(112);
    if (glGetError() != 0) extras_missing++;

    /* #175: a 3D texture and an array, red, to copy into; an 8x8
     * multisample texture of four samples in a framebuffer, and an 8x8
     * texture its resolve goes to. */
    GLLOAD(glCopyTexSubImage3D);
    GLLOAD(glTexImage2DMultisample);
    GLLOAD(glBlitFramebuffer);
    if (missing) ExitProcess(113);
    p_ms = program(vs_square, fs_ms, 0);
    if (!p_ms) ExitProcess(114);
    static const unsigned char reds[12] = {255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255};
    copy_volume = nearest_texture(GL_TEXTURE_3D);
    glTexImage3D(GL_TEXTURE_3D, 0, GL_RGBA8, 1, 1, 2, 0, GL_RGBA, GL_UNSIGNED_BYTE, reds);
    copy_layers = nearest_texture(GL_TEXTURE_2D_ARRAY);
    glTexImage3D(GL_TEXTURE_2D_ARRAY, 0, GL_RGBA8, 1, 1, 3, 0, GL_RGBA, GL_UNSIGNED_BYTE, reds);
    glGenTextures(1, &ms_texture);
    glBindTexture(GL_TEXTURE_2D_MULTISAMPLE, ms_texture);
    glTexImage2DMultisample(GL_TEXTURE_2D_MULTISAMPLE, 4, GL_RGBA8, 8, 8, 1);
    int samples = 0;
    glGetTexLevelParameteriv(GL_TEXTURE_2D_MULTISAMPLE, 0, GL_TEXTURE_SAMPLES, &samples);
    if (samples != 4) extras_missing++;
    glGenFramebuffers(1, &fbo_ms);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_ms);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D_MULTISAMPLE, ms_texture, 0);
    if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) ExitProcess(115);
    resolved = nearest_texture(GL_TEXTURE_2D);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, 8, 8, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0);
    glGenFramebuffers(1, &fbo_resolved);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_resolved);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, resolved, 0);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    if (glGetError() != 0) extras_missing++;

    /* #199: an 8x8 renderbuffer of four samples in a framebuffer and a
     * texture it resolves into; an 8x8 multisample texture of four. */
    GLLOAD(glRenderbufferStorageMultisample);
    GLLOAD(glSampleMaski);
    if (missing) ExitProcess(116);
    p_ms_average = program(vs_square, fs_ms_average, 0);
    p_clipped = program(vs_clipped, fs_solid, 0);
    if (!p_ms_average || !p_clipped) ExitProcess(117);
    unsigned rb;
    glGenRenderbuffers(1, &rb);
    glBindRenderbuffer(GL_RENDERBUFFER, rb);
    glRenderbufferStorageMultisample(GL_RENDERBUFFER, 4, GL_RGBA8, 8, 8);
    glGenFramebuffers(1, &fbo_aa);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_aa);
    glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, rb);
    if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) ExitProcess(118);
    int samples_aa = 0;
    glGetIntegerv(GL_SAMPLES, &samples_aa);
    if (samples_aa != 4) extras_missing++;
    aa_resolved = nearest_texture(GL_TEXTURE_2D);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, 8, 8, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0);
    glGenFramebuffers(1, &fbo_aa_resolved);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_aa_resolved);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, aa_resolved, 0);
    glGenTextures(1, &ms_edges);
    glBindTexture(GL_TEXTURE_2D_MULTISAMPLE, ms_edges);
    glTexImage2DMultisample(GL_TEXTURE_2D_MULTISAMPLE, 4, GL_RGBA8, 8, 8, 1);
    glGenFramebuffers(1, &fbo_ms_edges);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_ms_edges);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D_MULTISAMPLE, ms_edges, 0);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    if (glGetError() != 0) extras_missing++;

    /* #209: an 8x8 framebuffer of four samples, its colour and its
     * depth and stencil renderbuffers. */
    unsigned rb_colour, rb_stencil;
    glGenRenderbuffers(1, &rb_colour);
    glBindRenderbuffer(GL_RENDERBUFFER, rb_colour);
    glRenderbufferStorageMultisample(GL_RENDERBUFFER, 4, GL_RGBA8, 8, 8);
    glGenRenderbuffers(1, &rb_stencil);
    glBindRenderbuffer(GL_RENDERBUFFER, rb_stencil);
    glRenderbufferStorageMultisample(GL_RENDERBUFFER, 4, GL_DEPTH24_STENCIL8, 8, 8);
    glGenFramebuffers(1, &fbo_stencil);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_stencil);
    glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, rb_colour);
    glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_DEPTH_STENCIL_ATTACHMENT, GL_RENDERBUFFER, rb_stencil);
    if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) ExitProcess(119);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    if (glGetError() != 0) extras_missing++;
}

/* Into an 8x8 framebuffer: the lower-left half, green (a triangle whose
 * long edge runs through the centres of the pixels whose x + y is 7). */
static void green_half(unsigned framebuffer) {
    glBindFramebuffer(GL_FRAMEBUFFER, framebuffer);
    glViewport(0, 0, 8, 8);
    glClearColor(0, 0, 0, 1);
    glClear(GL_COLOR_BUFFER_BIT);
    glUseProgram(p_solid);
    glUniform4f(glGetUniformLocation(p_solid, "colour"), 0, 1, 0, 1);
    glUniform4f(glGetUniformLocation(p_solid, "at"), -1, -1, 2, 2);
    glBindVertexArray(vao_unit);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 3);
}

/* Resolve fbo_aa into aa_resolved, left bound to read its pixels. */
static void resolve_aa(void) {
    glBindFramebuffer(GL_READ_FRAMEBUFFER, fbo_aa);
    glBindFramebuffer(GL_DRAW_FRAMEBUFFER, fbo_aa_resolved);
    glBlitFramebuffer(0, 0, 8, 8, 0, 0, 8, 8, GL_COLOR_BUFFER_BIT, GL_NEAREST);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_aa_resolved);
}

/* #199 and #196's row, below #175's. */
static void draw_199(const float *x, float s) {
    const float y = -0.35f;
    green_half(fbo_aa);
    resolve_aa();
    if (!near(pixel(3, 4), 0x008000) || !near(pixel(1, 6), 0x008000)) failed++; /* the edge: two samples of four */
    if (!near(pixel(1, 1), 0x00FF00) || !near(pixel(6, 6), 0x000000)) failed++;
    /* glSampleMaski: one sample of four, a quarter green. */
    glEnable(GL_SAMPLE_MASK);
    glSampleMaski(0, 1);
    green_half(fbo_aa);
    glDisable(GL_SAMPLE_MASK);
    glSampleMaski(0, 0xFFFFFFFF);
    resolve_aa();
    if (!near(pixel(1, 1), 0x004000)) failed++;
    green_half(fbo_aa);
    resolve_aa();
    /* Into the multisample texture, averaged by a shader. */
    green_half(fbo_ms_edges);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    glViewport(0, 0, width, height);
    glBindTexture(GL_TEXTURE_2D, aa_resolved);
    square(p_show, x[0], y, s, s);
    glBindTexture(GL_TEXTURE_2D_MULTISAMPLE, ms_edges);
    square(p_ms_average, x[1], y, s, s);
    /* Its right half beyond gl_ClipDistance[0]. */
    glEnable(GL_CLIP_DISTANCE0);
    glUseProgram(p_clipped);
    glUniform4f(glGetUniformLocation(p_clipped, "colour"), 1, 0.5f, 0, 1);
    square(p_clipped, x[2], y, s, s);
    glDisable(GL_CLIP_DISTANCE0);
    glUseProgram(0);

    expect(x[0] + s * 0.1f, y + s * 0.1f, 0x00FF00);  /* resolved: inside */
    expect(x[0] + s * 0.9f, y + s * 0.9f, 0x000000);  /* outside */
    expect(x[1] + s * 0.5f, y + s * 0.5f, 0x008000);  /* the shader's average */
    expect(x[2] + s * 0.25f, y + s * 0.5f, 0xFF8000); /* inside the clip distance */
    expect(x[2] + s * 0.75f, y + s * 0.5f, 0x000000); /* beyond it */
}

/* #209: the lower-left half (as green_half's) marks the stencil of the
 * multisample framebuffer, no colour written; then a blue square over
 * all of it is drawn where the stencil is marked. Each sample keeps its
 * own stencil value, so the diagonal resolves half blue. Shown next to
 * #199's row. */
static void draw_209(const float *x, float s) {
    const float y = -0.35f;
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_stencil);
    glViewport(0, 0, 8, 8);
    glClearColor(0, 0, 0, 1);
    glClearStencil(0);
    glClear(GL_COLOR_BUFFER_BIT | GL_STENCIL_BUFFER_BIT);
    glEnable(GL_STENCIL_TEST);
    glStencilFunc(GL_ALWAYS, 1, 0xFF);
    glStencilOp(GL_KEEP, GL_KEEP, GL_REPLACE);
    glColorMask(0, 0, 0, 0);
    glUseProgram(p_solid);
    glUniform4f(glGetUniformLocation(p_solid, "colour"), 0, 0, 1, 1);
    glUniform4f(glGetUniformLocation(p_solid, "at"), -1, -1, 2, 2);
    glBindVertexArray(vao_unit);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 3);
    glColorMask(1, 1, 1, 1);
    glStencilFunc(GL_EQUAL, 1, 0xFF);
    glStencilOp(GL_KEEP, GL_KEEP, GL_KEEP);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
    glDisable(GL_STENCIL_TEST);
    /* Resolved into aa_resolved, checked and shown. */
    glBindFramebuffer(GL_READ_FRAMEBUFFER, fbo_stencil);
    glBindFramebuffer(GL_DRAW_FRAMEBUFFER, fbo_aa_resolved);
    glBlitFramebuffer(0, 0, 8, 8, 0, 0, 8, 8, GL_COLOR_BUFFER_BIT, GL_NEAREST);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_aa_resolved);
    if (!near(pixel(3, 4), 0x000080) || !near(pixel(1, 6), 0x000080)) failed++; /* the edge: two samples of four */
    if (!near(pixel(1, 1), 0x0000FF) || !near(pixel(6, 6), 0x000000)) failed++;
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    glViewport(0, 0, width, height);
    glBindTexture(GL_TEXTURE_2D, aa_resolved);
    square(p_show, x[3], y, s, s);
    glUseProgram(0);
    expect(x[3] + s * 0.1f, y + s * 0.1f, 0x0000FF); /* marked: inside */
    expect(x[3] + s * 0.9f, y + s * 0.9f, 0x000000); /* not marked */
}

/* #175's row: a yellow square copied by glCopyTexSubImage3D into the
 * 3D texture's slice 1 and the array's layer 1 (each shown); cyan drawn
 * into the multisample texture, shown by texelFetch of sample 3 and
 * resolved into a plain texture (shown). */
static void draw_175(const float *x, float s) {
    glUseProgram(p_solid);
    glUniform4f(glGetUniformLocation(p_solid, "colour"), 1, 1, 0, 1);
    square(p_solid, x[0], 0.0f, s, s);
    int cx = px(x[0] + s * 0.5f), cy = py(s * 0.5f);
    glBindTexture(GL_TEXTURE_3D, copy_volume);
    glCopyTexSubImage3D(GL_TEXTURE_3D, 0, 0, 0, 1, cx, cy, 1, 1);
    square(p_volume, x[1], 0.0f, s, s);
    glBindTexture(GL_TEXTURE_2D_ARRAY, copy_layers);
    glCopyTexSubImage3D(GL_TEXTURE_2D_ARRAY, 0, 0, 0, 1, cx, cy, 1, 1);
    square(p_layers, x[2], 0.0f, s, s);

    glBindFramebuffer(GL_FRAMEBUFFER, fbo_ms);
    glViewport(0, 0, 8, 8);
    glUseProgram(p_solid);
    glUniform4f(glGetUniformLocation(p_solid, "colour"), 0, 1, 1, 1);
    square(p_solid, -1, -1, 2, 2);
    glBindFramebuffer(GL_READ_FRAMEBUFFER, fbo_ms);
    glBindFramebuffer(GL_DRAW_FRAMEBUFFER, fbo_resolved);
    glBlitFramebuffer(0, 0, 8, 8, 0, 0, 8, 8, GL_COLOR_BUFFER_BIT, GL_NEAREST);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    glViewport(0, 0, width, height);
    glBindTexture(GL_TEXTURE_2D_MULTISAMPLE, ms_texture);
    square(p_ms, x[3], 0.0f, s, s);
    glBindTexture(GL_TEXTURE_2D, resolved);
    square(p_show, x[4], 0.0f, s, s);
    glUseProgram(0);

    expect_square(x[1], 0.0f, s, s, 0xFFFF00); /* 3D slice 1, copied */
    expect_square(x[2], 0.0f, s, s, 0xFFFF00); /* array layer 1, copied */
    expect_square(x[3], 0.0f, s, s, 0x00FFFF); /* texelFetch of sample 3 */
    expect_square(x[4], 0.0f, s, s, 0x00FFFF); /* resolved */
}

static void draw_extras(void) {
    const float s = 0.15f;
    float x[5] = {0.05f, 0.23f, 0.41f, 0.59f, 0.77f};

    /* Both targets at once, then each shown. */
    glBindFramebuffer(GL_FRAMEBUFFER, fbo_two);
    glViewport(0, 0, 8, 8);
    square(p_targets, -1, -1, 2, 2);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    glViewport(0, 0, width, height);
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, target_a);
    square(p_show, x[0], 0.75f, s, s);
    glBindTexture(GL_TEXTURE_2D, target_b);
    square(p_show, x[1], 0.75f, s, s);

    /* The cube map by +X and by -Z. */
    glBindTexture(GL_TEXTURE_CUBE_MAP, cube);
    glUseProgram(p_cube);
    glUniform3f(glGetUniformLocation(p_cube, "dir"), 1.0f, 0.1f, 0.1f);
    square(p_cube, x[2], 0.75f, s, s);
    glUniform3f(glGetUniformLocation(p_cube, "dir"), 0.1f, 0.0f, -1.0f);
    square(p_cube, x[3], 0.75f, s, s);

    glBindTexture(GL_TEXTURE_3D, volume);
    square(p_volume, x[4], 0.75f, s, s);
    glBindTexture(GL_TEXTURE_2D_ARRAY, layers);
    square(p_layers, x[0], 0.5f, s, s);
    glBindTexture(GL_TEXTURE_2D, float_texture);
    square(p_float, x[1], 0.5f, s, s);
    glBindTexture(GL_TEXTURE_2D, int_texture);
    square(p_integer, x[2], 0.5f, s, s);
    glBindTexture(GL_TEXTURE_2D, shared_texture);
    square(p_show, x[3], 0.5f, s, s);

    /* A red square counted; one off the window counts nothing, and a
     * white square drawn on condition of that is skipped. */
    glUseProgram(p_solid);
    glUniform4f(glGetUniformLocation(p_solid, "colour"), 1, 0, 0, 1);
    glBeginQuery(GL_SAMPLES_PASSED, queries[0]);
    square(p_solid, x[4], 0.5f, s, s);
    glEndQuery(GL_SAMPLES_PASSED);
    glBeginQuery(GL_SAMPLES_PASSED, queries[1]);
    square(p_solid, 3.0f, 3.0f, s, s);
    glEndQuery(GL_SAMPLES_PASSED);
    unsigned counted = 0, hidden = 1;
    glGetQueryObjectuiv(queries[0], GL_QUERY_RESULT, &counted);
    glGetQueryObjectuiv(queries[1], GL_QUERY_RESULT, &hidden);
    glUniform4f(glGetUniformLocation(p_solid, "colour"), 1, 1, 1, 1);
    glBeginConditionalRender(queries[1], GL_QUERY_WAIT);
    square(p_solid, x[4], 0.5f, s, s);
    glEndConditionalRender();

    /* The mip levels: a 4-pixel square shows 16 texels, level 2. */
    float tw = 8.0f / width, th = 8.0f / height;
    glBindTexture(GL_TEXTURE_2D, mipmapped);
    square(p_show, x[0], 0.25f, tw, th);
    glBindSampler(0, sampler);
    square(p_show, x[1], 0.25f, tw, th);
    glBindSampler(0, 0);
    glUseProgram(0);

    expect_square(x[0], 0.75f, s, s, 0xFFFF00); /* render target 0 */
    expect_square(x[1], 0.75f, s, s, 0x00FFFF); /* render target 1 */
    expect_square(x[2], 0.75f, s, s, 0xFF0000); /* cube +X */
    expect_square(x[3], 0.75f, s, s, 0xFF00FF); /* cube -Z */
    expect_square(x[4], 0.75f, s, s, 0x0000FF); /* 3D: the second slice */
    expect_square(x[0], 0.5f, s, s, 0x00FF00);  /* array layer 1 */
    expect_square(x[1], 0.5f, s, s, 0x804020);  /* float (2, 1, .5) / 4 */
    expect_square(x[2], 0.5f, s, s, 0xC80000);  /* integer 200 */
    expect_square(x[3], 0.5f, s, s, 0xFF00FF);  /* the shared context's texture */
    expect_square(x[4], 0.5f, s, s, 0xFF0000);  /* skipped on condition */
    expect_square(x[0], 0.25f, tw, th, 0xFF0000); /* its own filter: level 0 */
    expect_square(x[1], 0.25f, tw, th, 0x0000FF); /* the sampler's: level 2 */
    if (counted == 0 || hidden != 0) failed++;
    draw_175(x, s);
    draw_199(x, s);
    draw_209(x, s);
    failed += extras_missing;
}

static void draw(void) {
    RECT r;
    GetClientRect(window, &r);
    width = r.right;
    height = r.bottom;

    /* Into the framebuffer object. */
    glBindFramebuffer(GL_FRAMEBUFFER, fbo);
    glViewport(0, 0, 64, 64);
    glClearColor(0, 1, 0, 1);
    glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);
    glUseProgram(p_color);
    glUniform2f(glGetUniformLocation(p_color, "offset"), 0, 0);
    glBindVertexArray(vao_red);
    glDrawElements(GL_TRIANGLES, 6, GL_UNSIGNED_SHORT, (void *)0);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);

    /* Onto the window. */
    glViewport(0, 0, width, height);
    glClearColor(0, 0, 0, 1);
    glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);
    glUseProgram(p_texture);
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, target);
    glUniform1i(glGetUniformLocation(p_texture, "tex"), 0);
    glBindVertexArray(vao_whole);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);

    glUseProgram(p_color);
    glUniform2f(glGetUniformLocation(p_color, "offset"), 0.1f, -0.8f);
    glBindVertexArray(vao_small);
    glDrawArraysInstanced(GL_TRIANGLE_STRIP, 0, 4, 2);

    failed = 0;
    expect(-0.75f, 0.0f, 0xFF0000);  /* the texture's red half */
    expect(-0.25f, 0.0f, 0x00FF00);  /* and its green one */
    expect(-0.5f, 0.75f, 0x000000);  /* above the quad */
    expect(0.2f, -0.7f, 0x0000FF);   /* instance 0 */
    expect(0.7f, -0.7f, 0x0000FF);   /* instance 1 */
    expect(0.45f, -0.7f, 0x000000);  /* between them */
    draw_extras();
    if (glGetError() != 0) failed++;
    SwapBuffers(dc);
}

void start(void) {
    open_window("GL33");
    HGLRC legacy = wglCreateContext(dc);
    if (!legacy || !wglMakeCurrent(dc, legacy)) ExitProcess(101);
    CreateContextAttribs create = (CreateContextAttribs)wglGetProcAddress("wglCreateContextAttribsARB");
    if (!create) ExitProcess(102);
    static const int attribs[] = {0x2091, 3, 0x2092, 3, 0x9126, 1, 0}; /* 3.3, core profile */
    HGLRC rc = create(dc, 0, attribs);
    if (!rc || !wglMakeCurrent(dc, rc)) ExitProcess(103);
    wglDeleteContext(legacy);
    const char *version = glGetString(GL_VERSION);
    int major = 0, minor = 0;
    glGetIntegerv(GL_MAJOR_VERSION, &major);
    glGetIntegerv(GL_MINOR_VERSION, &minor);
    if (!version || version[0] != '3' || major != 3 || minor != 3) ExitProcess(104);
    load_gl3();
    if (missing) ExitProcess(105);
    p_color = program(vs_color, fs_color, 0);
    p_texture = program(vs_texture, fs_texture, 0);
    if (!p_color || !p_texture) ExitProcess(106);

    vao_red = vertex_array(red_half, sizeof red_half, 1);
    unsigned ebo;
    glGenBuffers(1, &ebo);
    glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, ebo);
    glBufferData(GL_ELEMENT_ARRAY_BUFFER, sizeof indices, indices, GL_STATIC_DRAW);
    vao_whole = vertex_array(whole, sizeof whole, 0);
    vao_small = vertex_array(small, sizeof small, 1);
    glBindVertexArray(0);

    glGenTextures(1, &target);
    glBindTexture(GL_TEXTURE_2D, target);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, 64, 64, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0);
    unsigned depth;
    glGenRenderbuffers(1, &depth);
    glBindRenderbuffer(GL_RENDERBUFFER, depth);
    glRenderbufferStorage(GL_RENDERBUFFER, GL_DEPTH_COMPONENT24, 64, 64);
    glGenFramebuffers(1, &fbo);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, target, 0);
    glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_DEPTH_ATTACHMENT, GL_RENDERBUFFER, depth);
    if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) ExitProcess(107);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    setup_extras(create, rc, attribs);
    run();
}
