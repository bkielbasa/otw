/* BCM_SETTEXTMARGIN / BCM_GETTEXTMARGIN of a BUTTON (#2091).
 *
 * Built x86 and x64, with a comctl32 6 manifest (default) and without
 * one (-DNOMANIFEST, comctl32 5's BUTTON). Parts, one per argument:
 *
 *   defaults  each style's margins as created, the return values of both
 *             messages (a NULL lParam too), a set and what is read back
 *   ideal     BCM_GETIDEALSIZE with the margins unset and set: text only,
 *             two lines, a wrapped one, with an image list, a check box
 *   place     the bounding box of the label in the client rect (the
 *             pixels a render with the text differs from one without),
 *             for BS_LEFT/CENTER/RIGHT x BS_TOP/VCENTER/BOTTOM
 *   dpi       the window's DPI and the margins as seen by the thread's
 *             per-monitor-v2 context (the runner stays at 96)
 *
 * Prints one line per fact.
 */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef NOMANIFEST
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#ifndef BCM_SETTEXTMARGIN
#define BCM_SETTEXTMARGIN 0x1604
#define BCM_GETTEXTMARGIN 0x1605
#endif

static HWND g_top;

static HWND make(const wchar_t *text, DWORD style, int w, int h)
{
    HWND b = CreateWindowExW(0, L"BUTTON", text, WS_CHILD | WS_VISIBLE | style, 10, 10, w, h, g_top, (HMENU)1, GetModuleHandleW(0), 0);
    SendMessageW(b, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), 0);
    return b;
}

static void show(const char *tag, RECT r) { printf("%s=%ld,%ld,%ld,%ld\n", tag, r.left, r.top, r.right, r.bottom); }

static const struct { const char *name; DWORD style; } kinds[] = {
    {"push", BS_PUSHBUTTON}, {"defpush", BS_DEFPUSHBUTTON}, {"check", BS_AUTOCHECKBOX},
    {"radio", BS_AUTORADIOBUTTON}, {"3state", BS_3STATE}, {"group", BS_GROUPBOX},
    {"split", BS_SPLITBUTTON}, {"defsplit", BS_DEFSPLITBUTTON}, {"link", BS_COMMANDLINK},
    {"deflink", BS_DEFCOMMANDLINK}, {"pushlike", BS_AUTOCHECKBOX | BS_PUSHLIKE},
    {"owner", BS_OWNERDRAW}, {"icon", BS_PUSHBUTTON | BS_ICON},
};
#define NKINDS (sizeof(kinds) / sizeof(kinds[0]))

static void defaults(void)
{
    for (int i = 0; i < (int)NKINDS; i++) {
        HWND b = make(L"Hello", kinds[i].style, 150, 40);
        RECT r = {-1, -2, -3, -4};
        LRESULT ret = SendMessageW(b, BCM_GETTEXTMARGIN, 0, (LPARAM)&r);
        printf("%s get ret=%lld ", kinds[i].name, (long long)ret); show("rect", r);
        RECT r2 = {7, 7, 7, 7};
        ret = SendMessageW(b, BCM_GETTEXTMARGIN, 5, (LPARAM)&r2);
        printf("%s get wparam5 ret=%lld ", kinds[i].name, (long long)ret); show("rect", r2);
        SetLastError(0);
        ret = SendMessageW(b, BCM_GETTEXTMARGIN, 0, 0);
        printf("%s get null ret=%lld\n", kinds[i].name, (long long)ret);
        SetLastError(0);
        ret = SendMessageW(b, BCM_SETTEXTMARGIN, 0, 0);
        printf("%s set null ret=%lld\n", kinds[i].name, (long long)ret);
        RECT s = {3, 5, 11, 13};
        ret = SendMessageW(b, BCM_SETTEXTMARGIN, 0, (LPARAM)&s);
        RECT g = {0};
        LRESULT ret2 = SendMessageW(b, BCM_GETTEXTMARGIN, 0, (LPARAM)&g);
        printf("%s set 3,5,11,13 ret=%lld get ret=%lld ", kinds[i].name, (long long)ret, (long long)ret2); show("rect", g);
        RECT n = {-4, -6, 0, 100000};
        ret = SendMessageW(b, BCM_SETTEXTMARGIN, 9, (LPARAM)&n);
        memset(&g, 0, sizeof g);
        ret2 = SendMessageW(b, BCM_GETTEXTMARGIN, 0, (LPARAM)&g);
        printf("%s set -4,-6,0,100000 wparam9 ret=%lld get ret=%lld ", kinds[i].name, (long long)ret, (long long)ret2); show("rect", g);
        /* margins survive a text change, a style change, a size change */
        SetWindowTextW(b, L"Other");
        SetWindowPos(b, 0, 0, 0, 200, 60, SWP_NOMOVE | SWP_NOZORDER);
        memset(&g, 0, sizeof g);
        SendMessageW(b, BCM_GETTEXTMARGIN, 0, (LPARAM)&g);
        printf("%s after text and size change ", kinds[i].name); show("rect", g);
        DestroyWindow(b);
    }
}

static void ideal_of(const char *tag, HWND b, int w, int h)
{
    SIZE sz = {w, h};
    LRESULT ret = SendMessageW(b, BCM_GETIDEALSIZE, 0, (LPARAM)&sz);
    printf("%s ideal(%d,%d) ret=%lld size=%ld,%ld\n", tag, w, h, (long long)ret, sz.cx, sz.cy);
}

static HIMAGELIST image_list(void)
{
    HIMAGELIST il = ImageList_Create(16, 16, ILC_COLOR32, 1, 1);
    HDC dc = GetDC(0);
    HBITMAP bmp = CreateCompatibleBitmap(dc, 16, 16);
    HDC mem = CreateCompatibleDC(dc);
    SelectObject(mem, bmp);
    RECT all = {0, 0, 16, 16};
    HBRUSH red = CreateSolidBrush(RGB(255, 0, 0));
    FillRect(mem, &all, red);
    DeleteDC(mem);
    ReleaseDC(0, dc);
    ImageList_Add(il, bmp, 0);
    return il;
}

static void ideal(void)
{
    static const RECT sets[] = {{0, 0, 0, 0}, {10, 20, 30, 40}, {-5, 0, 0, 0}, {10, 0, 0, 0}, {0, 10, 0, 0}, {0, 0, 10, 0}, {0, 0, 0, 10}, {50, 50, 50, 50}};
    static const struct { const char *name; const wchar_t *text; DWORD style; int image; int w; } cases[] = {
        {"push-text", L"Hello", BS_PUSHBUTTON, 0, 0},
        {"push-2lines", L"Hello\nWorld", BS_PUSHBUTTON, 0, 0},
        {"push-wrap60", L"Hello wide world of text", BS_PUSHBUTTON | BS_MULTILINE, 0, 60},
        {"push-image", L"Hello", BS_PUSHBUTTON, 1, 0},
        {"check", L"Hello", BS_AUTOCHECKBOX, 0, 0},
        {"radio", L"Hello", BS_AUTORADIOBUTTON, 0, 0},
        {"group", L"Hello", BS_GROUPBOX, 0, 0},
        {"split", L"Hello", BS_SPLITBUTTON, 0, 0},
        {"link", L"Hello", BS_COMMANDLINK, 0, 0},
        {"notext", L"", BS_PUSHBUTTON, 0, 0},
    };
    for (int c = 0; c < (int)(sizeof cases / sizeof cases[0]); c++) {
        HWND b = make(cases[c].text, cases[c].style, 150, 40);
        if (cases[c].image) {
            BUTTON_IMAGELIST bi = {image_list(), {0, 0, 0, 0}, BUTTON_IMAGELIST_ALIGN_LEFT};
            SendMessageW(b, BCM_SETIMAGELIST, 0, (LPARAM)&bi);
        }
        for (int s = 0; s < (int)(sizeof sets / sizeof sets[0]); s++) {
            RECT r = sets[s];
            if (s > 0) SendMessageW(b, BCM_SETTEXTMARGIN, 0, (LPARAM)&r);
            char tag[80];
            sprintf(tag, "%s margins=%ld,%ld,%ld,%ld", cases[c].name, r.left, r.top, r.right, r.bottom);
            ideal_of(tag, b, cases[c].w, 0);
        }
        DestroyWindow(b);
    }
}

static HBITMAP g_bits;
static unsigned *g_px;

static int g_mode; /* 0 WM_PRINTCLIENT, 1 the screen, 2 PrintWindow */

static void render(HWND b, int w, int h)
{
    HDC dc = GetDC(0);
    BITMAPINFO bi = {{sizeof(BITMAPINFOHEADER), w, -h, 1, 32, BI_RGB}};
    HDC mem = CreateCompatibleDC(dc);
    g_bits = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&g_px, 0, 0);
    HGDIOBJ old = SelectObject(mem, g_bits);
    for (int i = 0; i < w * h; i++) g_px[i] = 0x00FFFFFF;
    if (g_mode == 0) SendMessageW(b, WM_PRINTCLIENT, (WPARAM)mem, PRF_CLIENT | PRF_ERASEBKGND);
    else if (g_mode == 2) PrintWindow(b, mem, 1 | 2);
    else {
        POINT o = {0, 0};
        ClientToScreen(b, &o);
        RedrawWindow(b, 0, 0, RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN);
        Sleep(60);
        BitBlt(mem, 0, 0, w, h, dc, o.x, o.y, SRCCOPY);
    }
    SelectObject(mem, old);
    DeleteDC(mem);
    ReleaseDC(0, dc);
}

static void place_of(const char *tag, HWND b, int w, int h)
{
    SetWindowTextW(b, L"");
    render(b, w, h);
    unsigned *empty = (unsigned *)malloc((size_t)w * h * 4);
    memcpy(empty, g_px, (size_t)w * h * 4);
    DeleteObject(g_bits);
    SetWindowTextW(b, L"Hello");
    render(b, w, h);
    int l = w, t = h, r = -1, bt = -1;
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++)
            if ((g_px[y * w + x] ^ empty[y * w + x]) & 0xFFFFFF) {
                if (x < l) l = x;
                if (x > r) r = x;
                if (y < t) t = y;
                if (y > bt) bt = y;
            }
    printf("%s ink=%d,%d,%d,%d\n", tag, l, t, r + 1, bt + 1);
    free(empty);
    DeleteObject(g_bits);
}

static void place(void)
{
    static const RECT sets[] = {{0, 0, 0, 0}, {5, 10, 20, 30}, {30, 0, 0, 0}, {0, 20, 0, 0}, {0, 0, 30, 0}, {0, 0, 0, 20}};
    static const struct { const char *name; DWORD style; } hs[] = {{"left", BS_LEFT}, {"center", BS_CENTER}, {"right", BS_RIGHT}};
    static const struct { const char *name; DWORD style; } vs[] = {{"top", BS_TOP}, {"vcenter", BS_VCENTER}, {"bottom", BS_BOTTOM}};
    static const struct { const char *name; DWORD style; } kinds2[] = {{"push", BS_PUSHBUTTON}, {"check", BS_AUTOCHECKBOX}, {"radio", BS_AUTORADIOBUTTON}, {"pushlike", BS_AUTOCHECKBOX | BS_PUSHLIKE}, {"split", BS_SPLITBUTTON}, {"link", BS_COMMANDLINK}};
    for (int k = 0; k < 6; k++)
        for (int hi = 0; hi < 3; hi++)
            for (int vi = 0; vi < 3; vi++) {
                HWND b = make(L"Hello", kinds2[k].style | hs[hi].style | vs[vi].style, 200, 80);
                for (int s = 0; s < 6; s++) {
                    RECT r = sets[s];
                    SendMessageW(b, BCM_SETTEXTMARGIN, 0, (LPARAM)&r);
                    RECT cl;
                    GetClientRect(b, &cl);
                    char tag[120];
                    sprintf(tag, "%s %s %s client=%ldx%ld margins=%ld,%ld,%ld,%ld", kinds2[k].name, hs[hi].name, vs[vi].name, cl.right, cl.bottom, r.left, r.top, r.right, r.bottom);
                    place_of(tag, b, cl.right, cl.bottom);
                }
                DestroyWindow(b);
            }
}

/* The same with the screen and PrintWindow, with an image list, and a
 * wrapped label (the margins narrowing the room). */
static void place2(void)
{
    static const RECT sets[] = {{0, 0, 0, 0}, {30, 0, 0, 0}, {0, 20, 0, 0}, {0, 0, 30, 0}, {0, 0, 0, 20}, {40, 0, 40, 0}};
    SetWindowPos(g_top, HWND_TOPMOST, 0, 0, 500, 400, SWP_SHOWWINDOW);
    for (int mode = 0; mode < 3; mode++)
        for (int variant = 0; variant < 4; variant++) {
            g_mode = mode;
            static const DWORD styles[] = {BS_PUSHBUTTON | BS_LEFT | BS_TOP, BS_PUSHBUTTON, BS_PUSHBUTTON | BS_MULTILINE, BS_AUTOCHECKBOX | BS_MULTILINE};
            static const char *names[] = {"push-left-top", "push-center", "push-multiline", "check-multiline"};
            HWND b = make(L"Hello", styles[variant], 100, 80);
            for (int s = 0; s < 6; s++) {
                RECT r = sets[s];
                SendMessageW(b, BCM_SETTEXTMARGIN, 0, (LPARAM)&r);
                char tag[120];
                sprintf(tag, "mode%d %s margins=%ld,%ld,%ld,%ld", mode, names[variant], r.left, r.top, r.right, r.bottom);
                if (variant >= 2) {
                    /* a long label: the ink of "Hello wide world of text" wrapped in the room */
                    SetWindowTextW(b, L"Hello wide world of text");
                    render(b, 100, 80);
                    int l = 100, t = 80, rr = -1, bt = -1;
                    for (int y = 0; y < 80; y++)
                        for (int x = 0; x < 100; x++)
                            if ((g_px[y * 100 + x] & 0xFFFFFF) < 0x606060) {
                                if (x < l) l = x;
                                if (x > rr) rr = x;
                                if (y < t) t = y;
                                if (y > bt) bt = y;
                            }
                    printf("%s dark=%d,%d,%d,%d\n", tag, l, t, rr + 1, bt + 1);
                    DeleteObject(g_bits);
                    SetWindowTextW(b, L"Hello");
                } else
                    place_of(tag, b, 100, 80);
            }
            DestroyWindow(b);
        }
    g_mode = 0;
}

static void dpi(void)
{
    typedef UINT (WINAPI *GetDpiForWindowFn)(HWND);
    GetDpiForWindowFn fn = (GetDpiForWindowFn)GetProcAddress(GetModuleHandleW(L"user32"), "GetDpiForWindow");
    HWND b = make(L"Hello", BS_PUSHBUTTON, 150, 40);
    printf("window dpi=%u\n", fn ? fn(b) : 0);
    DestroyWindow(b);
}

int main(int argc, char **argv)
{
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&icc);
    setvbuf(stdout, 0, _IONBF, 0);
    g_top = CreateWindowExW(0, L"STATIC", L"top", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 500, 400, 0, 0, GetModuleHandleW(0), 0);
    printf("ptr=%d\n", (int)sizeof(void *));
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "defaults")) defaults();
        else if (!strcmp(argv[i], "ideal")) ideal();
        else if (!strcmp(argv[i], "place")) place();
        else if (!strcmp(argv[i], "place2")) place2();
        else if (!strcmp(argv[i], "dpi")) dpi();
    }
    return 0;
}
