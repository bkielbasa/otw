/* hotkey2438: RegisterHotKey, UnregisterHotKey and WM_HOTKEY (#2438).

   Process A has one visible top-level window (the foreground one) and
   types every key with SendInput. Process B (this program started with
   "child") has a hidden window and a second thread; the two take turns
   through two events, so the lines of both come in one order.

   Lines:
     reg hwnd=H id=N mods=MMMM vk=VV -> R E     RegisterHotKey's answer and
                                                 GetLastError (0 when R is 1)
     unreg hwnd=H id=N -> R E                   UnregisterHotKey's
     type +VV -VV ...                           keys typed (+ down, - up)
     LL VV FF                                   a WH_KEYBOARD_LL hook of A's
                                                 thread: vkCode, flags
     A queue: ...                               before A takes a message:
                                                 MsgWaitForMultipleObjects
                                                 (timeout 0) for QS_POSTMESSAGE
                                                 and for QS_HOTKEY, then
                                                 GetQueueStatus(QS_ALLINPUT)
     A got NAME ...                             each key, character, WM_HOTKEY
                                                 and WM_APP+1 message A's loop
                                                 takes (GetMessage order)
     B ...                                      the same of process B
     clipboard bitmap N                         IsClipboardFormatAvailable(CF_BITMAP)
     == ...                                     foreground window, notes
   H: A (A's window), B (B's window), 0 (NULL), T (B's second thread's
   window), bad (0x12345).

   cl /MT hotkey2438.c user32.lib */
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

#ifndef MOD_NOREPEAT
#define MOD_NOREPEAT 0x4000
#endif
#define CA (MOD_CONTROL | MOD_ALT)
#define UP 0x10000
#define EXT 0x20000

static HWND a, b, t;
static char who = 'A';
static int hook_mode;
static int eat_hotkey;
static HANDLE go, done, ready;

static void say(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    fflush(stdout);
}

static const char *hn(HWND h) {
    if (!h) return "0";
    if (h == a) return "A";
    if (h == b) return "B";
    if (h == t) return "T";
    if (h == (HWND)(UINT_PTR)0x12345) return "bad";
    return "other";
}

static BOOL reg(HWND hwnd, int id, UINT mods, UINT vk) {
    SetLastError(0);
    BOOL ok = RegisterHotKey(hwnd, id, mods, vk);
    DWORD err = GetLastError();
    say("%sreg hwnd=%s id=%d mods=%04X vk=%02X -> %d %lu\n", who == 'A' ? "" : "B ", hn(hwnd), id, mods, vk, ok, ok ? 0 : err);
    return ok;
}

static BOOL unreg(HWND hwnd, int id) {
    SetLastError(0);
    BOOL ok = UnregisterHotKey(hwnd, id);
    DWORD err = GetLastError();
    say("%sunreg hwnd=%s id=%d -> %d %lu\n", who == 'A' ? "" : "B ", hn(hwnd), id, ok, ok ? 0 : err);
    return ok;
}

static const char *name(UINT msg) {
    switch (msg) {
    case WM_KEYDOWN: return "KEYDOWN";
    case WM_KEYUP: return "KEYUP";
    case WM_SYSKEYDOWN: return "SYSKEYDOWN";
    case WM_SYSKEYUP: return "SYSKEYUP";
    case WM_CHAR: return "CHAR";
    case WM_SYSCHAR: return "SYSCHAR";
    case WM_HOTKEY: return "HOTKEY";
    case WM_APP + 1: return "APP";
    default: return NULL;
    }
}

static void told(const MSG *m) {
    const char *n = name(m->message);
    if (!n)
        return;
    if (m->message == WM_HOTKEY)
        say("%c got HOTKEY hwnd=%s w=%Ix l=%08Ix\n", who, hn(m->hwnd), m->wParam, m->lParam);
    else if (m->message == WM_APP + 1)
        say("%c got APP\n", who);
    else
        say("%c got %s %02Ix\n", who, n, m->wParam);
}

static void drain(void) {
    MSG m;
    while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) {
        told(&m);
        TranslateMessage(&m);
        DispatchMessageA(&m);
    }
}

static void pump(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    for (;;) {
        drain();
        DWORD now = GetTickCount();
        if ((int)(end - now) <= 0)
            break;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
    }
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_HOTKEY && eat_hotkey)
        return 0;
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static LRESULT CALLBACK ll(int code, WPARAM wp, LPARAM lp) {
    const KBDLLHOOKSTRUCT *k = (const KBDLLHOOKSTRUCT *)lp;
    (void)wp;
    if (code == HC_ACTION) {
        say("LL %02lX %02lX\n", k->vkCode, k->flags);
        if (hook_mode == 2 && k->vkCode == 'K')
            return 1;
    }
    return CallNextHookEx(NULL, code, wp, lp);
}

static void type(const int *keys) {
    say("type");
    for (const int *k = keys; *k; k++)
        say(" %c%02X", *k & UP ? '-' : '+', *k & 0xFF);
    say("\n");
    for (; *keys; keys++) {
        INPUT in = {0};
        in.type = INPUT_KEYBOARD;
        in.ki.wVk = (WORD)(*keys & 0xFF);
        in.ki.wScan = (WORD)MapVirtualKeyA(*keys & 0xFF, 0);
        if (*keys & UP)
            in.ki.dwFlags |= KEYEVENTF_KEYUP;
        if (*keys & EXT)
            in.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
        SendInput(1, &in, sizeof in);
    }
}

static void state(void) {
    HWND fg = GetForegroundWindow();
    say("== foreground %s\n", fg == a ? "A" : fg ? "other" : "none");
}

/* What waits for A before it takes a message, then the messages. */
static void look(void) {
    Sleep(300);
    DWORD p = MsgWaitForMultipleObjects(0, NULL, FALSE, 0, QS_POSTMESSAGE);
    DWORD h = MsgWaitForMultipleObjects(0, NULL, FALSE, 0, QS_HOTKEY);
    DWORD q = GetQueueStatus(QS_ALLINPUT);
    say("A queue: wait QS_POSTMESSAGE %lu, wait QS_HOTKEY %lu, status %08lX\n", p, h, q);
    pump(400);
}

static void typed(const int *keys) {
    type(keys);
    look();
}

static const int ca_k[] = {VK_LCONTROL, VK_LMENU, 'K', 'K' | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};
static const int ca_l[] = {VK_LCONTROL, VK_LMENU, 'L', 'L' | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};
static const int ca_p[] = {VK_LCONTROL, VK_LMENU, 'P', 'P' | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};
static const int ca_o[] = {VK_LCONTROL, VK_LMENU, 'O', 'O' | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};

static void clip_empty(void) {
    if (OpenClipboard(a)) {
        EmptyClipboard();
        CloseClipboard();
    }
}

static void clip_say(void) { say("clipboard bitmap %d\n", IsClipboardFormatAvailable(CF_BITMAP)); }

static DWORD WINAPI other_thread_of_a(void *unused) {
    (void)unused;
    say("== a second thread of A\n");
    reg(a, 41, CA, 'Y');
    unreg(a, 10);
    unreg(NULL, 11);
    reg(NULL, 42, CA, 'K');
    reg(NULL, 43, CA, 'Y');
    return 0;
}

static void answers(void) {
    say("## answers\n");
    reg(a, 1, CA, 'K');
    reg(a, 1, CA, 'K');
    reg(a, 1, CA, 'J');
    reg(a, 2, CA, 'K');
    reg(a, 2, CA, 'J');
    reg(NULL, 1, CA, 'L');
    reg(NULL, 1, CA, 'M');
    reg(NULL, 2, CA, 'L');
    reg(NULL, 3, CA, 'K');
    unreg(a, 99);
    unreg(NULL, 99);
    unreg(a, 1);
    unreg(a, 1);
    reg(a, 3, CA, 'K');
    reg(a, 3, CA, 'J');
    unreg(a, 2);
    unreg(a, 3);
    unreg(NULL, 1);
    unreg(NULL, 2);
    unreg(NULL, 3);
    say("## a window that is none, modifiers and keys that are none\n");
    reg((HWND)(UINT_PTR)0x12345, 1, CA, 'K');
    unreg((HWND)(UINT_PTR)0x12345, 1);
    static const UINT mods[] = {0, 0x10, 0x20, 0x4000, 0x8000, 0xFFFF, 0x10003, MOD_SHIFT, MOD_NOREPEAT | CA};
    for (int i = 0; i < 9; i++)
        if (reg(a, 100 + i, mods[i], 'Q'))
            unreg(a, 100 + i);
    static const UINT vks[] = {0, 0xFF, 0x151, 0x1234, VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_LSHIFT, 0x07, 0xE8};
    for (int i = 0; i < 11; i++)
        if (reg(a, 120 + i, CA, vks[i]))
            unreg(a, 120 + i);
    /* Is 0x151 the Q key's? */
    reg(a, 140, CA, 0x151);
    reg(a, 141, CA, 'Q');
    unreg(a, 140);
    unreg(a, 141);
    /* MOD_NOREPEAT is no part of what is taken. */
    reg(a, 142, CA | MOD_NOREPEAT, 'N');
    reg(a, 143, CA, 'N');
    unreg(a, 142);
    unreg(a, 143);
    say("## ids\n");
    static const int ids[] = {0, 0xBFFF, 0xC000, 0xFFFF, 0x10000, 0x12345, 0x7FFFFFFF, -1, -2, -3};
    for (int i = 0; i < 10; i++)
        reg(a, ids[i], CA | MOD_SHIFT, 'A' + i);
    static const int ca_shift_f[] = {VK_LCONTROL, VK_LMENU, VK_LSHIFT, 'F', 'F' | UP, VK_LSHIFT | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};
    static const int ca_shift_h[] = {VK_LCONTROL, VK_LMENU, VK_LSHIFT, 'H', 'H' | UP, VK_LSHIFT | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};
    static const int ca_shift_j[] = {VK_LCONTROL, VK_LMENU, VK_LSHIFT, 'J', 'J' | UP, VK_LSHIFT | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};
    eat_hotkey = 1;
    typed(ca_shift_f);
    typed(ca_shift_h);
    typed(ca_shift_j);
    eat_hotkey = 0;
    for (int i = 0; i < 10; i++)
        unreg(a, ids[i]);
}

static void keys(void) {
    static const int c_k[] = {VK_LCONTROL, 'K', 'K' | UP, VK_LCONTROL | UP, 0};
    static const int cas_k[] = {VK_LCONTROL, VK_LMENU, VK_LSHIFT, 'K', 'K' | UP, VK_LSHIFT | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};
    static const int right_k[] = {VK_RCONTROL | EXT, VK_RMENU | EXT, 'K', 'K' | UP, VK_RMENU | EXT | UP, VK_RCONTROL | EXT | UP, 0};
    static const int held_k[] = {VK_LCONTROL, VK_LMENU, 'K', 'K', 'K', 'K' | UP, 'K', 'K' | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};
    static const int k_first[] = {'K', VK_LCONTROL, VK_LMENU, 'K', 'K' | UP, VK_LMENU | UP, VK_LCONTROL | UP, 0};
    static const int f8[] = {VK_F8, VK_F8 | UP, 0};
    static const int shift_j[] = {VK_LSHIFT, 'J', 'J' | UP, VK_LSHIFT | UP, 0};
    static const int j[] = {'J', 'J' | UP, 0};
    say("## keys: a window's hot key\n");
    reg(a, 10, CA, 'K');
    typed(ca_k);
    typed(c_k);
    typed(cas_k);
    typed(right_k);
    typed(held_k);
    typed(k_first);
    say("## keys: a posted message behind the hot key\n");
    type(ca_k);
    Sleep(300);
    PostMessageA(a, WM_APP + 1, 0, 0);
    pump(400);
    say("## keys: a posted message before the hot key\n");
    PostMessageA(a, WM_APP + 1, 0, 0);
    type(ca_k);
    Sleep(300);
    pump(400);
    say("## keys: MOD_NOREPEAT\n");
    unreg(a, 10);
    reg(a, 10, CA | MOD_NOREPEAT, 'K');
    typed(held_k);
    unreg(a, 10);
    reg(a, 10, CA, 'K');
    say("## keys: a thread's hot key\n");
    reg(NULL, 11, CA, 'L');
    typed(ca_l);
    say("## keys: no modifier, Shift\n");
    reg(a, 13, 0, VK_F8);
    reg(a, 14, MOD_SHIFT, 'J');
    typed(f8);
    typed(shift_j);
    typed(j);
    unreg(a, 13);
    unreg(a, 14);
    say("## keys: another thread of the process\n");
    HANDLE thread = CreateThread(NULL, 0, other_thread_of_a, NULL, 0, NULL);
    WaitForSingleObject(thread, 5000);
    CloseHandle(thread);
    /* (Its thread hot keys went with it?) */
    reg(a, 44, CA, 'Y');
    unreg(a, 44);
    reg(a, 10, CA, 'K');
    say("## keys: a low-level hook that passes every key\n");
    HHOOK hook = SetWindowsHookExA(WH_KEYBOARD_LL, ll, GetModuleHandleA(NULL), 0);
    hook_mode = 1;
    type(ca_k);
    pump(600);
    say("## keys: a low-level hook that swallows K\n");
    hook_mode = 2;
    type(ca_k);
    pump(600);
    hook_mode = 0;
    UnhookWindowsHookEx(hook);
    unreg(a, 10);
    unreg(NULL, 11);
    say("## keys: unregistered\n");
    typed(ca_k);
    state();
}

static void step(void) {
    SetEvent(go);
    if (WaitForSingleObject(done, 15000) != WAIT_OBJECT_0)
        say("== B did not answer\n");
}

static void two(const char *exe) {
    say("## two processes\n");
    go = CreateEventA(NULL, FALSE, FALSE, "hotkey2438-go");
    done = CreateEventA(NULL, FALSE, FALSE, "hotkey2438-done");
    char command[MAX_PATH + 16];
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    snprintf(command, sizeof command, "\"%s\" child", exe);
    if (!CreateProcessA(exe, command, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        say("== no child: %lu\n", GetLastError());
        return;
    }
    if (WaitForSingleObject(done, 15000) != WAIT_OBJECT_0)
        say("== B did not start\n");
    b = FindWindowA("hotkey2438", "B");
    t = FindWindowA("hotkey2438", "T");
    SetForegroundWindow(a);
    pump(300);
    state();
    reg(a, 30, CA, 'P');
    reg(NULL, 30, CA, 'O');
    reg(b, 40, CA, 'Y');
    unreg(b, 1);
    say("## two processes: B's hot keys typed to A, B looks\n");
    typed(ca_p);
    typed(ca_o);
    step();
    say("## two processes: B asleep in GetMessage, then in MsgWaitForMultipleObjects\n");
    step();
    Sleep(300);
    type(ca_p);
    if (WaitForSingleObject(done, 15000) != WAIT_OBJECT_0)
        say("== B did not wake\n");
    Sleep(300);
    type(ca_o);
    if (WaitForSingleObject(done, 15000) != WAIT_OBJECT_0)
        say("== B did not wake\n");
    pump(400);
    say("## two processes: B's window destroyed\n");
    step();
    reg(a, 31, CA, 'P');
    reg(a, 32, CA, 'O');
    say("## two processes: B's second thread ended\n");
    reg(a, 33, CA, 'I');
    reg(a, 34, CA, 'U');
    step();
    reg(a, 33, CA, 'I');
    reg(a, 34, CA, 'U');
    say("## two processes: B ended\n");
    SetEvent(go);
    WaitForSingleObject(pi.hProcess, 15000);
    reg(a, 32, CA, 'O');
    for (int id = 30; id <= 34; id++)
        unreg(a, id);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

static void print_screen(void) {
    static const int prtsc[] = {VK_SNAPSHOT | EXT, VK_SNAPSHOT | EXT | UP, 0};
    static const int alt_prtsc[] = {VK_LMENU, VK_SNAPSHOT | EXT, VK_SNAPSHOT | EXT | UP, VK_LMENU | UP, 0};
    say("## Print Screen: nobody registered\n");
    clip_empty();
    typed(prtsc);
    clip_say();
    clip_empty();
    typed(alt_prtsc);
    clip_say();
    state();
    for (eat_hotkey = 1; eat_hotkey >= 0; eat_hotkey--) {
        say("## Print Screen: IDHOT_SNAPDESKTOP and IDHOT_SNAPWINDOW, WM_HOTKEY %s\n", eat_hotkey ? "answered" : "to DefWindowProc");
        reg(a, IDHOT_SNAPDESKTOP, 0, VK_SNAPSHOT);
        reg(a, IDHOT_SNAPWINDOW, MOD_ALT, VK_SNAPSHOT);
        clip_empty();
        typed(prtsc);
        clip_say();
        clip_empty();
        typed(alt_prtsc);
        clip_say();
        unreg(a, IDHOT_SNAPDESKTOP);
        unreg(a, IDHOT_SNAPWINDOW);
        say("## Print Screen: an id of the program's, WM_HOTKEY %s\n", eat_hotkey ? "answered" : "to DefWindowProc");
        reg(a, 50, 0, VK_SNAPSHOT);
        reg(a, 51, MOD_ALT, VK_SNAPSHOT);
        clip_empty();
        typed(prtsc);
        clip_say();
        clip_empty();
        typed(alt_prtsc);
        clip_say();
        unreg(a, 50);
        unreg(a, 51);
        state();
    }
    eat_hotkey = 0;
    say("## Print Screen: WM_HOTKEY sent to DefWindowProc by hand\n");
    clip_empty();
    DefWindowProcA(a, WM_HOTKEY, (WPARAM)IDHOT_SNAPDESKTOP, MAKELPARAM(0, VK_SNAPSHOT));
    clip_say();
    clip_empty();
    DefWindowProcA(a, WM_HOTKEY, (WPARAM)IDHOT_SNAPWINDOW, MAKELPARAM(MOD_ALT, VK_SNAPSHOT));
    clip_say();
    clip_empty();
}

static void system_keys(void) {
    say("## the system's keys: Shell_TrayWnd %d, Progman %d\n", FindWindowA("Shell_TrayWnd", NULL) != NULL, FindWindowA("Progman", NULL) != NULL);
    static const struct {
        UINT mods, vk;
    } sys[] = {
        {CA, VK_DELETE},      {MOD_ALT, VK_TAB},       {MOD_ALT | MOD_SHIFT, VK_TAB}, {MOD_ALT, VK_ESCAPE},  {MOD_CONTROL, VK_ESCAPE},
        {MOD_CONTROL | MOD_SHIFT, VK_ESCAPE},          {MOD_ALT, VK_F4},              {MOD_ALT, VK_SPACE},   {0, VK_SNAPSHOT},
        {MOD_ALT, VK_SNAPSHOT}, {0, VK_F12},           {0, VK_F10},                   {0, VK_LWIN},          {0, VK_APPS},
        {CA, VK_TAB},         {MOD_CONTROL, VK_TAB},   {0, VK_VOLUME_MUTE},           {0, VK_MEDIA_PLAY_PAUSE}, {0, VK_NUMLOCK},
        {0, VK_CAPITAL},      {MOD_SHIFT, VK_F10},
    };
    for (int i = 0; i < (int)(sizeof sys / sizeof sys[0]); i++)
        if (reg(NULL, 200 + i, sys[i].mods, sys[i].vk))
            unreg(NULL, 200 + i);
    say("## the logo key's\n");
    static const UINT with[] = {MOD_WIN, MOD_WIN | MOD_SHIFT, MOD_WIN | MOD_CONTROL, MOD_WIN | MOD_ALT};
    static const UINT others[] = {VK_SPACE, VK_TAB, VK_RETURN, VK_ESCAPE, VK_BACK, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT,
                                  VK_INSERT, VK_DELETE, VK_PAUSE, VK_SNAPSHOT, VK_OEM_PERIOD, VK_OEM_COMMA, VK_OEM_PLUS, VK_OEM_MINUS, VK_OEM_1, VK_OEM_2,
                                  VK_F1, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_F10, VK_F11, VK_F12};
    for (int m = 0; m < 4; m++) {
        int n = 0;
        for (UINT vk = 'A'; vk <= 'Z'; vk++)
            if (reg(NULL, 300 + n++, with[m], vk))
                UnregisterHotKey(NULL, 300 + n - 1);
        for (UINT vk = '0'; vk <= '9'; vk++)
            if (reg(NULL, 300 + n++, with[m], vk))
                UnregisterHotKey(NULL, 300 + n - 1);
        for (int i = 0; i < (int)(sizeof others / sizeof others[0]); i++)
            if (reg(NULL, 300 + n++, with[m], others[i]))
                UnregisterHotKey(NULL, 300 + n - 1);
    }
    say("## the logo key's: one a program took, typed\n");
    /* The first of these Windows gives, typed with the left logo key. */
    static const UINT tries[] = {VK_F9, VK_F8, 'Y', 'J', 'N', 'Z'};
    for (int i = 0; i < 6; i++) {
        if (!reg(a, 60, MOD_WIN, tries[i]))
            continue;
        int seq[] = {VK_LWIN | EXT, (int)tries[i], (int)tries[i] | UP, VK_LWIN | EXT | UP, 0};
        typed(seq);
        state();
        unreg(a, 60);
        say("## the logo key's: the same keys, unregistered\n");
        typed(seq);
        state();
        break;
    }
    static const int esc[] = {VK_ESCAPE, VK_ESCAPE | UP, 0};
    type(esc);
    pump(500);
    state();
}

static DWORD WINAPI second_thread_of_b(void *stop) {
    t = CreateWindowExA(0, "hotkey2438", "T", WS_OVERLAPPED, 0, 0, 100, 100, NULL, NULL, GetModuleHandleA(NULL), NULL);
    reg(NULL, 3, CA, 'I');
    reg(t, 4, CA, 'U');
    SetEvent(ready);
    /* It ends with both registered, its window not destroyed by hand. */
    WaitForSingleObject((HANDLE)stop, 60000);
    return 0;
}

static void wait_go(void) { WaitForSingleObject(go, 60000); }

static int child(void) {
    who = 'B';
    go = OpenEventA(EVENT_ALL_ACCESS, FALSE, "hotkey2438-go");
    done = OpenEventA(EVENT_ALL_ACCESS, FALSE, "hotkey2438-done");
    b = CreateWindowExA(0, "hotkey2438", "B", WS_OVERLAPPED, 0, 0, 100, 100, NULL, NULL, GetModuleHandleA(NULL), NULL);
    reg(b, 1, CA, 'P');
    reg(NULL, 2, CA, 'O');
    HANDLE stop = CreateEventA(NULL, TRUE, FALSE, NULL);
    ready = CreateEventA(NULL, TRUE, FALSE, NULL);
    HANDLE thread = CreateThread(NULL, 0, second_thread_of_b, stop, 0, NULL);
    /* (The thread says when it has registered.) */
    WaitForSingleObject(ready, 10000);
    SetEvent(done);

    /* A typed both: what waits. */
    wait_go();
    MSG m;
    DWORD r0;
    DWORD p = MsgWaitForMultipleObjects(0, NULL, FALSE, 0, QS_POSTMESSAGE);
    DWORD h = MsgWaitForMultipleObjects(0, NULL, FALSE, 0, QS_HOTKEY);
    DWORD q = GetQueueStatus(QS_ALLINPUT);
    say("B queue: wait QS_POSTMESSAGE %lu, wait QS_HOTKEY %lu, status %08lX\n", p, h, q);
    say("B peek PM_QS_INPUT -> %d\n", PeekMessageA(&m, NULL, 0, 0, PM_NOREMOVE | PM_QS_INPUT));
    say("B peek PM_QS_SENDMESSAGE -> %d\n", PeekMessageA(&m, NULL, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE));
    say("B peek PM_QS_PAINT -> %d\n", PeekMessageA(&m, NULL, 0, 0, PM_NOREMOVE | PM_QS_PAINT));
    say("B peek PM_QS_POSTMESSAGE -> %d\n", PeekMessageA(&m, NULL, 0, 0, PM_NOREMOVE | PM_QS_POSTMESSAGE));
    say("B peek WM_KEYFIRST..WM_KEYLAST -> %d\n", PeekMessageA(&m, NULL, WM_KEYFIRST, WM_KEYLAST, PM_NOREMOVE));
    say("B peek WM_HOTKEY -> %d\n", PeekMessageA(&m, NULL, WM_HOTKEY, WM_HOTKEY, PM_NOREMOVE));
    say("B peek window B -> %d\n", PeekMessageA(&m, b, 0, 0, PM_NOREMOVE));
    say("B peek window -1 (the thread's) -> %d\n", PeekMessageA(&m, (HWND)(INT_PTR)-1, 0, 0, PM_NOREMOVE));
    drain();
    say("B queue after: status %08lX\n", GetQueueStatus(QS_ALLINPUT));
    SetEvent(done);

    /* Asleep in GetMessage, then in MsgWaitForMultipleObjects. */
    wait_go();
    say("B sleeps in GetMessage\n");
    SetEvent(done);
    while (GetMessageA(&m, NULL, 0, 0) > 0) {
        told(&m);
        if (m.message == WM_HOTKEY)
            break;
    }
    /* (Right after the hot key was taken: is its kind still new?) */
    r0 = MsgWaitForMultipleObjects(0, NULL, FALSE, 0, QS_HOTKEY);
    say("B after it took the hot key: wait QS_HOTKEY %lu, status %08lX\n", r0, GetQueueStatus(QS_ALLINPUT));
    r0 = MsgWaitForMultipleObjects(0, NULL, FALSE, 0, QS_HOTKEY);
    say("B after GetQueueStatus: wait QS_HOTKEY %lu\n", r0);
    say("B sleeps in MsgWaitForMultipleObjects QS_HOTKEY\n");
    SetEvent(done);
    DWORD r = MsgWaitForMultipleObjects(0, NULL, FALSE, 10000, QS_HOTKEY);
    say("B woke: %lu\n", r);
    drain();
    SetEvent(done);

    wait_go();
    say("B DestroyWindow B: %d\n", DestroyWindow(b));
    SetEvent(done);

    wait_go();
    SetEvent(stop);
    WaitForSingleObject(thread, 10000);
    say("B's second thread ended\n");
    SetEvent(done);

    /* It ends with its thread's hot key registered. */
    wait_go();
    return 0;
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(170000);
    printf("== watchdog: still running after 170 s\n");
    fflush(stdout);
    ExitProcess(3);
}

int main(int argc, char **argv) {
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "hotkey2438";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    if (argc == 2 && !strcmp(argv[1], "child"))
        return child();
    char exe[MAX_PATH];
    GetModuleFileNameA(NULL, exe, MAX_PATH);
    a = CreateWindowExA(0, "hotkey2438", "A", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(a);
    pump(300);
    state();
    say("== pointer size %d\n", (int)sizeof(void *));
    answers();
    keys();
    two(exe);
    system_keys();
    /* (Last: Server 2025 opens a screenshot tool that takes the foreground.) */
    print_screen();
    return 0;
}
