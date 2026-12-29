/* What shows of a program's own drawing on its window's frame through a DC
 * of the whole window (GetWindowDC), for #2602: Audacity 4 fills a
 * rectangle of its client area's size at the origin of GetWindowDC's DC in
 * its WM_ERASEBKGND, which is over the caption.
 *
 *   cl /nologo /W3 nc2602.c user32.lib gdi32.lib dwmapi.lib uxtheme.lib
 *   nc2602.exe > nc2602.txt
 *
 * No manifest. Over a red topmost popup, one window after another, each
 * 400 x 240 with a blue class brush. Each is filled magenta through
 * GetWindowDC, whole, and 400 ms of messages later one line says where
 * magenta is: on the screen (a BitBlt of it) and read back from the
 * window's own DC: how many pixels outside the client area and inside it,
 * and the rectangle around those outside, in the window's coordinates.
 * "own" lines: the program draws only in the message named. */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <dwmapi.h>
#include <uxtheme.h>
#include <stdio.h>

#define MAGENTA RGB(255, 0, 255)
#define W 400
#define H 240

enum { STANDARD, ALL_CLIENT, NO_CAPTION };              /* WM_NCCALCSIZE */
enum { AFTER = 0, IN_ERASE = 1, IN_NCPAINT = 2, IN_NCPAINT_THEN_DEF = 4, /* when it draws */
       KEEP_NCPAINT = 8, KEEP_NCACTIVATE = 16 }; /* messages DefWindowProc does not get */

static HINSTANCE inst;
static int calc, when;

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

static void fill(HWND hwnd, int w, int h) {
    HDC dc = GetWindowDC(hwnd);
    RECT r = {0, 0, 0, 0};
    HBRUSH brush = CreateSolidBrush(MAGENTA);
    r.right = w;
    r.bottom = h;
    FillRect(dc, &r, brush);
    DeleteObject(brush);
    ReleaseDC(hwnd, dc);
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    RECT r;
    if (msg == WM_NCCALCSIZE && wp && calc == ALL_CLIENT)
        return 0;
    if (msg == WM_NCCALCSIZE && wp && calc == NO_CAPTION) {
        LONG top = ((NCCALCSIZE_PARAMS *)lp)->rgrc[0].top;
        DefWindowProcA(hwnd, msg, wp, lp);
        ((NCCALCSIZE_PARAMS *)lp)->rgrc[0].top = top;
        return 0;
    }
    if (msg == WM_ERASEBKGND && (when & IN_ERASE)) {
        GetClientRect(hwnd, &r);
        fill(hwnd, r.right, r.bottom);
        return 1;
    }
    if ((msg == WM_NCPAINT && (when & KEEP_NCPAINT)) || (msg == WM_NCACTIVATE && (when & KEEP_NCACTIVATE)))
        return msg == WM_NCACTIVATE;
    if ((msg == WM_NCPAINT || msg == WM_NCACTIVATE) && (when & (IN_NCPAINT | IN_NCPAINT_THEN_DEF))) {
        LRESULT ret = when & IN_NCPAINT_THEN_DEF ? DefWindowProcA(hwnd, msg, wp, lp) : msg == WM_NCACTIVATE;
        GetWindowRect(hwnd, &r);
        fill(hwnd, r.right - r.left, r.bottom - r.top);
        return ret;
    }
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

/* Where magenta is in the w x h pixels of `from` at (x, y). */
static void where(const char *what, HDC from, int x, int y, int w, int h, const RECT *client) {
    BITMAPINFO bi = {0};
    DWORD *bits = 0;
    HDC mem = CreateCompatibleDC(from);
    HBITMAP dib, old;
    RECT box = {0x7FFF, 0x7FFF, -1, -1};
    int i, j, out = 0, in = 0;

    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    dib = CreateDIBSection(from, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    old = (HBITMAP)SelectObject(mem, dib);
    BitBlt(mem, 0, 0, w, h, from, x, y, SRCCOPY);
    GdiFlush();
    for (j = 0; j < h; j++)
        for (i = 0; i < w; i++) {
            if ((bits[j * w + i] & 0xFFFFFF) != 0xFF00FF)
                continue;
            if (i >= client->left && i < client->right && j >= client->top && j < client->bottom) {
                in++;
                continue;
            }
            out++;
            if (i < box.left) box.left = i;
            if (j < box.top) box.top = j;
            if (i >= box.right) box.right = i + 1;
            if (j >= box.bottom) box.bottom = j + 1;
        }
    if (!out)
        SetRectEmpty(&box);
    printf(" | %s outside %d (%ld %ld %ld %ld) client %d", what, out, box.left, box.top, box.right, box.bottom, in);
    SelectObject(mem, old);
    DeleteObject(dib);
    DeleteDC(mem);
}

static void look(const char *name, HWND hwnd) {
    RECT r, c;
    POINT o = {0, 0};
    HDC dc;
    spin(400);
    GetWindowRect(hwnd, &r);
    GetClientRect(hwnd, &c);
    ClientToScreen(hwnd, &o);
    OffsetRect(&c, o.x - r.left, o.y - r.top);
    printf("%s: client %ld %ld %ld %ld", name, c.left, c.top, c.right, c.bottom);
    dc = GetDC(0);
    where("screen", dc, r.left, r.top, r.right - r.left, r.bottom - r.top, &c);
    ReleaseDC(0, dc);
    dc = GetWindowDC(hwnd);
    where("own dc", dc, 0, 0, r.right - r.left, r.bottom - r.top, &c);
    ReleaseDC(hwnd, dc);
    printf("\n");
    fflush(stdout);
}

static HWND make(DWORD style, DWORD ex, HMENU menu) {
    return CreateWindowExA(ex | WS_EX_TOPMOST, "Nc2602", "window", style, 100, 100, W, H, 0, menu, inst, 0);
}

static HWND shown(HWND hwnd) {
    ShowWindow(hwnd, SW_SHOW);
    UpdateWindow(hwnd);
    spin(400);
    return hwnd;
}

static void plain(const char *name, DWORD style, DWORD ex) {
    HWND w = shown(make(style, ex, 0));
    fill(w, W, H);
    look(name, w);
    DestroyWindow(w);
}

static void own(const char *name, DWORD style, int how) {
    HWND w;
    when = how;
    w = shown(make(style, 0, 0));
    look(name, w);
    DestroyWindow(w);
    when = AFTER;
}

static void frame_changed(HWND w) {
    SetWindowPos(w, 0, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    spin(400);
}

/* A window whose WM_NCCALCSIZE takes the frame (`calc`). */
static void taken(const char *name, DWORD style) {
    HWND w = shown(make(style, 0, 0));
    frame_changed(w);
    fill(w, W, H);
    look(name, w);
    DestroyWindow(w);
}

/* Shown with the messages `first` kept from DefWindowProc, filled; then
 * those of `then` kept, its frame changed, and filled again. */
static void kept(const char *name, int first, int then) {
    HWND w;
    char line[100];
    when = first;
    w = shown(make(WS_OVERLAPPEDWINDOW, 0, 0));
    fill(w, W, H);
    sprintf(line, "kept %s", name);
    look(line, w);
    when = then;
    frame_changed(w);
    fill(w, W, H);
    sprintf(line, "kept %s, then %s", name, then ? "both" : "none");
    look(line, w);
    when = AFTER;
    DestroyWindow(w);
}

int main(void) {
    const DWORD framed = WS_OVERLAPPEDWINDOW, dialog = WS_POPUP | WS_CAPTION | WS_SYSMENU;
    HWND w, parent, behind;
    HMENU menu;
    BOOL on = FALSE;
    HRESULT hr;
    DWORD policy;
    OSVERSIONINFOA v = {sizeof v};

    inst = GetModuleHandleA(0);
#pragma warning(suppress : 4996)
    GetVersionExA(&v);
    DwmIsCompositionEnabled(&on);
    printf("nc2602 %d-bit build %lu composition %d\n", (int)sizeof(void *) * 8, v.dwBuildNumber, on);
    reg("Nc2602Behind", RGB(255, 0, 0), DefWindowProcA);
    reg("Nc2602", RGB(0, 0, 255), proc);
    behind = CreateWindowExA(WS_EX_TOPMOST, "Nc2602Behind", "behind", WS_POPUP, 60, 60, 520, 360, 0, 0, inst, 0);
    ShowWindow(behind, SW_SHOWNOACTIVATE);
    spin(400);

    plain("overlappedwindow", framed, 0);
    plain("audacity popup", 0x86CC0000, 0);
    plain("popup caption sysmenu", dialog, 0);
    plain("popup caption", WS_POPUP | WS_CAPTION, 0);
    plain("popup thickframe", WS_POPUP | WS_THICKFRAME, 0);
    plain("popup border", WS_POPUP | WS_BORDER, 0);
    plain("popup dlgframe", WS_POPUP | WS_DLGFRAME, 0);
    plain("popup dlgmodalframe", WS_POPUP, WS_EX_DLGMODALFRAME);
    plain("popup", WS_POPUP, 0);
    plain("toolwindow", dialog, WS_EX_TOOLWINDOW);
    plain("scroll bars", framed | WS_VSCROLL | WS_HSCROLL, 0);
    plain("client edge", framed, WS_EX_CLIENTEDGE);
    plain("static edge", framed, WS_EX_STATICEDGE);
    plain("popup client edge", WS_POPUP, WS_EX_CLIENTEDGE);
    plain("popup border scroll bars", WS_POPUP | WS_BORDER | WS_VSCROLL | WS_HSCROLL, 0);

    menu = CreateMenu();
    AppendMenuA(menu, MF_STRING, 100, "File");
    w = shown(make(framed, 0, menu));
    fill(w, W, H);
    look("menu", w);
    DestroyWindow(w);

    /* The frame the program takes, whole or its caption alone. */
    calc = ALL_CLIENT;
    taken("nccalcsize all client", framed);
    calc = NO_CAPTION;
    taken("nccalcsize no caption", framed);
    calc = STANDARD;
    w = shown(make(framed | WS_MAXIMIZE, 0, 0));
    fill(w, 4000, 4000);
    look("maximized", w);
    DestroyWindow(w);

    /* The frame extended into the client area. */
    {
        MARGINS bands = {10, 10, 10, 10}, sheet = {-1, -1, -1, -1};
        w = shown(make(framed, 0, 0));
        hr = DwmExtendFrameIntoClientArea(w, &bands);
        fill(w, W, H);
        printf("(%#lx) ", hr);
        look("extended 10", w);
        hr = DwmExtendFrameIntoClientArea(w, &sheet);
        fill(w, W, H);
        printf("(%#lx) ", hr);
        look("extended sheet", w);
        DestroyWindow(w);
    }

    /* What takes the frame from the DWM. */
    w = shown(make(framed, 0, 0));
    SetWindowRgn(w, CreateRectRgn(0, 0, W, H), TRUE);
    spin(400);
    fill(w, W, H);
    look("region", w);
    SetWindowRgn(w, 0, TRUE);
    spin(400);
    fill(w, W, H);
    look("region taken off", w);
    DestroyWindow(w);

    w = shown(make(framed, 0, 0));
    policy = DWMNCRP_DISABLED;
    hr = DwmSetWindowAttribute(w, DWMWA_NCRENDERING_POLICY, &policy, sizeof policy);
    spin(400);
    fill(w, W, H);
    printf("(%#lx) ", hr);
    look("ncrendering disabled", w);
    policy = DWMNCRP_ENABLED;
    hr = DwmSetWindowAttribute(w, DWMWA_NCRENDERING_POLICY, &policy, sizeof policy);
    spin(400);
    fill(w, W, H);
    printf("(%#lx) ", hr);
    look("ncrendering enabled", w);
    DestroyWindow(w);

    w = shown(make(framed, 0, 0));
    SetWindowTheme(w, L" ", L" ");
    spin(400);
    fill(w, W, H);
    look("theme taken off", w);
    DestroyWindow(w);

    w = make(framed, WS_EX_LAYERED, 0);
    SetLayeredWindowAttributes(w, 0, 255, LWA_ALPHA);
    shown(w);
    fill(w, W, H);
    look("layered", w);
    DestroyWindow(w);

    /* A child's frame. */
    parent = shown(make(WS_POPUP, 0, 0));
    w = CreateWindowExA(0, "Nc2602", "child", WS_CHILD | WS_VISIBLE | WS_OVERLAPPEDWINDOW, 20, 20, 300, 180, parent, 0, inst, 0);
    spin(400);
    fill(w, W, H);
    look("child overlappedwindow", w);
    DestroyWindow(parent);

    /* Drawn in a message. */
    own("own erase, the client's size", 0x86CC0000, IN_ERASE);
    own("own ncpaint, no DefWindowProc", framed, IN_NCPAINT);
    own("own ncpaint after DefWindowProc", framed, IN_NCPAINT_THEN_DEF);
    own("own ncpaint, popup caption", dialog, IN_NCPAINT);
    own("own ncpaint, popup border", WS_POPUP | WS_BORDER, IN_NCPAINT);

    /* Messages kept from DefWindowProc, nothing drawn in them. */
    kept("both", KEEP_NCPAINT | KEEP_NCACTIVATE, 0);
    kept("ncpaint", KEEP_NCPAINT, 0);
    kept("ncactivate", KEEP_NCACTIVATE, 0);
    kept("none", 0, KEEP_NCPAINT | KEEP_NCACTIVATE);
    DestroyWindow(behind);
    return 0;
}
