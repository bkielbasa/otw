/* What happens to the messages of a window that is destroyed while they
 * wait in a queue (#445): posted ones, a WM_CHAR that TranslateMessage
 * queued, and the key-up of a key whose key-down destroyed the focused
 * window. Which thread's GetMessage/PeekMessage sees them, with which
 * filters, and what DispatchMessage does with them.
 *
 * Each case prints one line per message a thread takes:
 *   <case> <who> <call> -> <name> hwnd=<label> wp=.. alive=<IsWindow>
 * Labels: the windows' names (dead ones too), 0, or ?xxxx for another.
 * Output: crates/otw-win32-core/src/win32/testdata/deadqueue-windows.txt.
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

static FILE *out;
static void say(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vfprintf(out, fmt, ap);
    va_end(ap);
    fflush(out);
}

#define MAXW 32
static HWND whandle[MAXW];
static const char *wname[MAXW];
static int nw;
static void named(HWND h, const char *n) {
    whandle[nw] = h;
    wname[nw++] = n;
}
static const char *label(HWND h) {
    static char buf[8][32];
    static int k;
    if (!h) return "0";
    for (int i = nw - 1; i >= 0; i--)
        if (whandle[i] == h) return wname[i];
    k = (k + 1) % 8;
    sprintf(buf[k], "?%p", (void *)h);
    return buf[k];
}
static const char *mname(UINT m) {
    static char buf[32];
    switch (m) {
    case WM_KEYDOWN: return "WM_KEYDOWN";
    case WM_KEYUP: return "WM_KEYUP";
    case WM_CHAR: return "WM_CHAR";
    case WM_SYSKEYDOWN: return "WM_SYSKEYDOWN";
    case WM_SYSKEYUP: return "WM_SYSKEYUP";
    case WM_SYSCHAR: return "WM_SYSCHAR";
    case WM_TIMER: return "WM_TIMER";
    case WM_PAINT: return "WM_PAINT";
    case WM_QUIT: return "WM_QUIT";
    }
    if (m >= WM_APP && m < WM_APP + 100) {
        sprintf(buf, "WM_APP+%u", m - WM_APP);
        return buf;
    }
    sprintf(buf, "0x%04x", m);
    return buf;
}

static const char *cur_case = "";
/* Window procedure: logs input messages; a window whose user data is
 * nonzero destroys that window on WM_KEYDOWN. */
static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM wp, LPARAM lp) {
    switch (m) {
    case WM_KEYDOWN: case WM_KEYUP: case WM_CHAR: case WM_SYSKEYDOWN: case WM_SYSKEYUP: case WM_SYSCHAR:
        say("%s   proc %s got %s wp=%u\n", cur_case, label(h), mname(m), (unsigned)wp);
        if (m == WM_KEYDOWN && GetWindowLongPtrA(h, GWLP_USERDATA)) {
            HWND victim = (HWND)GetWindowLongPtrA(h, GWLP_USERDATA);
            say("%s   proc destroys %s\n", cur_case, label(victim));
            DestroyWindow(victim);
            say("%s   after destroy: focus=%s active=%s\n", cur_case, label(GetFocus()), label(GetActiveWindow()));
        }
        return 0;
    }
    if (m >= WM_APP && m < WM_APP + 100) {
        say("%s   proc %s got %s\n", cur_case, label(h), mname(m));
        return 0;
    }
    return DefWindowProcA(h, m, wp, lp);
}

static HWND make(const char *name, HWND parent) {
    HWND h = CreateWindowExA(0, "DQ", name, parent ? WS_CHILD | WS_VISIBLE : WS_OVERLAPPEDWINDOW,
                             parent ? 0 : 100, parent ? 0 : 100, parent ? 50 : 300, parent ? 50 : 200,
                             parent, NULL, GetModuleHandleA(NULL), NULL);
    named(h, name);
    return h;
}

static void show(const MSG *msg, const char *who, const char *call) {
    say("%s %s %s -> %s hwnd=%s wp=%u alive=%d\n", cur_case, who, call, mname(msg->message), label(msg->hwnd),
        (unsigned)msg->wParam, IsWindow(msg->hwnd));
}

/* Takes everything PeekMessage(hwnd, PM_REMOVE) gives (skipping paints
 * and timers of live windows); dispatches when asked. */
static void drain(const char *who, HWND filter, const char *fname, int dispatch) {
    MSG msg;
    char call[64];
    sprintf(call, "Peek(%s)", fname);
    SetLastError(0);
    for (int i = 0; i < 50; i++) {
        BOOL got = PeekMessageA(&msg, filter, 0, 0, PM_REMOVE);
        if (!got) {
            say("%s %s %s -> none err=%lu\n", cur_case, who, call, GetLastError());
            return;
        }
        if (msg.message == WM_PAINT) {
            ValidateRect(msg.hwnd, NULL);
            continue;
        }
        show(&msg, who, call);
        if (dispatch) {
            SetLastError(0);
            LRESULT r = DispatchMessageA(&msg);
            say("%s %s   Dispatch -> %ld err=%lu\n", cur_case, who, (long)r, GetLastError());
        }
    }
}

static void status(const char *who) {
    DWORD s = GetQueueStatus(QS_ALLINPUT);
    say("%s %s GetQueueStatus -> cur=0x%04lx new=0x%04lx\n", cur_case, who, s & 0xffff, s >> 16);
}

/* ---- another thread ---- */
static HANDLE go_t, done_t;
static volatile int t_job;
static HWND t_window;
static HWND t_target;
static DWORD WINAPI worker(LPVOID arg) {
    (void)arg;
    MSG msg;
    PeekMessageA(&msg, NULL, 0, 0, PM_NOREMOVE); /* make the queue */
    for (;;) {
        WaitForSingleObject(go_t, INFINITE);
        switch (t_job) {
        case 1: t_window = make("T.W", NULL); break;
        case 2: say("%s T destroys %s -> %d\n", cur_case, label(t_window), DestroyWindow(t_window)); break;
        case 3: drain("T", NULL, "NULL", 1); break;
        case 4: status("T"); break;
        case 5: say("%s T posts %s -> %d\n", cur_case, label(t_target), PostMessageA(t_target, WM_APP + 9, 9, 0)); break;
        case 99: SetEvent(done_t); return 0;
        }
        SetEvent(done_t);
    }
}
static void on_t(int job) {
    t_job = job;
    SetEvent(go_t);
    WaitForSingleObject(done_t, INFINITE);
}

static void key_input(WORD vk, int up) {
    INPUT in = {0};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = (WORD)MapVirtualKeyA(vk, MAPVK_VK_TO_VSC);
    in.ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
    SendInput(1, &in, sizeof in);
}

/* Pumps like a program: GetMessage with a 600 ms MsgWait, Translate,
 * Dispatch, until nothing comes. */
static void pump(const char *who) {
    MSG msg;
    for (int i = 0; i < 40; i++) {
        if (!PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
            if (MsgWaitForMultipleObjects(0, NULL, FALSE, 600, QS_ALLINPUT) == WAIT_TIMEOUT) {
                say("%s %s pump -> idle\n", cur_case, who);
                return;
            }
            continue;
        }
        if (msg.message == WM_PAINT) {
            ValidateRect(msg.hwnd, NULL);
            continue;
        }
        if (msg.message == WM_TIMER || msg.message == 0x0118 || msg.message == WM_MOUSEMOVE || msg.message == WM_NCMOUSEMOVE)
            continue;
        show(&msg, who, "pump");
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
}

static int ctrl_round(void);

int main(int argc, char **argv) {
    if (argc == 2 && !strcmp(argv[1], "ctrl"))
        return ctrl_round();
    out = stdout;
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "DQ";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    OSVERSIONINFOA v = {sizeof v};
#pragma warning(suppress : 4996)
    GetVersionExA(&v);
    say("windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);

    go_t = CreateEventA(NULL, FALSE, FALSE, NULL);
    done_t = CreateEventA(NULL, FALSE, FALSE, NULL);
    DWORD tid;
    HANDLE th = CreateThread(NULL, 0, worker, NULL, 0, &tid);
    MSG msg;
    PeekMessageA(&msg, NULL, 0, 0, PM_NOREMOVE);

    /* 1: same thread. Post to W1 (alive) and W2, a thread message, then
     * destroy W2. Take with the live window's filter, then NULL. */
    {
        cur_case = "same";
        HWND w1 = make("W1", NULL), w2 = make("W2", NULL);
        PostMessageA(w2, WM_APP + 1, 1, 0);
        PostMessageA(w1, WM_APP + 2, 2, 0);
        PostThreadMessageA(GetCurrentThreadId(), WM_APP + 3, 3, 0);
        PostMessageA(w2, WM_APP + 4, 4, 0);
        say("same destroy W2 -> %d\n", DestroyWindow(w2));
        SetLastError(0);
        say("same post to dead W2 -> %d err=%lu\n", PostMessageA(w2, WM_APP + 5, 5, 0), GetLastError());
        status("main");
        drain("main", w1, "W1", 0);
        drain("main", w2, "W2dead", 0);
        drain("main", (HWND)-1, "-1", 0);
        drain("main", NULL, "NULL", 1);
        DestroyWindow(w1);
        drain("main", NULL, "NULL", 1);
    }

    /* 2: same thread, NULL filter with a message range that only the
     * dead window's message is in. */
    {
        cur_case = "range";
        HWND w = make("R", NULL);
        PostMessageA(w, WM_APP + 6, 6, 0);
        DestroyWindow(w);
        SetLastError(0);
        BOOL got = PeekMessageA(&msg, NULL, WM_APP + 6, WM_APP + 6, PM_REMOVE);
        if (got) show(&msg, "main", "Peek(NULL,APP+6)"); else say("range main Peek(NULL,APP+6) -> none err=%lu\n", GetLastError());
        drain("main", NULL, "NULL", 0);
    }

    /* 3: the other thread's window. Main posts to T's window, T
     * destroys it; main looks, then T looks. */
    {
        cur_case = "cross";
        on_t(1);
        PostMessageA(t_window, WM_APP + 7, 7, 0);
        on_t(2);
        status("main");
        on_t(4);
        drain("main", NULL, "NULL", 1);
        on_t(3);
    }

    /* 4: main's window, T posts to it, main destroys it; T looks, then
     * main. */
    {
        cur_case = "cross2";
        HWND w = make("M", NULL);
        t_target = w;
        on_t(5);
        DestroyWindow(w);
        on_t(3);
        drain("main", NULL, "NULL", 1);
    }

    /* 5: a child's message, the parent destroyed (children go too). */
    {
        cur_case = "child";
        HWND p = make("P", NULL), c = make("P.C", p);
        PostMessageA(c, WM_APP + 8, 8, 0);
        DestroyWindow(p);
        drain("main", NULL, "NULL", 1);
    }

    /* 6: TranslateMessage of a key-down for a control, whose dispatch
     * destroys the form (synthetic MSG, no real input). */
    {
        cur_case = "translate";
        HWND f = make("F", NULL), c = make("F.C", f);
        SetWindowLongPtrA(c, GWLP_USERDATA, (LONG_PTR)f);
        MSG k = {c, WM_KEYDOWN, VK_ESCAPE, 0x00010001};
        TranslateMessage(&k);
        DispatchMessageA(&k);
        status("main");
        on_t(3);
        drain("main", NULL, "NULL", 1);
    }

    /* 7: real input. A shown, focused form's control destroys the form on
     * Escape's key-down; what comes after (WM_CHAR, WM_KEYUP)? Then the
     * same where the control destroys only itself. */
    for (int variant = 0; variant < 2; variant++) {
        cur_case = variant ? "input-self" : "input-form";
        HWND f = make(variant ? "G" : "F2", NULL), c = make(variant ? "G.C" : "F2.C", f);
        HWND other = make(variant ? "G.other" : "F2.other", NULL);
        (void)other;
        SetWindowLongPtrA(c, GWLP_USERDATA, (LONG_PTR)(variant ? c : f));
        ShowWindow(f, SW_SHOW);
        SetForegroundWindow(f);
        SetFocus(c);
        pump("main");
        say("%s fg=%s focus=%s active=%s\n", cur_case, label(GetForegroundWindow()), label(GetFocus()), label(GetActiveWindow()));
        key_input(VK_ESCAPE, 0);
        key_input(VK_ESCAPE, 1);
        Sleep(200);
        pump("main");
        on_t(3);
        DestroyWindow(f);
        DestroyWindow(other);
        drain("main", NULL, "NULL", 0);
    }

    /* 8: real input, no pumping in between: key-down and key-up are both
     * in the input queue; the key-down's dispatch destroys the form. */
    {
        cur_case = "input-both";
        HWND f = make("H", NULL), c = make("H.C", f);
        SetWindowLongPtrA(c, GWLP_USERDATA, (LONG_PTR)f);
        ShowWindow(f, SW_SHOW);
        SetForegroundWindow(f);
        SetFocus(c);
        pump("main");
        say("%s fg=%s focus=%s\n", cur_case, label(GetForegroundWindow()), label(GetFocus()));
        key_input('A', 0);
        key_input('A', 1);
        Sleep(200);
        status("main");
        pump("main");
        on_t(3);
    }

    on_t(99);
    WaitForSingleObject(th, INFINITE);
    say("end\n");
    return 0;
}

/* #1811, a round of its own: `deadqueue.exe ctrl`. The characters keys
 * give with Ctrl (Ctrl+Shift, Ctrl+Alt as AltGr, Ctrl+Alt+Shift, Alt) in
 * each layout OTW has (US first): ToUnicodeEx
 * with the keyboard state given (flag 4: the layout's dead-key state is
 * left alone), one line per layout and modifiers, "vk=chars" for every key
 * that gives any (rc -1: a dead key's accent, marked '). Then real input on
 * the US layout: SendInput of Ctrl with digits, a letter, [ \ ] and others,
 * through GetMessage, TranslateMessage and DispatchMessage: every
 * WM_CHAR, WM_SYSCHAR and WM_DEADCHAR the window got, per key. */
static char ctrl_log[400];
static LRESULT CALLBACK ctrl_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_CHAR || m == WM_SYSCHAR || m == WM_DEADCHAR || m == WM_SYSDEADCHAR) {
        char one[40];
        sprintf(one, " %s:%#x", m == WM_CHAR ? "CHAR" : m == WM_SYSCHAR ? "SYSCHAR" : m == WM_DEADCHAR ? "DEADCHAR" : "SYSDEADCHAR", (unsigned)w);
        if (strlen(ctrl_log) + strlen(one) < sizeof ctrl_log)
            strcat(ctrl_log, one);
        return 0;
    }
    return DefWindowProcA(h, m, w, l);
}

static void ctrl_send(const WORD *vks, int n) {
    INPUT in[8] = {0};
    int i;
    for (i = 0; i < n; i++) {
        in[i].type = INPUT_KEYBOARD;
        in[i].ki.wVk = vks[i];
        in[i].ki.wScan = (WORD)MapVirtualKeyA(vks[i], MAPVK_VK_TO_VSC);
        in[n * 2 - 1 - i] = in[i];
        in[n * 2 - 1 - i].ki.dwFlags = KEYEVENTF_KEYUP;
    }
    SendInput(n * 2, in, sizeof in[0]);
}

static int ctrl_round(void) {
    static const char *layouts[] = {"00000409", "00000809", "00020409", "00000407", "00000807", "0000040C", "0000100C", "0000040A", "00000410", "00000406", "00000414", "0000041D", "0000040B", "00000415", "00010415", "00000405", "0000040E", "00000419"};
    static const struct { const char *name; BYTE keys[4]; } mods[] = {
        {"ctrl", {VK_CONTROL, VK_LCONTROL}},
        {"ctrl+shift", {VK_CONTROL, VK_LCONTROL, VK_SHIFT, VK_LSHIFT}},
        {"ctrl+alt", {VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU}},
        {"ctrl+alt+shift", {VK_CONTROL, VK_MENU, VK_SHIFT, VK_LSHIFT}},
        {"alt", {VK_MENU, VK_LMENU}},
        {"none", {0}},
    };
    int l, m, vk, k;
    out = stdout;
    for (l = 0; l < (int)(sizeof layouts / sizeof layouts[0]); l++) {
        HKL hkl = LoadKeyboardLayoutA(layouts[l], KLF_NOTELLSHELL);
        char name[KL_NAMELENGTH] = "";
        for (m = 0; m < 6; m++) {
            BYTE state[256] = {0};
            say("%s %s:", layouts[l], mods[m].name);
            for (k = 0; k < 4; k++)
                if (mods[m].keys[k])
                    state[mods[m].keys[k]] = 0x80;
            for (vk = 1; vk < 256; vk++) {
                WCHAR buf[8] = {0};
                int rc, i;
                if (vk >= 0x10 && vk <= 0x12 || vk >= 0xA0 && vk <= 0xA5 || vk == VK_LBUTTON || vk == VK_RBUTTON || vk == VK_MBUTTON)
                    continue;
                rc = ToUnicodeEx((UINT)vk, MapVirtualKeyExA((UINT)vk, MAPVK_VK_TO_VSC, hkl), state, buf, 8, 4, hkl);
                if (rc == 0)
                    continue;
                say(" %02x=", vk);
                for (i = 0; i < (rc < 0 ? 1 : rc); i++)
                    say("%s%04x", i ? "," : "", buf[i]);
                if (rc < 0)
                    say("'");
            }
            say("\n");
        }
        (void)name;
    }
    {
        static const struct { const char *name; WORD vks[3]; int n; } keys[] = {
            {"ctrl+1", {VK_CONTROL, '1'}, 2}, {"ctrl+2", {VK_CONTROL, '2'}, 2}, {"ctrl+6", {VK_CONTROL, '6'}, 2},
            {"ctrl+0", {VK_CONTROL, '0'}, 2}, {"ctrl+a", {VK_CONTROL, 'A'}, 2}, {"ctrl+[", {VK_CONTROL, VK_OEM_4}, 2},
            {"ctrl+\\", {VK_CONTROL, VK_OEM_5}, 2}, {"ctrl+]", {VK_CONTROL, VK_OEM_6}, 2}, {"ctrl+-", {VK_CONTROL, VK_OEM_MINUS}, 2},
            {"ctrl+shift+2", {VK_CONTROL, VK_SHIFT, '2'}, 3}, {"ctrl+shift+6", {VK_CONTROL, VK_SHIFT, '6'}, 3},
            {"ctrl+shift+-", {VK_CONTROL, VK_SHIFT, VK_OEM_MINUS}, 3}, {"ctrl+shift+a", {VK_CONTROL, VK_SHIFT, 'A'}, 3},
            {"ctrl+enter", {VK_CONTROL, VK_RETURN}, 2}, {"ctrl+backspace", {VK_CONTROL, VK_BACK}, 2},
            {"ctrl+space", {VK_CONTROL, VK_SPACE}, 2}, {"ctrl+tab", {VK_CONTROL, VK_TAB}, 2},
            {"ctrl+alt+1", {VK_CONTROL, VK_MENU, '1'}, 3}, {"ctrl+alt+a", {VK_CONTROL, VK_MENU, 'A'}, 3},
            {"1", {'1'}, 1}, {"alt+f", {VK_MENU, 'F'}, 2},
            /* (Last: it opens Start, which takes the foreground.) */
            {"ctrl+esc", {VK_CONTROL, VK_ESCAPE}, 2},
        };
        WNDCLASSA wc = {0};
        HWND w;
        int i;
        wc.lpfnWndProc = ctrl_proc;
        wc.hInstance = GetModuleHandleA(NULL);
        wc.lpszClassName = "DQCTRL";
        RegisterClassA(&wc);
        ActivateKeyboardLayout(LoadKeyboardLayoutA("00000409", 0), 0);
        w = CreateWindowExA(0, "DQCTRL", "ctrl", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 300, 200, NULL, NULL, wc.hInstance, NULL);
        SetForegroundWindow(w);
        SetFocus(w);
        Sleep(200);
        {
            MSG msg;
            while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
                TranslateMessage(&msg);
                DispatchMessageA(&msg);
            }
        }
        say("input fg=%d layout=%08lx\n", GetForegroundWindow() == w, (unsigned long)(ULONG_PTR)GetKeyboardLayout(0));
        for (i = 0; i < (int)(sizeof keys / sizeof keys[0]); i++) {
            MSG msg;
            ctrl_log[0] = 0;
            ctrl_send(keys[i].vks, keys[i].n);
            Sleep(150);
            while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
                TranslateMessage(&msg);
                DispatchMessageA(&msg);
            }
            say("input %s:%s\n", keys[i].name, ctrl_log[0] ? ctrl_log : " nothing");
        }
        DestroyWindow(w);
    }
    say("end\n");
    return 0;
}
