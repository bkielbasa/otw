/* Whether the right to take the foreground passes on (#3081), and what a
 * modal dialog owned by another process's window leaves behind (#3080).
 *
 * #3081: the foreground program (a window's, or one in a console) starts A,
 * A shows nothing and starts B, A ends or not, B shows its window M: which
 * window is the foreground one, where M lies in Z order, and which
 * activation messages M got, also when the user pressed a key or clicked in
 * between.
 *
 * #3080: B, started by P, shows a modal dialog (MessageBox, DialogBox, Open)
 * owned by P's window S, S enabled or disabled by P itself before; Esc closes
 * it: when S is enabled again (before the dialog is hidden?), by whom, and
 * which window has the foreground then.
 *
 * fgpass3081.exe              process P, with window S, runs the cases
 * fgpass3081.exe c N          a console program, in a console
 * fgpass3081w.exe x NAME      a process with one window, titled NAME
 * fgpass3081w.exe b N         a window program
 *
 * fgpass3081w.exe is the same source for the window subsystem. "c" and "b"
 * do what P posts to their message-only window "ctl N"; what they see they
 * append to out\fgpass3081-b.txt. The user's part is SendInput. */
#include <windows.h>
#include <commdlg.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CLASS "fp3081"
#define CLASSM "fp3081m"
#define CTL "fp3081ctl"
enum { SHOW_M = WM_APP + 1, START_B, CONSOLE, DIALOG, QUIT, REPORT };

static char exe[MAX_PATH], exew[MAX_PATH], notes[MAX_PATH];

static void note(const char *format, ...) {
    va_list args;
    FILE *f = fopen(notes, "a");
    if (!f) return;
    va_start(args, format);
    vfprintf(f, format, args);
    va_end(args);
    fputc('\n', f);
    fclose(f);
}

static HANDLE run(const char *program, const char *args, DWORD flags) {
    char line[MAX_PATH + 100];
    STARTUPINFOA si = { sizeof si };
    PROCESS_INFORMATION pi;
    sprintf(line, "\"%s\" %s", program, args);
    if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, flags, NULL, NULL, &si, &pi)) { printf("CreateProcess %lu\n", GetLastError()); return NULL; }
    CloseHandle(pi.hThread);
    return pi.hProcess;
}

static void settle(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    for (;;) {
        MSG msg;
        DWORD now = GetTickCount();
        while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageA(&msg);
        if ((int)(end - now) <= 0) return;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
    }
}

/* ---- P's window S: what it is told while a dialog case runs ---- */

static HWND s_window, dialog_seen;
static BOOL telling;

static BOOL CALLBACK owned(HWND w, LPARAM lp) {
    if (GetWindow(w, GW_OWNER) == s_window && IsWindowVisible(w)) { *(HWND *)lp = w; return FALSE; }
    return TRUE;
}

static HWND owned_dialog(void) {
    HWND found = NULL;
    EnumWindows(owned, (LPARAM)&found);
    return found;
}

static LRESULT CALLBACK plain(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    if (telling && w == s_window && (msg == WM_ENABLE || msg == WM_ACTIVATE || msg == WM_NCACTIVATE || msg == WM_SETFOCUS)) {
        const char *name = msg == WM_ENABLE ? "WM_ENABLE" : msg == WM_ACTIVATE ? "WM_ACTIVATE" : msg == WM_NCACTIVATE ? "WM_NCACTIVATE" : "WM_SETFOCUS";
        printf("    S: %s w=%d enabled=%d dialog: window=%d visible=%d\n", name, (int)LOWORD(wp), IsWindowEnabled(w), dialog_seen && IsWindow(dialog_seen), dialog_seen && IsWindowVisible(dialog_seen));
        fflush(stdout);
    }
    return DefWindowProcA(w, msg, wp, lp);
}

/* ---- B's window M: the activation messages it got ---- */

static char told[400];
static HWND m_window;

static LRESULT CALLBACK logged(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    char one[40] = "";
    switch (msg) {
    case WM_NCACTIVATE: sprintf(one, "NCACTIVATE=%d ", (int)wp); break;
    case WM_ACTIVATE: sprintf(one, "ACTIVATE=%d ", (int)LOWORD(wp)); break;
    case WM_ACTIVATEAPP: sprintf(one, "ACTIVATEAPP=%d ", (int)wp); break;
    case WM_SETFOCUS: strcpy(one, "SETFOCUS "); break;
    case WM_KILLFOCUS: strcpy(one, "KILLFOCUS "); break;
    }
    if (one[0] && strlen(told) + strlen(one) < sizeof told) strcat(told, one);
    return DefWindowProcA(w, msg, wp, lp);
}

static HWND make(const char *cls, const char *title, int x, int y) {
    return CreateWindowExA(0, cls, title, WS_OVERLAPPEDWINDOW, x, y, 300, 200, NULL, NULL, GetModuleHandleA(NULL), NULL);
}

/* ---- B's dialog owned by S ---- */

static HWND dialog_owner;
static HHOOK cbt_hook, call_hook;

static BOOL of_owner(HWND w) { return w && GetWindow(w, GW_OWNER) == dialog_owner; }

static LRESULT CALLBACK cbt(int code, WPARAM wp, LPARAM lp) {
    if ((code == HCBT_DESTROYWND || code == HCBT_ACTIVATE) && of_owner((HWND)wp)) {
        note("    B: %s the dialog: owner enabled=%d, dialog visible=%d", code == HCBT_DESTROYWND ? "destroys" : "activates", IsWindowEnabled(dialog_owner), IsWindowVisible((HWND)wp));
    }
    return CallNextHookEx(cbt_hook, code, wp, lp);
}

static LRESULT CALLBACK called(int code, WPARAM wp, LPARAM lp) {
    const CWPSTRUCT *c = (const CWPSTRUCT *)lp;
    if (code == HC_ACTION && c->message == WM_SHOWWINDOW && !c->wParam && of_owner(c->hwnd)) {
        note("    B: hides the dialog: owner enabled=%d", IsWindowEnabled(dialog_owner));
    }
    return CallNextHookEx(call_hook, code, wp, lp);
}

static INT_PTR CALLBACK box(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    (void)lp;
    if (msg == WM_INITDIALOG) return TRUE;
    if (msg == WM_COMMAND && (LOWORD(wp) == IDCANCEL || LOWORD(wp) == IDOK)) { EndDialog(w, LOWORD(wp)); return TRUE; }
    return FALSE;
}

static void show_dialog(int kind, HWND owner) {
    int result = -1;
    dialog_owner = owner;
    note("  B: dialog %c: owner enabled=%d before", kind, IsWindowEnabled(owner));
    cbt_hook = SetWindowsHookExA(WH_CBT, cbt, NULL, GetCurrentThreadId());
    call_hook = SetWindowsHookExA(WH_CALLWNDPROC, called, NULL, GetCurrentThreadId());
    if (kind == 'M') {
        result = MessageBoxA(owner, "text", "fp3081 box", MB_OKCANCEL);
    } else if (kind == 'D') {
        /* DLGTEMPLATE with no items: style, exstyle, 0 items, x, y, cx, cy, no menu, class, title. */
        static WORD t[32];
        DLGTEMPLATE *d = (DLGTEMPLATE *)t;
        memset(t, 0, sizeof t);
        d->style = WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME;
        d->x = 300; d->y = 40; d->cx = 120; d->cy = 60;
        result = (int)DialogBoxIndirectParamA(GetModuleHandleA(NULL), d, owner, box, 0);
    } else {
        char file[MAX_PATH] = "";
        OPENFILENAMEA o = { sizeof o };
        o.hwndOwner = owner;
        o.lpstrFile = file;
        o.nMaxFile = sizeof file;
        o.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR;
        result = GetOpenFileNameA(&o);
    }
    UnhookWindowsHookEx(cbt_hook);
    UnhookWindowsHookEx(call_hook);
    note("  B: dialog %c returned %d: owner enabled=%d, the owner has the foreground=%d", kind, result, IsWindowEnabled(owner), GetForegroundWindow() == owner);
}

static LRESULT CALLBACK ctl(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    char args[32];
    switch (msg) {
    case SHOW_M: {
        HWND m;
        told[0] = 0;
        sprintf(args, "M%d", (int)wp);
        m = m_window = make(CLASSM, args, 500, 300);
        ShowWindow(m, SW_SHOW);
        settle(300);
        note("  B: case %d %s told=[ %s] active=%d focus=%d foreground=%d", (int)lp, args, told, GetActiveWindow() == m, GetFocus() == m, GetForegroundWindow() == m);
        return 0;
    }
    case START_B: sprintf(args, "b %d", (int)wp); CloseHandle(run(exew, args, 0)); return 0;
    case CONSOLE: return (LRESULT)GetConsoleWindow();
    case DIALOG: show_dialog((int)wp, (HWND)lp); return 0;
    case QUIT: PostQuitMessage(0); return 0;
    case REPORT:
        note("  B: case %d later told=[ %s] active=%d focus=%d foreground=%d", (int)lp, told, GetActiveWindow() == m_window, GetFocus() == m_window, GetForegroundWindow() == m_window);
        told[0] = 0;
        return (LRESULT)m_window;
    }
    return DefWindowProcA(w, msg, wp, lp);
}

static void classes(void) {
    WNDCLASSA c = { 0 };
    c.hInstance = GetModuleHandleA(NULL);
    c.hCursor = LoadCursor(NULL, IDC_ARROW);
    c.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    c.lpfnWndProc = plain; c.lpszClassName = CLASS; RegisterClassA(&c);
    c.lpfnWndProc = logged; c.lpszClassName = CLASSM; RegisterClassA(&c);
    c.lpfnWndProc = ctl; c.lpszClassName = CTL; RegisterClassA(&c);
}

static void loop(void) {
    MSG msg;
    while (GetMessageA(&msg, NULL, 0, 0) > 0) { TranslateMessage(&msg); DispatchMessageA(&msg); }
}

static HWND console;

static void name(HWND w, char *out) {
    char cls[64] = "";
    if (!w) { strcpy(out, "none"); return; }
    GetClassNameA(w, cls, sizeof cls);
    if (!strcmp(cls, CLASS) || !strcmp(cls, CLASSM)) GetWindowTextA(w, out, 60);
    else if (w == console) strcpy(out, "CONSOLE");
    else if (w == dialog_seen) strcpy(out, "DIALOG");
    else sprintf(out, "(%s)", cls);
}

static BOOL CALLBACK order(HWND w, LPARAM lp) {
    char cls[64] = "", title[80];
    GetClassNameA(w, cls, sizeof cls);
    if (IsWindowVisible(w) && (!strcmp(cls, CLASS) || !strcmp(cls, CLASSM) || w == console || w == dialog_seen)) {
        name(w, title);
        strcat((char *)lp, title);
        strcat((char *)lp, " ");
    }
    return TRUE;
}

static void look(const char *what) {
    char fg[80], z[400] = "";
    settle(500);
    name(GetForegroundWindow(), fg);
    EnumWindows(order, (LPARAM)z);
    printf("  %-24s fg=%s [ %s]\n", what, fg, z);
    fflush(stdout);
}

static void click(HWND w) {
    RECT r;
    INPUT in[3] = { 0 };
    int sw = GetSystemMetrics(SM_CXSCREEN), sh = GetSystemMetrics(SM_CYSCREEN), i;
    GetWindowRect(w, &r);
    for (i = 0; i < 3; i++) in[i].type = INPUT_MOUSE;
    in[0].mi.dx = (r.left + 120) * 65536 / sw + 1;
    in[0].mi.dy = (r.top + 15) * 65536 / sh + 1;
    in[0].mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[2].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(3, in, sizeof in[0]);
}

static void key(WORD vk) {
    INPUT in[2] = { 0 };
    in[0].type = in[1].type = INPUT_KEYBOARD;
    in[0].ki.wVk = in[1].ki.wVk = vk;
    in[1].ki.dwFlags = KEYEVENTF_KEYUP;
    SendInput(2, in, sizeof in[0]);
}

static HWND wait_ctl(int id) {
    char title[32];
    int i;
    sprintf(title, "ctl %d", id);
    for (i = 0; i < 200; i++) {
        HWND w = FindWindowExA(HWND_MESSAGE, NULL, CTL, title);
        if (w) return w;
        settle(50);
    }
    printf("no %s\n", title);
    return NULL;
}

/* What each case does, in order; without "w" the first program is C, in a
 * console of its own, whose window has the foreground at the start.
 *  w P's window S has the foreground, and P is the first program
 *  b the last program started so far starts window program B (no window)
 *  q the program before the last one started ends
 *  m the last program shows its window M
 *  c the user clicks X   k the user presses K   l 12 seconds go by
 *  M D F the last program shows a MessageBox, a DialogBox, an Open dialog
 *  owned by S   e P disables S   x the user presses Esc   E P enables S
 *  f P calls SetForegroundWindow(S)
 *  p the user clicks the last program's M (what M was told before is dropped)
 *  s the user clicks S */
static const struct { const char *name, *steps; } cases[] = {
    { "w-child", "wbm" },
    { "w-grandchild", "wbbm" },
    { "w-grandchild-ended", "wbbqm" },
    { "w-great-ended", "wbbqbqm" },
    { "w-grandchild-late", "wbbqlm" },
    { "w-key-then-child", "wkbm" },
    { "w-child-key", "wbkm" },
    { "w-grandchild-key-after", "wbbqkm" },
    { "w-grandchild-key-between", "wbkbqm" },
    { "w-child-click-x", "wbcm" },
    { "w-grandchild-click-x", "wbbqcm" },
    { "w-child-key-click", "wbkmp" },
    { "w-child-click-x-click", "wbcmp" },
    { "w-child-click-x-click-s", "wbcmpsp" },
    { "c-child", "bm" },
    { "c-grandchild", "bbm" },
    { "c-grandchild-ended", "bbqm" },
    { "c-great-ended", "bbqbqm" },
    { "c-grandchild-key-after", "bbqkm" },
    { "c-grandchild-key-between", "bkbqm" },
    { "c-child-click-x", "bcm" },
    { "c-grandchild-click-x", "bbqcm" },
    { "dlg-msgbox", "wbMx" },
    { "dlg-box", "wbDx" },
    { "dlg-file", "wbFx" },
    { "pre-msgbox", "wbeMxEf" },
    { "pre-box", "wbeDxEf" },
    { "pre-file", "wbeFxEf" },
};

static void run_case(int id, HWND s, HWND x) {
    char args[48];
    const char *p;
    HWND all[8], last = NULL, before = NULL;
    int count = 0, i, next = 1000 + id * 10;
    BOOL windowed = cases[id].steps[0] == 'w';
    printf("%s\n", cases[id].name);
    note("%s", cases[id].name);
    console = dialog_seen = NULL;
    EnableWindow(s, TRUE);
    ShowWindow(s, windowed ? SW_SHOW : SW_HIDE);
    click(x); settle(300);
    if (windowed) {
        click(s);
    } else {
        sprintf(args, "c %d", next);
        CloseHandle(run(exe, args, CREATE_NEW_CONSOLE));
        all[count++] = last = wait_ctl(next++);
        settle(1000);
        console = (HWND)SendMessageA(last, CONSOLE, 0, 0);
        /* (Clear of X.) */
        SetWindowPos(console, NULL, 0, 0, 480, 400, SWP_NOZORDER | SWP_NOACTIVATE);
        if (GetForegroundWindow() != console) { printf("  (console clicked)\n"); click(console); }
    }
    look("setup");
    for (p = cases[id].steps; *p; p++) {
        switch (*p) {
        case 'w': break;
        case 'b':
            before = last;
            if (last) PostMessageA(last, START_B, next, 0);
            else { sprintf(args, "b %d", next); CloseHandle(run(exew, args, 0)); }
            all[count++] = last = wait_ctl(next++);
            look("B started");
            break;
        case 'q': PostMessageA(before, QUIT, 0, 0); settle(1000); look("the one before ended"); break;
        case 'm':
            PostMessageA(last, SHOW_M, count, id);
            sprintf(args, "M%d shown", count);
            look(args);
            break;
        case 'c': click(x); look("X clicked"); break;
        case 'k': key('K'); look("K pressed"); break;
        case 'l': settle(12000); look("12 s later"); break;
        case 'e': EnableWindow(s, FALSE); look("S disabled by P"); break;
        case 'M':
        case 'D':
        case 'F':
            telling = TRUE;
            PostMessageA(last, DIALOG, *p, (LPARAM)s);
            for (i = 0; i < 100 && !dialog_seen; i++) { settle(100); dialog_seen = owned_dialog(); }
            settle(1500);
            printf("    S enabled=%d\n", IsWindowEnabled(s));
            look("dialog shown");
            break;
        case 'x':
            printf("    Esc\n");
            key(VK_ESCAPE);
            settle(1500);
            if (dialog_seen && IsWindow(dialog_seen)) { printf("    (IDCANCEL posted)\n"); PostMessageA(dialog_seen, WM_COMMAND, IDCANCEL, 0); settle(1500); }
            if (dialog_seen && IsWindow(dialog_seen)) { printf("    (WM_CLOSE posted)\n"); PostMessageA(dialog_seen, WM_CLOSE, 0, 0); settle(1500); }
            printf("    S enabled=%d\n", IsWindowEnabled(s));
            look("dialog closed");
            break;
        case 'E': EnableWindow(s, TRUE); look("S enabled by P"); break;
        case 'p': {
            HWND m = (HWND)SendMessageA(last, REPORT, 0, -1);
            click(m);
            look("M clicked");
            SendMessageA(last, REPORT, 0, id);
            break;
        }
        case 's': click(s); look("S clicked"); break;
        case 'f': printf("    SetForegroundWindow(S)=%d\n", SetForegroundWindow(s)); look("S asked for"); break;
        }
    }
    telling = FALSE;
    for (i = count; i-- > 0;) PostMessageA(all[i], QUIT, 0, 0);
    settle(1500);
}

int main(int argc, char **argv) {
    HWND s, x = NULL;
    DWORD timeout = 0;
    int i;
    char *end;
    GetModuleFileNameA(NULL, exe, sizeof exe);
    end = strrchr(exe, '\\') + 1;
    strcpy(end, "out\\fgpass3081-b.txt");
    strcpy(notes, exe);
    strcpy(end, "fgpass3081.exe");
    strcpy(exew, exe);
    strcpy(exew + (end - exe), "fgpass3081w.exe");
    classes();
    if (argc > 2 && !strcmp(argv[1], "x")) {
        ShowWindow(make(CLASS, argv[2], 700, 520), SW_SHOW);
        loop();
        return 0;
    }
    if (argc > 2 && (!strcmp(argv[1], "b") || !strcmp(argv[1], "c"))) {
        char title[32];
        sprintf(title, "ctl %s", argv[2]);
        CreateWindowExA(0, CTL, title, 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, GetModuleHandleA(NULL), NULL);
        loop();
        return 0;
    }
    SystemParametersInfoA(SPI_GETFOREGROUNDLOCKTIMEOUT, 0, &timeout, 0);
    printf("foreground lock timeout %#lx\n", timeout);
    s = s_window = make(CLASS, "S", 700, 60);
    ShowWindow(s, SW_SHOW);
    CloseHandle(run(exew, "x X", 0));
    for (i = 0; i < 100 && !x; i++) { settle(50); x = FindWindowA(CLASS, "X"); }
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) run_case(i, s, x);
    { DWORD tid = GetWindowThreadProcessId(x, NULL); PostThreadMessageA(tid, WM_QUIT, 0, 0); }
    return 0;
}
