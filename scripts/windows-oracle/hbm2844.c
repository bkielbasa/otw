/* The HBITMAP GdipCreateHBITMAPFromBitmap makes: its kind and its pixels,
 * alpha included, for each pixel format and background (#2844).
 *
 * cl /nologo /W3 /MT hbm2844.c gdi32.lib user32.lib gdiplus.lib
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

/* GDI+'s flat API, as documented (the headers are for C++). */
int WINAPI GdiplusStartup(ULONG_PTR *token, const void *input, void *output);
int WINAPI GdipCreateBitmapFromScan0(INT w, INT h, INT stride, INT format, BYTE *scan0, void **bitmap);
int WINAPI GdipCreateHBITMAPFromBitmap(void *bitmap, HBITMAP *out, DWORD background);
int WINAPI GdipDisposeImage(void *image);

struct input { UINT32 version; void *callback; BOOL no_thread; BOOL no_codecs; };

/* Straight (A, R, G, B) or premultiplied: the bits as they are. */
static DWORD pixels[8] = {
    0x00000000, 0x00FF8040, 0x01010101, 0x40402010,
    0x80804020, 0x80FF8040, 0xFFFF8040, 0xFF000000
};
/* The same as 24-bit rows. */
static BYTE rows24[24];

static void show(const char *format, int code, DWORD background)
{
    void *bitmap = NULL;
    HBITMAP made = (HBITMAP)(ULONG_PTR)0x55;
    DIBSECTION section;
    BITMAPINFO info;
    DWORD out[8], raw[8];
    int status, size, i, lines;
    HDC dc;

    status = GdipCreateBitmapFromScan0(4, 2, code == 0x21808 ? 12 : 16, code, code == 0x21808 ? rows24 : (BYTE *)pixels, &bitmap);
    if (status) {
        printf("%s bitmap=%d\n", format, status);
        return;
    }
    status = GdipCreateHBITMAPFromBitmap(bitmap, &made, background);
    printf("%s background=%08lx status=%d", format, background, status);
    if (!status) {
        memset(&section, 0, sizeof section);
        size = GetObjectW(made, sizeof section, &section);
        printf(" section=%d bpp=%d planes=%d width=%ld height=%ld stride=%ld bits=%d header=%ld compression=%lu",
               size == (int)sizeof section, section.dsBm.bmBitsPixel, section.dsBm.bmPlanes, section.dsBm.bmWidth, section.dsBm.bmHeight,
               section.dsBm.bmWidthBytes, section.dsBm.bmBits != NULL, section.dsBmih.biHeight, section.dsBmih.biCompression);
        memset(&info, 0, sizeof info);
        info.bmiHeader.biSize = sizeof info.bmiHeader;
        info.bmiHeader.biWidth = 4;
        info.bmiHeader.biHeight = -2;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        dc = GetDC(NULL);
        memset(out, 0xCC, sizeof out);
        lines = GetDIBits(dc, made, 0, 2, out, &info, DIB_RGB_COLORS);
        ReleaseDC(NULL, dc);
        printf(" lines=%d pixels", lines);
        for (i = 0; i < 8; i++) printf(" %08lx", out[i]);
        if (section.dsBm.bmBits && section.dsBm.bmBitsPixel == 32) {
            memcpy(raw, section.dsBm.bmBits, sizeof raw);
            printf(" raw");
            for (i = 0; i < 8; i++) printf(" %08lx", raw[i]);
        }
        DeleteObject(made);
    }
    printf("\n");
    GdipDisposeImage(bitmap);
}

int main(void)
{
    static const DWORD backgrounds[] = { 0x00000000, 0x00FFFFFF, 0x00204060, 0x80204060, 0xFF204060, 0xFFFFFFFF };
    struct input in = { 1, NULL, FALSE, FALSE };
    ULONG_PTR token;
    int i;

    for (i = 0; i < 8; i++) {
        rows24[3 * i] = (BYTE)pixels[i];
        rows24[3 * i + 1] = (BYTE)(pixels[i] >> 8);
        rows24[3 * i + 2] = (BYTE)(pixels[i] >> 16);
    }
    printf("startup=%d\n", GdiplusStartup(&token, &in, NULL));
    for (i = 0; i < 6; i++) {
        show("argb", 0x26200A, backgrounds[i]);
        show("pargb", 0xE200B, backgrounds[i]);
        show("rgb32", 0x22009, backgrounds[i]);
        show("rgb24", 0x21808, backgrounds[i]);
    }
    return 0;
}
