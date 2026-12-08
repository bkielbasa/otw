/* What the OpenGL test programs past 1.1 share: the window, the pixel
 * format, the pixel checks, and the functions of OpenGL 1.5-3.3 that
 * wglGetProcAddress hands out (as on Windows, where opengl32.dll exports
 * only 1.1). */
#pragma once
#include "win.h"

#define GL_COLOR_BUFFER_BIT 0x4000
#define GL_DEPTH_BUFFER_BIT 0x0100
#define GL_TRIANGLES 4
#define GL_TRIANGLE_STRIP 5
#define GL_QUADS 7
#define GL_DEPTH_TEST 0x0B71
#define GL_TEXTURE_2D 0x0DE1
#define GL_FLOAT 0x1406
#define GL_UNSIGNED_BYTE 0x1401
#define GL_UNSIGNED_SHORT 0x1403
#define GL_RGBA 0x1908
#define GL_VERSION 0x1F02
#define GL_SHADING_LANGUAGE_VERSION 0x8B8C
#define GL_TEXTURE_MIN_FILTER 0x2801
#define GL_TEXTURE_MAG_FILTER 0x2800
#define GL_NEAREST 0x2600
#define GL_ARRAY_BUFFER 0x8892
#define GL_ELEMENT_ARRAY_BUFFER 0x8893
#define GL_STATIC_DRAW 0x88E4
#define GL_VERTEX_SHADER 0x8B31
#define GL_FRAGMENT_SHADER 0x8B30
#define GL_COMPILE_STATUS 0x8B81
#define GL_LINK_STATUS 0x8B82
#define GL_INFO_LOG_LENGTH 0x8B84
#define GL_TEXTURE0 0x84C0
#define GL_FRAMEBUFFER 0x8D40
#define GL_RENDERBUFFER 0x8D41
#define GL_COLOR_ATTACHMENT0 0x8CE0
#define GL_DEPTH_ATTACHMENT 0x8D00
#define GL_DEPTH_COMPONENT24 0x81A6
#define GL_FRAMEBUFFER_COMPLETE 0x8CD5
#define GL_MAJOR_VERSION 0x821B
#define GL_MINOR_VERSION 0x821C
#define GL_PROJECTION 0x1701
#define GL_MODELVIEW 0x1700

typedef char GLchar;
typedef UINT_PTR GLsizeiptr, GLintptr;

IMPORT HGLRC WINAPI wglCreateContext(HDC);
IMPORT BOOL WINAPI wglMakeCurrent(HDC, HGLRC);
IMPORT BOOL WINAPI wglDeleteContext(HGLRC);
IMPORT void *WINAPI wglGetProcAddress(LPCSTR);
IMPORT void WINAPI glViewport(int, int, int, int);
IMPORT void WINAPI glClearColor(float, float, float, float);
IMPORT void WINAPI glClear(unsigned);
IMPORT void WINAPI glEnable(unsigned);
IMPORT void WINAPI glDisable(unsigned);
IMPORT unsigned char WINAPI glIsEnabled(unsigned);
IMPORT void WINAPI glMatrixMode(unsigned);
IMPORT void WINAPI glLoadIdentity(void);
IMPORT void WINAPI glOrtho(double, double, double, double, double, double);
IMPORT void WINAPI glBegin(unsigned);
IMPORT void WINAPI glEnd(void);
IMPORT void WINAPI glColor3f(float, float, float);
IMPORT void WINAPI glVertex2f(float, float);
IMPORT void WINAPI glTexCoord2f(float, float);
IMPORT void WINAPI glReadPixels(int, int, int, int, unsigned, unsigned, void *);
IMPORT const char *WINAPI glGetString(unsigned);
IMPORT unsigned WINAPI glGetError(void);
IMPORT void WINAPI glGetIntegerv(unsigned, int *);
IMPORT void WINAPI glGenTextures(int, unsigned *);
IMPORT void WINAPI glBindTexture(unsigned, unsigned);
IMPORT void WINAPI glTexParameteri(unsigned, unsigned, int);
IMPORT void WINAPI glTexImage2D(unsigned, int, int, int, int, int, unsigned, unsigned, const void *);
IMPORT void WINAPI glDrawArrays(unsigned, int, int);
IMPORT void WINAPI glDrawElements(unsigned, int, unsigned, const void *);

#define GLFN(ret, name, args) static ret(WINAPI *name) args;
#define GLLOAD(name)                                     \
    do {                                                 \
        *(void **)&name = wglGetProcAddress(#name);      \
        if (!name) missing++;                            \
    } while (0)

GLFN(unsigned, glCreateShader, (unsigned))
GLFN(void, glShaderSource, (unsigned, int, const GLchar *const *, const int *))
GLFN(void, glCompileShader, (unsigned))
GLFN(void, glGetShaderiv, (unsigned, unsigned, int *))
GLFN(void, glGetShaderInfoLog, (unsigned, int, int *, GLchar *))
GLFN(unsigned, glCreateProgram, (void))
GLFN(void, glAttachShader, (unsigned, unsigned))
GLFN(void, glBindAttribLocation, (unsigned, unsigned, const GLchar *))
GLFN(void, glLinkProgram, (unsigned))
GLFN(void, glGetProgramiv, (unsigned, unsigned, int *))
GLFN(void, glUseProgram, (unsigned))
GLFN(int, glGetUniformLocation, (unsigned, const GLchar *))
GLFN(int, glGetAttribLocation, (unsigned, const GLchar *))
GLFN(void, glUniform1i, (int, int))
GLFN(void, glUniform1f, (int, float))
GLFN(void, glUniform2f, (int, float, float))
GLFN(void, glUniform4f, (int, float, float, float, float))
GLFN(void, glUniformMatrix4fv, (int, int, BYTE, const float *))
GLFN(void, glGenBuffers, (int, unsigned *))
GLFN(void, glBindBuffer, (unsigned, unsigned))
GLFN(void, glBufferData, (unsigned, GLsizeiptr, const void *, unsigned))
GLFN(void, glVertexAttribPointer, (unsigned, int, unsigned, BYTE, int, const void *))
GLFN(void, glEnableVertexAttribArray, (unsigned))
GLFN(void, glActiveTexture, (unsigned))
GLFN(void, glGenVertexArrays, (int, unsigned *))
GLFN(void, glBindVertexArray, (unsigned))
GLFN(void, glGenFramebuffers, (int, unsigned *))
GLFN(void, glBindFramebuffer, (unsigned, unsigned))
GLFN(void, glFramebufferTexture2D, (unsigned, unsigned, unsigned, unsigned, int))
GLFN(unsigned, glCheckFramebufferStatus, (unsigned))
GLFN(void, glGenRenderbuffers, (int, unsigned *))
GLFN(void, glBindRenderbuffer, (unsigned, unsigned))
GLFN(void, glRenderbufferStorage, (unsigned, unsigned, int, int))
GLFN(void, glFramebufferRenderbuffer, (unsigned, unsigned, unsigned, unsigned))
GLFN(void, glDrawArraysInstanced, (unsigned, int, int, int))
GLFN(void, glGenerateMipmap, (unsigned))

static int missing;

/* The 2.0 functions (shaders, buffers). */
static void load_gl2(void) {
    GLLOAD(glCreateShader);
    GLLOAD(glShaderSource);
    GLLOAD(glCompileShader);
    GLLOAD(glGetShaderiv);
    GLLOAD(glGetShaderInfoLog);
    GLLOAD(glCreateProgram);
    GLLOAD(glAttachShader);
    GLLOAD(glBindAttribLocation);
    GLLOAD(glLinkProgram);
    GLLOAD(glGetProgramiv);
    GLLOAD(glUseProgram);
    GLLOAD(glGetUniformLocation);
    GLLOAD(glGetAttribLocation);
    GLLOAD(glUniform1i);
    GLLOAD(glUniform1f);
    GLLOAD(glUniform2f);
    GLLOAD(glUniform4f);
    GLLOAD(glUniformMatrix4fv);
    GLLOAD(glGenBuffers);
    GLLOAD(glBindBuffer);
    GLLOAD(glBufferData);
    GLLOAD(glVertexAttribPointer);
    GLLOAD(glEnableVertexAttribArray);
    GLLOAD(glActiveTexture);
}

/* And 3.0's (vertex arrays, framebuffers, instancing). */
__attribute__((unused)) static void load_gl3(void) {
    load_gl2();
    GLLOAD(glGenVertexArrays);
    GLLOAD(glBindVertexArray);
    GLLOAD(glGenFramebuffers);
    GLLOAD(glBindFramebuffer);
    GLLOAD(glFramebufferTexture2D);
    GLLOAD(glCheckFramebufferStatus);
    GLLOAD(glGenRenderbuffers);
    GLLOAD(glBindRenderbuffer);
    GLLOAD(glRenderbufferStorage);
    GLLOAD(glFramebufferRenderbuffer);
    GLLOAD(glDrawArraysInstanced);
    GLLOAD(glGenerateMipmap);
}

int _fltused;

void *memset(void *d, int c, UINT_PTR n) {
    unsigned char *p = d;
    while (n--) *p++ = (unsigned char)c;
    return d;
}

void *memcpy(void *d, const void *s, UINT_PTR n) {
    unsigned char *p = d;
    const unsigned char *q = s;
    while (n--) *p++ = *q++;
    return d;
}

static HWND window;
static HDC dc;
static int failed;
static int width, height;

/* The pixel at window coordinates (x, y), counted from the bottom left,
 * as 0xRRGGBB. */
static unsigned pixel(int x, int y) {
    unsigned char rgba[4];
    glReadPixels(x, y, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, rgba);
    return (rgba[0] << 16) | (rgba[1] << 8) | rgba[2];
}

static int px(float x) { return (int)((x + 1.0f) * 0.5f * width); }
static int py(float y) { return (int)((y + 1.0f) * 0.5f * height); }

/* Each channel within 3 of what is wanted. */
static int near(unsigned got, unsigned want) {
    for (int shift = 0; shift < 24; shift += 8) {
        int a = (got >> shift) & 0xFF, b = (want >> shift) & 0xFF;
        if (a - b > 3 || b - a > 3) return 0;
    }
    return 1;
}

__attribute__((unused)) static void expect(float x, float y, unsigned want) {
    if (!near(pixel(px(x), py(y)), want)) failed++;
}

/* A shader of `kind` from `source`: 0 when it does not compile. */
static unsigned shader(unsigned kind, const char *source) {
    unsigned s = glCreateShader(kind);
    glShaderSource(s, 1, &source, 0);
    glCompileShader(s);
    int ok = 0;
    glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
    return ok ? s : 0;
}

/* A program of the two shaders; attribute 0 bound to `attrib0` when not
 * null. 0 when it does not link. */
__attribute__((unused)) static unsigned program(const char *vs, const char *fs, const char *attrib0) {
    unsigned v = shader(GL_VERTEX_SHADER, vs), f = shader(GL_FRAGMENT_SHADER, fs);
    if (!v || !f) return 0;
    unsigned p = glCreateProgram();
    glAttachShader(p, v);
    glAttachShader(p, f);
    if (attrib0) glBindAttribLocation(p, 0, attrib0);
    glLinkProgram(p);
    int ok = 0;
    glGetProgramiv(p, GL_LINK_STATUS, &ok);
    return ok ? p : 0;
}

static LRESULT WINAPI proc(HWND h, UINT m, WPARAM w, LPARAM l);

IMPORT BOOL WINAPI DestroyWindow(HWND);
IMPORT int WINAPI ReleaseDC(HWND, HDC);

typedef BOOL(WINAPI *ChoosePixelFormatARB)(HDC, const int *, const float *, UINT, int *, UINT *);

/* wglChoosePixelFormatARB's first format of `samples` samples a pixel
 * (double-buffered), found as on Windows: through a context made on a
 * throwaway window's plain format. 0 when there is none. */
static int multisample_format(const PIXELFORMATDESCRIPTOR *pfd, int samples) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcA;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "GLDUMMY";
    RegisterClassA(&wc);
    HWND dummy = CreateWindowExA(0, "GLDUMMY", "GLDUMMY", WS_OVERLAPPEDWINDOW, 0, 0, 16, 16, 0, 0, wc.hInstance, 0);
    HDC ddc = GetDC(dummy);
    int format = 0;
    int plain = ChoosePixelFormat(ddc, pfd);
    if (plain && SetPixelFormat(ddc, plain, pfd)) {
        HGLRC rc = wglCreateContext(ddc);
        if (rc && wglMakeCurrent(ddc, rc)) {
            ChoosePixelFormatARB choose = (ChoosePixelFormatARB)wglGetProcAddress("wglChoosePixelFormatARB");
            /* WGL_DRAW_TO_WINDOW, SUPPORT_OPENGL, DOUBLE_BUFFER,
             * SAMPLE_BUFFERS, SAMPLES. */
            const int attribs[] = {0x2001, 1, 0x2010, 1, 0x2011, 1, 0x2041, 1, 0x2042, samples, 0};
            UINT count = 0;
            if (!choose || !choose(ddc, attribs, 0, 1, &format, &count) || count == 0) format = 0;
            wglMakeCurrent(0, 0);
        }
        if (rc) wglDeleteContext(rc);
    }
    ReleaseDC(dummy, ddc);
    DestroyWindow(dummy);
    return format;
}

/* A window with a double-buffered pixel format set on its DC, of
 * `samples` samples a pixel (0: a plain one). */
static void open_window_samples(const char *title, int samples) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = title;
    RegisterClassA(&wc);
    window = CreateWindowExA(0, title, title, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 40, 40, 320, 280, 0, 0, wc.hInstance, 0);
    dc = GetDC(window);
    PIXELFORMATDESCRIPTOR pfd;
    memset(&pfd, 0, sizeof pfd);
    pfd.nSize = sizeof pfd;
    pfd.nVersion = 1;
    pfd.dwFlags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER;
    pfd.cColorBits = 32;
    pfd.cDepthBits = 24;
    pfd.cStencilBits = 8;
    pfd.cAccumBits = 64;
    int format = samples ? multisample_format(&pfd, samples) : ChoosePixelFormat(dc, &pfd);
    if (!format || !SetPixelFormat(dc, format, &pfd)) ExitProcess(100);
}

/* A window with a double-buffered pixel format set on its DC. */
static void open_window(const char *title) {
    open_window_samples(title, 0);
}

static void draw(void);

static LRESULT WINAPI proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_PAINT) {
        ValidateRect(h, 0);
        draw();
        return 0;
    }
    if (m == WM_DESTROY) {
        PostQuitMessage(failed);
        return 0;
    }
    return DefWindowProcA(h, m, w, l);
}

/* Draw, then run the window until it is closed: the exit code is the
 * number of checks that failed. */
static void run(void) {
    draw();
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess((UINT)msg.wParam);
}
