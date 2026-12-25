/* icon2106: what icons and cursors loaded from icon images (an RT_ICON
 * resource's bytes: CreateIconFromResourceEx; an .ico file: LoadImage
 * LR_LOADFROMFILE) draw with DrawIcon and DrawIconEx (DI_NORMAL, DI_MASK,
 * DI_IMAGE), what GetIconInfo gives back of them, and what CopyIcon,
 * CopyImage and DuplicateIcon of one draw (#2106).
 *
 * Each image is 16 x 16 (a DIB twice as tall: XOR bits, then the AND
 * mask). Its AND mask is 0 in columns 0-7 and 1 in columns 8-15. Its
 * colour is 0x123456 (a palette's entry for 1, 4 and 8 bits; white for
 * the black-and-white one) in rows 0-7 and black in rows 8-15. The 32-bit
 * one with alpha has alpha 0xFF in rows 0-3 and 8-11, 0x80 in rows 4-5
 * and 12-13, 0 in rows 6-7 and 14-15; the other 32-bit one alpha 0
 * everywhere.
 *
 * Sampled at (2, 2) AND 0 / colour, (10, 2) AND 1 / colour, (2, 10) AND 0
 * / black, (10, 10) AND 1 / black, (6, 6), (14, 6), (6, 14), (14, 14),
 * (2, 4), (10, 4): ten pixels. Each draw goes at (0, 0) into a 32 x 32
 * 32-bit top-down DIB section filled with 0x0000FF00 first; DrawIconEx
 * 16 x 16, DrawIcon at its own size (SM_CXICON), the points scaled.
 *
 *   mono    1 bit, palette black and white
 *   pal1    1 bit, palette black and 0x123456
 *   pal4    4 bits, entry 5 0x123456
 *   pal8    8 bits, entry 200 0x123456
 *   rgb24   24 bits
 *   zero32  32 bits, alpha 0 everywhere
 *   alpha32 32 bits with alpha
 *   cur4    pal4 as a cursor (fIcon FALSE, hot spot 3, 5)
 *   file4   pal4 written to an .ico file, LoadImage IMAGE_ICON
 *           LR_LOADFROMFILE at 16 x 16
 *   file32  alpha32 so
 * then CopyIcon, CopyImage (IMAGE_ICON, 0, 0, 0) and DuplicateIcon of
 * pal4.
 */
#include <windows.h>
#include <shellapi.h>
#include <stdio.h>
#include <string.h>

#define SIDE 16
#define AREA 32
#define POINTS 10

static const int at[POINTS][2] = {{2, 2}, {10, 2}, {2, 10}, {10, 10}, {6, 6}, {14, 6}, {6, 14}, {14, 14}, {2, 4}, {10, 4}};

static BYTE dib[40 + 256 * 4 + SIDE * SIDE * 4 + SIDE * 4];

/* An RT_ICON image: its size in bytes. */
static int make(int bits, DWORD lit, int alpha)
{
    BITMAPINFOHEADER *h = (BITMAPINFOHEADER *)dib;
    int colours = bits <= 8 ? 1 << bits : 0;
    int stride = ((SIDE * bits + 31) / 32) * 4;
    BYTE *palette = dib + 40, *xor_bits, *and_bits;
    int index = bits == 1 ? 1 : bits == 4 ? 5 : 200;
    int x, y;
    memset(dib, 0, sizeof dib);
    h->biSize = 40;
    h->biWidth = SIDE;
    h->biHeight = 2 * SIDE;
    h->biPlanes = 1;
    h->biBitCount = (WORD)bits;
    h->biCompression = BI_RGB;
    if (colours) {
        palette[index * 4 + 0] = (BYTE)(lit & 0xFF);
        palette[index * 4 + 1] = (BYTE)(lit >> 8 & 0xFF);
        palette[index * 4 + 2] = (BYTE)(lit >> 16 & 0xFF);
    }
    xor_bits = palette + colours * 4;
    and_bits = xor_bits + stride * SIDE;
    for (y = 0; y < SIDE; y++) {
        BYTE *row = xor_bits + (SIDE - 1 - y) * stride;
        BYTE *mask = and_bits + (SIDE - 1 - y) * 4;
        mask[1] = 0xFF;
        for (x = 0; x < SIDE; x++) {
            int on = y < 8;
            switch (bits) {
            case 1:
                if (on)
                    row[x / 8] |= (BYTE)(0x80 >> (x % 8));
                break;
            case 4:
                if (on)
                    row[x / 2] |= (BYTE)(x % 2 ? index : index << 4);
                break;
            case 8:
                if (on)
                    row[x] = (BYTE)index;
                break;
            default: {
                BYTE *p = row + x * (bits / 8);
                p[0] = on ? (BYTE)(lit & 0xFF) : 0;
                p[1] = on ? (BYTE)(lit >> 8 & 0xFF) : 0;
                p[2] = on ? (BYTE)(lit >> 16 & 0xFF) : 0;
                if (bits == 32)
                    p[3] = !alpha ? 0 : (y % 8) < 4 ? 0xFF : (y % 8) < 6 ? 0x80 : 0;
            }
            }
        }
    }
    return (int)(and_bits + 4 * SIDE - dib);
}

static void samples(const char *what, HBITMAP bitmap, int height, int rows_from)
{
    HDC screen = GetDC(NULL);
    BITMAPINFO info;
    DWORD pixels[SIDE * 2 * SIDE];
    int i, got;
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = SIDE;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    memset(pixels, 0xAB, sizeof pixels);
    got = GetDIBits(screen, bitmap, 0, height, pixels, &info, DIB_RGB_COLORS);
    printf("    %-7s %2d:", what, got);
    for (i = 0; i < POINTS; i++)
        printf(" %08lX", (unsigned long)pixels[(at[i][1] + rows_from) * SIDE + at[i][0]]);
    printf("\n");
    ReleaseDC(NULL, screen);
}

static void info(HICON icon)
{
    ICONINFO ii;
    BITMAP mask, colour;
    if (!GetIconInfo(icon, &ii)) {
        printf("  GetIconInfo 0 (%lu)\n", GetLastError());
        return;
    }
    GetObject(ii.hbmMask, sizeof mask, &mask);
    printf("  GetIconInfo fIcon %d hot %lu,%lu mask %ldx%ld %d bpp", ii.fIcon, ii.xHotspot, ii.yHotspot, mask.bmWidth, mask.bmHeight, mask.bmBitsPixel);
    if (ii.hbmColor) {
        GetObject(ii.hbmColor, sizeof colour, &colour);
        printf(" colour %ldx%ld %d bpp\n", colour.bmWidth, colour.bmHeight, colour.bmBitsPixel);
    } else {
        printf(" colour NULL\n");
    }
    samples("mask", ii.hbmMask, mask.bmHeight, 0);
    if (mask.bmHeight == 2 * SIDE)
        samples("mask+16", ii.hbmMask, mask.bmHeight, SIDE);
    if (ii.hbmColor) {
        samples("colour", ii.hbmColor, colour.bmHeight, 0);
        DeleteObject(ii.hbmColor);
    }
    DeleteObject(ii.hbmMask);
}

static void draw(const char *name, HICON icon, int all)
{
    static const char *ops[] = {"DrawIcon", "DI_NORMAL", "DI_MASK", "DI_IMAGE"};
    static const UINT flags[] = {0, DI_NORMAL, DI_MASK, DI_IMAGE};
    HDC dc = CreateCompatibleDC(NULL);
    BITMAPINFO bi;
    DWORD *pixels;
    HBITMAP section, old;
    int op, i, ok, scale;
    printf("%s: icon %s\n", name, icon ? "made" : "NULL");
    if (!icon) {
        printf("  error %lu\n", GetLastError());
        DeleteDC(dc);
        return;
    }
    ZeroMemory(&bi, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = AREA;
    bi.bmiHeader.biHeight = -AREA;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    section = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&pixels, NULL, 0);
    old = (HBITMAP)SelectObject(dc, section);
    for (op = 0; op < 4; op++) {
        if (!all && op != 1 && op != 2)
            continue;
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
        for (i = 0; i < POINTS; i++)
            printf(" %08lX", (unsigned long)pixels[at[i][1] * scale * AREA + at[i][0] * scale]);
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(section);
    DeleteDC(dc);
    if (all)
        info(icon);
}

static HICON from_bytes(int bits, DWORD lit, int alpha, BOOL is_icon)
{
    int size = make(bits, lit, alpha);
    if (!is_icon) {
        static BYTE cursor[sizeof dib + 4];
        cursor[0] = 3;
        cursor[1] = 0;
        cursor[2] = 5;
        cursor[3] = 0;
        memcpy(cursor + 4, dib, size);
        return CreateIconFromResourceEx(cursor, size + 4, FALSE, 0x00030000, 0, 0, 0);
    }
    return CreateIconFromResourceEx(dib, size, TRUE, 0x00030000, 0, 0, 0);
}

static HICON from_file(int bits, DWORD lit, int alpha)
{
    int size = make(bits, lit, alpha);
    char path[MAX_PATH], dir[MAX_PATH];
    BYTE head[22];
    FILE *f;
    HICON icon;
    GetTempPathA(sizeof dir, dir);
    GetTempFileNameA(dir, "ico", 0, path);
    memset(head, 0, sizeof head);
    head[2] = 1; /* type: icon */
    head[4] = 1; /* one image */
    head[6] = SIDE;
    head[7] = SIDE;
    head[10] = 1; /* planes */
    head[12] = (BYTE)bits;
    memcpy(head + 14, &size, 4);
    head[18] = 22; /* offset */
    f = fopen(path, "wb");
    fwrite(head, 1, sizeof head, f);
    fwrite(dib, 1, size, f);
    fclose(f);
    icon = (HICON)LoadImageA(NULL, path, IMAGE_ICON, SIDE, SIDE, LR_LOADFROMFILE);
    DeleteFileA(path);
    return icon;
}

int main(void)
{
    HICON icon, copy;
    printf("SM_CXICON %d\n", GetSystemMetrics(SM_CXICON));
    draw("mono", from_bytes(1, 0xFFFFFF, 0, TRUE), 1);
    draw("pal1", from_bytes(1, 0x123456, 0, TRUE), 1);
    draw("pal4", from_bytes(4, 0x123456, 0, TRUE), 1);
    draw("pal8", from_bytes(8, 0x123456, 0, TRUE), 1);
    draw("rgb24", from_bytes(24, 0x123456, 0, TRUE), 1);
    draw("zero32", from_bytes(32, 0x123456, 0, TRUE), 1);
    draw("alpha32", from_bytes(32, 0x123456, 1, TRUE), 1);
    draw("cur4", from_bytes(4, 0x123456, 0, FALSE), 1);
    draw("file4", from_file(4, 0x123456, 0), 1);
    draw("file32", from_file(32, 0x123456, 1), 1);
    icon = from_bytes(4, 0x123456, 0, TRUE);
    copy = CopyIcon(icon);
    printf("CopyIcon: %s handle\n", copy == icon ? "the same" : "another");
    draw("copyicon", copy, 0);
    copy = (HICON)CopyImage(icon, IMAGE_ICON, 0, 0, 0);
    printf("CopyImage: %s handle\n", copy == icon ? "the same" : "another");
    draw("copyimage", copy, 0);
    copy = DuplicateIcon(NULL, icon);
    printf("DuplicateIcon: %s handle\n", copy == icon ? "the same" : "another");
    DestroyIcon(icon);
    draw("duplicate", copy, 0);
    return 0;
}
