/* SetWindowPlacement of a window that is normal, maximized, minimized or
 * hidden, for #3020 (Audacity 4, shown maximized, was moved off the
 * screen's corner by the SetWindowPlacement Qt does next).
 *
 *   cl /nologo /W3 place3020.c user32.lib
 *   place3020.exe > place3020.txt
 *
 * No manifest. Each line: the state the window was in, the show command and
 * the flags given with a new normal place (300 120 700 420; it was made at
 * 100 100, 500 x 300), what the call answered; then where the window is
 * ("max" for the place it has when maximized), its states, what
 * GetWindowPlacement says, and where SW_RESTORE and then SW_SHOWNORMAL put
 * it. */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>

static RECT maximized;

static void spin(void) {
    MSG msg;
    while (PeekMessageA(&msg, 0, 0, 0, PM_REMOVE))
        DispatchMessageA(&msg);
}

static void place(const char *what, HWND hwnd) {
    RECT r;
    GetWindowRect(hwnd, &r);
    if (EqualRect(&r, &maximized))
        printf(" %s max", what);
    else if (IsIconic(hwnd))
        printf(" %s icon", what);
    else
        printf(" %s %ld,%ld,%ld,%ld", what, r.left, r.top, r.right, r.bottom);
}

static HWND make(int state) {
    static const int first[] = {SW_SHOWNORMAL, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, -1};
    HWND hwnd = CreateWindowExA(0, "Place3020", "", WS_OVERLAPPEDWINDOW | (state == 5 ? WS_MAXIMIZE : 0), 100, 100, 500, 300, 0, 0, GetModuleHandleA(0), 0);
    if (state < 3)
        ShowWindow(hwnd, first[state]);
    if (state == 4) { /* minimized from maximized */
        ShowWindow(hwnd, SW_SHOWMAXIMIZED);
        ShowWindow(hwnd, SW_MINIMIZE);
    }
    spin();
    return hwnd;
}

int main(void) {
    static const char *states[] = {"normal", "maximized", "minimized", "hidden", "minimized-from-max", "hidden-max"};
    static const int shows[] = {SW_HIDE, SW_SHOWNORMAL, SW_SHOWMINIMIZED, SW_SHOWMAXIMIZED, SW_SHOWNOACTIVATE, SW_SHOW, SW_MINIMIZE, SW_SHOWNA, SW_RESTORE};
    WNDCLASSA wc = {0};
    HWND hwnd;
    int state, i, flags;

    wc.lpfnWndProc = DefWindowProcA;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "Place3020";
    RegisterClassA(&wc);
    hwnd = make(1);
    GetWindowRect(hwnd, &maximized);
    DestroyWindow(hwnd);
    for (state = 0; state < 6; state++)
        for (i = 0; i < 9; i++)
            for (flags = 0; flags <= 2; flags += 2) {
                WINDOWPLACEMENT p = {sizeof p}, q = {sizeof q};
                BOOL ok;
                hwnd = make(state);
                p.flags = flags;
                p.showCmd = shows[i];
                p.ptMinPosition.x = p.ptMinPosition.y = p.ptMaxPosition.x = p.ptMaxPosition.y = -1;
                SetRect(&p.rcNormalPosition, 300, 120, 700, 420);
                ok = SetWindowPlacement(hwnd, &p);
                spin();
                printf("%s show %d flags %d: %d", states[state], shows[i], flags, ok);
                place("at", hwnd);
                printf(" visible %d iconic %d zoomed %d", IsWindowVisible(hwnd), IsIconic(hwnd), IsZoomed(hwnd));
                GetWindowPlacement(hwnd, &q);
                printf(" placement %u flags %u normal %ld,%ld,%ld,%ld", q.showCmd, q.flags, q.rcNormalPosition.left, q.rcNormalPosition.top,
                       q.rcNormalPosition.right, q.rcNormalPosition.bottom);
                ShowWindow(hwnd, SW_RESTORE);
                spin();
                place("restored", hwnd);
                ShowWindow(hwnd, SW_SHOWNORMAL);
                spin();
                place("normal", hwnd);
                printf("\n");
                DestroyWindow(hwnd);
            }
    return 0;
}
