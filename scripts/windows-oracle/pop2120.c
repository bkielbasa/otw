/* What Windows shows of a layered window (WS_EX_LAYERED) before and after
 * its first SetLayeredWindowAttributes or UpdateLayeredWindow, for #2120
 * (a WPF menu's popup is a layered window: shown first, its picture given
 * later with UpdateLayeredWindow).
 *
 *   cl /nologo /W3 pop2120.c user32.lib gdi32.lib comctl32.lib
 *   pop2120.exe > pop2120.txt
 *
 * No manifest. Behind everything a red topmost popup ("behind"); over it,
 * one after another, a topmost popup whose class brush is blue ("window").
 * After each step, 300 ms of messages later, one line: the screen's colour
 * at the window's middle as a BitBlt of the screen copies it, the window
 * WindowFromPoint finds there, IsWindowVisible, whether the extended style
 * has WS_EX_LAYERED, how many WM_ERASEBKGND and WM_PAINT the window has
 * had so far, and what GetLayeredWindowAttributes answers. Last, a
 * tracking tooltip made with and without WS_EX_LAYERED: how much of its
 * rectangle on the screen is not the red behind it. */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>

static HINSTANCE inst;
static HWND behind;
static int erases, paints;

static void spin(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageA(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageA(&msg);
        }
        if ((int)(end - GetTickCount()) <= 0)
            break;
        Sleep(5);
    }
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_ERASEBKGND)
        erases++;
    if (msg == WM_PAINT)
        paints++;
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static void reg(const char *name, COLORREF color, WNDPROC p) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = p;
    wc.hInstance = inst;
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    wc.hbrBackground = CreateSolidBrush(color);
    wc.lpszClassName = name;
    RegisterClassA(&wc);
}

static void look(const char *what, HWND hwnd) {
    RECT r;
    POINT middle;
    HDC screen, mem;
    HBITMAP bitmap, old;
    COLORREF c;
    HWND at;
    DWORD key = 0x777777, flags = 0x77, err;
    BYTE alpha = 0x77;
    BOOL got;
    const char *colour, *found;

    spin(300);
    GetWindowRect(hwnd, &r);
    middle.x = (r.left + r.right) / 2;
    middle.y = (r.top + r.bottom) / 2;
    screen = GetDC(0);
    mem = CreateCompatibleDC(screen);
    bitmap = CreateCompatibleBitmap(screen, 8, 8);
    old = (HBITMAP)SelectObject(mem, bitmap);
    BitBlt(mem, 0, 0, 8, 8, screen, middle.x - 4, middle.y - 4, SRCCOPY);
    c = GetPixel(mem, 4, 4);
    SelectObject(mem, old);
    DeleteObject(bitmap);
    DeleteDC(mem);
    ReleaseDC(0, screen);
    colour = c == RGB(255, 0, 0) ? "behind" : c == RGB(0, 0, 255) ? "window" : c == RGB(0, 255, 0) ? "picture" : "other";
    at = WindowFromPoint(middle);
    found = at == hwnd ? "window" : at == behind ? "behind" : "other";
    SetLastError(0xDEAD);
    got = GetLayeredWindowAttributes(hwnd, &key, &alpha, &flags);
    err = GetLastError();
    printf("  %-34s screen %02x%02x%02x (%s) point %s visible %d layered %d erases %d paints %d GLWA ret %d err %lu key %#lx alpha %u flags %#lx\n",
           what, GetRValue(c), GetGValue(c), GetBValue(c), colour, found, IsWindowVisible(hwnd),
           (GetWindowLongA(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED) != 0, erases, paints, got, err, key, alpha, flags);
}

static HWND make(DWORD ex, BOOL show) {
    HWND hwnd = CreateWindowExA(ex | WS_EX_TOPMOST, "Pop2120", "window", WS_POPUP, 100, 100, 300, 200, 0, 0, inst, 0);
    erases = paints = 0;
    if (show)
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    return hwnd;
}

static void slwa(const char *what, HWND hwnd, COLORREF key, BYTE alpha, DWORD flags) {
    BOOL ret;
    SetLastError(0xDEAD);
    ret = SetLayeredWindowAttributes(hwnd, key, alpha, flags);
    printf("  SetLayeredWindowAttributes(%#lx, %u, %#lx): ret %d err %lu\n", key, alpha, flags, ret, GetLastError());
    look(what, hwnd);
}

/* UpdateLayeredWindow with a green picture, every pixel's alpha `alpha`
 * (premultiplied), the window's size. */
static void ulw(const char *what, HWND hwnd, BYTE alpha) {
    BITMAPINFO bi = {0};
    DWORD *bits = 0;
    HDC screen = GetDC(0), mem = CreateCompatibleDC(screen);
    HBITMAP dib, old;
    SIZE size = {300, 200};
    POINT zero = {0, 0};
    BLENDFUNCTION blend = {AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
    BOOL ret;
    int i;

    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 300;
    bi.bmiHeader.biHeight = -200;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    dib = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    for (i = 0; i < 300 * 200; i++)
        bits[i] = (DWORD)alpha << 24 | (DWORD)alpha << 8;
    old = (HBITMAP)SelectObject(mem, dib);
    SetLastError(0xDEAD);
    ret = UpdateLayeredWindow(hwnd, screen, 0, &size, mem, &zero, 0, &blend, ULW_ALPHA);
    printf("  UpdateLayeredWindow(green, alpha %u): ret %d err %lu\n", alpha, ret, GetLastError());
    SelectObject(mem, old);
    DeleteObject(dib);
    DeleteDC(mem);
    ReleaseDC(0, screen);
    look(what, hwnd);
}

static void style(const char *what, HWND hwnd, BOOL layered) {
    LONG ex = GetWindowLongA(hwnd, GWL_EXSTYLE);
    SetWindowLongA(hwnd, GWL_EXSTYLE, layered ? ex | WS_EX_LAYERED : ex & ~WS_EX_LAYERED);
    look(what, hwnd);
}

static void draw(const char *what, HWND hwnd) {
    HDC dc = GetDC(hwnd);
    RECT r = {0, 0, 300, 200};
    HBRUSH green = CreateSolidBrush(RGB(0, 255, 0));
    FillRect(dc, &r, green);
    DeleteObject(green);
    ReleaseDC(hwnd, dc);
    look(what, hwnd);
}

/* A tracking tooltip made with the extended style `ex`, shown over the
 * red window: how much of its rectangle on the screen is not red. */
static void tip(const char *what, DWORD ex) {
    HWND t = CreateWindowExA(ex | WS_EX_TOPMOST, TOOLTIPS_CLASSA, 0, WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP, 0, 0, 0, 0, behind, 0, inst, 0);
    TTTOOLINFOA ti = {0};
    RECT r;
    HDC screen, mem;
    HBITMAP bitmap, old;
    int x, y, w, h, shown = 0;
    LONG made = GetWindowLongA(t, GWL_EXSTYLE);

    ti.cbSize = TTTOOLINFOA_V1_SIZE;
    ti.uFlags = TTF_TRACK | TTF_ABSOLUTE;
    ti.hwnd = behind;
    ti.uId = 1;
    ti.lpszText = "a tooltip's text";
    SendMessageA(t, TTM_ADDTOOLA, 0, (LPARAM)&ti);
    SendMessageA(t, TTM_TRACKPOSITION, 0, MAKELPARAM(150, 150));
    SendMessageA(t, TTM_TRACKACTIVATE, TRUE, (LPARAM)&ti);
    spin(1000);
    GetWindowRect(t, &r);
    w = r.right - r.left;
    h = r.bottom - r.top;
    screen = GetDC(0);
    mem = CreateCompatibleDC(screen);
    bitmap = CreateCompatibleBitmap(screen, w > 0 ? w : 1, h > 0 ? h : 1);
    old = (HBITMAP)SelectObject(mem, bitmap);
    BitBlt(mem, 0, 0, w, h, screen, r.left, r.top, SRCCOPY);
    for (y = 0; y < h; y++)
        for (x = 0; x < w; x++)
            shown += GetPixel(mem, x, y) != RGB(255, 0, 0);
    SelectObject(mem, old);
    DeleteObject(bitmap);
    DeleteDC(mem);
    ReleaseDC(0, screen);
    printf("  %-34s visible %d layered as made %d now %d size %dx%d not red %d of %d\n", what, IsWindowVisible(t),
           (made & WS_EX_LAYERED) != 0, (GetWindowLongA(t, GWL_EXSTYLE) & WS_EX_LAYERED) != 0, w, h, shown, w * h);
    DestroyWindow(t);
}

int main(void) {
    HWND w;
    OSVERSIONINFOA v = {sizeof v};
    inst = GetModuleHandleA(0);
#pragma warning(suppress : 4996)
    GetVersionExA(&v);
    printf("pop2120 %d-bit build %lu\n", (int)sizeof(void *) * 8, v.dwBuildNumber);
    reg("Pop2120Behind", RGB(255, 0, 0), DefWindowProcA);
    reg("Pop2120", RGB(0, 0, 255), proc);
    behind = CreateWindowExA(WS_EX_TOPMOST, "Pop2120Behind", "behind", WS_POPUP, 80, 80, 340, 240, 0, 0, inst, 0);
    ShowWindow(behind, SW_SHOWNOACTIVATE);
    spin(500);

    printf("plain: a window without WS_EX_LAYERED\n");
    w = make(0, TRUE);
    look("shown", w);
    DestroyWindow(w);

    printf("attributes: created layered, shown, then SetLayeredWindowAttributes\n");
    w = make(WS_EX_LAYERED, TRUE);
    look("shown", w);
    InvalidateRect(w, 0, TRUE);
    UpdateWindow(w);
    look("invalidated and updated", w);
    slwa("alpha 255", w, 0, 255, LWA_ALPHA);
    draw("drawn green with GetDC", w);
    DestroyWindow(w);

    printf("drawn-first: created layered, shown, drawn with GetDC, then SetLayeredWindowAttributes\n");
    w = make(WS_EX_LAYERED, TRUE);
    draw("drawn green with GetDC", w);
    slwa("alpha 255", w, 0, 255, LWA_ALPHA);
    DestroyWindow(w);

    printf("flags-0: created layered, shown, SetLayeredWindowAttributes with no flags\n");
    w = make(WS_EX_LAYERED, TRUE);
    slwa("no flags", w, 0, 0, 0);
    DestroyWindow(w);

    printf("picture: created layered, shown, then UpdateLayeredWindow\n");
    w = make(WS_EX_LAYERED, TRUE);
    look("shown", w);
    ulw("picture, alpha 255", w, 255);
    ulw("picture, alpha 0", w, 0);
    ulw("picture, alpha 255 again", w, 255);
    DestroyWindow(w);

    printf("hidden-first: created layered, SetLayeredWindowAttributes while hidden, then shown\n");
    w = make(WS_EX_LAYERED, FALSE);
    slwa("alpha 255, hidden", w, 0, 255, LWA_ALPHA);
    ShowWindow(w, SW_SHOWNOACTIVATE);
    look("shown", w);
    DestroyWindow(w);

    printf("style-later: created plain, shown, WS_EX_LAYERED set and cleared with SetWindowLong\n");
    w = make(0, TRUE);
    look("shown", w);
    style("style set", w, TRUE);
    InvalidateRect(w, 0, TRUE);
    UpdateWindow(w);
    look("invalidated and updated", w);
    slwa("alpha 255", w, 0, 255, LWA_ALPHA);
    style("style cleared", w, FALSE);
    style("style set again", w, TRUE);
    slwa("alpha 255 again", w, 0, 255, LWA_ALPHA);
    DestroyWindow(w);

    printf("picture-then-style: UpdateLayeredWindow, style cleared and set again\n");
    w = make(WS_EX_LAYERED, TRUE);
    ulw("picture, alpha 255", w, 255);
    style("style cleared", w, FALSE);
    style("style set again", w, TRUE);
    ulw("picture, alpha 255 again", w, 255);
    DestroyWindow(w);

    /* (What WPF does with a popup's window before it shows it.) */
    printf("hidden-cleared-set: created layered, the style cleared and set again while hidden, then shown\n");
    w = make(WS_EX_LAYERED, FALSE);
    style("style cleared, hidden", w, FALSE);
    style("style set again, hidden", w, TRUE);
    ShowWindow(w, SW_SHOWNOACTIVATE);
    look("shown", w);
    InvalidateRect(w, 0, TRUE);
    UpdateWindow(w);
    look("invalidated and updated", w);
    ulw("picture, alpha 255", w, 255);
    DestroyWindow(w);

    printf("hidden-set: created plain, the style set while hidden, then shown\n");
    w = make(0, FALSE);
    style("style set, hidden", w, TRUE);
    ShowWindow(w, SW_SHOWNOACTIVATE);
    look("shown", w);
    slwa("alpha 255", w, 0, 255, LWA_ALPHA);
    DestroyWindow(w);

    printf("hidden-cleared: created layered, the style cleared while hidden, then shown, then the style set\n");
    w = make(WS_EX_LAYERED, FALSE);
    style("style cleared, hidden", w, FALSE);
    ShowWindow(w, SW_SHOWNOACTIVATE);
    look("shown", w);
    style("style set again", w, TRUE);
    DestroyWindow(w);

    printf("shown-cleared-set: created layered, shown, the style cleared and set again\n");
    w = make(WS_EX_LAYERED, TRUE);
    look("shown", w);
    style("style cleared", w, FALSE);
    InvalidateRect(w, 0, TRUE);
    UpdateWindow(w);
    look("invalidated and updated", w);
    style("style set again", w, TRUE);
    slwa("alpha 255", w, 0, 255, LWA_ALPHA);
    DestroyWindow(w);

    printf("tooltip:a tracking tooltip (comctl32 5, no manifest) made with and without WS_EX_LAYERED\n");
    InitCommonControls();
    tip("made plain", 0);
    tip("made layered", WS_EX_LAYERED);

    DestroyWindow(behind);
    return 0;
}
