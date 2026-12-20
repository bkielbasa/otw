/* STRANDS.EXE (64-bit), STRANDS32.EXE (32-bit) and STRANDSA.EXE (ARM64),
 * with STRANDSD.DLL, STRANDSD32.DLL and STRANDSDA.DLL (this file built
 * with -DSTRANDS_DLL): threads that wait inside a callback for work only
 * another thread can do (#489), and threads that spin in their own code
 * (#1107).
 *
 * Where a process's threads take turns on one CPU, a thread that waits
 * inside a callback (a window procedure, an APC, a DllMain) cannot simply
 * be put aside by making its call again later: the callback's frames are
 * in the way. Each scenario has such a thread wait for something that
 * only a thread which must not be stuck behind it can do. On Windows
 * every one of them just works: each thread has a stack of its own.
 *
 * The argument names the scenario:
 *   wndproc    a window procedure, called for another thread's
 *              SendMessage, waits for an event the first thread sets
 *              after a Sleep;
 *   apc        the same from a user APC, from a waitable timer's
 *              completion routine, from a RegisterWaitForSingleObject
 *              callback and from a timer-queue timer's callback;
 *   dll        the same from a DLL's TLS callback and its DllMain, both
 *              while a thread loads it (DLL_PROCESS_ATTACH) and when a
 *              thread starts (DLL_THREAD_ATTACH);
 *   cross      the first thread waits inside an APC for two threads
 *              that, each inside an APC of its own, wait for each other
 *              in turn (a sets, b answers, a answers back);
 *   exception  a thread raises an exception while the first thread holds
 *              a critical section and waits for it: nothing in its way,
 *              so the handler runs at once (well under a second); and a
 *              vectored handler that needs the section the first thread
 *              still holds gets it when that one lets go;
 *   exit       ExitProcess while three threads wait for good inside
 *              APCs and one inside a window procedure;
 *   exit2      the same, ExitProcess called by another thread while the
 *              first one waits for good inside an APC;
 *   spin       a thread spins in its own code, no calls, and the first
 *              thread spins too until the other has got somewhere: both
 *              must get turns;
 *   busy       one thread counts to a thousand million in its own code
 *              (for timing the runner: what its time slices cost).
 * The process ends with 0, or the number of the first check that failed.
 * A wait that should be answered gives up after WAIT_MS, so that a runner
 * that cannot answer it fails a check instead of hanging.
 *
 * Built by scripts/build-strands-guest.sh with llvm-mingw's clang,
 * without a C library. */
#include <windows.h>

#define WAIT_MS 5000

#ifdef STRANDS_DLL

/* The events are the EXE's, by name: there only if it made them. */
static void wait_for(const char *name, const char *answer) {
    HANDLE event = OpenEventA(EVENT_ALL_ACCESS, FALSE, name);
    if (!event) return;
    DWORD result = WaitForSingleObject(event, WAIT_MS);
    CloseHandle(event);
    HANDLE ok = OpenEventA(EVENT_ALL_ACCESS, FALSE, answer);
    if (ok) {
        if (result == WAIT_OBJECT_0) SetEvent(ok);
        CloseHandle(ok);
    }
}

static void NTAPI tls_callback(PVOID module, DWORD reason, PVOID reserved) {
    (void)module, (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) wait_for("StrandsTls", "StrandsTlsOk");
}

/* The image's TLS directory, as the C runtime's tlssup.c makes it. */
ULONG _tls_index = 0;
__attribute__((section(".tls"), used)) char strands_tls_start = 0;
__attribute__((section(".tls$ZZZ"), used)) char strands_tls_end = 0;
__attribute__((section(".CRT$XLA"), used)) PIMAGE_TLS_CALLBACK strands_xl_a = 0;
__attribute__((section(".CRT$XLB"), used)) PIMAGE_TLS_CALLBACK strands_xl_b = tls_callback;
__attribute__((section(".CRT$XLZ"), used)) PIMAGE_TLS_CALLBACK strands_xl_z = 0;
__attribute__((used)) const IMAGE_TLS_DIRECTORY _tls_used = {
    (ULONG_PTR)&strands_tls_start, (ULONG_PTR)&strands_tls_end, (ULONG_PTR)&_tls_index,
    (ULONG_PTR)(&strands_xl_a + 1), 0, 0,
};

BOOL WINAPI DllMainCRTStartup(HINSTANCE module, DWORD reason, LPVOID reserved) {
    (void)module, (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) wait_for("StrandsMain", "StrandsMainOk");
    if (reason == DLL_THREAD_ATTACH) wait_for("StrandsAttach", "StrandsAttachOk");
    return TRUE;
}

#else

static void say(const char *text) {
    DWORD written;
    DWORD length = 0;
    while (text[length]) length++;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, length, &written, NULL);
}

static void check(int number, int holds) {
    if (holds) return;
    say("a check failed\n");
    ExitProcess(number);
}

static int has(const char *line, const char *word) {
    for (; *line; line++) {
        const char *a = line, *b = word;
        while (*b && *a == *b) a++, b++;
        if (!*b && (*a == 0 || *a == ' ')) return 1;
    }
    return 0;
}

static HANDLE event(void) {
    return CreateEventA(NULL, TRUE, FALSE, NULL);
}

static HANDLE thread(LPTHREAD_START_ROUTINE routine, LPVOID parameter) {
    return CreateThread(NULL, 0, routine, parameter, 0, NULL);
}

/* `handle` ends within WAIT_MS, with `code`. */
static int ended_with(HANDLE handle, DWORD code) {
    DWORD got = ~code;
    return WaitForSingleObject(handle, WAIT_MS) == WAIT_OBJECT_0 && GetExitCodeThread(handle, &got) && got == code;
}

static HANDLE ready, work, never;

/* --- wndproc --- */

static HWND window;
static WNDCLASSA window_class;

static LRESULT CALLBACK window_proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_USER + 1) return WaitForSingleObject(work, WAIT_MS) == WAIT_OBJECT_0 ? 0x1234 : 0x4321;
    if (message == WM_USER + 2) return WaitForSingleObject(never, INFINITE);
    return DefWindowProcA(hwnd, message, wparam, lparam);
}

static DWORD WINAPI window_owner(LPVOID parameter) {
    (void)parameter;
    MSG message;
    window_class.lpfnWndProc = window_proc;
    window_class.hInstance = GetModuleHandleA(NULL);
    window_class.lpszClassName = "StrandsWindow";
    RegisterClassA(&window_class);
    window = CreateWindowExA(0, "StrandsWindow", "", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, window_class.hInstance, NULL);
    SetEvent(ready);
    while (GetMessageA(&message, NULL, 0, 0) > 0) DispatchMessageA(&message);
    return 0;
}

static DWORD WINAPI sender(LPVOID parameter) {
    return (DWORD)SendMessageA(window, WM_USER + (UINT)(ULONG_PTR)parameter, 0, 0);
}

static void in_a_window_procedure(void) {
    DWORD owner_id;
    HANDLE owner = CreateThread(NULL, 0, window_owner, NULL, 0, &owner_id);
    check(1, WaitForSingleObject(ready, WAIT_MS) == WAIT_OBJECT_0 && window != NULL);
    HANDLE sending = thread(sender, (LPVOID)1);
    /* The owner is in its procedure by now, waiting; only this thread
     * sets what it waits for. */
    Sleep(100);
    SetEvent(work);
    check(2, ended_with(sending, 0x1234));
    PostThreadMessageA(owner_id, WM_QUIT, 0, 0);
    check(3, ended_with(owner, 0));
}

/* --- apc --- */

static volatile LONG answered;

static void CALLBACK waiting_apc(ULONG_PTR parameter) {
    if (WaitForSingleObject(work, WAIT_MS) == WAIT_OBJECT_0) InterlockedExchangeAdd(&answered, (LONG)parameter);
}

static void CALLBACK waiting_timer(LPVOID parameter, DWORD low, DWORD high) {
    (void)low, (void)high;
    waiting_apc((ULONG_PTR)parameter);
}

static void CALLBACK waiting_callback(PVOID parameter, BOOLEAN timed_out) {
    (void)timed_out;
    waiting_apc((ULONG_PTR)parameter);
    SetEvent(ready);
}

static DWORD WINAPI alertable(LPVOID parameter) {
    HANDLE timer = parameter;
    if (timer) {
        LARGE_INTEGER due;
        due.QuadPart = -100000; /* 10 ms */
        if (!SetWaitableTimer(timer, &due, 0, waiting_timer, (LPVOID)2, FALSE)) return 100;
    }
    SetEvent(ready);
    return SleepEx(WAIT_MS * 2, TRUE);
}

static void in_an_apc(void) {
    /* A user APC. */
    HANDLE sleeper = thread(alertable, NULL);
    check(1, WaitForSingleObject(ready, WAIT_MS) == WAIT_OBJECT_0);
    check(2, QueueUserAPC(waiting_apc, sleeper, 1));
    Sleep(100);
    SetEvent(work);
    check(3, ended_with(sleeper, WAIT_IO_COMPLETION));
    check(4, answered == 1);

    /* A waitable timer's completion routine. */
    ResetEvent(work);
    ResetEvent(ready);
    HANDLE timer = CreateWaitableTimerA(NULL, FALSE, NULL);
    check(5, timer != NULL);
    sleeper = thread(alertable, timer);
    check(6, WaitForSingleObject(ready, WAIT_MS) == WAIT_OBJECT_0);
    Sleep(100);
    SetEvent(work);
    check(7, ended_with(sleeper, WAIT_IO_COMPLETION));
    check(8, answered == 3);

    /* A registered wait's callback. */
    ResetEvent(work);
    ResetEvent(ready);
    HANDLE trigger = event(), registered;
    check(9, RegisterWaitForSingleObject(&registered, trigger, waiting_callback, (PVOID)4, INFINITE, WT_EXECUTEONLYONCE));
    SetEvent(trigger);
    Sleep(100);
    SetEvent(work);
    check(10, WaitForSingleObject(ready, WAIT_MS) == WAIT_OBJECT_0);
    check(11, answered == 7);

    /* A timer-queue timer's callback. */
    ResetEvent(work);
    ResetEvent(ready);
    HANDLE queued;
    check(12, CreateTimerQueueTimer(&queued, NULL, waiting_callback, (PVOID)8, 10, 0, WT_EXECUTEONLYONCE));
    Sleep(100);
    SetEvent(work);
    check(13, WaitForSingleObject(ready, WAIT_MS) == WAIT_OBJECT_0);
    check(14, answered == 15);
}

/* --- dll --- */

static DWORD WINAPI loader(LPVOID parameter) {
    (void)parameter;
    return LoadLibraryA(STRANDS_DLL_NAME) != NULL;
}

static DWORD WINAPI nothing(LPVOID parameter) {
    (void)parameter;
    return 9;
}

static int is_set(HANDLE handle) {
    return WaitForSingleObject(handle, 0) == WAIT_OBJECT_0;
}

static void in_a_dll(void) {
    HANDLE tls = CreateEventA(NULL, TRUE, FALSE, "StrandsTls"), tls_ok = CreateEventA(NULL, TRUE, FALSE, "StrandsTlsOk");
    HANDLE dll_main = CreateEventA(NULL, TRUE, FALSE, "StrandsMain"), main_ok = CreateEventA(NULL, TRUE, FALSE, "StrandsMainOk");
    HANDLE loading = thread(loader, NULL);
    /* The loading thread is in the TLS callback, then in DllMain. */
    Sleep(100);
    check(1, !is_set(tls_ok));
    SetEvent(tls);
    Sleep(100);
    check(2, is_set(tls_ok) && !is_set(main_ok));
    SetEvent(dll_main);
    check(3, ended_with(loading, 1));
    check(4, is_set(main_ok));

    /* A new thread's DLL_THREAD_ATTACH. */
    HANDLE attach = CreateEventA(NULL, TRUE, FALSE, "StrandsAttach"), attach_ok = CreateEventA(NULL, TRUE, FALSE, "StrandsAttachOk");
    HANDLE starting = thread(nothing, NULL);
    Sleep(100);
    check(5, !is_set(attach_ok));
    SetEvent(attach);
    check(6, ended_with(starting, 9));
    check(7, is_set(attach_ok));
}

/* --- cross --- */

static HANDLE a_set, b_answered, a_answered, both_done, a_ready, b_ready;
static volatile LONG crossed;

static void CALLBACK apc_a(ULONG_PTR parameter) {
    (void)parameter;
    SetEvent(a_set);
    if (WaitForSingleObject(b_answered, WAIT_MS) == WAIT_OBJECT_0) InterlockedExchangeAdd(&crossed, 1);
    SetEvent(a_answered);
}

static void CALLBACK apc_b(ULONG_PTR parameter) {
    (void)parameter;
    if (WaitForSingleObject(a_set, WAIT_MS) == WAIT_OBJECT_0) InterlockedExchangeAdd(&crossed, 2);
    SetEvent(b_answered);
    if (WaitForSingleObject(a_answered, WAIT_MS) == WAIT_OBJECT_0) InterlockedExchangeAdd(&crossed, 4);
    SetEvent(both_done);
}

static void CALLBACK apc_first(ULONG_PTR parameter) {
    (void)parameter;
    if (WaitForSingleObject(both_done, WAIT_MS) == WAIT_OBJECT_0) InterlockedExchangeAdd(&crossed, 8);
}

static DWORD WINAPI alertable_for(LPVOID parameter) {
    SetEvent(parameter);
    return SleepEx(WAIT_MS * 2, TRUE);
}

static void across_threads(void) {
    a_set = event(), b_answered = event(), a_answered = event(), both_done = event(), a_ready = event(), b_ready = event();
    HANDLE a = thread(alertable_for, a_ready), b = thread(alertable_for, b_ready);
    check(1, WaitForSingleObject(a_ready, WAIT_MS) == WAIT_OBJECT_0 && WaitForSingleObject(b_ready, WAIT_MS) == WAIT_OBJECT_0);
    check(2, QueueUserAPC(apc_a, a, 0) && QueueUserAPC(apc_b, b, 0) && QueueUserAPC(apc_first, GetCurrentThread(), 0));
    check(3, SleepEx(WAIT_MS * 2, TRUE) == WAIT_IO_COMPLETION);
    check(4, crossed == 15);
    check(5, ended_with(a, WAIT_IO_COMPLETION) && ended_with(b, WAIT_IO_COMPLETION));
}

/* --- exception --- */

#define RAISED 0xE0000489u

static CRITICAL_SECTION section;
static volatile LONG handled, wants_section;

static LONG CALLBACK vectored(EXCEPTION_POINTERS *pointers) {
    if (pointers->ExceptionRecord->ExceptionCode != RAISED) return EXCEPTION_CONTINUE_SEARCH;
    if (wants_section) {
        EnterCriticalSection(&section);
        LeaveCriticalSection(&section);
    }
    InterlockedIncrement(&handled);
    return EXCEPTION_CONTINUE_EXECUTION;
}

static DWORD WINAPI raiser(LPVOID parameter) {
    (void)parameter;
    RaiseException(RAISED, 0, 0, NULL);
    SetEvent(work);
    return 7;
}

static void over_a_section(void) {
    InitializeCriticalSection(&section);
    check(1, AddVectoredExceptionHandler(1, vectored) != NULL);

    /* This thread holds a section and waits for the thread that raises:
     * nothing the handler needs is held, so it runs at once. */
    EnterCriticalSection(&section);
    DWORD began = GetTickCount();
    HANDLE raising = thread(raiser, NULL);
    check(2, WaitForSingleObject(work, WAIT_MS) == WAIT_OBJECT_0);
    DWORD took = GetTickCount() - began;
    LeaveCriticalSection(&section);
    check(3, ended_with(raising, 7) && handled == 1);
    check(4, took < 700);

    /* The handler needs the section this thread holds until after a
     * Sleep: it waits for it, inside the exception's dispatch. */
    ResetEvent(work);
    wants_section = 1;
    EnterCriticalSection(&section);
    raising = thread(raiser, NULL);
    Sleep(100);
    check(5, handled == 1);
    LeaveCriticalSection(&section);
    check(6, WaitForSingleObject(work, WAIT_MS) == WAIT_OBJECT_0);
    check(7, ended_with(raising, 7) && handled == 2);
}

/* --- exit --- */

static void CALLBACK for_good(ULONG_PTR parameter) {
    (void)parameter;
    WaitForSingleObject(never, INFINITE);
}

static DWORD WINAPI exits(LPVOID parameter) {
    (void)parameter;
    Sleep(50);
    say("exit2 ok\n");
    ExitProcess(0);
}

static void exit_with_threads_waiting(int from_another) {
    for (int i = 0; i < 3; i++) {
        ResetEvent(ready);
        HANDLE sleeper = thread(alertable, NULL);
        check(1, WaitForSingleObject(ready, WAIT_MS) == WAIT_OBJECT_0);
        check(2, QueueUserAPC(for_good, sleeper, 0));
    }
    ResetEvent(ready);
    thread(window_owner, NULL);
    check(3, WaitForSingleObject(ready, WAIT_MS) == WAIT_OBJECT_0 && window != NULL);
    thread(sender, (LPVOID)2);
    /* Each gets into its callback and waits there. */
    Sleep(50);
    if (from_another) {
        thread(exits, NULL);
        QueueUserAPC(for_good, GetCurrentThread(), 0);
        SleepEx(INFINITE, TRUE);
        check(4, 0);
    }
}

/* --- spin --- */

static volatile LONG spins, stop;

__attribute__((noinline)) static DWORD WINAPI spinner(LPVOID parameter) {
    (void)parameter;
    while (!stop) spins++;
    return 5;
}

static void spinning(void) {
    HANDLE spinning = thread(spinner, NULL);
    /* No call from here on until the other thread has got somewhere:
     * this thread is taken off the CPU in the middle of its own code,
     * and so is the other, which lets this one see it. */
    while (spins < 2000000) {
    }
    LONG seen = spins;
    while (spins < seen + 2000000) {
    }
    stop = 1;
    check(1, ended_with(spinning, 5));
}

__attribute__((noinline)) static void busy(void) {
    static volatile unsigned counted;
    for (unsigned i = 0; i < 1000000000u; i++) counted += i;
}

void start(void) {
    const char *line = GetCommandLineA();
    ready = event(), work = event(), never = event();
    if (has(line, "wndproc")) {
        in_a_window_procedure();
        say("wndproc ok\n");
    } else if (has(line, "apc")) {
        in_an_apc();
        say("apc ok\n");
    } else if (has(line, "dll")) {
        in_a_dll();
        say("dll ok\n");
    } else if (has(line, "cross")) {
        across_threads();
        say("cross ok\n");
    } else if (has(line, "exception")) {
        over_a_section();
        say("exception ok\n");
    } else if (has(line, "exit")) {
        exit_with_threads_waiting(0);
        say("exit ok\n");
    } else if (has(line, "exit2")) {
        exit_with_threads_waiting(1);
    } else if (has(line, "spin")) {
        spinning();
        say("spin ok\n");
    } else if (has(line, "busy")) {
        busy();
        say("busy ok\n");
    } else {
        say("which scenario?\n");
        ExitProcess(99);
    }
    ExitProcess(0);
}

#endif
