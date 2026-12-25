/* il2105: how an image list keeps and draws a 32-bit image's partial
 * alpha (#2105), after il2096.c showed comctl32 6 blending alpha 0x80.
 *
 * Built twice: plain (comctl32 5) and with /DIL_V6 (a common controls 6
 * manifest).
 *
 * The image, 8 x 4, one value (0xAARRGGBB as the DIB keeps it) per
 * column, every row alike:
 *   0 0x00FF00FF  1 0xFF000000  2 0x80402010  3 0x40C08040
 *   4 0x7F204080  5 0x01FFFFFF  6 0xFE102030  7 0xFF123456
 * ("noalpha": the same colours, every alpha 0.) The mask, where one is
 * given: 1 (see-through) in columns 0 and 3.
 *
 * Each draw goes at (0, 0) into a 16 x 8 32-bit top-down DIB section
 * filled with 0x00F0F0F0; printed: row 1, columns 0-7, whole (alpha too).
 * Colours are COLORREFs (0x00BBGGRR) where they are arguments.
 */
#ifdef IL_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif
#include <windows.h>
#include <commctrl.h>
#include <objbase.h>
#include <stdio.h>
#include <string.h>

#define W 8
#define H 4

static const DWORD COLUMN[W] = {0x00FF00FF, 0xFF000000, 0x80402010, 0x40C08040, 0x7F204080, 0x01FFFFFF, 0xFE102030, 0xFF123456};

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

static HBITMAP image(int alpha)
{
    DWORD *bits;
    HBITMAP bitmap = section(W, H, &bits);
    int x, y;
    for (y = 0; y < H; y++)
        for (x = 0; x < W; x++)
            bits[y * W + x] = alpha ? COLUMN[x] : (COLUMN[x] & 0xFFFFFF);
    GdiFlush();
    return bitmap;
}

/* An opaque image of one colour (0xAARRGGBB, alpha 0xFF). */
static HBITMAP solid(DWORD value)
{
    DWORD *bits;
    HBITMAP bitmap = section(W, H, &bits);
    int i;
    for (i = 0; i < W * H; i++)
        bits[i] = value;
    GdiFlush();
    return bitmap;
}

static HBITMAP mask(void)
{
    BYTE rows[2 * H];
    int y;
    for (y = 0; y < H; y++) {
        rows[2 * y] = 0x90;
        rows[2 * y + 1] = 0;
    }
    return CreateBitmap(W, H, 1, 1, rows);
}

static HDC target_dc;
static DWORD *target;

static void fill(void)
{
    int i;
    for (i = 0; i < 16 * 8; i++)
        target[i] = 0x00F0F0F0;
    GdiFlush();
}

static void row(const char *label, int ok)
{
    int x;
    GdiFlush();
    printf("  %-22s %d:", label, ok);
    for (x = 0; x < W; x++)
        printf(" %08lX", (unsigned long)target[1 * 16 + x]);
    printf("\n");
}

static void drawex(const char *label, HIMAGELIST list, int index, COLORREF bk, COLORREF fg, UINT style)
{
    int ok;
    fill();
    ok = ImageList_DrawEx(list, index, target_dc, 0, 0, W, H, bk, fg, style);
    row(label, ok);
}

static void indirect(const char *label, HIMAGELIST list, UINT style, DWORD state, DWORD frame)
{
    IMAGELISTDRAWPARAMS p;
    int ok;
    ZeroMemory(&p, sizeof p);
    p.cbSize = sizeof p;
    p.himl = list;
    p.i = 0;
    p.hdcDst = target_dc;
    p.cx = W;
    p.cy = H;
    p.rgbBk = CLR_DEFAULT;
    p.rgbFg = CLR_DEFAULT;
    p.fStyle = style;
    p.fState = state;
    p.Frame = frame;
    fill();
    ok = ImageList_DrawIndirect(&p);
    row(label, ok);
}

/* A bitmap's row 1 (from `left`), as 32-bit pixels. */
static void bits_of(const char *label, HBITMAP bitmap, int left)
{
    BITMAPINFO info;
    DWORD pixels[64 * 64];
    HDC dc = CreateCompatibleDC(NULL);
    BITMAP b;
    int x, lines;
    if (!bitmap || !GetObject(bitmap, sizeof b, &b) || b.bmWidth > 64 || b.bmHeight > 64) {
        printf("  %-22s none\n", label);
        DeleteDC(dc);
        return;
    }
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = b.bmWidth;
    info.bmiHeader.biHeight = -b.bmHeight;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    lines = GetDIBits(dc, bitmap, 0, b.bmHeight, pixels, &info, DIB_RGB_COLORS);
    printf("  %-22s %dx%d %d bpp %d:", label, (int)b.bmWidth, (int)b.bmHeight, (int)b.bmBitsPixel, lines);
    for (x = 0; x < W; x++)
        printf(" %08lX", (unsigned long)pixels[1 * b.bmWidth + left + x]);
    printf("\n");
    DeleteDC(dc);
}

static void info_of(const char *label, HIMAGELIST list, int index)
{
    IMAGEINFO info;
    char name[64];
    ZeroMemory(&info, sizeof info);
    if (!ImageList_GetImageInfo(list, index, &info)) {
        printf("  %s none\n", label);
        return;
    }
    printf("  %s rect %ld,%ld,%ld,%ld\n", label, info.rcImage.left, info.rcImage.top, info.rcImage.right, info.rcImage.bottom);
    /* Image 0 is at the bitmaps' top left. */
    sprintf(name, "%s-image", label);
    bits_of(name, info.hbmImage, info.rcImage.left);
    sprintf(name, "%s-mask", label);
    bits_of(name, info.hbmMask, info.rcImage.left);
}

static void icon_of(HIMAGELIST list)
{
    HICON icon = ImageList_GetIcon(list, 0, ILD_NORMAL);
    ICONINFO info;
    int ok;
    if (!icon || !GetIconInfo(icon, &info)) {
        printf("  geticon none\n");
        return;
    }
    bits_of("geticon-colour", info.hbmColor, 0);
    bits_of("geticon-mask", info.hbmMask, 0);
    fill();
    ok = DrawIconEx(target_dc, 0, 0, icon, W, H, 0, NULL, DI_NORMAL);
    row("geticon-drawiconex", ok);
    DeleteObject(info.hbmColor);
    DeleteObject(info.hbmMask);
    DestroyIcon(icon);
}

static void stream_of(HIMAGELIST list)
{
    IStream *stream;
    HGLOBAL global;
    LARGE_INTEGER zero;
    HIMAGELIST back;
    BYTE *bytes;
    SIZE_T size, i;
    if (CreateStreamOnHGlobal(NULL, TRUE, &stream) != S_OK)
        return;
    printf("  write %d\n", ImageList_Write(list, stream));
    GetHGlobalFromStream(stream, &global);
    size = GlobalSize(global);
    bytes = (BYTE *)GlobalLock(global);
    printf("  stream %lu bytes\n", (unsigned long)size);
    for (i = 0; i < size; i++) {
        if (i % 32 == 0)
            printf("    %04lX:", (unsigned long)i);
        printf(" %02X", bytes[i]);
        if (i % 32 == 31 || i + 1 == size)
            printf("\n");
    }
    GlobalUnlock(global);
    zero.QuadPart = 0;
    stream->lpVtbl->Seek(stream, zero, STREAM_SEEK_SET, NULL);
    back = ImageList_Read(stream);
    printf("  read %s\n", back ? "list" : "NULL");
    if (back) {
        drawex("read-normal", back, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL);
        ImageList_Destroy(back);
    }
    stream->lpVtbl->Release(stream);
}

/* how: 0 Add(NULL mask), 1 Add(mask), 2 AddMasked(0xFF00FF). */
static HIMAGELIST make(UINT flags, int alpha, int how)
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
    printf("  add %d\n", index);
    DeleteObject(bitmap);
    if (m)
        DeleteObject(m);
    return list;
}

static void draws(HIMAGELIST list)
{
    drawex("normal", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL);
    drawex("normal-bk-red", list, 0, 0x000000FF, CLR_DEFAULT, ILD_NORMAL);
    drawex("normal-bk-none", list, 0, CLR_NONE, CLR_DEFAULT, ILD_NORMAL);
    drawex("transparent-bk-red", list, 0, 0x000000FF, CLR_DEFAULT, ILD_TRANSPARENT);
    ImageList_SetBkColor(list, 0x0000FF00);
    drawex("listbk-green-normal", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL);
    drawex("listbk-green-transp", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_TRANSPARENT);
    ImageList_SetBkColor(list, CLR_NONE);
    drawex("blend25", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_BLEND25);
    drawex("blend50", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_BLEND50);
    drawex("blend50-fg-blue", list, 0, CLR_DEFAULT, 0x00FF0000, ILD_BLEND50);
    drawex("blend50-fg-none", list, 0, CLR_DEFAULT, CLR_NONE, ILD_BLEND50);
    drawex("mask", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_MASK);
    drawex("image", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_IMAGE);
    drawex("preservealpha", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_PRESERVEALPHA);
    indirect("indirect-normal", list, ILD_NORMAL, ILS_NORMAL, 0);
    indirect("indirect-alpha80", list, ILD_NORMAL, ILS_ALPHA, 0x80);
}

static void overlay(UINT flags)
{
    HIMAGELIST list = make(flags, 1, 0);
    HBITMAP green = solid(0xFF00C000);
    printf("  add-green %d\n", ImageList_Add(list, green, NULL));
    DeleteObject(green);
    printf("  setoverlay %d\n", ImageList_SetOverlayImage(list, 0, 1));
    drawex("green-overlay1", list, 1, CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL | INDEXTOOVERLAYMASK(1));
    {
        HIMAGELIST copy = ImageList_Duplicate(list);
        drawex("duplicate", copy, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL);
        printf("  copy %d\n", ImageList_Copy(copy, 1, copy, 0, ILCF_MOVE));
        drawex("copied-to-1", copy, 1, CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL);
        ImageList_Destroy(copy);
    }
    {
        HIMAGELIST merged = ImageList_Merge(list, 1, list, 0, 0, 0);
        drawex("merge-green-under", merged, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL);
        info_of("merge-info", merged, 0);
        ImageList_Destroy(merged);
    }
    ImageList_Destroy(list);
}

/* An icon of the image (an all-0 mask): added by ReplaceIcon. */
static void icon_added(UINT flags)
{
    HIMAGELIST list = ImageList_Create(W, H, flags, 4, 4);
    ICONINFO ii;
    HICON icon;
    ZeroMemory(&ii, sizeof ii);
    ii.fIcon = TRUE;
    ii.hbmColor = image(1);
    ii.hbmMask = CreateBitmap(W, H, 1, 1, NULL);
    icon = CreateIconIndirect(&ii);
    printf("  addicon %d\n", ImageList_ReplaceIcon(list, -1, icon));
    drawex("icon-normal", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL);
    info_of("icon-info", list, 0);
    DestroyIcon(icon);
    DeleteObject(ii.hbmColor);
    DeleteObject(ii.hbmMask);
    ImageList_Destroy(list);
}

static void one(const char *name, UINT flags, int alpha, int how, int all)
{
    HIMAGELIST list;
    printf("[%s]\n", name);
    list = make(flags, alpha, how);
    if (all) {
        draws(list);
        info_of("info", list, 0);
        icon_of(list);
        stream_of(list);
    } else {
        drawex("normal", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_NORMAL);
        drawex("transparent", list, 0, CLR_DEFAULT, CLR_DEFAULT, ILD_TRANSPARENT);
        info_of("info", list, 0);
    }
    ImageList_Destroy(list);
}

/* "blend": every pixel of the 8 x 4 drawn, row by row. */
static void all_rows(const char *label, HIMAGELIST list, COLORREF fg, UINT style)
{
    int x, y, ok;
    fill();
    ok = ImageList_DrawEx(list, 0, target_dc, 0, 0, W, H, CLR_DEFAULT, fg, style);
    GdiFlush();
    printf("  %s %d\n", label, ok);
    for (y = 0; y < H; y++) {
        printf("   ");
        for (x = 0; x < W; x++)
            printf(" %08lX", (unsigned long)target[y * 16 + x]);
        printf("\n");
    }
}

/* The alphas of the "ramp" image, row by row: black, the last seven
 * 0x808080. */
static const BYTE RAMP[W * H] = {
    0x40, 0x7F, 0x80, 0x81, 0x88, 0x90, 0x98, 0xA0, 0xA8, 0xB0, 0xB8, 0xC0, 0xC8, 0xD0, 0xD8, 0xE0,
    0xE8, 0xF0, 0xF4, 0xF8, 0xFA, 0xFB, 0xFC, 0xFD, 0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
};

static void blends(const char *name, HIMAGELIST list)
{
    static const struct {
        const char *label;
        COLORREF fg;
        UINT style;
    } cases[] = {
        {"normal", CLR_DEFAULT, ILD_NORMAL},
        {"blend25", CLR_DEFAULT, ILD_BLEND25},
        {"blend50", CLR_DEFAULT, ILD_BLEND50},
        {"blend25-fg-blue", 0x00FF0000, ILD_BLEND25},
        {"blend25-fg-none", CLR_NONE, ILD_BLEND25},
        {"blend50-fg-blue", 0x00FF0000, ILD_BLEND50},
        {"blend50-fg-none", CLR_NONE, ILD_BLEND50},
        {"blend50-transparent", CLR_DEFAULT, ILD_BLEND50 | ILD_TRANSPARENT},
    };
    int i;
    printf("[%s]\n", name);
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++)
        all_rows(cases[i].label, list, cases[i].fg, cases[i].style);
}

static void blend_main(void)
{
    DWORD *bits;
    HBITMAP bitmap = section(W, H, &bits), m;
    HIMAGELIST list;
    int i;
    for (i = 0; i < W * H; i++)
        bits[i] = (DWORD)RAMP[i] << 24 | (i >= 25 ? 0x808080 : 0);
    GdiFlush();
    list = ImageList_Create(W, H, ILC_COLOR32, 4, 4);
    ImageList_Add(list, bitmap, NULL);
    blends("ramp-color32", list);
    ImageList_Destroy(list);
    DeleteObject(bitmap);
    /* Opaque: the probe's image without alpha. */
    bitmap = image(0);
    list = ImageList_Create(W, H, ILC_COLOR24, 4, 4);
    ImageList_Add(list, bitmap, NULL);
    blends("opaque-color24", list);
    ImageList_Destroy(list);
    list = ImageList_Create(W, H, ILC_COLOR32, 4, 4);
    ImageList_Add(list, bitmap, NULL);
    blends("opaque-color32", list);
    ImageList_Destroy(list);
    m = mask();
    list = ImageList_Create(W, H, ILC_COLOR24 | ILC_MASK, 4, 4);
    ImageList_Add(list, bitmap, m);
    blends("opaque-color24-mask", list);
    ImageList_Destroy(list);
    DeleteObject(bitmap);
    /* The probe's image with alpha, in a list with a mask. */
    bitmap = image(1);
    list = ImageList_Create(W, H, ILC_COLOR32 | ILC_MASK, 4, 4);
    ImageList_Add(list, bitmap, m);
    blends("alpha-color32-mask", list);
    ImageList_Destroy(list);
    DeleteObject(bitmap);
    DeleteObject(m);
}

int main(int argc, char **argv)
{
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES};
    HBITMAP old, bitmap;
    InitCommonControlsEx(&icc);
    CoInitialize(NULL);
#ifdef IL_V6
    printf("comctl32 6\n");
#else
    printf("comctl32 5\n");
#endif
    printf("highlight %06lX\n", (unsigned long)GetSysColor(COLOR_HIGHLIGHT));
    target_dc = CreateCompatibleDC(NULL);
    bitmap = section(16, 8, &target);
    old = (HBITMAP)SelectObject(target_dc, bitmap);
    if (argc > 1 && !strcmp(argv[1], "blend")) {
        blend_main();
        return 0;
    }
    one("color32", ILC_COLOR32, 1, 0, 1);
    one("color32-mask", ILC_COLOR32 | ILC_MASK, 1, 1, 1);
    one("color32-noalpha", ILC_COLOR32, 0, 0, 0);
    one("color32-mask-noalpha", ILC_COLOR32 | ILC_MASK, 0, 1, 0);
    one("color24", ILC_COLOR24, 1, 0, 1);
    one("color24-mask", ILC_COLOR24 | ILC_MASK, 1, 1, 1);
    one("color24-addmasked", ILC_COLOR24 | ILC_MASK, 1, 2, 0);
    one("color24-noalpha", ILC_COLOR24, 0, 0, 0);
    one("color24-mask-noalpha", ILC_COLOR24 | ILC_MASK, 0, 1, 0);
    one("color16", ILC_COLOR16, 1, 0, 0);
    one("color8", ILC_COLOR8, 1, 0, 0);
    one("color4", ILC_COLOR4, 1, 0, 0);
    one("color", ILC_COLOR, 1, 0, 0);
    one("color16-mask", ILC_COLOR16 | ILC_MASK, 1, 1, 0);
    printf("[overlay-color32]\n");
    overlay(ILC_COLOR32);
    printf("[overlay-color32-mask]\n");
    overlay(ILC_COLOR32 | ILC_MASK);
    printf("[icon-color32]\n");
    icon_added(ILC_COLOR32);
    printf("[icon-color32-mask]\n");
    icon_added(ILC_COLOR32 | ILC_MASK);
    printf("[icon-color24-mask]\n");
    icon_added(ILC_COLOR24 | ILC_MASK);
    SelectObject(target_dc, old);
    DeleteObject(bitmap);
    DeleteDC(target_dc);
    return 0;
}
