/* keys3007: who gets a key's release, and what key state the threads have,
   when the key's press closed the only window of the thread typed to
   (#3007).

   Main thread: window B, behind. For each sequence a second thread T makes
   window A and takes the foreground with it (no AttachThreadInput: T has
   its own input state). SendInput types a modifier and, with it, N; A
   destroys itself on N's key-down (or on the modifier's own, for the
   sequences named "alone"), which leaves T with no window. Then the keys
   are let go, T makes a new window A2 and takes the foreground, and X is
   typed. In one sequence A2 is made before the keys are let go.

   Each window prints each key message, WM_ACTIVATE, WM_SETFOCUS,
   WM_KILLFOCUS and WM_SYSCOMMAND it gets with its thread's GetKeyState of
   Ctrl, Shift, Alt and N (bit 0x8000) and GetAsyncKeyState's. `T:` lines
   are T's own key state asked by a thread message, `==` lines the main
   thread's (B's). SC_KEYMENU and SC_CLOSE are printed and not carried
   out.

   cl /MT keys3007.c user32.lib */
#include <windows.h>
#include <stdio.h>

#define T_STATE (WM_APP + 1)
#define T_WINDOW (WM_APP + 2)
#define T_END (WM_APP + 3)

static HWND a, a2, b;
static HANDLE ready;
static DWORD t_id;
static int close_on;

static int down(int vk) { return (GetKeyState(vk) & 0x8000) != 0; }
static int async_down(int vk) { return (GetAsyncKeyState(vk) & 0x8000) != 0; }

static const char *name(UINT msg) {
    switch (msg) {
    case WM_KEYDOWN: return "WM_KEYDOWN";
    case WM_KEYUP: return "WM_KEYUP";
    case WM_SYSKEYDOWN: return "WM_SYSKEYDOWN";
    case WM_SYSKEYUP: return "WM_SYSKEYUP";
    case WM_ACTIVATE: return "WM_ACTIVATE";
    case WM_SETFOCUS: return "WM_SETFOCUS";
    case WM_KILLFOCUS: return "WM_KILLFOCUS";
    case WM_SYSCOMMAND: return "WM_SYSCOMMAND";
    case WM_DESTROY: return "WM_DESTROY";
    default: return NULL;
    }
}

static void keys(void) {
    printf("keys ctrl %d shift %d alt %d n %d async ctrl %d shift %d alt %d n %d\n", down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU), down('N'),
           async_down(VK_CONTROL), async_down(VK_SHIFT), async_down(VK_MENU), async_down('N'));
    fflush(stdout);
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *n = name(msg);
    if (n) {
        char title[8] = "?";
        int keymsg = msg == WM_KEYDOWN || msg == WM_KEYUP || msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP;
        GetWindowTextA(hwnd, title, sizeof title);
        printf("%s: %s %04Ix %08Ix ", title, n, msg == WM_ACTIVATE ? (wp & 0xFFFF) : wp, keymsg ? lp : 0);
        keys();
    }
    if (msg == WM_SYSCOMMAND && ((wp & 0xFFF0) == SC_CLOSE || (wp & 0xFFF0) == SC_KEYMENU))
        return 0;
    if (hwnd == a && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && (int)wp == close_on) {
        DestroyWindow(hwnd);
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static void pump(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    for (;;) {
        MSG m;
        DWORD now;
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageA(&m);
        }
        now = GetTickCount();
        if ((int)(end - now) <= 0)
            break;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
    }
}

static void key(WORD vk, int up) {
    INPUT in = {0};
    UINT sent;
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = (WORD)MapVirtualKeyA(vk, MAPVK_VK_TO_VSC);
    in.ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
    sent = SendInput(1, &in, sizeof in);
    printf("-- SendInput %02X %s: %u\n", vk, up ? "up" : "down", sent);
    fflush(stdout);
}

static const char *which(HWND h) {
    return !h ? "none" : h == b ? "B" : h == a ? "A" : h == a2 ? "A2" : "other";
}

static void state(const char *when) {
    printf("== %s: foreground %s; B's ", when, which(GetForegroundWindow()));
    keys();
}

static DWORD WINAPI t_main(void *unused) {
    MSG m;
    BOOL fg;
    (void)unused;
    PeekMessageA(&m, NULL, 0, 0, PM_NOREMOVE);
    a = CreateWindowExA(0, "keys3007", "A", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 160, 160, 300, 200, NULL, NULL, GetModuleHandleA(NULL), NULL);
    fg = SetForegroundWindow(a);
    printf("-- A made: SetForegroundWindow %d, foreground is A %d\n", fg, GetForegroundWindow() == a);
    fflush(stdout);
    SetEvent(ready);
    while (GetMessageA(&m, NULL, 0, 0) > 0) {
        if (!m.hwnd && m.message == T_STATE) {
            printf("T: %s: its window %s; T's ", (const char *)m.lParam, IsWindow(a) ? "A" : a2 ? "A2" : "none");
            keys();
            SetEvent(ready);
            continue;
        }
        if (!m.hwnd && m.message == T_WINDOW) {
            a2 = CreateWindowExA(0, "keys3007", "A2", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 180, 180, 300, 200, NULL, NULL, GetModuleHandleA(NULL), NULL);
            fg = SetForegroundWindow(a2);
            printf("-- A2 made: SetForegroundWindow %d, foreground is A2 %d\n", fg, GetForegroundWindow() == a2);
            fflush(stdout);
            SetEvent(ready);
            continue;
        }
        if (!m.hwnd && m.message == T_END)
            break;
        TranslateMessage(&m);
        DispatchMessageA(&m);
    }
    if (a2)
        DestroyWindow(a2);
    if (IsWindow(a))
        DestroyWindow(a);
    return 0;
}

/* Wait for T's answer, B's messages handled meanwhile. */
static void answered(void) {
    while (MsgWaitForMultipleObjects(1, &ready, FALSE, 3000, QS_ALLINPUT) == WAIT_OBJECT_0 + 1)
        pump(0);
}

static void ask(UINT msg, const char *text) {
    PostThreadMessageA(t_id, msg, 0, (LPARAM)text);
    answered();
}

/* `mod` down, N down with it (`with_n`): A closes. `under`: A2 is made
   before the keys are let go, else after. */
static void sequence(const char *title, WORD mod, int with_n, int under) {
    HANDLE thread;
    printf("## %s\n", title);
    fflush(stdout);
    close_on = with_n ? 'N' : mod == VK_LMENU ? VK_MENU : mod == VK_LCONTROL ? VK_CONTROL : VK_SHIFT;
    a = a2 = NULL;
    thread = CreateThread(NULL, 0, t_main, NULL, 0, &t_id);
    answered();
    pump(300);
    state("A in front");
    key(mod, 0);
    if (with_n)
        key('N', 0);
    pump(500);
    state("A closed");
    ask(T_STATE, "A closed");
    if (under) {
        ask(T_WINDOW, "");
        pump(400);
        state("A2 made under the keys");
    }
    if (with_n)
        key('N', 1);
    key(mod, 1);
    pump(400);
    state("keys let go");
    ask(T_STATE, "keys let go");
    if (!under) {
        ask(T_WINDOW, "");
        pump(400);
        state("A2 made");
    }
    key('X', 0);
    key('X', 1);
    pump(300);
    state("X typed");
    ask(T_STATE, "X typed");
    PostThreadMessageA(t_id, T_END, 0, 0);
    WaitForSingleObject(thread, 3000);
    CloseHandle(thread);
    pump(400);
    if (GetForegroundWindow() != b) {
        printf("-- SetForegroundWindow B: %d\n", SetForegroundWindow(b));
        pump(400);
    }
    state("end");
}

int main(void) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "keys3007";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    ready = CreateEventA(NULL, FALSE, FALSE, NULL);
    b = CreateWindowExA(0, "keys3007", "B", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(b);
    pump(300);
    state("B made");
    sequence("Alt+N closes A", VK_LMENU, 1, 0);
    sequence("Ctrl+N closes A", VK_LCONTROL, 1, 0);
    sequence("Shift+N closes A", VK_LSHIFT, 1, 0);
    sequence("Alt alone closes A", VK_LMENU, 0, 0);
    sequence("Ctrl alone closes A", VK_LCONTROL, 0, 0);
    sequence("Alt+N closes A, A2 made under the keys", VK_LMENU, 1, 1);
    return 0;
}
