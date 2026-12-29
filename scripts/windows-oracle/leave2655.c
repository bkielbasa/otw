/* A thread that ends inside a callback (#2655): what the DLLs are told, its
 * exit code, and what becomes of those who wait for what the callback was
 * part of. Each case runs in a process of its own, a copy of this one, with
 * leave2655dll.dll told of its threads.
 *
 * cl /nologo /W3 /MT leave2655.c */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mmsystem.h>
#include <process.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "winmm.lib")

typedef LONG (NTAPI *Nt)(HANDLE, LONG);
typedef void (NTAPI *RtlExit)(LONG);
typedef LONG (*Told)(LONG);

static HMODULE dll;
static Told told;
static HANDLE ready, go;
static HWND window;
static const char *way;
static LONG calls;

/* How often the DLL was told DLL_THREAD_DETACH since the last time. */
static LONG detached(void) { return told(DLL_THREAD_DETACH); }

static void leave_by(const char *how)
{
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    if (!strcmp(how, "ExitThread")) ExitThread(4);
    if (!strcmp(how, "_endthreadex")) _endthreadex(5);
    if (!strcmp(how, "_endthread")) _endthread();
    if (!strcmp(how, "FreeLibraryAndExitThread")) FreeLibraryAndExitThread(LoadLibraryA("leave2655dll.dll"), 6);
    if (!strcmp(how, "RtlExitUserThread")) ((RtlExit)GetProcAddress(ntdll, "RtlExitUserThread"))(7);
    if (!strcmp(how, "TerminateThread")) TerminateThread(GetCurrentThread(), 8);
    if (!strcmp(how, "NtTerminateThread")) ((Nt)GetProcAddress(ntdll, "NtTerminateThread"))(NULL, 9);
    printf("  %s came back\n", how);
}

static BOOL CALLBACK locale(char *name) { InterlockedIncrement(&calls); leave_by(way); return TRUE; }
static DWORD WINAPI inside(void *unused) { EnumSystemLocalesA(locale, LCID_INSTALLED); printf("  the call came back\n"); return 99; }

static void ended(const char *what, HANDLE thread)
{
    DWORD code = 98, result = WaitForSingleObject(thread, 3000);
    GetExitCodeThread(thread, &code);
    printf("  %s: waited %lx, code %lx, detached %ld\n", what, result, code, detached());
}

static HANDLE thread(LPTHREAD_START_ROUTINE start, void *with) { return CreateThread(NULL, 0, start, with, 0, NULL); }

/* A thread that may never return: what `start` printed, or that. */
static void within(const char *what, LPTHREAD_START_ROUTINE start)
{
    HANDLE handle = thread(start, NULL);
    if (WaitForSingleObject(handle, 1500)) printf("  %s does not return\n", what);
}

/* ---- windows ---- */

static DWORD WINAPI returns_later(void *unused) { Sleep(700); printf("  the other thread returns\n"); return 11; }
static BOOL CALLBACK leaves_enum(HWND hwnd, LPARAM unused) { ExitThread(4); }

static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM w, LPARAM l)
{
    switch (message) {
    case WM_USER: ExitThread(4);
    case WM_USER + 1: ReplyMessage(77); ExitThread(4);
    case WM_USER + 2: SetEvent(ready); WaitForSingleObject(go, INFINITE); ExitThread(4);
    case WM_USER + 3: SetEvent(ready); Sleep(INFINITE);
    case WM_USER + 4: SendMessageA(hwnd, WM_USER + 5, 0, 0); printf("  sent\n"); return 1;
    case WM_USER + 5: EnumWindows(leaves_enum, 0); printf("  enumerated\n"); return 1;
    case WM_USER + 6: return 66;
    case WM_DESTROY: case WM_NCDESTROY: printf("  window message %x\n", message);
    }
    return DefWindowProcA(hwnd, message, w, l);
}

static void make_window(void)
{
    WNDCLASSA class;
    memset(&class, 0, sizeof class);
    class.lpfnWndProc = proc;
    class.lpszClassName = "Leave2655";
    RegisterClassA(&class);
    window = CreateWindowA("Leave2655", "", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
}

static DWORD WINAPI pumps(void *unused)
{
    MSG message;
    make_window();
    SetEvent(ready);
    while (GetMessageA(&message, NULL, 0, 0)) DispatchMessageA(&message);
    return 97;
}

static HANDLE pump_thread(void)
{
    HANDLE handle = thread(pumps, NULL);
    WaitForSingleObject(ready, 3000);
    return handle;
}

static void send(const char *what, UINT message)
{
    LRESULT result;
    DWORD error;
    SetLastError(1234);
    result = SendMessageA(window, message, 0, 0);
    error = GetLastError();
    printf("  %s: %ld, error %lu\n", what, (long)result, error);
}

static DWORD WINAPI sends_after(void *unused) { send("sent while the other was carried out", WM_USER + 6); return 0; }
static DWORD WINAPI sends_first(void *message) { send("sent", (UINT)(UINT_PTR)message); return 0; }

static LRESULT CALLBACK hook(int code, WPARAM w, LPARAM l) { ExitThread(4); }
static void CALLBACK timer(HWND hwnd, UINT message, UINT_PTR id, DWORD time) { ExitThread(4); }

static DWORD WINAPI timer_thread(void *unused)
{
    MSG message;
    SetTimer(NULL, 0, 10, timer);
    while (GetMessageA(&message, NULL, 0, 0)) DispatchMessageA(&message);
    return 97;
}

/* ---- other callbacks ---- */

static void CALLBACK apc(ULONG_PTR which) { InterlockedIncrement(&calls); if (which == 1) ExitThread(4); }
static DWORD WINAPI alertable(void *unused)
{
    QueueUserAPC(apc, GetCurrentThread(), 1);
    QueueUserAPC(apc, GetCurrentThread(), 2);
    SleepEx(INFINITE, TRUE);
    return 97;
}

static INIT_ONCE once;
static BOOL CALLBACK once_leaves(PINIT_ONCE one, void *with, void **context) { ExitThread(4); }
static BOOL CALLBACK once_goes(PINIT_ONCE one, void *with, void **context) { printf("  begun again\n"); return TRUE; }
static DWORD WINAPI once_first(void *unused) { InitOnceExecuteOnce(&once, once_leaves, NULL, NULL); return 97; }
static DWORD WINAPI once_second(void *unused) { printf("  InitOnceExecuteOnce: %d\n", InitOnceExecuteOnce(&once, once_goes, NULL, NULL)); return 0; }

static DWORD WINAPI loads(void *unused) { LoadLibraryA("leave2655two.dll"); printf("  loaded\n"); return 97; }
static DWORD WINAPI loads_again(void *unused) { printf("  LoadLibrary again: %d\n", LoadLibraryA("leave2655two.dll") != NULL); return 0; }
static DWORD WINAPI frees(void *unused) { FreeLibrary(GetModuleHandleA("leave2655two.dll")); printf("  freed\n"); return 97; }
static DWORD WINAPI finds(void *unused) { printf("  there: %d\n", GetModuleHandleA("leave2655two.dll") != NULL); return 0; }
static DWORD WINAPI nothing(void *unused) { return 3; }
static DWORD WINAPI begins(void *unused) { ended("another thread", thread(nothing, NULL)); return 0; }

static int leaves_in_filter(void) { ExitThread(4); }
static DWORD WINAPI filter(void *unused)
{
    __try { RaiseException(0xE1234567, 0, 0, NULL); } __except (leaves_in_filter()) { printf("  handled\n"); }
    return 97;
}
static LONG CALLBACK vectored(EXCEPTION_POINTERS *info) { ExitThread(4); }
static DWORD WINAPI raises(void *unused) { *(volatile int *)16 = 1; return 97; }
static DWORD WINAPI has_finally(void *unused)
{
    __try { EnumSystemLocalesA(locale, LCID_INSTALLED); } __finally { printf("  __finally\n"); }
    return 97;
}
static DWORD WINAPI unwinding(void *unused)
{
    __try {
        __try { RaiseException(0xE1234567, 0, 0, NULL); } __finally { ExitThread(4); }
    } __except (EXCEPTION_EXECUTE_HANDLER) { printf("  handled\n"); }
    return 97;
}

/* ---- the thread pool ---- */

static HANDLE pool_thread;
static LONG ran;
static void own_thread(void) { DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &pool_thread, 0, FALSE, DUPLICATE_SAME_ACCESS); }
static void leave_pool(void) { own_thread(); SetEvent(ready); ExitThread(4); }
static void CALLBACK work(PTP_CALLBACK_INSTANCE instance, void *context, PTP_WORK item) { if (InterlockedIncrement(&ran) == 1) leave_pool(); }
static void CALLBACK pool_timer(PTP_CALLBACK_INSTANCE instance, void *context, PTP_TIMER item) { leave_pool(); }
static void CALLBACK fired(void *context, BOOLEAN timed) { leave_pool(); }
static void CALLBACK media(UINT id, UINT message, DWORD_PTR user, DWORD_PTR one, DWORD_PTR two) { if (InterlockedIncrement(&ran) == 1) leave_pool(); }
static PTP_WORK item;
static PTP_TIMER pool_item;
static HANDLE queue_timer, wait_handle;
static DWORD WINAPI waits_work(void *unused) { WaitForThreadpoolWorkCallbacks(item, FALSE); printf("  waited for the work\n"); return 0; }
static DWORD WINAPI waits_timer(void *unused) { WaitForThreadpoolTimerCallbacks(pool_item, FALSE); printf("  waited for the timer\n"); return 0; }
static DWORD WINAPI deletes_timer(void *unused) { printf("  DeleteTimerQueueTimer: %d\n", DeleteTimerQueueTimer(NULL, queue_timer, INVALID_HANDLE_VALUE)); return 0; }
static DWORD WINAPI unregisters(void *unused) { printf("  UnregisterWaitEx: %d\n", UnregisterWaitEx(wait_handle, INVALID_HANDLE_VALUE)); return 0; }

static void left_pool(void)
{
    printf("  called: %lx\n", WaitForSingleObject(ready, 3000));
    ended("its thread", pool_thread);
}

/* ---- the first thread, and threads ended by another ---- */

static BOOL CALLBACK first_leaves(char *name) { ExitThread(10); }
static BOOL CALLBACK worker_leaves(char *name) { printf("  the other thread leaves\n"); ExitThread(12); }
static DWORD WINAPI leaves_later(void *unused) { Sleep(700); EnumSystemLocalesA(worker_leaves, LCID_INSTALLED); return 97; }
static DWORD WINAPI sends_to_first(void *unused)
{
    send("sent to the first thread", WM_USER + 7);
    printf("  a window still: %d\n", IsWindow(window));
    Sleep(300);
    return 11;
}
static LRESULT CALLBACK first_proc(HWND hwnd, UINT message, WPARAM w, LPARAM l)
{
    if (message == WM_USER + 7) ExitThread(10);
    return DefWindowProcA(hwnd, message, w, l);
}
static BOOL CALLBACK stays(char *name) { SetEvent(ready); Sleep(INFINITE); return TRUE; }
static volatile LONG counter;
static BOOL CALLBACK spins(char *name) { SetEvent(ready); for (;;) counter++; }
static DWORD WINAPI stays_inside(void *unused) { EnumSystemLocalesA(stays, LCID_INSTALLED); return 97; }
static DWORD WINAPI spins_inside(void *unused) { EnumSystemLocalesA(spins, LCID_INSTALLED); return 97; }
static HANDLE first;
static DWORD WINAPI ends_first(void *unused)
{
    WaitForSingleObject(ready, 3000);
    printf("  terminated %d\n", TerminateThread(first, 21));
    ended("the first thread", first);
    Sleep(200);
    return 13;
}

static HANDLE mutex;
static BOOL CALLBACK holds(char *name) { WaitForSingleObject(mutex, INFINITE); ExitThread(4); }
static DWORD WINAPI holds_inside(void *unused) { EnumSystemLocalesA(holds, LCID_INSTALLED); return 97; }

static int run(const char *name)
{
    HANDLE handle, other;
    HHOOK set;
    detached();
    if (!strcmp(name, "ways")) {
        static const char *const ways[] = { "ExitThread", "_endthreadex", "_endthread", "FreeLibraryAndExitThread",
                                            "RtlExitUserThread", "TerminateThread", "NtTerminateThread" };
        int i;
        for (i = 0; i < sizeof ways / sizeof ways[0]; i++) {
            way = ways[i];
            ended(way, thread(inside, NULL));
        }
        printf("  called %ld\n", calls);
    } else if (!strcmp(name, "send")) {
        handle = pump_thread();
        send("sent", WM_USER);
        ended("its thread", handle);
        printf("  a window still: %d\n", IsWindow(window));
    } else if (!strcmp(name, "send-timeout")) {
        DWORD_PTR result = 55;
        LRESULT answer;
        DWORD error;
        handle = pump_thread();
        SetLastError(1234);
        answer = SendMessageTimeoutA(window, WM_USER, 0, 0, SMTO_NORMAL, 3000, &result);
        error = GetLastError();
        printf("  sent: %ld, result %ld, error %lu\n", (long)answer, (long)result, error);
        ended("its thread", handle);
    } else if (!strcmp(name, "send-reply")) {
        handle = pump_thread();
        send("sent", WM_USER + 1);
        ended("its thread", handle);
    } else if (!strcmp(name, "send-queued")) {
        handle = pump_thread();
        other = thread(sends_first, (void *)(UINT_PTR)(WM_USER + 2));
        WaitForSingleObject(ready, 3000);
        {
            HANDLE after = thread(sends_after, NULL);
            Sleep(300);
            /* (One at a time is let go of: they print in any order.) */
            SetEvent(go);
            ended("its thread", handle);
            WaitForSingleObject(other, 3000);
            WaitForSingleObject(after, 3000);
        }
    } else if (!strcmp(name, "send-nested")) {
        handle = pump_thread();
        send("sent", WM_USER + 4);
        ended("its thread", handle);
    } else if (!strcmp(name, "send-terminated")) {
        handle = pump_thread();
        other = thread(sends_first, (void *)(UINT_PTR)(WM_USER + 3));
        WaitForSingleObject(ready, 3000);
        printf("  terminated %d\n", TerminateThread(handle, 21));
        ended("its thread", handle);
        WaitForSingleObject(other, 3000);
    } else if (!strcmp(name, "hook")) {
        DWORD id;
        handle = CreateThread(NULL, 0, pumps, NULL, 0, &id);
        WaitForSingleObject(ready, 3000);
        set = SetWindowsHookExA(WH_CALLWNDPROC, hook, NULL, id);
        send("sent", WM_USER + 6);
        ended("its thread", handle);
        SetLastError(1234);
        printf("  unhooked %d", UnhookWindowsHookEx(set));
        printf(", error %lu\n", GetLastError());
    } else if (!strcmp(name, "timer")) {
        ended("its thread", thread(timer_thread, NULL));
    } else if (!strcmp(name, "apc")) {
        ended("its thread", thread(alertable, NULL));
        printf("  called %ld\n", calls);
    } else if (!strcmp(name, "once")) {
        ended("its thread", thread(once_first, NULL));
        printf("  under way: %d\n", (int)((UINT_PTR)once.Ptr & 3));
        within("InitOnceExecuteOnce", once_second);
    } else if (!strcmp(name, "attach") || !strcmp(name, "free")) {
        int attach = !strcmp(name, "attach");
        SetEnvironmentVariableA(attach ? "leave2655_in" : "leave2655_out", "1");
        if (!attach) LoadLibraryA("leave2655two.dll");
        handle = thread(attach ? loads : frees, NULL);
        printf("  its thread: waited %lx\n", WaitForSingleObject(handle, 3000));
        SetEnvironmentVariableA("leave2655_out", NULL);
        within("GetModuleHandle", finds);
        within("a new thread", begins);
        within("LoadLibrary", loads_again);
    } else if (!strcmp(name, "filter")) {
        ended("its thread", thread(filter, NULL));
    } else if (!strcmp(name, "vectored")) {
        AddVectoredExceptionHandler(1, vectored);
        ended("its thread", thread(raises, NULL));
    } else if (!strcmp(name, "finally")) {
        way = "ExitThread";
        ended("its thread", thread(has_finally, NULL));
    } else if (!strcmp(name, "unwinding")) {
        ended("its thread", thread(unwinding, NULL));
    } else if (!strcmp(name, "mutex")) {
        mutex = CreateMutexA(NULL, FALSE, NULL);
        ended("its thread", thread(holds_inside, NULL));
        printf("  the mutex: %lx\n", WaitForSingleObject(mutex, 3000));
    } else if (!strcmp(name, "pool-work")) {
        item = CreateThreadpoolWork(work, NULL, NULL);
        SubmitThreadpoolWork(item);
        left_pool();
        within("WaitForThreadpoolWorkCallbacks", waits_work);
        SubmitThreadpoolWork(item);
        Sleep(500);
        printf("  ran %ld\n", ran);
    } else if (!strcmp(name, "pool-timer")) {
        LARGE_INTEGER due;
        due.QuadPart = 0;
        pool_item = CreateThreadpoolTimer(pool_timer, NULL, NULL);
        SetThreadpoolTimer(pool_item, (FILETIME *)&due, 0, 0);
        left_pool();
        within("WaitForThreadpoolTimerCallbacks", waits_timer);
    } else if (!strcmp(name, "queue-timer")) {
        CreateTimerQueueTimer(&queue_timer, NULL, fired, NULL, 0, 0, 0);
        left_pool();
        within("DeleteTimerQueueTimer", deletes_timer);
    } else if (!strcmp(name, "registered-wait")) {
        RegisterWaitForSingleObject(&wait_handle, CreateEventA(NULL, TRUE, TRUE, NULL), fired, NULL, INFINITE, WT_EXECUTEONLYONCE);
        left_pool();
        within("UnregisterWaitEx", unregisters);
    } else if (!strcmp(name, "media-timer")) {
        timeSetEvent(20, 1, media, 0, TIME_PERIODIC);
        left_pool();
        Sleep(300);
        printf("  called again: %d\n", ran > 1);
    } else if (!strcmp(name, "first")) {
        thread(returns_later, NULL);
        EnumSystemLocalesA(first_leaves, LCID_INSTALLED);
    } else if (!strcmp(name, "first-alone")) {
        EnumSystemLocalesA(first_leaves, LCID_INSTALLED);
    } else if (!strcmp(name, "first-then-worker")) {
        thread(leaves_later, NULL);
        EnumSystemLocalesA(first_leaves, LCID_INSTALLED);
    } else if (!strcmp(name, "first-window")) {
        MSG message;
        make_window();
        SetWindowLongPtrA(window, GWLP_WNDPROC, (LONG_PTR)first_proc);
        thread(sends_to_first, NULL);
        while (GetMessageA(&message, NULL, 0, 0)) DispatchMessageA(&message);
    } else if (!strcmp(name, "first-terminated")) {
        DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &first, 0, FALSE, DUPLICATE_SAME_ACCESS);
        thread(ends_first, NULL);
        EnumSystemLocalesA(stays, LCID_INSTALLED);
    } else if (!strcmp(name, "terminated-waiting") || !strcmp(name, "terminated-spinning")) {
        handle = thread(!strcmp(name, "terminated-waiting") ? stays_inside : spins_inside, NULL);
        WaitForSingleObject(ready, 3000);
        printf("  terminated %d\n", TerminateThread(handle, 21));
        ended("its thread", handle);
    } else {
        printf("  no such case\n");
    }
    printf("  still here\n");
    fflush(stdout);
    TerminateProcess(GetCurrentProcess(), 96);
    return 96;
}

static const char *cases[] = {
    "ways", "send", "send-timeout", "send-reply", "send-queued", "send-nested", "send-terminated", "hook", "timer", "apc", "once",
    "attach", "free", "filter", "vectored", "finally", "unwinding", "mutex", "pool-work", "pool-timer", "queue-timer",
    "registered-wait", "media-timer", "first", "first-alone", "first-then-worker", "first-window", "first-terminated",
    "terminated-waiting", "terminated-spinning" };

int main(int argc, char **argv)
{
    int i;
    setvbuf(stdout, NULL, _IONBF, 0);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    if (argc > 1) {
        ready = CreateEventA(NULL, FALSE, FALSE, NULL);
        go = CreateEventA(NULL, TRUE, FALSE, NULL);
        dll = LoadLibraryA("leave2655dll.dll");
        told = (Told)GetProcAddress(dll, "told");
        return run(argv[1]);
    }
    for (i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        char line[MAX_PATH + 40], self[MAX_PATH];
        STARTUPINFOA info;
        PROCESS_INFORMATION process;
        DWORD code = 0;
        GetModuleFileNameA(NULL, self, MAX_PATH);
        printf("%s\n", cases[i]);
        sprintf(line, "\"%s\" %s", self, cases[i]);
        memset(&info, 0, sizeof info);
        info.cb = sizeof info;
        CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &info, &process);
        /* (Threads of the loader's own go after half a minute.) */
        if (WaitForSingleObject(process.hProcess, 45000)) {
            printf("  does not end\n");
            TerminateProcess(process.hProcess, 77);
            WaitForSingleObject(process.hProcess, 5000);
        }
        GetExitCodeProcess(process.hProcess, &code);
        printf("  exit code %lx\n", code);
    }
    return 0;
}
