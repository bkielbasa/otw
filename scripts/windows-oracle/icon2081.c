/* icon2081: what DrawIcon and DrawIconEx (DI_NORMAL, DI_MASK, DI_IMAGE)
 * draw where an icon's AND mask is 1 (#2081): the destination XOR the
 * colour, or, for a monochrome icon or cursor, its XOR plane.
 *
 * Each icon is 16 x 16. Its AND mask is 0 in columns 0-7 and 1 in columns
 * 8-15. Its colour (or, monochrome, its XOR plane) is 0x123456 (XOR 1) in
 * rows 0-7 and black (XOR 0) in rows 8-15. So four quarters, sampled at
 * (2, 2) AND 0 / colour, (10, 2) AND 1 / colour, (2, 10) AND 0 / black,
 * (10, 10) AND 1 / black, then again at (6, 6), (14, 6), (6, 14), (14, 14)
 * (the alpha case's alpha-0 rows).
 *
 * Each draw goes at (0, 0) into a 32 x 32 32-bit top-down DIB section
 * filled with 0x0000FF00 first; DrawIconEx 16 x 16, DrawIcon at its own
 * size (SM_CXICON, printed), sampled at the quarters scaled to it.
 *
 *   colour24   CreateIconIndirect: CreateBitmap mask, colour from a 24-bit DIB
 *   alpha      as colour24 from a 32-bit DIB, alpha 0xFF in rows 0-3 and
 *              8-11, 0 elsewhere
 *   mono       CreateIconIndirect, no colour bitmap: a 16 x 32 mask
 *   createicon CreateIcon(1 plane, 1 bit) of the same planes
 *   cursor     CreateCursor of the same planes
 */
#include <windows.h>
#include <stdio.h>

#define SIDE 16
#define AREA 32

static BYTE and_plane[2 * SIDE], xor_plane[2 * SIDE];

static void planes(void)
{
    int y;
    for (y = 0; y < SIDE; y++) {
        and_plane[2 * y] = 0x00;
        and_plane[2 * y + 1] = 0xFF;
        xor_plane[2 * y] = y < 8 ? 0xFF : 0x00;
        xor_plane[2 * y + 1] = y < 8 ? 0xFF : 0x00;
    }
}

static HBITMAP mask_bitmap(int mono)
{
    BYTE bits[2 * 2 * SIDE];
    int y;
    for (y = 0; y < 2 * SIDE; y++) {
        bits[2 * y] = y < SIDE ? and_plane[2 * y] : xor_plane[2 * (y - SIDE)];
        bits[2 * y + 1] = y < SIDE ? and_plane[2 * y + 1] : xor_plane[2 * (y - SIDE) + 1];
    }
    return CreateBitmap(SIDE, mono ? 2 * SIDE : SIDE, 1, 1, bits);
}

static HBITMAP colour_bitmap(int bpp)
{
    HDC screen = GetDC(NULL);
    HBITMAP bitmap = CreateCompatibleBitmap(screen, SIDE, SIDE);
    BITMAPINFO info;
    BYTE bits[SIDE * SIDE * 4];
    int x, y, n;
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = SIDE;
    info.bmiHeader.biHeight = -SIDE;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = (WORD)bpp;
    info.bmiHeader.biCompression = BI_RGB;
    n = 0;
    for (y = 0; y < SIDE; y++)
        for (x = 0; x < SIDE; x++) {
            int lit = y < 8;
            bits[n++] = lit ? 0x56 : 0;
            bits[n++] = lit ? 0x34 : 0;
            bits[n++] = lit ? 0x12 : 0;
            if (bpp == 32)
                bits[n++] = (BYTE)((y % 8) < 4 ? 0xFF : 0);
        }
    SetDIBits(screen, bitmap, 0, SIDE, bits, &info, DIB_RGB_COLORS);
    ReleaseDC(NULL, screen);
    return bitmap;
}

static HICON indirect(HBITMAP mask, HBITMAP colour)
{
    ICONINFO ii;
    HICON icon;
    ii.fIcon = TRUE;
    ii.xHotspot = 0;
    ii.yHotspot = 0;
    ii.hbmMask = mask;
    ii.hbmColor = colour;
    icon = CreateIconIndirect(&ii);
    DeleteObject(mask);
    if (colour)
        DeleteObject(colour);
    return icon;
}

static void draw(const char *name, HICON icon)
{
    static const char *ops[] = {"DrawIcon", "DI_NORMAL", "DI_MASK", "DI_IMAGE"};
    static const UINT flags[] = {0, DI_NORMAL, DI_MASK, DI_IMAGE};
    static const int at[8][2] = {{2, 2}, {10, 2}, {2, 10}, {10, 10}, {6, 6}, {14, 6}, {6, 14}, {14, 14}};
    HDC dc = CreateCompatibleDC(NULL);
    BITMAPINFO info;
    DWORD *pixels;
    HBITMAP section, old;
    int op, i, ok, scale;
    printf("%s: icon %s\n", name, icon ? "made" : "NULL");
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = AREA;
    info.bmiHeader.biHeight = -AREA;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    section = CreateDIBSection(dc, &info, DIB_RGB_COLORS, (void **)&pixels, NULL, 0);
    old = (HBITMAP)SelectObject(dc, section);
    for (op = 0; op < 4 && icon; op++) {
        for (i = 0; i < AREA * AREA; i++)
            pixels[i] = 0x0000FF00;
        if (op == 0) {
            ok = DrawIcon(dc, 0, 0, icon);
            scale = GetSystemMetrics(SM_CXICON) / SIDE;
        } else {
            ok = DrawIconEx(dc, 0, 0, icon, SIDE, SIDE, 0, NULL, flags[op]);
            scale = 1;
        }
        GdiFlush();
        printf("  %-9s %d:", ops[op], ok);
        for (i = 0; i < 8; i++)
            printf(" %08lX", (unsigned long)pixels[at[i][1] * scale * AREA + at[i][0] * scale]);
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(section);
    DeleteDC(dc);
    if (icon)
        DestroyIcon(icon);
}

int main(void)
{
    HINSTANCE self = GetModuleHandle(NULL);
    planes();
    printf("SM_CXICON %d\n", GetSystemMetrics(SM_CXICON));
    draw("colour24", indirect(mask_bitmap(0), colour_bitmap(24)));
    draw("alpha", indirect(mask_bitmap(0), colour_bitmap(32)));
    draw("mono", indirect(mask_bitmap(1), NULL));
    draw("createicon", CreateIcon(self, SIDE, SIDE, 1, 1, and_plane, xor_plane));
    draw("cursor", (HICON)CreateCursor(self, 0, 0, SIDE, SIDE, and_plane, xor_plane));
    return 0;
}
