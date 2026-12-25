/* keys2088: the key state each kind of thread reads while keys go down and
   up in another thread's foreground window (#2088).

   One process, its main thread A with the foreground window; B, another
   thread with a window of its own (not the foreground); Q, a thread with
   a message queue and no window; F, a fresh thread made for each read
   (its first USER32 call is the read); C, a second process (this program
   run with "child") with a window it shows without activating. Each
   reader, told to by A (an event, or C's stdin: no message), reads
   GetKeyState, GetKeyboardState and GetAsyncKeyState of Ctrl, the left
   Ctrl, Shift, K, Caps Lock and the left mouse button, either at once
   (r), after PeekMessage PM_NOREMOVE (n) or after taking all its messages
   (p), and prints them with the messages its windows got. SendInput types
   the keys. What A does between (not taking its messages, SetForeground-
   Window, AttachThreadInput) is printed with "--".

   cl /MT keys2088.c user32.lib */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static HWND a, b;
static DWORD a_tid, b_tid;
static int child_mode;

static __declspec(thread) char seen[1024];

static void note(const char *fmt, ...) {
    char line[128];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    if (strlen(seen) + strlen(line) + 2 < sizeof seen) {
        strcat(seen, " ");
        strcat(seen, line);
    }
}

static const char *name(UINT msg) {
    switch (msg) {
    case WM_KEYDOWN: return "KD";
    case WM_KEYUP: return "KU";
    case WM_SYSKEYDOWN: return "SKD";
    case WM_SYSKEYUP: return "SKU";
    case WM_CHAR: return "CH";
    case WM_ACTIVATE: return "ACT";
    case WM_SETFOCUS: return "SETF";
    case WM_KILLFOCUS: return "KILLF";
    case WM_LBUTTONDOWN: return "LBD";
    case WM_LBUTTONUP: return "LBU";
    default: return NULL;
    }
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *n = name(msg);
    if (n)
        note("%s%s:%IX(ctrl %d k %d)", hwnd == a ? "A." : "", n, msg == WM_ACTIVATE ? (wp & 0xFFFF) : wp, (GetKeyState(VK_CONTROL) & 0x8000) != 0,
             (GetKeyState('K') & 0x8000) != 0);
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static const int vks[] = {VK_CONTROL, VK_LCONTROL, VK_SHIFT, 'K', VK_CAPITAL, VK_LBUTTON};
static const char *const vk_names[] = {"ctrl", "lctrl", "shift", "k", "caps", "lbutton"};
#define NVK 6

/* how: 'r' at once, 'n' after PeekMessage PM_NOREMOVE, 'p' after taking
   all messages. */
static void read_state(char how, char *out, size_t size) {
    MSG m;
    seen[0] = 0;
    if (how == 'n')
        PeekMessageA(&m, NULL, 0, 0, PM_NOREMOVE);
    if (how == 'p')
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) {
            if (!m.hwnd && name(m.message))
                note("q.%s:%IX", name(m.message), m.wParam);
            TranslateMessage(&m);
            DispatchMessageA(&m);
        }
    SHORT ks[NVK], as[NVK];
    BYTE kb[256];
    for (int i = 0; i < NVK; i++)
        ks[i] = GetKeyState(vks[i]);
    BOOL got = GetKeyboardState(kb);
    for (int i = 0; i < NVK; i++)
        as[i] = GetAsyncKeyState(vks[i]);
    int at = snprintf(out, size, "%c ks", how);
    for (int i = 0; i < NVK; i++)
        at += snprintf(out + at, size - at, " %s %04hX", vk_names[i], ks[i]);
    at += snprintf(out + at, size - at, " | kb(%d)", got);
    for (int i = 0; i < NVK; i++)
        at += snprintf(out + at, size - at, " %s %02X", vk_names[i], kb[vks[i]]);
    at += snprintf(out + at, size - at, " | as");
    for (int i = 0; i < NVK; i++)
        at += snprintf(out + at, size - at, " %s %04hX", vk_names[i], as[i]);
    snprintf(out + at, size - at, " | msgs%s", seen[0] ? seen : " none");
}

/* A reader thread: B (with a window) or Q (a queue, no window). */
typedef struct {
    const char *who;
    int window;
    HANDLE go, done;
    char cmd;
    char out[2048];
    HWND hwnd;
    DWORD tid;
} reader;

static reader rb = {"B", 1}, rq = {"Q", 0};

static DWORD WINAPI reader_main(void *p) {
    reader *r = p;
    MSG m;
    r->tid = GetCurrentThreadId();
    if (r->window) {
        r->hwnd = CreateWindowExA(0, "keys2088", r->who, WS_OVERLAPPEDWINDOW, 600, 100, 300, 200, NULL, NULL, GetModuleHandleA(NULL), NULL);
        ShowWindow(r->hwnd, SW_SHOWNOACTIVATE);
    }
    PeekMessageA(&m, NULL, 0, 0, PM_NOREMOVE);
    SetEvent(r->done);
    for (;;) {
        WaitForSingleObject(r->go, INFINITE);
        if (r->cmd == 'q')
            return 0;
        if (r->cmd == 'f') {
            BOOL ok = SetForegroundWindow(r->hwnd);
            snprintf(r->out, sizeof r->out, "SetForegroundWindow own %d, foreground is own %d", ok, GetForegroundWindow() == r->hwnd);
        } else {
            read_state(r->cmd, r->out, sizeof r->out);
        }
        SetEvent(r->done);
    }
}

static void ask(reader *r, char cmd) {
    r->cmd = cmd;
    SetEvent(r->go);
    if (WaitForSingleObject(r->done, 5000) != WAIT_OBJECT_0)
        printf("R %s %c: timed out\n", r->who, cmd);
    else
        printf("R %s %s\n", r->who, r->out);
    fflush(stdout);
}

static DWORD WINAPI fresh_main(void *p) {
    read_state('r', p, 2048);
    return 0;
}

static void ask_fresh(void) {
    static char out[2048];
    HANDLE t = CreateThread(NULL, 0, fresh_main, out, 0, NULL);
    if (WaitForSingleObject(t, 5000) != WAIT_OBJECT_0)
        printf("R F: timed out\n");
    else
        printf("R F %s\n", out);
    CloseHandle(t);
    fflush(stdout);
}

static HANDLE child_in, child_out;

static void ask_child(char cmd) {
    DWORD n;
    char line[2048];
    size_t at = 0;
    WriteFile(child_in, &cmd, 1, &n, NULL);
    while (at + 1 < sizeof line) {
        char c;
        if (!ReadFile(child_out, &c, 1, &n, NULL) || n == 0)
            break;
        if (c == '\n')
            break;
        if (c != '\r')
            line[at++] = c;
    }
    line[at] = 0;
    printf("R C %s\n", line);
    fflush(stdout);
}

static void ask_a(char how) {
    char out[2048];
    read_state(how, out, sizeof out);
    printf("R A %s\n", out);
    fflush(stdout);
}

/* Every reader at once, then after a PeekMessage PM_NOREMOVE, then after
   taking its messages; A not taking its own unless `a_too`. */
static void everyone(int a_too) {
    ask_a('r');
    ask(&rb, 'r');
    ask(&rq, 'r');
    ask_fresh();
    ask_child('r');
    ask(&rb, 'n');
    ask(&rq, 'n');
    ask_child('n');
    ask(&rb, 'p');
    ask(&rq, 'p');
    ask_child('p');
    if (a_too) {
        ask_a('n');
        ask_a('p');
    }
}

static void key(WORD vk, int up) {
    INPUT in = {0};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = (WORD)MapVirtualKeyA(vk, MAPVK_VK_TO_VSC);
    in.ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
    UINT sent = SendInput(1, &in, sizeof in);
    printf("-- SendInput %02X %s: %u\n", vk, up ? "up" : "down", sent);
    fflush(stdout);
    Sleep(150);
}

static void button(int up) {
    INPUT in = {0};
    in.type = INPUT_MOUSE;
    in.mi.dwFlags = up ? MOUSEEVENTF_LEFTUP : MOUSEEVENTF_LEFTDOWN;
    UINT sent = SendInput(1, &in, sizeof in);
    printf("-- SendInput left button %s: %u\n", up ? "up" : "down", sent);
    fflush(stdout);
    Sleep(150);
}

static void fg(const char *when) {
    HWND f = GetForegroundWindow();
    printf("== %s: foreground %s\n", when, f == a ? "A" : f == b ? "B" : f ? "other" : "none");
    fflush(stdout);
}

static void pump_a(void) {
    char out[2048];
    read_state('p', out, sizeof out);
    printf("-- A takes its messages:%s\n", strstr(out, "| msgs") + 6);
    fflush(stdout);
}

static int child(void) {
    HWND w = CreateWindowExA(0, "keys2088", "C", WS_OVERLAPPEDWINDOW, 600, 450, 300, 200, NULL, NULL, GetModuleHandleA(NULL), NULL);
    ShowWindow(w, SW_SHOWNOACTIVATE);
    HANDLE in = GetStdHandle(STD_INPUT_HANDLE), out = GetStdHandle(STD_OUTPUT_HANDLE);
    for (;;) {
        char cmd, line[2100];
        DWORD n;
        if (!ReadFile(in, &cmd, 1, &n, NULL) || n == 0 || cmd == 'q')
            return 0;
        read_state(cmd, line, 2048);
        strcat(line, "\n");
        WriteFile(out, line, (DWORD)strlen(line), &n, NULL);
    }
}

static void start_child(void) {
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
    HANDLE in_r, in_w, out_r, out_w;
    CreatePipe(&in_r, &in_w, &sa, 0);
    CreatePipe(&out_r, &out_w, &sa, 0);
    SetHandleInformation(in_w, HANDLE_FLAG_INHERIT, 0);
    SetHandleInformation(out_r, HANDLE_FLAG_INHERIT, 0);
    STARTUPINFOA si = {sizeof si};
    si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_SHOWNOACTIVATE;
    si.hStdInput = in_r;
    si.hStdOutput = out_w;
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    PROCESS_INFORMATION pi;
    char path[MAX_PATH], cmdline[MAX_PATH + 16];
    GetModuleFileNameA(NULL, path, MAX_PATH);
    snprintf(cmdline, sizeof cmdline, "\"%s\" child", path);
    BOOL ok = CreateProcessA(NULL, cmdline, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi);
    printf("== child started: %d\n", ok);
    CloseHandle(in_r);
    CloseHandle(out_w);
    child_in = in_w;
    child_out = out_r;
}

static void start(reader *r) {
    r->go = CreateEventA(NULL, FALSE, FALSE, NULL);
    r->done = CreateEventA(NULL, FALSE, FALSE, NULL);
    CloseHandle(CreateThread(NULL, 0, reader_main, r, 0, NULL));
    WaitForSingleObject(r->done, 5000);
}

int main(int argc, char **argv) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "keys2088";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    if (argc > 1 && !strcmp(argv[1], "child"))
        return child();
    a_tid = GetCurrentThreadId();
    start(&rb);
    start(&rq);
    b = rb.hwnd;
    b_tid = rb.tid;
    start_child();
    Sleep(500);
    a = CreateWindowExA(0, "keys2088", "A", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(a);
    Sleep(300);
    pump_a();
    fg("start");
    printf("## start\n");
    everyone(0);

    printf("## Ctrl down over A, A not taking its messages\n");
    key(VK_LCONTROL, 0);
    everyone(1);
    printf("## K down and up over A (Ctrl held), A not taking its messages\n");
    key('K', 0);
    key('K', 1);
    everyone(1);
    printf("## Ctrl up over A\n");
    key(VK_LCONTROL, 1);
    everyone(1);

    printf("## GetAsyncKeyState's low bit: K down and up, then each reads twice\n");
    key('K', 0);
    key('K', 1);
    pump_a();
    ask_a('r');
    ask_a('r');
    ask(&rb, 'r');
    ask(&rb, 'r');
    ask(&rq, 'r');
    ask_fresh();
    ask_child('r');
    ask_child('r');
    printf("## K down and up again, the child reads first\n");
    key('K', 0);
    key('K', 1);
    ask_child('r');
    ask(&rb, 'r');
    ask_a('r');
    ask_a('r');

    printf("## Shift down over A, then A makes B the foreground window\n");
    key(VK_LSHIFT, 0);
    pump_a();
    printf("-- SetForegroundWindow B from A: %d\n", SetForegroundWindow(b));
    Sleep(150);
    fg("B made the foreground");
    ask(&rb, 'r');
    ask(&rb, 'n');
    ask(&rb, 'r');
    ask(&rb, 'p');
    ask_a('r');
    ask_a('p');
    printf("## Shift up and K down over B, B not taking its messages\n");
    key(VK_LSHIFT, 1);
    key('K', 0);
    ask(&rb, 'r');
    ask(&rb, 'n');
    ask_a('r');
    ask(&rq, 'r');
    ask_child('r');
    ask(&rb, 'p');
    printf("## K up over B; B takes it\n");
    key('K', 1);
    ask(&rb, 'p');

    printf("## K down over B, B not taking it, then A takes the foreground and Ctrl goes down over A\n");
    key('K', 0);
    printf("-- SetForegroundWindow A from A: %d\n", SetForegroundWindow(a));
    Sleep(150);
    fg("A again");
    key(VK_LCONTROL, 0);
    ask(&rb, 'r');
    ask(&rb, 'n');
    ask(&rb, 'r');
    ask_a('r');
    ask(&rb, 'p');
    ask_a('p');
    printf("## Ctrl and K up over A\n");
    key(VK_LCONTROL, 1);
    key('K', 1);
    ask(&rb, 'r');
    ask(&rb, 'p');
    ask_a('p');

    printf("## Left button down over A, A not taking its messages\n");
    SetCursorPos(300, 250);
    Sleep(150);
    button(0);
    everyone(1);
    printf("## Left button up over A\n");
    button(1);
    everyone(1);

    printf("## Caps Lock down and up over A\n");
    key(VK_CAPITAL, 0);
    key(VK_CAPITAL, 1);
    everyone(1);

    printf("## B's input attached to A's, then Ctrl down over A, A not taking its messages\n");
    printf("-- AttachThreadInput B to A: %d\n", AttachThreadInput(b_tid, a_tid, TRUE));
    Sleep(150);
    ask(&rb, 'r');
    ask_a('r');
    key(VK_LCONTROL, 0);
    ask(&rb, 'r');
    ask_a('r');
    ask(&rq, 'r');
    ask_a('p');
    ask(&rb, 'r');
    printf("## Ctrl up over A while attached, B takes the messages\n");
    key(VK_LCONTROL, 1);
    ask(&rb, 'r');
    ask(&rb, 'p');
    ask_a('r');
    ask_a('p');
    printf("## Ctrl down over A, then detached before A takes it\n");
    key(VK_LCONTROL, 0);
    printf("-- AttachThreadInput B from A: %d\n", AttachThreadInput(b_tid, a_tid, FALSE));
    Sleep(150);
    ask(&rb, 'r');
    ask_a('r');
    ask_a('p');
    key(VK_LCONTROL, 1);
    ask(&rb, 'r');
    ask_a('p');

    printf("## Caps Lock again (back as it was)\n");
    key(VK_CAPITAL, 0);
    key(VK_CAPITAL, 1);
    pump_a();
    fg("end");
    DWORD n;
    WriteFile(child_in, "q", 1, &n, NULL);
    printf("== done\n");
    fflush(stdout);
    ExitProcess(0);
}
