/* SUSPEND.EXE (64-bit), SUSPEND32.EXE (32-bit) and SUSPENDA.EXE (ARM64):
 * SuspendThread, ResumeThread, GetThreadContext and SetThreadContext as
 * programs use them (#642: .NET's garbage collector, crash reporters,
 * profilers), with the answers Windows gives
 * (scripts/windows-oracle/susp642.c).
 *
 * Its argument says which checks run:
 *   spin   with a thread spinning in its own code (no calls; with a CPU
 *          per thread, OTW_PARALLEL_THREADS=1): suspended, it stops and
 *          its context read twice is the same and in its loop; nested
 *          counts; the limit (MAXIMUM_SUSPEND_COUNT); resumed, it goes on;
 *          SetThreadContext moves it to another function, which it runs;
 *          GetThreadContext and SetThreadContext on it while it runs;
 *          TerminateThread while it is suspended;
 *   wait   a thread suspended in a wait takes nothing meanwhile and goes
 *          on when resumed; a thread suspends itself; a thread created
 *          suspended counts 1; a thread that ended (also taking turns).
 * Each check that fails prints what it saw; the exit code is the number
 * of the first check that failed, 0 when all passed.
 *
 * Built by scripts/build-suspend-guest.sh with llvm-mingw's clang,
 * without a C library. */
#include <windows.h>

#if defined(_M_ARM64) || defined(__aarch64__)
#define PC(c) ((c)->Pc)
#define SP(c) ((c)->Sp)
#elif defined(_WIN64)
#define PC(c) ((c)->Rip)
#define SP(c) ((c)->Rsp)
#else
#define PC(c) ((c)->Eip)
#define SP(c) ((c)->Esp)
#endif

static void say(const char *text) {
    DWORD written, length = 0;
    while (text[length]) length++;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, length, &written, NULL);
}

static void say_hex(const char *what, ULONG_PTR value) {
    char line[64];
    int at = 0;
    while (what[at] && at < 40) { line[at] = what[at]; at++; }
    line[at++] = ' ';
    line[at++] = '0';
    line[at++] = 'x';
    for (int shift = (int)sizeof(ULONG_PTR) * 8 - 4; shift >= 0; shift -= 4) line[at++] = "0123456789abcdef"[(value >> shift) & 15];
    line[at++] = '\n';
    line[at] = 0;
    say(line);
}

static int has(const char *line, const char *word) {
    for (; *line; line++) {
        const char *a = line, *b = word;
        while (*b && *a == *b) a++, b++;
        if (!*b) return 1;
    }
    return 0;
}

static void zero(void *at, SIZE_T size) {
    volatile char *p = at;
    while (size--) *p++ = 0;
}

static int failed;
static void check(int number, int ok, const char *what) {
    if (ok) return;
    say("FAILED: ");
    say(what);
    say("\n");
    if (!failed) failed = number;
}

static volatile LONG spins, stop_spin, landed, self_back, woke;
static HANDLE event;

/* Its own code only: no call, so a CPU of its own is the only way it is
 * stopped. */
__attribute__((noinline)) static DWORD WINAPI spinner(LPVOID parameter) {
    (void)parameter;
    while (!stop_spin) InterlockedIncrement(&spins);
    return 7;
}

__attribute__((noinline)) static void landing(void) {
    InterlockedExchange(&landed, 1);
    ExitThread(0x55);
}

static DWORD WINAPI quick(LPVOID parameter) {
    (void)parameter;
    return 7;
}

static DWORD WINAPI self_suspender(LPVOID parameter) {
    (void)parameter;
    DWORD before = SuspendThread(GetCurrentThread());
    InterlockedExchange(&self_back, 1);
    return before + 0x40;
}

static DWORD WINAPI waiter(LPVOID parameter) {
    (void)parameter;
    WaitForSingleObject(event, INFINITE);
    InterlockedIncrement(&woke);
    return 0;
}

static HANDLE spin(void) {
    stop_spin = 0;
    spins = 0;
    HANDLE thread = CreateThread(NULL, 0, spinner, NULL, 0, NULL);
    for (int i = 0; i < 5000 && spins == 0; i++) Sleep(1);
    return thread;
}

static int in_spinner(CONTEXT *context) {
    return PC(context) >= (ULONG_PTR)spinner && PC(context) < (ULONG_PTR)spinner + 0x100;
}

/* Moved to `landing` with a stack of its own below the one it had. */
static void aim_at_landing(CONTEXT *context) {
    PC(context) = (ULONG_PTR)landing;
#if defined(_M_ARM64) || defined(__aarch64__)
    SP(context) = (SP(context) - 0x200) & ~(ULONG_PTR)0xF;
#else
    SP(context) = ((SP(context) - 0x200) & ~(ULONG_PTR)0xF) - sizeof(void *);
#endif
}

static void spin_checks(void) {
    HANDLE h = spin();
    check(1, spins != 0, "the spinning thread runs");
    check(2, SuspendThread(h) == 0, "SuspendThread of a running thread says 0");
    CONTEXT a, b;
    zero(&a, sizeof a);
    zero(&b, sizeof b);
    a.ContextFlags = b.ContextFlags = CONTEXT_FULL;
    check(3, GetThreadContext(h, &a), "GetThreadContext of the suspended thread");
    LONG before = spins;
    Sleep(100);
    check(4, spins == before, "a suspended thread does not go on");
    check(5, GetThreadContext(h, &b), "GetThreadContext again");
    check(6, PC(&a) == PC(&b) && SP(&a) == SP(&b), "its context is the same twice");
    if (!in_spinner(&a)) say_hex("pc", PC(&a)), say_hex("spinner", (ULONG_PTR)spinner);
    check(7, in_spinner(&a), "it stopped in its loop");
    /* Nested. */
    check(8, SuspendThread(h) == 1, "SuspendThread again says 1");
    check(9, ResumeThread(h) == 2, "ResumeThread says 2");
    Sleep(50);
    check(10, spins == before, "still suspended once");
    check(11, ResumeThread(h) == 1, "ResumeThread says 1");
    Sleep(100);
    check(12, spins != before, "resumed, it goes on");
    check(13, ResumeThread(h) == 0, "ResumeThread of a thread not suspended says 0");
    /* The limit. */
    DWORD count = 0, last = 0;
    for (int i = 0; i < 127; i++) last = SuspendThread(h), count += last == (DWORD)i;
    check(14, count == 127 && last == 126, "127 suspends count 0 to 126");
    SetLastError(0);
    check(15, SuspendThread(h) == (DWORD)-1 && GetLastError() == ERROR_SIGNAL_REFUSED, "one more: -1, ERROR_SIGNAL_REFUSED");
    check(16, ResumeThread(h) == 127, "ResumeThread at the limit says 127");
    while (ResumeThread(h) > 1) {}
    /* Moved by SetThreadContext. */
    check(17, SuspendThread(h) == 0, "suspended again");
    zero(&a, sizeof a);
    a.ContextFlags = CONTEXT_FULL;
    GetThreadContext(h, &a);
    aim_at_landing(&a);
    a.ContextFlags = CONTEXT_CONTROL;
    check(18, SetThreadContext(h, &a), "SetThreadContext of the suspended thread");
    zero(&b, sizeof b);
    b.ContextFlags = CONTEXT_CONTROL;
    GetThreadContext(h, &b);
    check(19, PC(&b) == (ULONG_PTR)landing, "GetThreadContext reads the new PC back");
    check(20, ResumeThread(h) == 1, "resumed");
    DWORD code = 0;
    check(21, WaitForSingleObject(h, 5000) == WAIT_OBJECT_0, "it ended");
    GetExitCodeThread(h, &code);
    check(22, landed && code == 0x55, "it ran where SetThreadContext put it");
    CloseHandle(h);
    /* While it runs. */
    landed = 0;
    h = spin();
    zero(&a, sizeof a);
    a.ContextFlags = CONTEXT_FULL;
    check(23, GetThreadContext(h, &a) && in_spinner(&a), "GetThreadContext of a running thread");
    aim_at_landing(&a);
    a.ContextFlags = CONTEXT_CONTROL;
    check(24, SetThreadContext(h, &a), "SetThreadContext of a running thread");
    check(25, WaitForSingleObject(h, 5000) == WAIT_OBJECT_0, "it ended");
    GetExitCodeThread(h, &code);
    check(26, landed && code == 0x55, "it ran where SetThreadContext put it");
    CloseHandle(h);
    /* Ended while suspended. */
    h = spin();
    SuspendThread(h);
    SuspendThread(h);
    check(27, TerminateThread(h, 9), "TerminateThread of a suspended thread");
    check(28, WaitForSingleObject(h, 5000) == WAIT_OBJECT_0, "it ended");
    GetExitCodeThread(h, &code);
    check(29, code == 9, "with its code");
    check(30, ResumeThread(h) == 0, "ResumeThread of it says 0");
    stop_spin = 1;
    CloseHandle(h);
}

static void wait_checks(void) {
    /* Suspended in a wait. */
    event = CreateEventA(NULL, FALSE, FALSE, NULL);
    HANDLE h = CreateThread(NULL, 0, waiter, NULL, 0, NULL);
    Sleep(100);
    check(41, SuspendThread(h) == 0, "SuspendThread of a waiting thread");
    CONTEXT c;
    zero(&c, sizeof c);
    c.ContextFlags = CONTEXT_CONTROL;
    check(42, GetThreadContext(h, &c), "GetThreadContext of a thread suspended in a wait");
    SetEvent(event);
    Sleep(100);
    check(43, woke == 0, "it did not go on");
    check(44, WaitForSingleObject(event, 0) == WAIT_OBJECT_0, "its wait took nothing");
    SetEvent(event);
    check(45, ResumeThread(h) == 1, "resumed");
    check(46, WaitForSingleObject(h, 5000) == WAIT_OBJECT_0 && woke == 1, "it went on");
    CloseHandle(h);
    /* Itself. */
    h = CreateThread(NULL, 0, self_suspender, NULL, 0, NULL);
    Sleep(100);
    check(47, self_back == 0, "a thread that suspended itself stays");
    check(48, ResumeThread(h) == 1, "ResumeThread of it says 1");
    DWORD code = 0;
    check(49, WaitForSingleObject(h, 5000) == WAIT_OBJECT_0, "it went on");
    GetExitCodeThread(h, &code);
    check(50, code == 0x40, "its SuspendThread said 0");
    CloseHandle(h);
    /* Created suspended. */
    h = CreateThread(NULL, 0, quick, NULL, CREATE_SUSPENDED, NULL);
    check(51, SuspendThread(h) == 1, "created suspended: 1");
    check(52, ResumeThread(h) == 2, "then 2");
    check(53, ResumeThread(h) == 1, "then 1");
    check(54, WaitForSingleObject(h, 5000) == WAIT_OBJECT_0, "it ran");
    /* Ended. */
    SetLastError(0);
    check(55, SuspendThread(h) == (DWORD)-1 && GetLastError() == ERROR_ACCESS_DENIED, "SuspendThread of a thread that ended");
    SetLastError(0);
    check(56, ResumeThread(h) == 0 && GetLastError() == 0, "ResumeThread of a thread that ended");
    CloseHandle(h);
    SetLastError(0);
    check(57, SuspendThread((HANDLE)(ULONG_PTR)0x1234) == (DWORD)-1 && GetLastError() == ERROR_INVALID_HANDLE, "a bad handle");
}

void start(void) {
    const char *line = GetCommandLineA();
    if (has(line, " spin")) spin_checks();
    if (has(line, " wait")) wait_checks();
    say(failed ? "some checks failed\n" : "all checks passed\n");
    ExitProcess(failed);
}
