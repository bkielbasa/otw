/* What of the foreground a program just started has (#2516): which window is
 * the foreground one after a program the foreground process started shows a
 * window, takes it away again and shows another, with another process's
 * window (X) active before; and when the user meanwhile clicks or types.
 *
 * launchfg2516.exe            process P, "the shell": window S, runs the cases
 * launchfg2516.exe x NAME     a process with one window, titled NAME
 * launchfg2516.exe l N HOW    a launcher: starts "b N", then exits or waits
 * launchfg2516.exe b N        the program: does what P posts to its window
 *                             "ctl N" (a message-only one)
 *
 * The user's part is SendInput (clicks and keys). The foreground lock
 * timeout is left as it is, and printed. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CLASS "lf2516"
#define CTL "lf2516ctl"
enum { SHOW_D = WM_APP + 1, DESTROY_D, HIDE_D, SHOW_M, SHOW_M_SETFG, SHOW_N, QUIT, CHILD };

static char exe[MAX_PATH];
static HWND d, m, n;

static HANDLE run(const char *args);

static LRESULT CALLBACK plain(HWND w, UINT msg, WPARAM wp, LPARAM lp) { return DefWindowProcA(w, msg, wp, lp); }

static HWND make(const char *title, int x, int y) {
    return CreateWindowExA(0, CLASS, title, WS_OVERLAPPEDWINDOW, x, y, 300, 200, NULL, NULL, GetModuleHandleA(NULL), NULL);
}

static LRESULT CALLBACK ctl(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case SHOW_D: d = make("D", 500, 60); ShowWindow(d, SW_SHOW); return 0;
    case DESTROY_D: DestroyWindow(d); return 0;
    case HIDE_D: ShowWindow(d, SW_HIDE); return 0;
    case SHOW_M: m = make("M", 500, 300); ShowWindow(m, SW_SHOW); return 0;
    case SHOW_M_SETFG: {
        m = make("M", 500, 300);
        ShowWindow(m, SW_SHOWNOACTIVATE);
        printf("    SetForegroundWindow(M)=%d\n", SetForegroundWindow(m));
        fflush(stdout);
        return 0;
    }
    case SHOW_N: n = make("N", 700, 300); ShowWindow(n, SW_SHOW); return 0;
    case QUIT: PostQuitMessage(0); return 0;
    case CHILD: {
        char args[32];
        sprintf(args, "b %d", (int)wp);
        WaitForInputIdle(run(args), 10000);
        return 0;
    }
    }
    return DefWindowProcA(w, msg, wp, lp);
}

static void classes(void) {
    WNDCLASSA c = { 0 };
    c.hInstance = GetModuleHandleA(NULL);
    c.hCursor = LoadCursor(NULL, IDC_ARROW);
    c.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    c.lpfnWndProc = plain; c.lpszClassName = CLASS; RegisterClassA(&c);
    c.lpfnWndProc = ctl; c.lpszClassName = CTL; RegisterClassA(&c);
}

static void loop(void) {
    MSG msg;
    while (GetMessageA(&msg, NULL, 0, 0) > 0) { TranslateMessage(&msg); DispatchMessageA(&msg); }
}

static void settle(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    for (;;) {
        MSG msg;
        DWORD now = GetTickCount();
        while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageA(&msg);
        if ((int)(end - now) <= 0) return;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
    }
}

static HANDLE run(const char *args) {
    char line[MAX_PATH + 100];
    STARTUPINFOA si = { sizeof si };
    PROCESS_INFORMATION pi;
    sprintf(line, "\"%s\" %s", exe, args);
    if (!CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) { printf("CreateProcess %lu\n", GetLastError()); return NULL; }
    CloseHandle(pi.hThread);
    return pi.hProcess;
}

static void name(HWND w, char *out) {
    char cls[64] = "", title[64] = "";
    out[0] = 0;
    if (!w) { strcpy(out, "none"); return; }
    GetClassNameA(w, cls, sizeof cls);
    GetWindowTextA(w, title, sizeof title);
    if (strcmp(cls, CLASS) == 0) strcpy(out, title); else sprintf(out, "(%s)", cls);
}

static BOOL CALLBACK order(HWND w, LPARAM lp) {
    char cls[64] = "", title[64];
    GetClassNameA(w, cls, sizeof cls);
    if (strcmp(cls, CLASS) == 0 && IsWindowVisible(w)) { name(w, title); strcat((char *)lp, title); strcat((char *)lp, " "); }
    return TRUE;
}

static void look(const char *what) {
    char fg[80], z[300] = "";
    settle(500);
    name(GetForegroundWindow(), fg);
    EnumWindows(order, (LPARAM)z);
    printf("  %-22s fg=%s [ %s]\n", what, fg, z);
    fflush(stdout);
}

static void click(HWND w) {
    RECT r;
    INPUT in[3] = { 0 };
    int sw = GetSystemMetrics(SM_CXSCREEN), sh = GetSystemMetrics(SM_CYSCREEN), i;
    GetWindowRect(w, &r);
    for (i = 0; i < 3; i++) in[i].type = INPUT_MOUSE;
    in[0].mi.dx = (r.left + 120) * 65536 / sw + 1;
    in[0].mi.dy = (r.top + 100) * 65536 / sh + 1;
    in[0].mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[2].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(3, in, sizeof in[0]);
}

static void key(void) {
    INPUT in[2] = { 0 };
    in[0].type = in[1].type = INPUT_KEYBOARD;
    in[0].ki.wVk = in[1].ki.wVk = 'K';
    in[1].ki.dwFlags = KEYEVENTF_KEYUP;
    SendInput(2, in, sizeof in[0]);
}

static HWND wait_ctl(int id) {
    char title[32];
    int i;
    sprintf(title, "ctl %d", id);
    for (i = 0; i < 200; i++) {
        HWND w = FindWindowExA(HWND_MESSAGE, NULL, CTL, title);
        if (w) return w;
        settle(50);
    }
    printf("no %s\n", title);
    return NULL;
}

/* What each case does: letters, in order.
 *  s the shell's window S hidden (the launcher closes)   S S on show again
 *  d B shows D   x D destroyed   h D hidden   m B shows M   f M shown
 *  unactivated, then SetForegroundWindow   n B shows N
 *  c the user clicks X   k the user presses K   C the user clicks D
 *  l 12 seconds go by   y the background process Y shows its window
 *  b B starts a child, which shows M from then on   q B ends */
static const struct { const char *name, *how, *steps; } cases[] = {
    { "first", "exit", "sdxm" },
    { "first-l-waits", "wait", "sdxm" },
    { "first-hidden", "exit", "sdhm" },
    { "first-s-kept", "exit", "dxm" },
    { "first-setfg", "exit", "sdxf" },
    { "first-late", "exit", "sdxlm" },
    { "click-x-after-d", "exit", "sdxcm" },
    { "click-x-setfg", "exit", "sdxcf" },
    { "key-in-x-after-d", "exit", "sdxkm" },
    { "click-d", "exit", "sdCxm" },
    { "key-in-d", "exit", "sdkxm" },
    { "click-x-before-d", "exit", "scd" },
    { "key-in-x-before-d", "exit", "skd" },
    { "s-hidden-only", "exit", "sm" },
    { "twice", "exit", "sdxmcn" },
    { "again-no-input", "exit", "sdxmSn" },
    { "unrelated", "exit", "sy" },
    /* The second run: what the right to come back comes from and ends with. */
    { "used-by-user", "exit", "sdcCxm" },
    { "gone-in-background", "exit", "sdcxm" },
    { "s-clicked-after-d", "exit", "sdxSm" },
    { "child", "exit", "sdxbm" },
    { "child-parent-gone", "exit", "sdxbqm" },
    { "child-before-d-goes", "exit", "sdbxm" },
    { "child-key-in-x", "exit", "sdxkbm" },
    { "child-key-in-x-after", "exit", "sdxbkm" },
};

static void run_case(int id, HWND s, HWND x, HWND y) {
    char args[64];
    const char *p;
    HWND c, b, child = NULL;
    HANDLE l;
    printf("%s (l %s)\n", cases[id].name, cases[id].how);
    d = NULL;
    ShowWindow(s, SW_SHOW);
    click(x); settle(300);
    click(s); look("setup");
    sprintf(args, "l %d %s", id, cases[id].how);
    l = run(args);
    b = c = wait_ctl(id);
    settle(500);
    look("started");
    for (p = cases[id].steps; *p; p++) {
        switch (*p) {
        case 's': ShowWindow(s, SW_HIDE); look("S hidden"); break;
        case 'S': ShowWindow(s, SW_SHOW); click(s); look("S clicked"); break;
        case 'd': PostMessageA(c, SHOW_D, 0, 0); look("D shown"); break;
        case 'x': PostMessageA(b, DESTROY_D, 0, 0); look("D destroyed"); break;
        case 'b': PostMessageA(b, CHILD, id + 100, 0); c = child = wait_ctl(id + 100); look("child started"); break;
        case 'q': PostMessageA(b, QUIT, 0, 0); look("B ended"); break;
        case 'h': PostMessageA(c, HIDE_D, 0, 0); look("D hidden"); break;
        case 'm': PostMessageA(c, SHOW_M, 0, 0); look("M shown"); break;
        case 'f': PostMessageA(c, SHOW_M_SETFG, 0, 0); look("M SetForegroundWindow"); break;
        case 'n': PostMessageA(c, SHOW_N, 0, 0); look("N shown"); break;
        case 'c': click(x); look("X clicked"); break;
        case 'C': click(FindWindowA(CLASS, "D")); look("D clicked"); break;
        case 'k': key(); look("K pressed"); break;
        case 'l': settle(12000); look("12 s later"); break;
        case 'y': PostMessageA(y, SHOW_M, 0, 0); look("Y's M shown"); break;
        }
    }
    PostMessageA(b, QUIT, 0, 0);
    if (child) PostMessageA(child, QUIT, 0, 0);
    if (l) { WaitForSingleObject(l, 5000); CloseHandle(l); }
    settle(500);
}

int main(int argc, char **argv) {
    HWND s, x = NULL, y;
    DWORD timeout = 0;
    int i;
    GetModuleFileNameA(NULL, exe, sizeof exe);
    classes();
    if (argc > 2 && !strcmp(argv[1], "x")) {
        ShowWindow(make(argv[2], 60, 300), SW_SHOW);
        loop();
        return 0;
    }
    if (argc > 3 && !strcmp(argv[1], "l")) {
        char args[32];
        HANDLE b;
        sprintf(args, "b %s", argv[2]);
        b = run(args);
        WaitForInputIdle(b, 10000);
        if (!strcmp(argv[3], "wait")) WaitForSingleObject(b, INFINITE);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[1], "b")) {
        char title[32];
        sprintf(title, "ctl %s", argv[2]);
        CreateWindowExA(0, CTL, title, 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, GetModuleHandleA(NULL), NULL);
        loop();
        return 0;
    }
    SystemParametersInfoA(SPI_GETFOREGROUNDLOCKTIMEOUT, 0, &timeout, 0);
    printf("foreground lock timeout %#lx\n", timeout);
    s = make("S", 60, 60);
    ShowWindow(s, SW_SHOW);
    run("x X");
    run("b 999");
    for (i = 0; i < 100 && !x; i++) { settle(50); x = FindWindowA(CLASS, "X"); }
    y = wait_ctl(999);
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) run_case(i, s, x, y);
    PostMessageA(y, QUIT, 0, 0);
    PostMessageA(x, WM_QUIT, 0, 0);
    { DWORD tid = GetWindowThreadProcessId(x, NULL); PostThreadMessageA(tid, WM_QUIT, 0, 0); }
    return 0;
}
