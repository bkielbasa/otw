/* What a program does when the session ends while a box of its is open
 * (#3054, MuseScore's first start). Nothing is shut down.
 *
 *   muse3054 HOW WINDOWS COMMAND LINE
 *
 * Starts COMMAND LINE, waits (90 s at most) until it shows WINDOWS visible
 * top-level windows, gives it 8 s more, attaches as a debugger (a fault's
 * place is printed, nothing is changed), and then, by HOW:
 *
 *   seq    WM_QUERYENDSESSION to each top-level window in EnumWindows' order,
 *          each answered before the next; then WM_ENDSESSION TRUE so
 *   back   the same, in the opposite order
 *   once   each message to all the windows at once, then the answers
 *   ask    only WM_QUERYENDSESSION
 *   rm     Windows sends them itself: RmShutdown (WM_CLOSE comes after them)
 *   none   nothing: the program is only watched
 *
 * With `+m` after it the program's message-only windows get the messages
 * too, before the others; with `+t` it is ended as soon as all have answered.
 *
 * `muse3054 windows FILE` is a program of its own to be told: a window of
 * each kind on two threads, which writes to FILE what each gets.
 *
 * Prints the windows, the answers, what was thrown and how the program
 * ended within 20 s. What is left of it is ended.
 */
#include <windows.h>
#include <psapi.h>
#include <restartmanager.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MOST 64
/* How long the windows may take to come (OTW's runner needs longer). */
#ifndef WAIT_S
#define WAIT_S 90
#endif

static DWORD pid;
static HANDLE process;
static HWND windows[MOST];
static int window_count, visible_count, message_only;
static volatile LONG attached, stop;
static DWORD start;

static void say(const char *format, ...)
{
    char line[1024];
    va_list args;
    va_start(args, format);
    _vsnprintf_s(line, sizeof line, _TRUNCATE, format, args);
    va_end(args);
    printf("%6lu %s\n", GetTickCount() - start, line);
    fflush(stdout);
}

static BOOL CALLBACK gather(HWND window, LPARAM unused)
{
    DWORD owner = 0;
    (void)unused;
    GetWindowThreadProcessId(window, &owner);
    if (owner == pid && window_count < MOST) {
        windows[window_count++] = window;
        if (IsWindowVisible(window))
            visible_count++;
    }
    return TRUE;
}

static void find_windows(void)
{
    HWND window = NULL;
    window_count = visible_count = 0;
    while (message_only && (window = FindWindowExA(HWND_MESSAGE, window, NULL, NULL)) != NULL)
        gather(window, 0);
    EnumWindows(gather, 0);
}

static void describe(const char *when)
{
    int i;
    find_windows();
    say("%s: %d windows, %d visible", when, window_count, visible_count);
    for (i = 0; i < window_count; i++) {
        char class_name[128] = "", title[200] = "";
        WCHAR wide[100] = L"";
        HWND owner = GetWindow(windows[i], GW_OWNER);
        RECT r = {0};
        GetClassNameA(windows[i], class_name, sizeof class_name);
        InternalGetWindowText(windows[i], wide, 100);
        WideCharToMultiByte(CP_UTF8, 0, wide, -1, title, sizeof title, NULL, NULL);
        GetWindowRect(windows[i], &r);
        say("  %d %p %s%s owner %p style %08lx ex %08lx %ldx%ld class \"%s\" title \"%s\"", i + 1, (void *)windows[i],
            IsWindowVisible(windows[i]) ? "visible" : "hidden", IsWindowEnabled(windows[i]) ? "" : " disabled", (void *)owner,
            GetWindowLongA(windows[i], GWL_STYLE), GetWindowLongA(windows[i], GWL_EXSTYLE), r.right - r.left, r.bottom - r.top, class_name, title);
    }
}

/* The module of an address in the program, and the offset in it. */
static void place(ULONG_PTR address, char *to, int room)
{
    MEMORY_BASIC_INFORMATION at;
    char path[MAX_PATH] = "";
    const char *name;
    if (!VirtualQueryEx(process, (void *)address, &at, sizeof at) || !at.AllocationBase ||
        !K32GetMappedFileNameA(process, at.AllocationBase, path, sizeof path)) {
        _snprintf_s(to, room, _TRUNCATE, "%p", (void *)address);
        return;
    }
    name = strrchr(path, '\\');
    _snprintf_s(to, room, _TRUNCATE, "%s+0x%llx", name ? name + 1 : path, (unsigned long long)(address - (ULONG_PTR)at.AllocationBase));
}

static void exception(const DEBUG_EVENT *event)
{
    const EXCEPTION_DEBUG_INFO *e = &event->u.Exception;
    char where[MAX_PATH + 40];
    place((ULONG_PTR)e->ExceptionRecord.ExceptionAddress, where, sizeof where);
    say("  exception %08lx, %s chance, thread %lu, at %s", e->ExceptionRecord.ExceptionCode, e->dwFirstChance ? "first" : "second",
        event->dwThreadId, where);
    if (e->ExceptionRecord.ExceptionCode == EXCEPTION_ACCESS_VIOLATION) {
        HANDLE thread = OpenThread(THREAD_GET_CONTEXT, FALSE, event->dwThreadId);
        CONTEXT c;
        c.ContextFlags = CONTEXT_FULL;
        say("    %s 0x%llx", e->ExceptionRecord.ExceptionInformation[0] ? "wrote" : "read", (unsigned long long)e->ExceptionRecord.ExceptionInformation[1]);
        if (thread && GetThreadContext(thread, &c))
            say("    rax 0x%llx rcx 0x%llx rdx 0x%llx r8 0x%llx r9 0x%llx", c.Rax, c.Rcx, c.Rdx, c.R8, c.R9);
        if (thread)
            CloseHandle(thread);
    }
}

static DWORD WINAPI debugger(void *unused)
{
    DEBUG_EVENT event;
    BOOL first = TRUE;
    (void)unused;
    if (!DebugActiveProcess(pid)) {
        say("not attached: error %lu", GetLastError());
        attached = -1;
        return 0;
    }
    DebugSetProcessKillOnExit(FALSE);
    while (!stop) {
        DWORD next = DBG_CONTINUE;
        if (!WaitForDebugEvent(&event, 200))
            continue;
        if (event.dwDebugEventCode == CREATE_PROCESS_DEBUG_EVENT && event.u.CreateProcessInfo.hFile)
            CloseHandle(event.u.CreateProcessInfo.hFile);
        if (event.dwDebugEventCode == LOAD_DLL_DEBUG_EVENT && event.u.LoadDll.hFile)
            CloseHandle(event.u.LoadDll.hFile);
        if (event.dwDebugEventCode == EXCEPTION_DEBUG_EVENT) {
            if (first && event.u.Exception.ExceptionRecord.ExceptionCode == EXCEPTION_BREAKPOINT) {
                first = FALSE; /* (The attaching's own.) */
                attached = 1;
            } else {
                next = DBG_EXCEPTION_NOT_HANDLED;
                exception(&event);
            }
        }
        if (event.dwDebugEventCode == EXIT_PROCESS_DEBUG_EVENT) {
            say("  the process ends: %08lx", event.u.ExitProcess.dwExitCode);
            ContinueDebugEvent(event.dwProcessId, event.dwThreadId, next);
            return 0;
        }
        ContinueDebugEvent(event.dwProcessId, event.dwThreadId, next);
    }
    DebugActiveProcessStop(pid);
    return 0;
}

static void tell(const char *name, UINT message, WPARAM wparam, BOOL backwards)
{
    int n;
    for (n = 0; n < window_count; n++) {
        int i = backwards ? window_count - 1 - n : n;
        DWORD_PTR answer = 0x5555;
        DWORD before = GetTickCount(), error;
        LRESULT sent;
        if (!IsWindow(windows[i])) {
            say("%s to %d: gone", name, i + 1);
            continue;
        }
        SetLastError(0);
        sent = SendMessageTimeoutA(windows[i], message, wparam, 0, SMTO_NORMAL, 5000, &answer);
        error = GetLastError();
        if (sent)
            say("%s to %d: answer %ld in %lu ms", name, i + 1, (long)answer, GetTickCount() - before);
        else
            say("%s to %d: no answer, error %lu, in %lu ms, window %s", name, i + 1, error, GetTickCount() - before,
                IsWindow(windows[i]) ? "there" : "gone");
    }
}

static int answers;

static void CALLBACK answered(HWND window, UINT message, ULONG_PTR number, LRESULT answer)
{
    (void)window;
    answers++;
    say("%s to %d: answer %ld", message == WM_QUERYENDSESSION ? "WM_QUERYENDSESSION" : "WM_ENDSESSION", (int)number, (long)answer);
}

static void tell_at_once(UINT message, WPARAM wparam)
{
    DWORD began = GetTickCount();
    int i, sent = 0;
    MSG msg;
    answers = 0;
    for (i = 0; i < window_count; i++)
        if (SendMessageCallbackA(windows[i], message, wparam, 0, answered, i + 1))
            sent++;
    while (answers < sent && GetTickCount() - began < 5000) {
        MsgWaitForMultipleObjects(0, NULL, FALSE, 100, QS_ALLINPUT);
        while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE))
            DispatchMessageA(&msg);
    }
    say("%d of %d answered", answers, sent);
}

static void restart_manager(void)
{
    DWORD session, error;
    WCHAR key[CCH_RM_SESSION_KEY + 1] = L"";
    RM_UNIQUE_PROCESS which;
    FILETIME a, b, c;
    which.dwProcessId = pid;
    GetProcessTimes(process, &which.ProcessStartTime, &a, &b, &c);
    error = RmStartSession(&session, 0, key);
    if (!error)
        error = RmRegisterResources(session, 0, NULL, 1, &which, 0, NULL);
    say("registered: %lu", error);
    error = RmShutdown(session, 0, NULL);
    say("RmShutdown: %lu", error);
    RmEndSession(session);
}

static FILE *told;

static LRESULT CALLBACK note_it(HWND window, UINT message, WPARAM wparam, LPARAM lparam)
{
    if (message == WM_QUERYENDSESSION || message == WM_ENDSESSION || message == WM_CLOSE) {
        char title[64] = "";
        GetWindowTextA(window, title, sizeof title);
        fprintf(told, "%04x %Ix %Ix to \"%s\"\n", message, wparam, lparam, title);
        fflush(told);
    }
    return DefWindowProcA(window, message, wparam, lparam);
}

static HWND one(const char *title, DWORD style, HWND parent)
{
    return CreateWindowExA(0, "muse3054", title, style, 10, 10, 200, 100, parent, NULL, GetModuleHandleA(NULL), NULL);
}

static DWORD WINAPI second_thread(void *ready)
{
    MSG msg;
    one("thread 2 message-only", 0, HWND_MESSAGE);
    one("thread 2 hidden", WS_OVERLAPPEDWINDOW, NULL);
    SetEvent(ready);
    while (GetMessageA(&msg, NULL, 0, 0) > 0)
        DispatchMessageA(&msg);
    return 0;
}

/* Ends by itself after a minute. */
static int windows_of_each_kind(const char *file)
{
    WNDCLASSA class = {0};
    HANDLE ready = CreateEventA(NULL, FALSE, FALSE, NULL);
    HWND first;
    MSG msg;
    DWORD began = GetTickCount();
    if (fopen_s(&told, file, "w"))
        return 1;
    class.lpfnWndProc = note_it;
    class.hInstance = GetModuleHandleA(NULL);
    class.lpszClassName = "muse3054";
    RegisterClassA(&class);
    one("message-only first", 0, HWND_MESSAGE);
    first = one("visible", WS_OVERLAPPEDWINDOW | WS_VISIBLE, NULL);
    one("child", WS_CHILD | WS_VISIBLE, first);
    one("owned visible", WS_POPUP | WS_CAPTION | WS_VISIBLE, first);
    one("owned hidden", WS_POPUP, first);
    one("hidden", WS_OVERLAPPEDWINDOW, NULL);
    EnableWindow(one("disabled", WS_OVERLAPPEDWINDOW | WS_VISIBLE, NULL), FALSE);
    CreateThread(NULL, 0, second_thread, ready, 0, NULL);
    WaitForSingleObject(ready, 5000);
    one("message-only last", 0, HWND_MESSAGE);
    while (GetTickCount() - began < 60000) {
        MsgWaitForMultipleObjects(0, NULL, FALSE, 500, QS_ALLINPUT);
        while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE))
            DispatchMessageA(&msg);
    }
    return 0;
}

int main(int argc, char **argv)
{
    STARTUPINFOA startup = {sizeof startup};
    PROCESS_INFORMATION started;
    HANDLE thread;
    DWORD code = 0;
    char how[16];
    BOOL at_once;
    int wanted, i;

    start = GetTickCount();
    if (argc == 3 && !strcmp(argv[1], "windows"))
        return windows_of_each_kind(argv[2]);
    if (argc < 4) {
        printf("usage: muse3054 HOW WINDOWS COMMAND\n");
        return 2;
    }
    message_only = strstr(argv[1], "+m") != NULL;
    at_once = strstr(argv[1], "+t") != NULL;
    for (i = 0; i < 15 && argv[1][i] && argv[1][i] != '+'; i++)
        how[i] = argv[1][i];
    how[i] = 0;
    wanted = atoi(argv[2]);
    if (!CreateProcessA(NULL, argv[3], NULL, NULL, FALSE, 0, NULL, NULL, &startup, &started)) {
        say("not started: error %lu", GetLastError());
        return 3;
    }
    pid = started.dwProcessId;
    process = started.hProcess;
    for (i = 0; i < 2 * WAIT_S; i++) {
        Sleep(500);
        find_windows();
        if (visible_count >= wanted || WaitForSingleObject(process, 0) == WAIT_OBJECT_0)
            break;
    }
    Sleep(8000);
    describe("before");

    thread = CreateThread(NULL, 0, debugger, NULL, 0, NULL);
    for (i = 0; i < 100 && !attached; i++)
        Sleep(100);
    say("attached: %ld", attached);

    if (!strcmp(how, "seq") || !strcmp(how, "back") || !strcmp(how, "ask")) {
        BOOL backwards = !strcmp(how, "back");
        tell("WM_QUERYENDSESSION", WM_QUERYENDSESSION, 0, backwards);
        if (strcmp(how, "ask"))
            tell("WM_ENDSESSION", WM_ENDSESSION, TRUE, backwards);
    } else if (!strcmp(how, "once")) {
        tell_at_once(WM_QUERYENDSESSION, 0);
        tell_at_once(WM_ENDSESSION, TRUE);
    } else if (!strcmp(how, "rm")) {
        restart_manager();
    }
    if (at_once)
        say("ended at once: %d", TerminateProcess(process, 0));

    if (WaitForSingleObject(process, 20000) == WAIT_OBJECT_0) {
        GetExitCodeProcess(process, &code);
        say("ended by itself: %08lx", code);
    } else {
        describe("still running after 20 s");
        TerminateProcess(process, 99);
        say("ended here");
    }
    stop = 1;
    WaitForSingleObject(thread, 5000);
    return 0;
}
