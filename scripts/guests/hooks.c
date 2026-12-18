/* HOOKS.EXE (64-bit) and HOOKS32.EXE (32-bit): which hooks typed keys,
 * clicks and the system's modal loops go past (#801, #802).
 *
 * A popup window "HOOKS" (100,100 300x200, a vertical scroll bar) and, on
 * its thread, WH_KEYBOARD, WH_MOUSE, WH_CBT and WH_MSGFILTER hooks, and
 * WH_KEYBOARD_LL and WH_MOUSE_LL ones for every thread. The input script
 * types and clicks; the window procedure starts the modal loops on keys:
 *   M  MessageBoxA (MB_OKCANCEL)       a dialog's loop  (MSGF_DIALOGBOX)
 *   P  TrackPopupMenu (TPM_RETURNCMD)  a menu's loop    (MSGF_MENU)
 *   V  WM_SYSCOMMAND SC_MOVE           the move loop    (MSGF_SIZE)
 *   Q  PostQuitMessage
 * and a press on the scroll bar's thumb is its loop (MSGF_SCROLLBAR).
 *
 * The hooks refuse: WH_KEYBOARD the B key (HCBT_KEYSKIPPED follows),
 * WH_MOUSE the right button's press (HCBT_CLICKSKIPPED), WH_KEYBOARD_LL
 * the L key, WH_MSGFILTER Escape in every loop (so the box ends with OK,
 * the menu with its item), WH_CBT the end of the move (HCBT_MOVESIZE: the
 * window goes back).
 *
 * Lines: "key CODE VK UP" (WH_KEYBOARD), "mouse CODE MSG HIT" (WH_MOUSE,
 * buttons only), "cbt CODE A B" (KEYSKIPPED: the key; CLICKSKIPPED: the
 * message and hit test; MOVESIZE: the rectangle's left and top), "filter
 * CODE MSG WPARAM" (WH_MSGFILTER, key presses and left button messages),
 * "llkey MSG VK" and "llmouse MSG" (key presses, right button presses),
 * "wnd-..." (the window procedure), "msgbox N", "popup N", "moved LEFT",
 * "vscroll-end" and "done". All numbers in hex.
 *
 * "HOOKS.EXE two" (#803): the low-level hooks of other threads and
 * programs see the input of a window they do not own. A popup window
 * "HOOKS2" (100,100 300x200) with no hooks of its own has the focus;
 * another process ("HOOKS.EXE watch", no window) sets WH_KEYBOARD_LL and
 * WH_MOUSE_LL, then a second thread of this one sets WH_KEYBOARD_LL (so
 * it is asked first). Each hook is called on the thread that set it, and
 * the chain is one across threads and programs (#815): the thread's
 * CallNextHookEx calls the watcher's hook and returns its answer.
 *   thread:  "thr-llkey MSG VK" for presses; refuses R (nobody else
 *            sees it); Z it lets go without CallNextHookEx (the watcher
 *            never sees it); for the others "thr-next VK ANSWER" with
 *            what CallNextHookEx answered, which it returns, but for Y,
 *            which it lets go whatever the watcher said
 *   watch:   "bg-llkey VK FLAGS EXTRA" for presses (FLAGS: LLKHF_INJECTED
 *            0x10, LLKHF_ALTDOWN, LLKHF_EXTENDED), refuses X and Y, and
 *            swallows the Win keys (#814: on bare metal the Start menu
 *            does not open); on S it
 *            sleeps 1.5 s, longer than LowLevelHooksTimeout: the key goes
 *            on after 1 s, the hook is removed ("bg-late", and it ends);
 *            "bg-llmouse MSG FLAGS EXTRA" for right button presses,
 *            "bg-llclick X Y" for left ones (#814: on bare metal a click on
 *            the taskbar too)
 *            (now "bg-llclick X Y FLAGS"); after G ("bg-clamp-on",
 *            #832) it refuses the moves that would take the pointer
 *            right of x = 400 ("bg-clamp X") and lets the others go
 *            ("bg-move X"), 60 lines at most; G again ends that
 * The window: "wnd-key VK", "wnd-char C", "wnd-rbutton"; on I it types J
 * with SendInput (dwExtraInfo 0x5a5a), K with keybd_event (0x77) and
 * clicks the right button with mouse_event (0x99): the hooks see them
 * injected. Q ends it ("done", after "bg-done" of the watcher).
 *
 * #830: the hooks get Shift, Ctrl and Alt as the left or right key
 * (VK_LSHIFT a0 ... VK_RMENU a5; LLKHF_EXTENDED, 1, for the right ones),
 * the window VK_SHIFT, VK_CONTROL or VK_MENU ("wnd-key", "wnd-syskey")
 * and, from GetKeyState, which side is down: "wnd-sides VK LEFT RIGHT".
 * On E the window types the right Ctrl with SendInput (VK_CONTROL with
 * KEYEVENTF_EXTENDEDKEY).
 *
 * #831: what the window types and clicks reaches the shell as the
 * keyboard's and the mouse's (on bare metal; the watcher lets an injected
 * Win key go): on W it types the left Win key with SendInput (Start
 * opens), on T Alt+Tab, on C it moves the pointer to the screen's bottom
 * left corner and clicks there with mouse_event (the taskbar's Menu
 * button; "bg-llclick X Y 1").
 *
 * "HOOKS.EXE inject" (#840) drives itself, for a run on real Windows too
 * (scripts/windows-oracle/guests.py): a popup window "HOOKS3" and a
 * second thread with a WH_KEYBOARD_LL hook; the first thread types one
 * key after another with SendInput, down then up, and says what came of
 * each:
 *   "inj-case N VK SCAN FLAGS"     the KEYBDINPUT (wVk, wScan, dwFlags)
 *   "inj-ll MSG VK SCAN FLAGS"     the hook's wParam and KBDLLHOOKSTRUCT
 *   "inj-wnd MSG WPARAM LPARAM"    the window's key message
 *   "inj-state VK G L R AG AL AR"  for Shift, Ctrl and Alt once the key
 *       is down: GetKeyState of the key without a side, the left and the
 *       right one (1: down), then GetAsyncKeyState of the three
 *   "inj-map VK SCAN"              MapVirtualKeyA(VK, MAPVK_VK_TO_VSC)
 * "inj-fg 1": the window is the foreground one (it gets the keys);
 * "inj-fail N ERROR": SendInput typed nothing. It ends by itself
 * ("done"). */
#include "win.h"

typedef LRESULT(WINAPI *HOOKPROC)(int, WPARAM, LPARAM);
typedef void *HHOOK;
typedef struct {
    DWORD vkCode, scanCode, flags, time;
    UINT_PTR dwExtraInfo;
} KBDLLHOOKSTRUCT;
typedef struct {
    POINT pt;
    DWORD mouseData, flags, time;
    UINT_PTR dwExtraInfo;
} MSLLHOOKSTRUCT;
typedef struct {
    POINT pt;
    HWND hwnd;
    UINT wHitTestCode;
    UINT_PTR dwExtraInfo;
} MOUSEHOOKSTRUCT;

IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT DWORD WINAPI GetCurrentThreadId(void);
IMPORT HHOOK WINAPI SetWindowsHookExA(int, HOOKPROC, HINSTANCE, DWORD);
IMPORT LRESULT WINAPI CallNextHookEx(HHOOK, int, WPARAM, LPARAM);
IMPORT HWND WINAPI SetFocus(HWND);
IMPORT int WINAPI MessageBoxA(HWND, LPCSTR, LPCSTR, UINT);
IMPORT HMENU WINAPI CreatePopupMenu(void);
IMPORT BOOL WINAPI AppendMenuA(HMENU, UINT, UINT_PTR, LPCSTR);
IMPORT BOOL WINAPI TrackPopupMenu(HMENU, UINT, int, int, int, HWND, const RECT *);
IMPORT BOOL WINAPI DestroyMenu(HMENU);
IMPORT LRESULT WINAPI SendMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI GetWindowRect(HWND, RECT *);
IMPORT int WINAPI SetScrollRange(HWND, int, int, int, BOOL);
IMPORT LPCSTR WINAPI GetCommandLineA(void);
IMPORT DWORD WINAPI GetModuleFileNameA(HMODULE, char *, DWORD);
IMPORT BOOL WINAPI CreateProcessA(LPCSTR, char *, void *, void *, BOOL, DWORD, void *, LPCSTR, void *, void *);
IMPORT HANDLE WINAPI CreateThread(void *, UINT_PTR, DWORD(WINAPI *)(void *), void *, DWORD, DWORD *);
IMPORT HANDLE WINAPI CreateEventA(void *, BOOL, BOOL, LPCSTR);
IMPORT HANDLE WINAPI OpenEventA(DWORD, BOOL, LPCSTR);
IMPORT BOOL WINAPI SetEvent(HANDLE);
IMPORT DWORD WINAPI WaitForSingleObject(HANDLE, DWORD);
IMPORT void WINAPI Sleep(DWORD);
IMPORT UINT WINAPI SendInput(UINT, void *, int);
IMPORT void WINAPI keybd_event(BYTE, BYTE, DWORD, UINT_PTR);
IMPORT void WINAPI mouse_event(DWORD, DWORD, DWORD, DWORD, UINT_PTR);
IMPORT short WINAPI GetKeyState(int);
IMPORT short WINAPI GetAsyncKeyState(int);
IMPORT UINT WINAPI MapVirtualKeyA(UINT, UINT);
IMPORT BOOL WINAPI PeekMessageA(MSG *, HWND, UINT, UINT, UINT);
IMPORT BOOL WINAPI SetForegroundWindow(HWND);
IMPORT HWND WINAPI GetForegroundWindow(void);
IMPORT DWORD WINAPI GetLastError(void);
IMPORT BOOL WINAPI PostThreadMessageA(DWORD, UINT, WPARAM, LPARAM);

#define WS_POPUP 0x80000000
#define WS_VSCROLL 0x00200000
#define WM_KEYDOWN 0x0100
#define WM_KEYUP 0x0101
#define WM_CHAR 0x0102
#define WM_SYSKEYDOWN 0x0104
#define WM_SYSCOMMAND 0x0112
#define WM_VSCROLL 0x0115
#define WM_LBUTTONDOWN 0x0201
#define WM_LBUTTONUP 0x0202
#define WM_RBUTTONDOWN 0x0204
#define WM_NCLBUTTONDOWN 0x00A1
#define WM_NCLBUTTONUP 0x00A2
#define WH_MSGFILTER (-1)
#define WH_KEYBOARD 2
#define WH_CBT 5
#define WH_MOUSE 7
#define WH_KEYBOARD_LL 13
#define WH_MOUSE_LL 14
#define HCBT_MOVESIZE 0
#define HCBT_CLICKSKIPPED 6
#define HCBT_KEYSKIPPED 7
#define TPM_RETURNCMD 0x0100
#define SB_VERT 1
#define TRUE 1
#define FALSE 0

void *memset(void *d, int c, UINT_PTR n) {
    BYTE *p = d;
    while (n--) *p++ = (BYTE)c;
    return d;
}
void *memcpy(void *d, const void *s, UINT_PTR n) {
    BYTE *p = d;
    const BYTE *q = s;
    while (n--) *p++ = *q++;
    return d;
}

/* "WORD A B ...": the `count` numbers of `values` in hex. */
static void say_all(const char *word, int count, const UINT_PTR *values) {
    char line[192];
    int used = 0;
    while (*word) line[used++] = *word++;
    for (int i = 0; i < count; i++) {
        UINT_PTR value = values[i];
        line[used++] = ' ';
        char digits[16];
        int n = 0;
        do {
            digits[n++] = "0123456789abcdef"[value & 0xF];
            value >>= 4;
        } while (value);
        while (n) line[used++] = digits[--n];
    }
    line[used++] = '\n';
    DWORD written;
    WriteFile(GetStdHandle((DWORD)-11), line, (DWORD)used, &written, 0);
}

/* "WORD A B C": the numbers in hex, as many as `count`. */
static void say(const char *word, int count, UINT_PTR a, UINT_PTR b, UINT_PTR c) {
    UINT_PTR values[3] = {a, b, c};
    say_all(word, count, values);
}

static HWND window;

static LRESULT WINAPI keyboard(int code, WPARAM wparam, LPARAM lparam) {
    say("key", 3, (UINT_PTR)code, wparam, ((UINT_PTR)lparam >> 31) & 1);
    if (code >= 0 && wparam == 'B') return 1;
    return CallNextHookEx(0, code, wparam, lparam);
}

static LRESULT WINAPI mouse(int code, WPARAM wparam, LPARAM lparam) {
    const MOUSEHOOKSTRUCT *hook = (const MOUSEHOOKSTRUCT *)lparam;
    if (wparam != 0x200 && wparam != 0xA0) say("mouse", 3, (UINT_PTR)code, wparam, hook->wHitTestCode);
    if (code >= 0 && wparam == WM_RBUTTONDOWN) return 1;
    return CallNextHookEx(0, code, wparam, lparam);
}

static LRESULT WINAPI cbt(int code, WPARAM wparam, LPARAM lparam) {
    if (code == HCBT_KEYSKIPPED) say("cbt", 3, (UINT_PTR)code, wparam, 0);
    if (code == HCBT_CLICKSKIPPED) say("cbt", 3, (UINT_PTR)code, wparam, ((const MOUSEHOOKSTRUCT *)lparam)->wHitTestCode);
    if (code == HCBT_MOVESIZE) {
        const RECT *rect = (const RECT *)lparam;
        say("cbt", 3, (UINT_PTR)code, (UINT_PTR)rect->left, (UINT_PTR)rect->top);
        return 1;
    }
    return CallNextHookEx(0, code, wparam, lparam);
}

static LRESULT WINAPI filter(int code, WPARAM wparam, LPARAM lparam) {
    const MSG *msg = (const MSG *)lparam;
    UINT m = msg->message;
    if (m == WM_KEYDOWN || m == WM_LBUTTONDOWN || m == WM_LBUTTONUP) say("filter", 3, (UINT_PTR)code, m, msg->wParam);
    if (code >= 0 && m == WM_KEYDOWN && msg->wParam == 0x1B) return 1;
    return CallNextHookEx(0, code, wparam, lparam);
}

static LRESULT WINAPI low_keyboard(int code, WPARAM wparam, LPARAM lparam) {
    const KBDLLHOOKSTRUCT *hook = (const KBDLLHOOKSTRUCT *)lparam;
    if (!(hook->flags & 0x80)) say("llkey", 2, wparam, hook->vkCode, 0);
    if (code >= 0 && hook->vkCode == 'L') return 1;
    return CallNextHookEx(0, code, wparam, lparam);
}

static LRESULT WINAPI low_mouse(int code, WPARAM wparam, LPARAM lparam) {
    if (wparam == WM_RBUTTONDOWN) say("llmouse", 1, wparam, 0, 0);
    return CallNextHookEx(0, code, wparam, lparam);
}

static LRESULT WINAPI proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    switch (msg) {
    case WM_KEYDOWN:
        say("wnd-key", 1, wparam, 0, 0);
        if (wparam == 'M') say("msgbox", 1, (UINT_PTR)MessageBoxA(hwnd, "Hooks", "HOOKSBOX", 1), 0, 0);
        if (wparam == 'P') {
            HMENU menu = CreatePopupMenu();
            AppendMenuA(menu, 0, 101, "&Item");
            AppendMenuA(menu, 0, 102, "&Other");
            say("popup", 1, (UINT_PTR)TrackPopupMenu(menu, TPM_RETURNCMD, 150, 150, 0, hwnd, 0), 0, 0);
            DestroyMenu(menu);
        }
        if (wparam == 'V') {
            SendMessageA(hwnd, WM_SYSCOMMAND, 0xF010, 0);
            RECT rect;
            GetWindowRect(hwnd, &rect);
            say("moved", 1, (UINT_PTR)rect.left, 0, 0);
        }
        if (wparam == 'Q') PostQuitMessage(0);
        return 0;
    case WM_CHAR:
        say("wnd-char", 1, wparam, 0, 0);
        return 0;
    case WM_LBUTTONDOWN:
        say("wnd-lbutton", 0, 0, 0, 0);
        return 0;
    case WM_RBUTTONDOWN:
        say("wnd-rbutton", 0, 0, 0, 0);
        return 0;
    case WM_VSCROLL:
        if ((wparam & 0xFFFF) == 8) say("vscroll-end", 0, 0, 0, 0);
        return 0;
    case WM_DESTROY:
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wparam, lparam);
}

/* ── "two" and "watch" (#803) ───────────────────────────────────────── */

typedef struct {
    WORD wVk, wScan;
    DWORD dwFlags, time;
    UINT_PTR dwExtraInfo;
} KEYBDINPUT;
typedef struct {
    LONG dx, dy;
    DWORD mouseData, dwFlags, time;
    UINT_PTR dwExtraInfo;
} MOUSEINPUT;
typedef struct {
    DWORD type;
    union {
        MOUSEINPUT mi;
        KEYBDINPUT ki;
    } u;
} INPUT;
typedef struct {
    HANDLE hProcess, hThread;
    DWORD dwProcessId, dwThreadId;
} PROCESS_INFORMATION;

#define KEYEVENTF_EXTENDEDKEY 1
#define KEYEVENTF_KEYUP 2
#define MOUSEEVENTF_MOVE 0x1
#define MOUSEEVENTF_LEFTDOWN 0x2
#define MOUSEEVENTF_LEFTUP 0x4
#define MOUSEEVENTF_ABSOLUTE 0x8000
#define MOUSEEVENTF_RIGHTDOWN 0x8
#define MOUSEEVENTF_RIGHTUP 0x10

static int has_word(const char *line, const char *word) {
    for (; *line; line++) {
        const char *a = line, *b = word;
        while (*b && *a == *b) a++, b++;
        if (!*b) return 1;
    }
    return 0;
}

/* The watcher keeps the pointer left of x = 400 (#832), and how many
 * lines it may still say about it. */
static int clamp, clamp_lines;

static LRESULT WINAPI watch_keyboard(int code, WPARAM wparam, LPARAM lparam) {
    const KBDLLHOOKSTRUCT *hook = (const KBDLLHOOKSTRUCT *)lparam;
    if (code >= 0 && !(hook->flags & 0x80)) {
        say("bg-llkey", 3, hook->vkCode, hook->flags, hook->dwExtraInfo);
        if (hook->vkCode == 'X' || hook->vkCode == 'Y') return 1;
        if (hook->vkCode == 'G') {
            clamp = !clamp;
            clamp_lines = 60;
            say(clamp ? "bg-clamp-on" : "bg-clamp-off", 0, 0, 0, 0);
        }
        if (hook->vkCode == 'S') {
            /* Past LowLevelHooksTimeout: the key goes on without us. */
            Sleep(1500);
            say("bg-late", 0, 0, 0, 0);
            PostQuitMessage(0);
        }
    }
    /* The keyboard's Win keys, down and up: the shell never sees them.
     * One a program typed (LLKHF_INJECTED) goes on. */
    if (code >= 0 && (hook->vkCode == 0x5B || hook->vkCode == 0x5C) && !(hook->flags & 0x10)) return 1;
    return CallNextHookEx(0, code, wparam, lparam);
}

static LRESULT WINAPI watch_mouse(int code, WPARAM wparam, LPARAM lparam) {
    const MSLLHOOKSTRUCT *hook = (const MSLLHOOKSTRUCT *)lparam;
    if (code >= 0 && wparam == WM_RBUTTONDOWN) say("bg-llmouse", 3, wparam, hook->flags, hook->dwExtraInfo);
    if (code >= 0 && wparam == WM_LBUTTONDOWN) say("bg-llclick", 3, (UINT_PTR)hook->pt.x, (UINT_PTR)hook->pt.y, hook->flags);
    if (code >= 0 && clamp && wparam == 0x200) {
        int refused = hook->pt.x > 400;
        if (clamp_lines > 0) {
            clamp_lines--;
            say(refused ? "bg-clamp" : "bg-move", 1, (UINT_PTR)hook->pt.x, 0, 0);
        }
        if (refused) return 1;
    }
    return CallNextHookEx(0, code, wparam, lparam);
}

/* The watcher: another program's hooks, no window. */
static void watch(HINSTANCE instance) {
    int set = (SetWindowsHookExA(WH_KEYBOARD_LL, watch_keyboard, instance, 0) != 0) +
              (SetWindowsHookExA(WH_MOUSE_LL, watch_mouse, instance, 0) != 0);
    say("bg-hooks", 1, (UINT_PTR)set, 0, 0);
    SetEvent(OpenEventA(0x1F0003, FALSE, "OtwHooksWatching"));
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) DispatchMessageA(&msg);
    say("bg-done", 0, 0, 0, 0);
    ExitProcess(0);
}

static HANDLE thread_ready;

static LRESULT WINAPI thread_keyboard(int code, WPARAM wparam, LPARAM lparam) {
    const KBDLLHOOKSTRUCT *hook = (const KBDLLHOOKSTRUCT *)lparam;
    int press = code >= 0 && !(hook->flags & 0x80);
    DWORD vk = hook->vkCode;
    if (press) {
        say("thr-llkey", 2, wparam, vk, 0);
        if (vk == 'R') return 1;
        if (vk == 'Z') return 0;
    }
    LRESULT next = CallNextHookEx(0, code, wparam, lparam);
    if (press) {
        say("thr-next", 2, vk, (UINT_PTR)next, 0);
        if (vk == 'Y') return 0;
    }
    return next;
}

/* A second thread of this program: its hook is called here. */
static DWORD WINAPI hook_thread(void *instance) {
    say("thr-hooks", 1, SetWindowsHookExA(WH_KEYBOARD_LL, thread_keyboard, (HINSTANCE)instance, 0) != 0, 0, 0);
    SetEvent(thread_ready);
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) DispatchMessageA(&msg);
    return 0;
}

/* One key typed with SendInput: down, or up. */
static void type_key(WORD vk, DWORD flags) {
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = 1;
    in.u.ki.wVk = vk;
    in.u.ki.dwFlags = flags;
    SendInput(1, &in, sizeof(INPUT));
}

/* Which side of Shift, Ctrl or Alt is down, as GetKeyState has it. */
static void say_sides(WPARAM vk) {
    int left = vk == 0x10 ? 0xA0 : vk == 0x11 ? 0xA2 : 0xA4;
    say("wnd-sides", 3, vk, (GetKeyState(left) >> 15) & 1, (GetKeyState(left + 1) >> 15) & 1);
}

static LRESULT WINAPI two_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    switch (msg) {
    case WM_SYSKEYDOWN:
        if (wparam == 0x12) {
            say("wnd-syskey", 1, wparam, 0, 0);
            say_sides(wparam);
        }
        break;
    case WM_KEYDOWN:
        say("wnd-key", 1, wparam, 0, 0);
        if (wparam == 0x10 || wparam == 0x11) say_sides(wparam);
        if (wparam == 'E') {
            type_key(0x11, KEYEVENTF_EXTENDEDKEY);
            type_key(0x11, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
        }
        if (wparam == 'W') {
            type_key(0x5B, 0);
            type_key(0x5B, KEYEVENTF_KEYUP);
        }
        if (wparam == 'T') {
            type_key(0x12, 0);
            type_key(0x09, 0);
            type_key(0x09, KEYEVENTF_KEYUP);
            type_key(0x12, KEYEVENTF_KEYUP);
        }
        if (wparam == 'C') {
            mouse_event(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, 1500, 64500, 0, 0x31);
            mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0x31);
            mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0x31);
        }
        if (wparam == 'I') {
            INPUT in[2];
            memset(in, 0, sizeof in);
            in[0].type = in[1].type = 1;
            in[0].u.ki.wVk = in[1].u.ki.wVk = 'J';
            in[1].u.ki.dwFlags = KEYEVENTF_KEYUP;
            in[0].u.ki.dwExtraInfo = in[1].u.ki.dwExtraInfo = 0x5a5a;
            say("sendinput", 1, SendInput(2, in, sizeof(INPUT)), 0, 0);
            keybd_event('K', 0, 0, 0x77);
            keybd_event('K', 0, KEYEVENTF_KEYUP, 0x77);
            mouse_event(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0, 0x99);
            mouse_event(MOUSEEVENTF_RIGHTUP, 0, 0, 0, 0x99);
        }
        if (wparam == 'Q') PostQuitMessage(0);
        return 0;
    case WM_CHAR:
        say("wnd-char", 1, wparam, 0, 0);
        return 0;
    case WM_RBUTTONDOWN:
        say("wnd-rbutton", 0, 0, 0, 0);
        return 0;
    case WM_DESTROY:
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wparam, lparam);
}

static void two(HINSTANCE instance) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = two_proc;
    wc.hInstance = instance;
    wc.lpszClassName = "OtwHooks2";
    RegisterClassA(&wc);
    window = CreateWindowExA(0, "OtwHooks2", "HOOKS2", WS_POPUP | WS_VISIBLE, 100, 100, 300, 200, 0, 0, instance, 0);
    SetFocus(window);
    /* The watcher first, then this program's second thread: the
     * thread's hook is the later one, asked first. */
    HANDLE watching = CreateEventA(0, TRUE, FALSE, "OtwHooksWatching");
    char exe[260], line[300];
    GetModuleFileNameA(0, exe, sizeof exe);
    int n = 0;
    line[n++] = '"';
    for (const char *p = exe; *p; p++) line[n++] = *p;
    const char *rest = "\" watch";
    while (*rest) line[n++] = *rest++;
    line[n] = 0;
    BYTE startup[104];
    memset(startup, 0, sizeof startup);
    *(DWORD *)startup = sizeof(void *) == 8 ? 104 : 68;
    PROCESS_INFORMATION pi;
    if (!CreateProcessA(exe, line, 0, 0, FALSE, 0, 0, 0, startup, &pi)) say("no-watcher", 0, 0, 0, 0);
    WaitForSingleObject(watching, 10000);
    thread_ready = CreateEventA(0, TRUE, FALSE, 0);
    DWORD id;
    CreateThread(0, 0, hook_thread, instance, 0, &id);
    WaitForSingleObject(thread_ready, 10000);
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    WaitForSingleObject(pi.hProcess, 10000);
    say("done", 0, 0, 0, 0);
    ExitProcess(0);
}

/* ── "inject" (#840) ────────────────────────────────────────────────── */

#define KEYEVENTF_UNICODE 4
#define KEYEVENTF_SCANCODE 8
#define WM_SYSKEYUP 0x0105

static LRESULT WINAPI inject_keyboard(int code, WPARAM wparam, LPARAM lparam) {
    const KBDLLHOOKSTRUCT *hook = (const KBDLLHOOKSTRUCT *)lparam;
    if (code >= 0) {
        UINT_PTR values[4] = {wparam, hook->vkCode, hook->scanCode, hook->flags};
        say_all("inj-ll", 4, values);
    }
    return CallNextHookEx(0, code, wparam, lparam);
}

static DWORD WINAPI inject_thread(void *instance) {
    say("inj-hook", 1, SetWindowsHookExA(WH_KEYBOARD_LL, inject_keyboard, (HINSTANCE)instance, 0) != 0, 0, 0);
    SetEvent(thread_ready);
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) DispatchMessageA(&msg);
    return 0;
}

static LRESULT WINAPI inject_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    switch (msg) {
    case WM_KEYDOWN:
    case WM_KEYUP:
    case WM_SYSKEYDOWN:
    case WM_SYSKEYUP:
        say("inj-wnd", 3, msg, wparam, (UINT_PTR)(DWORD)lparam);
        return 0;
    case WM_SYSCOMMAND:
        /* Alt let go would open the window's menu. */
        if ((wparam & 0xFFF0) == 0xF100) return 0;
        break;
    case WM_DESTROY:
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wparam, lparam);
}

/* The window's messages for a moment: what the key typed became. */
static void inject_pump(void) {
    for (int i = 0; i < 6; i++) {
        MSG msg;
        while (PeekMessageA(&msg, 0, 0, 0, 1)) DispatchMessageA(&msg);
        Sleep(10);
    }
}

static int inject_number;

static void inject_send(WORD vk, WORD scan, DWORD flags) {
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = 1;
    in.u.ki.wVk = vk;
    in.u.ki.wScan = scan;
    in.u.ki.dwFlags = flags;
    if (SendInput(1, &in, sizeof(INPUT)) != 1) say("inj-fail", 2, (UINT_PTR)inject_number, GetLastError(), 0);
    inject_pump();
}

/* One key down and up; `family`: VK_SHIFT, VK_CONTROL or VK_MENU whose
 * states to tell while it is down (0: none). */
static void inject_case(WORD vk, WORD scan, DWORD flags, int family) {
    UINT_PTR head[4] = {(UINT_PTR)++inject_number, vk, scan, flags};
    say_all("inj-case", 4, head);
    inject_send(vk, scan, flags);
    if (family) {
        int left = family == 0x10 ? 0xA0 : family == 0x11 ? 0xA2 : 0xA4;
        UINT_PTR values[7] = {(UINT_PTR)family,
                              (GetKeyState(family) >> 15) & 1,
                              (GetKeyState(left) >> 15) & 1,
                              (GetKeyState(left + 1) >> 15) & 1,
                              (GetAsyncKeyState(family) >> 15) & 1,
                              (GetAsyncKeyState(left) >> 15) & 1,
                              (GetAsyncKeyState(left + 1) >> 15) & 1};
        say_all("inj-state", 7, values);
    }
    inject_send(vk, scan, flags | KEYEVENTF_KEYUP);
}

static void inject(HINSTANCE instance) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = inject_proc;
    wc.hInstance = instance;
    wc.lpszClassName = "OtwHooks3";
    RegisterClassA(&wc);
    window = CreateWindowExA(0, "OtwHooks3", "HOOKS3", WS_POPUP | WS_VISIBLE, 100, 100, 300, 200, 0, 0, instance, 0);
    SetForegroundWindow(window);
    SetFocus(window);
    thread_ready = CreateEventA(0, TRUE, FALSE, 0);
    DWORD id;
    HANDLE thread = CreateThread(0, 0, inject_thread, instance, 0, &id);
    WaitForSingleObject(thread_ready, 10000);
    inject_pump();
    say("inj-fg", 1, GetForegroundWindow() == window, 0, 0);
    static const WORD mapped[] = {0x10, 0xA0, 0xA1, 0x11, 0xA2, 0xA3, 0x12, 0xA4, 0xA5, 0x41, 0x0D, 0x25, 0x2D, 0x60};
    for (int i = 0; i < (int)(sizeof mapped / sizeof *mapped); i++) say("inj-map", 2, mapped[i], MapVirtualKeyA(mapped[i], 0), 0);
    const DWORD E = KEYEVENTF_EXTENDEDKEY, S = KEYEVENTF_SCANCODE;
    /* Shift, Ctrl and Alt without a side, and with one; plain and with
     * KEYEVENTF_EXTENDEDKEY; no scan code. */
    for (int family = 0x10; family <= 0x12; family++) {
        int left = family == 0x10 ? 0xA0 : family == 0x11 ? 0xA2 : 0xA4;
        inject_case((WORD)family, 0, 0, family);
        inject_case((WORD)family, 0, E, family);
        inject_case((WORD)left, 0, 0, family);
        inject_case((WORD)left, 0, E, family);
        inject_case((WORD)(left + 1), 0, 0, family);
        inject_case((WORD)(left + 1), 0, E, family);
    }
    /* With the scan code of the key, and of the other side's. */
    inject_case(0x10, 0x2A, 0, 0x10);
    inject_case(0x10, 0x36, 0, 0x10);
    inject_case(0xA1, 0x36, 0, 0x10);
    inject_case(0xA0, 0x36, 0, 0x10);
    inject_case(0x11, 0x1D, 0, 0x11);
    inject_case(0x11, 0x1D, E, 0x11);
    inject_case(0x12, 0x38, E, 0x12);
    /* Other keys: no scan code, their own, another key's, one above a
     * byte; KEYEVENTF_EXTENDEDKEY on keys of either set. */
    inject_case('A', 0, 0, 0);
    inject_case('A', 0x1E, 0, 0);
    inject_case('A', 0x55, 0, 0);
    inject_case('A', 0x1234, 0, 0);
    inject_case('A', 0x9E, 0, 0);
    inject_case('A', 0, E, 0);
    inject_case('A', 0x1E, E, 0);
    inject_case(0x0D, 0, 0, 0);
    inject_case(0x0D, 0x1C, E, 0);
    inject_case(0x25, 0, 0, 0);
    inject_case(0x25, 0, E, 0);
    inject_case(0x25, 0x4B, E, 0);
    inject_case(0x2D, 0, 0, 0);
    inject_case(0x64, 0, 0, 0);
    inject_case(0x09, 0, 0, 0);
    /* KEYEVENTF_SCANCODE: the key is the scan code's. */
    inject_case(0, 0x1E, S, 0);
    inject_case('B', 0x1E, S, 0);
    inject_case(0, 0x2A, S, 0x10);
    inject_case(0, 0x36, S, 0x10);
    inject_case(0, 0x36, S | E, 0x10);
    inject_case(0, 0x1D, S, 0x11);
    inject_case(0, 0x1D, S | E, 0x11);
    inject_case(0, 0xE01D, S, 0x11);
    inject_case(0, 0x38, S, 0x12);
    inject_case(0, 0x38, S | E, 0x12);
    inject_case(0, 0x1C, S, 0);
    inject_case(0, 0x1C, S | E, 0);
    inject_case(0, 0x4B, S, 0);
    inject_case(0, 0x4B, S | E, 0);
    inject_case(0, 0x52, S, 0);
    inject_case(0, 0x52, S | E, 0);
    inject_case(0, 0x9E, S, 0);
    inject_case(0, 0x7F, S, 0);
    inject_case(0, 0, S, 0);
    /* KEYEVENTF_UNICODE: a character, VK_PACKET. */
    inject_case(0, 0x17C, KEYEVENTF_UNICODE, 0);
    /* Nothing at all. */
    inject_case(0, 0, 0, 0);
    PostThreadMessageA(id, 0x0012, 0, 0);
    WaitForSingleObject(thread, 10000);
    say("done", 0, 0, 0, 0);
    ExitProcess(0);
}

void start(void) {
    HINSTANCE instance = GetModuleHandleA(0);
    const char *command = GetCommandLineA();
    if (has_word(command, " watch")) watch(instance);
    if (has_word(command, " two")) two(instance);
    if (has_word(command, " inject")) inject(instance);
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = instance;
    wc.lpszClassName = "OtwHooks";
    RegisterClassA(&wc);
    window = CreateWindowExA(0, "OtwHooks", "HOOKS", WS_POPUP | WS_VISIBLE | WS_VSCROLL, 100, 100, 300, 200, 0, 0, instance, 0);
    SetScrollRange(window, SB_VERT, 0, 100, 0);
    SetFocus(window);
    DWORD thread = GetCurrentThreadId();
    int set = (SetWindowsHookExA(WH_KEYBOARD, keyboard, 0, thread) != 0) + (SetWindowsHookExA(WH_MOUSE, mouse, 0, thread) != 0) +
              (SetWindowsHookExA(WH_CBT, cbt, 0, thread) != 0) + (SetWindowsHookExA(WH_MSGFILTER, filter, 0, thread) != 0) +
              (SetWindowsHookExA(WH_KEYBOARD_LL, low_keyboard, instance, 0) != 0) +
              (SetWindowsHookExA(WH_MOUSE_LL, low_mouse, instance, 0) != 0);
    say("hooks", 1, (UINT_PTR)set, 0, 0);
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    say("done", 0, 0, 0, 0);
    ExitProcess(0);
}
