/* The desktop's Z order across processes (#1858, #1859): where
 * SetWindowPos(HWND_BOTTOM) and SetWindowPos(hwnd, another process's window)
 * put a window, with and without the foreground, and what WindowFromPoint
 * answers over another process's windows (a child, a window region, a
 * layered WS_EX_TRANSPARENT window).
 *
 *   cl /nologo /W3 zorder1858.c user32.lib gdi32.lib
 *   zorder1858.exe          (process A; it starts itself as `b` for B)
 *
 * One line per case: its name, the Z order of the probe's windows from the
 * top (`*` the foreground window), and for WindowFromPoint the point and
 * the window it gave. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define CMD_ALLOW (WM_APP + 1)
#define CMD_FOREGROUND (WM_APP + 2)

static HWND known[16];
static const char *names[16];
static int count;

static void know(HWND hwnd, const char *name)
{
    known[count] = hwnd;
    names[count] = name;
    count++;
}

static const char *label(HWND hwnd)
{
    static char other[32];
    int i;
    if (!hwnd)
        return "0";
    for (i = 0; i < count; i++)
        if (known[i] == hwnd)
            return names[i];
    sprintf(other, "other");
    return other;
}

static void zorder(const char *name)
{
    HWND w = GetTopWindow(NULL), fg = GetForegroundWindow();
    int i;
    printf("%s [", name);
    for (; w; w = GetWindow(w, GW_HWNDNEXT))
        for (i = 0; i < count; i++)
            if (known[i] == w)
                printf(" %s%s", w == fg ? "*" : "", names[i]);
    printf(" ] fg=%s\n", label(fg));
    fflush(stdout);
}

static void from_point(const char *name, int x, int y)
{
    POINT p = { x, y };
    printf("%s (%d,%d) -> %s\n", name, x, y, label(WindowFromPoint(p)));
    fflush(stdout);
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == CMD_ALLOW)
        return AllowSetForegroundWindow((DWORD)wp);
    if (msg == CMD_FOREGROUND)
        return SetForegroundWindow((HWND)lp);
    if (msg == WM_DESTROY && GetWindowLongPtrW(hwnd, GWLP_USERDATA))
        PostQuitMessage(0);
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static HWND window(const wchar_t *title, DWORD ex, int x, int y)
{
    HWND hwnd = CreateWindowExW(ex, L"Zorder1858", title, WS_OVERLAPPEDWINDOW, x, y, 400, 300, 0, 0, GetModuleHandleW(0), 0);
    ShowWindow(hwnd, SW_SHOW);
    UpdateWindow(hwnd);
    return hwnd;
}

static void pump(void)
{
    MSG m;
    DWORD until = GetTickCount() + 200;
    while (GetTickCount() < until) {
        while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        Sleep(10);
    }
}

/* Process B: B1 (with a child button at 250,150 of its client area), B2
 * (a window region of 0,0-100,100) and B3 (layered, WS_EX_TRANSPARENT). */
static int process_b(void)
{
    HWND b1, b2, b3;
    MSG m;
    HANDLE ready = OpenEventW(EVENT_MODIFY_STATE, FALSE, L"zorder1858-ready");
    b1 = window(L"B1", 0, 200, 200);
    SetWindowLongPtrW(b1, GWLP_USERDATA, 1);
    CreateWindowExW(0, L"BUTTON", L"B1c", WS_CHILD | WS_VISIBLE, 250, 150, 100, 40, b1, 0, GetModuleHandleW(0), 0);
    b2 = window(L"B2", 0, 250, 250);
    SetWindowRgn(b2, CreateRectRgn(0, 0, 100, 100), TRUE);
    b3 = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT, L"Zorder1858", L"B3", WS_POPUP, 300, 120, 200, 60, 0, 0, GetModuleHandleW(0), 0);
    SetLayeredWindowAttributes(b3, 0, 255, LWA_ALPHA);
    ShowWindow(b3, SW_SHOWNOACTIVATE);
    SetForegroundWindow(b2);
    SetEvent(ready);
    while (GetMessageW(&m, 0, 0, 0) > 0) {
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
    return 0;
}

int main(int argc, char **argv)
{
    WNDCLASSW wc = { 0 };
    STARTUPINFOA si = { sizeof si };
    PROCESS_INFORMATION pi;
    char path[MAX_PATH], command[MAX_PATH + 16];
    HANDLE ready;
    HWND a1, a2, b1, b2, b3, b1c;
    RECT r;
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"Zorder1858";
    RegisterClassW(&wc);
    if (argc == 2 && !strcmp(argv[1], "b"))
        return process_b();

    a1 = window(L"A1", 0, 100, 100);
    a2 = window(L"A2", 0, 150, 150);
    know(a1, "A1");
    know(a2, "A2");
    printf("start fg-a2=%d\n", SetForegroundWindow(a2));
    ready = CreateEventW(0, TRUE, FALSE, L"zorder1858-ready");
    GetModuleFileNameA(0, path, MAX_PATH);
    sprintf(command, "\"%s\" b", path);
    if (!CreateProcessA(0, command, 0, 0, FALSE, 0, 0, 0, &si, &pi)) {
        printf("CreateProcess failed %lu\n", GetLastError());
        return 1;
    }
    WaitForSingleObject(ready, 10000);
    pump();
    b1 = FindWindowW(L"Zorder1858", L"B1");
    b2 = FindWindowW(L"Zorder1858", L"B2");
    b3 = FindWindowW(L"Zorder1858", L"B3");
    b1c = FindWindowExW(b1, 0, L"BUTTON", 0);
    know(b1, "B1");
    know(b2, "B2");
    know(b3, "B3");
    know(b1c, "B1c");
    zorder("setup");
    GetWindowRect(b1c, &r);
    printf("B1c at %ld,%ld-%ld,%ld\n", r.left, r.top, r.right, r.bottom);

    /* WindowFromPoint over B's windows (#1859). */
    from_point("wfp-b2-in-region", 260, 260);
    from_point("wfp-b2-out-of-region-on-b1", 580, 480);
    from_point("wfp-b2-out-of-region-on-b1-child", (r.left + r.right) / 2, (r.top + r.bottom) / 2);
    from_point("wfp-b3-transparent-on-a2", 400, 170);
    from_point("wfp-a1-only", 120, 120);
    EnableWindow(b1c, FALSE);
    from_point("wfp-b1-disabled-child", (r.left + r.right) / 2, (r.top + r.bottom) / 2);
    EnableWindow(b1c, TRUE);

    /* A has not the foreground (B took it). */
    SetWindowPos(a2, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    zorder("bg-a2-bottom");
    SetWindowPos(a1, b2, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    zorder("bg-a1-after-b2");
    SetWindowPos(a2, b1, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    zorder("bg-a2-after-b1");
    SetWindowPos(a2, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    zorder("bg-a2-top");
    SetWindowPos(a1, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    zorder("bg-a1-bottom");

    /* A takes the foreground (B allows it). */
    printf("allow=%d\n", (int)SendMessageW(b1, CMD_ALLOW, GetCurrentProcessId(), 0));
    printf("fg-a2=%d\n", SetForegroundWindow(a2));
    pump();
    zorder("fg-a2");
    SetWindowPos(a2, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    pump();
    zorder("fg-a2-bottom");
    printf("active=%s\n", label(GetActiveWindow()));
    SetActiveWindow(a1);
    pump();
    zorder("fg-a1-activated");
    SetWindowPos(a1, b1, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    pump();
    zorder("fg-a1-after-b1");
    SetWindowPos(a2, b3, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    pump();
    zorder("fg-a2-after-b3");
    SetWindowPos(a1, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    pump();
    zorder("fg-a1-top");
    /* B is clicked to the front again; is A2, put at the bottom, still there? */
    SetWindowPos(a2, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    SendMessageW(b1, CMD_FOREGROUND, 0, (LPARAM)b1);
    pump();
    zorder("b1-foreground");
    printf("allow=%d\n", (int)SendMessageW(b1, CMD_ALLOW, GetCurrentProcessId(), 0));
    SetForegroundWindow(a1);
    pump();
    zorder("fg-a1-again");

    PostMessageW(b1, WM_CLOSE, 0, 0);
    WaitForSingleObject(pi.hProcess, 5000);
    DestroyWindow(a1);
    DestroyWindow(a2);
    return 0;
}
