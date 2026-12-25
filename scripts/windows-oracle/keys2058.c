/* keys2058: what the window under another thread's foreground window gets
   of the keys when that window closes over it (#2058).

   Two threads of one process, each with a top-level window and so each
   with its own input state (no AttachThreadInput): A, then B in front of
   it. SendInput types: Ctrl and Shift down while A is the foreground
   window; B made the foreground one; Ctrl and Shift up (B's); Alt and F4
   down (B's: its DefWindowProc closes it, and A is activated); F4 and Alt
   up; then Alt+F4 again. Each window prints each key message, WM_ACTIVATE,
   WM_SETFOCUS, WM_KILLFOCUS and WM_SYSCOMMAND it gets, with its thread's
   GetKeyState of Ctrl, Shift and Alt (bit 0x80) and GetAsyncKeyState's;
   A's WM_SYSCOMMAND SC_CLOSE is printed and not carried out.

   cl /MT keys2058.c user32.lib */
#include <windows.h>
#include <stdio.h>

static HWND a, b;
static HANDLE ready;
static DWORD a_thread;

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
    case WM_CLOSE: return "WM_CLOSE";
    case WM_DESTROY: return "WM_DESTROY";
    case WM_CHAR: return "WM_CHAR";
    case WM_SYSCHAR: return "WM_SYSCHAR";
    case WM_DEADCHAR: return "WM_DEADCHAR";
    case WM_SYSDEADCHAR: return "WM_SYSDEADCHAR";
    default: return NULL;
    }
}

/* Set by round2077: lines also give LWIN's state and the lParam of
   character messages, and A's SC_KEYMENU is printed and not carried out
   (no menu loop eats the next round's keys). */
static int round2;

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *n = name(msg);
    if (n) {
        int keymsg = msg == WM_KEYDOWN || msg == WM_KEYUP || msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP;
        int charmsg = msg == WM_CHAR || msg == WM_SYSCHAR || msg == WM_DEADCHAR || msg == WM_SYSDEADCHAR;
        printf("%s: %s %04Ix %08Ix keys ctrl %d shift %d alt %d async ctrl %d shift %d alt %d", hwnd == a ? "A" : "B", n,
               msg == WM_ACTIVATE ? (wp & 0xFFFF) : wp, keymsg || (round2 && charmsg) ? lp : 0,
               down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU), async_down(VK_CONTROL), async_down(VK_SHIFT), async_down(VK_MENU));
        if (round2)
            printf(" lwin %d async lwin %d", down(VK_LWIN), async_down(VK_LWIN));
        printf("\n");
        fflush(stdout);
    }
    if (hwnd == a && msg == WM_SYSCOMMAND && (wp & 0xFFF0) == SC_CLOSE)
        return 0;
    if (round2 && hwnd == a && msg == WM_SYSCOMMAND && (wp & 0xFFF0) == SC_KEYMENU)
        return 0;
    if (hwnd == b && msg == WM_DESTROY)
        PostQuitMessage(0);
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static void pump(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    for (;;) {
        MSG m;
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageA(&m);
        }
        DWORD now = GetTickCount();
        if ((int)(end - now) <= 0)
            break;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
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
}

static void state(const char *when) {
    HWND fg = GetForegroundWindow();
    printf("== %s: foreground %s, A's active %s, focus %s; A's keys ctrl %d shift %d alt %d\n", when, fg == a ? "A" : fg == b && b ? "B" : fg ? "other" : "none",
           GetActiveWindow() == a ? "A" : GetActiveWindow() ? "other" : "none", GetFocus() == a ? "A" : GetFocus() ? "other" : "none", down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    fflush(stdout);
}

static DWORD WINAPI b_main(void *unused) {
    (void)unused;
    b = CreateWindowExA(0, "keys2058", "B", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 160, 160, 300, 200, NULL, NULL, GetModuleHandleA(NULL), NULL);
    BOOL fg = SetForegroundWindow(b);
    printf("== B made: SetForegroundWindow %d, foreground is B %d\n", fg, GetForegroundWindow() == b);
    fflush(stdout);
    SetEvent(ready);
    MSG m;
    while (GetMessageA(&m, NULL, 0, 0) > 0) {
        TranslateMessage(&m);
        DispatchMessageA(&m);
    }
    printf("== B's thread ends\n");
    fflush(stdout);
    return 0;
}

/* Round 2 (#2077): each line of a sequence is a key: vk, | UP for its
   release, | EXT for an extended key (right Alt). */
#define UP 0x10000
#define EXT 0x20000

static void key2(int k) {
    INPUT in = {0};
    WORD vk = (WORD)(k & 0xFFFF);
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = (WORD)MapVirtualKeyA(vk, MAPVK_VK_TO_VSC);
    in.ki.dwFlags = (k & UP ? KEYEVENTF_KEYUP : 0) | (k & EXT ? KEYEVENTF_EXTENDEDKEY : 0);
    UINT sent = SendInput(1, &in, sizeof in);
    printf("-- SendInput %02X%s %s: %u\n", vk, k & EXT ? " ext" : "", k & UP ? "up" : "down", sent);
    fflush(stdout);
}

static void state2(const char *when) {
    HWND fg = GetForegroundWindow();
    char cls[64] = "";
    if (fg && fg != a)
        GetClassNameA(fg, cls, sizeof cls);
    printf("== %s: foreground %s%s%s, focus %s; A's keys ctrl %d shift %d alt %d lwin %d esc %d r %d\n", when, fg == a ? "A" : fg ? "other" : "none",
           cls[0] ? " " : "", cls, GetFocus() == a ? "A" : GetFocus() ? "other" : "none", down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU),
           down(VK_LWIN), down(VK_ESCAPE), down('R'));
    fflush(stdout);
}

static void sequence(const char *title, const int *keys) {
    printf("## %s\n", title);
    for (; *keys; keys++)
        key2(*keys);
    pump(400);
    state2(title);
}

/* A shell shortcut over A: its keys down, a wait for the shell's window,
   the keys up, then that window closed and A made the foreground again. */
static void shortcut(const char *title, const int *downs, const int *ups) {
    printf("## %s\n", title);
    for (; *downs; downs++)
        key2(*downs);
    pump(3000);
    state2("shortcut's keys down");
    for (; *ups; ups++)
        key2(*ups);
    pump(500);
    state2("shortcut's keys up");
    HWND fg = GetForegroundWindow();
    if (fg && fg != a) {
        printf("-- WM_CLOSE posted to the foreground window: %d\n", PostMessageA(fg, WM_CLOSE, 0, 0));
        pump(1500);
        state2("its window closed");
    }
    if (GetForegroundWindow() != a) {
        printf("-- SetForegroundWindow A: %d\n", SetForegroundWindow(a));
        pump(500);
        state2("A made the foreground again");
    }
}

static void round2077(void) {
    static const int alt_alone[] = {VK_LMENU, VK_LMENU | UP, 0};
    static const int alt_f4[] = {VK_LMENU, VK_F4, VK_F4 | UP, VK_LMENU | UP, 0};
    static const int alt_x[] = {VK_LMENU, 'X', 'X' | UP, VK_LMENU | UP, 0};
    static const int alt_x_alt_first[] = {VK_LMENU, 'X', VK_LMENU | UP, 'X' | UP, 0};
    static const int ctrl_alt_q[] = {VK_LCONTROL, VK_LMENU, 'Q', 'Q' | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};
    static const int ralt_q[] = {VK_RMENU | EXT, 'Q', 'Q' | UP, VK_RMENU | EXT | UP, 0};
    static const int ralt_alone[] = {VK_RMENU | EXT, VK_RMENU | EXT | UP, 0};
    static const int f10[] = {VK_F10, VK_F10 | UP, 0};
    static const int alt_ctrl_k[] = {VK_LMENU, VK_LCONTROL, 'K', 'K' | UP, VK_LCONTROL | UP, VK_LMENU | UP, 0};
    static const int alt_ctrl_alone[] = {VK_LMENU, VK_LCONTROL, VK_LCONTROL | UP, VK_LMENU | UP, 0};
    static const int shift_alt[] = {VK_LSHIFT, VK_LMENU, VK_LMENU | UP, VK_LSHIFT | UP, 0};
    static const int win_r_down[] = {VK_LWIN | EXT, 'R', 0};
    static const int win_r_up[] = {'R' | UP, VK_LWIN | EXT | UP, 0};
    static const int cse_down[] = {VK_LCONTROL, VK_LSHIFT, VK_ESCAPE, 0};
    static const int cse_up[] = {VK_ESCAPE | UP, VK_LSHIFT | UP, VK_LCONTROL | UP, 0};
    round2 = 1;
    printf("#### round 2077\n");
    state2("round 2077");
    sequence("Alt alone", alt_alone);
    sequence("Alt+F4", alt_f4);
    sequence("Alt+X", alt_x);
    sequence("Alt+X, Alt let go first", alt_x_alt_first);
    sequence("Ctrl+Alt+Q", ctrl_alt_q);
    sequence("Right Alt+Q", ralt_q);
    sequence("Right Alt alone", ralt_alone);
    sequence("F10", f10);
    sequence("Alt, Ctrl, K", alt_ctrl_k);
    sequence("Alt, Ctrl", alt_ctrl_alone);
    sequence("Shift, Alt", shift_alt);
    shortcut("Win+R", win_r_down, win_r_up);
    shortcut("Ctrl+Shift+Esc", cse_down, cse_up);
    state2("round 2077 end");
}

int main(void) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "keys2058";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    a_thread = GetCurrentThreadId();
    a = CreateWindowExA(0, "keys2058", "A", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(a);
    pump(300);
    state("A made");
    printf("## Ctrl and Shift down over A\n");
    key(VK_LCONTROL, 0);
    key(VK_LSHIFT, 0);
    pump(300);
    state("Ctrl and Shift down");
    printf("## B made the foreground window\n");
    ready = CreateEventA(NULL, FALSE, FALSE, NULL);
    HANDLE thread = CreateThread(NULL, 0, b_main, NULL, 0, NULL);
    while (MsgWaitForMultipleObjects(1, &ready, FALSE, 5000, QS_ALLINPUT) == WAIT_OBJECT_0 + 1)
        pump(0);
    pump(300);
    state("B in front");
    printf("## Ctrl and Shift up over B\n");
    key(VK_LSHIFT, 1);
    key(VK_LCONTROL, 1);
    pump(300);
    state("Ctrl and Shift up");
    printf("## Alt and F4 down over B\n");
    key(VK_LMENU, 0);
    key(VK_F4, 0);
    WaitForSingleObject(thread, 3000);
    pump(500);
    state("B closed");
    printf("## F4 and Alt up\n");
    key(VK_F4, 1);
    key(VK_LMENU, 1);
    pump(300);
    state("Alt+F4 let go");
    printf("## Alt+F4 again\n");
    key(VK_LMENU, 0);
    key(VK_F4, 0);
    key(VK_F4, 1);
    key(VK_LMENU, 1);
    pump(500);
    state("end");
    round2077();
    return 0;
}
