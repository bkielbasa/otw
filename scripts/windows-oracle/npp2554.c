/* What Notepad++'s toolbar and its installer's check box ask of Windows.
 *
 * load   (#2554) LoadImage(IMAGE_BITMAP) of bitmap resources of 1, 4, 8,
 *        24 and 32 bits (and .bmp files) at their own and other sizes,
 *        with LR_LOADMAP3DCOLORS and LR_LOADTRANSPARENT: the bitmap's
 *        size, depth and pixels.
 * add    (#2554) TB_ADDBITMAP of bitmaps as large as the toolbar's
 *        images, smaller, larger, of several images, of none (NULL, a
 *        resource that is not there): its answers, the list's count and
 *        how each image draws over 0x010203; the same bitmap added
 *        again; whole buttons with such images.
 * lines  (#2555) check boxes, radio buttons and push buttons with one
 *        and several lines of text, BS_MULTILINE or not, in DejaVu Sans
 *        16: the box's place, each run of rows with ink beside it, and
 *        the focus rectangle's; how wide a box must be for one line.
 *
 *   cl /nologo /W3 [/DNPP_V6] npp2554.c user32.lib gdi32.lib comctl32.lib
 *   npp2554.exe ..\..\fonts\DejaVuSans.ttf
 *
 * Without NPP_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef NPP_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top;
static HMODULE res;

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(150000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

/* The colours of the 4 x 4 pictures; the second one's first is magenta. */
static const DWORD picture[2][16] = {
    {0xC0C0C0, 0x808080, 0xDFDFDF, 0xFFFFFF, 0x000000, 0xFF0000, 0xC0C0C0, 0x123456, 0xC0C0C0, 0x00FF00, 0xF0F0F0, 0x808080, 0xFFFFFF, 0x0000FF, 0xDFDFDF, 0xC0C0C0},
    {0xFF00FF, 0x808080, 0xDFDFDF, 0xFFFFFF, 0x000000, 0xFF0000, 0xC0C0C0, 0x123456, 0xFF00FF, 0x00FF00, 0xF0F0F0, 0x808080, 0xFFFFFF, 0x0000FF, 0xDFDFDF, 0xC0C0C0},
};

/* A DIB (header, colours, bottom-up rows) `w` x `h` of `bits` whose pixel
 * is `pixel(x, y)`: its size. */
typedef DWORD (*pixel_fn)(int x, int y);
static BYTE dib[65536];
static int which;
static DWORD of_picture(int x, int y) { return picture[which][(y % 4) * 4 + x % 4]; }
static DWORD of_ramp(int x, int y) { return (DWORD)((x * 15 + 10) << 16 | (y * 15 + 10) << 8 | (x == y ? 0x40 : 0)); }
static DWORD of_bits(int x, int y) { return (x + y) % 3 ? 0xFFFFFF : 0; }

static int make_dib(int w, int h, int bits, pixel_fn pixel) {
    memset(dib, 0, sizeof dib);
    BITMAPINFOHEADER *head = (BITMAPINFOHEADER *)dib;
    head->biSize = sizeof *head;
    head->biWidth = w;
    head->biHeight = h;
    head->biPlanes = 1;
    head->biBitCount = (WORD)bits;
    DWORD *table = (DWORD *)(dib + sizeof *head);
    int colours = bits <= 8 ? 1 << bits : 0, used = 0;
    int stride = (w * bits + 31) / 32 * 4;
    BYTE *rows = dib + sizeof *head + colours * 4;
    if (bits == 1) {
        table[1] = 0xFFFFFF;
        used = 2;
    }
    for (int y = 0; y < h; y++) {
        BYTE *row = rows + (h - 1 - y) * stride;
        for (int x = 0; x < w; x++) {
            DWORD c = pixel(x, y);
            if (bits <= 8) {
                int at = 0;
                while (at < used && table[at] != c) at++;
                if (at == used) table[used++] = c;
                if (bits == 1) row[x / 8] |= at << (7 - x % 8);
                else if (bits == 4) row[x / 2] |= at << (x % 2 ? 0 : 4);
                else row[x] = (BYTE)at;
            } else {
                memcpy(row + x * bits / 8, &c, 3);
                if (bits == 32) row[x * 4 + 3] = (BYTE)(x % 2 ? 0x80 : 0xFF);
            }
        }
    }
    return (int)(rows - dib) + stride * h;
}

static void put(HANDLE update, int id, int w, int h, int bits, pixel_fn pixel) {
    int size = make_dib(w, h, bits, pixel);
    UpdateResourceW(update, RT_BITMAP, MAKEINTRESOURCEW(id), 0x409, dib, size);
    BITMAPFILEHEADER file = {0x4D42, sizeof file + size, 0, 0, (DWORD)(sizeof file + sizeof(BITMAPINFOHEADER) + (bits <= 8 ? 4 << bits : 0))};
    WCHAR path[64];
    wsprintfW(path, L"npp%d.bmp", id);
    FILE *out = _wfopen(path, L"wb");
    fwrite(&file, 1, sizeof file, out);
    fwrite(dib, 1, size, out);
    fclose(out);
}

/* The pictures as resources of a copy of this program: 100 + bits and
 * 200 + bits of the two pictures, 5 x 5 of them 300 + bits, ramps of 16 x
 * 16 400 + bits and of 4 x 4 500 + bits. */
static void resources(void) {
    WCHAR self[MAX_PATH];
    GetModuleFileNameW(0, self, MAX_PATH);
    CopyFileW(self, L"npp2554r.dll", FALSE);
    HANDLE update = BeginUpdateResourceW(L"npp2554r.dll", FALSE);
    static const int depths[] = {4, 8, 24, 32};
    for (int i = 0; i < 4; i++) {
        int bits = depths[i];
        which = 0;
        put(update, 100 + bits, 4, 4, bits, of_picture);
        put(update, 300 + bits, 5, 5, bits, of_picture);
        which = 1;
        put(update, 200 + bits, 4, 4, bits, of_picture);
        if (bits > 4) {
            put(update, 500 + bits, 4, 4, bits, of_ramp);
            put(update, 400 + bits, 16, 16, bits, of_ramp);
        }
    }
    put(update, 101, 4, 4, 1, of_bits);
    EndUpdateResourceW(update, FALSE);
    res = LoadLibraryExW(L"npp2554r.dll", 0, LOAD_LIBRARY_AS_DATAFILE);
    printf("resources %d\n", res != 0);
}

static void show_bitmap(HBITMAP bitmap) {
    BITMAP b;
    if (!bitmap || !GetObjectW(bitmap, sizeof b, &b)) {
        printf(" none, error %lu\n", GetLastError());
        return;
    }
    DIBSECTION section;
    printf(" %ldx%ldx%d%s", b.bmWidth, b.bmHeight, b.bmBitsPixel, GetObjectW(bitmap, sizeof section, &section) == sizeof section ? " section" : "");
    BITMAPINFO info;
    memset(&info, 0, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = b.bmWidth;
    info.bmiHeader.biHeight = -b.bmHeight;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    static DWORD pixels[64 * 64];
    HDC dc = GetDC(0);
    GetDIBits(dc, bitmap, 0, b.bmHeight, pixels, &info, DIB_RGB_COLORS);
    ReleaseDC(0, dc);
    for (int y = 0; y < b.bmHeight; y++) {
        printf(" |");
        for (int x = 0; x < b.bmWidth; x++) printf(" %06lX", pixels[y * b.bmWidth + x] & 0xFFFFFF);
    }
    printf("\n");
}

static void load(void) {
    static const int ids[] = {101, 104, 108, 124, 132, 204, 208, 224, 232, 508, 524, 532};
    static const int sizes[][2] = {{0, 0}, {5, 5}, {8, 8}, {3, 2}, {5, 0}, {0, 5}};
    static const UINT flags[] = {0, LR_LOADMAP3DCOLORS, LR_LOADTRANSPARENT, LR_LOADMAP3DCOLORS | LR_LOADTRANSPARENT, LR_CREATEDIBSECTION, LR_DEFAULTSIZE};
    printf("colours face %06lX shadow %06lX light %06lX window %06lX\n", GetSysColor(COLOR_3DFACE), GetSysColor(COLOR_3DSHADOW), GetSysColor(COLOR_3DLIGHT), GetSysColor(COLOR_WINDOW));
    for (int i = 0; i < 12; i++)
        for (int s = 0; s < 6; s++)
            for (int f = 0; f < 6; f++) {
                if (s > 1 && f > 0) continue;
                HBITMAP b = (HBITMAP)LoadImageW(res, MAKEINTRESOURCEW(ids[i]), IMAGE_BITMAP, sizes[s][0], sizes[s][1], flags[f]);
                printf("load %d %dx%d %04X:", ids[i], sizes[s][0], sizes[s][1], flags[f]);
                show_bitmap(b);
                DeleteObject(b);
            }
    static const int large[] = {408, 424, 432};
    for (int i = 0; i < 3; i++) {
        printf("load %d 20x20 0000:", large[i]);
        show_bitmap((HBITMAP)LoadImageW(res, MAKEINTRESOURCEW(large[i]), IMAGE_BITMAP, 20, 20, 0));
        printf("load %d 12x12 0000:", large[i]);
        show_bitmap((HBITMAP)LoadImageW(res, MAKEINTRESOURCEW(large[i]), IMAGE_BITMAP, 12, 12, 0));
    }
    static const int files[] = {108, 124, 208, 224, 508, 524};
    for (int i = 0; i < 6; i++)
        for (int f = 0; f < 4; f++) {
            WCHAR path[64];
            wsprintfW(path, L"npp%d.bmp", files[i]);
            printf("file %d 5x5 %04X:", files[i], flags[f]);
            show_bitmap((HBITMAP)LoadImageW(0, path, IMAGE_BITMAP, 5, 5, flags[f] | LR_LOADFROMFILE));
        }
    SetLastError(0);
    printf("load -1 5x5 1020:");
    show_bitmap((HBITMAP)LoadImageW(res, MAKEINTRESOURCEW(-1), IMAGE_BITMAP, 5, 5, LR_LOADMAP3DCOLORS | LR_LOADTRANSPARENT));
    SetLastError(0);
    printf("load 999 5x5 0000:");
    show_bitmap((HBITMAP)LoadImageW(res, MAKEINTRESOURCEW(999), IMAGE_BITMAP, 5, 5, 0));
}

static HWND toolbar(void) {
    HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER, 10, 150, 400, 40, top, (HMENU)102, 0, 0);
    SendMessageW(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELPARAM(5, 5));
    return tb;
}

static int add(HWND tb, const char *what, int count, HINSTANCE instance, UINT_PTR id) {
    TBADDBITMAP info = {instance, id};
    int first = (int)SendMessageW(tb, TB_ADDBITMAP, count, (LPARAM)&info);
    HIMAGELIST list = (HIMAGELIST)SendMessageW(tb, TB_GETIMAGELIST, 0, 0);
    int cx = 0, cy = 0;
    if (list) ImageList_GetIconSize(list, &cx, &cy);
    printf("  add %s, count %d: %d; list %d, %d images of %dx%d\n", what, count, first, list != 0, list ? ImageList_GetImageCount(list) : 0, cx, cy);
    return first;
}

/* Each image of the toolbar's list drawn over 0x010203. */
static void draw(HWND tb) {
    HIMAGELIST list = (HIMAGELIST)SendMessageW(tb, TB_GETIMAGELIST, 0, 0);
    int count = list ? ImageList_GetImageCount(list) : 0;
    BITMAPINFO info;
    memset(&info, 0, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = 5;
    info.bmiHeader.biHeight = -5;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    DWORD *pixels;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, (void **)&pixels, 0, 0);
    SelectObject(dc, bitmap);
    for (int i = 0; i < count && i < 8; i++) {
        for (int p = 0; p < 25; p++) pixels[p] = 0x010203;
        ImageList_Draw(list, i, dc, 0, 0, ILD_NORMAL);
        GdiFlush();
        printf("  image %d:", i);
        for (int p = 0; p < 25; p++) {
            DWORD c = pixels[p] & 0xFFFFFF;
            if (p % 5 == 0) printf(" |");
            if (c == 0x010203) printf(" ------");
            else printf(" %06lX", c);
        }
        printf("\n");
    }
    DeleteDC(dc);
    DeleteObject(bitmap);
}

/* A display bitmap `w` x `h` of the picture. */
static HBITMAP display(int w, int h) {
    which = 0;
    make_dib(w, h, 24, of_picture);
    HDC dc = GetDC(0);
    HBITMAP bitmap = CreateDIBitmap(dc, (BITMAPINFOHEADER *)dib, CBM_INIT, dib + sizeof(BITMAPINFOHEADER), (BITMAPINFO *)dib, DIB_RGB_COLORS);
    ReleaseDC(0, dc);
    return bitmap;
}

static void adds(void) {
    static const struct { const char *name; int w, h, count; } bitmaps[] = {
        {"5x5", 5, 5, 1}, {"4x4", 4, 4, 1}, {"4x5", 4, 5, 1}, {"5x4", 5, 4, 1}, {"7x7", 7, 7, 1}, {"8x5", 8, 5, 1}, {"8x5", 8, 5, 2},
        {"10x5", 10, 5, 1}, {"10x5", 10, 5, 2}, {"10x5", 10, 5, 3}, {"5x5", 5, 5, 0},
    };
    for (int i = 0; i < 11; i++) {
        HWND tb = toolbar();
        printf("toolbar %s\n", bitmaps[i].name);
        add(tb, bitmaps[i].name, bitmaps[i].count, 0, (UINT_PTR)display(bitmaps[i].w, bitmaps[i].h));
        add(tb, "5x5", 1, 0, (UINT_PTR)display(5, 5));
        draw(tb);
        DestroyWindow(tb);
    }
    HWND tb = toolbar();
    printf("toolbar NULL\n");
    add(tb, "NULL", 1, 0, 0);
    add(tb, "5x5", 1, 0, (UINT_PTR)display(5, 5));
    add(tb, "NULL", 1, 0, 0);
    add(tb, "NULL", 3, 0, 0);
    add(tb, "0x1234", 1, 0, 0x1234);
    add(tb, "resource 999", 1, res, 999);
    add(tb, "5x5", 1, 0, (UINT_PTR)display(5, 5));
    draw(tb);
    DestroyWindow(tb);
    static const int ids[] = {304, 308, 324, 332};
    for (int i = 0; i < 4; i++) {
#ifndef NPP_V6
        /* (Version 5 faults on a resource of 24 or 32 bits.) */
        if (i >= 2) continue;
#endif
        tb = toolbar();
        printf("toolbar resource %d\n", ids[i]);
        add(tb, "resource", 1, res, ids[i]);
        draw(tb);
        DestroyWindow(tb);
        tb = toolbar();
        printf("toolbar LoadImage %d 1020\n", ids[i] - 200);
        add(tb, "loaded", 1, 0, (UINT_PTR)LoadImageW(res, MAKEINTRESOURCEW(ids[i] - 200), IMAGE_BITMAP, 5, 5, LR_LOADMAP3DCOLORS | LR_LOADTRANSPARENT));
        draw(tb);
        DestroyWindow(tb);
    }
}

/* The same bitmap added again, with the same count and another, and the
 * same resource. */
static void again(void) {
    HWND tb = toolbar();
    UINT_PTR one = (UINT_PTR)display(5, 5), two = (UINT_PTR)display(5, 5);
    printf("toolbar again\n");
    add(tb, "A", 1, 0, one);
    add(tb, "B", 1, 0, two);
    add(tb, "A", 1, 0, one);
    add(tb, "B", 1, 0, two);
    add(tb, "A", 2, 0, one);
    add(tb, "A", 2, 0, one);
    add(tb, "B", 0, 0, two);
    add(tb, "resource 308", 1, res, 308);
    add(tb, "resource 308", 1, res, 308);
    add(tb, "C", 1, 0, (UINT_PTR)display(5, 5));
    SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELPARAM(6, 6));
    add(tb, "A after TB_SETBITMAPSIZE 6 x 6", 1, 0, one);
    add(tb, "D", 1, 0, (UINT_PTR)display(6, 6));
    DestroyWindow(tb);
}

/* What the toolbar draws of an image where it is the face's colour, grey
 * and other colours: the list's background, each style of ImageList_Draw,
 * and whole buttons, plain, checked, pressed, disabled. */
static void buttons(void) {
    static const struct { const char *name; DWORD style; } styles[] = {{"plain", 0}, {"flat", TBSTYLE_FLAT}};
    static const struct { const char *name; BYTE state; } states[] = {
        {"enabled", TBSTATE_ENABLED}, {"checked", TBSTATE_ENABLED | TBSTATE_CHECKED}, {"pressed", TBSTATE_ENABLED | TBSTATE_PRESSED}, {"disabled", 0}, {"disabled checked", TBSTATE_CHECKED},
    };
    for (int s = 0; s < 2; s++)
        for (int b = 0; b < 2; b++) {
            HWND tb = toolbar();
            SetWindowLongW(tb, GWL_STYLE, GetWindowLongW(tb, GWL_STYLE) | styles[s].style);
            SendMessageW(tb, TB_SETSTYLE, 0, GetWindowLongW(tb, GWL_STYLE));
            HBITMAP bitmap = b ? (HBITMAP)LoadImageW(res, MAKEINTRESOURCEW(108), IMAGE_BITMAP, 5, 5, LR_LOADMAP3DCOLORS | LR_LOADTRANSPARENT) : display(4, 4);
            printf("buttons %s %s\n", styles[s].name, b ? "loaded 108 1020" : "4x4");
            add(tb, "one", 1, 0, (UINT_PTR)bitmap);
            HIMAGELIST list = (HIMAGELIST)SendMessageW(tb, TB_GETIMAGELIST, 0, 0);
            IMAGEINFO info;
            memset(&info, 0, sizeof info);
            ImageList_GetImageInfo(list, 0, &info);
            printf("  background %08lX, mask %d\n", ImageList_GetBkColor(list), info.hbmMask != 0);
            BITMAPINFO head;
            memset(&head, 0, sizeof head);
            head.bmiHeader.biSize = sizeof head.bmiHeader;
            head.bmiHeader.biWidth = 200;
            head.bmiHeader.biHeight = -40;
            head.bmiHeader.biPlanes = 1;
            head.bmiHeader.biBitCount = 32;
            DWORD *pixels;
            HDC dc = CreateCompatibleDC(0);
            HBITMAP canvas = CreateDIBSection(dc, &head, DIB_RGB_COLORS, (void **)&pixels, 0, 0);
            SelectObject(dc, canvas);
            static const UINT draws[] = {ILD_TRANSPARENT, ILD_MASK};
            for (int d = 0; d < 2; d++) {
                for (int p = 0; p < 200 * 40; p++) pixels[p] = 0x010203;
                ImageList_Draw(list, 0, dc, 0, 0, draws[d]);
                GdiFlush();
                printf("  style %02X:", draws[d]);
                for (int y = 0; y < 5; y++) {
                    printf(" |");
                    for (int x = 0; x < 5; x++) printf(" %06lX", pixels[y * 200 + x] & 0xFFFFFF);
                }
                printf("\n");
            }
            TBBUTTON one[5];
            memset(one, 0, sizeof one);
            for (int i = 0; i < 5; i++) {
                one[i].idCommand = 10 + i;
                one[i].fsState = states[i].state;
            }
            SendMessageW(tb, TB_ADDBUTTONSW, 5, (LPARAM)one);
            for (int p = 0; p < 200 * 40; p++) pixels[p] = 0x010203;
            SendMessageW(tb, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
            GdiFlush();
            for (int i = 0; i < 5; i++) {
                RECT r;
                SendMessageW(tb, TB_GETITEMRECT, i, (LPARAM)&r);
                printf("  button %s %ld,%ld..%ld,%ld:", states[i].name, r.left, r.top, r.right, r.bottom);
                for (int y = r.top; y < r.bottom && y < 40; y++) {
                    printf(" |");
                    for (int x = r.left; x < r.right && x < 200; x++) printf(" %06lX", pixels[y * 200 + x] & 0xFFFFFF);
                }
                printf("\n");
            }
            DeleteDC(dc);
            DeleteObject(canvas);
            DestroyWindow(tb);
        }
}

#define WIDE 150
static DWORD *shot;

static void render(HWND button, int w, int h) {
    BITMAPINFO info;
    memset(&info, 0, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    static DWORD kept[WIDE * 200];
    DWORD *pixels;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, (void **)&pixels, 0, 0);
    HGDIOBJ old = SelectObject(dc, bitmap);
    for (int i = 0; i < w * h; i++) pixels[i] = 0xFFFFFF;
    SendMessageW(button, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
    GdiFlush();
    memcpy(kept, pixels, (size_t)w * h * 4);
    shot = kept;
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
}

static BOOL dark(DWORD c) { return ((c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF)) < 0x180; }

static void line(const char *kind, DWORD style, const char *how, int text, int h, HFONT font) {
    static const WCHAR *const texts[] = {
        L"", L"Hag one", L"Hag first\nHag second", L"Hag one Hag two Hag three Hag four", L"Hag first\nHag one Hag two Hag three",
        L"HagHagHagHagHagHagHagHag two", L"H&ag one\r\nHag two", L"Hag one Hag two Hag three Hag four Hag five Hag six Hag seven",
    };
    HWND button = CreateWindowExW(0, L"BUTTON", texts[text], WS_CHILD | WS_VISIBLE | style, 10, 10, WIDE, h, top, (HMENU)103, 0, 0);
    SendMessageW(button, WM_SETFONT, (WPARAM)font, 0);
    SetFocus(top);
    render(button, WIDE, h);
    printf("%s %s text %d %dx%d:", kind, how, text, WIDE, h);
    BOOL push = (style & 0xF) == 0;
    int from = push ? 6 : 15, to = push ? WIDE - 6 : WIDE;
    int skip = push ? 5 : 0;
    if (!push) {
        int up = -1, down = 0;
        DWORD ground = shot[WIDE * h - 1];
        for (int y = 0; y < h; y++)
            for (int x = 0; x < 13; x++)
                if (shot[y * WIDE + x] != ground) {
                    if (up < 0) up = y;
                    down = y + 1;
                }
        printf(" box %d..%d", up, down);
    }
    int start = -1, left = 0, right = 0;
    for (int y = skip; y <= h - skip; y++) {
        BOOL ink = FALSE;
        for (int x = from; y < h - skip && x < to; x++)
            if (dark(shot[y * WIDE + x])) {
                if (start < 0) {
                    start = y;
                    left = x;
                    right = x + 1;
                }
                if (x < left) left = x;
                if (x >= right) right = x + 1;
                ink = TRUE;
            }
        if (!ink && start >= 0) {
            printf(" ink %d..%d x %d..%d", start, y, left, right);
            start = -1;
        }
    }
    static DWORD before[WIDE * 200];
    memcpy(before, shot, (size_t)WIDE * h * 4);
    SendMessageW(top, WM_UPDATEUISTATE, MAKEWPARAM(UIS_CLEAR, UISF_HIDEFOCUS), 0);
    SetFocus(button);
    render(button, WIDE, h);
    int l = WIDE, t = h, r = 0, b = 0;
    for (int y = 0; y < h; y++)
        for (int x = push ? 0 : 13; x < WIDE; x++)
            if (shot[y * WIDE + x] != before[y * WIDE + x]) {
                if (x < l) l = x;
                if (x >= r) r = x + 1;
                if (y < t) t = y;
                b = y + 1;
            }
    printf(" focus %d,%d..%d,%d\n", l, t, r, b);
    DestroyWindow(button);
}

static void lines(HFONT font) {
    static const struct { const char *name; DWORD style; } kinds[] = {{"check", BS_AUTOCHECKBOX}, {"radio", BS_AUTORADIOBUTTON}, {"push", BS_PUSHBUTTON}};
    static const struct { const char *name; DWORD style; } places[] = {
        {"-", 0}, {"top", BS_TOP}, {"vcenter", BS_VCENTER}, {"bottom", BS_BOTTOM}, {"left", BS_LEFT}, {"center", BS_CENTER}, {"right", BS_RIGHT}, {"center-top", BS_CENTER | BS_TOP},
    };
    static const int heights[] = {60, 61, 30};
    TEXTMETRICW metrics;
    HDC dc = GetDC(top);
    HGDIOBJ old = SelectObject(dc, font);
    GetTextMetricsW(dc, &metrics);
    SIZE size;
    GetTextExtentPoint32W(dc, L"Hag one", 7, &size);
    printf("font line %ld ascent %ld, \"Hag one\" %ld wide\n", metrics.tmHeight, metrics.tmAscent, size.cx);
    SelectObject(dc, old);
    ReleaseDC(top, dc);
    for (int k = 0; k < 3; k++)
        for (int m = 0; m < 2; m++)
            for (int p = 0; p < 8; p++)
                for (int text = 0; text < 8; text++)
                    for (int h = 0; h < 3; h++) {
                        if (p > 3 && (h > 0 || (text != 1 && text != 2 && text != 4))) continue;
                        if (k == 2 && h > 0) continue;
                        char how[64];
                        sprintf(how, "%s %s", m ? "multi" : "single", places[p].name);
                        line(kinds[k].name, kinds[k].style | places[p].style | (m ? BS_MULTILINE : 0), how, text, heights[h], font);
                    }
}

/* How wide a BS_MULTILINE box must be for "Hag one Hag two" to stay on
 * one line, and where the box is with BS_TOP and BS_BOTTOM, by font. */
static void rooms(void) {
    static const struct { const WCHAR *face; int height; } fonts[] = {{L"DejaVu Sans", -16}, {L"DejaVu Sans", -24}, {L"Tahoma", -11}, {L"Segoe UI", -12}, {L"Segoe UI", -15}, {L"MS Shell Dlg", -13}, {L"Tahoma", -32}};
    for (int f = 0; f < 7; f++) {
        HFONT font = CreateFontW(fonts[f].height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, NONANTIALIASED_QUALITY, 0, fonts[f].face);
        HDC dc = GetDC(top);
        HGDIOBJ old = SelectObject(dc, font);
        RECT whole = {0}, zero = {0};
        DrawTextW(dc, L"Hag one Hag two", -1, &whole, DT_CALCRECT | DT_SINGLELINE);
        DrawTextW(dc, L"0", -1, &zero, DT_CALCRECT | DT_SINGLELINE);
        SelectObject(dc, old);
        ReleaseDC(top, dc);
        int found[2] = {0, 0};
        for (int kind = 0; kind < 2; kind++)
            for (int w = whole.right; w < whole.right + 60 && !found[kind]; w++) {
                HWND button = CreateWindowExW(0, L"BUTTON", L"Hag one Hag two", WS_CHILD | WS_VISIBLE | BS_MULTILINE | BS_TOP | (kind ? BS_PUSHBUTTON : BS_AUTOCHECKBOX), 10, 10, w, 190, top, (HMENU)103, 0, 0);
                SendMessageW(button, WM_SETFONT, (WPARAM)font, 0);
                BITMAPINFO info;
                memset(&info, 0, sizeof info);
                info.bmiHeader.biSize = sizeof info.bmiHeader;
                info.bmiHeader.biWidth = w;
                info.bmiHeader.biHeight = -190;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                DWORD *pixels;
                HDC mem = CreateCompatibleDC(0);
                HBITMAP bitmap = CreateDIBSection(mem, &info, DIB_RGB_COLORS, (void **)&pixels, 0, 0);
                SelectObject(mem, bitmap);
                for (int p = 0; p < w * 190; p++) pixels[p] = 0xFFFFFF;
                SendMessageW(button, WM_PRINTCLIENT, (WPARAM)mem, PRF_CLIENT | PRF_ERASEBKGND);
                GdiFlush();
                BOOL second = FALSE;
                for (int y = whole.bottom + 8; y < 184; y++)
                    for (int x = 20; x < w - 5; x++)
                        if ((pixels[y * w + x] & 0xFF) < 0x60) second = TRUE;
                if (!second) found[kind] = w;
                DeleteDC(mem);
                DeleteObject(bitmap);
                DestroyWindow(button);
            }
        printf("room %ls %d: line %ld, text %ld, zero %ld, one line from %d (check) %d (push)\n", fonts[f].face, fonts[f].height, whole.bottom, whole.right, zero.right, found[0], found[1]);
        char how[64];
        static const struct { const char *name; DWORD style; } places[] = {{"top", BS_TOP}, {"vcenter", BS_VCENTER}, {"bottom", BS_BOTTOM}};
        for (int p = 0; p < 3; p++) {
            sprintf(how, "%s %ls %d", places[p].name, fonts[f].face, fonts[f].height);
            line("check", BS_AUTOCHECKBOX | BS_MULTILINE | places[p].style, how, 2, 101, font);
            line("radio", BS_AUTORADIOBUTTON | BS_MULTILINE | places[p].style, how, 2, 101, font);
        }
        DeleteObject(font);
    }
}

int wmain(int argc, WCHAR **argv) {
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    int added = argc > 1 ? AddFontResourceExW(argv[1], FR_PRIVATE, 0) : 0;
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES | ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Npp2554";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Npp2554", L"Npp2554", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 800, 340, 0, 0, 0, 0);
    /* (No antialiasing: ink is dark or not there.) */
    HFONT font = CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, NONANTIALIASED_QUALITY, 0, L"DejaVu Sans");
    printf("npp2554: comctl32 %s, fonts added %d\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", added);
    resources();
    load();
    fflush(stdout);
    adds();
    fflush(stdout);
    again();
    buttons();
    fflush(stdout);
    lines(font);
    fflush(stdout);
    rooms();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
