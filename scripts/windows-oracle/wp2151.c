/* What SetWindowPos of a child window invalidates and which of its pixels
 * it keeps (#2151): the child's, its parent's, a sibling's and a
 * grandchild's update regions right after the call, and the child's
 * pixels before anything is painted again.
 *
 * A main window (client 600 x 400, brush 10 20 30, no class style, no
 * WS_CLIPCHILDREN unless a case says "clip") holds a child C (20, 20,
 * 200 x 100 unless a case says otherwise) of a class with no class style,
 * CS_HREDRAW, CS_VREDRAW or both. C paints its whole client area with a
 * pattern: the pixel at x, y is red x, green y, blue 0x80; it erases
 * nothing. A sibling S (class brush 0 C0 0) and a grandchild G (C's
 * child, brush C0 0 C0) where a case has them. Before each case the
 * windows are made, raised as the case says, painted and every message
 * dispatched; then the case's call is made and, with nothing dispatched:
 *
 *   update WINDOW: L T R B; ...   (GetUpdateRgn, client coordinates; none)
 *   pixels C: at X Y: WHAT; ...   (GetPixel of C's DC at its client
 *     corners and middle: "SX SY" for a pattern pixel painted at SX, SY
 *     of C's client area before, "main", "S", "G", or the colour)
 *
 *   cl /nologo /W3 /MT wp2151.c user32.lib gdi32.lib
 *   wp2151.exe > wp2151.txt
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MAIN_RGB RGB(0x10, 0x20, 0x30)
#define SIB_RGB RGB(0x00, 0xC0, 0x00)
#define GRAND_RGB RGB(0xC0, 0x00, 0xC0)

#define C_BRUSH_RGB RGB(0x40, 0x40, 0x40)

static HWND g_main;
static HWND g_c, g_s, g_g;
static HBRUSH g_main_brush;

/* (#2166) What the windows were sent during the call, in order, with the
 * clip of WM_ERASEBKGND's DC in the window's client coordinates:
 *
 *   sent: WINDOW MESSAGE [clip L T R B; ...]; ...
 */
static int g_logging;
static char g_log[8192];
static size_t g_log_len;

static void log_text(const char *text) {
    size_t n = strlen(text);
    if (g_log_len + n + 1 < sizeof g_log) {
        memcpy(g_log + g_log_len, text, n + 1);
        g_log_len += n;
    }
}

static const char *window_name(HWND hwnd) {
    if (hwnd == g_main)
        return "main";
    if (hwnd == g_c)
        return "C";
    if (hwnd == g_s)
        return "S";
    if (hwnd == g_g)
        return "G";
    return "?";
}

static void log_msg(HWND hwnd, UINT msg, WPARAM wparam) {
    if (!g_logging)
        return;
    const char *name;
    switch (msg) {
    case WM_WINDOWPOSCHANGING: name = "WINDOWPOSCHANGING"; break;
    case WM_WINDOWPOSCHANGED: name = "WINDOWPOSCHANGED"; break;
    case WM_NCCALCSIZE: name = "NCCALCSIZE"; break;
    case WM_NCPAINT: name = "NCPAINT"; break;
    case WM_ERASEBKGND: name = "ERASEBKGND"; break;
    case WM_PAINT: name = "PAINT"; break;
    case WM_SIZE: name = "SIZE"; break;
    case WM_MOVE: name = "MOVE"; break;
    default: return;
    }
    char buf[256];
    snprintf(buf, sizeof buf, " %s %s", window_name(hwnd), name);
    log_text(buf);
    if (msg == WM_ERASEBKGND) {
        HRGN rgn = CreateRectRgn(0, 0, 0, 0);
        if (GetRandomRgn((HDC)wparam, rgn, SYSRGN) == 1) {
            POINT p = {0, 0};
            ClientToScreen(hwnd, &p);
            OffsetRgn(rgn, -p.x, -p.y);
            DWORD size = GetRegionData(rgn, 0, NULL);
            RGNDATA *data = (RGNDATA *)HeapAlloc(GetProcessHeap(), 0, size);
            GetRegionData(rgn, size, data);
            RECT *r = (RECT *)data->Buffer;
            log_text(" clip");
            for (DWORD i = 0; i < data->rdh.nCount; i++) {
                snprintf(buf, sizeof buf, " %ld %ld %ld %ld,", r[i].left, r[i].top, r[i].right, r[i].bottom);
                log_text(buf);
            }
            HeapFree(GetProcessHeap(), 0, data);
        } else {
            log_text(" clip none");
        }
        DeleteObject(rgn);
    }
    log_text(";");
}

static LRESULT CALLBACK log_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    log_msg(hwnd, msg, wparam);
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static void start_log(void) {
    g_log_len = 0;
    g_log[0] = 0;
    g_logging = 1;
}

static void pump(void) {
    MSG msg;
    for (int i = 0; i < 5; i++) {
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Sleep(30);
    }
}

static LRESULT CALLBACK pattern_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    log_msg(hwnd, msg, wparam);
    /* (A class with a brush, wphe: erased by DefWindowProc, #2166.) */
    if (msg == WM_ERASEBKGND && !GetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND))
        return 1;
    if (msg == WM_PAINT) {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(hwnd, &ps);
        RECT r;
        GetClientRect(hwnd, &r);
        int w = r.right, h = r.bottom;
        if (w > 0 && h > 0) {
            DWORD *bits = (DWORD *)malloc((size_t)w * h * 4);
            for (int y = 0; y < h; y++)
                for (int x = 0; x < w; x++)
                    bits[y * w + x] = 0x80 | ((DWORD)(y & 255) << 8) | ((DWORD)(x & 255) << 16);
            BITMAPINFO bi = {0};
            bi.bmiHeader.biSize = sizeof bi.bmiHeader;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            SetDIBitsToDevice(dc, 0, 0, w, h, 0, 0, 0, h, bits, &bi, DIB_RGB_COLORS);
            free(bits);
        }
        EndPaint(hwnd, &ps);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static void print_update(const char *name, HWND hwnd) {
    if (!hwnd)
        return;
    HRGN rgn = CreateRectRgn(0, 0, 0, 0);
    int kind = GetUpdateRgn(hwnd, rgn, FALSE);
    printf("  update %s:", name);
    if (kind == NULLREGION || kind == ERROR) {
        printf(" none\n");
        DeleteObject(rgn);
        return;
    }
    DWORD size = GetRegionData(rgn, 0, NULL);
    RGNDATA *data = (RGNDATA *)HeapAlloc(GetProcessHeap(), 0, size);
    GetRegionData(rgn, size, data);
    RECT *r = (RECT *)data->Buffer;
    for (DWORD i = 0; i < data->rdh.nCount; i++)
        printf(" %ld %ld %ld %ld;", r[i].left, r[i].top, r[i].right, r[i].bottom);
    printf("\n");
    HeapFree(GetProcessHeap(), 0, data);
    DeleteObject(rgn);
}

static void print_pixel(HDC dc, int x, int y) {
    COLORREF c = GetPixel(dc, x, y);
    printf(" at %d %d:", x, y);
    if (c == CLR_INVALID)
        printf(" invalid;");
    else if (GetBValue(c) == 0x80)
        printf(" %d %d;", GetRValue(c), GetGValue(c));
    else if (c == MAIN_RGB)
        printf(" main;");
    else if (c == SIB_RGB)
        printf(" S;");
    else if (c == GRAND_RGB)
        printf(" G;");
    else if (c == C_BRUSH_RGB)
        printf(" Cbrush;");
    else
        printf(" %02x%02x%02x;", GetRValue(c), GetGValue(c), GetBValue(c));
}

static void print_pixels_of(const char *name, HWND hwnd) {
    if (!IsWindowVisible(hwnd))
        return;
    RECT r;
    GetClientRect(hwnd, &r);
    HDC dc = GetDC(hwnd);
    printf("  pixels %s:", name);
    print_pixel(dc, 1, 1);
    print_pixel(dc, r.right - 2, 1);
    print_pixel(dc, r.right / 2, r.bottom / 2);
    print_pixel(dc, 1, r.bottom - 2);
    print_pixel(dc, r.right - 2, r.bottom - 2);
    printf("\n");
    ReleaseDC(hwnd, dc);
}

static void print_pixels(void) {
    print_pixels_of("C", g_c);
}

static void report(void) {
    g_logging = 0;
    printf("  sent:%s\n", g_log_len ? g_log : " none");
    print_update("C", g_c);
    print_update("main", g_main);
    print_update("S", g_s);
    print_update("G", g_g);
    print_pixels();
}

/* Everything painted and dispatched; says so if a window is still
 * invalid. */
static void settle(void) {
    RedrawWindow(g_main, NULL, NULL, RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW);
    pump();
    HWND all[4] = {g_main, g_c, g_s, g_g};
    for (int i = 0; i < 4; i++)
        if (all[i] && GetUpdateRect(all[i], NULL, FALSE))
            printf("  (still invalid: window %d)\n", i);
}

static void clear(void) {
    if (g_g)
        DestroyWindow(g_g);
    if (g_c)
        DestroyWindow(g_c);
    if (g_s)
        DestroyWindow(g_s);
    g_c = g_s = g_g = NULL;
    SetWindowLongW(g_main, GWL_STYLE, GetWindowLongW(g_main, GWL_STYLE) & ~WS_CLIPCHILDREN);
    SetClassLongPtrW(g_main, GCLP_HBRBACKGROUND, (LONG_PTR)g_main_brush);
    settle();
}

enum { SIB_NONE, SIB_UNDER, SIB_OVER };

typedef struct {
    const char *name;
    const wchar_t *cls;   /* C's class */
    DWORD c_style;        /* added to WS_CHILD */
    int clip;             /* main gets WS_CLIPCHILDREN */
    int sibling;          /* S at 0, 0, 300 x 200, under or over C */
    DWORD s_style;        /* added to WS_CHILD | WS_VISIBLE */
    int grand;            /* G at 10, 10, 50 x 30 in C */
    RECT pending_c;       /* InvalidateRect(C) before the call, if not empty */
    RECT pending_main;    /* InvalidateRect(main) before the call, if not empty */
    HWND after;
    int x, y, cx, cy;
    UINT flags;
    int main_nobrush;     /* (#2166) main's class brush NULL for the case */
    int pending_erase;    /* (#2166) pending_main invalidated with bErase TRUE */
} Case;

#define NOZ (SWP_NOZORDER | SWP_NOACTIVATE)
#define NONE {0, 0, 0, 0}

static const Case cases[] = {
    {"move", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE},
    {"move apart", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 300, 250, 0, 0, NOZ | SWP_NOSIZE},
    {"grow", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 150, NOZ | SWP_NOMOVE},
    {"shrink", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 150, 60, NOZ | SWP_NOMOVE},
    {"wider shorter", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 60, NOZ | SWP_NOMOVE},
    {"move grow", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 240, 150, NOZ},
    {"move shrink", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 150, 60, NOZ},
    {"move apart grow", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 300, 250, 240, 140, NOZ},
    {"same place", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 20, 20, 200, 100, NOZ},
    {"same place HWND_TOP", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, HWND_TOP, 20, 20, 200, 100, SWP_NOACTIVATE},
    {"H wider", L"wph", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 100, NOZ | SWP_NOMOVE},
    {"H narrower", L"wph", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 150, 100, NOZ | SWP_NOMOVE},
    {"H taller", L"wph", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 200, 150, NOZ | SWP_NOMOVE},
    {"H shorter", L"wph", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 200, 60, NOZ | SWP_NOMOVE},
    {"H move", L"wph", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE},
    {"H move taller", L"wph", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 200, 150, NOZ},
    {"V wider", L"wpv", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 100, NOZ | SWP_NOMOVE},
    {"V narrower", L"wpv", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 150, 100, NOZ | SWP_NOMOVE},
    {"V taller", L"wpv", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 200, 150, NOZ | SWP_NOMOVE},
    {"V shorter", L"wpv", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 200, 60, NOZ | SWP_NOMOVE},
    {"HV move", L"wphv", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE},
    {"HV shrink", L"wphv", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 150, 60, NOZ | SWP_NOMOVE},
    {"nocopybits move", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE | SWP_NOCOPYBITS},
    {"nocopybits grow", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 150, NOZ | SWP_NOMOVE | SWP_NOCOPYBITS},
    {"nocopybits shrink", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 150, 60, NOZ | SWP_NOMOVE | SWP_NOCOPYBITS},
    {"noredraw move", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE | SWP_NOREDRAW},
    {"noredraw move grow", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 240, 150, NOZ | SWP_NOREDRAW},
    {"framechanged", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 0, 0, NOZ | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED},
    {"framechanged border", L"wp0", WS_VISIBLE | WS_BORDER, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 0, 0, NOZ | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED},
    {"framechanged grow", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 150, NOZ | SWP_NOMOVE | SWP_FRAMECHANGED},
    {"border grow", L"wp0", WS_VISIBLE | WS_BORDER, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 150, NOZ | SWP_NOMOVE},
    {"border shrink", L"wp0", WS_VISIBLE | WS_BORDER, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 150, 60, NOZ | SWP_NOMOVE},
    {"border move", L"wp0", WS_VISIBLE | WS_BORDER, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE},
    {"hidden move grow", L"wp0", 0, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 240, 150, NOZ},
    {"clip move", L"wp0", WS_VISIBLE, 1, 0, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE},
    {"clip grow", L"wp0", WS_VISIBLE, 1, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 150, NOZ | SWP_NOMOVE},
    {"clip shrink", L"wp0", WS_VISIBLE, 1, 0, 0, 0, NONE, NONE, NULL, 0, 0, 150, 60, NOZ | SWP_NOMOVE},
    {"clip move grow", L"wp0", WS_VISIBLE, 1, 0, 0, 0, NONE, NONE, NULL, 60, 50, 240, 150, NOZ},
    {"clip HV move", L"wphv", WS_VISIBLE, 1, 0, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE},
    {"clip HV shrink", L"wphv", WS_VISIBLE, 1, 0, 0, 0, NONE, NONE, NULL, 0, 0, 150, 60, NOZ | SWP_NOMOVE},
    {"clip nocopybits move", L"wp0", WS_VISIBLE, 1, 0, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE | SWP_NOCOPYBITS},
    {"over S, move apart", L"wp0", WS_VISIBLE, 0, SIB_UNDER, 0, 0, NONE, NONE, NULL, 300, 250, 0, 0, NOZ | SWP_NOSIZE},
    {"over S, move", L"wp0", WS_VISIBLE, 0, SIB_UNDER, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE},
    {"over S clipsiblings, move apart", L"wp0", WS_VISIBLE | WS_CLIPSIBLINGS, 0, SIB_UNDER, WS_CLIPSIBLINGS, 0, NONE, NONE, NULL, 300, 250, 0, 0, NOZ | SWP_NOSIZE},
    {"under S, move apart", L"wp0", WS_VISIBLE, 0, SIB_OVER, 0, 0, NONE, NONE, NULL, 300, 250, 0, 0, NOZ | SWP_NOSIZE},
    {"under S clipsiblings, move apart", L"wp0", WS_VISIBLE | WS_CLIPSIBLINGS, 0, SIB_OVER, WS_CLIPSIBLINGS, 0, NONE, NONE, NULL, 300, 250, 0, 0, NOZ | SWP_NOSIZE},
    {"under S clipsiblings, grow", L"wp0", WS_VISIBLE | WS_CLIPSIBLINGS, 0, SIB_OVER, WS_CLIPSIBLINGS, 0, NONE, NONE, NULL, 0, 0, 240, 250, NOZ | SWP_NOMOVE},
    {"under S clipsiblings, raised", L"wp0", WS_VISIBLE | WS_CLIPSIBLINGS, 0, SIB_OVER, WS_CLIPSIBLINGS, 0, NONE, NONE, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE},
    {"under S, raised", L"wp0", WS_VISIBLE, 0, SIB_OVER, 0, 0, NONE, NONE, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE},
    {"pending C, move", L"wp0", WS_VISIBLE, 0, 0, 0, 0, {10, 10, 40, 30}, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE},
    {"pending C, grow", L"wp0", WS_VISIBLE, 0, 0, 0, 0, {10, 10, 40, 30}, NONE, NULL, 0, 0, 240, 150, NOZ | SWP_NOMOVE},
    {"pending C, shrink", L"wp0", WS_VISIBLE, 0, 0, 0, 0, {10, 10, 40, 30}, NONE, NULL, 0, 0, 150, 60, NOZ | SWP_NOMOVE},
    {"pending main at C, move apart", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, {40, 30, 80, 60}, NULL, 300, 250, 0, 0, NOZ | SWP_NOSIZE},
    {"pending main at C, clip, move apart", L"wp0", WS_VISIBLE, 1, 0, 0, 0, NONE, {40, 30, 80, 60}, NULL, 300, 250, 0, 0, NOZ | SWP_NOSIZE},
    {"pending main at target, move apart", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, {320, 270, 360, 300}, NULL, 300, 250, 0, 0, NOZ | SWP_NOSIZE},
    {"pending main elsewhere, move apart", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, {500, 20, 560, 60}, NULL, 300, 250, 0, 0, NOZ | SWP_NOSIZE},
    {"pending main at target, clip, move apart", L"wp0", WS_VISIBLE, 1, 0, 0, 0, NONE, {320, 270, 360, 300}, NULL, 300, 250, 0, 0, NOZ | SWP_NOSIZE},
    {"G, move", L"wp0", WS_VISIBLE, 0, 0, 0, 1, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE},
    {"G, grow", L"wp0", WS_VISIBLE, 0, 0, 0, 1, NONE, NONE, NULL, 0, 0, 240, 150, NOZ | SWP_NOMOVE},
    {"G, H wider", L"wph", WS_VISIBLE, 0, 0, 0, 1, NONE, NONE, NULL, 0, 0, 240, 100, NOZ | SWP_NOMOVE},
    {"G, nocopybits move", L"wp0", WS_VISIBLE, 0, 0, 0, 1, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE | SWP_NOCOPYBITS},
    /* (#2166: who is erased at once, with which clip.) */
    {"H wider, deferase", L"wph", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 100, NOZ | SWP_NOMOVE | SWP_DEFERERASE},
    {"nocopybits move, deferase", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE | SWP_NOCOPYBITS | SWP_DEFERERASE},
    {"H wider, C erases", L"wphe", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 100, NOZ | SWP_NOMOVE},
    {"clip H wider, C erases", L"wphe", WS_VISIBLE, 1, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 100, NOZ | SWP_NOMOVE},
    {"grow, C erases", L"wpe", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 150, NOZ | SWP_NOMOVE},
    {"H wider, main no brush", L"wph", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 100, NOZ | SWP_NOMOVE, 1},
    {"clip H wider", L"wph", WS_VISIBLE, 1, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 100, NOZ | SWP_NOMOVE},
    {"over S, nocopybits move", L"wp0", WS_VISIBLE, 0, SIB_UNDER, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE | SWP_NOCOPYBITS},
    {"under S, nocopybits move", L"wp0", WS_VISIBLE, 0, SIB_OVER, 0, 0, NONE, NONE, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE | SWP_NOCOPYBITS},
    {"pending main erase elsewhere, move", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, {500, 20, 560, 60}, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE, 0, 1},
    {"pending main erase elsewhere, noredraw move", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, {500, 20, 560, 60}, NULL, 60, 50, 0, 0, NOZ | SWP_NOSIZE | SWP_NOREDRAW, 0, 1},
    {"pending main erase elsewhere, same place", L"wp0", WS_VISIBLE, 0, 0, 0, 0, NONE, {500, 20, 560, 60}, NULL, 20, 20, 200, 100, NOZ, 0, 1},
    {"noredraw H wider", L"wph", WS_VISIBLE, 0, 0, 0, 0, NONE, NONE, NULL, 0, 0, 240, 100, NOZ | SWP_NOMOVE | SWP_NOREDRAW},
};

static void make(const Case *c) {
    HINSTANCE inst = GetModuleHandleW(NULL);
    if (c->clip)
        SetWindowLongW(g_main, GWL_STYLE, GetWindowLongW(g_main, GWL_STYLE) | WS_CLIPCHILDREN);
    if (c->main_nobrush)
        SetClassLongPtrW(g_main, GCLP_HBRBACKGROUND, 0);
    if (c->sibling)
        g_s = CreateWindowExW(0, L"wps", NULL, WS_CHILD | WS_VISIBLE | c->s_style, 0, 0, 300, 200, g_main, NULL, inst, NULL);
    g_c = CreateWindowExW(0, c->cls, NULL, WS_CHILD | c->c_style, 20, 20, 200, 100, g_main, NULL, inst, NULL);
    if (c->grand)
        g_g = CreateWindowExW(0, L"wpg", NULL, WS_CHILD | WS_VISIBLE, 10, 10, 50, 30, g_c, NULL, inst, NULL);
    if (c->sibling == SIB_UNDER)
        SetWindowPos(g_c, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    if (c->sibling == SIB_OVER)
        SetWindowPos(g_s, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    settle();
    if (!IsRectEmpty(&c->pending_c))
        InvalidateRect(g_c, &c->pending_c, FALSE);
    if (!IsRectEmpty(&c->pending_main))
        InvalidateRect(g_main, &c->pending_main, c->pending_erase);
}

static void defer_cases(void) {
    HINSTANCE inst = GetModuleHandleW(NULL);
    for (int deferred = 0; deferred < 2; deferred++) {
        printf("case %s:\n", deferred ? "swap, DeferWindowPos" : "swap, two SetWindowPos");
        g_c = CreateWindowExW(0, L"wp0", NULL, WS_CHILD | WS_VISIBLE, 20, 20, 200, 100, g_main, NULL, inst, NULL);
        g_s = CreateWindowExW(0, L"wp0", NULL, WS_CHILD | WS_VISIBLE, 300, 20, 200, 100, g_main, NULL, inst, NULL);
        settle();
        start_log();
        if (deferred) {
            HDWP d = BeginDeferWindowPos(2);
            d = DeferWindowPos(d, g_c, NULL, 300, 20, 0, 0, NOZ | SWP_NOSIZE);
            d = DeferWindowPos(d, g_s, NULL, 20, 20, 0, 0, NOZ | SWP_NOSIZE);
            EndDeferWindowPos(d);
        } else {
            SetWindowPos(g_c, NULL, 300, 20, 0, 0, NOZ | SWP_NOSIZE);
            SetWindowPos(g_s, NULL, 20, 20, 0, 0, NOZ | SWP_NOSIZE);
        }
        report();
        clear();
    }
    printf("case move, MoveWindow FALSE:\n");
    g_c = CreateWindowExW(0, L"wp0", NULL, WS_CHILD | WS_VISIBLE, 20, 20, 200, 100, g_main, NULL, inst, NULL);
    settle();
    start_log();
    MoveWindow(g_c, 60, 50, 240, 150, FALSE);
    report();
    clear();
    /* (#2167) More batches: C and S side by side (20, 20 and 300, 20,
     * 200 x 100), placed together. */
    static const struct {
        const char *name;
        int cx, cy, cw, ch, sx, sy, sw, sh;
        UINT cflags, sflags;
    } batches[] = {
        {"apart, DeferWindowPos", 20, 250, 200, 100, 300, 250, 200, 100, NOZ | SWP_NOSIZE, NOZ | SWP_NOSIZE},
        {"C onto S, S away, DeferWindowPos", 300, 20, 200, 100, 300, 250, 200, 100, NOZ | SWP_NOSIZE, NOZ | SWP_NOSIZE},
        {"S onto C, C away, DeferWindowPos", 20, 250, 200, 100, 20, 20, 200, 100, NOZ | SWP_NOSIZE, NOZ | SWP_NOSIZE},
        {"C grows, S moves, DeferWindowPos", 20, 20, 260, 150, 320, 20, 200, 100, NOZ | SWP_NOMOVE, NOZ | SWP_NOSIZE},
        {"swap, S nocopybits, DeferWindowPos", 300, 20, 200, 100, 20, 20, 200, 100, NOZ | SWP_NOSIZE, NOZ | SWP_NOSIZE | SWP_NOCOPYBITS},
        {"swap H, DeferWindowPos", 300, 20, 200, 100, 20, 20, 200, 100, NOZ | SWP_NOSIZE, NOZ | SWP_NOSIZE},
    };
    for (size_t i = 0; i < sizeof batches / sizeof batches[0]; i++) {
        const wchar_t *cls = i == 5 ? L"wph" : L"wp0";
        printf("case %s:\n", batches[i].name);
        g_c = CreateWindowExW(0, cls, NULL, WS_CHILD | WS_VISIBLE, 20, 20, 200, 100, g_main, NULL, inst, NULL);
        g_s = CreateWindowExW(0, cls, NULL, WS_CHILD | WS_VISIBLE, 300, 20, 200, 100, g_main, NULL, inst, NULL);
        settle();
        start_log();
        HDWP d = BeginDeferWindowPos(2);
        d = DeferWindowPos(d, g_c, NULL, batches[i].cx, batches[i].cy, batches[i].cw, batches[i].ch, batches[i].cflags);
        d = DeferWindowPos(d, g_s, NULL, batches[i].sx, batches[i].sy, batches[i].sw, batches[i].sh, batches[i].sflags);
        EndDeferWindowPos(d);
        report();
        print_pixels_of("S", g_s);
        clear();
    }
}

int main(void) {
    HINSTANCE inst = GetModuleHandleW(NULL);
    WNDCLASSW wc = {0};
    wc.hInstance = inst;
    wc.hCursor = LoadCursorW(NULL, (LPCWSTR)IDC_ARROW);
    wc.lpfnWndProc = log_proc;
    wc.lpszClassName = L"wpmain";
    g_main_brush = CreateSolidBrush(MAIN_RGB);
    wc.hbrBackground = g_main_brush;
    RegisterClassW(&wc);
    wc.lpszClassName = L"wps";
    wc.hbrBackground = CreateSolidBrush(SIB_RGB);
    RegisterClassW(&wc);
    wc.lpszClassName = L"wpg";
    wc.hbrBackground = CreateSolidBrush(GRAND_RGB);
    RegisterClassW(&wc);
    wc.lpfnWndProc = pattern_proc;
    wc.hbrBackground = NULL;
    wc.lpszClassName = L"wp0";
    RegisterClassW(&wc);
    wc.lpszClassName = L"wph";
    wc.style = CS_HREDRAW;
    RegisterClassW(&wc);
    wc.lpszClassName = L"wpv";
    wc.style = CS_VREDRAW;
    RegisterClassW(&wc);
    wc.lpszClassName = L"wphv";
    wc.style = CS_HREDRAW | CS_VREDRAW;
    RegisterClassW(&wc);
    /* (#2166: C classes that erase with a brush.) */
    wc.hbrBackground = CreateSolidBrush(C_BRUSH_RGB);
    wc.lpszClassName = L"wphe";
    wc.style = CS_HREDRAW;
    RegisterClassW(&wc);
    wc.lpszClassName = L"wpe";
    wc.style = 0;
    RegisterClassW(&wc);
    RECT want = {0, 0, 600, 400};
    AdjustWindowRect(&want, WS_OVERLAPPEDWINDOW, FALSE);
    g_main = CreateWindowExW(0, L"wpmain", L"wp2151", WS_OVERLAPPEDWINDOW, 20, 20, want.right - want.left, want.bottom - want.top, NULL, NULL, inst, NULL);
    ShowWindow(g_main, SW_SHOWNORMAL);
    SetForegroundWindow(g_main);
    settle();
    for (size_t i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        const Case *c = &cases[i];
        printf("case %s:\n", c->name);
        make(c);
        start_log();
        SetWindowPos(g_c, c->after, c->x, c->y, c->cx, c->cy, c->flags);
        report();
        clear();
    }
    defer_cases();
    return 0;
}
