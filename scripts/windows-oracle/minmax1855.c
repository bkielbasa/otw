/* minmax1855: what a minimized window answers (#1855).
 *
 * A top-level window is maximized (or left normal) and minimized by each
 * of ShowWindow's minimizing commands; its style bits, IsIconic, IsZoomed,
 * IsWindowVisible, GetWindowPlacement's flags and showCmd are printed,
 * then it is restored by each restoring command (ShowWindow's, OpenIcon,
 * WM_SYSCOMMAND SC_RESTORE) and the same printed again, with whether its
 * window rect is the maximized one. A child of a minimized window: its
 * IsWindowVisible.
 *
 * Build: cl /nologo /W3 /MT minmax1855.c user32.lib
 */
#include <windows.h>
#include <stdio.h>

#pragma comment(lib, "user32.lib")

static RECT maxrect;

static void pump(void)
{
    MSG msg;
    while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE))
        DispatchMessageA(&msg);
}

static void state(const char *label, HWND w)
{
    WINDOWPLACEMENT wp;
    RECT r;
    LONG style = GetWindowLongA(w, GWL_STYLE);
    ZeroMemory(&wp, sizeof wp);
    wp.length = sizeof wp;
    GetWindowPlacement(w, &wp);
    GetWindowRect(w, &r);
    printf("%s vis=%d min=%d max=%d iconic=%d zoomed=%d visible=%d flags=%u show=%u atmax=%d\n", label,
           (style & WS_VISIBLE) ? 1 : 0, (style & WS_MINIMIZE) ? 1 : 0, (style & WS_MAXIMIZE) ? 1 : 0,
           IsIconic(w) ? 1 : 0, IsZoomed(w) ? 1 : 0, IsWindowVisible(w) ? 1 : 0, wp.flags, wp.showCmd,
           EqualRect(&r, &maxrect) ? 1 : 0);
}

static const struct { int cmd; const char *name; } mins[] = {
    {SW_MINIMIZE, "minimize"},
    {SW_SHOWMINIMIZED, "showminimized"},
    {SW_SHOWMINNOACTIVE, "showminnoactive"},
    {SW_FORCEMINIMIZE, "forceminimize"},
};

/* -1: OpenIcon; -2: WM_SYSCOMMAND SC_RESTORE. */
static const struct { int cmd; const char *name; } restores[] = {
    {SW_RESTORE, "restore"},
    {SW_SHOWNORMAL, "shownormal"},
    {SW_SHOW, "show"},
    {SW_SHOWNA, "showna"},
    {SW_SHOWNOACTIVATE, "shownoactivate"},
    {-1, "openicon"},
    {-2, "screstore"},
};

int main(void)
{
    WNDCLASSA wc;
    HWND w, other, child;
    int from, m, r;
    char label[128];
    ZeroMemory(&wc, sizeof wc);
    wc.lpfnWndProc = DefWindowProcA;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "minmax1855";
    RegisterClassA(&wc);
    other = CreateWindowA("minmax1855", "o", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 300, 10, 200, 100, NULL, NULL, wc.hInstance, NULL);
    w = CreateWindowA("minmax1855", "w", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 10, 10, 200, 100, NULL, NULL, wc.hInstance, NULL);
    child = CreateWindowA("STATIC", "c", WS_CHILD | WS_VISIBLE, 0, 0, 20, 20, w, NULL, wc.hInstance, NULL);
    pump();
    ShowWindow(w, SW_SHOWMAXIMIZED);
    pump();
    GetWindowRect(w, &maxrect);
    state("start-max", w);
    ShowWindow(w, SW_SHOWNORMAL);
    pump();
    state("start-normal", w);
    for (from = 0; from < 2; from++) {
        for (m = 0; m < 4; m++) {
            for (r = 0; r < 7; r++) {
                SetForegroundWindow(w);
                ShowWindow(w, SW_SHOWNORMAL);
                if (from)
                    ShowWindow(w, SW_SHOWMAXIMIZED);
                pump();
                ShowWindow(w, mins[m].cmd);
                pump();
                if (r == 0) {
                    sprintf(label, "%s-%s", from ? "max" : "normal", mins[m].name);
                    state(label, w);
                    printf("%s child-visible=%d\n", label, IsWindowVisible(child) ? 1 : 0);
                }
                if (restores[r].cmd == -1)
                    OpenIcon(w);
                else if (restores[r].cmd == -2)
                    SendMessageA(w, WM_SYSCOMMAND, SC_RESTORE, 0);
                else
                    ShowWindow(w, restores[r].cmd);
                pump();
                sprintf(label, "%s-%s-%s", from ? "max" : "normal", mins[m].name, restores[r].name);
                state(label, w);
            }
        }
    }
    /* Hidden while minimized from maximized, then shown. */
    ShowWindow(w, SW_SHOWNORMAL);
    ShowWindow(w, SW_SHOWMAXIMIZED);
    ShowWindow(w, SW_MINIMIZE);
    ShowWindow(w, SW_HIDE);
    pump();
    state("max-min-hide", w);
    ShowWindow(w, SW_SHOW);
    pump();
    state("max-min-hide-show", w);
    DestroyWindow(w);
    DestroyWindow(other);
    return 0;
}
