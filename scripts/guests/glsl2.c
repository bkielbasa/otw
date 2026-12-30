/* GLSL2.EXE (64-bit) and GLSL232.EXE (32-bit): an OpenGL 2.1 program
 * with GLSL 1.10 shaders, its functions from wglGetProcAddress. On a
 * black clear it draws four quads, each through its own program:
 *   bottom left   a vertex buffer of positions and colours (generic
 *                 attributes), tinted by a uniform;
 *   bottom right  a 2x2 texture (red, green / blue, white) through
 *                 gl_MultiTexCoord0, gl_TexCoord[0], ftransform and
 *                 texture2D, in immediate mode;
 *   top left      a function, a loop and discard: the left half dropped,
 *                 the right magenta above red below;
 *   top right     blue, shrunk to half by a uniform mat4;
 * then a small green square with no program (the fixed function again),
 * and two small quads in the middle row through a shader writing
 * gl_FrontColor cyan and gl_BackColor yellow with
 * GL_VERTEX_PROGRAM_TWO_SIDE on: the left one facing the viewer is
 * cyan, the right one facing away yellow; and a quad above the middle
 * with a colour a corner (red, green, blue, white) through a shader
 * passing gl_Color on, under glShadeModel(GL_FLAT): white throughout,
 * its last (provoking) vertex's colour.
 * It also checks a shader that does not compile gives a log, and the
 * version strings. It checks the frame with glReadPixels and when its
 * window is closed ends with the number of checks that failed. */
#include "glext.h"

static const char *vs_buffer =
    "#version 110\n"
    "attribute vec2 position;\n"
    "attribute vec3 color;\n"
    "varying vec3 c;\n"
    "void main() {\n"
    "    c = color;\n"
    "    gl_Position = gl_ModelViewProjectionMatrix * vec4(position, 0.0, 1.0);\n"
    "}\n";
static const char *fs_buffer =
    "uniform vec4 tint;\n"
    "varying vec3 c;\n"
    "void main() { gl_FragColor = vec4(c, 1.0) * tint; }\n";

static const char *vs_texture =
    "void main() {\n"
    "    gl_TexCoord[0] = gl_MultiTexCoord0;\n"
    "    gl_Position = ftransform();\n"
    "}\n";
static const char *fs_texture =
    "uniform sampler2D tex;\n"
    "void main() { gl_FragColor = texture2D(tex, gl_TexCoord[0].st); }\n";

static const char *vs_flow =
    "varying vec2 p;\n"
    "void main() {\n"
    "    p = (gl_Vertex.xy - vec2(-0.5, 0.5)) / 0.4;\n"
    "    gl_Position = gl_ModelViewProjectionMatrix * gl_Vertex;\n"
    "}\n";
static const char *fs_flow =
    "varying vec2 p;\n"
    "float quarter(int i) { return i < 4 ? 0.25 : 0.0; }\n"
    "void main() {\n"
    "    if (p.x < 0.0) discard;\n"
    "    float acc = 0.0;\n"
    "    for (int i = 0; i < 8; i++) acc += quarter(i);\n"
    "    gl_FragColor = vec4(acc, 0.0, step(0.0, p.y), 1.0);\n"
    "}\n";

static const char *vs_matrix =
    "uniform mat4 m;\n"
    "void main() { gl_Position = gl_ModelViewProjectionMatrix * (m * gl_Vertex); }\n";
static const char *fs_matrix = "void main() { gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0); }\n";

static const char *vs_two_side =
    "void main() {\n"
    "    gl_FrontColor = vec4(0.0, 1.0, 1.0, 1.0);\n"
    "    gl_BackColor = vec4(1.0, 1.0, 0.0, 1.0);\n"
    "    gl_Position = ftransform();\n"
    "}\n";
static const char *fs_two_side = "void main() { gl_FragColor = gl_Color; }\n";

#define GL_VERTEX_PROGRAM_TWO_SIDE 0x8643
#define GL_FLAT 0x1D00
#define GL_SMOOTH 0x1D01

static const char *vs_pass =
    "void main() {\n"
    "    gl_FrontColor = gl_Color;\n"
    "    gl_Position = ftransform();\n"
    "}\n";

IMPORT void WINAPI glShadeModel(unsigned);

static const char *fs_broken = "void main() { gl_FragColor = undefined_thing; }\n";

/* x, y, r, g, b: the bottom-left quad, a triangle strip. */
static const float quad[20] = {
    -0.9f, -0.9f, 1.0f, 1.0f, 0.0f, -0.1f, -0.9f, 1.0f, 1.0f, 0.0f,
    -0.9f, -0.1f, 1.0f, 1.0f, 0.0f, -0.1f, -0.1f, 1.0f, 1.0f, 0.0f,
};
static const unsigned char texels[16] = {255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255};
/* Column-major: scale by a half around (0.5, 0.5). */
static const float shrink[16] = {0.5f, 0, 0, 0, 0, 0.5f, 0, 0, 0, 0, 1, 0, 0.25f, 0.25f, 0, 1};

static unsigned p_buffer, p_texture, p_flow, p_matrix, p_two_side, p_pass, vbo, texture;

static void square(float x0, float y0, float x1, float y1) {
    glBegin(GL_QUADS);
    glTexCoord2f(0, 0);
    glVertex2f(x0, y0);
    glTexCoord2f(1, 0);
    glVertex2f(x1, y0);
    glTexCoord2f(1, 1);
    glVertex2f(x1, y1);
    glTexCoord2f(0, 1);
    glVertex2f(x0, y1);
    glEnd();
}

static void draw(void) {
    RECT r;
    GetClientRect(window, &r);
    width = r.right;
    height = r.bottom;
    glViewport(0, 0, width, height);
    glClearColor(0, 0, 0, 1);
    glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);
    glMatrixMode(GL_PROJECTION);
    glLoadIdentity();
    glOrtho(-1.0, 1.0, -1.0, 1.0, -1.0, 1.0);
    glMatrixMode(GL_MODELVIEW);
    glLoadIdentity();

    glUseProgram(p_buffer);
    glUniform4f(glGetUniformLocation(p_buffer, "tint"), 1.0f, 0.5f, 1.0f, 1.0f);
    int color = glGetAttribLocation(p_buffer, "color");
    glBindBuffer(GL_ARRAY_BUFFER, vbo);
    glVertexAttribPointer(0, 2, GL_FLOAT, 0, 20, (void *)0);
    glVertexAttribPointer(color, 3, GL_FLOAT, 0, 20, (void *)8);
    glEnableVertexAttribArray(0);
    glEnableVertexAttribArray(color);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
    glBindBuffer(GL_ARRAY_BUFFER, 0);

    glUseProgram(p_texture);
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, texture);
    glUniform1i(glGetUniformLocation(p_texture, "tex"), 0);
    square(0.1f, -0.9f, 0.9f, -0.1f);

    glUseProgram(p_flow);
    square(-0.9f, 0.1f, -0.1f, 0.9f);

    glUseProgram(p_matrix);
    glUniformMatrix4fv(glGetUniformLocation(p_matrix, "m"), 1, 0, shrink);
    square(0.1f, 0.1f, 0.9f, 0.9f);

    glUseProgram(0);
    glColor3f(0, 1, 0);
    square(-0.99f, -0.99f, -0.91f, -0.91f);

    /* gl_BackColor: square() goes round anticlockwise (a front face);
     * the right one mirrored, so clockwise (a back face). */
    glUseProgram(p_two_side);
    glEnable(GL_VERTEX_PROGRAM_TWO_SIDE);
    square(-0.6f, -0.08f, -0.4f, 0.08f);
    square(0.6f, -0.08f, 0.4f, 0.08f);
    int two_side = glIsEnabled(GL_VERTEX_PROGRAM_TWO_SIDE);
    glDisable(GL_VERTEX_PROGRAM_TWO_SIDE);

    /* #230: flat shading reaches a vertex shader's gl_FrontColor. */
    glUseProgram(p_pass);
    glShadeModel(GL_FLAT);
    glBegin(GL_QUADS);
    glColor3f(1, 0, 0);
    glVertex2f(-0.08f, 0.32f);
    glColor3f(0, 1, 0);
    glVertex2f(0.08f, 0.32f);
    glColor3f(0, 0, 1);
    glVertex2f(0.08f, 0.48f);
    glColor3f(1, 1, 1);
    glVertex2f(-0.08f, 0.48f);
    glEnd();
    glShadeModel(GL_SMOOTH);
    glUseProgram(0);

    failed = 0;
    expect(-0.5f, -0.5f, 0xFF8000); /* buffer: yellow tinted */
    expect(0.3f, -0.7f, 0xFF0000);  /* the texture's four texels */
    expect(0.7f, -0.7f, 0x00FF00);
    expect(0.3f, -0.3f, 0x0000FF);
    expect(0.7f, -0.3f, 0xFFFFFF);
    expect(-0.3f, 0.7f, 0xFF00FF);  /* flow: above */
    expect(-0.3f, 0.3f, 0xFF0000);  /* below */
    expect(-0.7f, 0.5f, 0x000000);  /* discarded */
    expect(0.5f, 0.5f, 0x0000FF);   /* shrunk by the matrix */
    expect(0.15f, 0.15f, 0x000000);
    expect(-0.95f, -0.95f, 0x00FF00); /* the fixed function */
    expect(0.0f, 0.0f, 0x000000);
    expect(-0.5f, 0.0f, 0x00FFFF);  /* two-sided: the front face */
    expect(0.5f, 0.0f, 0xFFFF00);   /* the back face */
    expect(-0.07f, 0.33f, 0xFFFFFF); /* flat: the red corner white */
    expect(0.07f, 0.33f, 0xFFFFFF);  /* the green one */
    expect(0.07f, 0.47f, 0xFFFFFF);  /* the blue one */
    if (!two_side) failed++;
    if (glGetError() != 0) failed++;
    SwapBuffers(dc);
}

void start(void) {
    open_window("GLSL2");
    HGLRC rc = wglCreateContext(dc);
    if (!rc || !wglMakeCurrent(dc, rc)) ExitProcess(101);
    const char *version = glGetString(GL_VERSION);
    const char *glsl = glGetString(GL_SHADING_LANGUAGE_VERSION);
    /* 2.1 at least: wglCreateContext gives a driver's newest version, whose
       compatibility profile still takes GLSL 1.x (#2890). */
    if (!version || version[0] < '2' || !glsl || glsl[0] < '1') ExitProcess(102);
    load_gl2();
    if (missing) ExitProcess(103);
    p_buffer = program(vs_buffer, fs_buffer, "position");
    p_texture = program(vs_texture, fs_texture, 0);
    p_flow = program(vs_flow, fs_flow, 0);
    p_matrix = program(vs_matrix, fs_matrix, 0);
    p_two_side = program(vs_two_side, fs_two_side, 0);
    p_pass = program(vs_pass, fs_two_side, 0);
    if (!p_buffer || !p_texture || !p_flow || !p_matrix || !p_two_side || !p_pass) ExitProcess(104);
    /* A shader that does not compile, with a log saying why. */
    unsigned broken = glCreateShader(GL_FRAGMENT_SHADER);
    glShaderSource(broken, 1, &fs_broken, 0);
    glCompileShader(broken);
    int ok = 1, length = 0;
    glGetShaderiv(broken, GL_COMPILE_STATUS, &ok);
    glGetShaderiv(broken, GL_INFO_LOG_LENGTH, &length);
    if (ok || length < 2) ExitProcess(105);

    glGenBuffers(1, &vbo);
    glBindBuffer(GL_ARRAY_BUFFER, vbo);
    glBufferData(GL_ARRAY_BUFFER, sizeof quad, quad, GL_STATIC_DRAW);
    glBindBuffer(GL_ARRAY_BUFFER, 0);
    glGenTextures(1, &texture);
    glBindTexture(GL_TEXTURE_2D, texture);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, 2, 2, 0, GL_RGBA, GL_UNSIGNED_BYTE, texels);
    run();
}
