/* altkeys2233: what a window that handles Alt itself (a browser drawing
   its own menu bar) sees of Alt, Alt+F, the right Alt and F10 (#2233).

   One top-level window A without a menu, the foreground one; SendInput
   types each sequence, all its keys at once, then the messages are
   taken. Printed:

   T: what TranslateMessage answers for each key and character message,
      before it is dispatched.
   A: each key and character message the window procedure gets, with
      GetKeyState, GetKeyboardState and GetAsyncKeyState (its 0x8000 bit)
      of Alt, the left Alt, the right Alt, Ctrl and the left Ctrl, and for
      a key-down the next key or character message waiting for the window
      (PeekMessage WM_KEYFIRST..WM_KEYLAST, PM_NOREMOVE | PM_NOYIELD: how
      such a program looks for the key's character).

   Twice: "eat", the procedure answers the key and character messages
   itself (no DefWindowProc: no WM_SYSCOMMAND follows), and "def", it
   passes them to DefWindowProc and lets SC_KEYMENU run: the menu loop's
   messages are printed, and an Esc typed 200 ms into the loop (from a
   timer the loop hands out) leaves it.

   First: MapVirtualKeyEx of Alt's scan code and virtual keys, and
   ToUnicodeEx of F with Alt held, in the thread's layout.

   cl /MT altkeys2233.c user32.lib */
#include <windows.h>
#include <stdio.h>

static HWND a;
static int eat;

static const char *name(UINT msg) {
    switch (msg) {
    case WM_KEYDOWN: return "WM_KEYDOWN";
    case WM_KEYUP: return "WM_KEYUP";
    case WM_SYSKEYDOWN: return "WM_SYSKEYDOWN";
    case WM_SYSKEYUP: return "WM_SYSKEYUP";
    case WM_CHAR: return "WM_CHAR";
    case WM_SYSCHAR: return "WM_SYSCHAR";
    case WM_DEADCHAR: return "WM_DEADCHAR";
    case WM_SYSDEADCHAR: return "WM_SYSDEADCHAR";
    case WM_SYSCOMMAND: return "WM_SYSCOMMAND";
    case WM_ENTERMENULOOP: return "WM_ENTERMENULOOP";
    case WM_EXITMENULOOP: return "WM_EXITMENULOOP";
    case WM_INITMENU: return "WM_INITMENU";
    case WM_INITMENUPOPUP: return "WM_INITMENUPOPUP";
    case WM_MENUSELECT: return "WM_MENUSELECT";
    case WM_MENUCHAR: return "WM_MENUCHAR";
    case WM_CAPTURECHANGED: return "WM_CAPTURECHANGED";
    default: return NULL;
    }
}

static int is_key(UINT msg) { return msg >= WM_KEYFIRST && msg <= WM_SYSDEADCHAR; }

static const int vks[] = {VK_MENU, VK_LMENU, VK_RMENU, VK_CONTROL, VK_LCONTROL};
static const char *const vk_names[] = {"alt", "lalt", "ralt", "ctrl", "lctrl"};
#define NVK 5

/* Esc typed while the menu loop SC_KEYMENU started runs (the loop is
   inside DefWindowProc: the sequence's own code does not run until it
   ends). */
static void esc_in_loop(void) {
    INPUT in[2] = {0};
    in[0].type = in[1].type = INPUT_KEYBOARD;
    in[0].ki.wVk = in[1].ki.wVk = VK_ESCAPE;
    in[0].ki.wScan = in[1].ki.wScan = 1;
    in[1].ki.dwFlags = KEYEVENTF_KEYUP;
    printf("-- SendInput Esc down and up in the menu loop: %u\n", SendInput(2, in, sizeof in[0]));
    fflush(stdout);
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *n = name(msg);
    if (msg == WM_ENTERMENULOOP)
        SetTimer(hwnd, 1, 200, NULL);
    if (msg == WM_TIMER && wp == 1) {
        KillTimer(hwnd, 1);
        esc_in_loop();
        return 0;
    }
    if (n && is_key(msg)) {
        BYTE kb[256] = {0};
        printf("A: %s %04Ix %08Ix ks", n, wp, lp);
        for (int i = 0; i < NVK; i++)
            printf(" %s %04hX", vk_names[i], GetKeyState(vks[i]));
        GetKeyboardState(kb);
        printf(" | kb");
        for (int i = 0; i < NVK; i++)
            printf(" %s %02X", vk_names[i], kb[vks[i]]);
        printf(" | as");
        for (int i = 0; i < NVK; i++)
            printf(" %s %04hX", vk_names[i], GetAsyncKeyState(vks[i]) & 0x8000);
        if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) {
            MSG next;
            if (PeekMessageA(&next, hwnd, WM_KEYFIRST, WM_KEYLAST, PM_NOREMOVE | PM_NOYIELD))
                printf(" | next %s %04Ix %08Ix", name(next.message) ? name(next.message) : "other", next.wParam, next.lParam);
            else
                printf(" | next none");
        }
        printf("\n");
        fflush(stdout);
        if (eat)
            return 0;
    } else if (n) {
        /* (WM_INITMENU's and WM_MENUSELECT's handles are not printed: only whether there is one.) */
        if (msg == WM_INITMENU || msg == WM_INITMENUPOPUP)
            printf("A: %s menu %d %08Ix\n", n, wp != 0, lp);
        else if (msg == WM_MENUSELECT)
            printf("A: %s %08Ix menu %d\n", n, wp, lp != 0);
        else if (msg == WM_CAPTURECHANGED)
            printf("A: %s to %s\n", n, lp == 0 ? "none" : (HWND)lp == a ? "A" : "other");
        else
            printf("A: %s %04Ix %08Ix\n", n, wp, lp);
        fflush(stdout);
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static void pump(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    for (;;) {
        MSG m;
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) {
            BOOL translated = TranslateMessage(&m);
            if (is_key(m.message)) {
                printf("T: %s %04Ix -> %d\n", name(m.message), m.wParam, translated);
                fflush(stdout);
            }
            DispatchMessageA(&m);
        }
        DWORD now = GetTickCount();
        if ((int)(end - now) <= 0)
            break;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
    }
}

#define UP 0x10000
#define EXT 0x20000

static void key(int k) {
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

static void state(const char *when) {
    HWND fg = GetForegroundWindow();
    printf("== %s: foreground %s, focus %s, capture %s\n", when, fg == a ? "A" : fg ? "other" : "none", GetFocus() == a ? "A" : GetFocus() ? "other" : "none",
           GetCapture() == a ? "A" : GetCapture() ? "other" : "none");
    fflush(stdout);
}

static void sequence(const char *title, const int *keys) {
    printf("## %s\n", title);
    for (; *keys; keys++)
        key(*keys);
    pump(600);
    state(title);
}

static void round(const char *title) {
    static const int alt_alone[] = {VK_LMENU, VK_LMENU | UP, 0};
    static const int alt_f[] = {VK_LMENU, 'F', 'F' | UP, VK_LMENU | UP, 0};
    static const int alt_shift_f[] = {VK_LMENU, VK_LSHIFT, 'F', 'F' | UP, VK_LSHIFT | UP, VK_LMENU | UP, 0};
    static const int ralt_alone[] = {VK_RMENU | EXT, VK_RMENU | EXT | UP, 0};
    static const int ralt_f[] = {VK_RMENU | EXT, 'F', 'F' | UP, VK_RMENU | EXT | UP, 0};
    static const int alt_twice[] = {VK_LMENU, VK_LMENU, VK_LMENU | UP, 0};
    static const int f10[] = {VK_F10, VK_F10 | UP, 0};
    static const int alt_down_arrow[] = {VK_LMENU, VK_DOWN | EXT, VK_DOWN | EXT | UP, VK_LMENU | UP, 0};
    static const int f_alone[] = {'F', 'F' | UP, 0};
    printf("#### %s\n", title);
    sequence("Alt alone", alt_alone);
    sequence("Alt+F", alt_f);
    sequence("Alt+Shift+F", alt_shift_f);
    sequence("Right Alt alone", ralt_alone);
    sequence("Right Alt+F", ralt_f);
    sequence("Alt held (a repeat), let go", alt_twice);
    sequence("F10", f10);
    sequence("Alt+Down", alt_down_arrow);
    sequence("F", f_alone);
}

/* A loop that never ends is told, not waited for. */
static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(90000);
    printf("== watchdog: still running after 90 s\n");
    fflush(stdout);
    ExitProcess(3);
}

int main(void) {
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "altkeys2233";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    a = CreateWindowExA(0, "altkeys2233", "A", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(a);
    pump(300);
    state("A made");

    HKL hkl = GetKeyboardLayout(0);
    printf("== layout %08Ix\n", (UINT_PTR)hkl & 0xFFFFFFFF);
    static const UINT codes[] = {0x38, 0xE038, VK_MENU, VK_LMENU, VK_RMENU};
    for (int i = 0; i < 5; i++) {
        printf("MapVirtualKeyEx %04X:", codes[i]);
        for (UINT type = 0; type <= 4; type++)
            printf(" type %u %04X", type, MapVirtualKeyExA(codes[i], type, hkl));
        printf("\n");
    }
    for (int shift = 0; shift < 2; shift++) {
        for (UINT flags = 0; flags < 2; flags++) {
            BYTE kb[256] = {0};
            WCHAR out[8] = {0};
            kb[VK_MENU] = kb[VK_LMENU] = 0x80;
            if (shift)
                kb[VK_SHIFT] = kb[VK_LSHIFT] = 0x80;
            int n = ToUnicodeEx('F', 0x21, kb, out, 8, flags, hkl);
            printf("ToUnicodeEx F, Alt held%s, flags %u: %d %04X\n", shift ? " with Shift" : "", flags, n, out[0]);
        }
    }
    fflush(stdout);

    eat = 1;
    round("eat: the procedure answers the keys itself");
    eat = 0;
    round("def: the keys go to DefWindowProc");
    return 0;
}
