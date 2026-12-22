/* What the thread pool does with a handle a wait refuses, measured for
 * #1382 (a second round after wait1373.c, which showed that
 * RegisterWaitForSingleObject on such a handle ends the process with
 * 0xC000070A, STATUS_THREADPOOL_HANDLE_EXCEPTION).
 *
 * Each case runs in a child process of its own (`wait1382 SCEN KIND`); the
 * parent prints the child's lines, then `SCEN KIND exit: 0xCODE`. In the
 * child a vectored handler (installed first, it passes the exception on)
 * prints
 *
 *   SCEN KIND veh: thread caller|other code 0xC flags F n N p0 P p1 P ... ret yes|no
 *
 * (`thread`: the thread that called the API or another one; a parameter
 * equal to the handle prints as `h`, one equal to the wait's handle or
 * TP_WAIT as `w` (round 2); `ret`: whether the API had returned
 * to the caller by then), an unhandled-exception filter (it passes it on
 * too) prints `uef: thread ...`, a __try/__except around the call prints
 * `caught 0xCODE`. After the call: `ret R err E wait yes|no` (whether the
 * wait's handle was given), then the caller sleeps 1.5 s and prints
 * `slept called N timeout T` (how often the callback ran, its last
 * TimerOrWaitFired), then the unregister and its result.
 *
 * SCEN:
 *   once0     RegisterWaitForSingleObject, 0 ms, WT_EXECUTEONLYONCE;
 *             UnregisterWaitEx(INVALID_HANDLE_VALUE) after
 *   def0      0 ms, WT_EXECUTEDEFAULT (the callback could run again)
 *   inf       INFINITE, WT_EXECUTEDEFAULT; UnregisterWait after
 *   vehcont   as once0, the vectored handler answers
 *             EXCEPTION_CONTINUE_EXECUTION to the first exception
 *   plain     as once0 without the __try (`wait1382 round2`, as the four
 *             below)
 *   uefexec   plain, the unhandled-exception filter answers
 *             EXCEPTION_EXECUTE_HANDLER
 *   uefcont   plain, the filter answers EXCEPTION_CONTINUE_EXECUTION
 *   tpplain   tp without the __try
 *   tp        CreateThreadpoolWait, SetThreadpoolWait(handle, no timeout)
 *   tp0       SetThreadpoolWait with a timeout of 0
 *   closepend a valid handle registered (INFINITE), closed 300 ms later
 *   closepend1000  the same with a timeout of 1000 ms
 *   tpclose   SetThreadpoolWait (no timeout), the handle closed 300 ms later
 *
 * cl /nologo /W3 /MT wait1382.c user32.lib gdi32.lib advapi32.lib */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0600
#include <windows.h>
#include <stdio.h>
#include <string.h>

static const char *scen, *kind;
static DWORD main_tid;
static HANDLE handle;
static volatile LONG returned;
static volatile LONG calls;
static volatile LONG last_timeout = -1;
static volatile LONG veh_seen;
static int veh_continue, uef_exec, uef_continue, no_try;

static const char *who(void) {
    return GetCurrentThreadId() == main_tid ? "caller" : "other";
}

/* the wait's handle (RegisterWaitForSingleObject's) or TP_WAIT, once known */
static volatile ULONG_PTR wait_object;

static void param(ULONG_PTR p) {
    if (p == (ULONG_PTR)handle && handle) printf(" h");
    else if (p == wait_object && p) printf(" w");
    else printf(" 0x%llX", (unsigned long long)p);
}

static void record(const char *what, EXCEPTION_POINTERS *e) {
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    DWORD i;
    printf("%s %s %s: thread %s code 0x%08lX flags %lu n %lu", scen, kind, what, who(),
           r->ExceptionCode, r->ExceptionFlags, r->NumberParameters);
    for (i = 0; i < r->NumberParameters && i < 6; i++) {
        printf(" p%lu", i);
        param(r->ExceptionInformation[i]);
    }
    printf(" ret %s\n", returned ? "yes" : "no");
}

static LONG CALLBACK veh(EXCEPTION_POINTERS *e) {
    /* the CRT's own first-chance exceptions do not come here */
    record("veh", e);
    if (veh_continue && InterlockedIncrement(&veh_seen) == 1) return EXCEPTION_CONTINUE_EXECUTION;
    return EXCEPTION_CONTINUE_SEARCH;
}

static LONG WINAPI uef(EXCEPTION_POINTERS *e) {
    record("uef", e);
    if (uef_continue) return EXCEPTION_CONTINUE_EXECUTION;
    return uef_exec ? EXCEPTION_EXECUTE_HANDLER : EXCEPTION_CONTINUE_SEARCH;
}

static void CALLBACK wait_cb(PVOID p, BOOLEAN fired) {
    (void)p;
    last_timeout = fired;
    if (InterlockedIncrement(&calls) <= 2)
        printf("%s %s callback: thread %s timeout %d\n", scen, kind, who(), fired);
}

static void CALLBACK tp_cb(PTP_CALLBACK_INSTANCE i, PVOID p, PTP_WAIT w, TP_WAIT_RESULT r) {
    (void)i; (void)p; (void)w;
    last_timeout = r == WAIT_TIMEOUT;
    InterlockedIncrement(&calls);
}

static DWORD WINAPI worker(LPVOID p) {
    (void)p;
    return 0;
}

static DWORD WINAPI hold(LPVOID p) {
    WaitForSingleObject((HANDLE)p, INFINITE);
    Sleep(INFINITE);
    return 0;
}

/* The handle of a kind (as wait1373.c makes it). */
static HANDLE make(const char *k) {
    HANDLE h, h2;
    HKEY key;
    DWORD tid;

    if (!strcmp(k, "event-set")) return CreateEventA(NULL, TRUE, TRUE, NULL);
    if (!strcmp(k, "event-unset")) return CreateEventA(NULL, TRUE, FALSE, NULL);
    if (!strcmp(k, "semaphore0")) return CreateSemaphoreA(NULL, 0, 1, NULL);
    if (!strcmp(k, "closed")) {
        HANDLE more[40];
        int i;
        h = CreateEventA(NULL, TRUE, TRUE, NULL);
        for (i = 0; i < 40; i++) more[i] = CreateEventA(NULL, TRUE, TRUE, NULL);
        CloseHandle(h);
        for (i = 0; i < 40; i++) CloseHandle(more[i]);
        return h;
    }
    if (!strcmp(k, "v1234")) return (HANDLE)(ULONG_PTR)0x1234;
    if (!strcmp(k, "vdeadbeec")) return (HANDLE)(ULONG_PTR)0xDEADBEEC;
    if (!strcmp(k, "event-nosync") || !strcmp(k, "event-synconly")) {
        h = CreateEventA(NULL, TRUE, TRUE, NULL);
        h2 = NULL;
        DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &h2,
                        k[6] == 'n' ? EVENT_MODIFY_STATE : SYNCHRONIZE, FALSE, 0);
        return h2;
    }
    if (!strcmp(k, "mutex")) return CreateMutexA(NULL, FALSE, NULL);
    if (!strcmp(k, "mutex-owned")) return CreateMutexA(NULL, TRUE, NULL);
    if (!strcmp(k, "mutex-other")) {
        /* owned by another thread, which keeps it */
        h = CreateMutexA(NULL, FALSE, NULL);
        h2 = CreateEventA(NULL, TRUE, FALSE, NULL);
        CreateThread(NULL, 0, hold, h, 0, &tid);
        Sleep(200);
        return h;
    }
    if (!strcmp(k, "mutex-synconly")) {
        h = CreateMutexA(NULL, FALSE, NULL);
        h2 = NULL;
        DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &h2, SYNCHRONIZE, FALSE, 0);
        return h2;
    }
    if (!strcmp(k, "process")) {
        h = NULL;
        DuplicateHandle(GetCurrentProcess(), GetCurrentProcess(), GetCurrentProcess(), &h, 0, FALSE,
                        DUPLICATE_SAME_ACCESS);
        return h;
    }
    if (!strcmp(k, "thread-ended")) {
        h = CreateThread(NULL, 0, worker, NULL, 0, &tid);
        if (h) WaitForSingleObject(h, INFINITE);
        return h;
    }
    if (!strcmp(k, "filemapping"))
        return CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 4096, NULL);
    if (!strcmp(k, "regkey")) {
        if (RegOpenKeyExA(HKEY_CURRENT_USER, "Software", 0, KEY_READ, &key) != ERROR_SUCCESS) return NULL;
        return (HANDLE)key;
    }
    if (!strcmp(k, "token")) {
        if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &h)) return NULL;
        return h;
    }
    if (!strcmp(k, "winsta")) return (HANDLE)GetProcessWindowStation();
    if (!strcmp(k, "desktop")) return (HANDLE)GetThreadDesktop(GetCurrentThreadId());
    if (!strcmp(k, "iocp")) return CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    if (!strcmp(k, "hkcu")) return (HANDLE)HKEY_CURRENT_USER;
    if (!strcmp(k, "gdi-stock")) return (HANDLE)GetStockObject(WHITE_BRUSH);
    if (!strcmp(k, "gdi-brush")) return (HANDLE)CreateSolidBrush(RGB(1, 2, 3));
    if (!strcmp(k, "hwnd-desktop")) return (HANDLE)GetDesktopWindow();
    if (!strcmp(k, "hmodule")) return (HANDLE)GetModuleHandleA(NULL);
    if (!strcmp(k, "heap")) return GetProcessHeap();
    return NULL;
}

static void after(HANDLE w, BOOL ok, int blocking_ex) {
    Sleep(1500);
    printf("%s %s slept: called %ld timeout %ld\n", scen, kind, calls, last_timeout);
    if (!ok) return;
    SetLastError(0xBEEF);
    if (blocking_ex) {
        BOOL r = UnregisterWaitEx(w, INVALID_HANDLE_VALUE);
        printf("%s %s unregisterex: ret %d err %lu\n", scen, kind, r, GetLastError());
    } else {
        BOOL r = UnregisterWait(w);
        printf("%s %s unregister: ret %d err %lu\n", scen, kind, r, GetLastError());
    }
}

static void register_case(DWORD timeout, ULONG flags, int blocking_ex, int close_after) {
    HANDLE w;
    BOOL ok = FALSE;
    DWORD e = 0;

    SetLastError(0xBEEF);
    if (no_try) {
        ok = RegisterWaitForSingleObject((HANDLE *)&wait_object, handle, wait_cb, NULL, timeout, flags);
        e = GetLastError();
    } else __try {
        ok = RegisterWaitForSingleObject((HANDLE *)&wait_object, handle, wait_cb, NULL, timeout, flags);
        e = GetLastError();
    } __except (printf("%s %s caught: 0x%08lX\n", scen, kind, GetExceptionCode()), EXCEPTION_EXECUTE_HANDLER) {
        e = GetLastError();
    }
    returned = 1;
    w = (HANDLE)wait_object;
    printf("%s %s ret: %d err %lu wait %s\n", scen, kind, ok, e, w ? "yes" : "no");
    if (close_after) {
        Sleep(300);
        printf("%s %s close: %d\n", scen, kind, CloseHandle(handle));
    }
    after(w, ok, blocking_ex);
}

static void tp_case(int zero, int close_after) {
    PTP_WAIT w;
    FILETIME ft;

    w = CreateThreadpoolWait(tp_cb, NULL, NULL);
    ft.dwLowDateTime = ft.dwHighDateTime = 0;
    wait_object = (ULONG_PTR)w;
    if (no_try) SetThreadpoolWait(w, handle, zero ? &ft : NULL);
    else __try {
        SetThreadpoolWait(w, handle, zero ? &ft : NULL);
    } __except (printf("%s %s caught: 0x%08lX\n", scen, kind, GetExceptionCode()), EXCEPTION_EXECUTE_HANDLER) {
    }
    returned = 1;
    printf("%s %s ret: set\n", scen, kind);
    if (close_after) {
        Sleep(300);
        printf("%s %s close: %d\n", scen, kind, CloseHandle(handle));
    }
    Sleep(1500);
    printf("%s %s slept: called %ld timeout %ld\n", scen, kind, calls, last_timeout);
    SetThreadpoolWait(w, NULL, NULL);
    WaitForThreadpoolWaitCallbacks(w, TRUE);
    CloseThreadpoolWait(w);
    printf("%s %s tpclosed\n", scen, kind);
}

static int child(void) {
    main_tid = GetCurrentThreadId();
    AddVectoredExceptionHandler(1, veh);
    SetUnhandledExceptionFilter(uef);
    handle = make(kind);
    if (!handle) {
        printf("%s %s open: err %lu\n", scen, kind, GetLastError());
        return 0;
    }
    if (!strcmp(scen, "once0")) register_case(0, WT_EXECUTEONLYONCE, 1, 0);
    else if (!strcmp(scen, "def0")) register_case(0, WT_EXECUTEDEFAULT, 1, 0);
    else if (!strcmp(scen, "inf")) register_case(INFINITE, WT_EXECUTEDEFAULT, 0, 0);
    else if (!strcmp(scen, "vehcont")) { veh_continue = 1; register_case(0, WT_EXECUTEONLYONCE, 1, 0); }
    else if (!strcmp(scen, "plain")) { no_try = 1; register_case(0, WT_EXECUTEONLYONCE, 1, 0); }
    else if (!strcmp(scen, "uefexec")) { no_try = uef_exec = 1; register_case(0, WT_EXECUTEONLYONCE, 1, 0); }
    else if (!strcmp(scen, "uefcont")) { no_try = uef_continue = 1; register_case(0, WT_EXECUTEONLYONCE, 1, 0); }
    else if (!strcmp(scen, "tpplain")) { no_try = 1; tp_case(0, 0); }
    else if (!strcmp(scen, "tp")) tp_case(0, 0);
    else if (!strcmp(scen, "tp0")) tp_case(1, 0);
    else if (!strcmp(scen, "closepend")) register_case(INFINITE, WT_EXECUTEDEFAULT, 1, 1);
    else if (!strcmp(scen, "closepend1000")) register_case(1000, WT_EXECUTEDEFAULT, 1, 1);
    else if (!strcmp(scen, "tpclose")) tp_case(0, 1);
    printf("%s %s end\n", scen, kind);
    return 0;
}

static void run(const char *self, const char *s, const char *k) {
    char cmd[MAX_PATH + 64];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD code = 0;

    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    sprintf(cmd, "\"%s\" %s %s", self, s, k);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("%s %s exit: start err %lu\n", s, k, GetLastError());
        return;
    }
    if (WaitForSingleObject(pi.hProcess, 30000) != WAIT_OBJECT_0) {
        TerminateProcess(pi.hProcess, 0xDEAD);
        printf("%s %s exit: hung\n", s, k);
    } else {
        GetExitCodeProcess(pi.hProcess, &code);
        printf("%s %s exit: 0x%lX\n", s, k, code);
    }
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

static const char *refused[] = {
    "closed", "v1234", "vdeadbeec", "event-nosync", "mutex", "mutex-owned", "mutex-other",
    "mutex-synconly", "filemapping", "regkey", "hkcu", "token", "winsta", "desktop", "iocp",
    "gdi-stock", "gdi-brush", "hwnd-desktop", "hmodule", "heap",
};
static const char *valid[] = { "event-set", "event-synconly", "semaphore0", "process", "thread-ended" };
static const char *some[] = { "closed", "v1234", "event-nosync", "mutex", "mutex-owned", "filemapping", "hwnd-desktop", "event-set" };
static const char *pending[] = { "event-unset", "semaphore0" };

#define N(a) (sizeof a / sizeof a[0])

int main(int argc, char **argv) {
    char self[MAX_PATH];
    size_t i, j;
    static const char *full_scens[] = { "once0", "tp", "tp0" };
    static const char *some_scens[] = { "def0", "inf", "vehcont" };
    static const char *round2_scens[] = { "plain", "uefexec", "uefcont", "tpplain", "once0" };
    static const char *round2_kinds[] = { "closed", "mutex", "event-nosync", "event-set" };
    static const char *pend_scens[] = { "closepend", "closepend1000", "tpclose" };

    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc == 3) {
        scen = argv[1];
        kind = argv[2];
        child();
        fflush(stdout);
        ExitProcess(0);
    }
    GetModuleFileNameA(NULL, self, MAX_PATH);
    printf("ptr %u\n", (unsigned)(sizeof(void *) * 8));
    if (argc == 2 && !strcmp(argv[1], "round2")) {
        for (i = 0; i < N(round2_scens); i++)
            for (j = 0; j < N(round2_kinds); j++) run(self, round2_scens[i], round2_kinds[j]);
        run(self, "closepend1000", "event-unset");
        fflush(stdout);
        ExitProcess(0);
    }
    for (i = 0; i < N(full_scens); i++) {
        for (j = 0; j < N(refused); j++) run(self, full_scens[i], refused[j]);
        for (j = 0; j < N(valid); j++) run(self, full_scens[i], valid[j]);
    }
    for (i = 0; i < N(some_scens); i++)
        for (j = 0; j < N(some); j++) run(self, some_scens[i], some[j]);
    for (i = 0; i < N(pend_scens); i++)
        for (j = 0; j < N(pending); j++) run(self, pend_scens[i], pending[j]);
    fflush(stdout);
    ExitProcess(0);
}
