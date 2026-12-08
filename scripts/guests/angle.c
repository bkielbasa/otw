/* ANGLE.EXE (64-bit): OpenGL ES 2 through ANGLE, the libEGL.dll and
 * libGLESv2.dll Firefox brings for WebGL (#64). ANGLE runs on Direct3D
 * 11: it turns the GLSL ES shaders into HLSL and compiles that with
 * d3dcompiler_47's D3DCompile, then draws with the device. The program
 * loads both DLLs from its own folder (they are not OTW's to ship: the
 * test copies them from Firefox), draws into a 64x64 pbuffer and checks
 * the pixels with glReadPixels:
 *   - a triangle coloured per vertex, moved by a uniform mat4;
 *   - a quad textured from a 2x2 RGBA texture (texture2D), tinted by a
 *     uniform vec4, with a loop and a function in the fragment shader.
 * It ends with 0, or the number of the first step that failed (the
 * steps are numbered below), so the test can say how far ANGLE got. */
#include "win.h"

int _fltused;

/* Each step is marked with SetLastError(step) before it starts, so an
 * API trace (OTW_TRACE_API) shows where a run that hangs got to. */
IMPORT void WINAPI SetLastError(DWORD);
#define STEP(n) SetLastError(1000 + (n))

typedef void *EGLDisplay, *EGLConfig, *EGLSurface, *EGLContext;
typedef int EGLint;
typedef unsigned int GLenum, GLuint, GLbitfield;
typedef int GLint, GLsizei;
typedef float GLfloat;
typedef unsigned char GLboolean, GLubyte;
typedef char GLchar;
typedef long long GLsizeiptr, GLintptr;

#define EGL_NONE 0x3038
#define EGL_RED_SIZE 0x3024
#define EGL_GREEN_SIZE 0x3023
#define EGL_BLUE_SIZE 0x3022
#define EGL_ALPHA_SIZE 0x3021
#define EGL_SURFACE_TYPE 0x3033
#define EGL_PBUFFER_BIT 0x0001
#define EGL_RENDERABLE_TYPE 0x3040
#define EGL_OPENGL_ES2_BIT 0x0004
#define EGL_WIDTH 0x3057
#define EGL_HEIGHT 0x3056
#define EGL_CONTEXT_CLIENT_VERSION 0x3098

#define GL_VERTEX_SHADER 0x8B31
#define GL_FRAGMENT_SHADER 0x8B30
#define GL_COMPILE_STATUS 0x8B81
#define GL_LINK_STATUS 0x8B82
#define GL_ARRAY_BUFFER 0x8892
#define GL_STATIC_DRAW 0x88E4
#define GL_FLOAT 0x1406
#define GL_TRIANGLES 0x0004
#define GL_TRIANGLE_STRIP 0x0005
#define GL_COLOR_BUFFER_BIT 0x4000
#define GL_RGBA 0x1908
#define GL_UNSIGNED_BYTE 0x1401
#define GL_TEXTURE_2D 0x0DE1
#define GL_TEXTURE0 0x84C0
#define GL_TEXTURE_MIN_FILTER 0x2801
#define GL_TEXTURE_MAG_FILTER 0x2800
#define GL_NEAREST 0x2600
#define GL_NO_ERROR 0

#define FUNCTIONS(X)                                                                                          \
    X(egl, EGLDisplay, eglGetDisplay, (void *))                                                               \
    X(egl, int, eglInitialize, (EGLDisplay, EGLint *, EGLint *))                                              \
    X(egl, int, eglChooseConfig, (EGLDisplay, const EGLint *, EGLConfig *, EGLint, EGLint *))                 \
    X(egl, EGLSurface, eglCreatePbufferSurface, (EGLDisplay, EGLConfig, const EGLint *))                      \
    X(egl, EGLContext, eglCreateContext, (EGLDisplay, EGLConfig, EGLContext, const EGLint *))                 \
    X(egl, int, eglMakeCurrent, (EGLDisplay, EGLSurface, EGLSurface, EGLContext))                             \
    X(egl, int, eglTerminate, (EGLDisplay))                                                                   \
    X(gles, GLuint, glCreateShader, (GLenum))                                                                 \
    X(gles, void, glShaderSource, (GLuint, GLsizei, const GLchar *const *, const GLint *))                    \
    X(gles, void, glCompileShader, (GLuint))                                                                  \
    X(gles, void, glGetShaderiv, (GLuint, GLenum, GLint *))                                                   \
    X(gles, GLuint, glCreateProgram, (void))                                                                  \
    X(gles, void, glAttachShader, (GLuint, GLuint))                                                           \
    X(gles, void, glBindAttribLocation, (GLuint, GLuint, const GLchar *))                                     \
    X(gles, void, glLinkProgram, (GLuint))                                                                    \
    X(gles, void, glGetProgramiv, (GLuint, GLenum, GLint *))                                                  \
    X(gles, void, glUseProgram, (GLuint))                                                                     \
    X(gles, GLint, glGetUniformLocation, (GLuint, const GLchar *))                                            \
    X(gles, void, glUniformMatrix4fv, (GLint, GLsizei, GLboolean, const GLfloat *))                           \
    X(gles, void, glUniform4f, (GLint, GLfloat, GLfloat, GLfloat, GLfloat))                                   \
    X(gles, void, glUniform1i, (GLint, GLint))                                                                \
    X(gles, void, glGenBuffers, (GLsizei, GLuint *))                                                          \
    X(gles, void, glBindBuffer, (GLenum, GLuint))                                                             \
    X(gles, void, glBufferData, (GLenum, GLsizeiptr, const void *, GLenum))                                   \
    X(gles, void, glEnableVertexAttribArray, (GLuint))                                                        \
    X(gles, void, glVertexAttribPointer, (GLuint, GLint, GLenum, GLboolean, GLsizei, const void *))           \
    X(gles, void, glViewport, (GLint, GLint, GLsizei, GLsizei))                                               \
    X(gles, void, glClearColor, (GLfloat, GLfloat, GLfloat, GLfloat))                                         \
    X(gles, void, glClear, (GLbitfield))                                                                      \
    X(gles, void, glDrawArrays, (GLenum, GLint, GLsizei))                                                     \
    X(gles, void, glReadPixels, (GLint, GLint, GLsizei, GLsizei, GLenum, GLenum, void *))                     \
    X(gles, GLenum, glGetError, (void))                                                                       \
    X(gles, void, glGenTextures, (GLsizei, GLuint *))                                                         \
    X(gles, void, glBindTexture, (GLenum, GLuint))                                                            \
    X(gles, void, glActiveTexture, (GLenum))                                                                  \
    X(gles, void, glTexParameteri, (GLenum, GLenum, GLint))                                                   \
    X(gles, void, glTexImage2D, (GLenum, GLint, GLint, GLsizei, GLsizei, GLint, GLenum, GLenum, const void *)) \
    X(gles, void, glFinish, (void))

#define DECLARE(lib, ret, name, args) static ret(*name) args;
FUNCTIONS(DECLARE)

static const char *vs_color =
    "attribute vec2 aPosition;\n"
    "attribute vec3 aColor;\n"
    "uniform mat4 uMatrix;\n"
    "varying vec3 vColor;\n"
    "void main() {\n"
    "    vColor = aColor;\n"
    "    gl_Position = uMatrix * vec4(aPosition, 0.0, 1.0);\n"
    "}\n";
static const char *fs_color =
    "precision mediump float;\n"
    "varying vec3 vColor;\n"
    "void main() { gl_FragColor = vec4(vColor, 1.0); }\n";

static const char *vs_texture =
    "attribute vec2 aPosition;\n"
    "varying vec2 vUv;\n"
    "void main() {\n"
    "    vUv = aPosition * 0.5 + 0.5;\n"
    "    gl_Position = vec4(aPosition, 0.0, 1.0);\n"
    "}\n";
static const char *fs_texture =
    "precision mediump float;\n"
    "uniform sampler2D uTexture;\n"
    "uniform vec4 uTint;\n"
    "varying vec2 vUv;\n"
    "float half_of(float x) { return x * 0.5; }\n"
    "void main() {\n"
    "    vec4 c = texture2D(uTexture, vUv);\n"
    "    float sum = 0.0;\n"
    "    for (int i = 0; i < 4; i++) { sum += half_of(0.5); }\n"
    "    gl_FragColor = c * uTint * sum;\n"
    "}\n";

static GLuint shader(GLenum type, const char *text, int step) {
    GLuint s = glCreateShader(type);
    GLint ok = 0;
    STEP(step);
    glShaderSource(s, 1, &text, 0);
    glCompileShader(s);
    glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
    if (!ok) ExitProcess(step);
    return s;
}

static GLuint program(const char *vs, const char *fs, int step) {
    GLuint p = glCreateProgram();
    GLint ok = 0;
    glAttachShader(p, shader(GL_VERTEX_SHADER, vs, step));
    glAttachShader(p, shader(GL_FRAGMENT_SHADER, fs, step + 1));
    glBindAttribLocation(p, 0, "aPosition");
    glBindAttribLocation(p, 1, "aColor");
    STEP(step + 2);
    glLinkProgram(p);
    glGetProgramiv(p, GL_LINK_STATUS, &ok);
    if (!ok) ExitProcess(step + 2);
    return p;
}

static int near(int a, int b) { return a - b < 8 && b - a < 8; }

/* The pixel at (x, y) is about (r, g, b). */
static int pixel_is(int x, int y, int r, int g, int b) {
    GLubyte p[4];
    glReadPixels(x, y, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, p);
    return near(p[0], r) && near(p[1], g) && near(p[2], b);
}

/* The pixel at (x, y) is mostly channel c (0 red, 1 green, 2 blue). */
static int pixel_mostly(int x, int y, int c) {
    GLubyte p[4];
    glReadPixels(x, y, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, p);
    for (int k = 0; k < 3; k++) {
        if (k == c ? p[k] < 150 : p[k] > 100) return 0;
    }
    return 1;
}

void start(void) {
    HMODULE egl = LoadLibraryA("libEGL.dll");
    HMODULE gles = LoadLibraryA("libGLESv2.dll");
    if (!egl || !gles) ExitProcess(1);
#define LOAD(lib, ret, name, args) \
    name = (ret(*) args)GetProcAddress(lib, #name); \
    if (!name) ExitProcess(2);
    FUNCTIONS(LOAD)

    /* 3-7: EGL on ANGLE's default display (Direct3D 11). */
    STEP(3);
    EGLDisplay display = eglGetDisplay(0);
    EGLint major = 0, minor = 0, count = 0;
    if (!display || !eglInitialize(display, &major, &minor)) ExitProcess(3);
    static const EGLint config_attributes[] = {EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8,
        EGL_SURFACE_TYPE, EGL_PBUFFER_BIT, EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT, EGL_NONE};
    EGLConfig config = 0;
    if (!eglChooseConfig(display, config_attributes, &config, 1, &count) || count < 1) ExitProcess(4);
    static const EGLint surface_attributes[] = {EGL_WIDTH, 64, EGL_HEIGHT, 64, EGL_NONE};
    STEP(5);
    EGLSurface surface = eglCreatePbufferSurface(display, config, surface_attributes);
    if (!surface) ExitProcess(5);
    static const EGLint context_attributes[] = {EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE};
    STEP(6);
    EGLContext context = eglCreateContext(display, config, 0, context_attributes);
    if (!context) ExitProcess(6);
    STEP(7);
    if (!eglMakeCurrent(display, surface, surface, context)) ExitProcess(7);

    /* 10-12: the coloured triangle's program; 13: drawing it. */
    GLuint colored = program(vs_color, fs_color, 10);
    static const GLfloat triangle[] = {
        -1, -1, 1, 0, 0, /* red at the bottom left */
        1, -1, 0, 1, 0,  /* green at the bottom right */
        -1, 1, 0, 0, 1,  /* blue at the top left */
    };
    GLuint buffer = 0;
    glGenBuffers(1, &buffer);
    glBindBuffer(GL_ARRAY_BUFFER, buffer);
    glBufferData(GL_ARRAY_BUFFER, sizeof triangle, triangle, GL_STATIC_DRAW);
    glEnableVertexAttribArray(0);
    glVertexAttribPointer(0, 2, GL_FLOAT, 0, 20, (void *)0);
    glEnableVertexAttribArray(1);
    glVertexAttribPointer(1, 3, GL_FLOAT, 0, 20, (void *)8);
    glViewport(0, 0, 64, 64);
    glClearColor(0, 0, 0, 1);
    glClear(GL_COLOR_BUFFER_BIT);
    glUseProgram(colored);
    /* Shrunk to half by the matrix (column-major, as GL takes it). */
    static const GLfloat half[16] = {0.5f, 0, 0, 0, 0, 0.5f, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1};
    glUniformMatrix4fv(glGetUniformLocation(colored, "uMatrix"), 1, 0, half);
    STEP(13);
    glDrawArrays(GL_TRIANGLES, 0, 3);
    glFinish();
    if (glGetError() != GL_NO_ERROR) ExitProcess(13);
    /* 20-23: the pixels: near each corner of the half-size triangle, its
     * colour; outside it, black. */
    if (!pixel_mostly(18, 18, 0)) ExitProcess(20);
    if (!pixel_mostly(44, 17, 1)) ExitProcess(21);
    if (!pixel_mostly(17, 44, 2)) ExitProcess(22);
    if (!pixel_is(56, 56, 0, 0, 0)) ExitProcess(23);

    /* 30-32: the textured quad's program; 33: drawing it. */
    GLuint textured = program(vs_texture, fs_texture, 30);
    static const GLubyte texels[16] = {255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255};
    GLuint texture = 0;
    glGenTextures(1, &texture);
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, texture);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, 2, 2, 0, GL_RGBA, GL_UNSIGNED_BYTE, texels);
    static const GLfloat quad[] = {-1, -1, 1, -1, -1, 1, 1, 1};
    GLuint quad_buffer = 0;
    glGenBuffers(1, &quad_buffer);
    glBindBuffer(GL_ARRAY_BUFFER, quad_buffer);
    glBufferData(GL_ARRAY_BUFFER, sizeof quad, quad, GL_STATIC_DRAW);
    glVertexAttribPointer(0, 2, GL_FLOAT, 0, 8, (void *)0);
    glUseProgram(textured);
    glUniform1i(glGetUniformLocation(textured, "uTexture"), 0);
    glUniform4f(glGetUniformLocation(textured, "uTint"), 1.0f, 0.5f, 1.0f, 1.0f);
    glClear(GL_COLOR_BUFFER_BIT);
    STEP(33);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
    glFinish();
    if (glGetError() != GL_NO_ERROR) ExitProcess(33);
    /* 40-43: the four texels, the green halved by the tint (the loop's
     * sum is 1): red bottom left, green bottom right, blue top left,
     * white top right. */
    if (!pixel_is(16, 16, 255, 0, 0)) ExitProcess(40);
    if (!pixel_is(48, 16, 0, 128, 0)) ExitProcess(41);
    if (!pixel_is(16, 48, 0, 0, 255)) ExitProcess(42);
    if (!pixel_is(48, 48, 255, 128, 255)) ExitProcess(43);

    eglMakeCurrent(display, 0, 0, 0);
    eglTerminate(display);
    ExitProcess(0);
}
