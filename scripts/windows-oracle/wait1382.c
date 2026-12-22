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
 * `wait1382 round3` (#1431): who answers EXCEPTION_CONTINUE_EXECUTION to a
 * noncontinuable exception, and what follows. Children `nc WHO HOW`:
 * HOW raises in a function under a __try/__except whose filter prints
 * `exc`; a vectored handler (`veh`), a vectored continue handler (`vch`)
 * and the unhandled-exception filter (`uef`) print too. Each prints
 *
 *   nc WHO HOW what #N: code 0xC flags F n N p0 P .. addr A chain C sp D
 *
 * for its first 4 calls and then whenever the code changes (#N: its call
 * count): `addr` the record's ExceptionAddress (`first` if it is the first
 * record's, else the module it is in); `chain` the ExceptionRecord
 * pointer (0, `first` the first record this handler saw, `prev` the one
 * it saw last, `other`) and that record's code and flags; `sp` how far
 * below its previous call's this call's stack is. WHO:
 *   none   nobody continues
 *   veh    the vectored handler continues (its first call)
 *   exc    the __except filter answers EXCEPTION_CONTINUE_EXECUTION
 *   vchc   exc, and the continue handler answers -1 too
 *   uef    the unhandled-exception filter continues
 * HOW:
 *   raise1   RaiseException(0xE0001431, EXCEPTION_NONCONTINUABLE, 2 params)
 *   raiseff  RaiseException(0xE0001431, 0xFFFFFFFF, 2 params)
 *   raise0   RaiseException(0xE0001431, 0, 2 params)
 *   rtl1     RtlRaiseException of a record with flags 1, address 0x5678,
 *            ExceptionRecord 0x9ABC, 2 params
 *   rtlff    the same with flags 0xFF
 *   hw       a write to address 0 (the handlers never continue it) */
#define NC_CODE 0xE0001431
/* cl /nologo /W3 /MT wait1382.c user32.lib gdi32.lib advapi32.lib */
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

/* ── round 3: noncontinuable exceptions continued (#1431) ── */

static const char *nc_who, *nc_how;

struct seen {
    LONG calls;
    DWORD last_code;
    EXCEPTION_RECORD *first, *prev;
    ULONG_PTR sp;
};
static struct seen s_veh, s_vch, s_exc, s_uef;
static PVOID first_addr;

static void where(PVOID a) {
    HMODULE m = NULL;
    char name[MAX_PATH], *base;
    if (a == first_addr) { printf(" addr first"); return; }
    if (GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                           (LPCSTR)a, &m) && GetModuleFileNameA(m, name, MAX_PATH)) {
        base = strrchr(name, '\\');
        printf(" addr %s", base ? base + 1 : name);
        return;
    }
    printf(" addr 0x%llX", (unsigned long long)(ULONG_PTR)a);
}

static void nc_record(const char *what, struct seen *s, EXCEPTION_POINTERS *e) {
    EXCEPTION_RECORD *r = e->ExceptionRecord, *c;
    ULONG_PTR sp = (ULONG_PTR)&r;
    LONG n = InterlockedIncrement(&s->calls);
    DWORD i;
    if (!first_addr) first_addr = r->ExceptionAddress;
    if (n <= 4 || r->ExceptionCode != s->last_code) {
        printf("nc %s %s %s #%ld: code 0x%08lX flags %lu n %lu", nc_who, nc_how, what, n, r->ExceptionCode,
               r->ExceptionFlags, r->NumberParameters);
        for (i = 0; i < r->NumberParameters && i < 4; i++)
            printf(" p%lu 0x%llX", i, (unsigned long long)r->ExceptionInformation[i]);
        where(r->ExceptionAddress);
        c = r->ExceptionRecord;
        if (!c) printf(" chain 0");
        else {
            printf(" chain %s", c == s->first ? "first" : c == s->prev ? "prev" : "other");
            if ((ULONG_PTR)c > 0x10000) printf(" 0x%08lX/%lu", c->ExceptionCode, c->ExceptionFlags);
        }
        printf(" sp %ld\n", s->sp ? (long)(s->sp - sp) : 0L);
    }
    if (!s->first) s->first = r;
    s->prev = r;
    s->sp = sp;
    s->last_code = r->ExceptionCode;
}

static LONG CALLBACK nc_veh(EXCEPTION_POINTERS *e) {
    nc_record("veh", &s_veh, e);
    if (!strcmp(nc_who, "veh") && s_veh.calls == 1) return EXCEPTION_CONTINUE_EXECUTION;
    return EXCEPTION_CONTINUE_SEARCH;
}

static LONG CALLBACK nc_vch(EXCEPTION_POINTERS *e) {
    nc_record("vch", &s_vch, e);
    return !strcmp(nc_who, "vchc") ? EXCEPTION_CONTINUE_EXECUTION : EXCEPTION_CONTINUE_SEARCH;
}

static LONG WINAPI nc_uef(EXCEPTION_POINTERS *e) {
    nc_record("uef", &s_uef, e);
    return !strcmp(nc_who, "uef") && strcmp(nc_how, "hw") ? EXCEPTION_CONTINUE_EXECUTION : EXCEPTION_CONTINUE_SEARCH;
}

static int nc_filter(EXCEPTION_POINTERS *e) {
    nc_record("exc", &s_exc, e);
    if (!strcmp(nc_how, "hw")) return EXCEPTION_EXECUTE_HANDLER;
    if (!strcmp(nc_who, "exc") || !strcmp(nc_who, "vchc")) return EXCEPTION_CONTINUE_EXECUTION;
    return EXCEPTION_CONTINUE_SEARCH;
}

typedef VOID (NTAPI *rtl_raise_t)(PEXCEPTION_RECORD);

static void nc_raise(void) {
    ULONG_PTR params[2] = { 0x11, 0x22 };
    EXCEPTION_RECORD rec;
    rtl_raise_t rtl = (rtl_raise_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlRaiseException");

    if (!strcmp(nc_how, "raise1")) RaiseException(NC_CODE, EXCEPTION_NONCONTINUABLE, 2, params);
    else if (!strcmp(nc_how, "raiseff")) RaiseException(NC_CODE, 0xFFFFFFFF, 2, params);
    else if (!strcmp(nc_how, "raise0")) RaiseException(NC_CODE, 0, 2, params);
    else if (!strncmp(nc_how, "rtl", 3)) {
        memset(&rec, 0, sizeof rec);
        rec.ExceptionCode = NC_CODE;
        rec.ExceptionFlags = !strcmp(nc_how, "rtlff") ? 0xFF : 1;
        rec.ExceptionAddress = (PVOID)(ULONG_PTR)0x5678;
        rec.ExceptionRecord = (EXCEPTION_RECORD *)(ULONG_PTR)0x9ABC;
        rec.NumberParameters = 2;
        rec.ExceptionInformation[0] = 0x11;
        rec.ExceptionInformation[1] = 0x22;
        rtl(&rec);
    } else if (!strcmp(nc_how, "hw")) *(volatile int *)0 = 1;
}

static void nc_child(void) {
    AddVectoredExceptionHandler(1, nc_veh);
    AddVectoredContinueHandler(1, nc_vch);
    SetUnhandledExceptionFilter(nc_uef);
    __try {
        nc_raise();
        printf("nc %s %s returned\n", nc_who, nc_how);
    } __except (nc_filter(GetExceptionInformation())) {
        printf("nc %s %s caught 0x%08lX\n", nc_who, nc_how, GetExceptionCode());
    }
    printf("nc %s %s end\n", nc_who, nc_how);
}

static void run_nc(const char *self, const char *w, const char *h) {
    char cmd[MAX_PATH + 64];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD code = 0;

    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    sprintf(cmd, "\"%s\" nc %s %s", self, w, h);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("nc %s %s exit: start err %lu\n", w, h, GetLastError());
        return;
    }
    if (WaitForSingleObject(pi.hProcess, 30000) != WAIT_OBJECT_0) {
        TerminateProcess(pi.hProcess, 0xDEAD);
        printf("nc %s %s exit: hung\n", w, h);
    } else {
        GetExitCodeProcess(pi.hProcess, &code);
        printf("nc %s %s exit: 0x%lX\n", w, h, code);
    }
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

/* ── round 4: OutputDebugString's exceptions and the like (#1446) ── */

static const char *dbg_how;
static LONG dbg_calls;

static LONG CALLBACK dbg_veh(EXCEPTION_POINTERS *e) {
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    DWORD i;
    LONG n = InterlockedIncrement(&dbg_calls);
    printf("dbg %s #%ld: code 0x%08lX flags %lu n %lu", dbg_how, n, r->ExceptionCode, r->ExceptionFlags,
           r->NumberParameters);
    for (i = 0; i < r->NumberParameters && i < 4; i++) {
        ULONG_PTR v = r->ExceptionInformation[i];
        if (v > 0x10000 && (v >> 20) != 0) printf(" p%lu ptr", i);
        else printf(" p%lu 0x%llX", i, (unsigned long long)v);
    }
    where(r->ExceptionAddress);
    printf(" chain %s\n", r->ExceptionRecord ? "set" : "0");
    return EXCEPTION_CONTINUE_SEARCH;
}

static void dbg_child(void) {
    first_addr = NULL;
    AddVectoredExceptionHandler(1, dbg_veh);
    if (!strcmp(dbg_how, "ods_a")) OutputDebugStringA("hello");
    else if (!strcmp(dbg_how, "ods_w")) OutputDebugStringW(L"hello");
    else if (!strcmp(dbg_how, "ods_a_empty")) OutputDebugStringA("");
    else if (!strcmp(dbg_how, "raise0")) RaiseException(0xE0001446, 0, 0, NULL);
    else if (!strcmp(dbg_how, "raise1")) RaiseException(0xE0001446, EXCEPTION_NONCONTINUABLE, 0, NULL);
    else if (!strcmp(dbg_how, "thrname")) {
        ULONG_PTR info[4] = { 0x1000, (ULONG_PTR)"name", (ULONG_PTR)-1, 0 };
        __try { RaiseException(0x406D1388, 0, 4, info); } __except (EXCEPTION_EXECUTE_HANDLER) { }
    }
    else if (!strcmp(dbg_how, "ctrlc")) {
        __try { RaiseException(DBG_CONTROL_C, 0, 0, NULL); } __except (EXCEPTION_EXECUTE_HANDLER) { }
    }
    printf("dbg %s end\n", dbg_how);
}

static void run_dbg(const char *self, const char *h) {
    char cmd[MAX_PATH + 64];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD code = 0;

    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    sprintf(cmd, "\"%s\" dbg %s", self, h);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("dbg %s exit: start err %lu\n", h, GetLastError());
        return;
    }
    WaitForSingleObject(pi.hProcess, 30000);
    GetExitCodeProcess(pi.hProcess, &code);
    printf("dbg %s exit: 0x%lX\n", h, code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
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

    static const char *nc_whos[] = { "none", "veh", "exc", "vchc", "uef" };
    static const char *nc_hows[] = { "raise1", "raiseff", "raise0", "rtl1", "rtlff" };

    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc == 4 && !strcmp(argv[1], "nc")) {
        nc_who = argv[2];
        nc_how = argv[3];
        nc_child();
        fflush(stdout);
        ExitProcess(0);
    }
    if (argc == 3 && !strcmp(argv[1], "dbg")) {
        dbg_how = argv[2];
        dbg_child();
        fflush(stdout);
        ExitProcess(0);
    }
    if (argc == 2 && !strcmp(argv[1], "round4")) {
        static const char *dbg_hows[] = { "ods_a", "ods_w", "ods_a_empty", "raise0", "raise1", "thrname", "ctrlc" };
        GetModuleFileNameA(NULL, self, MAX_PATH);
        printf("ptr %u\n", (unsigned)(sizeof(void *) * 8));
        for (i = 0; i < N(dbg_hows); i++) run_dbg(self, dbg_hows[i]);
        fflush(stdout);
        ExitProcess(0);
    }
    if (argc == 2 && !strcmp(argv[1], "round3")) {
        GetModuleFileNameA(NULL, self, MAX_PATH);
        printf("ptr %u\n", (unsigned)(sizeof(void *) * 8));
        for (i = 0; i < N(nc_whos); i++)
            for (j = 0; j < N(nc_hows); j++) run_nc(self, nc_whos[i], nc_hows[j]);
        run_nc(self, "none", "hw");
        run_nc(self, "veh", "hw");
        fflush(stdout);
        ExitProcess(0);
    }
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
