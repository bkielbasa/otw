/* GLFIX.EXE (64-bit) and GLFIX32.EXE (32-bit): the fixed function's
 * per-fragment operations and texturing past one unit (#154). In one
 * frame, each in its own corner of the window: the stencil test, linear
 * fog by eye distance and by fog coordinate, texture coordinates made by
 * glTexGen, the accumulation buffer, two texture units modulating, a
 * line stipple, a polygon stipple, a logical operation, and glCopyPixels
 * zoomed and scaled. It checks the frame with glReadPixels and when its
 * window is closed ends with the number of checks that failed. */
#include "glext.h"

#define GL_STENCIL_BUFFER_BIT 0x0400
#define GL_ACCUM_BUFFER_BIT 0x0200
#define GL_STENCIL_TEST 0x0B90
#define GL_SCISSOR_TEST 0x0C11
#define GL_ALWAYS 0x0207
#define GL_EQUAL 0x0202
#define GL_KEEP 0x1E00
#define GL_REPLACE 0x1E01
#define GL_FOG 0x0B60
#define GL_FOG_MODE 0x0B65
#define GL_FOG_START 0x0B63
#define GL_FOG_END 0x0B64
#define GL_FOG_COLOR 0x0B66
#define GL_FOG_COORD_SRC 0x8450
#define GL_FOG_COORD 0x8451
#define GL_FRAGMENT_DEPTH 0x8452
#define GL_LINEAR 0x2601
#define GL_S 0x2000
#define GL_TEXTURE_GEN_MODE 0x2500
#define GL_OBJECT_PLANE 0x2501
#define GL_OBJECT_LINEAR 0x2401
#define GL_TEXTURE_GEN_S 0x0C60
#define GL_TEXTURE_ENV 0x2300
#define GL_TEXTURE_ENV_MODE 0x2200
#define GL_MODULATE 0x2100
#define GL_LOAD 0x0101
#define GL_ACCUM 0x0100
#define GL_RETURN 0x0102
#define GL_LINES 1
#define GL_LINE_STIPPLE 0x0B24
#define GL_POLYGON_STIPPLE 0x0B42
#define GL_COLOR_LOGIC_OP 0x0BF2
#define GL_XOR 0x1506
#define GL_RED_SCALE 0x0D14
#define GL_COLOR 0x1800
#define GL_TEXTURE1 0x84C1

IMPORT void WINAPI glFogf(unsigned, float);
IMPORT void WINAPI glFogi(unsigned, int);
IMPORT void WINAPI glFogfv(unsigned, const float *);
IMPORT void WINAPI glClearStencil(int);
IMPORT void WINAPI glStencilFunc(unsigned, int, unsigned);
IMPORT void WINAPI glStencilOp(unsigned, unsigned, unsigned);
IMPORT void WINAPI glTexGeni(unsigned, unsigned, int);
IMPORT void WINAPI glTexGenfv(unsigned, unsigned, const float *);
IMPORT void WINAPI glTexEnvi(unsigned, unsigned, int);
IMPORT void WINAPI glAccum(unsigned, float);
IMPORT void WINAPI glLineStipple(int, unsigned short);
IMPORT void WINAPI glPolygonStipple(const unsigned char *);
IMPORT void WINAPI glLogicOp(unsigned);
IMPORT void WINAPI glPixelZoom(float, float);
IMPORT void WINAPI glPixelTransferf(unsigned, float);
IMPORT void WINAPI glCopyPixels(int, int, int, int, unsigned);
IMPORT void WINAPI glRasterPos2i(int, int);
IMPORT void WINAPI glScissor(int, int, int, int);
IMPORT void WINAPI glVertex3f(float, float, float);

GLFN(void, glMultiTexCoord2f, (unsigned, float, float))
GLFN(void, glFogCoordf, (float))

static unsigned texture_split, texture_a, texture_b;

static void quad(float x0, float y0, float x1, float y1, float z) {
    glBegin(GL_QUADS);
    glTexCoord2f(0, 0);
    glVertex3f(x0, y0, z);
    glTexCoord2f(1, 0);
    glVertex3f(x1, y0, z);
    glTexCoord2f(1, 1);
    glVertex3f(x1, y1, z);
    glTexCoord2f(0, 1);
    glVertex3f(x0, y1, z);
    glEnd();
}

/* A window pixel's colour checked, (x, y) from the bottom left. */
static void at(int x, int y, unsigned want) {
    if (!near(pixel(x, y), want)) failed++;
}

static unsigned one_texel(unsigned char r, unsigned char g, unsigned char b) {
    unsigned name;
    unsigned char texel[4] = {r, g, b, 255};
    glGenTextures(1, &name);
    glBindTexture(GL_TEXTURE_2D, name);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, 1, 1, 0, GL_RGBA, GL_UNSIGNED_BYTE, texel);
    return name;
}

static void draw(void) {
    RECT r;
    GetClientRect(window, &r);
    width = r.right;
    height = r.bottom;
    glViewport(0, 0, width, height);
    glMatrixMode(GL_PROJECTION);
    glLoadIdentity();
    glOrtho(0, width, 0, height, -10, 10);
    glMatrixMode(GL_MODELVIEW);
    glLoadIdentity();
    glClearColor(0, 0, 0, 1);
    glClearStencil(0);
    glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT | GL_STENCIL_BUFFER_BIT);
    failed = 0;

    /* Stencil: the left half marks 1; blue over the square lands only
     * there. */
    glEnable(GL_STENCIL_TEST);
    glStencilFunc(GL_ALWAYS, 1, 0xFF);
    glStencilOp(GL_KEEP, GL_KEEP, GL_REPLACE);
    glColor3f(1, 0, 0);
    quad(10, 10, 35, 60, 0);
    glStencilFunc(GL_EQUAL, 1, 0xFF);
    glStencilOp(GL_KEEP, GL_KEEP, GL_KEEP);
    glColor3f(0, 0, 1);
    quad(10, 10, 60, 60, 0);
    glDisable(GL_STENCIL_TEST);

    /* Linear fog from 0 to 10: red at eye distance 5 is half white;
     * by the fog coordinate (5 of 10) half blue. */
    static const float white[4] = {1, 1, 1, 1}, blue[4] = {0, 0, 1, 1};
    glEnable(GL_FOG);
    glFogi(GL_FOG_MODE, GL_LINEAR);
    glFogf(GL_FOG_START, 0);
    glFogf(GL_FOG_END, 10);
    glFogfv(GL_FOG_COLOR, white);
    glColor3f(1, 0, 0);
    quad(70, 10, 120, 60, -5);
    glFogfv(GL_FOG_COLOR, blue);
    glFogi(GL_FOG_COORD_SRC, GL_FOG_COORD);
    glFogCoordf(5);
    quad(125, 10, 170, 60, 0);
    glFogi(GL_FOG_COORD_SRC, GL_FRAGMENT_DEPTH);
    glDisable(GL_FOG);

    /* glTexGen: s from x across the square (red texel, then blue). */
    static const float plane[4] = {1.0f / 40, 0, 0, -180.0f / 40};
    glBindTexture(GL_TEXTURE_2D, texture_split);
    glEnable(GL_TEXTURE_2D);
    glTexEnvi(GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, GL_MODULATE);
    glTexGeni(GL_S, GL_TEXTURE_GEN_MODE, GL_OBJECT_LINEAR);
    glTexGenfv(GL_S, GL_OBJECT_PLANE, plane);
    glEnable(GL_TEXTURE_GEN_S);
    glColor3f(1, 1, 1);
    quad(180, 10, 220, 60, 0);
    glDisable(GL_TEXTURE_GEN_S);
    glDisable(GL_TEXTURE_2D);

    /* The accumulation buffer: half red plus half blue. */
    glEnable(GL_SCISSOR_TEST);
    glScissor(10, 70, 50, 50);
    glClearColor(1, 0, 0, 1);
    glClear(GL_COLOR_BUFFER_BIT);
    glAccum(GL_LOAD, 0.5f);
    glClearColor(0, 0, 1, 1);
    glClear(GL_COLOR_BUFFER_BIT);
    glAccum(GL_ACCUM, 0.5f);
    glAccum(GL_RETURN, 1.0f);
    glDisable(GL_SCISSOR_TEST);
    glClearColor(0, 0, 0, 1);

    /* Two texture units, modulating: (1, .5, 1) x (.5, 1, 1). */
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, texture_a);
    glEnable(GL_TEXTURE_2D);
    glActiveTexture(GL_TEXTURE1);
    glBindTexture(GL_TEXTURE_2D, texture_b);
    glEnable(GL_TEXTURE_2D);
    glTexEnvi(GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, GL_MODULATE);
    glColor3f(1, 1, 1);
    glBegin(GL_QUADS);
    glMultiTexCoord2f(GL_TEXTURE1, 0.5f, 0.5f);
    glVertex2f(70, 70);
    glVertex2f(120, 70);
    glVertex2f(120, 120);
    glVertex2f(70, 120);
    glEnd();
    glDisable(GL_TEXTURE_2D);
    glActiveTexture(GL_TEXTURE0);
    glDisable(GL_TEXTURE_2D);

    /* A line stippled 0x00FF, each bit twice: 16 pixels on, 16 off. */
    glEnable(GL_LINE_STIPPLE);
    glLineStipple(2, 0x00FF);
    glColor3f(1, 1, 1);
    glBegin(GL_LINES);
    glVertex2f(180, 95.5f);
    glVertex2f(212, 95.5f);
    glEnd();
    glDisable(GL_LINE_STIPPLE);

    /* A polygon stipple: a checkerboard of window pixels. */
    static unsigned char stipple[128];
    for (int i = 0; i < 128; i++) stipple[i] = (i / 4) % 2 ? 0x55 : 0xAA;
    glEnable(GL_POLYGON_STIPPLE);
    glPolygonStipple(stipple);
    quad(224, 70, 256, 102, 0);
    glDisable(GL_POLYGON_STIPPLE);

    /* XOR: white over magenta leaves green. */
    glColor3f(1, 0, 1);
    quad(10, 130, 60, 180, 0);
    glEnable(GL_COLOR_LOGIC_OP);
    glLogicOp(GL_XOR);
    glColor3f(1, 1, 1);
    quad(10, 130, 60, 180, 0);
    glDisable(GL_COLOR_LOGIC_OP);

    /* glCopyPixels: a 10x10 red block twice the size, red halved. */
    glColor3f(1, 0, 0);
    quad(70, 130, 80, 140, 0);
    glRasterPos2i(90, 130);
    glPixelZoom(2, 2);
    glPixelTransferf(GL_RED_SCALE, 0.5f);
    glCopyPixels(70, 130, 10, 10, GL_COLOR);
    glPixelZoom(1, 1);
    glPixelTransferf(GL_RED_SCALE, 1);

    at(20, 30, 0x0000FF);  /* stencil kept it */
    at(50, 30, 0x000000);  /* stencil left it out */
    at(95, 35, 0xFF8080);  /* fog by distance */
    at(147, 35, 0x800080); /* fog by coordinate */
    at(185, 35, 0xFF0000); /* texgen: s < 0.5 */
    at(215, 35, 0x0000FF); /* s > 0.5 */
    at(35, 95, 0x800080);  /* accumulated */
    at(95, 95, 0x8080FF);  /* two units */
    at(183, 95, 0xFFFFFF); /* stipple on */
    at(205, 95, 0x000000); /* and off */
    at(224, 70, 0xFFFFFF); /* polygon stipple on */
    at(225, 70, 0x000000); /* off */
    at(225, 71, 0xFFFFFF); /* the next row shifts */
    at(35, 155, 0x00FF00); /* XOR */
    at(100, 140, 0x800000);/* copied, zoomed, scaled */
    at(109, 149, 0x800000);
    at(75, 135, 0xFF0000); /* the source */
    at(85, 135, 0x000000);
    if (glGetError() != 0) failed++;
    SwapBuffers(dc);
}

void start(void) {
    open_window("GLFIX");
    HGLRC rc = wglCreateContext(dc);
    if (!rc || !wglMakeCurrent(dc, rc)) ExitProcess(101);
    load_gl2();
    GLLOAD(glMultiTexCoord2f);
    GLLOAD(glFogCoordf);
    if (missing) ExitProcess(105);
    unsigned char split[8] = {255, 0, 0, 255, 0, 0, 255, 255};
    glGenTextures(1, &texture_split);
    glBindTexture(GL_TEXTURE_2D, texture_split);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, 2, 1, 0, GL_RGBA, GL_UNSIGNED_BYTE, split);
    texture_a = one_texel(255, 128, 255);
    texture_b = one_texel(128, 255, 255);
    run();
}
