/* GLPICK.EXE (64-bit) and GLPICK32.EXE (32-bit): OpenGL 1.x's other
 * render modes and pixel maps (#174, #175). It picks with
 * glRenderMode(GL_SELECT), gluPickMatrix and the name stack as CAD
 * programs do, and checks the hit records (names and depths); it
 * reads a triangle and a glPassThrough back with GL_FEEDBACK; and in
 * the window it draws pixel rectangles through glPixelMap's maps: an
 * RGBA one with GL_MAP_COLOR (blue drawn magenta), a GL_COLOR_INDEX one
 * through the index-to-RGBA maps (orange), and a GL_STENCIL_INDEX one
 * through S_TO_S that a stencil test then lets green through. For
 * #196-#198 it clips a yellow square in half with a user clip plane
 * (and checks that selection and feedback clip the same way), outlines
 * two squares made of triangles in cyan with glPolygonMode(GL_LINE),
 * their inner diagonals hidden by edge flags (glEdgeFlag, and
 * glEdgeFlagPointer with glDrawArrays), and reads the selection and
 * feedback buffers' addresses back with glGetPointerv. For #210 its
 * window has a pixel format of four samples a pixel (from
 * wglChoosePixelFormatARB), so all of the above is drawn into a
 * multisample window, and a green triangle's edge comes out half green;
 * for #211 it draws a tilted grey quad with its outline in white over
 * it, pulled forward by GL_POLYGON_OFFSET_LINE (the hidden-line
 * drawing), and two quads lit two-sided, the one facing away red by
 * its back material. For #229 it reads OpenGL 1.1's other state back:
 * a light (glGetLightfv/iv, the position in eye coordinates), the
 * texture environment, coordinate generation and a texture's parameters
 * (glGetTexEnviv, glGetTexGenfv, glGetTexParameteriv), an evaluator
 * map (glGetMapiv/fv) and the polygon stipple (glGetPolygonStipple).
 * For #239-#241 it fills a Bezier patch in purple with glMap2f's
 * maps over glMapGrid2f's grid (glEvalMesh2) and evaluates a curve
 * with glEvalCoord1f, flat-shades a quad by its first vertex under
 * glProvokingVertex(GL_FIRST_VERTEX_CONVENTION), and draws a texture
 * whose GL_TEXTURE_BASE_LEVEL is 1 in its level 1's green.
 * It checks the frame with glReadPixels and when its window is closed
 * ends with the number of checks that failed. */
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
#define GL_CLIP_PLANE0 0x3000
#define GL_MAX_CLIP_PLANES 0x0D32
#define GL_LINE 0x1B01
#define GL_FILL 0x1B02
#define GL_FRONT_AND_BACK 0x0408
#define GL_LINE_RESET_TOKEN 0x0707
#define GL_LINE_TOKEN 0x0702
#define GL_2D 0x0600
#define GL_VERTEX_ARRAY 0x8074
#define GL_EDGE_FLAG_ARRAY 0x8079
#define GL_FEEDBACK_BUFFER_POINTER 0x0DF0
#define GL_SELECTION_BUFFER_POINTER 0x0DF3
#define GL_EDGE_FLAG_ARRAY_POINTER 0x8093
#define GL_SAMPLES 0x80A9
#define GL_SAMPLE_BUFFERS 0x80A8
#define GL_POLYGON_OFFSET_LINE 0x2A02
#define GL_LIGHTING 0x0B50
#define GL_LIGHT_MODEL_TWO_SIDE 0x0B52
#define GL_LIGHT_MODEL_AMBIENT 0x0B53
#define GL_FRONT 0x0404
#define GL_BACK 0x0405
#define GL_EMISSION 0x1600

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
IMPORT void WINAPI glClipPlane(unsigned, const double *);
IMPORT void WINAPI glGetClipPlane(unsigned, double *);
IMPORT void WINAPI glEdgeFlag(unsigned char);
IMPORT void WINAPI glEdgeFlagPointer(int, const void *);
IMPORT void WINAPI glGetPointerv(unsigned, void **);
IMPORT void WINAPI glPolygonMode(unsigned, unsigned);
IMPORT void WINAPI glEnableClientState(unsigned);
IMPORT void WINAPI glDisableClientState(unsigned);
IMPORT void WINAPI glVertexPointer(int, unsigned, int, const void *);
IMPORT void WINAPI glPushMatrix(void);
IMPORT void WINAPI glPopMatrix(void);
IMPORT void WINAPI glTranslatef(float, float, float);
IMPORT void WINAPI glPolygonOffset(float, float);
IMPORT void WINAPI glLightModeli(unsigned, int);
IMPORT void WINAPI glLightModelfv(unsigned, const float *);
IMPORT void WINAPI glMaterialfv(unsigned, unsigned, const float *);
IMPORT void WINAPI glGetMaterialfv(unsigned, unsigned, float *);
IMPORT void WINAPI glGetMaterialiv(unsigned, unsigned, int *);
IMPORT void WINAPI glGetFloatv(unsigned, float *);
IMPORT void WINAPI glLightfv(unsigned, unsigned, const float *);
IMPORT void WINAPI glGetLightfv(unsigned, unsigned, float *);
IMPORT void WINAPI glGetLightiv(unsigned, unsigned, int *);
IMPORT void WINAPI glTexEnvi(unsigned, unsigned, int);
IMPORT void WINAPI glGetTexEnviv(unsigned, unsigned, int *);
IMPORT void WINAPI glTexGenfv(unsigned, unsigned, const float *);
IMPORT void WINAPI glGetTexGenfv(unsigned, unsigned, float *);
IMPORT void WINAPI glGetTexParameteriv(unsigned, unsigned, int *);
IMPORT void WINAPI glMap1f(unsigned, float, float, int, int, const float *);
IMPORT void WINAPI glGetMapiv(unsigned, unsigned, int *);
IMPORT void WINAPI glGetMapfv(unsigned, unsigned, float *);
IMPORT void WINAPI glPolygonStipple(const unsigned char *);
IMPORT void WINAPI glGetPolygonStipple(unsigned char *);
IMPORT void WINAPI glMap2f(unsigned, float, float, int, int, float, float, int, int, const float *);
IMPORT void WINAPI glMapGrid2f(int, float, float, int, float, float);
IMPORT void WINAPI glEvalMesh2(unsigned, int, int, int, int);
IMPORT void WINAPI glEvalCoord1f(float);
IMPORT void WINAPI glShadeModel(unsigned);

#define GL_LIGHT1 0x4001
#define GL_SPECULAR 0x1202
#define GL_POSITION 0x1203
#define GL_SPOT_CUTOFF 0x1206
#define GL_TEXTURE_ENV 0x2300
#define GL_TEXTURE_ENV_MODE 0x2200
#define GL_DECAL 0x2101
#define GL_MODULATE 0x2100
#define GL_S 0x2000
#define GL_OBJECT_PLANE 0x2501
#define GL_TEXTURE_MAG_FILTER 0x2800
#define GL_TEXTURE_WRAP_S 0x2802
#define GL_NEAREST 0x2600
#define GL_CLAMP 0x2900
#define GL_REPEAT 0x2901
#define GL_MAP1_VERTEX_3 0x0D97
#define GL_ORDER 0x0A01
#define GL_COEFF 0x0A00
#define GL_DOMAIN 0x0A02
#define GL_MAP1_COLOR_4 0x0D90
#define GL_MAP2_COLOR_4 0x0DB0
#define GL_MAP2_VERTEX_3 0x0DB7
#define GL_MAP2_GRID_SEGMENTS 0x0DD3
#define GL_LINE_STRIP 3
#define GL_FLAT 0x1D00
#define GL_SMOOTH 0x1D01
#define GL_FIRST_VERTEX_CONVENTION 0x8E4D
#define GL_LAST_VERTEX_CONVENTION 0x8E4E
#define GL_PROVOKING_VERTEX 0x8E4F
#define GL_TEXTURE_BASE_LEVEL 0x813C
#define GL_REPLACE 0x1E01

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

/* #196: a user clip plane, x <= 300, in eye coordinates. A yellow
 * square across it keeps its left half; picking right of the plane
 * hits nothing, left of it the square; a triangle cut by it comes back
 * from feedback as a polygon of four. */
static void clip_planes(void) {
    static const double plane[4] = {-1, 0, 0, 300};
    double back[4] = {0, 0, 0, 0};
    int planes = 0;
    glGetIntegerv(GL_MAX_CLIP_PLANES, &planes);
    if (planes < 6) failed++;
    glClipPlane(GL_CLIP_PLANE0, plane);
    glGetClipPlane(GL_CLIP_PLANE0, back);
    if (back[0] != -1 || back[3] != 300) failed++;
    glEnable(GL_CLIP_PLANE0);
    glColor3f(1, 1, 0);
    quad(260, 100, 340, 140, 0);

    static unsigned buffer[16];
    for (int x = 280; x <= 320; x += 40) {
        projection(x, 120);
        glSelectBuffer(16, buffer);
        glRenderMode(GL_SELECT);
        glInitNames();
        glPushName(4);
        quad(260, 100, 340, 140, 0);
        int hits = glRenderMode(GL_RENDER);
        if (hits != (x < 300 ? 1 : 0)) failed++;
    }
    projection(-1, -1);
    void *pointer = 0;
    glGetPointerv(GL_SELECTION_BUFFER_POINTER, &pointer);
    if (pointer != buffer) failed++;

    static float values[32];
    glFeedbackBuffer(32, GL_2D, values);
    glRenderMode(GL_FEEDBACK);
    glBegin(GL_TRIANGLES);
    glVertex3f(260, 100, 0);
    glVertex3f(340, 100, 0);
    glVertex3f(260, 180, 0);
    glEnd();
    int n = glRenderMode(GL_RENDER);
    if (n != 2 + 4 * 2 || !close(values[0], GL_POLYGON_TOKEN) || !close(values[1], 4)) failed++;
    if (!close(values[4], 300) || !close(values[5], 100) || !close(values[6], 300) || !close(values[7], 140)) failed++;
    glGetPointerv(GL_FEEDBACK_BUFFER_POINTER, &pointer);
    if (pointer != values) failed++;
    glDisable(GL_CLIP_PLANE0);
}

/* #197: two squares of two triangles each, outlined: the diagonal they
 * share is an inner edge, its edge flags off. The first by glEdgeFlag,
 * the second from arrays with glEdgeFlagPointer; feedback gives the
 * second's four edges and no fifth. Corners at pixel centres, so
 * that each edge is one row or column of pixels. */
static const float square_xy[12] = {20.5f, 160.5f, 60.5f, 160.5f, 60.5f, 200.5f, 20.5f, 160.5f, 60.5f, 200.5f, 20.5f, 200.5f};
static const unsigned char square_flags[6] = {1, 1, 0, 0, 1, 1};

static void outlined(float dx) {
    float xy[12];
    for (int i = 0; i < 12; i++) xy[i] = square_xy[i] + (i % 2 == 0 ? dx : 0);
    glBegin(GL_TRIANGLES);
    for (int i = 0; i < 6; i++) {
        glEdgeFlag(square_flags[i]);
        glVertex2f(xy[2 * i], xy[2 * i + 1]);
    }
    glEnd();
    glEdgeFlag(1);
}

static void edge_flags(void) {
    glPolygonMode(GL_FRONT_AND_BACK, GL_LINE);
    glColor3f(0, 1, 1);
    outlined(0);
    glVertexPointer(2, GL_FLOAT, 0, square_xy);
    glEdgeFlagPointer(0, square_flags);
    glEnableClientState(GL_VERTEX_ARRAY);
    glEnableClientState(GL_EDGE_FLAG_ARRAY);
    glPushMatrix();
    glTranslatef(60, 0, 0);
    glDrawArrays(GL_TRIANGLES, 0, 6);
    glPopMatrix();
    void *pointer = 0;
    glGetPointerv(GL_EDGE_FLAG_ARRAY_POINTER, &pointer);
    if (pointer != (void *)square_flags) failed++;

    static float values[64];
    glFeedbackBuffer(64, GL_2D, values);
    glRenderMode(GL_FEEDBACK);
    glDrawArrays(GL_TRIANGLES, 0, 6);
    int n = glRenderMode(GL_RENDER);
    if (n != 4 * 5) failed++;
    int resets = 0;
    for (int i = 0; i < n; i += 5) resets += close(values[i], GL_LINE_RESET_TOKEN);
    if (resets != 2) failed++;
    glDisableClientState(GL_EDGE_FLAG_ARRAY);
    glDisableClientState(GL_VERTEX_ARRAY);
    glPolygonMode(GL_FRONT_AND_BACK, GL_FILL);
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

/* #210: the window's four samples; a green triangle whose long edge
 * runs through the centres of the pixels whose x + y is 229: two
 * samples of four covered there. */
static void multisample_window(void) {
    int samples = 0, buffers = 0;
    glGetIntegerv(GL_SAMPLES, &samples);
    glGetIntegerv(GL_SAMPLE_BUFFERS, &buffers);
    if (samples != 4 || buffers != 1) failed++;
    glColor3f(0, 1, 0);
    glBegin(GL_TRIANGLES);
    glVertex3f(150, 40, 0);
    glVertex3f(190, 40, 0);
    glVertex3f(150, 80, 0);
    glEnd();
}

/* #211: a grey quad tilted in depth, then its outline in white with
 * glPolygonMode(GL_LINE), pulled forward by the line offset: the depth
 * test (GL_LESS) lets every edge pixel through. Corners at pixel
 * centres, so that each edge is a row or column. */
static void tilted(float x0, float y0, float x1, float y1) {
    glBegin(GL_QUADS);
    glVertex3f(x0, y0, (x0 - 200) * 0.05f);
    glVertex3f(x1, y0, (x1 - 200) * 0.05f);
    glVertex3f(x1, y1, (x1 - 200) * 0.05f);
    glVertex3f(x0, y1, (x0 - 200) * 0.05f);
    glEnd();
}

static void hidden_line(void) {
    glEnable(GL_DEPTH_TEST);
    glColor3f(0.5f, 0.5f, 0.5f);
    tilted(160.5f, 100.5f, 240.5f, 140.5f);
    glPolygonMode(GL_FRONT_AND_BACK, GL_LINE);
    glEnable(GL_POLYGON_OFFSET_LINE);
    glPolygonOffset(-1, -1);
    glColor3f(1, 1, 1);
    tilted(160.5f, 100.5f, 240.5f, 140.5f);
    glDisable(GL_POLYGON_OFFSET_LINE);
    glPolygonMode(GL_FRONT_AND_BACK, GL_FILL);
    glDisable(GL_DEPTH_TEST);
}

/* #211: two-sided lighting, no light on: a face's colour is its
 * material's emission, green in front and red at the back; the left
 * quad goes clockwise (its back is seen), the right one not. #224: the
 * materials and the light model read back as set. */
static void two_sided(void) {
    static const float none[4] = {0, 0, 0, 1}, green[4] = {0, 1, 0, 1}, red[4] = {1, 0, 0, 1};
    glEnable(GL_LIGHTING);
    glLightModelfv(GL_LIGHT_MODEL_AMBIENT, none);
    glLightModeli(GL_LIGHT_MODEL_TWO_SIDE, 1);
    glMaterialfv(GL_FRONT, GL_EMISSION, green);
    glMaterialfv(GL_BACK, GL_EMISSION, red);
    float got[4] = {-1, -1, -1, -1}, ambient[4] = {-1, -1, -1, -1};
    int igot[4] = {0, 0, 0, 0}, two_side = 0;
    glGetMaterialfv(GL_BACK, GL_EMISSION, got);
    if (got[0] != 1 || got[1] != 0 || got[2] != 0 || got[3] != 1) failed++;
    glGetMaterialiv(GL_FRONT, GL_EMISSION, igot);
    if (igot[0] != 0 || igot[1] != 0x7FFFFFFF || igot[2] != 0) failed++;
    glGetIntegerv(GL_LIGHT_MODEL_TWO_SIDE, &two_side);
    if (two_side != 1) failed++;
    glGetFloatv(GL_LIGHT_MODEL_AMBIENT, ambient);
    if (ambient[0] != 0 || ambient[3] != 1) failed++;
    glBegin(GL_QUADS);
    glVertex3f(150, 160, 0);
    glVertex3f(150, 200, 0);
    glVertex3f(190, 200, 0);
    glVertex3f(190, 160, 0);
    glEnd();
    quad(200, 160, 240, 200, 0);
    glMaterialfv(GL_BACK, GL_EMISSION, none);
    glMaterialfv(GL_FRONT, GL_EMISSION, none);
    glLightModeli(GL_LIGHT_MODEL_TWO_SIDE, 0);
    glDisable(GL_LIGHTING);
}

/* #229: OpenGL 1.1's state read back as set. */
static void getters(void) {
    static const float specular[4] = {1, 0.5f, 0, 1}, place[4] = {1, 2, 3, 1}, plane[4] = {0.25f, 0, 2, 1};
    float f[9];
    int i[4];
    unsigned char stipple[128], back[128];
    /* A light: colours as integers over the whole range; its position
     * taken into eye coordinates by the modelview of the time. */
    glLightfv(GL_LIGHT1, GL_SPECULAR, specular);
    glGetLightiv(GL_LIGHT1, GL_SPECULAR, i);
    if (i[0] != 0x7FFFFFFF || i[1] != 0x40000000 || i[2] != 0 || i[3] != 0x7FFFFFFF) failed++;
    glMatrixMode(GL_MODELVIEW);
    glPushMatrix();
    glLoadIdentity();
    glTranslatef(10, 0, 0);
    glLightfv(GL_LIGHT1, GL_POSITION, place);
    glPopMatrix();
    glGetLightfv(GL_LIGHT1, GL_POSITION, f);
    if (f[0] != 11 || f[1] != 2 || f[2] != 3 || f[3] != 1) failed++;
    glGetLightfv(GL_LIGHT1, GL_SPOT_CUTOFF, f);
    if (f[0] != 180) failed++;
    /* The texture environment and coordinate generation. */
    glTexEnvi(GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, GL_DECAL);
    i[0] = 0;
    glGetTexEnviv(GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, i);
    if (i[0] != GL_DECAL) failed++;
    glTexEnvi(GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, GL_MODULATE);
    glTexGenfv(GL_S, GL_OBJECT_PLANE, plane);
    glGetTexGenfv(GL_S, GL_OBJECT_PLANE, f);
    if (f[0] != 0.25f || f[1] != 0 || f[2] != 2 || f[3] != 1) failed++;
    /* A texture's parameters. */
    unsigned texture;
    glGenTextures(1, &texture);
    glBindTexture(GL_TEXTURE_2D, texture);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP);
    glGetTexParameteriv(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, i);
    if (i[0] != GL_NEAREST) failed++;
    glGetTexParameteriv(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, i);
    if (i[0] != GL_CLAMP) failed++;
    glBindTexture(GL_TEXTURE_2D, 0);
    /* An evaluator map: three points of three values, four floats
     * apart, read back packed. */
    float points[12] = {0, 1, 2, 9, 3, 4, 5, 9, 6, 7, 8, 9};
    glMap1f(GL_MAP1_VERTEX_3, -1, 3, 4, 3, points);
    glGetMapiv(GL_MAP1_VERTEX_3, GL_ORDER, i);
    if (i[0] != 3) failed++;
    glGetMapfv(GL_MAP1_VERTEX_3, GL_DOMAIN, f);
    if (f[0] != -1 || f[1] != 3) failed++;
    glGetMapfv(GL_MAP1_VERTEX_3, GL_COEFF, f);
    for (int k = 0; k < 9; k++) {
        if (f[k] != k) failed++;
    }
    /* The polygon stipple, byte for byte. */
    for (int k = 0; k < 128; k++) {
        stipple[k] = (unsigned char)(k * 37 + 11);
        back[k] = 0;
    }
    glPolygonStipple(stipple);
    glGetPolygonStipple(back);
    for (int k = 0; k < 128; k++) {
        if (back[k] != stipple[k]) {
            failed++;
            break;
        }
    }
}

/* #239: a patch over (10, 203)-(50, 225) filled purple by its maps,
 * and a curve evaluated point by point along y = 229.5. */
static void evaluators(void) {
    static const float corners[12] = {10, 203, 0, 10, 225, 0, 50, 203, 0, 50, 225, 0};
    static const float purple[4] = {0.5f, 0, 1, 1};
    static const float line[6] = {10, 229.5, 0, 50, 229.5, 0};
    int segments[2] = {0, 0};
    glMap2f(GL_MAP2_VERTEX_3, 0, 1, 6, 2, 0, 1, 3, 2, corners);
    glMap2f(GL_MAP2_COLOR_4, 0, 1, 4, 1, 0, 1, 4, 1, purple);
    glEnable(GL_MAP2_VERTEX_3);
    glEnable(GL_MAP2_COLOR_4);
    glMapGrid2f(4, 0, 1, 2, 0, 1);
    glGetIntegerv(GL_MAP2_GRID_SEGMENTS, segments);
    if (segments[0] != 4 || segments[1] != 2) failed++;
    glColor3f(1, 1, 1);
    glEvalMesh2(GL_FILL, 0, 4, 0, 2);
    glDisable(GL_MAP2_VERTEX_3);
    glDisable(GL_MAP2_COLOR_4);
    glMap1f(GL_MAP1_VERTEX_3, 0, 1, 3, 2, line);
    glEnable(GL_MAP1_VERTEX_3);
    glBegin(GL_LINE_STRIP);
    for (int k = 0; k <= 8; k++) glEvalCoord1f(k / 8.0f);
    glEnd();
    glDisable(GL_MAP1_VERTEX_3);
}

/* #240: a flat quad over (60, 203)-(100, 225) in its first vertex's
 * orange; #241: one over (110, 203)-(150, 225) textured by level 1. */
static void provoking_and_base_level(void) {
    void (WINAPI *provoking)(unsigned) = (void (WINAPI *)(unsigned))wglGetProcAddress("glProvokingVertex");
    int convention = 0;
    if (!provoking) {
        failed++;
    } else {
        provoking(GL_FIRST_VERTEX_CONVENTION);
        glGetIntegerv(GL_PROVOKING_VERTEX, &convention);
        if (convention != GL_FIRST_VERTEX_CONVENTION) failed++;
        glShadeModel(GL_FLAT);
        glBegin(GL_QUADS);
        glColor3f(1, 128 / 255.0f, 0);
        glVertex3f(60, 203, 0);
        glColor3f(1, 1, 1);
        glVertex3f(100, 203, 0);
        glVertex3f(100, 225, 0);
        glVertex3f(60, 225, 0);
        glEnd();
        glShadeModel(GL_SMOOTH);
        provoking(GL_LAST_VERTEX_CONVENTION);
    }
    static unsigned red[16], green[4];
    for (int k = 0; k < 16; k++) red[k] = 0xFF0000FF;
    for (int k = 0; k < 4; k++) green[k] = 0xFF00FF00;
    unsigned texture;
    glGenTextures(1, &texture);
    glBindTexture(GL_TEXTURE_2D, texture);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, 4, 4, 0, GL_RGBA, GL_UNSIGNED_BYTE, red);
    glTexImage2D(GL_TEXTURE_2D, 1, GL_RGBA, 2, 2, 0, GL_RGBA, GL_UNSIGNED_BYTE, green);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_BASE_LEVEL, 1);
    glTexEnvi(GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, GL_REPLACE);
    glEnable(GL_TEXTURE_2D);
    glBegin(GL_QUADS);
    glTexCoord2f(0, 0);
    glVertex3f(110, 203, 0);
    glTexCoord2f(1, 0);
    glVertex3f(150, 203, 0);
    glTexCoord2f(1, 1);
    glVertex3f(150, 225, 0);
    glTexCoord2f(0, 1);
    glVertex3f(110, 225, 0);
    glEnd();
    glDisable(GL_TEXTURE_2D);
    glTexEnvi(GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, GL_MODULATE);
    glBindTexture(GL_TEXTURE_2D, 0);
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
    clip_planes();
    edge_flags();
    multisample_window();
    hidden_line();
    two_sided();
    getters();
    evaluators();
    provoking_and_base_level();
    at(30, 30, 0x000000);   /* selection and feedback drew nothing */
    at(170, 20, 0xFF00FF);  /* blue through R_TO_R */
    at(200, 20, 0xFF8000);  /* index 1 through I_TO_R, I_TO_G... */
    at(230, 20, 0x00FF00);  /* the stencil S_TO_S made 5 */
    at(217, 20, 0x000000);  /* outside it */
    at(280, 120, 0xFFFF00); /* left of the clip plane */
    at(320, 120, 0x000000); /* right of it */
    at(40, 160, 0x00FFFF);  /* an outline's bottom edge */
    at(20, 180, 0x00FFFF);  /* its left edge */
    at(45, 175, 0x000000);  /* inside: no diagonal */
    at(40, 180, 0x000000);
    at(100, 160, 0x00FFFF); /* the one from arrays */
    at(105, 175, 0x000000);
    at(100, 180, 0x000000);
    at(155, 45, 0x00FF00);  /* the antialiased triangle's inside */
    at(170, 59, 0x008000);  /* its edge: two samples of four */
    at(185, 75, 0x000000);  /* outside it */
    at(200, 100, 0xFFFFFF); /* the offset outline's bottom edge */
    at(230, 100, 0xFFFFFF);
    at(160, 120, 0xFFFFFF); /* its left edge */
    at(240, 125, 0xFFFFFF); /* its right edge */
    at(200, 120, 0x808080); /* the grey quad inside */
    at(170, 180, 0xFF0000); /* lit two-sided: the back face */
    at(220, 180, 0x00FF00); /* the front one */
    at(30, 214, 0x8000FF);  /* the evaluated patch */
    at(5, 214, 0x000000);   /* left of it */
    at(30, 229, 0xFFFFFF);  /* the evaluated curve */
    at(30, 227, 0x000000);  /* below it */
    at(80, 214, 0xFF8000);  /* flat by the first vertex */
    at(130, 214, 0x00FF00); /* the base level's green */
    if (glGetError() != 0) failed++;
    SwapBuffers(dc);
}

void start(void) {
    open_window_samples("GLPICK", 4);
    HGLRC rc = wglCreateContext(dc);
    if (!rc || !wglMakeCurrent(dc, rc)) ExitProcess(101);
    run();
}
