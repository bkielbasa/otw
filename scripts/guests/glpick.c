/* GLPICK.EXE (64-bit) and GLPICK32.EXE (32-bit): OpenGL 1.x's other
 * render modes and pixel maps (#174, #175). It picks with
 * glRenderMode(GL_SELECT), gluPickMatrix and the name stack as CAD
 * programs do, and checks the hit records (names and depths); it
 * reads a triangle and a glPassThrough back with GL_FEEDBACK; and in
 * the window it draws pixel rectangles through glPixelMap's maps: an
 * RGBA one with GL_MAP_COLOR (blue drawn magenta), a GL_COLOR_INDEX one
 * through the index-to-RGBA maps (orange), and a GL_STENCIL_INDEX one
 * through S_TO_S that a stencil test then lets green through. It checks
 * the frame with glReadPixels and when its window is closed ends with
 * the number of checks that failed. */
#include "glext.h"

#define GL_SELECT 0x1C02
#define GL_FEEDBACK 0x1C01
#define GL_RENDER 0x1C00
#define GL_3D_COLOR 0x0602
#define GL_POLYGON_TOKEN 0x0703
#define GL_PASS_THROUGH_TOKEN 0x0700
#define GL_VIEWPORT 0x0BA2
#define GL_MAP_COLOR 0x0D10
#define GL_MAP_STENCIL 0x0D11
#define GL_PIXEL_MAP_S_TO_S 0x0C71
#define GL_PIXEL_MAP_I_TO_R 0x0C72
#define GL_PIXEL_MAP_I_TO_G 0x0C73
#define GL_PIXEL_MAP_I_TO_B 0x0C74
#define GL_PIXEL_MAP_I_TO_A 0x0C75
#define GL_PIXEL_MAP_R_TO_R 0x0C76
#define GL_PIXEL_MAP_G_TO_G 0x0C77
#define GL_PIXEL_MAP_B_TO_B 0x0C78
#define GL_PIXEL_MAP_A_TO_A 0x0C79
#define GL_COLOR_INDEX 0x1900
#define GL_STENCIL_INDEX 0x1901
#define GL_STENCIL_BUFFER_BIT 0x0400
#define GL_STENCIL_TEST 0x0B90
#define GL_EQUAL 0x0202
#define GL_KEEP 0x1E00

IMPORT int WINAPI glRenderMode(unsigned);
IMPORT void WINAPI glSelectBuffer(int, unsigned *);
IMPORT void WINAPI glFeedbackBuffer(int, unsigned, float *);
IMPORT void WINAPI glInitNames(void);
IMPORT void WINAPI glPushName(unsigned);
IMPORT void WINAPI glLoadName(unsigned);
IMPORT void WINAPI glPassThrough(float);
IMPORT void WINAPI glPixelMapfv(unsigned, int, const float *);
IMPORT void WINAPI glPixelTransferi(unsigned, int);
IMPORT void WINAPI glDrawPixels(int, int, unsigned, unsigned, const void *);
IMPORT void WINAPI glRasterPos2i(int, int);
IMPORT void WINAPI glVertex3f(float, float, float);
IMPORT void WINAPI glClearStencil(int);
IMPORT void WINAPI glStencilFunc(unsigned, int, unsigned);
IMPORT void WINAPI glStencilOp(unsigned, unsigned, unsigned);
IMPORT void WINAPI gluPickMatrix(double, double, double, double, int *);

static void quad(float x0, float y0, float x1, float y1, float z) {
    glBegin(GL_QUADS);
    glVertex3f(x0, y0, z);
    glVertex3f(x1, y0, z);
    glVertex3f(x1, y1, z);
    glVertex3f(x0, y1, z);
    glEnd();
}

static void at(int x, int y, unsigned want) {
    if (!near(pixel(x, y), want)) failed++;
}

static int close(float a, float b) { return a - b < 0.01f && b - a < 0.01f; }

/* A hit record's depth near `z` (of 0..1). */
static int depth_near(unsigned word, double z) {
    double d = word / 4294967295.0;
    return d - z < 0.001 && z - d < 0.001;
}

static void projection(int pick_x, int pick_y) {
    glMatrixMode(GL_PROJECTION);
    glLoadIdentity();
    if (pick_x >= 0) {
        int viewport[4];
        glGetIntegerv(GL_VIEWPORT, viewport);
        gluPickMatrix(pick_x, pick_y, 4, 4, viewport);
    }
    glOrtho(0, width, 0, height, -10, 10);
    glMatrixMode(GL_MODELVIEW);
    glLoadIdentity();
}

static void pick(void) {
    /* Three named squares; the cursor at (40, 40) is over the first and
     * the third (behind it, eye z -5: depth 0.75). */
    static unsigned buffer[64];
    projection(40, 40);
    glSelectBuffer(64, buffer);
    glRenderMode(GL_SELECT);
    glInitNames();
    glPushName(0);
    glLoadName(1);
    quad(20, 20, 60, 60, 0);
    glLoadName(2);
    quad(100, 20, 140, 60, 0);
    glLoadName(3);
    quad(30, 30, 50, 50, -5);
    int hits = glRenderMode(GL_RENDER);
    if (hits != 2) failed++;
    if (buffer[0] != 1 || buffer[3] != 1 || !depth_near(buffer[1], 0.5) || !depth_near(buffer[2], 0.5)) failed++;
    if (buffer[4] != 1 || buffer[7] != 3 || !depth_near(buffer[5], 0.75) || !depth_near(buffer[6], 0.75)) failed++;
    projection(-1, -1);
}

static void feedback(void) {
    static float values[64];
    glFeedbackBuffer(64, GL_3D_COLOR, values);
    glRenderMode(GL_FEEDBACK);
    glColor3f(1, 0, 0);
    glBegin(GL_TRIANGLES);
    glVertex3f(10, 10, 0);
    glVertex3f(50, 10, 0);
    glVertex3f(10, 50, -5);
    glEnd();
    glPassThrough(7);
    int n = glRenderMode(GL_RENDER);
    /* The token, the count, three vertices of x, y, z and RGBA, then
     * the pass-through token and its value. */
    if (n != 2 + 3 * 7 + 2) failed++;
    if (!close(values[0], GL_POLYGON_TOKEN) || !close(values[1], 3)) failed++;
    if (!close(values[2], 10) || !close(values[3], 10) || !close(values[4], 0.5f) || !close(values[5], 1) || !close(values[6], 0)) failed++;
    if (!close(values[9], 50) || !close(values[18], 0.75f)) failed++;
    if (!close(values[23], GL_PASS_THROUGH_TOKEN) || !close(values[24], 7)) failed++;
}

static unsigned char block[20 * 20 * 4];

static void pixel_maps(void) {
    /* RGBA through the maps: red inverted, so blue is drawn magenta. */
    static const float invert[2] = {1, 0}, same[2] = {0, 1}, one[2] = {1, 1}, zero[2] = {0, 0}, half[2] = {0, 0.5f};
    glPixelMapfv(GL_PIXEL_MAP_R_TO_R, 2, invert);
    glPixelMapfv(GL_PIXEL_MAP_G_TO_G, 2, same);
    glPixelMapfv(GL_PIXEL_MAP_B_TO_B, 2, same);
    glPixelMapfv(GL_PIXEL_MAP_A_TO_A, 2, one);
    for (int i = 0; i < 20 * 20; i++) {
        block[i * 4] = 0;
        block[i * 4 + 1] = 0;
        block[i * 4 + 2] = 255;
        block[i * 4 + 3] = 255;
    }
    glPixelTransferi(GL_MAP_COLOR, 1);
    glRasterPos2i(160, 10);
    glDrawPixels(20, 20, GL_RGBA, GL_UNSIGNED_BYTE, block);
    /* Read back through them too: magenta's red of one reads zero. */
    unsigned char rgba[4];
    glReadPixels(170, 20, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, rgba);
    if (rgba[0] != 0 || rgba[2] != 255) failed++;
    glPixelTransferi(GL_MAP_COLOR, 0);

    /* Colour index 1, through the index-to-RGBA maps: orange. */
    glPixelMapfv(GL_PIXEL_MAP_I_TO_R, 2, one);
    glPixelMapfv(GL_PIXEL_MAP_I_TO_G, 2, half);
    glPixelMapfv(GL_PIXEL_MAP_I_TO_B, 2, zero);
    glPixelMapfv(GL_PIXEL_MAP_I_TO_A, 2, one);
    for (int i = 0; i < 20 * 20; i++) block[i] = 1;
    glRasterPos2i(190, 10);
    glDrawPixels(20, 20, GL_COLOR_INDEX, GL_UNSIGNED_BYTE, block);

    /* Stencil index 1 drawn as 5 (S_TO_S); green drawn where it is 5. */
    static const float to_five[2] = {0, 5};
    glPixelMapfv(GL_PIXEL_MAP_S_TO_S, 2, to_five);
    glPixelTransferi(GL_MAP_STENCIL, 1);
    glRasterPos2i(220, 10);
    glDrawPixels(20, 20, GL_STENCIL_INDEX, GL_UNSIGNED_BYTE, block);
    glPixelTransferi(GL_MAP_STENCIL, 0);
    unsigned char s = 0;
    glReadPixels(230, 20, 1, 1, GL_STENCIL_INDEX, GL_UNSIGNED_BYTE, &s);
    if (s != 5) failed++;
    glEnable(GL_STENCIL_TEST);
    glStencilFunc(GL_EQUAL, 5, 0xFF);
    glStencilOp(GL_KEEP, GL_KEEP, GL_KEEP);
    glColor3f(0, 1, 0);
    quad(215, 10, 245, 30, 0);
    glDisable(GL_STENCIL_TEST);
}

static void draw(void) {
    RECT r;
    GetClientRect(window, &r);
    width = r.right;
    height = r.bottom;
    glViewport(0, 0, width, height);
    glClearColor(0, 0, 0, 1);
    glClearStencil(0);
    glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT | GL_STENCIL_BUFFER_BIT);
    failed = 0;
    pick();
    feedback();
    pixel_maps();
    at(30, 30, 0x000000);   /* selection and feedback drew nothing */
    at(170, 20, 0xFF00FF);  /* blue through R_TO_R */
    at(200, 20, 0xFF8000);  /* index 1 through I_TO_R, I_TO_G... */
    at(230, 20, 0x00FF00);  /* the stencil S_TO_S made 5 */
    at(217, 20, 0x000000);  /* outside it */
    if (glGetError() != 0) failed++;
    SwapBuffers(dc);
}

void start(void) {
    open_window("GLPICK");
    HGLRC rc = wglCreateContext(dc);
    if (!rc || !wglMakeCurrent(dc, rc)) ExitProcess(101);
    run();
}
