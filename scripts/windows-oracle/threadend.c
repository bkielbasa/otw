/* What becomes of a thread's windows when the thread ends (#856).
 *
 *     cl /nologo /W3 threadend.c user32.lib         (x64 and x86)
 *     threadend.exe > threadend.txt
 *
 * stdout: the lines kept (crates/otw-win32-core/src/win32/testdata/
 * threadend-windows.txt, compared in user/threadend_tests.rs).
 *
 * The main thread has a window (WM) and looks for messages; a worker
 * thread makes windows and ends in one of three ways: its function
 * returns, ExitThread, or the main thread's TerminateThread. Printed:
 *
 * - which of the windows are still windows afterwards (the worker's own:
 *   a top-level one, its child, a popup it owns, a message-only one; and
 *   across threads: the main thread's child and owned popup of a worker's
 *   window, the worker's child and owned popup of the main thread's);
 * - every WM_DESTROY, WM_NCDESTROY, WM_PARENTNOTIFY, activation, focus
 *   and capture message a window procedure got, and on which thread;
 * - what the calls that name a window or thread that went answer
 *   (PostMessage, SendMessage, GetWindowThreadProcessId, KillTimer,
 *   PostThreadMessage);
 * - hooks: one the worker set for the main thread, one the main thread
 *   set for the worker (still called? UnhookWindowsHookEx?);
 * - the foreground, active, focus and capture windows when the thread
 *   that had them ends;
 * - #873: what the calls that take a thread id (EnumThreadWindows,
 *   GetGUIThreadInfo, PostThreadMessage, AttachThreadInput,
 *   GetKeyboardLayout, SetWindowsHookEx, GetThreadDesktop) answer for the
 *   calling thread, a running thread with a window, one that made no USER
 *   call, each of those ended, and an id no thread ever had.
 */
#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define M_PING (WM_APP + 1)

static CRITICAL_SECTION lock;
static DWORD main_tid;
static BOOL logging;

static struct {
    HWND hwnd;
    const char *name;
} names[32];
static int name_count;

static void out(const char *format, ...)
{
    char line[400];
    DWORD written;
    int length;
    va_list list;
    va_start(list, format);
    length = vsnprintf(line, sizeof line - 2, format, list);
    va_end(list);
    if (length < 0 || length > (int)sizeof line - 2)
        length = (int)sizeof line - 2;
    line[length++] = '\n';
    EnterCriticalSection(&lock);
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), line, (DWORD)length, &written, 0);
    LeaveCriticalSection(&lock);
}

static const char *name_of(HWND hwnd)
{
    int i;
    if (!hwnd)
        return "none";
    for (i = name_count - 1; i >= 0; i--)
        if (names[i].hwnd == hwnd)
            return names[i].name;
    return "another";
}

static void named(HWND hwnd, const char *name)
{
    EnterCriticalSection(&lock);
    names[name_count].hwnd = hwnd;
    names[name_count].name = name;
    name_count++;
    LeaveCriticalSection(&lock);
}

static const char *thread_name(void)
{
    return GetCurrentThreadId() == main_tid ? "the main thread" : "the worker";
}

static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam)
{
    if (logging) {
        const char *who = name_of(hwnd), *on = thread_name();
        switch (message) {
        case WM_DESTROY:
            out("  %s on %s: WM_DESTROY", who, on);
            break;
        case WM_NCDESTROY:
            out("  %s on %s: WM_NCDESTROY", who, on);
            break;
        case WM_CLOSE:
            out("  %s on %s: WM_CLOSE", who, on);
            break;
        case WM_PARENTNOTIFY:
            if (LOWORD(wparam) == WM_DESTROY)
                out("  %s on %s: WM_PARENTNOTIFY WM_DESTROY of %s", who, on, name_of((HWND)lparam));
            break;
        case WM_ACTIVATE:
            out("  %s on %s: WM_ACTIVATE %d, the other %s", who, on, (int)LOWORD(wparam), name_of((HWND)lparam));
            break;
        case WM_NCACTIVATE:
            out("  %s on %s: WM_NCACTIVATE %d", who, on, (int)wparam);
            break;
        case WM_ACTIVATEAPP:
            out("  %s on %s: WM_ACTIVATEAPP %d", who, on, (int)wparam);
            break;
        case WM_SETFOCUS:
            out("  %s on %s: WM_SETFOCUS from %s", who, on, name_of((HWND)wparam));
            break;
        case WM_KILLFOCUS:
            out("  %s on %s: WM_KILLFOCUS to %s", who, on, name_of((HWND)wparam));
            break;
        case WM_CAPTURECHANGED:
            out("  %s on %s: WM_CAPTURECHANGED to %s", who, on, name_of((HWND)lparam));
            break;
        case WM_SHOWWINDOW:
            out("  %s on %s: WM_SHOWWINDOW %d", who, on, (int)wparam);
            break;
        case WM_CANCELMODE:
            out("  %s on %s: WM_CANCELMODE", who, on);
            break;
        case WM_TIMER:
            out("  %s on %s: WM_TIMER %d", who, on, (int)wparam);
            break;
        }
    }
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

static HWND make(const char *name, DWORD style, HWND parent)
{
    HWND hwnd = CreateWindowExW(0, L"otw-threadend", L"w", style, 20, 20, 200, 150, parent, 0, GetModuleHandleW(0), 0);
    named(hwnd, name);
    return hwnd;
}

/* The running thread's messages for `ms`. */
static void pump(DWORD ms)
{
    DWORD until = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE))
            DispatchMessageW(&msg);
        if ((int)(until - GetTickCount()) <= 0)
            break;
        Sleep(10);
    }
}

/* Wait for `handle`, carrying out what is sent meanwhile. */
static void wait_pumping(HANDLE handle)
{
    MSG msg;
    while (MsgWaitForMultipleObjects(1, &handle, FALSE, 20000, QS_ALLINPUT) == WAIT_OBJECT_0 + 1)
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE))
            DispatchMessageW(&msg);
}

enum { RETURNS, EXIT_THREAD, TERMINATED, WAYS };
static const char *const way_names[WAYS] = {"returns", "ExitThread", "TerminateThread"};

static HWND wm;
static HANDLE ready, go, leave;
static int way, scenario;
/* The worker's windows, and the main thread's made inside them. */
static HWND a, c, p, o, tc, tp, mc, mp;
static HHOOK worker_hook, worker_hook2, main_hook;
static LONG hook_calls, hook2_calls;

static LRESULT CALLBACK get_hook(int code, WPARAM wparam, LPARAM lparam)
{
    if (code >= 0 && ((MSG *)lparam)->message == M_PING)
        InterlockedIncrement(&hook_calls);
    return CallNextHookEx(0, code, wparam, lparam);
}

static LRESULT CALLBACK call_hook(int code, WPARAM wparam, LPARAM lparam)
{
    if (code >= 0 && ((CWPSTRUCT *)lparam)->message == M_PING)
        InterlockedIncrement(&hook2_calls);
    return CallNextHookEx(0, code, wparam, lparam);
}

static LRESULT CALLBACK idle_hook(int code, WPARAM wparam, LPARAM lparam)
{
    return CallNextHookEx(0, code, wparam, lparam);
}

static DWORD WINAPI worker(void *param)
{
    MSG msg;
    (void)param;
    PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE);
    switch (scenario) {
    case 0: /* its own windows */
        a = make("A", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0);
        c = make("C", WS_CHILD | WS_VISIBLE, a);
        p = make("P", WS_POPUP | WS_VISIBLE, a);
        o = make("O", 0, HWND_MESSAGE);
        SetTimer(a, 1, 60000, 0);
        PostMessageW(a, M_PING, 0, 0);
        break;
    case 1: /* windows across threads */
        a = make("A", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0);
        SetEvent(ready);
        /* (The main thread makes MC and MP inside A meanwhile.) */
        {
            HANDLE handles[1];
            handles[0] = go;
            while (MsgWaitForMultipleObjects(1, handles, FALSE, 20000, QS_ALLINPUT) == WAIT_OBJECT_0 + 1)
                while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE))
                    DispatchMessageW(&msg);
        }
        tc = make("TC", WS_CHILD | WS_VISIBLE, wm);
        tp = make("TP", WS_POPUP | WS_VISIBLE, wm);
        break;
    case 2: /* hooks */
        a = make("A", WS_OVERLAPPEDWINDOW, 0);
        worker_hook = SetWindowsHookExW(WH_GETMESSAGE, get_hook, 0, main_tid);
        worker_hook2 = SetWindowsHookExW(WH_CALLWNDPROC, call_hook, 0, main_tid);
        break;
    case 3: /* the foreground, the focus and the capture */
        a = make("A", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0);
        c = make("C", WS_CHILD | WS_VISIBLE, a);
        SetForegroundWindow(a);
        SetFocus(c);
        SetCapture(a);
        out("%s: before, on the worker: foreground %s, active %s, focus %s, capture %s", way_names[way], name_of(GetForegroundWindow()), name_of(GetActiveWindow()), name_of(GetFocus()),
            name_of(GetCapture()));
        break;
    }
    logging = TRUE;
    SetEvent(ready);
    {
        HANDLE handles[1];
        handles[0] = leave;
        while (MsgWaitForMultipleObjects(1, handles, FALSE, 20000, QS_ALLINPUT) == WAIT_OBJECT_0 + 1)
            while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE))
                if (msg.message != M_PING)
                    DispatchMessageW(&msg);
    }
    if (way == EXIT_THREAD)
        ExitThread(3);
    if (way == TERMINATED)
        Sleep(INFINITE);
    return 0;
}

static void is_windows(const char *when, const HWND *windows, const char *const *labels, int count)
{
    char line[300];
    int i;
    sprintf(line, "%s: %s:", way_names[way], when);
    for (i = 0; i < count; i++)
        sprintf(line + strlen(line), " IsWindow(%s)=%d", labels[i], (int)IsWindow(windows[i]));
    out("%s", line);
}

static int count_thread_windows;
static BOOL CALLBACK count_window(HWND hwnd, LPARAM lparam)
{
    (void)hwnd;
    (void)lparam;
    count_thread_windows++;
    return TRUE;
}

static void run(void)
{
    HANDLE thread;
    DWORD tid, error;
    BOOL ok;
    LRESULT sent;
    const char *name = way_names[way];

    name_count = 1; /* (WM stays) */
    logging = FALSE;
    a = c = p = o = tc = tp = mc = mp = 0;
    ResetEvent(ready);
    ResetEvent(go);
    ResetEvent(leave);
    thread = CreateThread(0, 0, worker, 0, 0, &tid);
    wait_pumping(ready);
    if (scenario == 1) {
        ResetEvent(ready);
        mc = make("MC", WS_CHILD | WS_VISIBLE, a);
        mp = make("MP", WS_POPUP | WS_VISIBLE, a);
        SetEvent(go);
        wait_pumping(ready);
    }
    if (scenario == 2) {
        main_hook = SetWindowsHookExW(WH_GETMESSAGE, idle_hook, 0, tid);
        hook_calls = hook2_calls = 0;
        PostMessageW(wm, M_PING, 0, 0);
        pump(100);
        SendMessageW(wm, M_PING, 0, 0);
        out("%s: before: the worker's hooks for the main thread: set %d and %d, called %d and %d times; the main thread's for the worker: set %d", name, worker_hook != 0, worker_hook2 != 0,
            (int)hook_calls, (int)hook2_calls, main_hook != 0);
    }
    if (scenario == 3)
        pump(200);

    SetEvent(leave);
    if (way == TERMINATED) {
        Sleep(300);
        TerminateThread(thread, 4);
    }
    WaitForSingleObject(thread, 10000);

    switch (scenario) {
    case 0: {
        const HWND windows[] = {a, c, p, o};
        static const char *const labels[] = {"A", "C", "P", "O"};
        DWORD pid = 0xBAD, owner;
        is_windows("at once", windows, labels, 4);
        pump(300);
        is_windows("after the main thread looked", windows, labels, 4);
        SetLastError(0xDEAD);
        owner = GetWindowThreadProcessId(a, &pid);
        error = GetLastError();
        out("%s: GetWindowThreadProcessId(A)=%lu, error %lu", name, (unsigned long)owner, (unsigned long)error);
        SetLastError(0xDEAD);
        sent = SendMessageW(a, M_PING, 0, 0);
        error = GetLastError();
        out("%s: SendMessage(A)=%d, error %lu", name, (int)sent, (unsigned long)error);
        SetLastError(0xDEAD);
        ok = PostMessageW(a, M_PING, 0, 0);
        error = GetLastError();
        out("%s: PostMessage(A)=%d, error %lu", name, (int)ok, (unsigned long)error);
        SetLastError(0xDEAD);
        ok = SendNotifyMessageW(a, M_PING, 0, 0);
        error = GetLastError();
        out("%s: SendNotifyMessage(A)=%d, error %lu", name, (int)ok, (unsigned long)error);
        SetLastError(0xDEAD);
        ok = KillTimer(a, 1);
        error = GetLastError();
        out("%s: KillTimer(A)=%d, error %lu", name, (int)ok, (unsigned long)error);
        SetLastError(0xDEAD);
        ok = PostThreadMessageW(tid, M_PING, 0, 0);
        error = GetLastError();
        out("%s: PostThreadMessage(the worker)=%d, error %lu", name, (int)ok, (unsigned long)error);
        count_thread_windows = 0;
        SetLastError(0xDEAD);
        ok = EnumThreadWindows(tid, count_window, 0);
        error = GetLastError();
        out("%s: EnumThreadWindows(the worker)=%d, error %lu, %d windows", name, (int)ok, (unsigned long)error, count_thread_windows);
        SetLastError(0xDEAD);
        ok = DestroyWindow(a);
        error = GetLastError();
        out("%s: DestroyWindow(A)=%d, error %lu", name, (int)ok, (unsigned long)error);
        break;
    }
    case 1: {
        const HWND windows[] = {a, mc, mp, tc, tp};
        static const char *const labels[] = {"A", "MC", "MP", "TC", "TP"};
        is_windows("at once", windows, labels, 5);
        pump(300);
        is_windows("after the main thread looked", windows, labels, 5);
        if (IsWindow(mc))
            DestroyWindow(mc);
        if (IsWindow(mp))
            DestroyWindow(mp);
        break;
    }
    case 2: {
        hook_calls = hook2_calls = 0;
        PostMessageW(wm, M_PING, 0, 0);
        pump(100);
        SendMessageW(wm, M_PING, 0, 0);
        out("%s: after: the worker's hooks called %d and %d times", name, (int)hook_calls, (int)hook2_calls);
        SetLastError(0xDEAD);
        ok = UnhookWindowsHookEx(worker_hook);
        error = GetLastError();
        out("%s: UnhookWindowsHookEx(the worker's WH_GETMESSAGE for the main thread)=%d, error %lu", name, (int)ok, (unsigned long)error);
        SetLastError(0xDEAD);
        ok = UnhookWindowsHookEx(worker_hook2);
        error = GetLastError();
        out("%s: UnhookWindowsHookEx(the worker's WH_CALLWNDPROC for the main thread)=%d, error %lu", name, (int)ok, (unsigned long)error);
        SetLastError(0xDEAD);
        ok = UnhookWindowsHookEx(main_hook);
        error = GetLastError();
        out("%s: UnhookWindowsHookEx(the main thread's for the worker)=%d, error %lu", name, (int)ok, (unsigned long)error);
        break;
    }
    case 3:
        out("%s: at once: foreground %s, the main thread's active %s, focus %s, capture %s", name, name_of(GetForegroundWindow()), name_of(GetActiveWindow()), name_of(GetFocus()), name_of(GetCapture()));
        pump(500);
        out("%s: after the main thread looked: foreground %s, the main thread's active %s, focus %s, capture %s", name, name_of(GetForegroundWindow()), name_of(GetActiveWindow()), name_of(GetFocus()),
            name_of(GetCapture()));
        /* (The main thread's window in front again for the next one.) */
        logging = FALSE;
        SetForegroundWindow(wm);
        pump(200);
        out("%s: the main thread's window asked to the front: foreground %s", name, name_of(GetForegroundWindow()));
        break;
    }
    logging = FALSE;
    CloseHandle(thread);
}

/* #873: what the calls that take a thread id answer for `tid`. */
static void calls_naming(const char *who, DWORD tid)
{
    GUITHREADINFO info;
    DWORD error;
    BOOL ok;
    HKL layout;
    HHOOK hook;
    HDESK desk;

    count_thread_windows = 0;
    SetLastError(0xDEAD);
    ok = EnumThreadWindows(tid, count_window, 0);
    error = GetLastError();
    out("%s: EnumThreadWindows=%d, error %lu, %d windows", who, (int)ok, (unsigned long)error, count_thread_windows);

    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    SetLastError(0xDEAD);
    ok = GetGUIThreadInfo(tid, &info);
    error = GetLastError();
    out("%s: GetGUIThreadInfo=%d, error %lu", who, (int)ok, (unsigned long)error);

    SetLastError(0xDEAD);
    ok = PostThreadMessageW(tid, M_PING, 0, 0);
    error = GetLastError();
    out("%s: PostThreadMessage=%d, error %lu", who, (int)ok, (unsigned long)error);

    SetLastError(0xDEAD);
    ok = AttachThreadInput(main_tid, tid, TRUE);
    error = GetLastError();
    out("%s: AttachThreadInput(the main thread, it, TRUE)=%d, error %lu", who, (int)ok, (unsigned long)error);
    if (ok) {
        SetLastError(0xDEAD);
        ok = AttachThreadInput(main_tid, tid, FALSE);
        error = GetLastError();
        out("%s: AttachThreadInput(the main thread, it, FALSE)=%d, error %lu", who, (int)ok, (unsigned long)error);
    }
    SetLastError(0xDEAD);
    ok = AttachThreadInput(tid, main_tid, TRUE);
    error = GetLastError();
    out("%s: AttachThreadInput(it, the main thread, TRUE)=%d, error %lu", who, (int)ok, (unsigned long)error);
    if (ok)
        AttachThreadInput(tid, main_tid, FALSE);
    SetLastError(0xDEAD);
    ok = AttachThreadInput(main_tid, tid, FALSE);
    error = GetLastError();
    out("%s: AttachThreadInput(the main thread, it, FALSE) when not attached=%d, error %lu", who, (int)ok, (unsigned long)error);

    SetLastError(0xDEAD);
    layout = GetKeyboardLayout(tid);
    error = GetLastError();
    out("%s: GetKeyboardLayout=%s, error %lu", who, !layout ? "0" : layout == GetKeyboardLayout(0) ? "the caller's" : "another", (unsigned long)error);

    SetLastError(0xDEAD);
    hook = SetWindowsHookExW(WH_GETMESSAGE, idle_hook, 0, tid);
    error = GetLastError();
    out("%s: SetWindowsHookEx(WH_GETMESSAGE)=%s, error %lu", who, hook ? "a hook" : "0", (unsigned long)error);
    if (hook)
        UnhookWindowsHookEx(hook);
    SetLastError(0xDEAD);
    hook = SetWindowsHookExW(WH_KEYBOARD, idle_hook, 0, tid);
    error = GetLastError();
    out("%s: SetWindowsHookEx(WH_KEYBOARD)=%s, error %lu", who, hook ? "a hook" : "0", (unsigned long)error);
    if (hook)
        UnhookWindowsHookEx(hook);

    SetLastError(0xDEAD);
    desk = GetThreadDesktop(tid);
    error = GetLastError();
    out("%s: GetThreadDesktop=%s, error %lu", who, !desk ? "0" : desk == GetThreadDesktop(main_tid) ? "the caller's" : "another", (unsigned long)error);
}

static DWORD WINAPI window_thread(void *param)
{
    HANDLE *events = param;
    MSG msg;
    HWND hwnd = CreateWindowExW(0, L"otw-threadend", L"w", WS_OVERLAPPEDWINDOW, 20, 20, 200, 150, 0, 0, GetModuleHandleW(0), 0);
    PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE);
    SetEvent(events[0]);
    while (MsgWaitForMultipleObjects(1, &events[1], FALSE, 20000, QS_ALLINPUT) == WAIT_OBJECT_0 + 1)
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE))
            DispatchMessageW(&msg);
    (void)hwnd;
    return 0;
}

/* (No USER call at all: the thread has no message queue.) */
static DWORD WINAPI plain_thread(void *param)
{
    HANDLE *events = param;
    SetEvent(events[0]);
    WaitForSingleObject(events[1], 20000);
    return 0;
}

static void thread_calls(void)
{
    HANDLE events[2], thread;
    DWORD tid, never;
    int kind;
    events[0] = CreateEventW(0, TRUE, FALSE, 0);
    events[1] = CreateEventW(0, TRUE, FALSE, 0);
    calls_naming("the calling thread", main_tid);
    for (kind = 0; kind < 2; kind++) {
        ResetEvent(events[0]);
        ResetEvent(events[1]);
        thread = CreateThread(0, 0, kind ? plain_thread : window_thread, events, 0, &tid);
        wait_pumping(events[0]);
        calls_naming(kind ? "a running thread that made no USER call" : "a running thread with a window", tid);
        SetEvent(events[1]);
        WaitForSingleObject(thread, 10000);
        pump(100);
        calls_naming(kind ? "a thread that made no USER call and ended" : "a thread with a window that ended", tid);
        CloseHandle(thread);
    }
    /* An id no thread has (ids are multiples of 4): the first such above this one. */
    for (never = 0x7FFF0000; ; never += 4) {
        HANDLE probe = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, never);
        if (!probe)
            break;
        CloseHandle(probe);
    }
    calls_naming("a thread that never was", never);
    CloseHandle(events[0]);
    CloseHandle(events[1]);
}

int main(void)
{
    static const char *const scenarios[] = {
        "the worker's own windows: A, its child C, its owned popup P, the message-only O",
        "windows across threads: the main thread's child MC and owned popup MP of the worker's A; the worker's child TC and owned popup TP of the main thread's WM",
        "hooks",
        "the foreground, the active window, the focus and the capture",
    };
    WNDCLASSW cls = {0};
    OSVERSIONINFOW version = {sizeof version};

    InitializeCriticalSection(&lock);
    main_tid = GetCurrentThreadId();
    cls.lpfnWndProc = proc;
    cls.hInstance = GetModuleHandleW(0);
    cls.lpszClassName = L"otw-threadend";
    cls.hCursor = LoadCursorW(0, (LPCWSTR)IDC_ARROW);
    RegisterClassW(&cls);
    ready = CreateEventW(0, TRUE, FALSE, 0);
    go = CreateEventW(0, TRUE, FALSE, 0);
    leave = CreateEventW(0, TRUE, FALSE, 0);
    wm = make("WM", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0);
    SetForegroundWindow(wm);
    pump(300);
    (void)version;
    out("pointer size %d", (int)sizeof(void *));
    out("the main thread's window in front: foreground %s", name_of(GetForegroundWindow()));
    for (scenario = 0; scenario < 4; scenario++) {
        out("# %s", scenarios[scenario]);
        for (way = 0; way < WAYS; way++)
            run();
    }
    out("# calls that name a thread");
    thread_calls();
    out("done");
    return 0;
}
