/* What an SS_BITMAP static draws of a bitmap with alpha (#2994: the icon
 * of PrusaSlicer's message box, a wxStaticBitmap given a 32-bit DIB
 * section). An 8 x 8 bitmap, each column one pixel value, is given with
 * STM_SETIMAGE to a static (SS_BITMAP, with SS_CENTERIMAGE, with
 * SS_REALSIZECONTROL) on a green WM_CTLCOLORSTATIC brush. Printed: the
 * handle STM_GETIMAGE answers (the one given or another), row 4 of the
 * control as painted on the screen and by WM_PRINTCLIENT, the pixel at
 * 12,4 (beside a centred image's place), what STM_SETIMAGE of a second
 * bitmap answers, and row 4 again after the program changed the first
 * bitmap's bits (does the static draw a copy?).
 *
 *   cl /nologo /W3 stat2994.c user32.lib gdi32.lib
 *   stat2994.exe > stat2994.txt
 *
 * With /DV6, comctl32 version 6 (a manifest dependency).
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#ifdef V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HBRUSH green;

static LRESULT CALLBACK parent_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_CTLCOLORSTATIC) {
        return (LRESULT)green;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

/* The columns' pixels, 0xAARRGGBB: transparent, half red premultiplied,
 * opaque blue, a colour with alpha 0, half white not premultiplied, alpha
 * 1, opaque black, a quarter of a mixed colour. */
static const DWORD mixed[8] = {0x00000000, 0x80800000, 0xFF0000FF, 0x00C8C800, 0x80FFFFFF, 0x01646464, 0xFF000000, 0x401E140A};

/* Straight or premultiplied, and how it rounds. */
static const DWORD ramp[8] = {0x80010203, 0x807F7F7F, 0x80FFFFFF, 0x7FC86432, 0xFEFFFFFF, 0x03FF8001, 0xC8643219, 0x00FFFFFF};

static void pump(void) {
    MSG msg;
    for (int i = 0; i < 100 && PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE); i++) {
        DispatchMessageW(&msg);
    }
}

static HBITMAP section(int bpp, const DWORD *columns, DWORD keep, DWORD set, void **bits) {
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
    bi.bmiHeader.biWidth = 8;
    bi.bmiHeader.biHeight = -8;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = (WORD)bpp;
    HBITMAP h = CreateDIBSection(NULL, &bi, DIB_RGB_COLORS, bits, NULL, 0);
    for (int y = 0; y < 8; y++) {
        for (int x = 0; x < 8; x++) {
            DWORD v = (columns[x] & keep) | set;
            if (bpp == 32) {
                ((DWORD *)*bits)[y * 8 + x] = v;
            } else {
                BYTE *p = (BYTE *)*bits + y * 24 + x * 3;
                p[0] = (BYTE)v, p[1] = (BYTE)(v >> 8), p[2] = (BYTE)(v >> 16);
            }
        }
    }
    GdiFlush();
    return h;
}

static void row(HDC dc, const char *label) {
    printf("    %s", label);
    for (int x = 0; x < 16; x++) {
        COLORREF c = GetPixel(dc, x, 4);
        printf(" %02X%02X%02X", GetRValue(c), GetGValue(c), GetBValue(c));
    }
    printf("\n");
}

/* Row 4 of a bitmap's own pixels as GetDIBits reads them, 0xAARRGGBB. */
static void own_bits(HBITMAP bm) {
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
    bi.bmiHeader.biWidth = 8;
    bi.bmiHeader.biHeight = -8;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD px[64] = {0};
    HDC screen = GetDC(NULL);
    GetDIBits(screen, bm, 0, 8, px, &bi, DIB_RGB_COLORS);
    ReleaseDC(NULL, screen);
    printf("    bits  ");
    for (int x = 0; x < 8; x++) printf(" %08lX", px[32 + x]);
    printf("\n");
}

static void screen_row(HWND st, const char *label) {
    InvalidateRect(st, NULL, TRUE);
    UpdateWindow(st);
    pump();
    GdiFlush();
    HDC dc = GetDC(st);
    row(dc, label);
    ReleaseDC(st, dc);
}

static void one(HWND parent, const char *name, DWORD style, HBITMAP bm, void *bits, int bpp) {
    HWND st = CreateWindowExW(0, L"STATIC", L"", WS_CHILD | WS_VISIBLE | SS_BITMAP | style, 8, 8, 16, 16, parent, (HMENU)100, NULL, NULL);
    SendMessageW(st, STM_SETIMAGE, IMAGE_BITMAP, (LPARAM)bm);
    if (!(style & (SS_CENTERIMAGE | SS_REALSIZECONTROL))) {
        /* Resized after the image was given. */
        SetWindowPos(st, NULL, 0, 0, 16, 16, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    HANDLE got = (HANDLE)SendMessageW(st, STM_GETIMAGE, IMAGE_BITMAP, 0);
    BITMAP info = {0};
    GetObjectW(got, sizeof(info), &info);
    printf("  %s: STM_GETIMAGE %s, %ldx%ld %d bits\n", name, got == (HANDLE)bm ? "the one given" : "another", info.bmWidth, info.bmHeight, info.bmBitsPixel);
    own_bits((HBITMAP)got);
    screen_row(st, "screen");
    HDC screen = GetDC(NULL);
    HDC mem = CreateCompatibleDC(screen);
    HBITMAP canvas = CreateCompatibleBitmap(screen, 16, 16);
    HGDIOBJ old = SelectObject(mem, canvas);
    PatBlt(mem, 0, 0, 16, 16, WHITENESS);
    SendMessageW(st, WM_PRINTCLIENT, (WPARAM)mem, PRF_CLIENT);
    row(mem, "print ");
    SelectObject(mem, old);
    DeleteObject(canvas);
    DeleteDC(mem);
    ReleaseDC(NULL, screen);
    if (bits) {
        /* The first pixels made opaque yellow. */
        for (int y = 0; y < 8; y++) {
            memset((BYTE *)bits + y * 8 * (bpp / 8), 0, bpp / 8);
            ((BYTE *)bits)[y * 8 * (bpp / 8) + 1] = 0xFF;
            ((BYTE *)bits)[y * 8 * (bpp / 8) + 2] = 0xFF;
            if (bpp == 32) ((BYTE *)bits)[y * 32 + 3] = 0xFF;
        }
        GdiFlush();
        screen_row(st, "bits changed");
    }
    void *second_bits;
    HBITMAP second = section(32, mixed, 0xFFFFFFFF, 0, &second_bits);
    HANDLE previous = (HANDLE)SendMessageW(st, STM_SETIMAGE, IMAGE_BITMAP, (LPARAM)second);
    printf("    replaced: answers %s%s\n", previous == (HANDLE)bm ? "the one given" : previous == got ? "what STM_GETIMAGE did" : "another",
           GetObjectType(previous) ? "" : " (not an object)");
    HANDLE last = (HANDLE)SendMessageW(st, STM_GETIMAGE, IMAGE_BITMAP, 0);
    DestroyWindow(st);
    printf("    destroyed: the replaced one %s an object, the one shown %s%s\n", GetObjectType(previous) ? "is" : "is not",
           GetObjectType(last) ? "is an object" : "is not an object", last == (HANDLE)second ? " (the one given)" : " (another)");
    DeleteObject(second);
}

int main(void) {
    static const struct { DWORD style; const char *name; } styles[] = {
        {0, "SS_BITMAP"}, {SS_CENTERIMAGE, "SS_CENTERIMAGE"}, {SS_REALSIZECONTROL, "SS_REALSIZECONTROL"}, {SS_REALSIZEIMAGE, "SS_REALSIZEIMAGE"},
    };
    static const struct { int bpp; DWORD keep, set; const char *name; } images[] = {
        {32, 0xFFFFFFFF, 0, "dib32 mixed alpha"},
        {32, 0x00FFFFFF, 0, "dib32 alpha all 0"},
        {32, 0x00FFFFFF, 0xFF000000, "dib32 alpha all 255"},
        {24, 0x00FFFFFF, 0, "dib24"},
    };
    green = CreateSolidBrush(RGB(0, 255, 0));
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.hbrBackground = (HBRUSH)GetStockObject(GRAY_BRUSH);
    wc.lpszClassName = L"stat2994";
    RegisterClassW(&wc);
    HWND parent = CreateWindowExW(WS_EX_TOPMOST, L"stat2994", L"stat2994", WS_POPUP | WS_VISIBLE, 40, 40, 200, 100, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(parent);
    pump();
    for (int s = 0; s < 4; s++) {
        printf("%s\n", styles[s].name);
        for (int i = 0; i < 4; i++) {
            void *bits;
            HBITMAP bm = section(images[i].bpp, mixed, images[i].keep, images[i].set, &bits);
            one(parent, images[i].name, styles[s].style, bm, bits, images[i].bpp);
            DeleteObject(bm);
        }
        /* A device-dependent bitmap with the same 32-bit pixels. */
        DWORD px[64];
        for (int i = 0; i < 64; i++) px[i] = mixed[i % 8];
        HBITMAP ddb = CreateBitmap(8, 8, 1, 32, px);
        one(parent, "ddb32 mixed alpha", styles[s].style, ddb, NULL, 32);
        DeleteObject(ddb);
        void *ramp_bits;
        HBITMAP r = section(32, ramp, 0xFFFFFFFF, 0, &ramp_bits);
        one(parent, "dib32 ramp", styles[s].style, r, ramp_bits, 32);
        DeleteObject(r);
    }
    return 0;
}
