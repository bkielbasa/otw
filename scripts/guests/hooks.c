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
 * "vscroll-end" and "done". All numbers in hex. */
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

#define WS_POPUP 0x80000000
#define WS_VSCROLL 0x00200000
#define WM_KEYDOWN 0x0100
#define WM_KEYUP 0x0101
#define WM_CHAR 0x0102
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

/* "WORD A B C": the numbers in hex, as many as `count`. */
static void say(const char *word, int count, UINT_PTR a, UINT_PTR b, UINT_PTR c) {
    char line[96];
    int used = 0;
    while (*word) line[used++] = *word++;
    UINT_PTR values[3] = {a, b, c};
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

void start(void) {
    HINSTANCE instance = GetModuleHandleA(0);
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
