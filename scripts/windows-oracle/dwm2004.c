/* What the DWM answers for #2004 (SumatraPDF's tabs in the title bar): a
 * window whose WM_NCCALCSIZE gives it the caption's area as client area
 * and extends the DWM frame over it, as SumatraPDF does.
 *
 *   cl /nologo /W3 dwm2004.c user32.lib gdi32.lib dwmapi.lib
 *   dwm2004.exe [out.bmp] > dwm2004.txt
 *
 * No manifest. For each kind of window: its rectangles, what
 * DwmGetWindowAttribute(DWMWA_CAPTION_BUTTON_BOUNDS) answers, what
 * DwmDefWindowProc answers to WM_NCHITTEST along the top of the window
 * (runs of the same answer), what DefWindowProc's WM_NCHITTEST answers
 * there, and the screen's pixels in the top right corner as characters
 * (one per pixel, by brightness). */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <windowsx.h>
#include <dwmapi.h>
#include <stdio.h>
#include <string.h>

#ifndef SM_CXPADDEDBORDER
#define SM_CXPADDEDBORDER 92
#endif

static HINSTANCE inst;
static int custom_nc;   /* WM_NCCALCSIZE: the client area starts at the window's top */
static int glass_top;   /* DwmExtendFrameIntoClientArea's top margin, from WM_SIZE */
static HRESULT extend_hr = 1;
static int watch;       /* print WM_SYSCOMMAND and WM_CLOSE (and refuse them) */

static void spin(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if ((int)(end - GetTickCount()) <= 0)
            break;
        Sleep(5);
    }
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_SYSCOMMAND:
        if (watch)
            printf("    (WM_SYSCOMMAND %04llx)\n", (unsigned long long)(wp & 0xFFF0));
        if (watch && (wp & 0xFFF0) != SC_CLOSE)
            return 0;
        break;
    case WM_CLOSE:
        if (watch) {
            printf("    (WM_CLOSE)\n");
            return 0;
        }
        break;
    case WM_NCCALCSIZE:
        if (custom_nc) {
            RECT *r = wp ? &((NCCALCSIZE_PARAMS *)lp)->rgrc[0] : (RECT *)lp;
            LONG top = r->top;
            DefWindowProcW(hwnd, msg, wp, lp);
            r->top = top;
            return 0;
        }
        break;
    case WM_SIZE:
        if (glass_top) {
            MARGINS m = {0, 0, glass_top, 0};
            if (glass_top < 0)
                m.cxLeftWidth = m.cxRightWidth = m.cyBottomHeight = -1;
            extend_hr = DwmExtendFrameIntoClientArea(hwnd, &m);
        }
        break;
    case WM_ERASEBKGND:
        return 1;
    case WM_PAINT: {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(hwnd, &ps);
        RECT rc;
        GetClientRect(hwnd, &rc);
        FillRect(dc, &rc, (HBRUSH)GetStockObject(WHITE_BRUSH));
        if (glass_top) {
            rc.bottom = glass_top < 0 ? 38 : glass_top;
            FillRect(dc, &rc, (HBRUSH)GetStockObject(BLACK_BRUSH));
        }
        EndPaint(hwnd, &ps);
        return 0;
    }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void hit_rows(HWND hwnd, const char *what, int dwm) {
    RECT wr;
    GetWindowRect(hwnd, &wr);
    int w = wr.right - wr.left;
    printf("  %s hit test, x from %d to %d of the window:\n", what, w - 170, w - 1);
    char last[1024] = "";
    int from = -1;
    for (int y = 0; y < 48; y++) {
        char line[1024] = "";
        int prev_ret = -999, prev_lr = -999, start = 0;
        for (int x = w - 170; x <= w; x++) {
            int ret = 0, lr = -998;
            if (x < w) {
                LPARAM at = MAKELPARAM(wr.left + x, wr.top + y);
                if (dwm) {
                    LRESULT r = 0;
                    ret = DwmDefWindowProc(hwnd, WM_NCHITTEST, 0, at, &r);
                    lr = (int)r;
                } else {
                    lr = (int)SendMessageW(hwnd, WM_NCHITTEST, 0, at);
                }
            }
            if (x == w - 170) {
                prev_ret = ret; prev_lr = lr; start = x;
            } else if (ret != prev_ret || lr != prev_lr || x == w) {
                char part[64];
                if (dwm)
                    snprintf(part, sizeof part, " %d-%d:%d/%d", start, x - 1, prev_ret, prev_lr);
                else
                    snprintf(part, sizeof part, " %d-%d:%d", start, x - 1, prev_lr);
                strcat(line, part);
                prev_ret = ret; prev_lr = lr; start = x;
            }
        }
        if (strcmp(line, last) != 0) {
            if (from >= 0)
                printf("    y %d-%d:%s\n", from, y - 1, last);
            strcpy(last, line);
            from = y;
        }
    }
    printf("    y %d-47:%s\n", from, last);
}

static void pixels(HWND hwnd, const char *bmp) {
    RECT wr;
    GetWindowRect(hwnd, &wr);
    int w = wr.right - wr.left;
    HDC screen = GetDC(0);
    /* One copy of the screen (GetPixel of the screen waits for the DWM
     * each time), bottom-up rows of 24 bits. */
    int h = 60, stride = (w * 3 + 3) & ~3;
    HDC mem = CreateCompatibleDC(screen);
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 24;
    void *bits;
    HBITMAP dib = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &bits, 0, 0);
    HGDIOBJ old = SelectObject(mem, dib);
    BitBlt(mem, 0, 0, w, h, screen, wr.left, wr.top, SRCCOPY);
    GdiFlush();
#define AT(x, y) ((unsigned char *)bits + (h - 1 - (y)) * stride + (x) * 3)
    printf("  screen, x from %d to %d of the window, rows 0-47 (# dark, + mid, . light, space white):\n", w - 170, w - 1);
    for (int y = 0; y < 48; y++) {
        char line[200];
        int n = 0;
        for (int x = w - 170; x < w; x++) {
            unsigned char *p = AT(x, y);
            int l = (p[2] * 3 + p[1] * 6 + p[0]) / 10;
            line[n++] = l < 64 ? '#' : l < 160 ? '+' : l < 250 ? '.' : ' ';
        }
        line[n] = 0;
        printf("    %2d |%s|\n", y, line);
    }
    printf("  colours at the right, row 20:");
    for (int x = w - 170; x < w; x += 10) {
        unsigned char *p = AT(x, 20);
        printf(" %d=%02x%02x%02x", x, p[2], p[1], p[0]);
    }
    printf("\n");
    if (bmp) {
        FILE *f = fopen(bmp, "wb");
        if (f) {
            BITMAPFILEHEADER fh = {0x4D42, (DWORD)(sizeof fh + sizeof bi.bmiHeader + stride * h), 0, 0, (DWORD)(sizeof fh + sizeof bi.bmiHeader)};
            fwrite(&fh, sizeof fh, 1, f);
            fwrite(&bi.bmiHeader, sizeof bi.bmiHeader, 1, f);
            fwrite(bits, stride * h, 1, f);
            fclose(f);
        }
    }
    SelectObject(mem, old);
    DeleteObject(dib);
    DeleteDC(mem);
    ReleaseDC(0, screen);
}

static void one(const char *name, DWORD style, DWORD ex, int nc, int glass, int width, int show, const char *bmp) {
    custom_nc = nc;
    glass_top = glass;
    extend_hr = 1;
    HWND hwnd = CreateWindowExW(ex, L"Dwm2004", L"dwm2004", style, 300, 200, width, 652, 0, 0, inst, 0);
    if (show) {
        ShowWindow(hwnd, show);
        SetForegroundWindow(hwnd);
    }
    SetWindowPos(hwnd, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
    spin(1200);
    RECT wr, cr;
    GetWindowRect(hwnd, &wr);
    GetClientRect(hwnd, &cr);
    printf("%s: style %08lx ex %08lx custom nc %d glass top %d shown %d extend hr %08lx\n", name, GetWindowLongW(hwnd, GWL_STYLE), GetWindowLongW(hwnd, GWL_EXSTYLE), nc, glass, show, (unsigned long)extend_hr);
    printf("  window %ld,%ld-%ld,%ld (%ldx%ld) client %ldx%ld zoomed %d\n", wr.left, wr.top, wr.right, wr.bottom, wr.right - wr.left, wr.bottom - wr.top, cr.right, cr.bottom, IsZoomed(hwnd));
    RECT b;
    memset(&b, 0x5a, sizeof b);
    HRESULT hr = DwmGetWindowAttribute(hwnd, DWMWA_CAPTION_BUTTON_BOUNDS, &b, sizeof b);
    printf("  DWMWA_CAPTION_BUTTON_BOUNDS hr %08lx rect %ld,%ld-%ld,%ld\n", (unsigned long)hr, b.left, b.top, b.right, b.bottom);
    memset(&b, 0x5a, sizeof b);
    hr = DwmGetWindowAttribute(hwnd, DWMWA_CAPTION_BUTTON_BOUNDS, &b, sizeof b - 1);
    printf("  DWMWA_CAPTION_BUTTON_BOUNDS size 15 hr %08lx\n", (unsigned long)hr);
    memset(&b, 0x5a, sizeof b);
    hr = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &b, sizeof b);
    printf("  DWMWA_EXTENDED_FRAME_BOUNDS hr %08lx rect %ld,%ld-%ld,%ld (window-relative %ld,%ld-%ld,%ld)\n", (unsigned long)hr, b.left, b.top, b.right, b.bottom, b.left - wr.left, b.top - wr.top, b.right - wr.left, b.bottom - wr.top);
    if (show) {
        hit_rows(hwnd, "DwmDefWindowProc", 1);
        hit_rows(hwnd, "WM_NCHITTEST", 0);
        LRESULT r = 0x77;
        BOOL ret = DwmDefWindowProc(hwnd, WM_NCMOUSEMOVE, HTCLOSE, MAKELPARAM(wr.right - 20, wr.top + 15), &r);
        printf("  DwmDefWindowProc WM_NCMOUSEMOVE HTCLOSE ret %d lr %lld\n", ret, (long long)r);
        r = 0x77;
        ret = DwmDefWindowProc(hwnd, WM_PAINT, 0, 0, &r);
        printf("  DwmDefWindowProc WM_PAINT ret %d lr %lld\n", ret, (long long)r);
        pixels(hwnd, bmp);
        /* The close button pressed and let go, as DwmDefWindowProc is
         * given it (the probe holds no mouse button). */
        LPARAM close = MAKELPARAM(wr.right - 20, wr.top + 15);
        watch = 1;
        r = 0x77;
        ret = DwmDefWindowProc(hwnd, WM_NCLBUTTONDOWN, HTCLOSE, close, &r);
        printf("  DwmDefWindowProc WM_NCLBUTTONDOWN HTCLOSE ret %d lr %lld\n", ret, (long long)r);
        spin(100);
        r = 0x77;
        ret = DwmDefWindowProc(hwnd, WM_NCLBUTTONUP, HTCLOSE, close, &r);
        printf("  DwmDefWindowProc WM_NCLBUTTONUP HTCLOSE ret %d lr %lld\n", ret, (long long)r);
        spin(300);
        watch = 0;
    }
    DestroyWindow(hwnd);
    spin(200);
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(180000);
    printf("watchdog: still running after 180 s, ending\n");
    ExitProcess(3);
}

int main(int argc, char **argv) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    inst = GetModuleHandleW(0);
    SetProcessDPIAware();
    BOOL on = 0;
    HRESULT hr = DwmIsCompositionEnabled(&on);
    printf("DwmIsCompositionEnabled hr %08lx enabled %d\n", (unsigned long)hr, on);
    printf("metrics: SM_CXSIZE %d SM_CYSIZE %d SM_CYCAPTION %d SM_CXFRAME %d SM_CYFRAME %d SM_CXPADDEDBORDER %d SM_CXSMSIZE %d\n",
           GetSystemMetrics(SM_CXSIZE), GetSystemMetrics(SM_CYSIZE), GetSystemMetrics(SM_CYCAPTION), GetSystemMetrics(SM_CXFRAME),
           GetSystemMetrics(SM_CYFRAME), GetSystemMetrics(SM_CXPADDEDBORDER), GetSystemMetrics(SM_CXSMSIZE));
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = inst;
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    wc.lpszClassName = L"Dwm2004";
    RegisterClassW(&wc);
    const char *bmp = argc > 1 ? argv[1] : 0;
    char name[MAX_PATH];
    DWORD ov = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
    one("hidden custom", ov, 0, 1, 38, 503, 0, 0);
    one("plain", ov, 0, 0, 0, 503, SW_SHOWNORMAL, 0);
    snprintf(name, sizeof name, "%s-custom.bmp", bmp ? bmp : "x");
    one("custom glass 38", ov, WS_EX_APPWINDOW, 1, 38, 503, SW_SHOWNORMAL, bmp ? name : 0);
    one("custom no glass", ov, WS_EX_APPWINDOW, 1, 0, 503, SW_SHOWNORMAL, 0);
    snprintf(name, sizeof name, "%s-glass16.bmp", bmp ? bmp : "x");
    one("custom glass 16", ov, 0, 1, 16, 503, SW_SHOWNORMAL, bmp ? name : 0);
    one("custom glass 38 wide", ov, 0, 1, 38, 800, SW_SHOWNORMAL, 0);
    one("custom glass 38 close only", WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, 0, 1, 38, 503, SW_SHOWNORMAL, 0);
    one("custom glass 38 no sysmenu", WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX, 0, 1, 38, 503, SW_SHOWNORMAL, 0);
    one("custom glass 38 minimize box only", WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX, 0, 1, 38, 503, SW_SHOWNORMAL, 0);
    one("custom glass 38 maximize box only", WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX, 0, 1, 38, 503, SW_SHOWNORMAL, 0);
    one("custom glass 38 tool window", ov, WS_EX_TOOLWINDOW, 1, 38, 503, SW_SHOWNORMAL, 0);
    one("custom glass 38 fixed frame", WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX, 0, 1, 38, 503, SW_SHOWNORMAL, 0);
    one("custom glass sheet", ov, 0, 1, -1, 503, SW_SHOWNORMAL, 0);
    one("popup glass 38", WS_POPUP | WS_SYSMENU | WS_THICKFRAME, 0, 1, 38, 503, SW_SHOWNORMAL, 0);
    snprintf(name, sizeof name, "%s-max.bmp", bmp ? bmp : "x");
    one("custom glass 38 maximized", ov, 0, 1, 38, 503, SW_SHOWMAXIMIZED, bmp ? name : 0);
    one("custom glass 38 maximized close only", WS_CAPTION | WS_SYSMENU | WS_THICKFRAME, 0, 1, 38, 503, SW_SHOWMAXIMIZED, 0);
    return 0;
}
