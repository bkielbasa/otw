/* GDIBLT.EXE (64-bit) and GDIBLT32.EXE (32-bit): GDI32's masked and
 * transformed transfers and region shapes on device contexts, checked
 * pixel by pixel with GetPixel as the Win32 documentation describes them
 * (#200):
 *   MaskBlt         the foreground ROP3 where the monochrome mask is 1,
 *                   the background one where 0, the mask aligned with the
 *                   destination at (xMask, yMask); no mask: a BitBlt with
 *                   the foreground ROP; a colour mask: an error
 *   PlgBlt          the source onto a parallelogram (upright, turned a
 *                   quarter, mirrored), copied only where its mask is 1
 *   TransparentBlt  (MSIMG32) and GdiTransparentBlt: stretched, without
 *                   the source's pixels of the key colour (a 32-bit DIB's
 *                   alpha byte ignored), no mirroring
 *   FrameRgn        the region's band, the brush's width by height
 *   CreateRoundRectRgn, CreateEllipticRgn(Indirect)  their bounds and
 *                   pixels: the right column and bottom row left out
 * on memory DCs and on a window's DC. It ends with 0 when every check
 * passed, else 100 * (the first failed check) + the number failed
 * (tests/gdiblt_vm.rs). */
#include "win.h"

typedef DWORD COLORREF;
typedef void *HGDIOBJ, *HBITMAP, *HRGN;

typedef struct {
    DWORD biSize;
    LONG biWidth, biHeight;
    WORD biPlanes, biBitCount;
    DWORD biCompression, biSizeImage;
    LONG biXPelsPerMeter, biYPelsPerMeter;
    DWORD biClrUsed, biClrImportant;
} BITMAPINFOHEADER;

IMPORT HDC WINAPI CreateCompatibleDC(HDC);
IMPORT BOOL WINAPI DeleteDC(HDC);
IMPORT HBITMAP WINAPI CreateBitmap(int, int, UINT, UINT, const void *);
IMPORT HBITMAP WINAPI CreateDIBSection(HDC, const BITMAPINFOHEADER *, UINT, void **, HANDLE, DWORD);
IMPORT HGDIOBJ WINAPI SelectObject(HDC, HGDIOBJ);
IMPORT BOOL WINAPI DeleteObject(HGDIOBJ);
IMPORT COLORREF WINAPI SetPixel(HDC, int, int, COLORREF);
IMPORT COLORREF WINAPI GetPixel(HDC, int, int);
IMPORT BOOL WINAPI PatBlt(HDC, int, int, int, int, DWORD);
IMPORT HBRUSH WINAPI CreateSolidBrush(COLORREF);
IMPORT BOOL WINAPI MaskBlt(HDC, int, int, int, int, HDC, int, int, HBITMAP, int, int, DWORD);
IMPORT BOOL WINAPI PlgBlt(HDC, const POINT *, HDC, int, int, int, int, HBITMAP, int, int);
IMPORT BOOL WINAPI GdiTransparentBlt(HDC, int, int, int, int, HDC, int, int, int, int, UINT);
IMPORT BOOL WINAPI TransparentBlt(HDC, int, int, int, int, HDC, int, int, int, int, UINT);
IMPORT HRGN WINAPI CreateRectRgn(int, int, int, int);
IMPORT HRGN WINAPI CreateRoundRectRgn(int, int, int, int, int, int);
IMPORT HRGN WINAPI CreateEllipticRgn(int, int, int, int);
IMPORT HRGN WINAPI CreateEllipticRgnIndirect(const RECT *);
IMPORT int WINAPI GetRgnBox(HRGN, RECT *);
IMPORT BOOL WINAPI PtInRegion(HRGN, int, int);
IMPORT BOOL WINAPI FrameRgn(HDC, HRGN, HBRUSH, int, int);
IMPORT int WINAPI ReleaseDC(HWND, HDC);

#define RED 0x0000FF
#define GREEN 0x00FF00
#define BLUE 0xFF0000
#define WHITE 0xFFFFFF
#define BLACK 0x000000
#define MAGENTA 0xFF00FF
#define WHITENESS 0x00FF0062
#define SRCCOPY 0x00CC0020
/* MAKEROP4(fore, back) */
#define MAKEROP4(fore, back) ((DWORD)((((back) << 8) & 0xFF000000) | (fore)))
#define DSTCOPY 0x00AA0029
#define BLACKNESS 0x00000042
#define PATCOPY 0x00F00021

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

static int failed, first_failed, checks;

static void check(int ok) {
    checks++;
    if (!ok) {
        failed++;
        if (!first_failed) first_failed = checks;
    }
}

/* A memory DC with a w by h colour bitmap of `colour`. */
static HDC colour_dc(int w, int h, COLORREF colour) {
    HDC dc = CreateCompatibleDC(0);
    SelectObject(dc, CreateBitmap(w, h, 1, 32, 0));
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) SetPixel(dc, x, y, colour);
    return dc;
}

/* A monochrome bitmap of up to 16 pixels a row: rows[y] '1' white. */
static HBITMAP mono(const char *const *rows, int h) {
    BYTE bits[64];
    int w = 0;
    while (rows[0][w]) w++;
    memset(bits, 0, sizeof bits);
    for (int y = 0; y < h; y++)
        for (int x = 0; rows[y][x]; x++)
            if (rows[y][x] == '1') bits[y * 2 + x / 8] |= (BYTE)(0x80 >> (x % 8));
    return CreateBitmap(w, h, 1, 1, bits);
}

/* The pixels of row y, left to right, are `want`. */
static void row_is(HDC dc, int y, const COLORREF *want, int n) {
    int ok = 1;
    for (int x = 0; x < n; x++) ok &= GetPixel(dc, x, y) == want[x];
    check(ok);
}

static void mask_blt(void) {
    static const char *const m1010[] = {"1010"};
    static const char *const m10[] = {"10"};
    static const char *const m100[] = {"100"};
    HDC src = colour_dc(6, 1, RED);
    HBITMAP mask = mono(m1010, 1);
    HDC dst = colour_dc(4, 1, WHITE);
    check(MaskBlt(dst, 0, 0, 4, 1, src, 0, 0, mask, 0, 0, MAKEROP4(SRCCOPY, DSTCOPY)));
    { COLORREF want[] = {RED, WHITE, RED, WHITE}; row_is(dst, 0, want, 4); }
    /* The background operation applied, not skipped. */
    PatBlt(dst, 0, 0, 4, 1, WHITENESS);
    MaskBlt(dst, 0, 0, 4, 1, src, 0, 0, mask, 0, 0, MAKEROP4(SRCCOPY, BLACKNESS));
    { COLORREF want[] = {RED, BLACK, RED, BLACK}; row_is(dst, 0, want, 4); }
    /* The mask's (1, 0) under the destination's left. */
    PatBlt(dst, 0, 0, 4, 1, WHITENESS);
    MaskBlt(dst, 0, 0, 4, 1, src, 0, 0, mask, 1, 0, MAKEROP4(SRCCOPY, DSTCOPY));
    { COLORREF want[] = {WHITE, RED, WHITE, RED}; row_is(dst, 0, want, 4); }
    /* No mask: a BitBlt with the foreground operation. */
    PatBlt(dst, 0, 0, 4, 1, WHITENESS);
    check(MaskBlt(dst, 1, 0, 2, 1, src, 0, 0, 0, 0, 0, MAKEROP4(SRCCOPY, DSTCOPY)));
    { COLORREF want[] = {WHITE, RED, RED, WHITE}; row_is(dst, 0, want, 4); }
    /* The background operation with the brush. */
    HBRUSH blue = CreateSolidBrush(BLUE);
    HGDIOBJ old = SelectObject(dst, blue);
    HBITMAP m3 = mono(m100, 1);
    PatBlt(dst, 0, 0, 4, 1, WHITENESS);
    MaskBlt(dst, 0, 0, 3, 1, src, 0, 0, m3, 0, 0, MAKEROP4(SRCCOPY, PATCOPY));
    { COLORREF want[] = {RED, BLUE, BLUE, WHITE}; row_is(dst, 0, want, 4); }
    SelectObject(dst, old);
    DeleteObject(blue);
    /* A colour mask is an error. */
    HBITMAP colour = CreateBitmap(4, 1, 1, 32, 0);
    PatBlt(dst, 0, 0, 4, 1, WHITENESS);
    check(!MaskBlt(dst, 0, 0, 4, 1, src, 0, 0, colour, 0, 0, MAKEROP4(SRCCOPY, DSTCOPY)));
    { COLORREF want[] = {WHITE, WHITE, WHITE, WHITE}; row_is(dst, 0, want, 4); }
    /* PlgBlt's docs: a smaller mask repeats; here MaskBlt's too. */
    HDC wide = colour_dc(6, 1, WHITE);
    HBITMAP small = mono(m10, 1);
    MaskBlt(wide, 0, 0, 6, 1, src, 0, 0, small, 0, 0, MAKEROP4(SRCCOPY, DSTCOPY));
    { COLORREF want[] = {RED, WHITE, RED, WHITE, RED, WHITE}; row_is(wide, 0, want, 6); }
    DeleteObject(mask);
    DeleteObject(m3);
    DeleteObject(small);
    DeleteObject(colour);
}

/* A 2x2 source: red, green / blue, magenta. */
static HDC quad(void) {
    HDC src = colour_dc(2, 2, WHITE);
    SetPixel(src, 0, 0, RED);
    SetPixel(src, 1, 0, GREEN);
    SetPixel(src, 0, 1, BLUE);
    SetPixel(src, 1, 1, MAGENTA);
    return src;
}

static void plg_blt(void) {
    static const char *const diagonal[] = {"10", "01"};
    HDC src = quad();
    HDC dst = colour_dc(5, 4, WHITE);
    POINT upright[3] = {{1, 0}, {5, 0}, {1, 4}};
    check(PlgBlt(dst, upright, src, 0, 0, 2, 2, 0, 0, 0));
    { COLORREF want[] = {WHITE, RED, RED, GREEN, GREEN}; row_is(dst, 0, want, 5); }
    { COLORREF want[] = {WHITE, BLUE, BLUE, MAGENTA, MAGENTA}; row_is(dst, 3, want, 5); }
    /* A quarter turn clockwise. */
    HDC turned = colour_dc(2, 2, WHITE);
    POINT quarter[3] = {{2, 0}, {2, 2}, {0, 0}};
    PlgBlt(turned, quarter, src, 0, 0, 2, 2, 0, 0, 0);
    { COLORREF want[] = {BLUE, RED}; row_is(turned, 0, want, 2); }
    { COLORREF want[] = {MAGENTA, GREEN}; row_is(turned, 1, want, 2); }
    /* Mirrored. */
    HDC mirrored = colour_dc(2, 2, WHITE);
    POINT mirror[3] = {{2, 0}, {0, 0}, {2, 2}};
    PlgBlt(mirrored, mirror, src, 0, 0, 2, 2, 0, 0, 0);
    { COLORREF want[] = {GREEN, RED}; row_is(mirrored, 0, want, 2); }
    /* With a mask. */
    HDC masked = colour_dc(2, 2, WHITE);
    HBITMAP mask = mono(diagonal, 2);
    POINT same[3] = {{0, 0}, {2, 0}, {0, 2}};
    PlgBlt(masked, same, src, 0, 0, 2, 2, mask, 0, 0);
    { COLORREF want[] = {RED, WHITE}; row_is(masked, 0, want, 2); }
    { COLORREF want[] = {WHITE, MAGENTA}; row_is(masked, 1, want, 2); }
    DeleteObject(mask);
}

static void transparent_blt(void) {
    HDC src = colour_dc(2, 1, MAGENTA);
    SetPixel(src, 1, 0, BLUE);
    HDC dst = colour_dc(4, 2, WHITE);
    check(TransparentBlt(dst, 0, 0, 4, 2, src, 0, 0, 2, 1, MAGENTA));
    { COLORREF want[] = {WHITE, WHITE, BLUE, BLUE}; row_is(dst, 0, want, 4); row_is(dst, 1, want, 4); }
    /* No mirroring: negative extents fail. */
    check(!GdiTransparentBlt(dst, 4, 0, -4, 2, src, 0, 0, 2, 1, MAGENTA));
    /* A 32-bit DIB's 0xFFFFFFFF is white: the alpha byte is not compared. */
    BITMAPINFOHEADER info;
    memset(&info, 0, sizeof info);
    info.biSize = sizeof info;
    info.biWidth = 1;
    info.biHeight = 1;
    info.biPlanes = 1;
    info.biBitCount = 32;
    DWORD *bits;
    HDC dib_dc = CreateCompatibleDC(0);
    SelectObject(dib_dc, CreateDIBSection(0, &info, 0, (void **)&bits, 0, 0));
    bits[0] = 0xFFFFFFFF;
    HDC one = colour_dc(1, 1, 0x563412);
    check(GdiTransparentBlt(one, 0, 0, 1, 1, dib_dc, 0, 0, 1, 1, WHITE));
    check(GetPixel(one, 0, 0) == 0x563412);
}

static void regions(void) {
    HDC dst = colour_dc(9, 7, WHITE);
    HRGN rect = CreateRectRgn(1, 1, 8, 6);
    HBRUSH red = CreateSolidBrush(RED);
    check(FrameRgn(dst, rect, red, 2, 1));
    {
        COLORREF top[] = {WHITE, RED, RED, RED, RED, RED, RED, RED, WHITE};
        COLORREF middle[] = {WHITE, RED, RED, WHITE, WHITE, WHITE, RED, RED, WHITE};
        COLORREF none[] = {WHITE, WHITE, WHITE, WHITE, WHITE, WHITE, WHITE, WHITE, WHITE};
        row_is(dst, 0, none, 9);
        row_is(dst, 1, top, 9);
        row_is(dst, 3, middle, 9);
        row_is(dst, 5, top, 9);
        row_is(dst, 6, none, 9);
    }
    RECT box;
    HRGN ellipse = CreateEllipticRgn(0, 0, 10, 10);
    GetRgnBox(ellipse, &box);
    check(box.left == 0 && box.top == 0 && box.right == 9 && box.bottom == 9);
    check(PtInRegion(ellipse, 4, 4) && !PtInRegion(ellipse, 0, 0) && PtInRegion(ellipse, 3, 0) && !PtInRegion(ellipse, 2, 0));
    RECT r = {0, 0, 10, 10};
    HRGN indirect = CreateEllipticRgnIndirect(&r);
    GetRgnBox(indirect, &box);
    check(box.right == 9 && box.bottom == 9);
    HRGN round = CreateRoundRectRgn(0, 0, 20, 12, 8, 6);
    GetRgnBox(round, &box);
    check(box.left == 0 && box.top == 0 && box.right == 19 && box.bottom == 11);
    check(!PtInRegion(round, 0, 0) && !PtInRegion(round, 1, 0) && PtInRegion(round, 2, 0) && PtInRegion(round, 0, 5));
    HRGN square = CreateRoundRectRgn(0, 0, 10, 10, 1, 1);
    GetRgnBox(square, &box);
    check(box.right == 9 && box.bottom == 9);
    DeleteObject(rect);
    DeleteObject(ellipse);
    DeleteObject(indirect);
    DeleteObject(round);
    DeleteObject(square);
    DeleteObject(red);
}

/* MaskBlt onto a window's client area. */
static void on_a_window(void) {
    static const char *const m1010[] = {"1010"};
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcA;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "GDIBLT";
    RegisterClassA(&wc);
    HWND window = CreateWindowExA(0, "GDIBLT", "GDI blits", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 20, 200, 120, 0, 0,
                                  wc.hInstance, 0);
    HDC dc = GetDC(window);
    PatBlt(dc, 0, 0, 8, 1, WHITENESS);
    HDC src = colour_dc(4, 1, GREEN);
    HBITMAP mask = mono(m1010, 1);
    check(MaskBlt(dc, 2, 0, 4, 1, src, 0, 0, mask, 0, 0, MAKEROP4(SRCCOPY, DSTCOPY)));
    { COLORREF want[] = {WHITE, WHITE, GREEN, WHITE, GREEN, WHITE, WHITE, WHITE}; row_is(dc, 0, want, 8); }
    ReleaseDC(window, dc);
    DeleteObject(mask);
}

void start(void) {
    mask_blt();
    plg_blt();
    transparent_blt();
    regions();
    on_a_window();
    ExitProcess(failed ? first_failed * 100 + (failed > 99 ? 99 : failed) : 0);
}
