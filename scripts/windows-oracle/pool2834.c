/* pool2834.c: private thread pools, callback environments, cleanup groups,
 * SetThreadpoolTimerEx, SetThreadpoolWaitEx and CoGetCallContext (#2834).
 *
 *   pool2834 ROUND       one round, in a process of its own (`rounds`)
 *
 * Callbacks add what they are to a log ("a1" the start of work a's callback,
 * "a." its end), and wait for a gate where a round holds them.
 *
 * cl /nologo /W3 /MT pool2834.c ole32.lib uuid.lib user32.lib
 */
#define _WIN32_WINNT 0x0A00
#define COBJMACROS
#include <windows.h>
#include <tlhelp32.h>
#include <ole2.h>
#include <stdio.h>
#include <string.h>

static CRITICAL_SECTION lock;
static char logged[4096];
static HANDLE gate;
static volatile LONG running, most, calls;
static DWORD main_thread, last_thread;

static void note(const char *what)
{
    EnterCriticalSection(&lock);
    if (strlen(logged) + strlen(what) + 2 < sizeof logged) {
        if (logged[0]) strcat(logged, " ");
        strcat(logged, what);
    }
    LeaveCriticalSection(&lock);
}

static void say(const char *label)
{
    EnterCriticalSection(&lock);
    printf("%s [%s]\n", label, logged);
    logged[0] = 0;
    LeaveCriticalSection(&lock);
    fflush(stdout);
}

/* A callback's body: `name` "a" runs through, "A" waits for the gate. */
static void body(const char *name)
{
    char text[40];
    LONG now = InterlockedIncrement(&running), seen;
    while ((seen = most) < now && InterlockedCompareExchange(&most, now, seen) != seen) ;
    InterlockedIncrement(&calls);
    last_thread = GetCurrentThreadId();
    sprintf(text, "%s1", name);
    note(text);
    if (name[0] >= 'A' && name[0] <= 'Z')
        WaitForSingleObject(gate, 10000);
    sprintf(text, "%s.", name);
    InterlockedDecrement(&running);
    note(text);
}

static VOID CALLBACK on_work(PTP_CALLBACK_INSTANCE i, PVOID c, PTP_WORK w) { (void)i; (void)w; body(c); }
static VOID CALLBACK on_simple(PTP_CALLBACK_INSTANCE i, PVOID c) { (void)i; body(c); }
static VOID CALLBACK on_timer(PTP_CALLBACK_INSTANCE i, PVOID c, PTP_TIMER t) { (void)i; (void)t; body(c); }
static VOID CALLBACK on_wait(PTP_CALLBACK_INSTANCE i, PVOID c, PTP_WAIT w, TP_WAIT_RESULT r)
{
    char text[40];
    (void)i; (void)w;
    sprintf(text, "%s%lu", (char *)c, r);
    body(text);
}
static VOID CALLBACK on_cancel(PVOID object, PVOID cleanup)
{
    char text[80];
    sprintf(text, "cancel(%s,%s,%s)", object ? (char *)object : "null", cleanup ? (char *)cleanup : "null", GetCurrentThreadId() == main_thread ? "caller" : "other");
    note(text);
}

static PTP_POOL pool_of(DWORD max)
{
    PTP_POOL pool = CreateThreadpool(NULL);
    if (max) SetThreadpoolThreadMaximum(pool, max);
    return pool;
}

static int look(EXCEPTION_RECORD *e)
{
    printf("raises 0x%lx flags=%lx parameters=%lu\n", e->ExceptionCode, e->ExceptionFlags, e->NumberParameters);
    fflush(stdout);
    return EXCEPTION_EXECUTE_HANDLER;
}
#define TRY(label, code) __try { code } __except (printf("%s ", label), look(GetExceptionInformation()->ExceptionRecord)) { }

static int threads(void)
{
    HANDLE s = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
    THREADENTRY32 t = { sizeof t };
    int n = 0;
    if (Thread32First(s, &t))
        do n += t.th32OwnerProcessID == GetCurrentProcessId(); while (Thread32Next(s, &t));
    CloseHandle(s);
    return n;
}

static FILETIME *due(LONGLONG ms)
{
    static FILETIME ft;
    LONGLONG t = -ms * 10000;
    ft.dwLowDateTime = (DWORD)t;
    ft.dwHighDateTime = (DWORD)(t >> 32);
    return &ft;
}

/* `call` on a thread of its own: whether it is back within half a second. */
struct aside { void (*call)(void *, void *); void *a, *b; HANDLE thread; };
static DWORD WINAPI aside_thread(void *p) { struct aside *s = p; s->call(s->a, s->b); note("back"); return 0; }
static void aside(struct aside *s, void (*call)(void *, void *), void *a, void *b)
{
    s->call = call; s->a = a; s->b = b;
    s->thread = CreateThread(NULL, 0, aside_thread, s, 0, NULL);
    WaitForSingleObject(s->thread, 500);
}
static void aside_end(struct aside *s) { WaitForSingleObject(s->thread, 3000); CloseHandle(s->thread); }

/* ── rounds ── */

static void r_make(void)
{
    PTP_POOL p;
    PTP_CLEANUP_GROUP g;
    SetLastError(0xdead);
    p = CreateThreadpool(NULL);
    printf("make ret=%d gle=%lu\n", p != NULL, GetLastError());
    TRY("make-reserved", SetLastError(0xdead); p = CreateThreadpool((PVOID)1); printf("make-reserved ret=%d gle=%lu\n", p != NULL, GetLastError());)
    SetLastError(0xdead);
    g = CreateThreadpoolCleanupGroup();
    printf("group ret=%d gle=%lu\n", g != NULL, GetLastError());
    TRY("min-null", printf("min-null ret=%d\n", SetThreadpoolThreadMinimum(NULL, 1));)
    TRY("max-null", SetThreadpoolThreadMaximum(NULL, 1); printf("max-null back\n");)
    TRY("close-null", CloseThreadpool(NULL); printf("close-null back\n");)
    TRY("group-close-null", CloseThreadpoolCleanupGroup(NULL); printf("group-close-null back\n");)
    TRY("group-members-null", CloseThreadpoolCleanupGroupMembers(NULL, FALSE, NULL); printf("group-members-null back\n");)
    TRY("timerex-null", printf("timerex-null ret=%d\n", SetThreadpoolTimerEx(NULL, NULL, 0, 0));)
    TRY("waitex-null", printf("waitex-null ret=%d\n", SetThreadpoolWaitEx(NULL, NULL, NULL, NULL));)
}

static void at_once(const char *label, PTP_POOL pool, int n)
{
    TP_CALLBACK_ENVIRON env;
    PTP_WORK w;
    int i;
    InitializeThreadpoolEnvironment(&env);
    if (pool) SetThreadpoolCallbackPool(&env, pool);
    ResetEvent(gate);
    most = calls = 0;
    w = CreateThreadpoolWork(on_work, "A", &env);
    for (i = 0; i < n; i++) SubmitThreadpoolWork(w);
    Sleep(4000);
    printf("%s submitted=%d at-once=%ld", label, n, most);
    SetEvent(gate);
    WaitForThreadpoolWorkCallbacks(w, FALSE);
    printf(" in-all=%ld most=%ld\n", calls, most);
    fflush(stdout);
    CloseThreadpoolWork(w);
    ResetEvent(gate);
    logged[0] = 0;
}

static void r_limits(void)
{
    at_once("limit-default", pool_of(0), 40);
    at_once("limit-1", pool_of(1), 5);
    at_once("limit-3", pool_of(3), 10);
}

/* A maximum of 0, then of 2. */
static void r_zero(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_POOL p = pool_of(0);
    SetThreadpoolThreadMaximum(p, 0);
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    printf("zero-submit ret=%d\n", TrySubmitThreadpoolCallback(on_simple, "a", &env));
    Sleep(1500);
    say("zero");
    SetThreadpoolThreadMaximum(p, 2);
    Sleep(1500);
    say("zero-then-2");
    TrySubmitThreadpoolCallback(on_simple, "b", &env);
    Sleep(500);
    say("zero-then-2-submit");
}

static void r_minimum(void)
{
    PTP_POOL p;
    BOOL ret;
    int before;
    p = pool_of(2);
    ret = SetThreadpoolThreadMinimum(p, 4);
    printf("max2-min4 ret=%d\n", ret);
    at_once("max2-min4", p, 8);
    p = pool_of(0);
    ret = SetThreadpoolThreadMinimum(p, 4);
    SetThreadpoolThreadMaximum(p, 2);
    printf("min4-max2 ret=%d\n", ret);
    at_once("min4-max2", p, 8);
    p = pool_of(0);
    before = threads();
    SetLastError(0xdead);
    ret = SetThreadpoolThreadMinimum(p, 3);
    printf("min3 ret=%d gle=%lu", ret, GetLastError());
    Sleep(300);
    printf(" more-threads=%d", threads() - before);
    ret = SetThreadpoolThreadMinimum(p, 0);
    Sleep(300);
    printf(" min0 ret=%d more-threads=%d\n", ret, threads() - before);
    p = pool_of(1);
    printf("min1 ret=%d\n", SetThreadpoolThreadMinimum(p, 1));
    before = threads();
    CloseThreadpool(p);
    Sleep(300);
    printf("min1-close more-threads=%d\n", threads() - before);
}

static void r_serial(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_POOL p = pool_of(1);
    PTP_WORK a, b, hold;
    DWORD first;
    BOOL ok;
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    a = CreateThreadpoolWork(on_work, "a", &env);
    b = CreateThreadpoolWork(on_work, "b", &env);
    hold = CreateThreadpoolWork(on_work, "H", &env);
    ResetEvent(gate);
    SubmitThreadpoolWork(hold);
    SubmitThreadpoolWork(a);
    SubmitThreadpoolWork(b);
    TrySubmitThreadpoolCallback(on_simple, "s", &env);
    SubmitThreadpoolWork(a);
    Sleep(300);
    say("serial-held");
    SetEvent(gate);
    Sleep(500);
    say("serial");
    first = last_thread;
    SubmitThreadpoolWork(a);
    WaitForThreadpoolWorkCallbacks(a, FALSE);
    printf("serial-same-thread %d\n", first == last_thread);
    ok = SetThreadpoolThreadMinimum(p, 1);
    SubmitThreadpoolWork(a);
    WaitForThreadpoolWorkCallbacks(a, FALSE);
    printf("serial-min1 ret=%d same-thread %d\n", ok, first == last_thread);
    logged[0] = 0;
    /* Priorities. */
    ResetEvent(gate);
    SubmitThreadpoolWork(hold);
    Sleep(200);
    {
        static char *names[] = { "l", "n", "h", "k", "m", "g" };
        static TP_CALLBACK_PRIORITY priority[] = { TP_CALLBACK_PRIORITY_LOW, TP_CALLBACK_PRIORITY_NORMAL, TP_CALLBACK_PRIORITY_HIGH,
            TP_CALLBACK_PRIORITY_LOW, TP_CALLBACK_PRIORITY_NORMAL, TP_CALLBACK_PRIORITY_HIGH };
        int i;
        for (i = 0; i < 6; i++) {
            SetThreadpoolCallbackPriority(&env, priority[i]);
            printf("priority %d ret=%d\n", (int)priority[i], TrySubmitThreadpoolCallback(on_simple, names[i], &env));
        }
    }
    SetEvent(gate);
    Sleep(500);
    say("priority");
}

static void r_env(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_WORK w;
    DWORD i;
    for (i = 0; i <= 4; i++) {
        char label[40];
        sprintf(label, "env-version-%lu", i);
        InitializeThreadpoolEnvironment(&env);
        env.Version = i;
        SetLastError(0xdead);
        TRY(label, w = CreateThreadpoolWork(on_work, "a", &env); printf("%s ret=%d gle=%lu\n", label, w != NULL, GetLastError());)
    }
    InitializeThreadpoolEnvironment(&env);
    env.CallbackPriority = TP_CALLBACK_PRIORITY_INVALID;
    SetLastError(0xdead);
    TRY("env-priority-3", w = CreateThreadpoolWork(on_work, "a", &env); printf("env-priority-3 ret=%d gle=%lu\n", w != NULL, GetLastError());)
    InitializeThreadpoolEnvironment(&env);
    env.Size = 4;
    SetLastError(0xdead);
    TRY("env-size-4", w = CreateThreadpoolWork(on_work, "a", &env); printf("env-size-4 ret=%d gle=%lu\n", w != NULL, GetLastError());)
    InitializeThreadpoolEnvironment(&env);
    env.Version = 1;
    env.CallbackPriority = 77;
    env.Size = 77;
    SetLastError(0xdead);
    TRY("env-1-rest-ignored", w = CreateThreadpoolWork(on_work, "a", &env); printf("env-1-rest-ignored ret=%d gle=%lu\n", w != NULL, GetLastError());)
}

/* `hold`'s callback started, waiting for the gate: its pool of one is busy. */
static void start(PTP_WORK hold)
{
    ResetEvent(gate);
    SubmitThreadpoolWork(hold);
    while (!running) Sleep(10);
    Sleep(100);
}

static int set(PTP_TIMER t) { return IsThreadpoolTimerSet(t); }

static void r_timerex(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_POOL p = pool_of(1);
    PTP_WORK hold;
    PTP_TIMER t = CreateThreadpoolTimer(on_timer, "t", NULL);
    BOOL r;
    r = SetThreadpoolTimerEx(t, NULL, 0, 0); printf("timer-new-null ret=%d set=%d\n", r, set(t));
    r = SetThreadpoolTimerEx(t, due(60000), 0, 0); printf("timer-new-far ret=%d set=%d\n", r, set(t));
    r = SetThreadpoolTimerEx(t, due(60000), 0, 0); printf("timer-far-far ret=%d set=%d\n", r, set(t));
    r = SetThreadpoolTimerEx(t, NULL, 0, 0); printf("timer-far-null ret=%d set=%d\n", r, set(t));
    r = SetThreadpoolTimerEx(t, NULL, 0, 0); printf("timer-null-null ret=%d set=%d\n", r, set(t));
    r = SetThreadpoolTimerEx(t, due(0), 0, 0); Sleep(300); printf("timer-due ret=%d set=%d\n", r, set(t));
    r = SetThreadpoolTimerEx(t, NULL, 0, 0); printf("timer-fired-null ret=%d set=%d\n", r, set(t));
    SetThreadpoolTimer(t, due(0), 60000, 0); Sleep(300); printf("timer-periodic set=%d\n", set(t));
    r = SetThreadpoolTimerEx(t, NULL, 0, 0); printf("timer-periodic-null ret=%d set=%d\n", r, set(t));
    say("timer-calls");
    CloseThreadpoolTimer(t);
    /* Under way. */
    t = CreateThreadpoolTimer(on_timer, "T", NULL);
    ResetEvent(gate);
    SetThreadpoolTimer(t, due(0), 0, 0); Sleep(300);
    r = SetThreadpoolTimerEx(t, NULL, 0, 0); printf("timer-running-null ret=%d set=%d\n", r, set(t));
    SetEvent(gate);
    WaitForThreadpoolTimerCallbacks(t, FALSE);
    say("timer-running-calls");
    /* Queued behind another callback of a pool of one. */
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    hold = CreateThreadpoolWork(on_work, "H", &env);
    t = CreateThreadpoolTimer(on_timer, "t", &env);
    start(hold);
    SetThreadpoolTimer(t, due(0), 0, 0); Sleep(300); printf("timer-queued set=%d\n", set(t));
    r = SetThreadpoolTimerEx(t, NULL, 0, 0); printf("timer-queued-null ret=%d set=%d\n", r, set(t));
    SetEvent(gate); Sleep(300); say("timer-queued-null-calls");
    start(hold);
    SetThreadpoolTimer(t, due(0), 0, 0); Sleep(300);
    SetThreadpoolTimer(t, NULL, 0, 0);
    SetEvent(gate); Sleep(300); say("timer-queued-plain-null-calls");
    start(hold);
    SetThreadpoolTimer(t, due(0), 0, 0); Sleep(300);
    r = SetThreadpoolTimerEx(t, due(0), 0, 0); Sleep(300); printf("timer-queued-again ret=%d\n", r);
    SetEvent(gate); Sleep(300); say("timer-queued-again-calls");
    start(hold);
    SetThreadpoolTimer(t, due(0), 0, 0); Sleep(300);
    WaitForThreadpoolTimerCallbacks(t, TRUE);
    note("waited");
    SetEvent(gate); Sleep(300); say("timer-queued-wait-cancel-calls");
    start(hold);
    SetThreadpoolTimer(t, due(0), 0, 0); Sleep(300);
    CloseThreadpoolTimer(t);
    SetEvent(gate); Sleep(300); say("timer-queued-close-calls");
    /* A period shorter than the callbacks are held. */
    t = CreateThreadpoolTimer(on_timer, "t", &env);
    start(hold); Sleep(100);
    SetThreadpoolTimer(t, due(0), 50, 0); Sleep(500);
    SetThreadpoolTimerEx(t, due(60000), 0, 0);
    SetEvent(gate); Sleep(300); say("timer-period-held-calls");
    CloseThreadpoolTimer(t);
    ResetEvent(gate);
    t = CreateThreadpoolTimer(on_timer, "T", NULL);
    most = calls = 0;
    SetThreadpoolTimer(t, due(0), 50, 0); Sleep(500);
    printf("timer-period-overlap more-than-one=%d\n", most > 1);
    SetThreadpoolTimerEx(t, NULL, 0, 0);
    SetEvent(gate);
}

static void r_waitex(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_POOL p = pool_of(1);
    PTP_WORK hold;
    HANDLE e = CreateEventW(NULL, FALSE, FALSE, NULL), e2 = CreateEventW(NULL, FALSE, FALSE, NULL);
    PTP_WAIT w = CreateThreadpoolWait(on_wait, "w", NULL);
    BOOL r;
    r = SetThreadpoolWaitEx(w, NULL, NULL, NULL); printf("wait-new-null ret=%d\n", r);
    r = SetThreadpoolWaitEx(w, e, NULL, NULL); printf("wait-new-event ret=%d\n", r);
    r = SetThreadpoolWaitEx(w, e2, NULL, NULL); printf("wait-event-event ret=%d\n", r);
    r = SetThreadpoolWaitEx(w, NULL, NULL, NULL); printf("wait-event-null ret=%d\n", r);
    r = SetThreadpoolWaitEx(w, NULL, NULL, NULL); printf("wait-null-null ret=%d\n", r);
    r = SetThreadpoolWaitEx(w, e, NULL, NULL); SetEvent(e); Sleep(300); printf("wait-signalled ret=%d\n", r);
    r = SetThreadpoolWaitEx(w, NULL, NULL, NULL); printf("wait-fired-null ret=%d\n", r);
    r = SetThreadpoolWaitEx(w, e, due(10), NULL); Sleep(300); printf("wait-timeout ret=%d\n", r);
    r = SetThreadpoolWaitEx(w, e, NULL, NULL); printf("wait-timed-out-event ret=%d\n", r);
    SetThreadpoolWaitEx(w, NULL, NULL, NULL);
    say("wait-calls");
    TRY("wait-reserved", SetLastError(0xdead); r = SetThreadpoolWaitEx(w, e, NULL, (PVOID)1); printf("wait-reserved ret=%d gle=%lu\n", r, GetLastError());)
    r = SetThreadpoolWaitEx(w, NULL, NULL, NULL); printf("wait-reserved-null ret=%d\n", r);
    /* (After this one, a call on the same wait does not come back.) */
    w = CreateThreadpoolWait(on_wait, "w", NULL);
    TRY("wait-invalid", r = SetThreadpoolWaitEx(w, (HANDLE)0x7770, NULL, NULL); printf("wait-invalid ret=%d\n", r);)
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    hold = CreateThreadpoolWork(on_work, "H", &env);
    w = CreateThreadpoolWait(on_wait, "w", &env);
    start(hold);
    SetThreadpoolWait(w, e, NULL); SetEvent(e); Sleep(300);
    printf("wait-queued event-taken=%d\n", WaitForSingleObject(e, 0) == WAIT_TIMEOUT);
    r = SetThreadpoolWaitEx(w, NULL, NULL, NULL); printf("wait-queued-null ret=%d\n", r);
    SetEvent(gate); Sleep(300); say("wait-queued-null-calls");
    start(hold);
    SetThreadpoolWait(w, e, NULL); SetEvent(e); Sleep(300);
    WaitForThreadpoolWaitCallbacks(w, TRUE);
    SetEvent(gate); Sleep(300); say("wait-queued-wait-cancel-calls");
    start(hold);
    SetThreadpoolWait(w, e, NULL); SetEvent(e); Sleep(300);
    r = SetThreadpoolWaitEx(w, e2, NULL, NULL); printf("wait-queued-event ret=%d\n", r);
    SetEvent(gate); Sleep(300); say("wait-queued-event-calls");
    SetThreadpoolWait(w, NULL, NULL);
    ResetEvent(e);
    start(hold);
    SetThreadpoolWait(w, e, NULL); SetEvent(e); Sleep(300);
    SetEvent(gate); Sleep(300); say("wait-queued-calls");
    start(hold);
    SetThreadpoolWait(w, e, NULL); SetEvent(e); Sleep(300);
    CloseThreadpoolWait(w);
    SetEvent(gate); Sleep(300); say("wait-queued-close-calls");
}

static void call_close_pool(void *a, void *b) { (void)b; CloseThreadpool(a); }

static void r_close(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_POOL p = pool_of(1);
    PTP_WORK hold, a;
    struct aside s;
    int before = threads();
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    hold = CreateThreadpoolWork(on_work, "H", &env);
    a = CreateThreadpoolWork(on_work, "a", &env);
    ResetEvent(gate);
    SubmitThreadpoolWork(hold);
    SubmitThreadpoolWork(a);
    TrySubmitThreadpoolCallback(on_simple, "s", &env);
    SubmitThreadpoolWork(a);
    Sleep(200);
    aside(&s, call_close_pool, p, NULL);
    say("close-held");
    SetEvent(gate);
    aside_end(&s);
    Sleep(300);
    say("close-after");
    SubmitThreadpoolWork(a);
    SubmitThreadpoolWork(a);
    Sleep(300);
    say("close-submit-later");
    CloseThreadpoolWork(a);
    CloseThreadpoolWork(hold);
    Sleep(500);
    printf("close-all more-threads=%d\n", threads() - before);
    /* A callback of no object. */
    p = pool_of(1);
    SetThreadpoolCallbackPool(&env, p);
    ResetEvent(gate);
    TrySubmitThreadpoolCallback(on_simple, "S", &env);
    TrySubmitThreadpoolCallback(on_simple, "s", &env);
    CloseThreadpool(p);
    note("closed");
    SetEvent(gate);
    Sleep(300);
    say("close-simple");
}

static void call_members_cancel(void *g, void *c) { CloseThreadpoolCleanupGroupMembers(g, TRUE, c); }
static void call_members(void *g, void *c) { CloseThreadpoolCleanupGroupMembers(g, FALSE, c); }

static void group_round(const char *label, BOOL cancel, DWORD max)
{
    TP_CALLBACK_ENVIRON env;
    PTP_POOL p = pool_of(max);
    PTP_CLEANUP_GROUP g = CreateThreadpoolCleanupGroup();
    PTP_WORK hold, w;
    PTP_TIMER t;
    PTP_WAIT v;
    HANDLE e = CreateEventW(NULL, FALSE, FALSE, NULL);
    struct aside s;
    char text[80];
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    SetThreadpoolCallbackCleanupGroup(&env, g, on_cancel);
    ResetEvent(gate);
    hold = CreateThreadpoolWork(on_work, "H", &env);
    SubmitThreadpoolWork(hold);
    Sleep(200);
    w = CreateThreadpoolWork(on_work, "idle", &env);
    w = CreateThreadpoolWork(on_work, "one", &env);
    SubmitThreadpoolWork(w);
    w = CreateThreadpoolWork(on_work, "two", &env);
    SubmitThreadpoolWork(w);
    SubmitThreadpoolWork(w);
    TrySubmitThreadpoolCallback(on_simple, "simple", &env);
    w = CreateThreadpoolWork(on_work, "closed", &env);
    SubmitThreadpoolWork(w);
    CloseThreadpoolWork(w);
    t = CreateThreadpoolTimer(on_timer, "far", &env);
    SetThreadpoolTimer(t, due(60000), 0, 0);
    t = CreateThreadpoolTimer(on_timer, "due", &env);
    SetThreadpoolTimer(t, due(0), 0, 0);
    v = CreateThreadpoolWait(on_wait, "wait", &env);
    SetThreadpoolWait(v, e, NULL);
    Sleep(300);
    aside(&s, cancel ? call_members_cancel : call_members, g, "ctx");
    sprintf(text, "%s-held", label);
    say(text);
    SetEvent(gate);
    aside_end(&s);
    sprintf(text, "%s-after", label);
    say(text);
    SetEvent(e);
    Sleep(300);
    sprintf(text, "%s-later", label);
    say(text);
    /* The group again. */
    w = CreateThreadpoolWork(on_work, "again", &env);
    SubmitThreadpoolWork(w);
    WaitForThreadpoolWorkCallbacks(w, FALSE);
    CloseThreadpoolCleanupGroupMembers(g, TRUE, NULL);
    sprintf(text, "%s-again", label);
    say(text);
    CloseThreadpoolCleanupGroupMembers(g, TRUE, "empty");
    sprintf(text, "%s-empty", label);
    say(text);
    CloseThreadpoolCleanupGroup(g);
    CloseThreadpool(p);
}

static void r_group_cancel(void) { group_round("group-cancel", TRUE, 1); }
static void r_group_finish(void) { group_round("group-finish", FALSE, 1); }

static void r_group_more(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_POOL p = pool_of(1);
    PTP_CLEANUP_GROUP g = CreateThreadpoolCleanupGroup();
    PTP_WORK w;
    struct aside s;
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    /* No cancel callback. */
    SetThreadpoolCallbackCleanupGroup(&env, g, NULL);
    ResetEvent(gate);
    w = CreateThreadpoolWork(on_work, "H", &env);
    SubmitThreadpoolWork(w);
    Sleep(200);
    TrySubmitThreadpoolCallback(on_simple, "simple", &env);
    aside(&s, call_members_cancel, g, NULL);
    say("group-no-callback-held");
    SetEvent(gate);
    aside_end(&s);
    Sleep(200);
    say("group-no-callback-after");
    /* Work closed by itself while its callback runs. */
    SetThreadpoolCallbackCleanupGroup(&env, g, on_cancel);
    ResetEvent(gate);
    w = CreateThreadpoolWork(on_work, "H", &env);
    SubmitThreadpoolWork(w);
    Sleep(200);
    CloseThreadpoolWork(w);
    aside(&s, call_members_cancel, g, NULL);
    say("group-closed-running-held");
    SetEvent(gate);
    aside_end(&s);
    say("group-closed-running-after");
    /* On the default pool. */
    SetThreadpoolCallbackPool(&env, NULL);
    ResetEvent(gate);
    w = CreateThreadpoolWork(on_work, "H", &env);
    SubmitThreadpoolWork(w);
    Sleep(200);
    aside(&s, call_members_cancel, g, NULL);
    say("group-default-held");
    SetEvent(gate);
    aside_end(&s);
    say("group-default-after");
    /* A group closed with members. */
    w = CreateThreadpoolWork(on_work, "a", &env);
    CloseThreadpoolCleanupGroup(g);
    SubmitThreadpoolWork(w);
    WaitForThreadpoolWorkCallbacks(w, FALSE);
    say("group-closed-first");
}

#define RACE "mscms.dll"
static void loaded(const char *label) { printf("%s loaded=%d\n", label, GetModuleHandleA(RACE) != NULL); fflush(stdout); }
static void r_race(void)
{
    TP_CALLBACK_ENVIRON env;
    HMODULE m = LoadLibraryA(RACE);
    PTP_POOL p = pool_of(1);
    PTP_WORK hold, w;
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    hold = CreateThreadpoolWork(on_work, "H", &env);
    SetThreadpoolCallbackLibrary(&env, m);
    w = CreateThreadpoolWork(on_work, "W", &env);
    loaded("race-start");
    FreeLibrary(m);
    loaded("race-idle");
    m = LoadLibraryA(RACE);
    ResetEvent(gate);
    SubmitThreadpoolWork(hold);
    Sleep(200);
    SubmitThreadpoolWork(w);
    FreeLibrary(m);
    loaded("race-queued");
    WaitForThreadpoolWorkCallbacks(w, TRUE);
    loaded("race-queue-cancelled");
    SetEvent(gate);
    WaitForThreadpoolWorkCallbacks(hold, FALSE);
    m = LoadLibraryA(RACE);
    ResetEvent(gate);
    SetThreadpoolCallbackLibrary(&env, m);
    w = CreateThreadpoolWork(on_work, "W", &env);
    SubmitThreadpoolWork(w);
    Sleep(300);
    FreeLibrary(m);
    loaded("race-running");
    SetEvent(gate);
    WaitForThreadpoolWorkCallbacks(w, FALSE);
    Sleep(200);
    loaded("race-done");
    CloseThreadpoolWork(w);
    loaded("race-closed");
    logged[0] = 0;
    w = CreateThreadpoolWork(on_work, "a", &env);
    SubmitThreadpoolWork(w);
    Sleep(300);
    say("race-gone-before");
}

static VOID CALLBACK on_stack(PTP_CALLBACK_INSTANCE i, PVOID c)
{
    ULONG_PTR low, high;
    (void)i;
    GetCurrentThreadStackLimits(&low, &high);
    printf("%s stack=0x%lx\n", (char *)c, (unsigned long)(high - low));
    fflush(stdout);
}
static void r_stack(void)
{
    static const struct { SIZE_T reserve, commit; } sizes[] = { { 0x200000, 0x2000 }, { 0x12345, 0x123 }, { 0x20000, 0x40000 }, { 0, 0 }, { 0x300000, 0 }, { 0, 0x3000 } };
    int i;
    for (i = -1; i < (int)(sizeof sizes / sizeof sizes[0]); i++) {
        TP_POOL_STACK_INFORMATION info = { 0x77, 0x77 };
        TP_CALLBACK_ENVIRON env;
        PTP_POOL p = pool_of(1);
        char *label = malloc(40);
        BOOL r;
        sprintf(label, "stack-%d", i);
        if (i >= 0) {
            info.StackReserve = sizes[i].reserve;
            info.StackCommit = sizes[i].commit;
            SetLastError(0xdead);
            r = SetThreadpoolStackInformation(p, &info);
            printf("%s-set 0x%lx 0x%lx ret=%d gle=%lu\n", label, (unsigned long)info.StackReserve, (unsigned long)info.StackCommit, r, r ? 0 : GetLastError());
        }
        info.StackReserve = info.StackCommit = 0x77;
        SetLastError(0xdead);
        r = QueryThreadpoolStackInformation(p, &info);
        printf("%s-query ret=%d gle=%lu reserve=0x%lx commit=0x%lx\n", label, r, r ? 0 : GetLastError(), (unsigned long)info.StackReserve, (unsigned long)info.StackCommit);
        InitializeThreadpoolEnvironment(&env);
        SetThreadpoolCallbackPool(&env, p);
        TrySubmitThreadpoolCallback(on_stack, label, &env);
        Sleep(200);
    }
    TRY("stack-query-null", SetLastError(0xdead); i = QueryThreadpoolStackInformation(pool_of(1), NULL); printf("stack-query-null ret=%d gle=%lu\n", i, GetLastError());)
    TRY("stack-set-null", SetLastError(0xdead); i = SetThreadpoolStackInformation(pool_of(1), NULL); printf("stack-set-null ret=%d gle=%lu\n", i, GetLastError());)
}

/* More of CloseThreadpool: on what its callbacks still to come wait. */
static void call_wait_work(void *w, void *cancel) { WaitForThreadpoolWorkCallbacks(w, cancel != NULL); }
static void r_close_more(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_POOL p = pool_of(1);
    PTP_WORK hold, a;
    PTP_TIMER t;
    struct aside s;
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    hold = CreateThreadpoolWork(on_work, "H", &env);
    a = CreateThreadpoolWork(on_work, "a", &env);
    ResetEvent(gate);
    SubmitThreadpoolWork(hold);
    SubmitThreadpoolWork(a);
    Sleep(200);
    CloseThreadpool(p);
    SetEvent(gate);
    Sleep(200);
    aside(&s, call_wait_work, a, NULL);
    say("close-wait-queued");
    WaitForThreadpoolWorkCallbacks(a, TRUE);
    note("cancelled");
    aside_end(&s);
    say("close-wait-queued-cancelled");
    /* Callbacks nothing holds up, and a timer not yet due. */
    p = pool_of(0);
    SetThreadpoolCallbackPool(&env, p);
    a = CreateThreadpoolWork(on_work, "a", &env);
    t = CreateThreadpoolTimer(on_timer, "t", &env);
    SetThreadpoolTimer(t, due(200), 0, 0);
    SubmitThreadpoolWork(a);
    WaitForThreadpoolWorkCallbacks(a, FALSE);
    CloseThreadpool(p);
    Sleep(500);
    say("close-timer");
    SubmitThreadpoolWork(a);
    Sleep(300);
    say("close-idle-submit");
    printf("close-simple-submit ret=%d\n", TrySubmitThreadpoolCallback(on_simple, "s", &env));
    Sleep(300);
    say("close-simple-submit");
}

/* What a periodic timer whose callbacks cannot run leaves for later. */
static void r_period(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_WORK hold;
    PTP_TIMER t;
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, pool_of(1));
    hold = CreateThreadpoolWork(on_work, "H", &env);
    ResetEvent(gate);
    SubmitThreadpoolWork(hold);
    Sleep(200);
    t = CreateThreadpoolTimer(on_timer, "t", &env);
    SetThreadpoolTimer(t, due(0), 200, 0);
    Sleep(2100);
    calls = 0;
    SetEvent(gate);
    Sleep(60);
    printf("period-held at-once=%ld\n", calls);
    printf("period-ex ret=%d\n", SetThreadpoolTimerEx(t, NULL, 0, 0));
}

/* How long a pool keeps a thread that has nothing to do. */
static void r_idle(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_POOL p = pool_of(1);
    int before = threads(), i;
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    TrySubmitThreadpoolCallback(on_simple, "a", &env);
    Sleep(500);
    printf("idle-thread there=%d\n", threads() > before);
    for (i = 0; i < 75 && threads() > before; i++) Sleep(1000);
    printf("idle-thread gone-after-ten-seconds=%d gone=%d\n", i > 10, i < 75);
    printf("idle-seconds %d\n", i);
}

/* An I/O object in a cleanup group, a read under way on it. */
static VOID CALLBACK on_io(PTP_CALLBACK_INSTANCE i, PVOID c, PVOID o, ULONG res, ULONG_PTR n, PTP_IO io)
{
    (void)i; (void)o; (void)res; (void)n; (void)io;
    body(c);
}
static void r_group_io(void)
{
    static OVERLAPPED ov;
    static char buffer[16];
    int cancel;
    for (cancel = 1; cancel >= 0; cancel--) {
        TP_CALLBACK_ENVIRON env;
        PTP_CLEANUP_GROUP g = CreateThreadpoolCleanupGroup();
        HANDLE server = CreateNamedPipeA("\\\\.\\pipe\\pool2834", PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, 0, 4, 512, 512, 0, NULL);
        HANDLE client = CreateFileA("\\\\.\\pipe\\pool2834", GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
        DWORD n;
        PTP_IO io;
        struct aside s;
        InitializeThreadpoolEnvironment(&env);
        SetThreadpoolCallbackPool(&env, pool_of(1));
        SetThreadpoolCallbackCleanupGroup(&env, g, on_cancel);
        io = CreateThreadpoolIo(server, on_io, "io", &env);
        ZeroMemory(&ov, sizeof ov);
        StartThreadpoolIo(io);
        ReadFile(server, buffer, 4, NULL, &ov);
        aside(&s, cancel ? call_members_cancel : call_members, g, NULL);
        say(cancel ? "group-io-cancel-pending" : "group-io-pending");
        WriteFile(client, "four", 4, &n, NULL);
        aside_end(&s);
        Sleep(200);
        say(cancel ? "group-io-cancel-read" : "group-io-read");
        CloseHandle(client);
        CloseHandle(server);
    }
}

static VOID CALLBACK on_exit_thread(PTP_CALLBACK_INSTANCE i, PVOID c) { (void)i; (void)c; note("x1"); ExitThread(5); }
static void r_exitthread(void)
{
    TP_CALLBACK_ENVIRON env;
    PTP_POOL p = pool_of(1);
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, p);
    TrySubmitThreadpoolCallback(on_exit_thread, NULL, &env);
    TrySubmitThreadpoolCallback(on_simple, "s", &env);
    Sleep(2000);
    say("exitthread");
}

/* ── CoGetCallContext ── */

static void context(const char *label, REFIID iid)
{
    IUnknown *u = (IUnknown *)(ULONG_PTR)0x77;
    HRESULT hr = CoGetCallContext(iid, (void **)&u);
    printf("%s hr=0x%lx out=%s\n", label, hr, u == NULL ? "null" : u == (IUnknown *)(ULONG_PTR)0x77 ? "same" : "object");
    if (SUCCEEDED(hr) && u) IUnknown_Release(u);
    fflush(stdout);
}
static const IID server_security = { 0x0000013E, 0, 0, { 0xC0, 0, 0, 0, 0, 0, 0, 0x46 } };
static const IID cancel_calls = { 0x00000029, 0, 0, { 0xC0, 0, 0, 0, 0, 0, 0, 0x46 } };
static const IID some_other = { 0x12345678, 1, 2, { 1, 2, 3, 4, 5, 6, 7, 8 } };
static void contexts(const char *label)
{
    char text[80];
    sprintf(text, "%s-security", label); context(text, &server_security);
    sprintf(text, "%s-unknown", label); context(text, &IID_IUnknown);
    sprintf(text, "%s-cancel", label); context(text, &cancel_calls);
    sprintf(text, "%s-other", label); context(text, &some_other);
}

static HRESULT STDMETHODCALLTYPE P_QI(IPersist *t, REFIID iid, void **out)
{
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IPersist)) { *out = t; return S_OK; }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE P_AddRef(IPersist *t) { (void)t; return 2; }
static ULONG STDMETHODCALLTYPE P_Release(IPersist *t) { (void)t; return 1; }
static HRESULT STDMETHODCALLTYPE P_GetClassID(IPersist *t, CLSID *c)
{
    IServerSecurity *s = NULL;
    (void)t;
    memset(c, 0, sizeof *c);
    contexts("in-call");
    if (SUCCEEDED(CoGetCallContext(&server_security, (void **)&s)) && s) {
        DWORD a = 0x77, z = 0x77, l = 0x77, k = 0x77;
        HRESULT hr = IServerSecurity_QueryBlanket(s, &a, &z, NULL, &l, NULL, NULL, &k);
        printf("in-call-blanket hr=0x%lx authn=%lu authz=%lu level=%lu caps=%lu\n", hr, a, z, l, k);
        printf("in-call-impersonating %d\n", IServerSecurity_IsImpersonating(s));
        hr = IServerSecurity_ImpersonateClient(s);
        printf("in-call-impersonate hr=0x%lx is=%d\n", hr, IServerSecurity_IsImpersonating(s));
        hr = IServerSecurity_RevertToSelf(s);
        printf("in-call-revert hr=0x%lx is=%d\n", hr, IServerSecurity_IsImpersonating(s));
        IServerSecurity_Release(s);
    }
    return S_OK;
}
static IPersistVtbl vtbl = { P_QI, P_AddRef, P_Release, P_GetClassID };
static IPersist object = { &vtbl };
static IStream *stream;
static HANDLE ready;
static DWORD WINAPI apartment(void *p)
{
    MSG msg;
    (void)p;
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    CoMarshalInterThreadInterfaceInStream(&IID_IPersist, (IUnknown *)&object, &stream);
    SetEvent(ready);
    while (GetMessageW(&msg, NULL, 0, 0)) DispatchMessageW(&msg);
    CoUninitialize();
    return 0;
}
static void r_context(void)
{
    IPersist *proxy = NULL;
    CLSID c;
    DWORD id;
    HRESULT hr;
    HANDLE thread;
    contexts("no-com");
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    contexts("sta");
    TRY("sta-null-out", hr = CoGetCallContext(&server_security, NULL); printf("sta-null-out hr=0x%lx\n", hr);)
    IPersist_GetClassID(&object, &c);   /* called straight: no call context */
    CoUninitialize();
    CoInitializeEx(NULL, COINIT_MULTITHREADED);
    contexts("mta");
    TRY("mta-null-out", hr = CoGetCallContext(&server_security, NULL); printf("mta-null-out hr=0x%lx\n", hr);)
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    thread = CreateThread(NULL, 0, apartment, NULL, 0, &id);
    WaitForSingleObject(ready, 5000);
    hr = CoGetInterfaceAndReleaseStream(stream, &IID_IPersist, (void **)&proxy);
    printf("proxy hr=0x%lx other=%d\n", hr, proxy != &object);
    if (SUCCEEDED(hr)) {
        hr = IPersist_GetClassID(proxy, &c);
        printf("proxy-call hr=0x%lx\n", hr);
        IPersist_Release(proxy);
    }
    contexts("mta-after");
    PostThreadMessageW(id, WM_QUIT, 0, 0);
    WaitForSingleObject(thread, 3000);
}

static const struct { const char *name; void (*run)(void); } rounds[] = {
    { "make", r_make }, { "limits", r_limits }, { "zero", r_zero }, { "minimum", r_minimum }, { "close-more", r_close_more },
    { "period", r_period }, { "idle", r_idle }, { "group-io", r_group_io }, { "serial", r_serial }, { "env", r_env }, { "timerex", r_timerex },
    { "waitex", r_waitex }, { "close", r_close }, { "group-cancel", r_group_cancel }, { "group-finish", r_group_finish },
    { "group-more", r_group_more }, { "race", r_race }, { "stack", r_stack }, { "exitthread", r_exitthread }, { "context", r_context },
};

int main(int argc, char **argv)
{
    int i;
    InitializeCriticalSection(&lock);
    gate = CreateEventW(NULL, TRUE, FALSE, NULL);
    main_thread = GetCurrentThreadId();
    for (i = 0; i < (int)(sizeof rounds / sizeof rounds[0]); i++)
        if (argc > 1 && !strcmp(argv[1], rounds[i].name))
            rounds[i].run();
    fflush(stdout);
    ExitProcess(0);
}
