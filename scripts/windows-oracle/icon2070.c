/* icon2070: what DrawIconEx(DI_NORMAL) draws of an icon CreateIconIndirect
 * makes of a monochrome mask (CreateBitmap with bits) and a colour bitmap
 * of the display's format (CreateCompatibleBitmap of the screen's DC)
 * filled by SetDIBits, as Total Commander builds its button bar's icons
 * from its cache file (#2070).
 *
 * The mask's top half is 0 (shown), its bottom half 1 (not shown), unless
 * a case says otherwise. Each case is drawn at (0, 0), 16 x 16, into a
 * 32-bit top-down DIB section filled with 0x0000FF00 first; printed: the
 * section's pixels at rows 0, 7, 8, 15 and columns 0, 4, 12, 15.
 *
 *   rgb24        the colour from a 24-bit DIB, 0x123456 everywhere
 *   rgb32-a0     from a 32-bit DIB, 0x00123456 everywhere (alpha all 0)
 *   rgb32-aff    from a 32-bit DIB, 0xFF123456 in the left half, 0x00123456
 *                in the right (alpha in part)
 *   rgb32-aff-m0 as rgb32-aff with a mask of all 0
 *   nocolour     no colour bitmap: a 16 x 32 mask, the top half the AND
 *                mask as above, the bottom half (XOR) all 1
 */
#include <windows.h>
#include <stdio.h>

#define SIDE 16

static HBITMAP mask_bitmap(int all_shown, int height)
{
    BYTE bits[2 * 32];
    int y;
    for (y = 0; y < height; y++) {
        BYTE v = (y < SIDE / 2 || all_shown) && y < SIDE ? 0x00 : 0xFF;
        if (height == 2 * SIDE && y >= SIDE)
            v = 0xFF;
        bits[2 * y] = v;
        bits[2 * y + 1] = v;
    }
    return CreateBitmap(SIDE, height, 1, 1, bits);
}

static HBITMAP colour_bitmap(int bpp, int alpha_left, int alpha_right)
{
    HDC screen = GetDC(NULL);
    HBITMAP bitmap = CreateCompatibleBitmap(screen, SIDE, SIDE);
    BITMAPINFO info;
    BYTE bits[SIDE * SIDE * 4];
    int x, y, n, set;
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = SIDE;
    info.bmiHeader.biHeight = SIDE; /* bottom up */
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = (WORD)bpp;
    info.bmiHeader.biCompression = BI_RGB;
    n = 0;
    for (y = 0; y < SIDE; y++)
        for (x = 0; x < SIDE; x++) {
            bits[n++] = 0x56;
            bits[n++] = 0x34;
            bits[n++] = 0x12;
            if (bpp == 32)
                bits[n++] = (BYTE)(x < SIDE / 2 ? alpha_left : alpha_right);
        }
    set = SetDIBits(screen, bitmap, 0, SIDE, bits, &info, DIB_RGB_COLORS);
    printf("  SetDIBits %d bpp: %d\n", bpp, set);
    ReleaseDC(NULL, screen);
    return bitmap;
}

static void draw(const char *name, HBITMAP mask, HBITMAP colour)
{
    static const int rows[] = {0, 7, 8, 15}, cols[] = {0, 4, 12, 15};
    ICONINFO ii;
    HICON icon;
    HDC dc = CreateCompatibleDC(NULL);
    BITMAPINFO info;
    DWORD *pixels;
    HBITMAP section;
    BITMAP bm;
    int i, j, ok;
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = SIDE;
    info.bmiHeader.biHeight = -SIDE;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    section = CreateDIBSection(dc, &info, DIB_RGB_COLORS, (void **)&pixels, NULL, 0);
    SelectObject(dc, section);
    for (i = 0; i < SIDE * SIDE; i++)
        pixels[i] = 0x0000FF00;
    ii.fIcon = TRUE;
    ii.xHotspot = 0;
    ii.yHotspot = 0;
    ii.hbmMask = mask;
    ii.hbmColor = colour;
    if (colour && GetObject(colour, sizeof bm, &bm))
        printf("  colour bitmap: %d bits a pixel\n", bm.bmBitsPixel);
    icon = CreateIconIndirect(&ii);
    ok = icon ? DrawIconEx(dc, 0, 0, icon, SIDE, SIDE, 0, NULL, DI_NORMAL) : 0;
    GdiFlush();
    printf("%s: icon %s, DrawIconEx %d\n", name, icon ? "made" : "NULL", ok);
    for (i = 0; i < 4; i++) {
        printf("  row %2d:", rows[i]);
        for (j = 0; j < 4; j++)
            printf(" %08lX", (unsigned long)pixels[rows[i] * SIDE + cols[j]]);
        printf("\n");
    }
    if (icon)
        DestroyIcon(icon);
    DeleteDC(dc);
    DeleteObject(section);
    DeleteObject(mask);
    if (colour)
        DeleteObject(colour);
}

int main(void)
{
    HDC screen = GetDC(NULL);
    printf("screen: %d bits a pixel\n", GetDeviceCaps(screen, BITSPIXEL));
    ReleaseDC(NULL, screen);
    draw("rgb24", mask_bitmap(0, SIDE), colour_bitmap(24, 0, 0));
    draw("rgb32-a0", mask_bitmap(0, SIDE), colour_bitmap(32, 0, 0));
    draw("rgb32-aff", mask_bitmap(0, SIDE), colour_bitmap(32, 0xFF, 0));
    draw("rgb32-aff-m0", mask_bitmap(1, SIDE), colour_bitmap(32, 0xFF, 0));
    draw("nocolour", mask_bitmap(0, 2 * SIDE), NULL);
    return 0;
}
