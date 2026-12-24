/* WindowFromDC of each kind of DC (#1851's chain: Qt's OpenGL setup asks
 * for the window of the DC it got from GetDC and gives up on NULL).
 *
 * Each line: a case, then which window WindowFromDC named (the window,
 * its parent, the desktop, null, other) and the last error.
 *
 * cl /nologo /W3 /MT wfdc1851.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")

static HWND top, child, owndc, classdc;

static const char *name(HWND w)
{
    if (w == NULL) return "null";
    if (w == top) return "top";
    if (w == child) return "child";
    if (w == owndc) return "owndc";
    if (w == classdc) return "classdc";
    if (w == GetDesktopWindow()) return "desktop";
    return "other";
}

static void say(const char *label, HDC dc)
{
    SetLastError(0xdead);
    HWND w = WindowFromDC(dc);
    printf("wfdc-%s window=%s gle=%lu\n", label, name(w), GetLastError());
}

static int painted;

static LRESULT CALLBACK proc(HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    if (m == WM_PAINT && w == top && !painted) {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(w, &ps);
        say("beginpaint", dc);
        EndPaint(w, &ps);
        say("after-endpaint", dc);
        painted = 1;
        return 0;
    }
    return DefWindowProcA(w, m, wp, lp);
}

static ATOM klass(const char *n, UINT style)
{
    WNDCLASSA wc = {0};
    wc.style = style;
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = n;
    return RegisterClassA(&wc);
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    klass("wfdc", 0);
    klass("wfdcown", CS_OWNDC);
    klass("wfdcclass", CS_CLASSDC);
    top = CreateWindowExA(0, "wfdc", "t", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 10, 10, 200, 150, NULL, NULL, NULL, NULL);
    child = CreateWindowExA(0, "wfdc", "c", WS_CHILD | WS_VISIBLE, 5, 5, 50, 40, top, NULL, NULL, NULL);
    owndc = CreateWindowExA(0, "wfdcown", "o", WS_OVERLAPPEDWINDOW, 10, 10, 200, 150, NULL, NULL, NULL, NULL);
    classdc = CreateWindowExA(0, "wfdcclass", "k", WS_OVERLAPPEDWINDOW, 10, 10, 200, 150, NULL, NULL, NULL, NULL);
    printf("wfdc-made %d\n", top && child && owndc && classdc);

    HDC dc = GetDC(top);
    say("getdc", dc);
    ReleaseDC(top, dc);
    say("after-releasedc", dc);
    dc = GetWindowDC(top);
    say("getwindowdc", dc);
    ReleaseDC(top, dc);
    dc = GetDCEx(top, NULL, DCX_WINDOW | DCX_CACHE);
    say("getdcex-window", dc);
    ReleaseDC(top, dc);
    dc = GetDCEx(child, NULL, DCX_PARENTCLIP);
    say("getdcex-child-parentclip", dc);
    ReleaseDC(child, dc);
    dc = GetDC(child);
    say("getdc-child", dc);
    ReleaseDC(child, dc);
    dc = GetDC(owndc);
    say("getdc-owndc", dc);
    ReleaseDC(owndc, dc);
    say("owndc-after-releasedc", dc);
    dc = GetDC(classdc);
    say("getdc-classdc", dc);
    ReleaseDC(classdc, dc);
    dc = GetDC(NULL);
    say("getdc-null", dc);
    ReleaseDC(NULL, dc);
    dc = GetWindowDC(NULL);
    say("getwindowdc-null", dc);
    ReleaseDC(NULL, dc);
    dc = CreateCompatibleDC(NULL);
    say("compatible", dc);
    DeleteDC(dc);
    dc = CreateDCA("DISPLAY", NULL, NULL, NULL);
    say("createdc-display", dc);
    DeleteDC(dc);
    say("null", NULL);
    say("bad", (HDC)(ULONG_PTR)0x12345678);

    InvalidateRect(top, NULL, TRUE);
    MSG m;
    DWORD until = GetTickCount() + 3000;
    while (!painted && GetTickCount() < until) {
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE))
            DispatchMessageA(&m);
        Sleep(10);
    }
    printf("wfdc-painted %d\n", painted);

    dc = GetDC(top);
    DestroyWindow(top);
    say("after-destroywindow", dc);
    printf("end\n");
    return 0;
}
