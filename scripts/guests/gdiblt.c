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
 *   AlphaBlend      (MSIMG32) and GdiAlphaBlend: a constant alpha, a
 *                   premultiplied 32-bit source's own alpha, stretched,
 *                   a 32-bit destination's alpha; what it refuses (#257)
 *   GetRegionData, ExtCreateRegion  the header and the rectangles in
 *                   y-x bands, back, and through an XFORM (#258)
 *   SetWindowRgn    an elliptic window: GetWindowRgn(Box), the mouse
 *                   (WindowFromPoint) and drawing only inside it (#259)
 *   alpha bytes     of a 32-bit DIB section through GDI: SetPixel, PatBlt
 *                   and TextOut set the drawn pixels' to 0 and leave the
 *                   others', DSTINVERT inverts them, BitBlt and StretchBlt
 *                   copy them from another 32-bit section (#264); a
 *                   32-bit CreateBitmap keeps them: GetObject,
 *                   Get/SetBitmapBits and AlphaBlend's AC_SRC_ALPHA (#265)
 *   BI_BITFIELDS    565 and 10-10-10 sections (each colour in its mask's
 *                   field, undrawn pixels kept), a BITMAPV5HEADER's masks,
 *                   GetDIBits' masks, SetDIBits and StretchDIBits by them,
 *                   and the masks Windows refuses (#269)
 *   GradientFill    (MSIMG32) and GdiGradientFill: rectangles and a
 *                   triangle, the alpha into a 32-bit section, the
 *                   viewport origin, what it refuses (#267)
 * on memory DCs and on a window's DC. It ends with 0 when every check
 * passed, else 100 * (the first failed check) + the number failed.
 * OTW holds the same values in unit tests
 * (crates/otw-win32-core/src/win32/gdi.rs and user.rs's tests). */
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

/* #257, #258, #259 */
typedef struct {
    BYTE BlendOp, BlendFlags, SourceConstantAlpha, AlphaFormat;
} BLENDFUNCTION;
typedef struct {
    DWORD dwSize, iType, nCount, nRgnSize;
    RECT rcBound;
} RGNDATAHEADER;
typedef struct {
    float eM11, eM12, eM21, eM22, eDx, eDy;
} XFORM;
IMPORT BOOL WINAPI AlphaBlend(HDC, int, int, int, int, HDC, int, int, int, int, BLENDFUNCTION);
IMPORT BOOL WINAPI GdiAlphaBlend(HDC, int, int, int, int, HDC, int, int, int, int, BLENDFUNCTION);
IMPORT DWORD WINAPI GetRegionData(HRGN, DWORD, void *);
IMPORT HRGN WINAPI ExtCreateRegion(const XFORM *, DWORD, const void *);
IMPORT int WINAPI CombineRgn(HRGN, HRGN, HRGN, int);
IMPORT int WINAPI SetWindowRgn(HWND, HRGN, BOOL);
IMPORT int WINAPI GetWindowRgn(HWND, HRGN);
IMPORT int WINAPI GetWindowRgnBox(HWND, RECT *);
IMPORT HWND WINAPI WindowFromPoint(POINT);
IMPORT BOOL WINAPI DestroyWindow(HWND);

/* #264, #265 */
IMPORT BOOL WINAPI BitBlt(HDC, int, int, int, int, HDC, int, int, DWORD);
IMPORT BOOL WINAPI StretchBlt(HDC, int, int, int, int, HDC, int, int, int, int, DWORD);
IMPORT LONG WINAPI GetBitmapBits(HBITMAP, LONG, void *);
IMPORT LONG WINAPI SetBitmapBits(HBITMAP, DWORD, const void *);
IMPORT int WINAPI GetObjectA(HGDIOBJ, int, void *);
IMPORT BOOL WINAPI TextOutA(HDC, int, int, const char *, int);
IMPORT int WINAPI SetBkMode(HDC, int);
IMPORT COLORREF WINAPI SetTextColor(HDC, COLORREF);
IMPORT int WINAPI GetDIBits(HDC, HBITMAP, UINT, UINT, void *, void *, UINT);
IMPORT int WINAPI SetDIBits(HDC, HBITMAP, UINT, UINT, const void *, const void *, UINT);
IMPORT int WINAPI StretchDIBits(HDC, int, int, int, int, int, int, int, int, const void *, const void *, UINT, DWORD);
typedef struct {
    LONG bmType, bmWidth, bmHeight, bmWidthBytes;
    WORD bmPlanes, bmBitsPixel;
    void *bmBits;
} BITMAP;

/* #267 */
typedef struct {
    LONG x, y;
    WORD Red, Green, Blue, Alpha;
} TRIVERTEX;
IMPORT BOOL WINAPI GradientFill(HDC, TRIVERTEX *, DWORD, void *, DWORD, DWORD);
IMPORT BOOL WINAPI GdiGradientFill(HDC, TRIVERTEX *, DWORD, void *, DWORD, DWORD);
IMPORT DWORD WINAPI GetLastError(void);
IMPORT void WINAPI SetLastError(DWORD);
IMPORT BOOL WINAPI SetViewportOrgEx(HDC, int, int, POINT *);
#define GRADIENT_FILL_RECT_H 0
#define GRADIENT_FILL_RECT_V 1
#define GRADIENT_FILL_TRIANGLE 2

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
#define DSTINVERT 0x00550009
#define WS_POPUP 0x80000000

/* Floating point (the XFORM) without a C library. */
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

/* A memory DC with a top-down 32-bit DIB section of w * h `pixels`
 * (0xAARRGGBB); *bits_out gets its bits. */
static HDC section_dc(int w, int h, const DWORD *pixels, DWORD **bits_out) {
    BITMAPINFOHEADER info;
    memset(&info, 0, sizeof info);
    info.biSize = sizeof info;
    info.biWidth = w;
    info.biHeight = -h;
    info.biPlanes = 1;
    info.biBitCount = 32;
    DWORD *bits;
    HDC dc = CreateCompatibleDC(0);
    SelectObject(dc, CreateDIBSection(0, &info, 0, (void **)&bits, 0, 0));
    for (int i = 0; i < w * h; i++) bits[i] = pixels[i];
    if (bits_out) *bits_out = bits;
    return dc;
}

static BLENDFUNCTION blend(BYTE constant, BYTE format) {
    BLENDFUNCTION f;
    f.BlendOp = 0; /* AC_SRC_OVER */
    f.BlendFlags = 0;
    f.SourceConstantAlpha = constant;
    f.AlphaFormat = format; /* AC_SRC_ALPHA: 1 */
    return f;
}

#define PINK 0x7F7FFF /* RGB(255, 127, 127) */

static void alpha_blend(void) {
    /* A constant alpha: (src * a + dst * (255 - a) + 127) / 255. */
    HDC blue = colour_dc(1, 1, BLUE);
    HDC dark = colour_dc(2, 1, BLACK);
    check(AlphaBlend(dark, 0, 0, 1, 1, blue, 0, 0, 1, 1, blend(0x40, 0)));
    { COLORREF want[] = {0x400000, BLACK}; row_is(dark, 0, want, 2); }
    HDC red = colour_dc(1, 1, RED);
    HDC white = colour_dc(1, 1, WHITE);
    check(GdiAlphaBlend(white, 0, 0, 1, 1, red, 0, 0, 1, 1, blend(128, 0)));
    check(GetPixel(white, 0, 0) == PINK);
    /* Per-pixel alpha, premultiplied: half red, then clear. */
    DWORD half_red[] = {0x80800000, 0x00000000};
    HDC src = section_dc(2, 1, half_red, 0);
    HDC dst = colour_dc(2, 1, WHITE);
    check(AlphaBlend(dst, 0, 0, 2, 1, src, 0, 0, 2, 1, blend(255, 1)));
    { COLORREF want[] = {PINK, WHITE}; row_is(dst, 0, want, 2); }
    /* Into a 32-bit section: its alpha blended, the rest kept. */
    DWORD under[] = {0x11FFFFFF, 0x22FFFFFF};
    DWORD *bits;
    HDC target = section_dc(2, 1, under, &bits);
    check(AlphaBlend(target, 0, 0, 1, 1, src, 0, 0, 1, 1, blend(255, 1)));
    check(bits[0] == 0x88FF7F7F && bits[1] == 0x22FFFFFF);
    /* Stretched, opaque: a stretched copy. */
    HDC pair = colour_dc(2, 1, RED);
    SetPixel(pair, 1, 0, GREEN);
    HDC wide = colour_dc(4, 2, WHITE);
    check(AlphaBlend(wide, 0, 0, 4, 2, pair, 0, 0, 2, 1, blend(255, 0)));
    { COLORREF want[] = {RED, RED, GREEN, GREEN}; row_is(wide, 0, want, 4); row_is(wide, 1, want, 4); }
    /* Refused: mirroring, a source rectangle outside the source, another
     * BlendOp, AC_SRC_ALPHA from a 24-bit section. */
    HDC four = colour_dc(4, 1, WHITE);
    check(!AlphaBlend(four, 4, 0, -4, 1, pair, 0, 0, 2, 1, blend(255, 0)));
    check(!AlphaBlend(four, 0, 0, 2, 1, pair, 1, 0, 2, 1, blend(255, 0)));
    BLENDFUNCTION subtract = blend(255, 0);
    subtract.BlendOp = 1;
    check(!AlphaBlend(four, 0, 0, 2, 1, pair, 0, 0, 2, 1, subtract));
    BITMAPINFOHEADER info;
    memset(&info, 0, sizeof info);
    info.biSize = sizeof info;
    info.biWidth = 2;
    info.biHeight = 1;
    info.biPlanes = 1;
    info.biBitCount = 24;
    void *bits24;
    HDC low = CreateCompatibleDC(0);
    SelectObject(low, CreateDIBSection(0, &info, 0, &bits24, 0, 0));
    check(!AlphaBlend(four, 0, 0, 2, 1, low, 0, 0, 2, 1, blend(255, 1)));
    { COLORREF want[] = {WHITE, WHITE, WHITE, WHITE}; row_is(four, 0, want, 4); }
}

/* Alpha bytes of 32-bit sections and bitmaps through GDI (#264, #265).
 * Sections start with every byte 0xCC, as Wine's tests of Windows' 32-bit
 * drawing do: a pixel GDI draws gets alpha 0 (its colours have none), a
 * raster operation works on all 32 bits, a copy from 32 bits copies it. */
static void alpha_bytes(void) {
    DWORD cc[8];
    for (int i = 0; i < 8; i++) cc[i] = 0xCCCCCCCC;
    DWORD *bits;
    HDC dc = section_dc(8, 1, cc, &bits);
    SetPixel(dc, 0, 0, RED);
    HBRUSH blue = CreateSolidBrush(BLUE);
    HGDIOBJ old = SelectObject(dc, blue);
    check(PatBlt(dc, 1, 0, 1, 1, PATCOPY));
    check(PatBlt(dc, 2, 0, 1, 1, DSTINVERT));
    SelectObject(dc, old);
    check(bits[0] == 0x00FF0000 && bits[1] == 0x000000FF && bits[2] == 0x33333333);
    check(bits[3] == 0xCCCCCCCC && bits[7] == 0xCCCCCCCC);
    /* Copies from a 32-bit section take its alpha. */
    DWORD argb[] = {0x80112233, 0x00445566};
    HDC src = section_dc(2, 1, argb, 0);
    check(BitBlt(dc, 3, 0, 2, 1, src, 0, 0, SRCCOPY));
    check(StretchBlt(dc, 5, 0, 2, 1, src, 0, 0, 1, 1, SRCCOPY));
    check(bits[3] == 0x80112233 && bits[4] == 0x00445566 && bits[5] == 0x80112233 && bits[6] == 0x80112233);
    check(bits[7] == 0xCCCCCCCC);
    check(GetPixel(dc, 7, 0) == 0xCCCCCC);
    /* Text: alpha 0 where it is drawn, the opaque black around it kept. */
    DWORD black[32 * 16];
    for (int i = 0; i < 32 * 16; i++) black[i] = 0xFF000000;
    HDC text = section_dc(32, 16, black, &bits);
    SetBkMode(text, 1); /* TRANSPARENT */
    SetTextColor(text, WHITE);
    check(TextOutA(text, 1, 1, "Hi", 2));
    int drawn = 0, ok = 1;
    for (int i = 0; i < 32 * 16; i++) {
        int coloured = (bits[i] & 0xFFFFFF) != 0;
        drawn += coloured;
        ok &= coloured == (bits[i] >> 24 == 0);
    }
    check(drawn > 0 && ok);
    /* A 32-bit bitmap keeps the alpha it is given. */
    DWORD half_red = 0x80800000;
    HBITMAP bitmap = CreateBitmap(1, 1, 1, 32, &half_red);
    BITMAP info;
    memset(&info, 0, sizeof info);
    check(GetObjectA(bitmap, sizeof info, &info) == sizeof info && info.bmBitsPixel == 32 && info.bmWidthBytes == 4);
    DWORD back = 0;
    check(GetBitmapBits(bitmap, 4, &back) == 4 && back == 0x80800000);
    HDC bitmap_dc = CreateCompatibleDC(0);
    SelectObject(bitmap_dc, bitmap);
    HDC white = colour_dc(1, 1, WHITE);
    check(AlphaBlend(white, 0, 0, 1, 1, bitmap_dc, 0, 0, 1, 1, blend(255, 1)));
    check(GetPixel(white, 0, 0) == PINK);
    /* SetBitmapBits too: now fully transparent, white stays white. */
    DWORD clear = 0;
    check(SetBitmapBits(bitmap, 4, &clear) == 4);
    HDC white2 = colour_dc(1, 1, WHITE);
    check(AlphaBlend(white2, 0, 0, 1, 1, bitmap_dc, 0, 0, 1, 1, blend(255, 1)));
    check(GetPixel(white2, 0, 0) == WHITE);
}

static TRIVERTEX trivertex(LONG x, LONG y, WORD r, WORD g, WORD b, WORD a) {
    TRIVERTEX v;
    v.x = x;
    v.y = y;
    v.Red = r;
    v.Green = g;
    v.Blue = b;
    v.Alpha = a;
    return v;
}

/* GradientFill (MSIMG32) and GdiGradientFill (#267), as Wine's dibdrv
 * (checked against Windows by dlls/gdi32/tests/dib.c) computes them: each
 * channel (c0 * (len - pos) + c1 * pos) / len / 256, truncated, up to
 * but not including the far vertex; triangles by barycentric weights;
 * the alpha too into a 32-bit BI_RGB section; errors as bitmap.c's
 * test_GdiGradientFill. */
static void gradients(void) {
    /* Into a 32-bit section: alpha 0x80 then 0xBF, the third pixel (the
     * right vertex's column) untouched. */
    DWORD cc[3] = {0xCCCCCCCC, 0xCCCCCCCC, 0xCCCCCCCC};
    DWORD *bits;
    HDC dc = section_dc(3, 1, cc, &bits);
    TRIVERTEX pair[2];
    pair[0] = trivertex(0, 0, 0xFF00, 0, 0, 0x8000);
    pair[1] = trivertex(2, 1, 0, 0, 0xFF00, 0xFF00);
    DWORD rect[4] = {0, 1, 0, 0};
    check(GradientFill(dc, pair, 2, rect, 1, GRADIENT_FILL_RECT_H));
    check(bits[0] == 0x80FF0000 && bits[1] == 0xBF7F007F && bits[2] == 0xCCCCCCCC);
    /* Vertical, moved a row down by the viewport origin: rows 1 to 4
     * from green down to (not including) black. */
    HDC tall = colour_dc(1, 6, WHITE);
    SetViewportOrgEx(tall, 0, 1, 0);
    TRIVERTEX down[2];
    down[0] = trivertex(0, 0, 0, 0xFF00, 0, 0);
    down[1] = trivertex(1, 4, 0, 0, 0, 0);
    check(GdiGradientFill(tall, down, 2, rect, 1, GRADIENT_FILL_RECT_V));
    SetViewportOrgEx(tall, 0, 0, 0);
    check(GetPixel(tall, 0, 0) == WHITE && GetPixel(tall, 0, 1) == GREEN && GetPixel(tall, 0, 2) == 0x00BF00);
    check(GetPixel(tall, 0, 4) == 0x003F00 && GetPixel(tall, 0, 5) == WHITE);
    /* A triangle: red (0, 0), green (4, 0), blue (0, 4); at (1, 1) the
     * weights 8, 4, 4 of 16. Rows of 4, 3, 2, 1 pixels. */
    HDC square = colour_dc(5, 5, WHITE);
    TRIVERTEX tri[3];
    tri[0] = trivertex(0, 0, 0xFF00, 0, 0, 0);
    tri[1] = trivertex(4, 0, 0, 0xFF00, 0, 0);
    tri[2] = trivertex(0, 4, 0, 0, 0xFF00, 0);
    DWORD corners[3] = {2, 0, 1};
    check(GdiGradientFill(square, tri, 3, corners, 1, GRADIENT_FILL_TRIANGLE));
    check(GetPixel(square, 0, 0) == RED && GetPixel(square, 1, 1) == 0x3F3F7F);
    check(GetPixel(square, 3, 0) == 0x00BF3F && GetPixel(square, 4, 0) == WHITE);
    check(GetPixel(square, 2, 2) == WHITE && GetPixel(square, 0, 3) == 0xBF003F && GetPixel(square, 1, 3) == WHITE);
    /* Refused: not a DC, a mode past triangles (ERROR_INVALID_PARAMETER);
     * an index past the vertices, a triangle without area (no error). */
    SetLastError(0xDEADBEEF);
    check(!GdiGradientFill((HDC)0xDEAD, pair, 2, rect, 1, GRADIENT_FILL_RECT_H) && GetLastError() == 87);
    SetLastError(0xDEADBEEF);
    check(!GdiGradientFill(dc, pair, 2, rect, 1, 3) && GetLastError() == 87);
    DWORD past[2] = {0, 2};
    SetLastError(0xDEADBEEF);
    check(!GdiGradientFill(dc, pair, 2, past, 1, GRADIENT_FILL_RECT_H) && GetLastError() == 0xDEADBEEF);
    DWORD flat[3] = {1, 2, 2}; /* (4, 0) to (0, 4): rows, no area */
    check(!GdiGradientFill(square, tri, 3, flat, 1, GRADIENT_FILL_TRIANGLE) && GetLastError() == 0xDEADBEEF);
}

static void region_data(void) {
    /* Two overlapping squares: three bands, top to bottom. */
    HRGN rgn = CreateRectRgn(5, 5, 15, 15);
    HRGN other = CreateRectRgn(0, 0, 10, 10);
    check(CombineRgn(rgn, rgn, other, 2 /* RGN_OR */) == 3 /* COMPLEXREGION */);
    check(GetRegionData(rgn, 0, 0) == 32 + 3 * 16);
    struct {
        RGNDATAHEADER rdh;
        RECT rects[8];
    } data, back;
    memset(&data, 0, sizeof data);
    check(GetRegionData(rgn, 79, &data) == 0);
    check(GetRegionData(rgn, sizeof data, &data) == sizeof data);
    check(data.rdh.dwSize == 32 && data.rdh.iType == 1 && data.rdh.nCount == 3 && data.rdh.nRgnSize == 48);
    check(data.rdh.rcBound.left == 0 && data.rdh.rcBound.top == 0 && data.rdh.rcBound.right == 15 && data.rdh.rcBound.bottom == 15);
    static const LONG want[3][4] = {{0, 0, 10, 5}, {0, 5, 15, 10}, {5, 10, 15, 15}};
    int ok = 1;
    for (int i = 0; i < 3; i++)
        ok &= data.rects[i].left == want[i][0] && data.rects[i].top == want[i][1] && data.rects[i].right == want[i][2] &&
              data.rects[i].bottom == want[i][3];
    check(ok);
    /* Two halves of a rectangle: one rectangle. */
    HRGN left = CreateRectRgn(0, 0, 5, 10);
    HRGN right = CreateRectRgn(5, 0, 10, 10);
    check(CombineRgn(left, left, right, 2) == 2 /* SIMPLEREGION */);
    check(GetRegionData(left, 0, 0) == 48);
    /* ExtCreateRegion: the same region back. */
    HRGN copy = ExtCreateRegion(0, sizeof data, &data);
    check(copy != 0);
    memset(&back, 0, sizeof back);
    GetRegionData(copy, sizeof back, &back);
    check(back.rdh.nCount == 3 && back.rects[1].right == 15 && back.rects[2].top == 10);
    /* With an XFORM (Wine's test of Windows): half as wide, moved. */
    data.rdh.nCount = 1;
    data.rects[0].left = 0;
    data.rects[0].top = 0;
    data.rects[0].right = 10;
    data.rects[0].bottom = 10;
    XFORM xform = {0.5f, 0.0f, 0.0f, 1.0f, 20.0f, 40.0f};
    HRGN moved = ExtCreateRegion(&xform, sizeof data, &data);
    RECT box;
    GetRgnBox(moved, &box);
    check(box.left == 20 && box.top == 40 && box.right == 25 && box.bottom == 50);
    /* A header's dwSize under 32: no region. */
    data.rdh.dwSize = 31;
    check(ExtCreateRegion(0, sizeof data, &data) == 0);
    DeleteObject(rgn);
    DeleteObject(other);
    DeleteObject(left);
    DeleteObject(right);
    DeleteObject(copy);
    DeleteObject(moved);
}

/* SetWindowRgn: an elliptic window. */
static void window_region(void) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcA;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "GDIRGN";
    RegisterClassA(&wc);
    HWND window = CreateWindowExA(0, "GDIRGN", "Round", WS_POPUP | WS_VISIBLE, 300, 200, 40, 30, 0, 0, wc.hInstance, 0);
    RECT box;
    HRGN none = CreateRectRgn(0, 0, 0, 0);
    check(GetWindowRgn(window, none) == 0 /* ERROR */);
    HRGN ellipse = CreateEllipticRgn(0, 0, 40, 30);
    check(SetWindowRgn(window, ellipse, 1));
    /* In window coordinates; the system owns it now. */
    check(GetWindowRgnBox(window, &box) == 3);
    check(box.left == 0 && box.top == 0 && box.right == 39 && box.bottom == 29);
    check(GetWindowRgn(window, none) == 3 && PtInRegion(none, 20, 15) && !PtInRegion(none, 0, 0));
    /* The mouse: the corner is not the window's, the middle is. */
    POINT corner = {300, 200}, middle = {320, 215};
    check(WindowFromPoint(corner) != window);
    check(WindowFromPoint(middle) == window);
    /* Drawing: clipped to the ellipse. */
    HDC dc = GetDC(window);
    PatBlt(dc, 0, 0, 40, 30, WHITENESS);
    check(GetPixel(dc, 20, 15) == WHITE);
    check(GetPixel(dc, 0, 0) == 0xFFFFFFFF /* CLR_INVALID: outside the clip */);
    ReleaseDC(window, dc);
    /* A null region: the rectangle again. */
    check(SetWindowRgn(window, 0, 1));
    check(GetWindowRgnBox(window, &box) == 0);
    check(WindowFromPoint(corner) == window);
    DestroyWindow(window);
    DeleteObject(none);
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

/* A BITMAPV5HEADER's room (124 bytes) or a BITMAPINFOHEADER's and its
 * three BI_BITFIELDS masks: the masks at offset 40 either way. */
typedef struct {
    BITMAPINFOHEADER header;
    DWORD masks[3];
    BYTE v5_rest[124 - 40 - 12];
} BITFIELDS_INFO;

/* A w by 1 BI_BITFIELDS (or BI_RGB with masks 0) DIB header of `size`
 * bytes. */
static void bitfields_info(BITFIELDS_INFO *info, DWORD size, int w, WORD bpp, DWORD r, DWORD g, DWORD b) {
    memset(info, 0, sizeof *info);
    info->header.biSize = size;
    info->header.biWidth = w;
    info->header.biHeight = -1;
    info->header.biPlanes = 1;
    info->header.biBitCount = bpp;
    info->header.biCompression = r || g || b ? 3 /* BI_BITFIELDS */ : 0;
    info->masks[0] = r;
    info->masks[1] = g;
    info->masks[2] = b;
}

/* BI_BITFIELDS DIBs (#269): GDI writes each colour into its mask's field
 * (565, 10-10-10) and leaves the pixels it does not draw as they are; the
 * masks of a BITMAPV5HEADER are its own fields; GetDIBits gives back a
 * section's masks; what Windows refuses (Wine's tests of it). */
static void bitfields(void) {
    BITFIELDS_INFO info;
    // A 565 section: SetPixel, GetPixel, and a pixel not drawn kept.
    bitfields_info(&info, 40, 4, 16, 0xF800, 0x07E0, 0x001F);
    WORD *words;
    HBITMAP s565 = CreateDIBSection(0, &info.header, 0, (void **)&words, 0, 0);
    check(s565 != 0);
    HDC dc = CreateCompatibleDC(0);
    SelectObject(dc, s565);
    words[3] = 0xFFFF;
    SetPixel(dc, 0, 0, RED);
    SetPixel(dc, 1, 0, GREEN);
    SetPixel(dc, 2, 0, BLUE);
    check(words[0] == 0xF800 && words[1] == 0x07E0 && words[2] == 0x001F && words[3] == 0xFFFF);
    words[0] = 0x1234;
    check(GetPixel(dc, 0, 0) == 0xA54510);
    // GetDIBits: the section's masks, its pixels as they are (32-bit BI_RGB
    // from it as 0x00RRGGBB).
    BITFIELDS_INFO query;
    memset(&query, 0, sizeof query);
    query.header.biSize = 40;
    check(GetDIBits(dc, s565, 0, 0, 0, &query, 0) == 1);
    check(query.header.biBitCount == 16 && query.header.biCompression == 3 && query.masks[0] == 0);
    WORD back[4];
    query.header.biHeight = -1;
    check(GetDIBits(dc, s565, 0, 1, back, &query, 0) == 1);
    check(query.masks[0] == 0xF800 && query.masks[1] == 0x07E0 && query.masks[2] == 0x001F);
    check(back[0] == 0x1234 && back[1] == 0x07E0 && back[3] == 0xFFFF);
    DWORD rgb[4];
    bitfields_info(&query, 40, 4, 32, 0, 0, 0);
    check(GetDIBits(dc, s565, 0, 1, rgb, &query, 0) == 1);
    check(rgb[1] == 0x0000FF00 && rgb[2] == 0x000000FF);
    // A 10-10-10 section: white as 0x3FCFF3FC; a pixel not drawn kept.
    bitfields_info(&info, 40, 2, 32, 0x3FF00000, 0x000FFC00, 0x000003FF);
    DWORD *wide;
    HBITMAP s1010 = CreateDIBSection(0, &info.header, 0, (void **)&wide, 0, 0);
    check(s1010 != 0);
    HDC dc10 = CreateCompatibleDC(0);
    SelectObject(dc10, s1010);
    wide[1] = 0xFFFFFFFF;
    SetPixel(dc10, 0, 0, WHITE);
    check(wide[0] == 0x3FCFF3FC && wide[1] == 0xFFFFFFFF);
    wide[0] = 0x200FF004;
    check(GetPixel(dc10, 0, 0) == 0x01FF80);
    // A BITMAPV5HEADER: its own bV5RedMask.. at offset 40.
    bitfields_info(&info, 124, 1, 16, 0xF800, 0x07E0, 0x001F);
    WORD *v5bits;
    HBITMAP v5 = CreateDIBSection(0, &info.header, 0, (void **)&v5bits, 0, 0);
    check(v5 != 0);
    HDC dc5 = CreateCompatibleDC(0);
    SelectObject(dc5, v5);
    SetPixel(dc5, 0, 0, GREEN);
    check(v5bits[0] == 0x07E0);
    // SetDIBits of a 565 DIB into a 32-bit section; StretchDIBits of a V5
    // 565 DIB.
    DWORD cc[2] = {0xCCCCCCCC, 0xCCCCCCCC};
    DWORD *bits32;
    HDC dc32 = section_dc(2, 1, cc, &bits32);
    // (SetDIBits wants its bitmap out of any DC: another one in for now.)
    HBITMAP s32 = CreateBitmap(1, 1, 1, 32, 0);
    HBITMAP target = (HBITMAP)SelectObject(dc32, s32);
    bitfields_info(&info, 40, 2, 16, 0xF800, 0x07E0, 0x001F);
    WORD pair[2] = {0x07E0, 0xF800};
    check(SetDIBits(dc32, target, 0, 1, pair, &info, 0) == 1);
    check(bits32[0] == 0x0000FF00 && bits32[1] == 0x00FF0000);
    SelectObject(dc32, target);
    bitfields_info(&info, 124, 1, 16, 0xF800, 0x07E0, 0x001F);
    WORD one = 0x001F;
    check(StretchDIBits(dc32, 0, 0, 1, 1, 0, 0, 1, 1, &one, &info, 0, SRCCOPY) == 1);
    check((bits32[0] & 0xFFFFFF) == 0x0000FF);
    // What Windows refuses: a mask of 0 (CreateDIBSection, SetDIBits),
    // BI_BITFIELDS at 24 bits, BI_BITFIELDS with DIB_PAL_COLORS; garbage
    // masks are fine.
    bitfields_info(&info, 40, 2, 16, 3, 0, 7);
    check(CreateDIBSection(0, &info.header, 0, 0, 0, 0) == 0);
    check(SetDIBits(dc32, s32, 0, 1, pair, &info, 0) == 0);
    bitfields_info(&info, 40, 2, 24, 0xFF0000, 0xFF00, 0xFF);
    check(CreateDIBSection(0, &info.header, 0, 0, 0, 0) == 0);
    bitfields_info(&info, 40, 2, 16, 0xF800, 0x07E0, 0x001F);
    check(CreateDIBSection(0, &info.header, 1 /* DIB_PAL_COLORS */, 0, 0, 0) == 0);
    bitfields_info(&info, 40, 2, 16, 0x55, 0x44, 0x33);
    HBITMAP garbage = CreateDIBSection(0, &info.header, 0, 0, 0, 0);
    check(garbage != 0);
    DeleteObject(garbage);
    DeleteDC(dc);
    DeleteDC(dc10);
    DeleteDC(dc5);
    DeleteObject(s565);
    DeleteObject(s1010);
    DeleteObject(v5);
    DeleteObject(s32);
}

void start(void) {
    mask_blt();
    plg_blt();
    transparent_blt();
    regions();
    on_a_window();
    alpha_blend();
    alpha_bytes();
    gradients();
    region_data();
    window_region();
    bitfields();
    ExitProcess(failed ? first_failed * 100 + (failed > 99 ? 99 : failed) : 0);
}
