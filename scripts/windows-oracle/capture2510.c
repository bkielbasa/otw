/* capture2510: which process gets the mouse while a window of one has it
   captured and the pointer is over a window of another (#2510).

   The parent moves the mouse and presses its buttons with SendInput, one
   event a call, and waits after each. Two processes (this program started
   with "child A" and "child B"), new ones for each section, have one
   topmost popup window each: A's at 100,100, B's at 500,100, both 300 x 200.
   Each writes what its window gets to a log in shared memory; the parent
   prints the log after each of its steps.

   Lines:
     == NAME                 a section
     move X,Y / left down    what the parent did (the pointer stays)
     tell A: WORD            a posted command A carries out in its procedure
       A MOVE X,Y            a message A's window got (X,Y: the screen point;
                             the same message at the same point again: once)
       A CAPTURECHANGED H    H: A, B, 0 or other (the lParam)
       A ACTIVATE N          WM_ACTIVATE, the low word
     front H capture H       GetForegroundWindow, and the capture window of
                             the foreground thread (GetGUIThreadInfo)

   cl /MT capture2510.c user32.lib */
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

enum { CAPTURE = WM_APP + 1, RELEASE, GIVE_FRONT, HANG, EXIT, DESTROY, KEEP, TAKE, PASSIVE, HIDE };

struct log {
    HWND window[2];
    LONG length;
    char text[1 << 16];
};

static struct log *shared;
static HANDLE lock;
static int me;
static int take_on_press, keep_on_release, passive;
static char last[128];

static const char *hn(HWND h) {
    if (!h) return "0";
    if (h == shared->window[0]) return "A";
    if (h == shared->window[1]) return "B";
    return "other";
}

static void note(const char *fmt, ...) {
    char line[128];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    if (!strcmp(line, last))
        return;
    strcpy(last, line);
    WaitForSingleObject(lock, INFINITE);
    if (shared->length < (LONG)sizeof shared->text - 200)
        shared->length += sprintf(shared->text + shared->length, "  %c %s\n", 'A' + me, line);
    ReleaseMutex(lock);
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    static const struct { UINT msg; const char *name; } mouse[] = {
        {WM_MOUSEMOVE, "MOVE"}, {WM_LBUTTONDOWN, "LDOWN"}, {WM_LBUTTONUP, "LUP"},
        {WM_RBUTTONDOWN, "RDOWN"}, {WM_RBUTTONUP, "RUP"}, {WM_MOUSEWHEEL, "WHEEL"},
    };
    for (int i = 0; i < (int)(sizeof mouse / sizeof *mouse); i++) {
        if (msg == mouse[i].msg) {
            POINT p = {(short)LOWORD(lp), (short)HIWORD(lp)};
            if (msg != WM_MOUSEWHEEL)
                ClientToScreen(hwnd, &p);
            note("%s %ld,%ld", mouse[i].name, p.x, p.y);
        }
    }
    switch (msg) {
    case WM_LBUTTONDOWN:
        if (take_on_press) SetCapture(hwnd);
        return 0;
    case WM_LBUTTONUP:
        if (take_on_press && !keep_on_release) ReleaseCapture();
        return 0;
    case WM_MOUSEACTIVATE:
        return passive ? MA_NOACTIVATE : MA_ACTIVATE;
    case WM_CAPTURECHANGED:
        note("CAPTURECHANGED %s", hn((HWND)lp));
        return 0;
    case WM_ACTIVATE:
        note("ACTIVATE %d", LOWORD(wp));
        return 0;
    case CAPTURE: SetCapture(hwnd); note("captures"); return 0;
    case RELEASE: ReleaseCapture(); note("released"); return 0;
    case GIVE_FRONT: note("SetForegroundWindow %d", SetForegroundWindow(shared->window[1 - me])); return 0;
    case HANG: note("hangs"); Sleep((DWORD)wp); note("answers again, capture %s", hn(GetCapture())); return 0;
    case EXIT: note("exits"); ExitProcess(0);
    case DESTROY: DestroyWindow(hwnd); note("window destroyed"); return 0;
    case HIDE: ShowWindow(hwnd, SW_HIDE); note("window hidden"); return 0;
    case KEEP: keep_on_release = 1; return 0;
    case TAKE: take_on_press = 1; return 0;
    case PASSIVE: passive = 1; return 0;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static int child(void) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "capture2510";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassA(&wc);
    HWND w = CreateWindowExA(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, "capture2510", me ? "B" : "A", WS_POPUP, me ? 500 : 100, 100, 300, 200, NULL, NULL, wc.hInstance, NULL);
    shared->window[me] = w;
    ShowWindow(w, SW_SHOWNOACTIVATE);
    MSG m;
    while (GetMessageA(&m, NULL, 0, 0) > 0)
        DispatchMessageA(&m);
    return 0;
}

/* The parent's. */
static PROCESS_INFORMATION child_of[2];
static char exe[MAX_PATH];

static void print_log(void) {
    WaitForSingleObject(lock, INFINITE);
    fwrite(shared->text, 1, shared->length, stdout);
    shared->length = 0;
    ReleaseMutex(lock);
    fflush(stdout);
}

static void settle(DWORD ms) {
    Sleep(ms);
    print_log();
}

static void input(DWORD flags, int x, int y, DWORD data) {
    INPUT in = {0};
    in.type = INPUT_MOUSE;
    in.mi.dwFlags = flags;
    in.mi.mouseData = data;
    if (flags & MOUSEEVENTF_MOVE) {
        in.mi.dwFlags |= MOUSEEVENTF_ABSOLUTE;
        in.mi.dx = (x * 65536 + 32768) / GetSystemMetrics(SM_CXSCREEN);
        in.mi.dy = (y * 65536 + 32768) / GetSystemMetrics(SM_CYSCREEN);
    }
    SendInput(1, &in, sizeof in);
}

static void move(int x, int y) {
    printf("move %d,%d\n", x, y);
    input(MOUSEEVENTF_MOVE, x, y, 0);
    settle(150);
}

static void button(const char *name, DWORD flag) {
    printf("%s\n", name);
    input(flag, 0, 0, 0);
    settle(200);
}

#define LDOWN button("left down", MOUSEEVENTF_LEFTDOWN)
#define LUP button("left up", MOUSEEVENTF_LEFTUP)
#define RDOWN button("right down", MOUSEEVENTF_RIGHTDOWN)
#define RUP button("right up", MOUSEEVENTF_RIGHTUP)
#define ON_A move(200, 200)
#define ON_B move(600, 200)
#define ON_B2 move(620, 220)

static void wheel(void) {
    printf("wheel\n");
    input(MOUSEEVENTF_WHEEL, 0, 0, (DWORD)-120);
    settle(200);
}

static void tell(int who, const char *name, UINT msg, WPARAM wp) {
    printf("tell %c: %s\n", 'A' + who, name);
    PostMessageA(shared->window[who], msg, wp, 0);
    settle(300);
}

static void state(void) {
    GUITHREADINFO info = {0};
    info.cbSize = sizeof info;
    BOOL ok = GetGUIThreadInfo(0, &info);
    printf("front %s capture %s\n", hn(GetForegroundWindow()), ok ? hn(info.hwndCapture) : "?");
    fflush(stdout);
}

static void begin(const char *name) {
    printf("== %s\n", name);
    fflush(stdout);
    shared->window[0] = shared->window[1] = NULL;
    for (int i = 0; i < 2; i++) {
        char line[MAX_PATH + 32];
        STARTUPINFOA si = {0};
        si.cb = sizeof si;
        sprintf(line, "\"%s\" child %c", exe, 'A' + i);
        CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &child_of[i]);
        for (int n = 0; n < 200 && !shared->window[i]; n++)
            Sleep(50);
    }
    Sleep(400);
    print_log();
}

static void end(void) {
    for (int i = 0; i < 2; i++) {
        TerminateProcess(child_of[i].hProcess, 0);
        WaitForSingleObject(child_of[i].hProcess, 5000);
        CloseHandle(child_of[i].hProcess);
        CloseHandle(child_of[i].hThread);
    }
    /* (No button left down for the next section.) */
    input(MOUSEEVENTF_LEFTUP, 0, 0, 0);
    input(MOUSEEVENTF_RIGHTUP, 0, 0, 0);
    Sleep(200);
    print_log();
}

static void sections(void) {
    begin("A captures on the press");
    tell(0, "capture on a press", TAKE, 0);
    ON_A; LDOWN; state(); ON_B; wheel(); move(300, 600); ON_B; LUP; state(); ON_B2;
    end();

    begin("no capture");
    ON_A; LDOWN; ON_B; LUP; state();
    end();

    begin("A has the capture and no button is down, then a press on B");
    ON_A; LDOWN; LUP;
    tell(0, "SetCapture", CAPTURE, 0);
    ON_B; state(); LDOWN; state(); ON_A; LUP; ON_B;
    end();

    begin("A captures after the pointer left it, the button held");
    ON_A; LDOWN; ON_B;
    tell(0, "SetCapture", CAPTURE, 0);
    state(); ON_B2; LUP; ON_B;
    end();

    begin("the button pressed on B, A in the background captures");
    ON_B; LDOWN;
    tell(0, "SetCapture", CAPTURE, 0);
    state(); ON_B2; ON_A; ON_B; LUP;
    end();

    begin("both capture: the button pressed on B");
    tell(1, "capture on a press", TAKE, 0);
    ON_B; LDOWN;
    tell(0, "SetCapture", CAPTURE, 0);
    ON_A; LUP;
    end();

    begin("A captures on the press, then gives B the foreground");
    tell(0, "capture on a press", TAKE, 0);
    ON_A; LDOWN; ON_B;
    tell(0, "SetForegroundWindow(B)", GIVE_FRONT, 0);
    state(); ON_B2; ON_A; ON_B; LUP; state();
    end();

    begin("B in front, A captures on a press that does not activate it");
    tell(0, "capture on a press", TAKE, 0);
    tell(0, "MA_NOACTIVATE", PASSIVE, 0);
    ON_B; LDOWN; LUP; state();
    ON_A; LDOWN; state(); ON_B; move(300, 600); ON_B; LUP; state();
    end();

    begin("A releases the capture over B");
    tell(0, "capture on a press", TAKE, 0);
    ON_A; LDOWN; ON_B;
    tell(0, "ReleaseCapture", RELEASE, 0);
    ON_B2; LUP; state();
    end();

    begin("A's window destroyed, the pointer over B");
    tell(0, "capture on a press", TAKE, 0);
    ON_A; LDOWN; ON_B;
    tell(0, "DestroyWindow", DESTROY, 0);
    ON_B2; LUP; state();
    end();

    begin("A's process ends, the pointer over B");
    tell(0, "capture on a press", TAKE, 0);
    ON_A; LDOWN; ON_B;
    tell(0, "ExitProcess", EXIT, 0);
    ON_B2; LUP; state();
    end();

    begin("two buttons, the first one up first, A keeps the capture");
    tell(0, "capture on a press", TAKE, 0);
    tell(0, "keep it on the release", KEEP, 0);
    ON_A; LDOWN; ON_B; RDOWN; LUP; ON_B2; RUP; ON_B;
    LDOWN; state(); LUP;
    end();

    begin("A has the capture and no button is down: moves alone");
    ON_A; LDOWN; LUP;
    tell(0, "SetCapture", CAPTURE, 0);
    ON_B; ON_B2; ON_B; ON_B2; state(); move(300, 600); ON_B; ON_B2; ON_A; ON_B; wheel(); state();
    end();

    begin("no capture: the left button pressed on A, the right one on B");
    ON_A; LDOWN; ON_B; RDOWN; state(); ON_B2; RUP; LUP; ON_B;
    end();

    begin("no capture: the left button pressed on A, let go over B with the right one down");
    ON_A; LDOWN; ON_B; RDOWN; LUP; ON_B2; ON_A; ON_B; RUP; ON_B2;
    end();

    begin("A captures on the press, then hides its window over B");
    tell(0, "capture on a press", TAKE, 0);
    ON_A; LDOWN; ON_B;
    tell(0, "ShowWindow(SW_HIDE)", HIDE, 0);
    state(); ON_B2; LUP; ON_B;
    end();

    begin("no capture: A hides its window, the pointer over B");
    ON_A; LDOWN; ON_B;
    tell(0, "ShowWindow(SW_HIDE)", HIDE, 0);
    ON_B2; LUP; ON_B;
    end();

    begin("no capture: A's window destroyed, the pointer over B");
    ON_A; LDOWN; ON_B;
    tell(0, "DestroyWindow", DESTROY, 0);
    ON_B2; LUP; ON_B;
    end();

    begin("the button pressed on neither");
    move(300, 600); LDOWN; ON_A; ON_B; LUP; ON_B2;
    end();

    begin("A hangs with the capture");
    tell(0, "capture on a press", TAKE, 0);
    ON_A; LDOWN; ON_B;
    tell(0, "Sleep 12 s", HANG, 12000);
    ON_B2; ON_B; state();
    printf("(7 s later)\n");
    settle(7000);
    printf("A hung %d\n", IsHungAppWindow(shared->window[0]));
    state(); ON_B2; ON_B; LUP; ON_B2; LDOWN; state(); ON_B; LUP; state();
    printf("(until A answers)\n");
    settle(6000);
    state();
    end();
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(300000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

int main(int argc, char **argv) {
    HANDLE map = CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, sizeof(struct log), "capture2510-log");
    shared = (struct log *)MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(struct log));
    lock = CreateMutexA(NULL, FALSE, "capture2510-lock");
    if (!shared || !lock)
        return 2;
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    if (argc == 3 && !strcmp(argv[1], "child")) {
        me = argv[2][0] == 'B';
        return child();
    }
    GetModuleFileNameA(NULL, exe, MAX_PATH);
    printf("screen %d x %d\n", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    sections();
    return 0;
}
