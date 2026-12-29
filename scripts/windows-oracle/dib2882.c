/* What LoadImage and CopyImage make of a bitmap with LR_CREATEDIBSECTION.
 *
 * load: 4 x 3 bitmaps of 1, 4, 8, 16, 24 and 32 bits, from .bmp files and
 *       from resources, with and without the flag, at their own size and at
 *       8 x 6: GetObject's answer, the bitmap, the DIB section and its
 *       bytes, and the pixels drawn.
 * copy: CopyImage of the 8 and 32-bit ones so loaded (with and without the
 *       flag) with flags 0, LR_CREATEDIBSECTION and LR_COPYRETURNORG.
 *
 *   cl /nologo /W3 dib2882.c user32.lib gdi32.lib
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define W 4
#define H 3

static unsigned char dib[4096];
static const int depths[] = {1, 4, 8, 16, 24, 32};

/* A bottom-up DIB of `bits` bits; returns its size. */
static int make_dib(int bits) {
    BITMAPINFOHEADER *head = (BITMAPINFOHEADER *)dib;
    int colours = bits <= 8 ? 1 << bits : 0;
    int stride = ((W * bits + 31) / 32) * 4;
    RGBQUAD *table = (RGBQUAD *)(dib + sizeof *head);
    unsigned char *pixels = (unsigned char *)(table + colours);
    memset(dib, 0, sizeof dib);
    head->biSize = sizeof *head;
    head->biWidth = W;
    head->biHeight = H;
    head->biPlanes = 1;
    head->biBitCount = (WORD)bits;
    for (int i = 0; i < colours; i++) {
        table[i].rgbRed = (BYTE)(i * 7 + 1);
        table[i].rgbGreen = (BYTE)(i * 5 + 2);
        table[i].rgbBlue = (BYTE)(i * 3 + 3);
    }
    for (int i = 0; i < stride * H; i++)
        pixels[i] = (BYTE)(bits == 1 ? 0xA0 ^ i : 0x11 + i * 9);
    return (int)(sizeof *head + colours * 4 + stride * H);
}

static void write_bmp(const wchar_t *path, int size, int bits) {
    BITMAPFILEHEADER file = {0};
    int colours = bits <= 8 ? 1 << bits : 0;
    FILE *f = _wfopen(path, L"wb");
    file.bfType = 0x4D42;
    file.bfSize = (DWORD)(sizeof file + size);
    file.bfOffBits = (DWORD)(sizeof file + sizeof(BITMAPINFOHEADER) + colours * 4);
    fwrite(&file, sizeof file, 1, f);
    fwrite(dib, size, 1, f);
    fclose(f);
}

static void show(const char *what, HBITMAP bitmap) {
    DIBSECTION ds;
    BITMAP bm;
    if (!bitmap) {
        printf("%s null error=%lu\n", what, GetLastError());
        return;
    }
    memset(&ds, 0, sizeof ds);
    memset(&bm, 0, sizeof bm);
    int small = GetObjectW(bitmap, sizeof bm, &bm);
    int all = GetObjectW(bitmap, sizeof ds, &ds);
    printf("%s get=%d,%d size=%ldx%ld stride=%ld planes=%u bpp=%u bits=%d", what, small, all, bm.bmWidth, bm.bmHeight,
           bm.bmWidthBytes, bm.bmPlanes, bm.bmBitsPixel, bm.bmBits != NULL);
    if (all == sizeof ds && bm.bmBits) {
        const unsigned char *p = bm.bmBits;
        printf(" height=%ld compression=%lu image=%lu used=%lu masks=%lx,%lx,%lx section=%d offset=%lu data=",
               ds.dsBmih.biHeight, ds.dsBmih.biCompression, ds.dsBmih.biSizeImage, ds.dsBmih.biClrUsed,
               ds.dsBitfields[0], ds.dsBitfields[1], ds.dsBitfields[2], ds.dshSection != NULL, ds.dsOffset);
        for (int i = 0; i < bm.bmWidthBytes * bm.bmHeight && i < 64; i++)
            printf("%02x", p[i]);
    }
    HDC dc = CreateCompatibleDC(NULL);
    HGDIOBJ old = SelectObject(dc, bitmap);
    printf(" drawn=");
    for (int y = 0; y < bm.bmHeight && y < H; y++)
        for (int x = 0; x < bm.bmWidth && x < W; x++)
            printf("%06lx,", GetPixel(dc, x, y));
    if (bm.bmBitsPixel <= 8 && bm.bmBits) {
        RGBQUAD table[2];
        UINT n = GetDIBColorTable(dc, 0, 2, table);
        printf(" table=%u:%02x%02x%02x", n, table[1].rgbRed, table[1].rgbGreen, table[1].rgbBlue);
    }
    printf("\n");
    SelectObject(dc, old);
    DeleteDC(dc);
}

int main(void) {
    char what[128];
    HANDLE update;
    HMODULE res;
    CopyFileW(L"dib2882.exe", L"dib2882r.dll", FALSE);
    update = BeginUpdateResourceW(L"dib2882r.dll", FALSE);
    for (int i = 0; i < 6; i++) {
        int size = make_dib(depths[i]);
        wchar_t path[64];
        UpdateResourceW(update, RT_BITMAP, MAKEINTRESOURCEW(depths[i]), 0x409, dib, size);
        swprintf(path, 64, L"b%d.bmp", depths[i]);
        write_bmp(path, size, depths[i]);
    }
    EndUpdateResourceW(update, FALSE);
    res = LoadLibraryExW(L"dib2882r.dll", NULL, LOAD_LIBRARY_AS_DATAFILE);

    for (int i = 0; i < 6; i++) {
        for (int from_file = 0; from_file < 2; from_file++) {
            for (int section = 0; section < 2; section++) {
                for (int scaled = 0; scaled < 2; scaled++) {
                    wchar_t path[64];
                    UINT flags = (section ? LR_CREATEDIBSECTION : 0) | (from_file ? LR_LOADFROMFILE : 0);
                    swprintf(path, 64, L"b%d.bmp", depths[i]);
                    HBITMAP b = LoadImageW(from_file ? NULL : res, from_file ? path : MAKEINTRESOURCEW(depths[i]),
                                           IMAGE_BITMAP, scaled ? W * 2 : 0, scaled ? H * 2 : 0, flags);
                    snprintf(what, sizeof what, "load bits=%d file=%d section=%d scaled=%d", depths[i], from_file, section, scaled);
                    show(what, b);
                    DeleteObject(b);
                }
            }
        }
    }
    for (int i = 2; i < 6; i += 3) {
        for (int section = 0; section < 2; section++) {
            const UINT flags[] = {0, LR_CREATEDIBSECTION, LR_COPYRETURNORG, LR_CREATEDIBSECTION | LR_COPYRETURNORG};
            for (int f = 0; f < 4; f++) {
                for (int scaled = 0; scaled < 2; scaled++) {
                    HBITMAP b = LoadImageW(res, MAKEINTRESOURCEW(depths[i]), IMAGE_BITMAP, 0, 0, section ? LR_CREATEDIBSECTION : 0);
                    HBITMAP c = CopyImage(b, IMAGE_BITMAP, scaled ? W * 2 : 0, scaled ? H * 2 : 0, flags[f]);
                    snprintf(what, sizeof what, "copy bits=%d section=%d flags=%x scaled=%d same=%d", depths[i], section, flags[f], scaled, b == c);
                    show(what, c);
                    if (c != b)
                        DeleteObject(c);
                    DeleteObject(b);
                }
            }
        }
    }
    return 0;
}
