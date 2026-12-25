/* cursor2010: GetClipCursor and WindowFromPhysicalPoint, as winit's
 * programs (ArtCraft's Craft programs, #2010) call them on each click.
 * Prints the cursor's confinement rectangle with nothing confining it,
 * after ClipCursor of a small rectangle and after ClipCursor(NULL), what
 * GetClipCursor(NULL) answers, the virtual screen's metrics, and
 * WindowFromPhysicalPoint next to WindowFromPoint over a window of its
 * own and over no window of it. */
#include <windows.h>
#include <stdio.h>

static void clip(const char *what) {
    RECT r = {-7, -7, -7, -7};
    BOOL ok;
    SetLastError(0xDEAD);
    ok = GetClipCursor(&r);
    printf("GetClipCursor %s ret=%d err=%lu rect=%ld,%ld,%ld,%ld\n", what, ok, GetLastError(), r.left, r.top, r.right, r.bottom);
}

int main(void) {
    RECT box = {10, 20, 110, 220};
    HWND w;
    POINT p;
    MSG m;
    SetProcessDPIAware();
    printf("virtual %d,%d %dx%d screen %dx%d\n", GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN),
           GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN), GetSystemMetrics(SM_CXSCREEN),
           GetSystemMetrics(SM_CYSCREEN));
    clip("unconfined");
    __try {
        BOOL ok;
        SetLastError(0xDEAD);
        ok = GetClipCursor(NULL);
        printf("GetClipCursor NULL ret=%d err=%lu\n", ok, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("GetClipCursor NULL exception %08lx\n", GetExceptionCode());
    }
    printf("ClipCursor small ret=%d\n", ClipCursor(&box));
    clip("small");
    printf("ClipCursor NULL ret=%d\n", ClipCursor(NULL));
    clip("freed");

    w = CreateWindowExW(WS_EX_TOPMOST, L"STATIC", L"cursor2010", WS_POPUP | WS_VISIBLE, 200, 200, 300, 200, NULL, NULL, NULL, NULL);
    SetWindowPos(w, HWND_TOPMOST, 200, 200, 300, 200, SWP_SHOWWINDOW);
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
    p.x = 250; p.y = 250;
    printf("over own: physical=%s point=%s\n", WindowFromPhysicalPoint(p) == w ? "own" : "other",
           WindowFromPoint(p) == w ? "own" : "other");
    printf("over own same=%d\n", WindowFromPhysicalPoint(p) == WindowFromPoint(p));
    p.x = 5; p.y = 5;
    printf("elsewhere: physical=%s point=%s same=%d\n", WindowFromPhysicalPoint(p) == w ? "own" : "other",
           WindowFromPoint(p) == w ? "own" : "other", WindowFromPhysicalPoint(p) == WindowFromPoint(p));
    p.x = -100000; p.y = -100000;
    printf("off screen: physical=%p point=%p\n", (void *)WindowFromPhysicalPoint(p), (void *)WindowFromPoint(p));
    DestroyWindow(w);
    return 0;
}
