/* What Windows answers for #2042 (KeePassXC's SetWindowDisplayAffinity)
 * and #2074 (DWMWA_EXTENDED_FRAME_BOUNDS, which Qt 6 takes the invisible
 * sizing border from).
 *
 *   cl /nologo /W3 wda2042.c user32.lib gdi32.lib dwmapi.lib
 *   wda2042.exe > wda2042.txt        (x86 and x64)
 *   wda2042.exe b > wda2042b.txt     (round b: more values, the order of
 *                                     the checks, more frames, the edges)
 *   wda2042.exe other                (the window of another process)
 *   wda2042.exe get HWND             (GetWindowDisplayAffinity from here)
 *
 * No manifest. Part "wda": Set/GetWindowDisplayAffinity of each value on
 * a top-level window (hidden and shown), a child, an owned popup, a
 * message-only window, a layered window, another process's window and
 * handles that are no window; what Get reports after each Set, and what a
 * BitBlt of the screen copies from the window's middle under each value.
 * Part "frame": GetWindowRect, the client area and
 * DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS) of windows of each
 * kind of frame, maximized, minimized, hidden and child, unaware and per
 * monitor aware; then the attribute's size checks. */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <dwmapi.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef WDA_EXCLUDEFROMCAPTURE
#define WDA_EXCLUDEFROMCAPTURE 0x11
#endif

static HINSTANCE inst;
static int custom_nc;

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
    if (msg == WM_NCCALCSIZE && wp && custom_nc == 1)
        return 0;
    if (msg == WM_NCCALCSIZE && wp && custom_nc == 2) {
        /* the sides and bottom of the standard frame, the top the client's */
        RECT *r = &((NCCALCSIZE_PARAMS *)lp)->rgrc[0];
        r->left += 8;
        r->right -= 8;
        r->bottom -= 8;
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static void reg(const char *name, COLORREF color) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = inst;
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    wc.hbrBackground = CreateSolidBrush(color);
    wc.lpszClassName = name;
    RegisterClassA(&wc);
}

/* ---- display affinity ---- */

static void get(const char *what, HWND hwnd) {
    DWORD value = 0x77777777;
    BOOL ret;
    SetLastError(0xDEAD);
    ret = GetWindowDisplayAffinity(hwnd, &value);
    printf("  %s get: ret %d err %lu value %#lx\n", what, ret, GetLastError(), value);
}

static void set(const char *what, HWND hwnd, DWORD value) {
    BOOL ret;
    SetLastError(0xDEAD);
    ret = SetWindowDisplayAffinity(hwnd, value);
    printf("  %s set %#lx: ret %d err %lu\n", what, value, ret, GetLastError());
    get(what, hwnd);
}

static const DWORD values[] = {0, 1, 0x11, 0, 2, 0x10, 0x12, 3, 0xFFFFFFFF, 0x11, 1, 0};

static void each_value(const char *what, HWND hwnd) {
    int i;
    get(what, hwnd);
    for (i = 0; i < sizeof values / sizeof values[0]; i++)
        set(what, hwnd, values[i]);
}

/* The screen's colour at the window's middle, as BitBlt copies it. */
static void capture(const char *what, HWND hwnd) {
    RECT r;
    HDC screen = GetDC(0), mem = CreateCompatibleDC(screen);
    BITMAPINFO bi = {0};
    unsigned *bits;
    HBITMAP bmp;
    int x, y, n = 0;
    unsigned long sr = 0, sg = 0, sb = 0;
    GetWindowRect(hwnd, &r);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 8;
    bi.bmiHeader.biHeight = -8;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bmp = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    SelectObject(mem, bmp);
    BitBlt(mem, 0, 0, 8, 8, screen, (r.left + r.right) / 2 - 4, (r.top + r.bottom) / 2 - 4, SRCCOPY);
    GdiFlush();
    for (y = 0; y < 8; y++)
        for (x = 0; x < 8; x++, n++) {
            unsigned p = bits[y * 8 + x];
            sr += (p >> 16) & 255;
            sg += (p >> 8) & 255;
            sb += p & 255;
        }
    printf("  %s screen at the middle: rgb %lu %lu %lu\n", what, sr / n, sg / n, sb / n);
    DeleteDC(mem);
    DeleteObject(bmp);
    ReleaseDC(0, screen);
}

static void capture_after(HWND hwnd, DWORD value, const char *what) {
    SetWindowDisplayAffinity(hwnd, value);
    RedrawWindow(hwnd, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_UPDATENOW);
    DwmFlush();
    spin(400);
    capture(what, hwnd);
}

static void other_process(const char *self) {
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    char cmd[MAX_PATH + 32];
    HWND other = 0;
    int i;
    sprintf(cmd, "\"%s\" other", self);
    if (!CreateProcessA(0, cmd, 0, 0, TRUE, 0, 0, 0, &si, &pi)) {
        printf("  other: CreateProcess failed %lu\n", GetLastError());
        return;
    }
    WaitForInputIdle(pi.hProcess, 5000);
    for (i = 0; i < 100 && !other; i++) {
        other = FindWindowA("Wda2042Other", "other");
        if (!other)
            Sleep(50);
    }
    printf("other process's window: %s\n", other ? "found" : "not found");
    if (other) {
        get("other", other);
        set("other", other, 1);
        set("other", other, 0x11);
        set("other", other, 0);
        PostMessageA(other, WM_CLOSE, 0, 0);
    }
    WaitForSingleObject(pi.hProcess, 5000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

static void get_from_other(const char *self, HWND hwnd) {
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    char cmd[MAX_PATH + 48];
    fflush(stdout);
    sprintf(cmd, "\"%s\" get %llu", self, (unsigned long long)(ULONG_PTR)hwnd);
    if (!CreateProcessA(0, cmd, 0, 0, TRUE, 0, 0, 0, &si, &pi))
        return;
    WaitForSingleObject(pi.hProcess, 10000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

static void affinity(const char *self) {
    HWND top, child, owned, msg_only, layered, gone;
    DWORD value = 0;
    BOOL ret;
    printf("== wda\n");
    top = CreateWindowExA(0, "Wda2042", "top", WS_OVERLAPPEDWINDOW, 100, 100, 300, 200, 0, 0, inst, 0);
    printf("top-level window, hidden:\n");
    each_value("hidden", top);
    ShowWindow(top, SW_SHOWNORMAL);
    UpdateWindow(top);
    printf("top-level window, shown:\n");
    each_value("shown", top);

    child = CreateWindowExA(0, "Wda2042", "child", WS_CHILD | WS_VISIBLE, 10, 10, 50, 50, top, 0, inst, 0);
    printf("child window:\n");
    get("child", child);
    set("child", child, 1);
    set("child", child, 0x11);
    set("child", child, 0);

    owned = CreateWindowExA(0, "Wda2042", "owned", WS_POPUP | WS_CAPTION | WS_VISIBLE, 150, 150, 100, 80, top, 0, inst, 0);
    printf("owned popup:\n");
    set("owned", owned, 0x11);
    set("owned", owned, 0);

    msg_only = CreateWindowExA(0, "Wda2042", "message", 0, 0, 0, 10, 10, HWND_MESSAGE, 0, inst, 0);
    printf("message-only window:\n");
    set("message", msg_only, 0x11);
    set("message", msg_only, 0);

    layered = CreateWindowExA(WS_EX_LAYERED, "Wda2042", "layered", WS_POPUP | WS_VISIBLE, 400, 100, 100, 80, 0, 0, inst, 0);
    SetLayeredWindowAttributes(layered, 0, 255, LWA_ALPHA);
    printf("layered window:\n");
    set("layered", layered, 0x11);
    set("layered", layered, 0);

    printf("the desktop window:\n");
    set("desktop", GetDesktopWindow(), 1);
    printf("no window:\n");
    set("null", 0, 1);
    get("null", 0);
    set("bogus", (HWND)(ULONG_PTR)0x12340, 1);
    gone = CreateWindowExA(0, "Wda2042", "gone", WS_OVERLAPPEDWINDOW, 0, 0, 50, 50, 0, 0, inst, 0);
    DestroyWindow(gone);
    set("destroyed", gone, 1);
    printf("Get with a null pointer:\n");
    __try {
        SetLastError(0xDEAD);
        ret = GetWindowDisplayAffinity(top, 0);
        printf("  null pointer get: ret %d err %lu\n", ret, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("  null pointer get: exception %#lx\n", GetExceptionCode());
    }
    (void)value;

    other_process(self);

    printf("Get from another process (this one's window set to 0x11):\n");
    SetWindowDisplayAffinity(top, 0x11);
    get_from_other(self, top);
    SetWindowDisplayAffinity(top, 0);

    printf("BitBlt of the screen (window background red, behind it the desktop):\n");
    SetWindowPos(top, HWND_TOPMOST, 100, 100, 300, 200, SWP_SHOWWINDOW);
    SetForegroundWindow(top);
    capture_after(top, 0, "none");
    capture_after(top, 1, "monitor");
    capture_after(top, 0x11, "exclude");
    capture_after(top, 0, "none again");
    ShowWindow(top, SW_HIDE);
    DwmFlush();
    spin(400);
    capture("hidden (the backdrop)", top);
    DestroyWindow(layered);
    DestroyWindow(owned);
    DestroyWindow(top);
}

/* ---- extended frame bounds ---- */

static void bounds_line(HWND hwnd) {
    RECT r;
    HRESULT hr;
    memset(&r, 0x77, sizeof r);
    hr = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &r, sizeof r);
    printf("  bounds: hr %#lx %ld,%ld-%ld,%ld\n", (unsigned long)hr, r.left, r.top, r.right, r.bottom);
}

static void frame_report(const char *name, HWND hwnd) {
    RECT w, c;
    POINT a = {0, 0};
    WINDOWPLACEMENT wp = {sizeof wp};
    UINT (WINAPI *dpi_for)(HWND) = (void *)GetProcAddress(GetModuleHandleA("user32.dll"), "GetDpiForWindow");
    GetWindowRect(hwnd, &w);
    GetClientRect(hwnd, &c);
    ClientToScreen(hwnd, &a);
    GetWindowPlacement(hwnd, &wp);
    printf("%s: style %#lx ex %#lx dpi %u show %u\n", name, (unsigned long)GetWindowLongA(hwnd, GWL_STYLE),
           (unsigned long)GetWindowLongA(hwnd, GWL_EXSTYLE), dpi_for ? dpi_for(hwnd) : 0, wp.showCmd);
    printf("  window: %ld,%ld-%ld,%ld\n", w.left, w.top, w.right, w.bottom);
    printf("  client: %ld,%ld-%ld,%ld\n", a.x, a.y, a.x + c.right, a.y + c.bottom);
    bounds_line(hwnd);
}

struct kind {
    const char *name;
    DWORD style, ex;
    int show; /* ShowWindow's command; -1: never shown */
    int nc;
};

static const struct kind kinds[] = {
    {"overlapped", WS_OVERLAPPEDWINDOW, 0, SW_SHOWNORMAL, 0},
    {"overlapped hidden", WS_OVERLAPPEDWINDOW, 0, -1, 0},
    {"caption fixed", WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU, 0, SW_SHOWNORMAL, 0},
    {"dialog frame", WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME, WS_EX_DLGMODALFRAME, SW_SHOWNORMAL, 0},
    {"popup", WS_POPUP, 0, SW_SHOWNORMAL, 0},
    {"popup border", WS_POPUP | WS_BORDER, 0, SW_SHOWNORMAL, 0},
    {"popup thickframe", WS_POPUP | WS_THICKFRAME, 0, SW_SHOWNORMAL, 0},
    {"tool window", WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW, SW_SHOWNORMAL, 0},
    {"client edge", WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE, SW_SHOWNORMAL, 0},
    {"maximized", WS_OVERLAPPEDWINDOW, 0, SW_SHOWMAXIMIZED, 0},
    {"minimized", WS_OVERLAPPEDWINDOW, 0, SW_SHOWMINIMIZED, 0},
    {"custom nc", WS_OVERLAPPEDWINDOW, 0, SW_SHOWNORMAL, 1},
    {"custom nc maximized", WS_OVERLAPPEDWINDOW, 0, SW_SHOWMAXIMIZED, 1},
};

static void frames(const char *aware) {
    int i;
    for (i = 0; i < sizeof kinds / sizeof kinds[0]; i++) {
        const struct kind *k = &kinds[i];
        char name[96];
        HWND hwnd;
        custom_nc = k->nc;
        hwnd = CreateWindowExA(k->ex, "Wda2042", k->name, k->style, 120, 140, 400, 300, 0, 0, inst, 0);
        if (k->show >= 0)
            ShowWindow(hwnd, k->show);
        DwmFlush();
        spin(150);
        sprintf(name, "%s %s", aware, k->name);
        frame_report(name, hwnd);
        if (i == 0) {
            HWND child = CreateWindowExA(0, "Wda2042", "child", WS_CHILD | WS_VISIBLE | WS_OVERLAPPEDWINDOW, 20, 20, 150, 100, hwnd, 0, inst, 0);
            sprintf(name, "%s child with a frame", aware);
            frame_report(name, child);
            DestroyWindow(child);
            child = CreateWindowExA(0, "Wda2042", "child", WS_CHILD | WS_VISIBLE, 20, 20, 150, 100, hwnd, 0, inst, 0);
            sprintf(name, "%s plain child", aware);
            frame_report(name, child);
            DestroyWindow(child);
            ShowWindow(hwnd, SW_MINIMIZE);
            spin(150);
            sprintf(name, "%s overlapped minimized after", aware);
            frame_report(name, hwnd);
            ShowWindow(hwnd, SW_RESTORE);
            spin(150);
            sprintf(name, "%s overlapped restored", aware);
            frame_report(name, hwnd);
            SetWindowPos(hwnd, 0, -50, -60, 333, 222, SWP_NOZORDER);
            spin(50);
            sprintf(name, "%s overlapped moved", aware);
            frame_report(name, hwnd);
        }
        custom_nc = 0;
        DestroyWindow(hwnd);
    }
}

static void sizes(void) {
    static const DWORD each[] = {0, 8, 15, 16, 17, 20, 32, 4096};
    HWND hwnd = CreateWindowExA(0, "Wda2042", "sizes", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 120, 140, 400, 300, 0, 0, inst, 0);
    HWND child = CreateWindowExA(0, "Wda2042", "child", WS_CHILD | WS_VISIBLE, 20, 20, 150, 100, hwnd, 0, inst, 0);
    unsigned char buf[64];
    int i, j;
    HRESULT hr;
    printf("== sizes\n");
    spin(100);
    for (i = 0; i < sizeof each / sizeof each[0]; i++) {
        memset(buf, 0x77, sizeof buf);
        hr = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, buf, each[i] > sizeof buf ? sizeof buf : each[i]);
        if (each[i] > sizeof buf) {
            /* a large buffer of its own */
            unsigned char *big = malloc(each[i]);
            memset(big, 0x77, each[i]);
            hr = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, big, each[i]);
            memcpy(buf, big, sizeof buf);
            free(big);
        }
        printf("size %lu: hr %#lx bytes", each[i], (unsigned long)hr);
        for (j = 0; j < 24; j++)
            printf(" %02x", buf[j]);
        printf("\n");
    }
    hr = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, 0, 16);
    printf("null buffer: hr %#lx\n", (unsigned long)hr);
    memset(buf, 0x77, sizeof buf);
    hr = DwmGetWindowAttribute(0, DWMWA_EXTENDED_FRAME_BOUNDS, buf, 16);
    printf("null window: hr %#lx first %02x\n", (unsigned long)hr, buf[0]);
    hr = DwmGetWindowAttribute((HWND)(ULONG_PTR)0x12340, DWMWA_EXTENDED_FRAME_BOUNDS, buf, 16);
    printf("bogus window: hr %#lx first %02x\n", (unsigned long)hr, buf[0]);
    hr = DwmGetWindowAttribute(GetDesktopWindow(), DWMWA_EXTENDED_FRAME_BOUNDS, buf, 16);
    printf("desktop window: hr %#lx %ld,%ld-%ld,%ld\n", (unsigned long)hr, ((LONG *)buf)[0], ((LONG *)buf)[1], ((LONG *)buf)[2], ((LONG *)buf)[3]);
    memset(buf, 0x77, sizeof buf);
    hr = DwmGetWindowAttribute(child, DWMWA_EXTENDED_FRAME_BOUNDS, buf, 16);
    printf("child window: hr %#lx first %02x\n", (unsigned long)hr, buf[0]);
    for (i = 0; i < 4; i++) {
        static const DWORD attrs[] = {0, 40, 1000, 0xFFFFFFFF};
        memset(buf, 0x77, sizeof buf);
        hr = DwmGetWindowAttribute(hwnd, attrs[i], buf, 16);
        printf("attribute %lu: hr %#lx first %02x\n", attrs[i], (unsigned long)hr, buf[0]);
    }
    DestroyWindow(hwnd);
}

/* ---- round b: which values Set takes, the order of the attribute's
 * checks, more minimized and custom frames, the captured edges ---- */

static void row(const char *what, HWND hwnd) {
    RECT r;
    HDC screen = GetDC(0);
    HDC mem = CreateCompatibleDC(screen);
    BITMAPINFO bi = {0};
    unsigned *bits;
    HBITMAP bmp;
    int x, y;
    GetWindowRect(hwnd, &r);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 16;
    bi.bmiHeader.biHeight = -16;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bmp = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    SelectObject(mem, bmp);
    /* the window's top left corner, 4 pixels outside it to 12 inside */
    BitBlt(mem, 0, 0, 16, 16, screen, r.left - 4, r.top - 4, SRCCOPY);
    GdiFlush();
    printf("  %s corner (4 outside to 12 inside), r g b by brightness:\n", what);
    for (y = 0; y < 16; y++) {
        printf("    ");
        for (x = 0; x < 16; x++) {
            unsigned p = bits[y * 16 + x];
            printf("%c", (p & 0xFFFFFF) == 0 ? '#' : (p & 0xFFFFFF) == 0xFF0000 ? 'R' : (p & 0xFFFFFF) == 0x00FF00 ? 'G' : '.');
        }
        printf("\n");
    }
    DeleteDC(mem);
    DeleteObject(bmp);
    ReleaseDC(0, screen);
}

static void round_b(void) {
    static const DWORD more[] = {4, 5, 6, 7, 8, 9, 0xA, 0xB, 0xC, 0xD, 0xE, 0xF, 0x13, 0x14, 0x15, 0x18, 0x1F, 0x20,
                                 0x21, 0x22, 0x31, 0x40, 0x41, 0x42, 0x80, 0x100, 0x102, 0x111, 0x10000, 0x10002,
                                 0x80000000, 0x80000002, 0xFFFFFFFD, 0xFFFFFFFE};
    HWND top, child, hwnd;
    unsigned char buf[32];
    HRESULT hr;
    int i;
    printf("== b values\n");
    top = CreateWindowExA(0, "Wda2042", "top", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 300, 200, 0, 0, inst, 0);
    for (i = 0; i < sizeof more / sizeof more[0]; i++)
        set("value", top, more[i]);
    set("value", top, 0);
    printf("== b order\n");
    child = CreateWindowExA(0, "Wda2042", "child", WS_CHILD | WS_VISIBLE, 10, 10, 50, 50, top, 0, inst, 0);
    {
        static const struct { const char *what; int win; int null_buf; DWORD size; DWORD attr; } c[] = {
            {"null window size 8", 0, 0, 8, 9}, {"null window size 0", 0, 0, 0, 9}, {"null window null buffer", 0, 1, 16, 9},
            {"child size 8", 1, 0, 8, 9}, {"child size 0", 1, 0, 0, 9}, {"child null buffer", 1, 1, 16, 9},
            {"top null buffer size 8", 2, 1, 8, 9}, {"top null buffer size 0", 2, 1, 0, 9},
            {"null window attribute 1000", 0, 0, 16, 1000}, {"top attribute 1000 size 0", 2, 0, 0, 1000},
            {"null window caption buttons size 8", 0, 0, 8, 5}, {"child caption buttons", 1, 0, 16, 5},
        };
        for (i = 0; i < sizeof c / sizeof c[0]; i++) {
            HWND w = c[i].win == 0 ? 0 : c[i].win == 1 ? child : top;
            memset(buf, 0x77, sizeof buf);
            hr = DwmGetWindowAttribute(w, c[i].attr, c[i].null_buf ? 0 : buf, c[i].size);
            printf("%s: hr %#lx first %02x\n", c[i].what, (unsigned long)hr, buf[0]);
        }
    }
    printf("== b frames\n");
    {
        static const struct kind k[] = {
            {"popup thickframe minimized", WS_POPUP | WS_THICKFRAME, 0, SW_SHOWMINIMIZED, 0},
            {"tool window minimized", WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW, SW_SHOWMINIMIZED, 0},
            {"dialog frame minimized", WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME, WS_EX_DLGMODALFRAME, SW_SHOWMINIMIZED, 0},
            {"popup minimized", WS_POPUP, 0, SW_SHOWMINIMIZED, 0},
            {"client edge minimized", WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE, SW_SHOWMINIMIZED, 0},
            {"custom nc framechanged", WS_OVERLAPPEDWINDOW, 0, SW_SHOWNORMAL, 1},
            {"custom nc sides framechanged", WS_OVERLAPPEDWINDOW, 0, SW_SHOWNORMAL, 2},
            {"custom nc sides maximized", WS_OVERLAPPEDWINDOW, 0, SW_SHOWMAXIMIZED, 2},
        };
        for (i = 0; i < sizeof k / sizeof k[0]; i++) {
            custom_nc = k[i].nc;
            hwnd = CreateWindowExA(k[i].ex, "Wda2042", k[i].name, k[i].style, 120, 140, 400, 300, 0, 0, inst, 0);
            if (k[i].nc)
                SetWindowPos(hwnd, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
            ShowWindow(hwnd, k[i].show);
            DwmFlush();
            spin(150);
            frame_report(k[i].name, hwnd);
            custom_nc = 0;
            DestroyWindow(hwnd);
        }
    }
    printf("== b capture\n");
    SetWindowPos(top, HWND_TOPMOST, 100, 100, 300, 200, SWP_SHOWWINDOW);
    SetForegroundWindow(top);
    SetWindowDisplayAffinity(top, 0);
    DwmFlush();
    spin(400);
    row("none", top);
    SetWindowDisplayAffinity(top, 1);
    DwmFlush();
    spin(400);
    row("monitor", top);
    SetWindowDisplayAffinity(top, 0x11);
    DwmFlush();
    spin(400);
    row("exclude", top);
    {
        /* another window over part of an excluded one */
        HWND over = CreateWindowExA(WS_EX_TOPMOST, "Wda2042Over", "over", WS_POPUP | WS_VISIBLE, 104, 104, 4, 4, 0, 0, inst, 0);
        DwmFlush();
        spin(400);
        row("exclude, a green popup over 104,104-108,108", top);
        DestroyWindow(over);
    }
    DestroyWindow(top);
}

int main(int argc, char **argv) {
    DPI_AWARENESS_CONTEXT (WINAPI *set_ctx)(DPI_AWARENESS_CONTEXT);
    inst = GetModuleHandleA(0);
    setvbuf(stdout, 0, _IONBF, 0);
    if (argc > 1 && !strcmp(argv[1], "other")) {
        MSG msg;
        reg("Wda2042Other", RGB(0, 0, 255));
        ShowWindow(CreateWindowExA(0, "Wda2042Other", "other", WS_OVERLAPPEDWINDOW, 500, 300, 200, 150, 0, 0, inst, 0), SW_SHOWNOACTIVATE);
        SetTimer(0, 1, 20000, 0);
        while (GetMessageA(&msg, 0, 0, 0) > 0) {
            if (msg.message == WM_TIMER)
                break;
            DispatchMessageA(&msg);
            if (msg.message == WM_CLOSE)
                break;
        }
        return 0;
    }
    if (argc > 2 && !strcmp(argv[1], "get")) {
        get("from another process", (HWND)(ULONG_PTR)_strtoui64(argv[2], 0, 10));
        return 0;
    }
    printf("pointer size %u, system dpi %u\n", (unsigned)sizeof(void *), GetDeviceCaps(GetDC(0), LOGPIXELSX));
    reg("Wda2042", RGB(255, 0, 0));
    if (argc > 1 && !strcmp(argv[1], "b")) {
        reg("Wda2042Over", RGB(0, 255, 0));
        round_b();
        printf("done\n");
        return 0;
    }
    affinity(argv[0]);
    printf("== frame\n");
    frames("unaware");
    set_ctx = (void *)GetProcAddress(GetModuleHandleA("user32.dll"), "SetThreadDpiAwarenessContext");
    if (set_ctx && set_ctx(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2))
        frames("permonitor2");
    else
        printf("per-monitor awareness: not available\n");
    sizes();
    printf("done\n");
    return 0;
}
