/* altmenu2286: what altkeys2233.c left open (#2286, #2287).

   "loop": the menu loop DefWindowProc's SC_KEYMENU starts in a window
   without a menu bar, and what the keys, a click, the capture, the
   foreground and WM_CANCELMODE do in it. Each scenario types its first
   keys at once (SendInput), takes the messages, and does its further steps
   from a timer the loop hands out, 150 ms apart; last, Esc is typed for as
   long as the loop runs. The windows: "over" (WS_OVERLAPPEDWINDOW), "nosys"
   (a caption without WS_SYSMENU), "popup" (WS_POPUP), "popsys" (WS_POPUP |
   WS_SYSMENU, no caption), "bar" (WS_OVERLAPPEDWINDOW with a menu of &File
   and &Edit), "empty" (with a menu bar without an item).

   "keys": each key and character message as PM_NOREMOVE shows it and as it
   is taken; which key-downs Windows hands over as one, and what
   TranslateMessage and an EDIT make of those; GetAsyncKeyState right after
   each SendInput and in the messages taken later.

   "more": what EDIT and the rich edit controls make of a WM_CHAR and keys
   with a repeat count; GetAsyncKeyState of a mouse button typed; a letter
   and Tab with the window menu open; ReleaseCapture and SetCapture in the
   loop; the foreground lost and a click elsewhere when the window keeps
   WM_CANCELMODE from DefWindowProc.

   cl /MT altmenu2286.c user32.lib */
#include <windows.h>
#include <stdio.h>

#define UP 0x10000
#define EXT 0x20000
#define UNI 0x40000

static HWND a, b, edit;
static int in_loop, menuchar, quiet, eat_cancel;

static const char *name(UINT msg) {
    switch (msg) {
    case WM_KEYDOWN: return "WM_KEYDOWN";
    case WM_KEYUP: return "WM_KEYUP";
    case WM_SYSKEYDOWN: return "WM_SYSKEYDOWN";
    case WM_SYSKEYUP: return "WM_SYSKEYUP";
    case WM_CHAR: return "WM_CHAR";
    case WM_SYSCHAR: return "WM_SYSCHAR";
    case WM_SYSCOMMAND: return "WM_SYSCOMMAND";
    case WM_COMMAND: return "WM_COMMAND";
    case WM_ENTERMENULOOP: return "WM_ENTERMENULOOP";
    case WM_EXITMENULOOP: return "WM_EXITMENULOOP";
    case WM_INITMENU: return "WM_INITMENU";
    case WM_INITMENUPOPUP: return "WM_INITMENUPOPUP";
    case WM_UNINITMENUPOPUP: return "WM_UNINITMENUPOPUP";
    case WM_MENUSELECT: return "WM_MENUSELECT";
    case WM_MENUCHAR: return "WM_MENUCHAR";
    case WM_CAPTURECHANGED: return "WM_CAPTURECHANGED";
    case WM_ENTERIDLE: return "WM_ENTERIDLE";
    case WM_NEXTMENU: return "WM_NEXTMENU";
    case WM_CANCELMODE: return "WM_CANCELMODE";
    case WM_ACTIVATE: return "WM_ACTIVATE";
    case WM_LBUTTONDOWN: return "WM_LBUTTONDOWN";
    case WM_LBUTTONUP: return "WM_LBUTTONUP";
    case WM_CLOSE: return "WM_CLOSE";
    default: return NULL;
    }
}

static int is_key(UINT msg) { return msg >= WM_KEYFIRST && msg <= WM_SYSDEADCHAR; }

static const char *who(HWND h) { return h == a ? "A" : h == b ? "B" : h ? "other" : "none"; }

/* What a menu handle is of the window's: its bar, its system menu, the
   menu that holds the system menu, another. */
static const char *which(HMENU m) {
    if (!m) return "none";
    if (m == GetMenu(a)) return "bar";
    HMENU sys = GetSystemMenu(a, FALSE);
    if (sys && m == sys) return "sys";
    if (sys && GetSubMenu(m, 0) == sys) return "sysplace";
    return "other";
}

static void key(int k) {
    INPUT in = {0};
    in.type = INPUT_KEYBOARD;
    if (k & UNI) {
        in.ki.wScan = (WORD)k;
        in.ki.dwFlags = KEYEVENTF_UNICODE | (k & UP ? KEYEVENTF_KEYUP : 0);
    } else {
        in.ki.wVk = (WORD)k;
        in.ki.wScan = (WORD)MapVirtualKeyA((WORD)k, MAPVK_VK_TO_VSC);
        in.ki.dwFlags = (k & UP ? KEYEVENTF_KEYUP : 0) | (k & EXT ? KEYEVENTF_EXTENDEDKEY : 0);
    }
    UINT sent = SendInput(1, &in, sizeof in);
    if (sent != 1) printf("-- SendInput refused %lu\n", GetLastError());
}

static void press(int k) { key(k); key(k | UP); }

static void click(int x, int y) {
    INPUT in[2] = {0};
    SetCursorPos(x, y);
    in[0].type = in[1].type = INPUT_MOUSE;
    in[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(2, in, sizeof in[0]);
}

/* The steps of a scenario: a letter each. */
static const char *steps;

static void info(const char *when) {
    GUITHREADINFO g = {0};
    g.cbSize = sizeof g;
    GetGUIThreadInfo(GetCurrentThreadId(), &g);
    printf("== %s: loop %d flags %lx owner %s capture %s focus %s foreground %s\n", when, in_loop, g.flags, who(g.hwndMenuOwner), who(g.hwndCapture), who(g.hwndFocus), who(GetForegroundWindow()));
    fflush(stdout);
}

static void step(void) {
    if (!*steps) {
        if (in_loop) {
            info("left over");
            printf("-- Esc\n");
            press(VK_ESCAPE);
        }
        return;
    }
    char s = *steps++;
    info("before");
    switch (s) {
    case 's': printf("-- Space\n"); press(VK_SPACE); break;
    case 'd': printf("-- Down\n"); press(VK_DOWN | EXT); break;
    case 'u': printf("-- Up\n"); press(VK_UP | EXT); break;
    case 'l': printf("-- Left\n"); press(VK_LEFT | EXT); break;
    case 'r': printf("-- Right\n"); press(VK_RIGHT | EXT); break;
    case 'e': printf("-- Enter\n"); press(VK_RETURN); break;
    case 'E': printf("-- Esc\n"); press(VK_ESCAPE); break;
    case 'f': printf("-- F\n"); press('F'); break;
    case 'm': printf("-- M\n"); press('M'); break;
    case 't': printf("-- Tab\n"); press(VK_TAB); break;
    case 'A': printf("-- Alt\n"); press(VK_LMENU); break;
    case 'a': printf("-- Alt down\n"); key(VK_LMENU); break;
    case 'z': printf("-- Alt up\n"); key(VK_LMENU | UP); break;
    case 'T': printf("-- F10\n"); press(VK_F10); break;
    case 'F': printf("-- Alt+F\n"); key(VK_LMENU); press('F'); key(VK_LMENU | UP); break;
    case 'c': printf("-- click in A's client area\n"); click(300, 300); break;
    case 'o': printf("-- click in B\n"); click(700, 300); break;
    case 'g': printf("-- SetForegroundWindow B %d\n", SetForegroundWindow(b)); break;
    case 'R': printf("-- ReleaseCapture %d\n", ReleaseCapture()); break;
    case 'C': printf("-- SetCapture A was %s\n", who(SetCapture(a))); break;
    case 'x': printf("-- WM_CANCELMODE posted\n"); PostMessageA(a, WM_CANCELMODE, 0, 0); break;
    case 'n': printf("-- EndMenu %d\n", EndMenu()); break;
    case 'w': printf("-- nothing\n"); break;
    case 'V': {
        SetLastError(0);
        BOOL r = ReleaseCapture();
        printf("-- ReleaseCapture %d error %lu\n", r, GetLastError());
        break;
    }
    case 'W': {
        HWND child = CreateWindowExA(0, "STATIC", "", WS_CHILD | WS_VISIBLE, 10, 10, 50, 20, a, NULL, GetModuleHandleA(NULL), NULL);
        SetLastError(0);
        HWND was = SetCapture(child);
        DWORD error = GetLastError();
        printf("-- SetCapture of a child was %s error %lu now %s\n", who(was), error, who(GetCapture()));
        break;
    }
    }
    fflush(stdout);
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *n = name(msg);
    if (msg == WM_ENTERMENULOOP) in_loop = 1;
    if (msg == WM_TIMER && wp == 1) {
        step();
        return 0;
    }
    if (n && hwnd == a && !quiet) {
        if (msg == WM_INITMENU || msg == WM_INITMENUPOPUP || msg == WM_UNINITMENUPOPUP)
            printf("A: %s %s %08Ix\n", n, which((HMENU)wp), lp);
        else if (msg == WM_MENUSELECT)
            printf("A: %s %08Ix %s\n", n, wp, which((HMENU)lp));
        else if (msg == WM_MENUCHAR)
            printf("A: %s %08Ix %s\n", n, wp, which((HMENU)lp));
        else if (msg == WM_CAPTURECHANGED)
            printf("A: %s to %s\n", n, who((HWND)lp));
        else if (msg == WM_ENTERIDLE)
            printf("A: %s %Ix window %d\n", n, wp, lp != 0);
        else if (msg == WM_NEXTMENU)
            printf("A: %s %Ix\n", n, wp);
        else if (msg == WM_ACTIVATE)
            printf("A: %s %Ix\n", n, wp);
        else
            printf("A: %s %04Ix %08Ix\n", n, wp, lp);
        fflush(stdout);
    }
    if (msg == WM_EXITMENULOOP) in_loop = 0;
    if (msg == WM_CLOSE) return 0;
    if (msg == WM_CANCELMODE && eat_cancel) return 0;
    if (msg == WM_MENUCHAR && menuchar >= 0) return menuchar;
    /* (SC_MOVE, SC_SIZE, SC_MINIMIZE and SC_MAXIMIZE chosen are told, not done.) */
    if (msg == WM_SYSCOMMAND && (wp & 0xFFF0) != SC_KEYMENU) return 0;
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
        if ((int)(end - now) <= 0) break;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
    }
}

static DWORD WINAPI other(void *ready) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = DefWindowProcA;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "altmenu2286b";
    RegisterClassA(&wc);
    b = CreateWindowExA(0, "altmenu2286b", "B", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 600, 100, 300, 300, NULL, NULL, wc.hInstance, NULL);
    SetEvent(ready);
    MSG m;
    while (GetMessageA(&m, NULL, 0, 0) > 0) DispatchMessageA(&m);
    return 0;
}

static void make(const char *kind) {
    DWORD style = WS_OVERLAPPEDWINDOW;
    HMENU menu = NULL;
    if (!strcmp(kind, "nosys")) style = WS_POPUP | WS_CAPTION;
    if (!strcmp(kind, "popup")) style = WS_POPUP;
    if (!strcmp(kind, "popsys")) style = WS_POPUP | WS_SYSMENU;
    if (!strcmp(kind, "bar")) {
        HMENU file = CreatePopupMenu(), ed = CreatePopupMenu();
        AppendMenuA(file, MF_STRING, 101, "&Open");
        AppendMenuA(ed, MF_STRING, 102, "&Copy");
        menu = CreateMenu();
        AppendMenuA(menu, MF_POPUP, (UINT_PTR)file, "Fi&le");
        AppendMenuA(menu, MF_POPUP, (UINT_PTR)ed, "&Edit");
    }
    if (!strcmp(kind, "empty")) menu = CreateMenu();
    quiet = 1;
    if (a) DestroyWindow(a);
    a = CreateWindowExA(0, "altmenu2286", "A", style | WS_VISIBLE, 100, 100, 400, 300, NULL, menu, GetModuleHandleA(NULL), NULL);
    SetForegroundWindow(a);
    pump(200);
    quiet = 0;
}

/* start: 'A' Alt alone, 'F' Alt+F, 'S' Alt+Space, 'T' F10. */
static void scenario(const char *kind, char start, const char *then, int answer) {
    make(kind);
    printf("## %s %c %s %x\n", kind, start, then, answer);
    menuchar = answer;
    in_loop = 0;
    steps = then;
    if (start == 'A') press(VK_LMENU);
    if (start == 'F') { key(VK_LMENU); press('F'); key(VK_LMENU | UP); }
    if (start == 'S') { key(VK_LMENU); press(VK_SPACE); key(VK_LMENU | UP); }
    if (start == 'T') press(VK_F10);
    SetTimer(a, 1, 150, NULL);
    pump(150 * ((DWORD)strlen(then) + 5));
    KillTimer(a, 1);
    key(VK_LMENU | UP);
    pump(50);
    info("end");
    fflush(stdout);
}

static void loops(void) {
    static const char *const kinds[] = {"over", "nosys", "popup", "popsys", "bar", "empty"};
    printf("#### loop\n");
    for (int i = 0; i < 6; i++) {
        scenario(kinds[i], 'A', "E", -1);
        scenario(kinds[i], 'F', "", -1);
        scenario(kinds[i], 'S', "EE", -1);
        scenario(kinds[i], 'A', "dE", -1);
        scenario(kinds[i], 'A', "sE", -1);
    }
    static const char *const thens[] = {"uE", "eE", "l", "r", "f", "m", "t", "A", "T", "F", "az", "c", "o", "g", "R", "RC", "x", "n", "dm", "dl", "dr", "ddE", "w"};
    for (int i = 0; i < 23; i++) scenario("over", 'A', thens[i], -1);
    scenario("over", 'T', "E", -1);
    scenario("over", 'F', "", MAKELONG(0, MNC_CLOSE));
    scenario("over", 'F', "E", MAKELONG(0, MNC_EXECUTE));
    scenario("over", 'F', "E", MAKELONG(0, MNC_SELECT));
    scenario("nosys", 'A', "f", -1);
    scenario("nosys", 'A', "c", -1);
    scenario("bar", 'A', "f", -1);
    scenario("bar", 'F', "", MAKELONG(0, MNC_CLOSE));
}

static void async_line(const char *when, int vk) {
    SHORT s = GetAsyncKeyState(vk);
    printf("async %s: %02X %04hX\n", when, vk, s);
}

/* Each message seen by PM_NOREMOVE, then taken, then translated. */
static void take(int vk) {
    MSG m, p;
    for (;;) {
        int seen = PeekMessageA(&p, NULL, WM_KEYFIRST, WM_KEYLAST, PM_NOREMOVE);
        if (!seen) break;
        if (!PeekMessageA(&m, NULL, WM_KEYFIRST, WM_KEYLAST, PM_REMOVE)) break;
        printf("K: seen %s %04Ix %08Ix taken %s %04Ix %08Ix as %04hX\n", name(p.message) ? name(p.message) : "other", p.wParam, p.lParam, name(m.message) ? name(m.message) : "other", m.wParam, m.lParam, GetAsyncKeyState(vk) & 0x8000);
        TranslateMessage(&m);
        if (m.hwnd == edit) DispatchMessageA(&m);
    }
    fflush(stdout);
}

static void typed(const char *title, const int *k, int vk) {
    printf("## %s\n", title);
    for (; *k; k++) key(*k);
    take(vk);
}

static void keys(void) {
    printf("#### keys\n");
    make("over");
    static const int alt[] = {VK_LMENU, VK_LMENU | UP, 0};
    static const int alt_f[] = {VK_LMENU, 'F', 'F' | UP, VK_LMENU | UP, 0};
    static const int f_after_alt[] = {VK_LMENU, 'F', VK_LMENU | UP, 'F' | UP, 0};
    static const int ralt[] = {VK_RMENU | EXT, VK_RMENU | EXT | UP, 0};
    static const int ctrl[] = {VK_LCONTROL, VK_LCONTROL | UP, 0};
    static const int shift[] = {VK_LSHIFT, VK_LSHIFT | UP, 0};
    static const int f10[] = {VK_F10, VK_F10 | UP, 0};
    static const int ctrl_alt[] = {VK_LCONTROL, VK_LMENU, VK_LMENU | UP, VK_LCONTROL | UP, 0};
    static const int alt_ctrl[] = {VK_LMENU, VK_LCONTROL, VK_LCONTROL | UP, VK_LMENU | UP, 0};
    static const int alt_shift[] = {VK_LMENU, VK_LSHIFT, VK_LMENU | UP, VK_LSHIFT | UP, 0};
    typed("peek Alt", alt, VK_MENU);
    typed("peek Alt+F", alt_f, VK_MENU);
    typed("peek Alt F Alt-up F-up", f_after_alt, VK_MENU);
    typed("peek right Alt", ralt, VK_MENU);
    typed("peek Ctrl", ctrl, VK_CONTROL);
    typed("peek Shift", shift, VK_SHIFT);
    typed("peek F10", f10, VK_F10);
    typed("peek Ctrl+Alt", ctrl_alt, VK_MENU);
    typed("peek Alt Ctrl", alt_ctrl, VK_MENU);
    typed("peek Alt Shift", alt_shift, VK_MENU);

    static const int aaa[] = {'A', 'A', 'A', 'A' | UP, 0};
    static const int aa_ups[] = {'A', 'A' | UP, 'A', 'A' | UP, 0};
    static const int aba[] = {'A', 'B', 'A', 'A' | UP, 'B' | UP, 0};
    static const int alt_a[] = {VK_LMENU, 'A', 'A', 'A' | UP, VK_LMENU | UP, 0};
    static const int alts[] = {VK_LMENU, VK_LMENU, VK_LMENU | UP, 0};
    static const int left_right[] = {VK_LSHIFT, VK_RSHIFT, VK_LSHIFT | UP, VK_RSHIFT | UP, 0};
    static const int ctrls[] = {VK_LCONTROL, VK_RCONTROL | EXT, VK_LCONTROL | UP, VK_RCONTROL | EXT | UP, 0};
    static const int enters[] = {VK_RETURN, VK_RETURN | EXT, VK_RETURN | UP, 0};
    static const int uni_same[] = {UNI | 'a', UNI | 'a', UNI | UP | 'a', 0};
    static const int uni_two[] = {UNI | 'a', UNI | 'b', UNI | UP | 'a', 0};
    static const int uni_ups[] = {UNI | 'a', UNI | UP | 'a', UNI | 'a', UNI | UP | 'a', 0};
    static const int ups[] = {'A', 'A' | UP, 'A' | UP, 0};
    typed("repeat A A A", aaa, 'A');
    typed("repeat A up A up", aa_ups, 'A');
    typed("repeat A B A", aba, 'A');
    typed("repeat Alt A A", alt_a, 'A');
    typed("repeat Alt Alt", alts, VK_MENU);
    typed("repeat left right Shift", left_right, VK_SHIFT);
    typed("repeat left right Ctrl", ctrls, VK_CONTROL);
    typed("repeat Enter keypad Enter", enters, VK_RETURN);
    typed("repeat unicode a a", uni_same, VK_PACKET);
    typed("repeat unicode a b", uni_two, VK_PACKET);
    typed("repeat unicode a up a up", uni_ups, VK_PACKET);
    typed("repeat A up up", ups, 'A');

    MSG m;
    printf("## repeat A, seen, A\n");
    key('A');
    PeekMessageA(&m, NULL, 0, 0, PM_NOREMOVE);
    key('A');
    take('A');
    printf("-- then A again\n");
    key('A');
    take('A');
    printf("-- then A A\n");
    key('A');
    key('A');
    take('A');
    key('A' | UP);
    take('A');

    printf("## repeat A, the pointer moved, A\n");
    SetCursorPos(200, 250);
    pump(50);
    key('A');
    { INPUT in = {0}; in.type = INPUT_MOUSE; in.mi.dx = 5; in.mi.dwFlags = MOUSEEVENTF_MOVE; SendInput(1, &in, sizeof in); }
    key('A');
    key('A' | UP);
    take('A');
    pump(50);

    printf("## repeat A, a posted message, A\n");
    key('A');
    PostMessageA(a, WM_APP, 0, 0);
    key('A');
    key('A' | UP);
    take('A');
    pump(50);

    printf("## async\n");
    async_line("before", 'K');
    key('K');
    async_line("K down", 'K');
    async_line("again", 'K');
    key('K' | UP);
    async_line("K up", 'K');
    press('K');
    async_line("K pressed", 'K');
    key(VK_LMENU);
    async_line("left Alt down", VK_MENU);
    async_line("left Alt down", VK_LMENU);
    async_line("left Alt down", VK_RMENU);
    take(VK_MENU);
    async_line("taken", VK_MENU);
    key(VK_LMENU | UP);
    async_line("left Alt up", VK_MENU);
    take(VK_MENU);

    printf("## edit\n");
    edit = CreateWindowExA(0, "EDIT", "", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 10, 200, 24, a, NULL, GetModuleHandleA(NULL), NULL);
    SetFocus(edit);
    pump(50);
    char text[64];
    for (const int *k = aaa; *k; k++) key(*k);
    take('A');
    GetWindowTextA(edit, text, 64);
    printf("edit after A A A: %s\n", text);
    static const int back[] = {VK_BACK, VK_BACK, VK_BACK | UP, 0};
    SetWindowTextA(edit, "123456");
    SendMessageA(edit, EM_SETSEL, 6, 6);
    for (const int *k = back; *k; k++) key(*k);
    take(VK_BACK);
    GetWindowTextA(edit, text, 64);
    printf("edit after Backspace Backspace: %s\n", text);
    static const int left[] = {VK_LEFT | EXT, VK_LEFT | EXT, VK_LEFT | EXT, VK_LEFT | EXT | UP, 0};
    DWORD s = 0, e = 0;
    SetWindowTextA(edit, "123456");
    SendMessageA(edit, EM_SETSEL, 6, 6);
    for (const int *k = left; *k; k++) key(*k);
    take(VK_LEFT);
    SendMessageA(edit, EM_GETSEL, (WPARAM)&s, (LPARAM)&e);
    printf("edit after Left Left Left: %lu %lu\n", s, e);
    static const int uni[] = {UNI | 'x', UNI | 'x', UNI | 'y', UNI | 'x', UNI | UP | 'x', 0};
    SetWindowTextA(edit, "");
    for (const int *k = uni; *k; k++) key(*k);
    take(VK_PACKET);
    GetWindowTextA(edit, text, 64);
    printf("edit after unicode x x y x: %s\n", text);
    fflush(stdout);
}

/* What a control makes of a WM_CHAR and of keys with a repeat count. */
static void counts(const char *cls) {
    static const LPARAM lps[] = {0, 1, 3, 0x001E0000, 0x001E0002};
    char text[64];
    HWND h = CreateWindowExA(0, cls, "", WS_CHILD | WS_VISIBLE | ES_MULTILINE | ES_AUTOVSCROLL, 10, 40, 200, 80, a, NULL, GetModuleHandleA(NULL), NULL);
    if (!h) {
        printf("%s: none\n", cls);
        return;
    }
    for (int i = 0; i < 5; i++) {
        SetWindowTextA(h, "");
        SendMessageA(h, WM_CHAR, 'x', lps[i]);
        GetWindowTextA(h, text, 64);
        printf("%s WM_CHAR x %08Ix: %s\n", cls, lps[i], text);
    }
    SetWindowTextA(h, "");
    SendMessageA(h, WM_CHAR, '\r', 0x001C0003);
    printf("%s WM_CHAR Enter count 3: %d characters\n", cls, GetWindowTextLengthA(h));
    SetWindowTextA(h, "123456");
    SendMessageA(h, EM_SETSEL, 0, 0);
    SendMessageA(h, WM_KEYDOWN, VK_DELETE, 0x01530003);
    GetWindowTextA(h, text, 64);
    printf("%s Delete count 3: %s\n", cls, text);
    SetWindowTextA(h, "123456");
    SendMessageA(h, EM_SETSEL, 6, 6);
    SendMessageA(h, WM_KEYDOWN, VK_BACK, 0x000E0003);
    SendMessageA(h, WM_CHAR, VK_BACK, 0x000E0003);
    GetWindowTextA(h, text, 64);
    printf("%s Backspace count 3: %s\n", cls, text);
    fflush(stdout);
    DestroyWindow(h);
}

static void more(void) {
    printf("#### more\n");
    make("over");
    quiet = 1;
    LoadLibraryA("riched20.dll");
    LoadLibraryA("msftedit.dll");
    counts("EDIT");
    counts("RichEdit20A");
    counts("RICHEDIT50W");
    SetCursorPos(300, 300);
    pump(50);
    async_line("before", VK_LBUTTON);
    INPUT in = {0};
    in.type = INPUT_MOUSE;
    in.mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    SendInput(1, &in, sizeof in);
    async_line("left button down", VK_LBUTTON);
    in.mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(1, &in, sizeof in);
    async_line("left button up", VK_LBUTTON);
    quiet = 0;
    scenario("over", 'A', "dfE", -1);
    scenario("over", 'A', "dtE", -1);
    scenario("over", 'A', "V", -1);
    scenario("over", 'A', "W", -1);
    scenario("over", 'A', "dR", -1);
    eat_cancel = 1;
    scenario("over", 'A', "g", -1);
    scenario("over", 'A', "o", -1);
    scenario("over", 'A', "do", -1);
    eat_cancel = 0;
    scenario("over", 'A', "dg", -1);
}

/* A loop that never ends is told, not waited for. */
static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(200000);
    printf("== watchdog: still running after 200 s\n");
    fflush(stdout);
    ExitProcess(3);
}

int main(void) {
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    HANDLE ready = CreateEventA(NULL, FALSE, FALSE, NULL);
    CloseHandle(CreateThread(NULL, 0, other, ready, 0, NULL));
    WaitForSingleObject(ready, 5000);
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "altmenu2286";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    menuchar = -1;
    steps = "";
    keys();
    edit = NULL;
    more();
    loops();
    return 0;
}
