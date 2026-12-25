/* il2096: what an image list draws of a 32-bit DIB section whose alpha
 * says what shows (#2096). Total Commander builds the glyphs of its path
 * header's buttons (folder history, hotlist) so: an 11 x 7 32-bit DIB
 * with the transparent colour's pixels (0xFF00FF) at alpha 0, added with
 * ImageList_Add(list, bitmap, NULL) to an ILC_COLOR32 list, drawn with
 * ImageList_DrawEx(..., CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL).
 *
 * Built twice: plain (COMCTL32 5) and with /DIL_V6 (a common controls 6
 * manifest, as Total Commander has).
 *
 * The image, 11 x 7, by columns:
 *   0-2   0xFF00FF, alpha 0x00
 *   3-5   0x000000, alpha 0xFF
 *   6-8   0x402010, alpha 0x80
 *   9-10  0x123456, alpha 0xFF
 * ("noalpha": the same colours, every alpha 0.)
 *
 * Each draw goes at (0, 0) into a 16 x 8 32-bit top-down DIB section
 * filled with 0x00F0F0F0; printed: its pixels at row 3, columns 1, 4, 7
 * and 10.
 */
#ifdef IL_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>

#define W 11
#define H 7

static HBITMAP section(HDC dc, int w, int h, DWORD **bits)
{
    BITMAPINFO info;
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    return CreateDIBSection(dc, &info, DIB_RGB_COLORS, (void **)bits, NULL, 0);
}

static HBITMAP image(int alpha)
{
    DWORD *bits;
    HBITMAP bitmap = section(NULL, W, H, &bits);
    int x, y;
    for (y = 0; y < H; y++)
        for (x = 0; x < W; x++) {
            DWORD v;
            if (x < 3)
                v = 0x00FF00FF;
            else if (x < 6)
                v = 0xFF000000;
            else if (x < 9)
                v = 0x80402010;
            else
                v = 0xFF123456;
            bits[y * W + x] = alpha ? v : (v & 0xFFFFFF);
        }
    GdiFlush();
    return bitmap;
}

/* A mask: 1 (see-through) in columns 0-2. */
static HBITMAP mask(void)
{
    BYTE rows[2 * H];
    int y;
    for (y = 0; y < H; y++) {
        rows[2 * y] = 0xE0;
        rows[2 * y + 1] = 0;
    }
    return CreateBitmap(W, H, 1, 1, rows);
}

static void draws(const char *name, HIMAGELIST list)
{
    static const char *ops[] = {"DrawEx-normal", "DrawEx-transparent", "DrawEx-bknone", "Draw-normal"};
    static const int cols[] = {1, 4, 7, 10};
    HDC dc = CreateCompatibleDC(NULL);
    DWORD *pixels;
    HBITMAP target = section(dc, 16, 8, &pixels);
    HBITMAP old = (HBITMAP)SelectObject(dc, target);
    int op, i, ok;
    printf("%s: count %d\n", name, ImageList_GetImageCount(list));
    for (op = 0; op < 4; op++) {
        for (i = 0; i < 16 * 8; i++)
            pixels[i] = 0x00F0F0F0;
        GdiFlush();
        switch (op) {
        case 0: ok = ImageList_DrawEx(list, 0, dc, 0, 0, W, H, CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL); break;
        case 1: ok = ImageList_DrawEx(list, 0, dc, 0, 0, W, H, CLR_DEFAULT, CLR_DEFAULT, ILD_TRANSPARENT); break;
        case 2: ok = ImageList_DrawEx(list, 0, dc, 0, 0, W, H, CLR_NONE, CLR_DEFAULT, ILD_NORMAL); break;
        default: ok = ImageList_Draw(list, 0, dc, 0, 0, ILD_NORMAL); break;
        }
        GdiFlush();
        printf("  %-18s %d:", ops[op], ok);
        for (i = 0; i < 4; i++)
            printf(" %08lX", (unsigned long)pixels[3 * 16 + cols[i]]);
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(target);
    DeleteDC(dc);
}

static void one(const char *name, UINT flags, int alpha, int how)
{
    HIMAGELIST list = ImageList_Create(W, H, flags, 4, 4);
    HBITMAP bitmap = image(alpha), m = NULL;
    int index;
    if (how == 1) {
        m = mask();
        index = ImageList_Add(list, bitmap, m);
    } else if (how == 2) {
        index = ImageList_AddMasked(list, bitmap, 0x00FF00FF);
    } else {
        index = ImageList_Add(list, bitmap, NULL);
    }
    printf("[%s] add %d\n", name, index);
    draws(name, list);
    ImageList_Destroy(list);
    DeleteObject(bitmap);
    if (m)
        DeleteObject(m);
}

int main(void)
{
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES};
    InitCommonControlsEx(&icc);
#ifdef IL_V6
    printf("comctl32 6\n");
#else
    printf("comctl32 5\n");
#endif
    one("color32", ILC_COLOR32, 1, 0);
    one("color32-noalpha", ILC_COLOR32, 0, 0);
    one("color32-mask-null", ILC_COLOR32 | ILC_MASK, 1, 0);
    one("color32-mask", ILC_COLOR32 | ILC_MASK, 1, 1);
    one("color32-mask-noalpha", ILC_COLOR32 | ILC_MASK, 0, 1);
    one("color32-addmasked", ILC_COLOR32 | ILC_MASK, 1, 2);
    one("color24", ILC_COLOR24, 1, 0);
    return 0;
}
