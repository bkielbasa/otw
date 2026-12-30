/* zoom2891: what WM_WINDOWPOSCHANGING and WM_WINDOWPOSCHANGED say of a
 * top-level window that is maximized, minimized and restored (#2891).
 *
 * GDK (GTK 3) learns that its window is maximized from the
 * SWP_STATECHANGED (0x8000) in WM_WINDOWPOSCHANGED. A WS_OVERLAPPEDWINDOW
 * window is taken through ShowWindow's commands and WM_SYSCOMMAND's, as
 * the active window, behind another one and before it was ever shown;
 * each message prints its flags, whether hwndInsertAfter is NULL, and
 * what IsZoomed and IsIconic answer while it is handled. Then a maximized
 * window is moved and sized by SetWindowPos, and one whose least width is
 * wider than the screen is maximized.
 *
 * Build: cl /nologo /W3 /MT zoom2891.c user32.lib
 */
#include <windows.h>
#include <stdio.h>

#pragma comment(lib, "user32.lib")

static int log_on, wide;

static LRESULT CALLBACK proc(HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    if (log_on && (m == WM_WINDOWPOSCHANGING || m == WM_WINDOWPOSCHANGED)) {
        WINDOWPOS *p = (WINDOWPOS *)lp;
        printf("  %s flags=%04x after=%d zoomed=%d iconic=%d\n", m == WM_WINDOWPOSCHANGING ? "changing" : "changed",
               p->flags, p->hwndInsertAfter != NULL, IsZoomed(w) ? 1 : 0, IsIconic(w) ? 1 : 0);
    }
    if (log_on && m == WM_SIZE)
        printf("  size %u\n", (unsigned)wp);
    if (m == WM_GETMINMAXINFO && wide)
        ((MINMAXINFO *)lp)->ptMinTrackSize.x = GetSystemMetrics(SM_CXSCREEN) + 300;
    return DefWindowProcA(w, m, wp, lp);
}

static void pump(void)
{
    MSG msg;
    while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE))
        DispatchMessageA(&msg);
}

static HWND make(void)
{
    return CreateWindowExA(0, "zoom2891", "w", WS_OVERLAPPEDWINDOW, 100, 100, 400, 300, NULL, NULL, GetModuleHandleA(NULL), NULL);
}

static void state(HWND w)
{
    printf("  now zoomed=%d iconic=%d\n", IsZoomed(w) ? 1 : 0, IsIconic(w) ? 1 : 0);
    pump();
}

static void show(HWND w, int cmd)
{
    printf(" ShowWindow %d\n", cmd);
    log_on = 1;
    ShowWindow(w, cmd);
    log_on = 0;
    state(w);
}

static void sys(HWND w, unsigned cmd)
{
    printf(" WM_SYSCOMMAND %04x\n", cmd);
    log_on = 1;
    SendMessageA(w, WM_SYSCOMMAND, cmd, 0);
    log_on = 0;
    state(w);
}

static void place(HWND w, const char *what, int x, int y, int cx, int cy, UINT flags)
{
    RECT r;
    printf(" SetWindowPos %s\n", what);
    log_on = 1;
    SetWindowPos(w, NULL, x, y, cx, cy, flags);
    log_on = 0;
    GetWindowRect(w, &r);
    printf("  rect as asked: position %d size %d\n", r.left == x && r.top == y, r.right - r.left == cx && r.bottom - r.top == cy);
    state(w);
}

static void through(HWND w)
{
    static const int cmds[] = { 3, 3, 9, 3, 1, 6, 9, 2, 1, 7, 4, 3, 6, 9, 6, 1 };
    int i;
    for (i = 0; i < (int)(sizeof cmds / sizeof *cmds); i++)
        show(w, cmds[i]);
}

int main(void)
{
    WNDCLASSA wc;
    HWND w, other;
    ZeroMemory(&wc, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "zoom2891";
    RegisterClassA(&wc);

    /* (The process's first ShowWindow may be told what STARTUPINFO says.) */
    other = make();
    ShowWindow(other, SW_SHOWNORMAL);
    ShowWindow(other, SW_SHOWNORMAL);
    pump();

    w = make();
    ShowWindow(w, SW_SHOWNORMAL);
    SetForegroundWindow(w);
    pump();
    printf("active\n");
    through(w);

    printf("syscommand\n");
    sys(w, SC_MAXIMIZE);
    sys(w, SC_RESTORE);
    sys(w, SC_MINIMIZE);
    sys(w, SC_RESTORE);

    printf("behind\n");
    SetForegroundWindow(other);
    SetActiveWindow(other);
    pump();
    show(w, 3);
    SetForegroundWindow(other);
    SetActiveWindow(other);
    pump();
    show(w, 9);

    printf("placed while maximized\n");
    show(w, 3);
    place(w, "moved and sized", 16, 62, 600, 400, SWP_NOACTIVATE | SWP_NOZORDER);
    show(w, 9);
    DestroyWindow(w);

    printf("never shown\n");
    w = make();
    show(w, 3);
    show(w, 9);
    DestroyWindow(w);

    printf("wider than the screen\n");
    wide = 1;
    w = make();
    show(w, 1);
    show(w, 3);
    show(w, 9);
    DestroyWindow(w);
    return 0;
}
