/* What a wait does on a value that is no waitable handle, measured for
 * #1373: NULL, a closed handle, made-up values, a handle without
 * SYNCHRONIZE, handles of every kind (waitable or not), a GDI object and
 * an HWND passed as a handle, and the counts and duplicates the multiple
 * waits refuse.
 *
 * For each handle KIND one line per call:
 *
 *   KIND CALL: ret 0xRESULT err N
 *
 * CALL is wfso (WaitForSingleObject, 0 ms), wfsoex (WaitForSingleObjectEx,
 * not alertable), wfmo-any / wfmo-all (WaitForMultipleObjects of the one
 * handle), wfmo-any-first / wfmo-all-first (the handle, then a signalled
 * manual-reset event), wfmo-any-last / wfmo-all-last (the event first),
 * msgwfmo (MsgWaitForMultipleObjects, QS_ALLINPUT), soaw-wait
 * (SignalObjectAndWait of a fresh unsignalled event and the handle; `set
 * yes/no` says whether the event was signalled anyway), ntwfso
 * (NtWaitForSingleObject, the NTSTATUS), ntwfmo-any / ntwfmo-all
 * (NtWaitForMultipleObjects of the one handle), soaw-signal
 * (SignalObjectAndWait of the handle and a signalled event). Then, in a
 * child process of its own (`wait1373 rw KIND`; the thread pool may end
 * it), rwfso (RegisterWaitForSingleObject, 0 ms, once), rwfso-call
 * (`fired 1 timeout N` from its callback, or `nocall`) and rwfso-exit
 * (the child's exit code). GetLastError is set to 0xBEEF (48879) before
 * each call. The counts and duplicates come last (`count0`, `count65`,
 * `twice`, ...).
 *
 * cl /nologo /W3 wait1373.c user32.lib gdi32.lib advapi32.lib */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef LONG (NTAPI *ntwfso_fn)(HANDLE, BOOLEAN, PLARGE_INTEGER);
typedef LONG (NTAPI *ntwfmo_fn)(ULONG, HANDLE *, int, BOOLEAN, PLARGE_INTEGER);

static ntwfso_fn ntwfso;
static ntwfmo_fn ntwfmo;
static HANDLE set_event; /* manual reset, signalled */
static HANDLE called;
static volatile LONG cb_timeout;

#define SENTINEL 0xBEEF

static void line(const char *kind, const char *call, DWORD r) {
    DWORD e = GetLastError();
    printf("%s %s: ret 0x%lX err %lu\n", kind, call, r, e);
}

static void CALLBACK wait_cb(PVOID p, BOOLEAN timer_or_wait) {
    (void)p;
    cb_timeout = timer_or_wait;
    SetEvent(called);
}

static DWORD WINAPI worker(LPVOID p) {
    (void)p;
    return 0;
}

static void rw(const char *kind, HANDLE h) {
    HANDLE w = NULL;
    BOOL ok;

    ResetEvent(called);
    cb_timeout = -1;
    SetLastError(SENTINEL);
    ok = RegisterWaitForSingleObject(&w, h, wait_cb, NULL, 0, WT_EXECUTEONLYONCE);
    {
        DWORD e = GetLastError();
        if (ok) {
            printf("%s rwfso: ret 1 err %lu\n", kind, e);
            if (WaitForSingleObject(called, 2000) == WAIT_OBJECT_0)
                printf("%s rwfso-call: fired 1 timeout %ld\n", kind, cb_timeout);
            else
                printf("%s rwfso-call: nocall\n", kind);
            UnregisterWaitEx(w, INVALID_HANDLE_VALUE);
        } else {
            printf("%s rwfso: ret 0 err %lu\n", kind, e);
        }
    }
}

static void probe(const char *kind, HANDLE h) {
    HANDLE two[2];
    DWORD r;
    LONG s;
    LARGE_INTEGER zero;
    HANDLE fresh;

    zero.QuadPart = 0;

    SetLastError(SENTINEL); r = WaitForSingleObject(h, 0); line(kind, "wfso", r);
    SetLastError(SENTINEL); r = WaitForSingleObjectEx(h, 0, FALSE); line(kind, "wfsoex", r);
    SetLastError(SENTINEL); r = WaitForMultipleObjects(1, &h, FALSE, 0); line(kind, "wfmo-any", r);
    SetLastError(SENTINEL); r = WaitForMultipleObjects(1, &h, TRUE, 0); line(kind, "wfmo-all", r);
    two[0] = h; two[1] = set_event;
    SetLastError(SENTINEL); r = WaitForMultipleObjects(2, two, FALSE, 0); line(kind, "wfmo-any-first", r);
    SetLastError(SENTINEL); r = WaitForMultipleObjects(2, two, TRUE, 0); line(kind, "wfmo-all-first", r);
    two[0] = set_event; two[1] = h;
    SetLastError(SENTINEL); r = WaitForMultipleObjects(2, two, FALSE, 0); line(kind, "wfmo-any-last", r);
    SetLastError(SENTINEL); r = WaitForMultipleObjects(2, two, TRUE, 0); line(kind, "wfmo-all-last", r);
    SetLastError(SENTINEL); r = MsgWaitForMultipleObjects(1, &h, FALSE, 0, QS_ALLINPUT); line(kind, "msgwfmo", r);

    fresh = CreateEventA(NULL, TRUE, FALSE, NULL);
    SetLastError(SENTINEL); r = SignalObjectAndWait(fresh, h, 0, FALSE);
    {
        DWORD e = GetLastError();
        printf("%s soaw-wait: ret 0x%lX err %lu set %s\n", kind, r, e,
               WaitForSingleObject(fresh, 0) == WAIT_OBJECT_0 ? "yes" : "no");
    }
    CloseHandle(fresh);

    SetLastError(SENTINEL); s = ntwfso(h, FALSE, &zero);
    printf("%s ntwfso: ret 0x%08lX\n", kind, (unsigned long)s);
    SetLastError(SENTINEL); s = ntwfmo(1, &h, 1, FALSE, &zero);
    printf("%s ntwfmo-any: ret 0x%08lX\n", kind, (unsigned long)s);
    SetLastError(SENTINEL); s = ntwfmo(1, &h, 0, FALSE, &zero);
    printf("%s ntwfmo-all: ret 0x%08lX\n", kind, (unsigned long)s);

    SetLastError(SENTINEL); r = SignalObjectAndWait(h, set_event, 0, FALSE); line(kind, "soaw-signal", r);
}

static void counts(void) {
    HANDLE many[70];
    HANDLE dup[2];
    LARGE_INTEGER zero;
    DWORD r;
    int i;

    zero.QuadPart = 0;
    for (i = 0; i < 70; i++) many[i] = set_event;
    SetLastError(SENTINEL); r = WaitForMultipleObjects(0, many, FALSE, 0); line("count0", "wfmo-any", r);
    SetLastError(SENTINEL); r = WaitForMultipleObjects(0, many, TRUE, 0); line("count0", "wfmo-all", r);
    SetLastError(SENTINEL); r = WaitForMultipleObjects(64, many, FALSE, 0); line("count64", "wfmo-any", r);
    SetLastError(SENTINEL); r = WaitForMultipleObjects(65, many, FALSE, 0); line("count65", "wfmo-any", r);
    SetLastError(SENTINEL); r = WaitForMultipleObjects(65, many, TRUE, 0); line("count65", "wfmo-all", r);
    SetLastError(SENTINEL); r = MsgWaitForMultipleObjects(0, NULL, FALSE, 0, QS_ALLINPUT); line("count0", "msgwfmo", r);
    SetLastError(SENTINEL); r = MsgWaitForMultipleObjects(63, many, FALSE, 0, QS_ALLINPUT); line("count63", "msgwfmo", r);
    SetLastError(SENTINEL); r = MsgWaitForMultipleObjects(64, many, FALSE, 0, QS_ALLINPUT); line("count64", "msgwfmo", r);
    printf("count0 ntwfmo-any: ret 0x%08lX\n", (unsigned long)ntwfmo(0, many, 1, FALSE, &zero));
    printf("count64 ntwfmo-any: ret 0x%08lX\n", (unsigned long)ntwfmo(64, many, 1, FALSE, &zero));
    printf("count65 ntwfmo-any: ret 0x%08lX\n", (unsigned long)ntwfmo(65, many, 1, FALSE, &zero));
    printf("count65 ntwfmo-all: ret 0x%08lX\n", (unsigned long)ntwfmo(65, many, 0, FALSE, &zero));

    dup[0] = set_event; dup[1] = set_event;
    SetLastError(SENTINEL); r = WaitForMultipleObjects(2, dup, FALSE, 0); line("twice", "wfmo-any", r);
    SetLastError(SENTINEL); r = WaitForMultipleObjects(2, dup, TRUE, 0); line("twice", "wfmo-all", r);
    SetLastError(SENTINEL); r = MsgWaitForMultipleObjects(2, dup, TRUE, 0, QS_ALLINPUT); line("twice", "msgwfmo-all", r);
    printf("twice ntwfmo-any: ret 0x%08lX\n", (unsigned long)ntwfmo(2, dup, 1, FALSE, &zero));
    printf("twice ntwfmo-all: ret 0x%08lX\n", (unsigned long)ntwfmo(2, dup, 0, FALSE, &zero));
    /* the same event under two handles is two handles */
    DuplicateHandle(GetCurrentProcess(), set_event, GetCurrentProcess(), &dup[1], 0, FALSE, DUPLICATE_SAME_ACCESS);
    SetLastError(SENTINEL); r = WaitForMultipleObjects(2, dup, TRUE, 0); line("twinhandles", "wfmo-all", r);
    printf("twinhandles ntwfmo-all: ret 0x%08lX\n", (unsigned long)ntwfmo(2, dup, 0, FALSE, &zero));
    CloseHandle(dup[1]);
}

static const char *kinds[] = {
    "event-set", "event-unset", "null", "closed", "v1234", "vdeadbeec", "event-set+3",
    "event-nosync", "event-synconly", "file", "conin", "conout", "job", "timer",
    "semaphore0", "mutex", "process", "thread-suspended", "thread-ended",
    "changenotify", "pipe-read", "pipe-write", "namedpipe", "filemapping", "regkey",
    "hkcu", "token", "winsta", "desktop", "iocp", "gdi-stock", "gdi-brush",
    "hwnd-desktop", "hmodule", "heap",
};

/* The handle of a kind; NULL or INVALID_HANDLE_VALUE (with the error
 * left) when it could not be made, except for `null`. */
static HANDLE make(const char *kind, BOOL *made) {
    char dir[MAX_PATH], path[MAX_PATH];
    HANDLE h, h2, rd, wr;
    HKEY key;
    DWORD tid;

    *made = TRUE;
    GetTempPathA(MAX_PATH, dir);
    if (!strcmp(kind, "event-set")) return set_event;
    if (!strcmp(kind, "event-unset")) return CreateEventA(NULL, TRUE, FALSE, NULL);
    if (!strcmp(kind, "null")) return NULL;
    if (!strcmp(kind, "closed")) {
        /* closed first, then 40 more on top of it, so the calls' own
           handles do not take its slot (`closed still` says) */
        HANDLE more[40];
        int i;
        h = CreateEventA(NULL, TRUE, TRUE, NULL);
        for (i = 0; i < 40; i++) more[i] = CreateEventA(NULL, TRUE, TRUE, NULL);
        CloseHandle(h);
        for (i = 0; i < 40; i++) CloseHandle(more[i]);
        return h;
    }
    if (!strcmp(kind, "v1234")) return (HANDLE)(ULONG_PTR)0x1234;
    if (!strcmp(kind, "vdeadbeec")) return (HANDLE)(ULONG_PTR)0xDEADBEEC;
    /* the low two bits of a handle value are tag bits */
    if (!strcmp(kind, "event-set+3")) return (HANDLE)((ULONG_PTR)set_event | 3);
    if (!strcmp(kind, "event-nosync") || !strcmp(kind, "event-synconly")) {
        h = CreateEventA(NULL, TRUE, TRUE, NULL);
        h2 = NULL;
        DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &h2,
                        kind[6] == 'n' ? EVENT_MODIFY_STATE : SYNCHRONIZE, FALSE, 0);
        return h2;
    }
    *made = FALSE;
    if (!strcmp(kind, "file")) {
        sprintf(path, "%swait1373-%lu.tmp", dir, GetCurrentProcessId());
        return CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS,
                           FILE_FLAG_DELETE_ON_CLOSE, NULL);
    }
    if (!strcmp(kind, "conin") || !strcmp(kind, "conout"))
        return CreateFileA(kind[3] == 'i' ? "CONIN$" : "CONOUT$", GENERIC_READ | GENERIC_WRITE,
                           FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    if (!strcmp(kind, "job")) return CreateJobObjectA(NULL, NULL);
    if (!strcmp(kind, "timer")) return CreateWaitableTimerA(NULL, TRUE, NULL);
    if (!strcmp(kind, "semaphore0")) return CreateSemaphoreA(NULL, 0, 1, NULL);
    if (!strcmp(kind, "mutex")) return CreateMutexA(NULL, FALSE, NULL);
    if (!strcmp(kind, "process")) {
        h = NULL;
        DuplicateHandle(GetCurrentProcess(), GetCurrentProcess(), GetCurrentProcess(), &h, 0, FALSE,
                        DUPLICATE_SAME_ACCESS);
        return h;
    }
    if (!strcmp(kind, "thread-suspended")) return CreateThread(NULL, 0, worker, NULL, CREATE_SUSPENDED, &tid);
    if (!strcmp(kind, "thread-ended")) {
        h = CreateThread(NULL, 0, worker, NULL, 0, &tid);
        if (h) WaitForSingleObject(h, INFINITE);
        return h;
    }
    if (!strcmp(kind, "changenotify"))
        return FindFirstChangeNotificationA(dir, FALSE, FILE_NOTIFY_CHANGE_FILE_NAME);
    if (!strcmp(kind, "pipe-read") || !strcmp(kind, "pipe-write")) {
        if (!CreatePipe(&rd, &wr, NULL, 0)) return NULL;
        return kind[5] == 'r' ? rd : wr;
    }
    if (!strcmp(kind, "namedpipe")) {
        sprintf(path, "\\\\.\\pipe\\wait1373-%lu", GetCurrentProcessId());
        return CreateNamedPipeA(path, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 1, 512, 512, 0, NULL);
    }
    if (!strcmp(kind, "filemapping"))
        return CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 4096, NULL);
    if (!strcmp(kind, "regkey")) {
        LONG e = RegOpenKeyExA(HKEY_CURRENT_USER, "Software", 0, KEY_READ, &key);
        if (e != ERROR_SUCCESS) { SetLastError(e); return NULL; }
        return (HANDLE)key;
    }
    if (!strcmp(kind, "token")) {
        if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &h)) return NULL;
        return h;
    }
    if (!strcmp(kind, "winsta")) return (HANDLE)GetProcessWindowStation();
    if (!strcmp(kind, "desktop")) return (HANDLE)GetThreadDesktop(GetCurrentThreadId());
    if (!strcmp(kind, "iocp")) return CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    /* values that are no kernel handle: taken as they are */
    *made = TRUE;
    if (!strcmp(kind, "hkcu")) return (HANDLE)HKEY_CURRENT_USER;
    if (!strcmp(kind, "gdi-stock")) return (HANDLE)GetStockObject(WHITE_BRUSH);
    if (!strcmp(kind, "gdi-brush")) return (HANDLE)CreateSolidBrush(RGB(1, 2, 3));
    if (!strcmp(kind, "hwnd-desktop")) return (HANDLE)GetDesktopWindow();
    if (!strcmp(kind, "hmodule")) return (HANDLE)GetModuleHandleA(NULL);
    if (!strcmp(kind, "heap")) return GetProcessHeap();
    return NULL;
}

/* RegisterWaitForSingleObject in a process of its own: on a value that is
 * no handle the thread pool ends the process. */
static void registered(const char *self, const char *kind) {
    char cmd[MAX_PATH + 64];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD code = 0;

    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    sprintf(cmd, "\"%s\" rw %s", self, kind);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("%s rwfso-exit: start err %lu\n", kind, GetLastError());
        return;
    }
    WaitForSingleObject(pi.hProcess, 30000);
    GetExitCodeProcess(pi.hProcess, &code);
    printf("%s rwfso-exit: 0x%lX\n", kind, code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

static void setup(void) {
    HMODULE nt = GetModuleHandleA("ntdll.dll");
    setvbuf(stdout, NULL, _IONBF, 0);
    ntwfso = (ntwfso_fn)GetProcAddress(nt, "NtWaitForSingleObject");
    ntwfmo = (ntwfmo_fn)GetProcAddress(nt, "NtWaitForMultipleObjects");
    set_event = CreateEventA(NULL, TRUE, TRUE, NULL);
    called = CreateEventA(NULL, TRUE, FALSE, NULL);
}

int main(int argc, char **argv) {
    char self[MAX_PATH];
    size_t i;

    setup();
    if (argc == 3 && !strcmp(argv[1], "rw")) {
        BOOL made;
        HANDLE h = make(argv[2], &made);
        if (made || (h != NULL && h != INVALID_HANDLE_VALUE)) rw(argv[2], h);
        fflush(stdout);
        ExitProcess(0);
    }
    GetModuleFileNameA(NULL, self, MAX_PATH);
    printf("ptr %u\n", (unsigned)(sizeof(void *) * 8));
    for (i = 0; i < sizeof kinds / sizeof kinds[0]; i++) {
        BOOL made;
        HANDLE h = make(kinds[i], &made);
        if (!made && (h == NULL || h == INVALID_HANDLE_VALUE)) {
            printf("%s open: err %lu\n", kinds[i], GetLastError());
            continue;
        }
        probe(kinds[i], h);
        if (!strcmp(kinds[i], "closed")) {
            DWORD flags;
            printf("closed still: %s\n", GetHandleInformation(h, &flags) ? "reused" : "closed");
        }
        registered(self, kinds[i]);
    }
    counts();
    fflush(stdout);
    ExitProcess(0);
}
