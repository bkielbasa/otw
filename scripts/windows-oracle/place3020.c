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
 * it.
 *
 * Then, in lines that begin with "ask": what a window is said to be while
 * it handles the messages of being maximized (IsZoomed, WS_MAXIMIZE,
 * GetWindowPlacement's show command, GetWindowRect), and where a window
 * without a frame ends that answers WM_GETMINMAXINFO only once it is said
 * to be maximized, with its own place as ptMaxPosition, as Audacity 4 does. */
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

static int asking, answers;

static LRESULT CALLBACK asked(HWND hwnd, UINT message, WPARAM wp, LPARAM lp) {
    const char *name = message == WM_GETMINMAXINFO ? "minmaxinfo" : message == WM_WINDOWPOSCHANGING ? "changing" : message == WM_NCCALCSIZE ? "nccalcsize"
                     : message == WM_WINDOWPOSCHANGED ? "changed" : message == WM_SIZE ? "size" : 0;
    if (asking && name) {
        WINDOWPLACEMENT p = {sizeof p};
        RECT r;
        GetWindowPlacement(hwnd, &p);
        GetWindowRect(hwnd, &r);
        printf("ask   %s zoomed %d style %d iconic %d placement %u flags %u rect %ld,%ld,%ld,%ld\n", name, IsZoomed(hwnd),
               (GetWindowLongA(hwnd, GWL_STYLE) & WS_MAXIMIZE) != 0, IsIconic(hwnd), p.showCmd, p.flags, r.left, r.top, r.right, r.bottom);
        if (answers && message == WM_GETMINMAXINFO && p.showCmd == SW_SHOWMAXIMIZED) {
            MINMAXINFO *m = (MINMAXINFO *)lp;
            RECT work;
            SystemParametersInfoA(SPI_GETWORKAREA, 0, &work, 0);
            m->ptMaxSize.x = m->ptMinTrackSize.x = work.right - work.left;
            m->ptMaxSize.y = m->ptMinTrackSize.y = work.bottom - work.top;
            m->ptMaxPosition.x = r.left < 0 ? -r.left : r.left;
            m->ptMaxPosition.y = r.top < 0 ? -r.top : r.top;
            return 0;
        }
    }
    if (answers && message == WM_NCCALCSIZE)
        return 0;
    return DefWindowProcA(hwnd, message, wp, lp);
}

static void ask(const char *what, DWORD style, int first, int by_placement) {
    HWND hwnd = CreateWindowExA(0, "Ask3020", "", style, 40, 30, 500, 300, 0, 0, GetModuleHandleA(0), 0);
    WINDOWPLACEMENT p = {sizeof p};
    RECT r, work;
    if (first >= 0)
        ShowWindow(hwnd, first);
    spin();
    printf("ask %s answers %d\n", what, answers);
    asking = 1;
    if (by_placement) {
        p.showCmd = SW_SHOWMAXIMIZED;
        SetRect(&p.rcNormalPosition, 60, 50, 560, 350);
        SetWindowPlacement(hwnd, &p);
    } else
        ShowWindow(hwnd, SW_SHOWMAXIMIZED);
    asking = 0;
    spin();
    GetWindowRect(hwnd, &r);
    SystemParametersInfoA(SPI_GETWORKAREA, 0, &work, 0);
    printf("ask   ends at %ld,%ld,%ld,%ld work %ld,%ld,%ld,%ld frame %d\n", r.left, r.top, r.right, r.bottom, work.left, work.top, work.right, work.bottom,
           GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER));
    DestroyWindow(hwnd);
}

static void asks(void) {
    static const DWORD popup = WS_POPUP | WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
    for (answers = 0; answers < 2; answers++) {
        ask("overlapped normal", WS_OVERLAPPEDWINDOW, SW_SHOWNORMAL, 0);
        ask("overlapped hidden", WS_OVERLAPPEDWINDOW, -1, 0);
        ask("overlapped minimized", WS_OVERLAPPEDWINDOW, SW_SHOWMINIMIZED, 0);
        ask("overlapped placement", WS_OVERLAPPEDWINDOW, SW_SHOWNORMAL, 1);
        ask("popup normal", popup, SW_SHOWNORMAL, 0);
        ask("popup hidden", popup, -1, 0);
        ask("popup placement", popup, SW_SHOWNORMAL, 1);
    }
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
    wc.lpfnWndProc = asked;
    wc.lpszClassName = "Ask3020";
    RegisterClassA(&wc);
    asks();
    return 0;
}
