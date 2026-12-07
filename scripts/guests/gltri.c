/* GLTRI.EXE (64-bit) and GLTRI32.EXE (32-bit): a small OpenGL 1.1
 * program for OTW's opengl32. It sets a pixel format on its window, makes
 * a context current and draws one frame: a dark blue clear, a smooth
 * shaded triangle (immediate mode), a yellow square from vertex arrays
 * (glDrawArrays), a white square with glRectf moved by glTranslatef and
 * glRotatef, and a green square through a display list, depth-tested
 * behind a nearer magenta one. It checks the frame with glReadPixels,
 * shows it with SwapBuffers, and when its window is closed ends with the
 * number of checks that failed (0: all passed). */
#include "win.h"

#define GL_COLOR_BUFFER_BIT 0x4000
#define GL_DEPTH_BUFFER_BIT 0x0100
#define GL_TRIANGLES 4
#define GL_QUADS 7
#define GL_DEPTH_TEST 0x0B71
#define GL_PROJECTION 0x1701
#define GL_MODELVIEW 0x1700
#define GL_VERTEX_ARRAY 0x8074
#define GL_FLOAT 0x1406
#define GL_RGBA 0x1908
#define GL_UNSIGNED_BYTE 0x1401
#define GL_VERSION 0x1F02
#define GL_COMPILE 0x1300

IMPORT HGLRC WINAPI wglCreateContext(HDC);
IMPORT BOOL WINAPI wglMakeCurrent(HDC, HGLRC);
IMPORT void WINAPI glViewport(int, int, int, int);
IMPORT void WINAPI glClearColor(float, float, float, float);
IMPORT void WINAPI glClear(unsigned);
IMPORT void WINAPI glEnable(unsigned);
IMPORT void WINAPI glMatrixMode(unsigned);
IMPORT void WINAPI glLoadIdentity(void);
IMPORT void WINAPI glOrtho(double, double, double, double, double, double);
IMPORT void WINAPI glBegin(unsigned);
IMPORT void WINAPI glEnd(void);
IMPORT void WINAPI glColor3f(float, float, float);
IMPORT void WINAPI glColor3ub(unsigned char, unsigned char, unsigned char);
IMPORT void WINAPI glVertex2f(float, float);
IMPORT void WINAPI glVertex3d(double, double, double);
IMPORT void WINAPI glEnableClientState(unsigned);
IMPORT void WINAPI glVertexPointer(int, unsigned, int, const void *);
IMPORT void WINAPI glDrawArrays(unsigned, int, int);
IMPORT void WINAPI glPushMatrix(void);
IMPORT void WINAPI glPopMatrix(void);
IMPORT void WINAPI glTranslatef(float, float, float);
IMPORT void WINAPI glRotatef(float, float, float, float);
IMPORT void WINAPI glRectf(float, float, float, float);
IMPORT unsigned WINAPI glGenLists(int);
IMPORT void WINAPI glNewList(unsigned, unsigned);
IMPORT void WINAPI glEndList(void);
IMPORT void WINAPI glCallList(unsigned);
IMPORT void WINAPI glReadPixels(int, int, int, int, unsigned, unsigned, void *);
IMPORT const char *WINAPI glGetString(unsigned);
IMPORT unsigned WINAPI glGetError(void);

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

static const float square[8] = {-0.95f, 0.6f, -0.6f, 0.6f, -0.6f, 0.95f, -0.95f, 0.95f};

/* The pixel at window coordinates (x, y), counted from the bottom left,
 * as 0xRRGGBB. */
static unsigned pixel(int x, int y) {
    unsigned char rgba[4];
    glReadPixels(x, y, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, rgba);
    return (rgba[0] << 16) | (rgba[1] << 8) | rgba[2];
}

/* Where a point in [-1, 1] lands. */
static int px(float x) { return (int)((x + 1.0f) * 0.5f * width); }
static int py(float y) { return (int)((y + 1.0f) * 0.5f * height); }

static void expect(float x, float y, unsigned want) {
    unsigned got = pixel(px(x), py(y));
    if (got != want) failed++;
}

static void draw(void) {
    RECT r;
    GetClientRect(window, &r);
    width = r.right;
    height = r.bottom;
    glViewport(0, 0, width, height);
    glClearColor(0.0f, 0.0f, 0.5f, 1.0f);
    glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);
    glMatrixMode(GL_PROJECTION);
    glLoadIdentity();
    glOrtho(-1.0, 1.0, -1.0, 1.0, -1.0, 1.0);
    glMatrixMode(GL_MODELVIEW);
    glLoadIdentity();

    glBegin(GL_TRIANGLES);
    glColor3f(1.0f, 0.0f, 0.0f);
    glVertex2f(-0.5f, -0.9f);
    glColor3f(0.0f, 1.0f, 0.0f);
    glVertex2f(0.5f, -0.9f);
    glColor3f(0.0f, 0.0f, 1.0f);
    glVertex2f(0.0f, 0.4f);
    glEnd();

    glColor3ub(255, 255, 0);
    glEnableClientState(GL_VERTEX_ARRAY);
    glVertexPointer(2, GL_FLOAT, 0, square);
    glDrawArrays(GL_QUADS, 0, 4);

    glPushMatrix();
    glTranslatef(0.75f, 0.75f, 0.0f);
    glRotatef(45.0f, 0.0f, 0.0f, 1.0f);
    glColor3f(1.0f, 1.0f, 1.0f);
    glRectf(-0.1f, -0.1f, 0.1f, 0.1f);
    glPopMatrix();

    /* Depth: a nearer magenta square (z 0.5: glOrtho looks down -z, so
     * larger z is nearer), then a green one behind it from a display
     * list. */
    glEnable(GL_DEPTH_TEST);
    glColor3f(1.0f, 0.0f, 1.0f);
    glBegin(GL_QUADS);
    glVertex3d(0.6, -0.95, 0.5);
    glVertex3d(0.95, -0.95, 0.5);
    glVertex3d(0.95, -0.6, 0.5);
    glVertex3d(0.6, -0.6, 0.5);
    glEnd();
    unsigned list = glGenLists(1);
    glNewList(list, GL_COMPILE);
    glColor3f(0.0f, 1.0f, 0.0f);
    glBegin(GL_QUADS);
    glVertex3d(0.5, -0.9, -0.5);
    glVertex3d(0.9, -0.9, -0.5);
    glVertex3d(0.9, -0.5, -0.5);
    glVertex3d(0.5, -0.5, -0.5);
    glEnd();
    glEndList();
    glCallList(list);

    failed = 0;
    expect(-0.98f, 0.0f, 0x000080);   /* the clear colour */
    expect(-0.8f, 0.8f, 0xFFFF00);    /* vertex arrays */
    expect(0.75f, 0.75f, 0xFFFFFF);   /* glRectf, rotated */
    expect(0.84f, 0.84f, 0x000080);   /* the unrotated square's corner, not the diamond's */
    expect(0.7f, -0.7f, 0xFF00FF);    /* nearer magenta in front of green */
    expect(0.55f, -0.55f, 0x00FF00);  /* green where magenta isn't */
    unsigned mid = pixel(px(0.0f), py(-0.5f));
    /* Smooth shading: some of each colour in the triangle's middle. */
    if (!((mid >> 16) & 0xFF) || !((mid >> 8) & 0xFF) || !(mid & 0xFF)) failed++;
    if (glGetError() != 0) failed++;
    SwapBuffers(dc);
}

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

void start(void) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "GLTRI";
    RegisterClassA(&wc);
    window = CreateWindowExA(0, "GLTRI", "OpenGL test", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 40, 40, 320, 280, 0, 0,
                             wc.hInstance, 0);
    dc = GetDC(window);
    PIXELFORMATDESCRIPTOR pfd;
    memset(&pfd, 0, sizeof pfd);
    pfd.nSize = sizeof pfd;
    pfd.nVersion = 1;
    pfd.dwFlags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER;
    pfd.cColorBits = 32;
    pfd.cDepthBits = 24;
    int format = ChoosePixelFormat(dc, &pfd);
    if (!format || !SetPixelFormat(dc, format, &pfd)) ExitProcess(100);
    HGLRC rc = wglCreateContext(dc);
    if (!rc || !wglMakeCurrent(dc, rc)) ExitProcess(101);
    const char *version = glGetString(GL_VERSION);
    /* 1.1 or later (a context reports the newest it has). */
    if (!version || version[0] < '1' || version[0] > '9') ExitProcess(102);
    draw();
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess((UINT)msg.wParam);
}
