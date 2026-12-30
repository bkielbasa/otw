/* What the shell's switch to a window activates when that window has owned
 * popups (#3027): a click on the taskbar of a program with an open dialog.
 *
 *   cl /nologo /W3 lastpopup3027.c user32.lib
 *
 * The app's windows: M unowned; D and E owned by M, or E by D. A second
 * process of this program plays the shell: it takes the foreground with a
 * window of its own (X), switches to M one way, and hands back the
 * foreground window as its exit code. Every case and way starts anew.
 *
 * Lines:
 *   CASE glap M=name D=name setup-fg=name
 *   CASE WAY fg=name enabled=M,D,E visible=M,D,E iconic=M glap=name
 * Ways: stw1 and stw0 (SwitchToThisWindow, TRUE and FALSE), sfw
 * (SetForegroundWindow), alttab (keybd_event). */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef void (WINAPI *SwitchFn)(HWND, BOOL);

static HWND M, D, E, X;
static HANDLE other_thread, other_process;
static DWORD other_thread_id;

static void pump(DWORD ms)
{
    DWORD end = GetTickCount() + ms;
    MSG m;
    int n = 0;
    do {
        while (n++ < 2000 && PeekMessageW(&m, NULL, 0, 0, PM_REMOVE))
            DispatchMessageW(&m);
        n = 0;
        Sleep(5);
    } while ((long)(end - GetTickCount()) > 0);
}

/* Pumps until `h` is signalled, ten seconds at most. */
static int pump_until(HANDLE h)
{
    int i;
    for (i = 0; i < 1000; i++) {
        if (MsgWaitForMultipleObjects(1, &h, FALSE, 10, QS_ALLINPUT) == WAIT_OBJECT_0)
            return 1;
        pump(0);
    }
    return 0;
}

static void register_class(void)
{
    WNDCLASSA c;
    memset(&c, 0, sizeof c);
    c.lpfnWndProc = DefWindowProcA;
    c.hInstance = GetModuleHandleA(NULL);
    c.lpszClassName = "lastpopup";
    c.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassA(&c);
}

static HWND make(const char *name, HWND owner, int at)
{
    return CreateWindowExA(0, "lastpopup", name, WS_OVERLAPPEDWINDOW, at, at, 300, 200, owner, NULL, GetModuleHandleA(NULL), NULL);
}

static const char *name(HWND h)
{
    if (!h) return "0";
    if (h == M) return "M";
    if (h == D) return "D";
    if (h == E) return "E";
    return "other";
}

static void grab(HWND h)
{
    /* (Input of its own, for the right to the foreground: F24, as a tap of
     * Alt opens the window's menu loop, which never returns.) */
    keybd_event(VK_F24, 0, 0, 0);
    keybd_event(VK_F24, 0, KEYEVENTF_KEYUP, 0);
    SetForegroundWindow(h);
    pump(80);
}

static void show(HWND h)
{
    ShowWindow(h, SW_SHOW);
    pump(40);
    grab(h);
}

/* Another thread's window owned by M, until WM_QUIT. */
static DWORD WINAPI thread_popup(LPVOID ready)
{
    MSG m;
    D = make("D", M, 80);
    ShowWindow(D, SW_SHOW);
    SetForegroundWindow(D);
    SetEvent((HANDLE)ready);
    while (GetMessageW(&m, NULL, 0, 0) > 0)
        DispatchMessageW(&m);
    DestroyWindow(D);
    return 0;
}

/* `popup OWNER`: another process's window owned by OWNER. */
static int popup_main(HWND owner)
{
    HANDLE ready = OpenEventA(EVENT_MODIFY_STATE, FALSE, "lastpopup3027-ready");
    HANDLE stop = OpenEventA(SYNCHRONIZE, FALSE, "lastpopup3027-stop");
    HWND h;
    register_class();
    h = make("D", owner, 80);
    ShowWindow(h, SW_SHOW);
    pump(40);
    grab(h);
    SetEvent(ready);
    pump_until(stop);
    DestroyWindow(h);
    return 0;
}

/* `shell WAY TARGET`: the exit code is the foreground window afterwards. */
static int shell_main(const char *way, HWND target)
{
    SwitchFn stw = (SwitchFn)GetProcAddress(GetModuleHandleA("user32"), "SwitchToThisWindow");
    HWND x, fg;
    register_class();
    x = make("X", NULL, 400);
    ShowWindow(x, SW_SHOW);
    pump(40);
    grab(x);
    if (GetForegroundWindow() != x)
        return 1;
    if (!strcmp(way, "stw1") && stw)
        stw(target, TRUE);
    else if (!strcmp(way, "stw0") && stw)
        stw(target, FALSE);
    else if (!strcmp(way, "sfw"))
        SetForegroundWindow(target);
    else if (!strcmp(way, "alttab")) {
        keybd_event(VK_MENU, 0, 0, 0);
        keybd_event(VK_TAB, 0, 0, 0);
        pump(50);
        keybd_event(VK_TAB, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_MENU, 0, KEYEVENTF_KEYUP, 0);
    }
    pump(400);
    fg = GetForegroundWindow();
    if (fg == x)
        return 2;
    return (int)(ULONG_PTR)fg;
}

static HANDLE spawn(const char *args)
{
    char exe[MAX_PATH], line[MAX_PATH + 80];
    STARTUPINFOA si = { sizeof si };
    PROCESS_INFORMATION pi;
    GetModuleFileNameA(NULL, exe, sizeof exe);
    snprintf(line, sizeof line, "\"%s\" %s", exe, args);
    if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi))
        return NULL;
    CloseHandle(pi.hThread);
    AllowSetForegroundWindow(pi.dwProcessId);
    return pi.hProcess;
}

static void clear(void)
{
    HANDLE stop = OpenEventA(EVENT_MODIFY_STATE, FALSE, "lastpopup3027-stop");
    if (other_thread) {
        PostThreadMessageW(other_thread_id, WM_QUIT, 0, 0);
        pump_until(other_thread);
        CloseHandle(other_thread);
        other_thread = NULL;
        D = NULL;
    }
    if (other_process) {
        SetEvent(stop);
        pump_until(other_process);
        CloseHandle(other_process);
        other_process = NULL;
        D = NULL;
    }
    CloseHandle(stop);
    if (E) DestroyWindow(E);
    if (D) DestroyWindow(D);
    if (M) DestroyWindow(M);
    M = D = E = NULL;
    pump(40);
}

static const char *cases[] = {
    "modal",          /* D active, M disabled */
    "nested",         /* E owned by D active, M and D disabled */
    "modeless-popup", /* D active last, M enabled */
    "modeless-main",  /* D, then M active; M enabled */
    "never-active",   /* M disabled, D shown without activation */
    "popup-hidden",   /* D active, then hidden; M disabled */
    "popup-disabled", /* D active, then disabled; M disabled */
    "two-popups",     /* D, E owned by M; D active last; M disabled */
    "destroyed",      /* D, then E active, E destroyed */
    "main-after",     /* M disabled, D active, then M made foreground */
    "no-popup",       /* M disabled alone */
    "other-thread",   /* D of another thread, active; M disabled */
    "other-process",  /* D of another process, active; M disabled */
    "minimized",      /* modal, then M minimized */
    "min-modeless",   /* D active, M enabled, then M minimized */
    "modeless-under", /* D active, M enabled, E another popup shown later without activation */
};

static void build(const char *c)
{
    HANDLE ready;
    clear();
    M = make("M", NULL, 40);
    show(M);
    if (!strcmp(c, "no-popup")) {
        EnableWindow(M, FALSE);
    } else if (!strcmp(c, "other-thread")) {
        ready = CreateEventA(NULL, TRUE, FALSE, NULL);
        other_thread = CreateThread(NULL, 0, thread_popup, ready, 0, &other_thread_id);
        pump_until(ready);
        CloseHandle(ready);
        EnableWindow(M, FALSE);
        pump(80);
    } else if (!strcmp(c, "other-process")) {
        char args[64];
        ready = CreateEventA(NULL, TRUE, FALSE, "lastpopup3027-ready");
        ResetEvent(ready);
        ResetEvent(OpenEventA(EVENT_MODIFY_STATE, FALSE, "lastpopup3027-stop"));
        snprintf(args, sizeof args, "popup %u", (unsigned)(ULONG_PTR)M);
        other_process = spawn(args);
        pump_until(ready);
        CloseHandle(ready);
        D = FindWindowExA(NULL, NULL, "lastpopup", "D");
        EnableWindow(M, FALSE);
        pump(80);
    } else {
        D = make("D", M, 80);
        if (!strcmp(c, "never-active")) {
            EnableWindow(M, FALSE);
            ShowWindow(D, SW_SHOWNOACTIVATE);
            pump(80);
            return;
        }
        if (!strcmp(c, "modeless-popup") || !strcmp(c, "modeless-main") || !strcmp(c, "min-modeless") || !strcmp(c, "modeless-under")) {
            show(D);
            if (!strcmp(c, "modeless-main"))
                grab(M);
            if (!strcmp(c, "modeless-under")) {
                E = make("E", M, 120);
                ShowWindow(E, SW_SHOWNOACTIVATE);
                pump(80);
            }
            if (!strcmp(c, "min-modeless")) {
                ShowWindow(M, SW_MINIMIZE);
                pump(150);
            }
            return;
        }
        EnableWindow(M, FALSE);
        show(D);
        if (!strcmp(c, "nested")) {
            E = make("E", D, 120);
            EnableWindow(D, FALSE);
            show(E);
        } else if (!strcmp(c, "popup-hidden")) {
            ShowWindow(D, SW_HIDE);
        } else if (!strcmp(c, "popup-disabled")) {
            EnableWindow(D, FALSE);
        } else if (!strcmp(c, "two-popups")) {
            E = make("E", M, 120);
            show(E);
            grab(D);
        } else if (!strcmp(c, "destroyed")) {
            E = make("E", M, 120);
            show(E);
            DestroyWindow(E);
            E = NULL;
        } else if (!strcmp(c, "main-after")) {
            grab(M);
        } else if (!strcmp(c, "minimized")) {
            ShowWindow(M, SW_MINIMIZE);
        }
        pump(150);
    }
}

/* Five minutes at most. */
static DWORD WINAPI watchdog(LPVOID unused)
{
    Sleep(300000);
    printf("watchdog\n");
    ExitProcess(9);
    return 0;
}

static int yes(HWND h, BOOL (WINAPI *f)(HWND))
{
    return h ? f(h) != 0 : 0;
}

int main(int argc, char **argv)
{
    static const char *ways[] = { "stw1", "stw0", "sfw", "alttab" };
    HANDLE stop;
    int i, j;
    if (argc == 3 && !strcmp(argv[1], "popup"))
        return popup_main((HWND)(ULONG_PTR)strtoul(argv[2], NULL, 10));
    if (argc == 4 && !strcmp(argv[1], "shell"))
        return shell_main(argv[2], (HWND)(ULONG_PTR)strtoul(argv[3], NULL, 10));
    /* Unbuffered: what was printed stays when a call never returns. */
    setvbuf(stdout, NULL, _IONBF, 0);
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    printf("start\n");
    /* (No SPIF_SENDCHANGE: a broadcast waits for every window.) */
    SystemParametersInfoA(SPI_SETFOREGROUNDLOCKTIMEOUT, 0, NULL, 0);
    register_class();
    stop = CreateEventA(NULL, TRUE, FALSE, "lastpopup3027-stop");
    printf("tray=%d\n", FindWindowA("Shell_TrayWnd", NULL) != NULL);
    for (i = 0; i < (int)(sizeof cases / sizeof *cases); i++) {
        printf("case %s\n", cases[i]);
        build(cases[i]);
        printf("%s glap M=%s D=%s setup-fg=%s\n", cases[i], name(GetLastActivePopup(M)), D ? name(GetLastActivePopup(D)) : "-", name(GetForegroundWindow()));
        for (j = 0; j < 4; j++) {
            char args[64];
            HANDLE p;
            DWORD code = 3;
            build(cases[i]);
            snprintf(args, sizeof args, "shell %s %u", ways[j], (unsigned)(ULONG_PTR)M);
            p = spawn(args);
            /* The app pumps: its activation is its own thread's work. */
            if (p && pump_until(p))
                GetExitCodeProcess(p, &code);
            else if (p)
                TerminateProcess(p, 3);
            printf("%s %s fg=%s enabled=%d,%d,%d visible=%d,%d,%d iconic=%d glap=%s\n", cases[i], ways[j],
                   code == 1 ? "no-rights" : code == 2 ? "X" : code == 3 ? "failed" : name((HWND)(ULONG_PTR)code),
                   yes(M, IsWindowEnabled), yes(D, IsWindowEnabled), yes(E, IsWindowEnabled),
                   yes(M, IsWindowVisible), yes(D, IsWindowVisible), yes(E, IsWindowVisible),
                   yes(M, IsIconic), name(GetLastActivePopup(M)));
            if (p) CloseHandle(p);
            fflush(stdout);
        }
    }
    clear();
    CloseHandle(stop);
    return 0;
}
