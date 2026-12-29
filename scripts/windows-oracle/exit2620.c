/* What the DLLs of a process are told as it ends and as its threads begin
 * and end, by each way to end them, and what a DLL can still do there
 * (#2620). Each case runs in a process of its own, a copy of this one.
 *
 *  one.dll    imported by this program; has a TLS callback
 *  two.dll    loaded first; has a TLS callback
 *  three.dll  loaded second; none
 *  late.dll   loaded by some cases; none
 *  bare.exe   no run-time (exit2620bare.c), returns from its entry point
 *
 * cl /nologo /W3 /MT exit2620.c one.lib */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include "exit2620.h"
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "winmm.lib")

__declspec(dllimport) void give(struct Share *given);
typedef void (*Give)(struct Share *);
typedef void (*Exit)(int);
typedef void (*Abort)(void);
typedef int (*AtExit)(void (*)(void));
typedef LONG (NTAPI *Nt)(HANDLE, LONG);
typedef void (NTAPI *RtlExit)(LONG);

static struct Share share;
static HANDLE ready;

static void env(const char *name, const char *value) { SetEnvironmentVariableA(name, value); }

static void *from(const char *dll, const char *name) { return (void *)GetProcAddress(LoadLibraryA(dll), name); }

static HMODULE load(const char *file)
{
    HMODULE module;
    SetLastError(1234);
    module = LoadLibraryA(file);
    printf("  loaded %s: %d, error %lu\n", file, module != NULL, module ? 0 : GetLastError());
    return module;
}

static DWORD WINAPI nothing(void *unused) { return 3; }
static DWORD WINAPI leaves(void *unused) { ExitThread(4); }
static BOOL CALLBACK leaves_there(char *locale) { ExitThread(4); }
static DWORD WINAPI leaves_inside(void *unused) { EnumSystemLocalesA(leaves_there, LCID_INSTALLED); return 9; }
static DWORD WINAPI ends(void *unused) { ExitProcess(6); }
static DWORD WINAPI waits(void *unused) { SetEvent(ready); Sleep(INFINITE); return 0; }
static DWORD WINAPI later(void *unused) { Sleep(500); printf("  the other thread returns\n"); return 11; }
static DWORD WINAPI faults(void *unused) { *(volatile int *)16 = 1; return 0; }
static DWORD WINAPI loads(void *unused) { SetEvent(ready); LoadLibraryA("late.dll"); printf("  late.dll loaded\n"); Sleep(INFINITE); return 0; }

/* Holds what the DLLs try to get, and counts for good. */
static DWORD WINAPI holds(void *unused)
{
    EnterCriticalSection(&share.section);
    AcquireSRWLockExclusive(&share.lock);
    WaitForSingleObject(share.mutex, INFINITE);
    HeapLock(share.heap);
    SetEvent(ready);
    for (;;) share.counter++;
}

/* The second round's: callbacks that never return. */
static LONG busy;
static void stays(void) { InterlockedIncrement(&busy); Sleep(INFINITE); }
static void NTAPI item(PTP_CALLBACK_INSTANCE instance, void *context, PTP_WORK work) { stays(); }
static void NTAPI pool_timer(PTP_CALLBACK_INSTANCE instance, void *context, PTP_TIMER timer) { stays(); }
static void NTAPI fired(void *context, BOOLEAN timed) { stays(); }
static void CALLBACK media(UINT id, UINT message, DWORD_PTR user, DWORD_PTR one, DWORD_PTR two) { stays(); }
static BOOL CALLBACK locale(char *name) { ExitProcess(12); }

static LRESULT CALLBACK window(HWND hwnd, UINT message, WPARAM w, LPARAM l)
{
    if (message == WM_USER) ExitProcess(13);
    if (message == WM_APP) return 77;
    if (message == WM_DESTROY || message == WM_NCDESTROY || message == WM_CLOSE) printf("  window message %x\n", message);
    return DefWindowProcA(hwnd, message, w, l);
}

static void make_window(void)
{
    WNDCLASSA class;
    memset(&class, 0, sizeof class);
    class.lpfnWndProc = window;
    class.lpszClassName = "Exit2620";
    RegisterClassA(&class);
    share.window = CreateWindowA("Exit2620", "", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
}

static DWORD WINAPI holds_more(void *unused)
{
    MSG message;
    BOOL pending;
    HWND own = share.window;
    make_window();
    share.others_window = share.window;
    share.window = own;
    InitOnceBeginInitialize(&share.once, 0, &pending, NULL);
    SetEvent(ready);
    while (GetMessageA(&message, NULL, 0, 0)) DispatchMessageA(&message);
    return 0;
}

static void keep_busy(void)
{
    LARGE_INTEGER due;
    HANDLE signaled = CreateEventA(NULL, TRUE, TRUE, NULL);
    int i;
    due.QuadPart = 0;
    share.item = CreateThreadpoolWork(item, NULL, NULL);
    SubmitThreadpoolWork(share.item);
    share.pool_timer = CreateThreadpoolTimer(pool_timer, NULL, NULL);
    SetThreadpoolTimer(share.pool_timer, (FILETIME *)&due, 0, 0);
    RegisterWaitForSingleObject(&share.wait, signaled, fired, NULL, INFINITE, WT_EXECUTEONLYONCE | WT_EXECUTELONGFUNCTION);
    share.queue = CreateTimerQueue();
    CreateTimerQueueTimer(&share.busy_timer, share.queue, fired, NULL, 0, 0, WT_EXECUTELONGFUNCTION);
    share.media_timer = timeSetEvent(1, 1, media, 0, TIME_PERIODIC);
    for (i = 0; i < 500 && busy < 5; i++) Sleep(10);
    printf("  busy %ld\n", busy);
}

static DWORD WINAPI sets_fls(void *index) { FlsSetValue((DWORD)(ULONG_PTR)index, (void *)2); return 3; }

/* A run-time DLL's table of a DLL's own exit functions. */
static int first_called(void) { return 1; }
static int second_called(void) { return 2; }
static void onexit_table(void)
{
    typedef int (*Function)(void);
    Function (*add)(Function, Function **, Function **) = from("msvcrt.dll", "__dllonexit");
    void *(*allocate)(size_t) = from("msvcrt.dll", "malloc");
    size_t (*size)(void *) = from("msvcrt.dll", "_msize");
    Function *begin = allocate(2 * sizeof *begin), *end = begin, *null_begin = NULL, *null_end = NULL;
    int i;
    for (i = 0; i < 5; i++) {
        Function function = i & 1 ? second_called : first_called;
        Function given = add(function, &begin, &end);
        printf("  added %d, %d in it, last is it %d, room for them %d\n", given == function, (int)(end - begin), end > begin && end[-1] == function,
               size(begin) >= (size_t)((char *)end - (char *)begin));
    }
    printf("  the first is there %d\n", begin[0] == first_called && begin[1] == second_called);
}

static void at_exit(void) { printf("  atexit\n"); }
static LONG WINAPI handled(EXCEPTION_POINTERS *info) { printf("  filter\n"); return EXCEPTION_EXECUTE_HANDLER; }
static void NTAPI fls(void *value) { printf("  fls callback, %d\n", (int)(ULONG_PTR)value); }
static void CALLBACK tick(void *context, BOOLEAN fired) { }

static HANDLE thread(const char *what, LPTHREAD_START_ROUTINE start)
{
    HANDLE handle;
    printf("  thread %s\n", what);
    handle = CreateThread(NULL, 0, start, NULL, 0, NULL);
    return handle;
}

static void whole(const char *what, LPTHREAD_START_ROUTINE start)
{
    HANDLE handle = thread(what, start);
    DWORD code = 99, result = WaitForSingleObject(handle, 5000);
    GetExitCodeThread(handle, &code);
    printf("  thread %s ended: %lx, %lx\n", what, result, code);
}

/* The process ends in one way: `how`. */
static int leave(const char *how)
{
    if (!strcmp(how, "exitprocess")) ExitProcess(5);
    else if (!strcmp(how, "worker")) WaitForSingleObject(thread("ends", ends), INFINITE);
    else if (!strcmp(how, "native")) ((RtlExit)from("ntdll.dll", "RtlExitUserProcess"))(7);
    else if (!strcmp(how, "return")) return 8;
    else if (!strcmp(how, "exitthread")) ExitThread(10);
    else if (!strcmp(how, "exitthread-later")) { thread("goes on", later); ExitThread(10); }
    else if (!strcmp(how, "callback")) EnumSystemLocalesA(locale, LCID_INSTALLED);
    else if (!strcmp(how, "window")) { make_window(); SendMessageA(share.window, WM_USER, 0, 0); }
    else if (!strcmp(how, "terminate")) TerminateProcess(GetCurrentProcess(), 17);
    else if (!strcmp(how, "native-terminate")) ((Nt)from("ntdll.dll", "NtTerminateProcess"))(GetCurrentProcess(), 18);
    else if (!strcmp(how, "raise")) RaiseException(0xE1234567, 0, 0, NULL);
    else if (!strcmp(how, "fault")) *(volatile int *)16 = 1;
    else if (!strcmp(how, "fault-worker")) WaitForSingleObject(thread("faults", faults), INFINITE);
    else if (!strcmp(how, "filter")) { SetUnhandledExceptionFilter(handled); *(volatile int *)16 = 1; }
    else if (!strcmp(how, "failfast")) RaiseFailFastException(NULL, NULL, 0);
    else {
        /* DLL!function of a C run-time, an atexit handler of it registered. */
        static const char *const ways[][3] = {
            { "ucrt-exit", "ucrtbase.dll", "exit" }, { "ucrt-_exit", "ucrtbase.dll", "_exit" },
            { "ucrt-quick_exit", "ucrtbase.dll", "quick_exit" }, { "ucrt-abort", "ucrtbase.dll", "abort" },
            { "ucrt-terminate", "ucrtbase.dll", "terminate" }, { "msvcrt-exit", "msvcrt.dll", "exit" },
            { "msvcrt-_exit", "msvcrt.dll", "_exit" }, { "msvcrt-abort", "msvcrt.dll", "abort" } };
        int i;
        for (i = 0; i < sizeof ways / sizeof ways[0]; i++) if (!strcmp(how, ways[i][0])) {
            AtExit atexit_ = (AtExit)from(ways[i][1], ways[i][1][0] == 'u' ? "_crt_atexit" : "_onexit");
            void *leave_ = from(ways[i][1], ways[i][2]);
            printf("  registered %d, found %d\n", atexit_ != NULL && (atexit_(at_exit), 1), leave_ != NULL);
            if (!strcmp(ways[i][2], "abort") || !strcmp(ways[i][2], "terminate")) ((Abort)leave_)();
            else ((Exit)leave_)(19);
        }
        printf("  no such way\n");
    }
    printf("  still here\n");
    return 98;
}

/* A case: `WAY`, or `detach-WHAT`: ExitProcess with a thread there that
 * holds everything, three.dll doing WHAT in its detach, or one of below. */
static int run(const char *name)
{
    HMODULE two, three;
    if (!strcmp(name, "attach-exits")) {
        env("late_attach", "exitprocess");
        load("two.dll");
        load("late.dll");
        return 97;
    }
    two = load("two.dll");
    three = load("three.dll");
    ((Give)GetProcAddress(three, "give"))(&share);
    if (!strncmp(name, "detach-", 7)) {
        share.mutex = CreateMutexA(NULL, FALSE, NULL);
        share.never = CreateEventA(NULL, TRUE, FALSE, NULL);
        share.heap = HeapCreate(0, 0, 0);
        InitializeCriticalSection(&share.section);
        CreateTimerQueueTimer(&share.timer, NULL, tick, NULL, 60000, 0, 0);
        make_window();
        share.thread = thread("holds", holds);
        WaitForSingleObject(ready, 5000);
        env("three_exit", name + 7);
        ExitProcess(5);
    }
    if (!strncmp(name, "busy-", 5)) {
        InitOnceInitialize(&share.once);
        keep_busy();
        share.thread = thread("holds more", holds_more);
        WaitForSingleObject(ready, 5000);
        /* (The pool's threads are told of at no set time: only what the
         * DLLs hear at the end counts.) */
        printf("  exits\n");
        env("three_exit", name + 5);
        ExitProcess(5);
    }
    if (!strcmp(name, "threads-fls")) {
        DWORD index = FlsAlloc(fls);
        HANDLE handle = CreateThread(NULL, 0, sets_fls, (void *)(ULONG_PTR)index, 0, NULL);
        WaitForSingleObject(handle, 5000);
        ExitProcess(5);
    }
    if (!strcmp(name, "onexit-table")) {
        onexit_table();
        ExitProcess(5);
    }
    if (!strcmp(name, "free-exits")) {
        env("three_free", "exitprocess");
        FreeLibrary(three);
    } else if (!strcmp(name, "free-raises")) {
        env("three_free", "raise");
        printf("  freed %d\n", FreeLibrary(three));
    } else if (!strcmp(name, "threads")) {
        DWORD index = FlsAlloc(fls);
        FlsSetValue(index, (void *)1);
        whole("returns", nothing);
        whole("leaves", leaves);
        whole("leaves inside", leaves_inside);
        ExitProcess(5);
    } else if (!strcmp(name, "threads-quiet")) {
        env("late_attach", "quiet");
        load("late.dll");
        SetLastError(1234);
        printf("  two quiet %d, error %lu\n", DisableThreadLibraryCalls(two), GetLastError());
        whole("returns", nothing);
        ExitProcess(5);
    } else if (!strcmp(name, "threads-terminated")) {
        HANDLE handle = thread("waits", waits);
        WaitForSingleObject(ready, 5000);
        printf("  terminated %d\n", TerminateThread(handle, 21));
        WaitForSingleObject(handle, 5000);
        ExitProcess(5);
    } else if (!strcmp(name, "in-exits")) {
        env("three_in", "exitprocess");
        whole("returns", nothing);
    } else if (!strcmp(name, "in-leaves")) {
        env("three_in", "exitthread");
        whole("returns", nothing);
    } else if (!strcmp(name, "in-raises")) {
        env("three_in", "raise");
        whole("returns", nothing);
    } else if (!strcmp(name, "out-exits")) {
        env("three_out", "exitprocess");
        whole("returns", nothing);
    } else if (!strcmp(name, "out-leaves")) {
        env("three_out", "exitthread");
        whole("returns", nothing);
    } else if (!strcmp(name, "out-raises")) {
        env("three_out", "raise");
        whole("returns", nothing);
    } else if (!strcmp(name, "out-state")) {
        env("three_out", "state");
        whole("returns", nothing);
    } else if (!strcmp(name, "loading") || !strcmp(name, "loading-stuck")) {
        env("late_attach", !strcmp(name, "loading") ? "slow" : "stuck");
        thread("loads", loads);
        WaitForSingleObject(ready, 5000);
        Sleep(200);
        printf("  exits\n");
        ExitProcess(5);
    } else if (!strcmp(name, "stream") || !strcmp(name, "stream-exit")) {
        void *file;
        DeleteFileA("stream.txt");
        file = ((void *(*)(const char *, const char *))from("ucrtbase.dll", "fopen"))("stream.txt", "w");
        ((int (*)(const char *, void *))from("ucrtbase.dll", "fputs"))("text", file);
        env("three_exit", "file");
        if (!strcmp(name, "stream")) ExitProcess(5);
        ((Exit)from("ucrtbase.dll", "exit"))(5);
    } else {
        return leave(name);
    }
    printf("  still here\n");
    return 96;
}

static const char *cases[] = {
    "exitprocess", "worker", "native", "return", "exitthread", "exitthread-later", "callback", "window", "terminate", "native-terminate",
    "raise", "fault", "fault-worker", "filter", "failfast", "ucrt-exit", "ucrt-_exit", "ucrt-quick_exit", "ucrt-abort", "ucrt-terminate",
    "msvcrt-exit", "msvcrt-_exit", "msvcrt-abort", "attach-exits", "free-exits", "free-raises",
    "detach-exitprocess", "detach-terminate", "detach-exitthread", "detach-raise", "detach-fault", "detach-thread", "detach-runs", "detach-try",
    "detach-section", "detach-srw", "detach-srw-shared", "detach-mutex", "detach-event", "detach-event-timed", "detach-condition",
    "detach-address", "detach-create", "detach-load", "detach-heap", "detach-pool", "detach-timer", "detach-window", "detach-state",
    "threads", "threads-quiet", "threads-terminated", "in-exits", "in-leaves", "in-raises", "out-exits", "out-leaves", "out-raises",
    "out-state", "loading", "loading-stuck", "stream", "stream-exit",
    "busy-item-wait", "busy-item-submit", "busy-item-close", "busy-pool-timer", "busy-wait", "busy-busy-timer", "busy-queue",
    "busy-media-timer", "busy-others-window", "busy-once", "busy-child", "threads-fls", "onexit-table" };

static void start(const char *line_, DWORD limit)
{
    char line[MAX_PATH + 60];
    STARTUPINFOA info;
    PROCESS_INFORMATION process;
    DWORD code = 0;
    strcpy(line, line_);
    memset(&info, 0, sizeof info);
    info.cb = sizeof info;
    if (!CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &info, &process)) {
        printf("  not started, %lu\n", GetLastError());
        return;
    }
    if (WaitForSingleObject(process.hProcess, limit)) {
        printf("  does not end\n");
        TerminateProcess(process.hProcess, 77);
        WaitForSingleObject(process.hProcess, 5000);
    }
    GetExitCodeProcess(process.hProcess, &code);
    printf("  exit code %lx\n", code);
    CloseHandle(process.hProcess);
    CloseHandle(process.hThread);
}

int main(int argc, char **argv)
{
    char id[16];
    int i;
    setvbuf(stdout, NULL, _IONBF, 0);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    if (argc > 1) {
        sprintf(id, "%lu", GetCurrentThreadId());
        env("first", id);
        ready = CreateEventA(NULL, FALSE, FALSE, NULL);
        give(&share);
        return run(argv[1]);
    }
    for (i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        char line[MAX_PATH + 40], self[MAX_PATH];
        GetModuleFileNameA(NULL, self, MAX_PATH);
        printf("%s\n", cases[i]);
        sprintf(line, "\"%s\" %s", self, cases[i]);
        /* (The first thread's ExitThread leaves the loader's own threads,
         * which go after half a minute.) */
        start(line, strncmp(cases[i], "exitthread", 10) ? 8000 : 60000);
    }
    printf("bare\n");
    start("bare.exe", 60000);
    printf("bare-exits\n");
    start("bare.exe exits", 60000);
    return 0;
}
