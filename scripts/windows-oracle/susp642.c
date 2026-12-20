/* susp642.c: SuspendThread, ResumeThread, GetThreadContext and
 * SetThreadContext as Windows answers them (#642): suspend counts and
 * their limit, the answers for a thread that ended, a thread that
 * suspends itself, a thread suspended in a wait (does it take what it
 * waits for?), which parts of a CONTEXT each ContextFlags reads and
 * writes, and SetThreadContext on a suspended and on a running thread.
 *
 * cl /nologo /W3 susp642.c, built x64 and x86; prints one line per
 * answer. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#ifdef _WIN64
#define PC(c) ((c)->Rip)
#define SP(c) ((c)->Rsp)
#define ACC(c) ((c)->Rax)
#define BX(c) ((c)->Rbx)
#define ARCH "x64"
#else
#define PC(c) ((c)->Eip)
#define SP(c) ((c)->Esp)
#define ACC(c) ((c)->Eax)
#define BX(c) ((c)->Ebx)
#define ARCH "x86"
#endif

static volatile LONG spins, stop_spin, landed, self_result = -2, self_back, woke;
static HANDLE event;

static DWORD WINAPI spinner(LPVOID p) {
    (void)p;
    while (!stop_spin) InterlockedIncrement(&spins);
    return 7;
}

static void landing(void) {
    InterlockedExchange(&landed, 1);
    ExitThread(0x55);
}

static DWORD WINAPI quick(LPVOID p) {
    (void)p;
    return 7;
}

static DWORD WINAPI self_suspender(LPVOID p) {
    (void)p;
    self_result = (LONG)SuspendThread(GetCurrentThread());
    InterlockedExchange(&self_back, 1);
    return 0;
}

static DWORD WINAPI waiter(LPVOID p) {
    (void)p;
    WaitForSingleObject(event, INFINITE);
    InterlockedIncrement(&woke);
    WaitForSingleObject(event, INFINITE);
    InterlockedIncrement(&woke);
    return 0;
}

static HANDLE target;
static DWORD WINAPI two_suspends(LPVOID p) {
    (void)p;
    for (int i = 0; i < 10; i++) SuspendThread(target);
    return 0;
}

static void say_module(const char *what, ULONG_PTR at) {
    HMODULE module = NULL;
    char name[MAX_PATH] = "(none)";
    if (GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCSTR)at, &module)) {
        GetModuleFileNameA(module, name, MAX_PATH);
    }
    const char *base = strrchr(name, '\\');
    printf("%s module %s\n", what, base ? base + 1 : name);
}

/* A spinning thread, given time to start. */
static HANDLE spin(void) {
    stop_spin = 0;
    spins = 0;
    HANDLE h = CreateThread(NULL, 0, spinner, NULL, 0, NULL);
    while (spins == 0) Sleep(1);
    return h;
}

static void finish(HANDLE h) {
    while ((LONG)ResumeThread(h) > 1) {}
    stop_spin = 1;
    WaitForSingleObject(h, 5000);
    CloseHandle(h);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("arch %s\n", ARCH);

    /* Counts and the limit. */
    HANDLE h = spin();
    DWORD r = 0;
    int i;
    for (i = 0; i < 200; i++) {
        r = SuspendThread(h);
        if (r == (DWORD)-1) break;
        if (i < 3 || i > 124) printf("suspend #%d -> %ld\n", i + 1, (long)r);
    }
    printf("suspend #%d -> %ld error %lu\n", i + 1, (long)r, GetLastError());
    SetLastError(0);
    r = SuspendThread(h);
    printf("suspend again at the limit -> %ld error %lu\n", (long)r, GetLastError());
    SetLastError(0xBEEF);
    r = ResumeThread(h);
    printf("resume at the limit -> %ld error %lu\n", (long)r, GetLastError());
    r = SuspendThread(h);
    printf("suspend after one resume -> %ld\n", (long)r);
    int resumes = 0;
    DWORD last = 0;
    while ((r = ResumeThread(h)) > 0 && r != (DWORD)-1) { resumes++; last = r; }
    printf("resumes until 0: %d, last %ld, then %ld\n", resumes, (long)last, (long)r);
    SetLastError(0xBEEF);
    r = ResumeThread(h);
    printf("resume not suspended -> %ld error %lu\n", (long)r, GetLastError());

    /* Suspended: no progress; its context read twice is the same. */
    r = SuspendThread(h);
    CONTEXT a, b;
    memset(&a, 0, sizeof a);
    memset(&b, 0, sizeof b);
    a.ContextFlags = b.ContextFlags = CONTEXT_FULL;
    BOOL ga = GetThreadContext(h, &a);
    LONG before = spins;
    Sleep(100);
    BOOL gb = GetThreadContext(h, &b);
    printf("suspended: get %d %d, spins moved %d, same pc %d same sp %d, pc in spinner %d, flags after 0x%lx\n", ga, gb, spins != before,
           PC(&a) == PC(&b), SP(&a) == SP(&b), PC(&a) >= (ULONG_PTR)spinner && PC(&a) < (ULONG_PTR)spinner + 0x200, a.ContextFlags);

    /* Which parts each flag writes: a context of 0xCC bytes. */
    static const struct { const char *name; DWORD flags; } parts[] = {
        {"CONTROL", CONTEXT_CONTROL}, {"INTEGER", CONTEXT_INTEGER}, {"SEGMENTS", CONTEXT_SEGMENTS},
        {"FLOATING_POINT", CONTEXT_FLOATING_POINT}, {"FULL", CONTEXT_FULL}, {"ALL", CONTEXT_ALL},
#ifdef _WIN64
        {"AMD64 only", CONTEXT_AMD64},
#else
        {"i386 only", CONTEXT_i386}, {"EXTENDED_REGISTERS", CONTEXT_EXTENDED_REGISTERS},
#endif
        {"zero", 0},
    };
    for (int p = 0; p < (int)(sizeof parts / sizeof parts[0]); p++) {
        CONTEXT c;
        memset(&c, 0xCC, sizeof c);
        c.ContextFlags = parts[p].flags;
        SetLastError(0);
        BOOL got = GetThreadContext(h, &c);
        DWORD error = GetLastError();
#ifdef _WIN64
        printf("get %s -> %d error %lu flags 0x%lx pc %s sp %s rax %s rbx %s cs %s ds %s eflags %s mxcsr %s xmm0 %s\n", parts[p].name, got, error, c.ContextFlags,
               c.Rip == 0xCCCCCCCCCCCCCCCCull ? "untouched" : "written", c.Rsp == 0xCCCCCCCCCCCCCCCCull ? "untouched" : "written",
               c.Rax == 0xCCCCCCCCCCCCCCCCull ? "untouched" : "written", c.Rbx == 0xCCCCCCCCCCCCCCCCull ? "untouched" : "written",
               c.SegCs == 0xCCCC ? "untouched" : "written", c.SegDs == 0xCCCC ? "untouched" : "written",
               c.EFlags == 0xCCCCCCCC ? "untouched" : "written", c.MxCsr == 0xCCCCCCCC ? "untouched" : "written",
               c.Xmm0.Low == 0xCCCCCCCCCCCCCCCCull ? "untouched" : "written");
#else
        printf("get %s -> %d error %lu flags 0x%lx pc %s sp %s eax %s ebx %s cs %s ds %s eflags %s float %s ext %s\n", parts[p].name, got, error, c.ContextFlags,
               c.Eip == 0xCCCCCCCC ? "untouched" : "written", c.Esp == 0xCCCCCCCC ? "untouched" : "written",
               c.Eax == 0xCCCCCCCC ? "untouched" : "written", c.Ebx == 0xCCCCCCCC ? "untouched" : "written",
               c.SegCs == 0xCCCCCCCC ? "untouched" : "written", c.SegDs == 0xCCCCCCCC ? "untouched" : "written",
               c.EFlags == 0xCCCCCCCC ? "untouched" : "written", c.FloatSave.ControlWord == 0xCCCCCCCC ? "untouched" : "written",
               c.ExtendedRegisters[24] == 0xCC && c.ExtendedRegisters[25] == 0xCC ? "untouched" : "written");
#endif
    }

    /* SetThreadContext: INTEGER alone leaves the PC; ContextFlags 0. */
    CONTEXT c = a;
    PC(&c) = (ULONG_PTR)landing;
    c.ContextFlags = CONTEXT_INTEGER;
    SetLastError(0);
    BOOL set = SetThreadContext(h, &c);
    printf("set INTEGER with another pc -> %d error %lu\n", set, GetLastError());
    c.ContextFlags = 0;
    SetLastError(0);
    set = SetThreadContext(h, &c);
    printf("set zero flags -> %d error %lu\n", set, GetLastError());
    memset(&b, 0, sizeof b);
    b.ContextFlags = CONTEXT_FULL;
    GetThreadContext(h, &b);
    printf("pc after: same %d\n", PC(&b) == PC(&a));
    r = ResumeThread(h);
    Sleep(100);
    printf("resumed -> %ld, landed %ld, spins on %d\n", (long)r, landed, spins != before);

    /* SetThreadContext with CONTROL on a suspended thread moves it. */
    SuspendThread(h);
    memset(&c, 0, sizeof c);
    c.ContextFlags = CONTEXT_FULL;
    GetThreadContext(h, &c);
    PC(&c) = (ULONG_PTR)landing;
    SP(&c) = ((SP(&c) - 0x200) & ~(ULONG_PTR)0xF) - sizeof(void *);
    c.ContextFlags = CONTEXT_CONTROL;
    set = SetThreadContext(h, &c);
    memset(&b, 0, sizeof b);
    b.ContextFlags = CONTEXT_CONTROL;
    GetThreadContext(h, &b);
    printf("set CONTROL -> %d, read back pc is landing %d\n", set, PC(&b) == (ULONG_PTR)landing);
    r = ResumeThread(h);
    DWORD waited = WaitForSingleObject(h, 3000);
    DWORD code = 0;
    GetExitCodeThread(h, &code);
    printf("resumed -> %ld, wait %lu, landed %ld, exit 0x%lx\n", (long)r, waited, landed, code);
    CloseHandle(h);

    /* A running thread: GetThreadContext and SetThreadContext. */
    landed = 0;
    h = spin();
    memset(&c, 0, sizeof c);
    c.ContextFlags = CONTEXT_FULL;
    SetLastError(0);
    BOOL got = GetThreadContext(h, &c);
    printf("running: get -> %d error %lu pc in spinner %d\n", got, GetLastError(), PC(&c) >= (ULONG_PTR)spinner && PC(&c) < (ULONG_PTR)spinner + 0x200);
    PC(&c) = (ULONG_PTR)landing;
    SP(&c) = ((SP(&c) - 0x200) & ~(ULONG_PTR)0xF) - sizeof(void *);
    c.ContextFlags = CONTEXT_CONTROL;
    SetLastError(0);
    set = SetThreadContext(h, &c);
    printf("running: set CONTROL -> %d error %lu\n", set, GetLastError());
    waited = WaitForSingleObject(h, 3000);
    code = 0;
    GetExitCodeThread(h, &code);
    printf("running: wait %lu landed %ld exit 0x%lx\n", waited, landed, code);
    stop_spin = 1;
    WaitForSingleObject(h, 3000);
    CloseHandle(h);

    /* A thread that ended. */
    h = CreateThread(NULL, 0, quick, NULL, 0, NULL);
    printf("ended: wait %lu\n", WaitForSingleObject(h, 5000));
    SetLastError(0);
    r = SuspendThread(h);
    printf("ended: suspend -> %ld error %lu\n", (long)r, GetLastError());
    SetLastError(0);
    r = ResumeThread(h);
    printf("ended: resume -> %ld error %lu\n", (long)r, GetLastError());
    memset(&c, 0, sizeof c);
    c.ContextFlags = CONTEXT_FULL;
    SetLastError(0);
    got = GetThreadContext(h, &c);
    printf("ended: get -> %d error %lu\n", got, GetLastError());
    SetLastError(0);
    set = SetThreadContext(h, &c);
    printf("ended: set -> %d error %lu\n", set, GetLastError());
    CloseHandle(h);

    /* Bad handles. */
    SetLastError(0);
    r = SuspendThread((HANDLE)(ULONG_PTR)0x1234);
    printf("bad handle: suspend -> %ld error %lu\n", (long)r, GetLastError());
    SetLastError(0);
    r = ResumeThread((HANDLE)(ULONG_PTR)0x1234);
    printf("bad handle: resume -> %ld error %lu\n", (long)r, GetLastError());
    SetLastError(0);
    got = GetThreadContext((HANDLE)(ULONG_PTR)0x1234, &c);
    printf("bad handle: get -> %d error %lu\n", got, GetLastError());
    SetLastError(0);
    set = SetThreadContext((HANDLE)(ULONG_PTR)0x1234, &c);
    printf("bad handle: set -> %d error %lu\n", set, GetLastError());
    HANDLE e = CreateEventA(NULL, FALSE, FALSE, NULL);
    SetLastError(0);
    r = SuspendThread(e);
    printf("an event: suspend -> %ld error %lu\n", (long)r, GetLastError());
    SetLastError(0);
    r = ResumeThread(e);
    printf("an event: resume -> %ld error %lu\n", (long)r, GetLastError());
    CloseHandle(e);
    /* The process's pseudo handle. */
    SetLastError(0);
    r = ResumeThread(GetCurrentProcess());
    printf("process pseudo handle: resume -> %ld error %lu\n", (long)r, GetLastError());

    /* Created suspended. */
    h = CreateThread(NULL, 0, quick, NULL, CREATE_SUSPENDED, NULL);
    r = SuspendThread(h);
    printf("created suspended: suspend -> %ld\n", (long)r);
    r = ResumeThread(h);
    printf("created suspended: resume -> %ld\n", (long)r);
    r = ResumeThread(h);
    printf("created suspended: resume -> %ld\n", (long)r);
    memset(&c, 0, sizeof c);
    c.ContextFlags = CONTEXT_FULL;
    got = GetThreadContext(h, &c);
    say_module("created suspended: pc", PC(&c));
    r = ResumeThread(h);
    printf("created suspended: resume -> %ld, wait %lu\n", (long)r, WaitForSingleObject(h, 3000));
    CloseHandle(h);

    /* Suspends itself. */
    h = CreateThread(NULL, 0, self_suspender, NULL, 0, NULL);
    Sleep(200);
    printf("self: back before resume %ld\n", self_back);
    memset(&c, 0, sizeof c);
    c.ContextFlags = CONTEXT_FULL;
    got = GetThreadContext(h, &c);
    say_module("self: pc", PC(&c));
    r = ResumeThread(h);
    waited = WaitForSingleObject(h, 3000);
    printf("self: resume -> %ld, wait %lu, its SuspendThread -> %ld\n", (long)r, waited, self_result);
    CloseHandle(h);

    /* Suspended in a wait: does it take the event? */
    event = CreateEventA(NULL, FALSE, FALSE, NULL);
    h = CreateThread(NULL, 0, waiter, NULL, 0, NULL);
    Sleep(200);
    r = SuspendThread(h);
    memset(&c, 0, sizeof c);
    c.ContextFlags = CONTEXT_FULL;
    got = GetThreadContext(h, &c);
    say_module("waiting: pc", PC(&c));
    SetEvent(event);
    Sleep(200);
    DWORD left = WaitForSingleObject(event, 0);
    printf("waiting: suspend -> %ld, woke while suspended %ld, event still set %d\n", (long)r, woke, left == WAIT_OBJECT_0);
    if (left == WAIT_OBJECT_0) SetEvent(event);
    r = ResumeThread(h);
    Sleep(200);
    printf("waiting: resume -> %ld, woke %ld\n", (long)r, woke);
    SetEvent(event);
    waited = WaitForSingleObject(h, 3000);
    printf("waiting: wait %lu woke %ld\n", waited, woke);
    CloseHandle(h);

    /* Terminated while suspended. */
    h = spin();
    SuspendThread(h);
    SuspendThread(h);
    BOOL ended = TerminateThread(h, 9);
    waited = WaitForSingleObject(h, 3000);
    GetExitCodeThread(h, &code);
    printf("terminated while suspended: %d wait %lu exit %lu\n", ended, waited, code);
    SetLastError(0);
    r = ResumeThread(h);
    printf("terminated while suspended: resume -> %ld error %lu\n", (long)r, GetLastError());
    stop_spin = 1;
    CloseHandle(h);

    /* Suspended from two threads at once. */
    target = spin();
    HANDLE t1 = CreateThread(NULL, 0, two_suspends, NULL, 0, NULL);
    HANDLE t2 = CreateThread(NULL, 0, two_suspends, NULL, 0, NULL);
    WaitForSingleObject(t1, 5000);
    WaitForSingleObject(t2, 5000);
    r = ResumeThread(target);
    printf("two threads: resume -> %ld\n", (long)r);
    finish(target);
    printf("done\n");
    return 0;
}
