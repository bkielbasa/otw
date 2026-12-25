/* icon2111: what icons of PNG images, cursors of .cur and .ani files and
 * icons and cursors of a module's resources draw with DrawIconEx
 * (DI_NORMAL, DI_MASK, DI_IMAGE), what GetIconInfo gives back of them, and
 * what GetIconInfoExA / ExW say of where they came from (wResID,
 * szModName, szResName) (#2111).
 *
 * Every image here is made by this program. `icon2111.exe write` writes
 * res2111.ico and res2111.cur for icon2111.rc; `icon2111.exe` measures.
 *
 * The PNG image is 256 x 256 RGBA: columns 0-127 0x123456, 128-255
 * 0xBF7F3F (straight colours); rows 0-63 alpha 0xFF, 64-127 0x80,
 * 128-191 0x40, 192-255 0. Sampled at x 32 and 160 in the middle of each
 * band (eight points), scaled for a smaller draw.
 *
 * The cursor image is 32 x 32, 4 bits: its AND mask 0 in columns 0-15 and
 * 1 in 16-31; its colour 0x123456 (entry 5) in rows 0-15, black in 16-23,
 * white (entry 15) in 24-31; hot spot 3, 5. The monochrome one alike with
 * a black and white palette (rows 0-15 black there too). Sampled at
 * (4, 4), (20, 4), (4, 20), (20, 20), (4, 28), (28, 28).
 *
 * Each draw goes at (0, 0) into a 32-bit top-down DIB section filled with
 * 0x0000FF00 first.
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define MAXPOINTS 8

typedef struct {
    int count;
    int at[MAXPOINTS][2];
} Points;

static const Points png_points = {8, {{32, 32}, {160, 32}, {32, 96}, {160, 96}, {32, 160}, {160, 160}, {32, 224}, {160, 224}}};
static const Points cur_points = {6, {{4, 4}, {20, 4}, {4, 20}, {20, 20}, {4, 28}, {28, 28}}};

static DWORD canvas[256 * 256 * 2];

/* ---- PNG ---- */

static unsigned long crc_table[256];

static unsigned long crc(const BYTE *data, size_t length, unsigned long c)
{
    size_t i;
    if (!crc_table[1]) {
        unsigned long n, k, v;
        for (n = 0; n < 256; n++) {
            v = n;
            for (k = 0; k < 8; k++)
                v = v & 1 ? 0xEDB88320UL ^ (v >> 1) : v >> 1;
            crc_table[n] = v;
        }
    }
    for (i = 0; i < length; i++)
        c = crc_table[(c ^ data[i]) & 0xFF] ^ (c >> 8);
    return c;
}

static BYTE png[300000];
static BYTE raw[256 * (1 + 256 * 4)];

static void be32(BYTE *at, unsigned long v)
{
    at[0] = (BYTE)(v >> 24);
    at[1] = (BYTE)(v >> 16);
    at[2] = (BYTE)(v >> 8);
    at[3] = (BYTE)v;
}

static size_t chunk(size_t at, const char *kind, const BYTE *body, size_t length)
{
    be32(png + at, (unsigned long)length);
    memcpy(png + at + 4, kind, 4);
    if (length)
        memcpy(png + at + 8, body, length);
    be32(png + at + 8 + length, crc(png + at + 4, length + 4, 0xFFFFFFFFUL) ^ 0xFFFFFFFFUL);
    return at + 12 + length;
}

/* A 256 x 256 RGBA PNG (stored deflate blocks): its size in bytes. */
static size_t make_png(void)
{
    static const BYTE signature[8] = {0x89, 'P', 'N', 'G', 13, 10, 26, 10};
    static BYTE zlib[sizeof raw + 1024];
    BYTE header[13];
    size_t at, z = 0, done = 0, total = sizeof raw;
    unsigned long a = 1, b = 0;
    int x, y;
    for (y = 0; y < 256; y++) {
        BYTE *row = raw + y * (1 + 256 * 4);
        row[0] = 0;
        for (x = 0; x < 256; x++) {
            DWORD colour = x < 128 ? 0x123456 : 0xBF7F3F;
            BYTE alpha = y < 64 ? 0xFF : y < 128 ? 0x80 : y < 192 ? 0x40 : 0;
            BYTE *p = row + 1 + x * 4;
            p[0] = (BYTE)(colour >> 16);
            p[1] = (BYTE)(colour >> 8);
            p[2] = (BYTE)colour;
            p[3] = alpha;
        }
    }
    for (done = 0; done < total; done++) {
        a = (a + raw[done]) % 65521;
        b = (b + a) % 65521;
    }
    zlib[z++] = 0x78;
    zlib[z++] = 0x01;
    for (done = 0; done < total;) {
        size_t n = total - done > 65535 ? 65535 : total - done;
        zlib[z++] = done + n == total ? 1 : 0;
        zlib[z++] = (BYTE)n;
        zlib[z++] = (BYTE)(n >> 8);
        zlib[z++] = (BYTE)~n;
        zlib[z++] = (BYTE)(~n >> 8);
        memcpy(zlib + z, raw + done, n);
        z += n;
        done += n;
    }
    be32(zlib + z, b << 16 | a);
    z += 4;
    memcpy(png, signature, 8);
    be32(header, 256);
    be32(header + 4, 256);
    header[8] = 8;
    header[9] = 6;
    header[10] = header[11] = header[12] = 0;
    at = chunk(8, "IHDR", header, 13);
    at = chunk(at, "IDAT", zlib, z);
    return chunk(at, "IEND", NULL, 0);
}

/* ---- the cursor image ---- */

static BYTE dib[40 + 16 * 4 + 32 * 16 + 32 * 4];

/* A 32 x 32 image of 4 bits (mono: 1 bit, black and white): its size. */
static int make_cursor_dib(int mono)
{
    BITMAPINFOHEADER *h = (BITMAPINFOHEADER *)dib;
    int bits = mono ? 1 : 4, colours = 1 << bits;
    int stride = ((32 * bits + 31) / 32) * 4;
    BYTE *palette = dib + 40, *xor_bits, *and_bits;
    int x, y;
    memset(dib, 0, sizeof dib);
    h->biSize = 40;
    h->biWidth = 32;
    h->biHeight = 64;
    h->biPlanes = 1;
    h->biBitCount = (WORD)bits;
    if (mono) {
        palette[4] = palette[5] = palette[6] = 0xFF;
    } else {
        palette[5 * 4 + 0] = 0x56;
        palette[5 * 4 + 1] = 0x34;
        palette[5 * 4 + 2] = 0x12;
        palette[15 * 4 + 0] = palette[15 * 4 + 1] = palette[15 * 4 + 2] = 0xFF;
    }
    xor_bits = palette + colours * 4;
    and_bits = xor_bits + stride * 32;
    for (y = 0; y < 32; y++) {
        BYTE *row = xor_bits + (31 - y) * stride;
        BYTE *mask = and_bits + (31 - y) * 4;
        mask[2] = mask[3] = 0xFF;
        for (x = 0; x < 32; x++) {
            int index = y < 16 ? (mono ? 0 : 5) : y < 24 ? 0 : (mono ? 1 : 15);
            if (mono) {
                if (index)
                    row[x / 8] |= (BYTE)(0x80 >> (x % 8));
            } else {
                row[x / 2] |= (BYTE)(x % 2 ? index : index << 4);
            }
        }
    }
    return (int)(and_bits + 4 * 32 - dib);
}

/* ---- files ---- */

static BYTE file[400000];

/* An .ico (kind 1) or .cur (kind 2) file of one image: its size. */
static size_t make_file(int kind, const BYTE *image, size_t size, int side, int bits)
{
    memset(file, 0, 22);
    file[2] = (BYTE)kind;
    file[4] = 1;
    file[6] = (BYTE)(side == 256 ? 0 : side);
    file[7] = (BYTE)(side == 256 ? 0 : side);
    if (kind == 2) {
        file[10] = 3; /* hot spot x */
        file[12] = 5; /* hot spot y */
    } else {
        file[10] = 1;
        file[12] = (BYTE)bits;
    }
    memcpy(file + 14, &size, 4);
    file[18] = 22;
    memcpy(file + 22, image, size);
    return 22 + size;
}

/* An .ani file of one frame, the .cur file in `file`: its size, in `ani`. */
static BYTE ani[sizeof file + 128];

static size_t make_ani(size_t cur)
{
    DWORD header[9] = {36, 1, 1, 32, 32, 4, 1, 10, 1};
    size_t at = 0;
    DWORD n;
    memcpy(ani, "RIFF", 4);
    memcpy(ani + 8, "ACON", 4);
    at = 12;
    memcpy(ani + at, "anih", 4);
    n = 36;
    memcpy(ani + at + 4, &n, 4);
    memcpy(ani + at + 8, header, 36);
    at += 44;
    memcpy(ani + at, "LIST", 4);
    n = (DWORD)(4 + 8 + cur + (cur & 1));
    memcpy(ani + at + 4, &n, 4);
    memcpy(ani + at + 8, "fram", 4);
    memcpy(ani + at + 12, "icon", 4);
    n = (DWORD)cur;
    memcpy(ani + at + 16, &n, 4);
    memcpy(ani + at + 20, file, cur);
    at += 20 + cur + (cur & 1);
    n = (DWORD)(at - 8);
    memcpy(ani + 4, &n, 4);
    return at;
}

static void write_file(const char *path, const BYTE *bytes, size_t size)
{
    FILE *f = fopen(path, "wb");
    fwrite(bytes, 1, size, f);
    fclose(f);
}

static char temp_path[MAX_PATH];

static const char *temp_file(const BYTE *bytes, size_t size)
{
    char dir[MAX_PATH];
    GetTempPathA(sizeof dir, dir);
    GetTempFileNameA(dir, "i21", 0, temp_path);
    write_file(temp_path, bytes, size);
    return temp_path;
}

/* ---- measuring ---- */

static void samples(const char *what, HBITMAP bitmap, int width, int height, int rows_from, const Points *points, int scale_down)
{
    HDC screen = GetDC(NULL);
    BITMAPINFO info;
    int i, got;
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    memset(canvas, 0xAB, sizeof canvas);
    got = GetDIBits(screen, bitmap, 0, height, canvas, &info, DIB_RGB_COLORS);
    printf("    %-7s %3d:", what, got);
    for (i = 0; i < points->count; i++)
        printf(" %08lX", (unsigned long)canvas[(points->at[i][1] / scale_down + rows_from) * width + points->at[i][0] / scale_down]);
    printf("\n");
    ReleaseDC(NULL, screen);
}

static void info(HICON icon, const Points *points, int side)
{
    ICONINFO ii;
    BITMAP mask, colour;
    int down;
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
    down = side / mask.bmWidth;
    if (down < 1)
        down = 1;
    samples("mask", ii.hbmMask, mask.bmWidth, mask.bmHeight, 0, points, down);
    if (!ii.hbmColor)
        samples("mask+h", ii.hbmMask, mask.bmWidth, mask.bmHeight, mask.bmHeight / 2, points, down);
    if (ii.hbmColor) {
        samples("colour", ii.hbmColor, colour.bmWidth, colour.bmHeight, 0, points, down);
        DeleteObject(ii.hbmColor);
    }
    DeleteObject(ii.hbmMask);
}

/* Draw `icon` `size` square with DI_NORMAL, DI_MASK, DI_IMAGE; the points
 * of an image `side` square scaled to it. */
static void draw(const char *name, HICON icon, int size, int side, const Points *points)
{
    static const char *ops[] = {"DI_NORMAL", "DI_MASK", "DI_IMAGE"};
    static const UINT flags[] = {DI_NORMAL, DI_MASK, DI_IMAGE};
    HDC dc = CreateCompatibleDC(NULL);
    BITMAPINFO bi;
    DWORD *pixels;
    HBITMAP section, old;
    int op, i, ok, down = side / size;
    printf("%s: %s\n", name, icon ? "made" : "NULL");
    if (!icon) {
        printf("  error %lu\n", GetLastError());
        DeleteDC(dc);
        return;
    }
    ZeroMemory(&bi, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = size;
    bi.bmiHeader.biHeight = -size;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    section = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&pixels, NULL, 0);
    old = (HBITMAP)SelectObject(dc, section);
    for (op = 0; op < 3; op++) {
        for (i = 0; i < size * size; i++)
            pixels[i] = 0x0000FF00;
        ok = DrawIconEx(dc, 0, 0, icon, size, size, 0, NULL, flags[op]);
        GdiFlush();
        printf("  %-9s %d:", ops[op], ok);
        for (i = 0; i < points->count; i++)
            printf(" %08lX", (unsigned long)pixels[(points->at[i][1] / down) * size + points->at[i][0] / down]);
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(section);
    DeleteDC(dc);
    info(icon, points, side);
}

static char self[MAX_PATH];

static void print_name_a(const char *what, const char *name, const char *from)
{
    if (!name[0])
        printf(" %s \"\"", what);
    else if (!lstrcmpiA(name, self))
        printf(" %s <self>", what);
    else if (from && !lstrcmpiA(name, from))
        printf(" %s <file>", what);
    else
        printf(" %s \"%s\"", what, name);
}

/* GetIconInfoExA and ExW of `icon`; `from`: the file it was loaded from. */
static void info_ex(const char *name, HICON icon, const char *from)
{
    ICONINFOEXA a;
    ICONINFOEXW w;
    char narrow[2][MAX_PATH];
    WCHAR own[MAX_PATH];
    BOOL ok;
    int i;
    printf("%s: %s\n", name, icon ? "made" : "NULL");
    if (!icon)
        return;
    ZeroMemory(&a, sizeof a);
    a.cbSize = sizeof a;
    memset(a.szModName, 'x', 16);
    memset(a.szResName, 'x', 16);
    a.szModName[16] = a.szResName[16] = 0;
    a.wResID = 0xABCD;
    ok = GetIconInfoExA(icon, &a);
    printf("  ExA %d fIcon %d hot %lu,%lu wResID %u", ok, a.fIcon, a.xHotspot, a.yHotspot, a.wResID);
    print_name_a("mod", a.szModName, from);
    print_name_a("res", a.szResName, from);
    printf("\n  ExA szModName bytes:");
    for (i = 0; i < 16; i++)
        printf(" %02X", (BYTE)a.szModName[i]);
    printf("\n");
    if (ok) {
        DeleteObject(a.hbmMask);
        if (a.hbmColor)
            DeleteObject(a.hbmColor);
    }
    ZeroMemory(&w, sizeof w);
    w.cbSize = sizeof w;
    w.wResID = 0xABCD;
    ok = GetIconInfoExW(icon, &w);
    WideCharToMultiByte(CP_ACP, 0, w.szModName, -1, narrow[0], MAX_PATH, NULL, NULL);
    WideCharToMultiByte(CP_ACP, 0, w.szResName, -1, narrow[1], MAX_PATH, NULL, NULL);
    printf("  ExW %d fIcon %d hot %lu,%lu wResID %u", ok, w.fIcon, w.xHotspot, w.yHotspot, w.wResID);
    print_name_a("mod", narrow[0], from);
    print_name_a("res", narrow[1], from);
    GetModuleFileNameW(NULL, own, MAX_PATH);
    printf(" (mod %s GetModuleFileNameW's)\n", lstrcmpW(w.szModName, own) ? "is not exactly" : "is exactly");
    if (ok) {
        DeleteObject(w.hbmMask);
        if (w.hbmColor)
            DeleteObject(w.hbmColor);
    }
    ZeroMemory(&a, sizeof a);
    a.cbSize = sizeof a - 1;
    SetLastError(0);
    ok = GetIconInfoExA(icon, &a);
    printf("  ExA cbSize-1 %d error %lu\n", ok, GetLastError());
    if (ok) {
        DeleteObject(a.hbmMask);
        if (a.hbmColor)
            DeleteObject(a.hbmColor);
    }
}

static HICON from_png_file(int size)
{
    size_t n = make_png();
    size_t total = make_file(1, png, n, 256, 32);
    HICON icon = (HICON)LoadImageA(NULL, temp_file(file, total), IMAGE_ICON, size, size, LR_LOADFROMFILE);
    DeleteFileA(temp_path);
    return icon;
}

int main(int argc, char **argv)
{
    HINSTANCE self_module = GetModuleHandleA(NULL);
    size_t n, cur;
    HICON icon;
    if (argc > 1 && !strcmp(argv[1], "write")) {
        n = make_cursor_dib(0);
        write_file("res2111.cur", file, make_file(2, dib, n, 32, 4));
        write_file("res2111.ico", file, make_file(1, dib, n, 32, 4));
        return 0;
    }
    GetModuleFileNameA(NULL, self, sizeof self);

    /* PNG images. */
    draw("png-file-256", from_png_file(256), 256, 256, &png_points);
    draw("png-file-32", from_png_file(32), 32, 256, &png_points);
    n = make_png();
    draw("png-resource-256", CreateIconFromResourceEx(png, (DWORD)n, TRUE, 0x00030000, 256, 256, 0), 256, 256, &png_points);
    draw("png-resource-0", CreateIconFromResourceEx(png, (DWORD)n, TRUE, 0x00030000, 0, 0, LR_DEFAULTSIZE), 32, 256, &png_points);

    /* .cur and .ani files. */
    n = make_cursor_dib(0);
    cur = make_file(2, dib, n, 32, 4);
    icon = LoadCursorFromFileA(temp_file(file, cur));
    draw("cur-loadcursorfromfile", icon, 32, 32, &cur_points);
    info_ex("cur-loadcursorfromfile-ex", icon, temp_path);
    draw("cur-loadimage", (HICON)LoadImageA(NULL, temp_path, IMAGE_CURSOR, 0, 0, LR_LOADFROMFILE), 32, 32, &cur_points);
    draw("cur-loadimage-16", (HICON)LoadImageA(NULL, temp_path, IMAGE_CURSOR, 16, 16, LR_LOADFROMFILE), 16, 32, &cur_points);
    DeleteFileA(temp_path);
    n = make_cursor_dib(1);
    cur = make_file(2, dib, n, 32, 1);
    draw("cur-mono", LoadCursorFromFileA(temp_file(file, cur)), 32, 32, &cur_points);
    DeleteFileA(temp_path);
    n = make_cursor_dib(0);
    cur = make_file(2, dib, n, 32, 4);
    draw("ani-first", LoadCursorFromFileA(temp_file(ani, make_ani(cur))), 32, 32, &cur_points);
    DeleteFileA(temp_path);

    /* Where icons came from. */
    info_ex("loadicon-id", LoadIconA(self_module, MAKEINTRESOURCEA(1)), NULL);
    info_ex("loadicon-name", LoadIconA(self_module, "Named2111"), NULL);
    info_ex("loadimage-id-16", (HICON)LoadImageA(self_module, MAKEINTRESOURCEA(1), IMAGE_ICON, 16, 16, 0), NULL);
    info_ex("loadimage-id-shared", (HICON)LoadImageA(self_module, MAKEINTRESOURCEA(1), IMAGE_ICON, 0, 0, LR_SHARED | LR_DEFAULTSIZE), NULL);
    info_ex("loadimage-name-0", (HICON)LoadImageA(self_module, "Named2111", IMAGE_ICON, 0, 0, 0), NULL);
    info_ex("copyicon-of-id", CopyIcon(LoadIconA(self_module, MAKEINTRESOURCEA(1))), NULL);
    info_ex("loadcursor-id", LoadCursorA(self_module, MAKEINTRESOURCEA(7)), NULL);
    info_ex("loadicon-system", LoadIconA(NULL, IDI_APPLICATION), NULL);
    info_ex("loadcursor-system", LoadCursorA(NULL, IDC_ARROW), NULL);
    n = make_cursor_dib(0);
    info_ex("createiconfromresource", CreateIconFromResourceEx(dib, (DWORD)n, TRUE, 0x00030000, 0, 0, 0), NULL);
    icon = (HICON)LoadImageA(NULL, temp_file(file, make_file(1, dib, n, 32, 4)), IMAGE_ICON, 0, 0, LR_LOADFROMFILE);
    info_ex("ico-file", icon, temp_path);
    DeleteFileA(temp_path);
    return 0;
}
