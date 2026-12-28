/* What of the foreground a program started from a console window has (#2552):
 * which window is the foreground one after a program in the console in the
 * foreground (or one it started) shows a window, and when the user meanwhile
 * clicks or types, or the console closes.
 *
 * confg2552.exe               process P, with window S, runs the cases
 * confg2552.exe c N           a console program, in a console
 * confg2552w.exe x NAME       a process with one window, titled NAME
 * confg2552w.exe b N          a window program
 *
 * confg2552w.exe is the same source for the window subsystem. "c" and "b" do
 * what P posts to their message-only window "ctl N". The user's part is
 * SendInput (clicks and keys). */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CLASS "cf2552"
#define CTL "cf2552ctl"
enum { SHOW_M = WM_APP + 1, START_B, START_C, CONSOLE, ATTACH, QUIT };

static char exe[MAX_PATH], exew[MAX_PATH];

static HANDLE run(const char *program, const char *args, DWORD flags) {
    char line[MAX_PATH + 100];
    STARTUPINFOA si = { sizeof si };
    PROCESS_INFORMATION pi;
    sprintf(line, "\"%s\" %s", program, args);
    if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, flags, NULL, NULL, &si, &pi)) { printf("CreateProcess %lu\n", GetLastError()); return NULL; }
    CloseHandle(pi.hThread);
    return pi.hProcess;
}

static LRESULT CALLBACK plain(HWND w, UINT msg, WPARAM wp, LPARAM lp) { return DefWindowProcA(w, msg, wp, lp); }

static HWND make(const char *title, int x, int y) {
    return CreateWindowExA(0, CLASS, title, WS_OVERLAPPEDWINDOW, x, y, 300, 200, NULL, NULL, GetModuleHandleA(NULL), NULL);
}

static LRESULT CALLBACK ctl(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    char args[32];
    switch (msg) {
    case SHOW_M: sprintf(args, "M%d", (int)wp); ShowWindow(make(args, 500, 300), SW_SHOW); return 0;
    case START_B: sprintf(args, "b %d", (int)wp); CloseHandle(run(exew, args, 0)); return 0;
    case START_C: sprintf(args, "c %d", (int)wp); CloseHandle(run(exe, args, 0)); return 0;
    case CONSOLE: return (LRESULT)GetConsoleWindow();
    case ATTACH: return AttachConsole((DWORD)wp);
    case QUIT: PostQuitMessage(0); return 0;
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

static HWND console;

static void look(const char *what) {
    char cls[64] = "", title[64] = "";
    HWND w;
    settle(500);
    w = GetForegroundWindow();
    if (w) GetClassNameA(w, cls, sizeof cls);
    if (strcmp(cls, CLASS) == 0) GetWindowTextA(w, title, sizeof title);
    else if (w && w == console) strcpy(title, "CONSOLE");
    else sprintf(title, "(%s)", cls);
    printf("  %-22s fg=%s\n", what, title);
    fflush(stdout);
}

static void click(HWND w) {
    RECT r;
    INPUT in[3] = { 0 };
    int sw = GetSystemMetrics(SM_CXSCREEN), sh = GetSystemMetrics(SM_CYSCREEN), i;
    GetWindowRect(w, &r);
    for (i = 0; i < 3; i++) in[i].type = INPUT_MOUSE;
    in[0].mi.dx = (r.left + 120) * 65536 / sw + 1;
    in[0].mi.dy = (r.top + 15) * 65536 / sh + 1;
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

/* What each case does, in order; C is the program in a console of its own,
 * whose window has the foreground at the start (without "w").
 *  b the last program started so far starts window program B
 *  n C starts console program N in its console   q the program before the
 *  last one started ends   a background process Y attaches to the console,
 *  and is the last one   m the last program shows its window M
 *  c the user clicks X   k the user presses K   C the user clicks the console
 *  B the first program starts another window program   p the program before
 *  the last one shows its window M1
 *  w P's window S has the foreground, and P is the first program */
static const struct { const char *name, *steps; } cases[] = {
    { "child", "bm" },
    { "self", "m" },
    { "nested", "nbm" },
    { "nested-ended", "nbqm" },
    { "nested-self", "nm" },
    { "key-in-console", "bkm" },
    { "self-key-in-console", "km" },
    { "click-x", "bcm" },
    { "key-in-x", "bckm" },
    { "started-behind-x", "cbm" },
    { "self-behind-x", "cm" },
    { "console-gone", "bqm" },
    { "console-gone-key", "bqkm" },
    { "attached", "am" },
    { "two-after", "bmBm" },
    { "two-before", "bBpm" },
    { "click-x-and-back", "bcCm" },
    { "self-click-x-and-back", "cCm" },
    { "window-child", "wbm" },
    { "window-key-in-s", "wbkm" },
};

static void run_case(int id, HWND s, HWND x) {
    char args[32];
    const char *p;
    HWND all[5], last = NULL, before = NULL;
    int count = 0, i, next = 1000 + id * 10;
    BOOL windowed = cases[id].steps[0] == 'w';
    printf("%s\n", cases[id].name);
    console = NULL;
    ShowWindow(s, windowed ? SW_SHOW : SW_HIDE);
    click(x); settle(300);
    if (windowed) {
        click(s);
    } else {
        sprintf(args, "c %d", next);
        CloseHandle(run(exe, args, CREATE_NEW_CONSOLE));
        all[count++] = last = wait_ctl(next++);
        settle(1000);
        console = (HWND)SendMessageA(last, CONSOLE, 0, 0);
        /* (Clear of X.) */
        SetWindowPos(console, NULL, 0, 0, 480, 400, SWP_NOZORDER | SWP_NOACTIVATE);
        if (GetForegroundWindow() != console) { printf("  (console clicked)\n"); click(console); }
    }
    look("setup");
    for (p = cases[id].steps; *p; p++) {
        switch (*p) {
        case 'w': break;
        case 'b':
        case 'n':
            before = last;
            if (last) PostMessageA(last, *p == 'b' ? START_B : START_C, next, 0);
            else { sprintf(args, "b %d", next); CloseHandle(run(exew, args, 0)); }
            all[count++] = last = wait_ctl(next++);
            look(*p == 'b' ? "B started" : "N started");
            break;
        case 'B':
            before = last;
            PostMessageA(all[0], START_B, next, 0);
            all[count++] = last = wait_ctl(next++);
            look("another B started");
            break;
        case 'p': PostMessageA(before, SHOW_M, 1, 0); look("M1 of the one before"); break;
        case 'C': click(console); look("console clicked"); break;
        case 'a': {
            DWORD pid = 0;
            GetWindowThreadProcessId(last, &pid);
            before = last;
            last = wait_ctl(999);
            printf("  AttachConsole=%d\n", (int)SendMessageA(last, ATTACH, pid, 0));
            look("Y attached");
            break;
        }
        case 'q': PostMessageA(before, QUIT, 0, 0); settle(1000); look("the one before ended"); break;
        case 'm':
            PostMessageA(last, SHOW_M, count, 0);
            sprintf(args, "M%d shown", count);
            look(args);
            break;
        case 'c': click(x); look("X clicked"); break;
        case 'k': key(); look("K pressed"); break;
        }
    }
    for (i = count; i-- > 0;) PostMessageA(all[i], QUIT, 0, 0);
    settle(1500);
}

int main(int argc, char **argv) {
    HWND s, x = NULL;
    DWORD timeout = 0;
    int i;
    char *end;
    GetModuleFileNameA(NULL, exe, sizeof exe);
    end = strrchr(exe, '\\') + 1;
    strcpy(end, "confg2552.exe");
    strcpy(exew, exe);
    strcpy(exew + (end - exe), "confg2552w.exe");
    classes();
    if (argc > 2 && !strcmp(argv[1], "x")) {
        ShowWindow(make(argv[2], 700, 520), SW_SHOW);
        loop();
        return 0;
    }
    if (argc > 2 && (!strcmp(argv[1], "b") || !strcmp(argv[1], "c"))) {
        char title[32];
        sprintf(title, "ctl %s", argv[2]);
        CreateWindowExA(0, CTL, title, 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, GetModuleHandleA(NULL), NULL);
        loop();
        return 0;
    }
    SystemParametersInfoA(SPI_GETFOREGROUNDLOCKTIMEOUT, 0, &timeout, 0);
    printf("foreground lock timeout %#lx\n", timeout);
    s = make("S", 700, 60);
    ShowWindow(s, SW_SHOW);
    CloseHandle(run(exew, "x X", 0));
    CloseHandle(run(exew, "b 999", 0));
    for (i = 0; i < 100 && !x; i++) { settle(50); x = FindWindowA(CLASS, "X"); }
    wait_ctl(999);
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) run_case(i, s, x);
    PostMessageA(wait_ctl(999), QUIT, 0, 0);
    { DWORD tid = GetWindowThreadProcessId(x, NULL); PostThreadMessageA(tid, WM_QUIT, 0, 0); }
    return 0;
}
