/* ilddb2003: what an image list with the screen's depth (ILC_COLORDDB)
 * keeps of a bitmap only part of which has alpha (#2003). Lazarus's
 * TBitBtn paints its glyph (32-bit, with alpha) and its caption (GDI
 * text, alpha 0) into a bitmap compatible with the screen, adds it with
 * ImageList_AddMasked to an ILC_COLORDDB | ILC_MASK list and gives that to
 * the button (BCM_SETIMAGELIST).
 *
 * cl /nologo /W3 ilddb2003.c comctl32.lib gdi32.lib user32.lib
 * Built plain (comctl32 5) and with /DIL_V6 (a common controls 6 manifest).
 *
 * The source, 8 x 4, every row alike:
 *   0 F0F0F0 the background, filled by a brush   1 000000 by a brush
 *   2 0xFF336699 and 3 0x80CC2211 drawn from an ILC_COLOR32 list
 *   4 000080 by a brush  5 0x01FFFFFF from the list  6-7 the background
 * "plain" is the same without the list's columns. As a bitmap compatible
 * with the screen ("ddb") and as a 32-bit DIB section ("dib").
 * Each draw goes into a 32-bit section filled with 0x0000FF00; row 1 of
 * it is printed whole (0xAARRGGBB). */
#ifdef IL_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>

#define W 8
#define H 4

static HDC screen;

static HBITMAP section(int w, int h, DWORD **bits)
{
    BITMAPINFO info;
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    return CreateDIBSection(NULL, &info, DIB_RGB_COLORS, (void **)bits, NULL, 0);
}

static void column(HDC dc, int x, int count, COLORREF colour)
{
    RECT r = { x, 0, x + count, H };
    HBRUSH brush = CreateSolidBrush(colour);
    FillRect(dc, &r, brush);
    DeleteObject(brush);
}

static HBITMAP source(int ddb, int glyph)
{
    DWORD *bits;
    HBITMAP bitmap = ddb ? CreateCompatibleBitmap(screen, W, H) : section(W, H, &bits);
    HDC dc = CreateCompatibleDC(screen);
    HGDIOBJ old = SelectObject(dc, bitmap);
    column(dc, 0, W, RGB(0xF0, 0xF0, 0xF0));
    column(dc, 1, 1, 0);
    column(dc, 4, 1, RGB(0, 0, 0x80));
    if (glyph) {
        static const DWORD pixels[W] = { 0, 0, 0xFF336699, 0x80CC2211, 0, 0x01FFFFFF, 0, 0 };
        HBITMAP image = section(W, H, &bits);
        HIMAGELIST list = ImageList_Create(W, H, ILC_COLOR32, 1, 0);
        int i;
        for (i = 0; i < W * H; i++)
            bits[i] = pixels[i % W];
        GdiFlush();
        ImageList_Add(list, image, NULL);
        ImageList_DrawEx(list, 0, dc, 0, 0, W, H, CLR_NONE, CLR_NONE, ILD_TRANSPARENT);
        ImageList_Destroy(list);
        DeleteObject(image);
    }
    SelectObject(dc, old);
    DeleteDC(dc);
    return bitmap;
}

static void kept(const char *label, HBITMAP bitmap)
{
    DWORD pixels[W * H];
    BITMAPINFO info;
    int x;
    BITMAP b;
    HDC dc = CreateCompatibleDC(screen);
    GetObject(bitmap, sizeof b, &b);
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = W;
    info.bmiHeader.biHeight = -H;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    GetDIBits(dc, bitmap, 0, H, pixels, &info, DIB_RGB_COLORS);
    DeleteDC(dc);
    printf("%s bits=%d:", label, b.bmBitsPixel);
    for (x = 0; x < W; x++)
        printf(" %08lX", (unsigned long)pixels[W + x]);
    printf("\n");
}

static void draw(HIMAGELIST list, const char *label, UINT style, COLORREF bk)
{
    DWORD *bits;
    HBITMAP target = section(W, H, &bits);
    HDC dc = CreateCompatibleDC(screen);
    HGDIOBJ old = SelectObject(dc, target);
    int i, ok;
    for (i = 0; i < W * H; i++)
        bits[i] = 0x0000FF00;
    GdiFlush();
    ok = ImageList_DrawEx(list, 0, dc, 0, 0, W, H, bk, CLR_NONE, style);
    GdiFlush();
    printf("  %s %d:", label, ok);
    for (i = 0; i < W; i++)
        printf(" %08lX", (unsigned long)bits[W + i]);
    printf("\n");
    SelectObject(dc, old);
    DeleteDC(dc);
    DeleteObject(target);
}

int main(void)
{
    static const struct { const char *name; UINT flags; } lists[] = {
        { "ddb+mask", ILC_COLORDDB | ILC_MASK }, { "ddb", ILC_COLORDDB }, { "32+mask", ILC_COLOR32 | ILC_MASK },
        { "24+mask", ILC_COLOR24 | ILC_MASK }, { "color+mask", ILC_COLOR | ILC_MASK },
    };
    static const char *const sources[] = { "dib-plain", "dib-glyph", "ddb-plain", "ddb-glyph" };
    int l, s, masked;
    InitCommonControls();
    screen = GetDC(NULL);
    printf("screen bits=%d planes=%d\n", GetDeviceCaps(screen, BITSPIXEL), GetDeviceCaps(screen, PLANES));
    for (s = 0; s < 4; s++) {
        HBITMAP bitmap = source(s >> 1, s & 1);
        kept(sources[s], bitmap);
        DeleteObject(bitmap);
    }
    for (l = 0; l < 5; l++)
        for (s = 0; s < 4; s++)
            for (masked = 0; masked < 2; masked++) {
                HBITMAP bitmap = source(s >> 1, s & 1);
                HIMAGELIST list = ImageList_Create(W, H, lists[l].flags, 1, 0);
                int index = masked ? ImageList_AddMasked(list, bitmap, RGB(0xF0, 0xF0, 0xF0)) : ImageList_Add(list, bitmap, NULL);
                printf("%s %s %s: %d\n", lists[l].name, sources[s], masked ? "AddMasked" : "Add", index);
                draw(list, "normal", ILD_NORMAL, CLR_NONE);
                draw(list, "transparent", ILD_TRANSPARENT, CLR_NONE);
                draw(list, "image", ILD_IMAGE, CLR_NONE);
                ImageList_Destroy(list);
                DeleteObject(bitmap);
            }
    ReleaseDC(NULL, screen);
    return 0;
}
