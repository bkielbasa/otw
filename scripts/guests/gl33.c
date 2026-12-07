/* GL33.EXE (64-bit) and GL3332.EXE (32-bit): an OpenGL 3.3 core-profile
 * program. It makes a context the way programs do on Windows: a legacy
 * one first, for wglGetProcAddress("wglCreateContextAttribsARB"), then a
 * 3.3 core one in its place. With GLSL 3.30 shaders, vertex array
 * objects, a vertex and an element buffer it draws into a framebuffer
 * object (a 64x64 texture and a depth renderbuffer): green, with a red
 * left half. Back on the window it draws that texture onto a quad on
 * the left, and a small blue square twice with one instanced draw
 * (gl_InstanceID moves the second). It checks the frame with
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
    run();
}
