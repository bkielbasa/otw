/* timer3031.c: the threads timer-queue timers, thread-pool timers and
 * registered waits call back on (#3031): which, how many, what of a
 * callback's state the next one on the thread finds, the order of timers
 * due together, late periodic timers, changing and deleting them, and the
 * process's end with only the pool's threads left.
 *
 *   timer3031 ROUND       one round, in a process of its own
 *
 * cl /nologo /W3 /MT timer3031.c ole32.lib user32.lib advapi32.lib
 */
#define _WIN32_WINNT 0x0A00
#define COBJMACROS
#include <windows.h>
#include <tlhelp32.h>
#include <objbase.h>
#include <float.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MOST 64
static DWORD ids[MOST * 4];
static volatile LONG count, running, most;
static HANDLE done, gate;
static DWORD slot;

static LONG begin(void)
{
    LONG at = InterlockedIncrement(&count) - 1, now = InterlockedIncrement(&running), seen;
    while ((seen = most) < now && InterlockedCompareExchange(&most, now, seen) != seen) ;
    ids[at % (MOST * 4)] = GetCurrentThreadId();
    return at;
}

static int distinct(int n)
{
    int i, j, found = 0;
    for (i = 0; i < n; i++) {
        for (j = 0; j < i && ids[j] != ids[i]; j++) ;
        found += j == i;
    }
    return found;
}

static int threads(void)
{
    THREADENTRY32 e = { sizeof e };
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
    int n = 0;
    if (Thread32First(snap, &e))
        do n += e.th32OwnerProcessID == GetCurrentProcessId(); while (Thread32Next(snap, &e));
    CloseHandle(snap);
    return n;
}

static void CALLBACK signal_cb(void *p, BOOLEAN fired)
{
    begin();
    InterlockedDecrement(&running);
    SetEvent(done);
}

static void CALLBACK pool_cb(PTP_CALLBACK_INSTANCE i, void *p, PTP_TIMER t)
{
    signal_cb(p, TRUE);
}

static void set_pool(PTP_TIMER timer, int ms, DWORD period)
{
    LARGE_INTEGER due;
    due.QuadPart = -10000LL * ms;
    SetThreadpoolTimer(timer, (FILETIME *)&due, period, 0);
}

/* One timer after another, as LibreOffice's scheduler has them. */
static void ids_round(void)
{
    static const struct { const char *name; ULONG flags; } kinds[] = {
        { "default", 0 }, { "intimer", WT_EXECUTEINTIMERTHREAD }, { "long", WT_EXECUTELONGFUNCTION },
        { "persistent", WT_EXECUTEINPERSISTENTTHREAD }, { "io", WT_EXECUTEINIOTHREAD }, { "once", WT_EXECUTEONLYONCE },
    };
    int k, i;
    printf("ids threads before=%d\n", threads());
    for (k = 0; k < 6; k++) {
        count = 0;
        for (i = 0; i < 20; i++) {
            HANDLE timer;
            CreateTimerQueueTimer(&timer, NULL, signal_cb, NULL, 10, 0, kinds[k].flags);
            WaitForSingleObject(done, 5000);
            DeleteTimerQueueTimer(NULL, timer, INVALID_HANDLE_VALUE);
        }
        printf("ids %s calls=%ld distinct=%d threads=%d\n", kinds[k].name, count, distinct(count), threads());
    }
    count = 0;
    for (i = 0; i < 20; i++) {
        PTP_TIMER timer = CreateThreadpoolTimer(pool_cb, NULL, NULL);
        set_pool(timer, 10, 0);
        WaitForSingleObject(done, 5000);
        WaitForThreadpoolTimerCallbacks(timer, FALSE);
        CloseThreadpoolTimer(timer);
    }
    printf("ids pool calls=%ld distinct=%d threads=%d\n", count, distinct(count), threads());
    count = 0;
    for (i = 0; i < 20; i++) {
        HANDLE wait, event = CreateEventW(NULL, FALSE, TRUE, NULL);
        RegisterWaitForSingleObject(&wait, event, signal_cb, NULL, INFINITE, WT_EXECUTEONLYONCE);
        WaitForSingleObject(done, 5000);
        UnregisterWaitEx(wait, INVALID_HANDLE_VALUE);
        CloseHandle(event);
    }
    printf("ids wait calls=%ld distinct=%d threads=%d\n", count, distinct(count), threads());
    /* Many that wait at once, then none: how many threads stay. */
    {
        HANDLE all[20];
        for (i = 0; i < 20; i++)
            CreateTimerQueueTimer(&all[i], NULL, signal_cb, NULL, 60000, 0, 0);
        printf("ids 20 set, none due threads=%d\n", threads());
        for (i = 0; i < 20; i++)
            DeleteTimerQueueTimer(NULL, all[i], INVALID_HANDLE_VALUE);
    }
}

/* What a callback leaves behind, seen by the next on the same thread. */
static int dirty;
static char seen_text[400];

static void look(char *text)
{
    HANDLE token = NULL;
    WCHAR *name = NULL;
    APTTYPE type = 99;
    APTTYPEQUALIFIER q;
    HRESULT hr = CoGetApartmentType(&type, &q);
    BOOL boost = 9;
    OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &token);
    GetThreadPriorityBoost(GetCurrentThread(), &boost);
    GetThreadDescription(GetCurrentThread(), &name);
    sprintf(text, "error=%lu tls=%p priority=%d boost=%d apartment=%08lx/%d token=%d name=[%ls] locale=%04lx fp=%05x desc=%d mode=%lx",
            GetLastError(), TlsGetValue(slot), GetThreadPriority(GetCurrentThread()), boost, hr, type, token != NULL, name ? name : L"",
            GetThreadLocale(), _controlfp(0, 0) & 0xfffff, IsGUIThread(FALSE), GetThreadErrorMode());
}

static void CALLBACK state_cb(void *p, BOOLEAN fired)
{
    DWORD error = GetLastError();
    int n = begin();
    SetLastError(error);
    if (n > 0 && ids[n] == ids[0]) {
        look(seen_text);
    } else if (n == 0) {
        look(seen_text);
        printf("state fresh %s\n", seen_text);
        seen_text[0] = 0;
        switch (dirty) {
        case 0: SetLastError(1234); break;
        case 1: TlsSetValue(slot, (void *)0x55); break;
        case 2: SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST); break;
        case 3: SetThreadPriorityBoost(GetCurrentThread(), TRUE); break;
        case 4: CoInitializeEx(NULL, COINIT_APARTMENTTHREADED); break;
        case 5: CoInitializeEx(NULL, COINIT_MULTITHREADED); break;
        case 6: SetThreadDescription(GetCurrentThread(), L"mine"); break;
        case 7: SetThreadLocale(0x0415); break;
        case 8: _controlfp(_PC_24 | _RC_CHOP | 0, _MCW_RC); break;
        case 9: SetThreadErrorMode(SEM_FAILCRITICALERRORS, NULL); break;
        case 10: { MSG m; PeekMessageW(&m, NULL, 0, 0, PM_NOREMOVE); break; }
        case 11: CreateMutexW(NULL, TRUE, L"mutex3031"); break;
        case 12: ImpersonateSelf(SecurityImpersonation); break;
        }
    }
    InterlockedDecrement(&running);
    SetEvent(done);
}

static void state_round(int what)
{
    int i;
    dirty = what;
    slot = TlsAlloc();
    for (i = 0; i < 20 && !seen_text[0]; i++) {
        HANDLE timer;
        CreateTimerQueueTimer(&timer, NULL, state_cb, NULL, 10, 0, 0);
        WaitForSingleObject(done, 5000);
        DeleteTimerQueueTimer(NULL, timer, INVALID_HANDLE_VALUE);
    }
    printf("state after %d %s\n", what, seen_text);
    if (what == 11) {
        HANDLE m = OpenMutexW(SYNCHRONIZE, FALSE, L"mutex3031");
        printf("state mutex wait=%lx\n", WaitForSingleObject(m, 100));
    }
}

/* Timers due together. */
static volatile LONG placed;
static int order[MOST];
static void CALLBACK order_cb(void *p, BOOLEAN fired)
{
    begin();
    order[InterlockedIncrement(&placed) - 1] = (int)(INT_PTR)p;
    InterlockedDecrement(&running);
    if (placed == 8) SetEvent(done);
}

static void order_round(void)
{
    static const ULONG flags[] = { 0, WT_EXECUTEINTIMERTHREAD };
    int f, i, backwards, again;
    for (f = 0; f < 2; f++)
        for (backwards = 0; backwards < 2; backwards++) {
            int ordered = 0, together = 0, one = 0;
            char last[80] = "";
            for (again = 0; again < 20; again++) {
                HANDLE timers[8];
                int in_order = 1;
                count = most = placed = 0;
                for (i = 0; i < 8; i++)
                    CreateTimerQueueTimer(&timers[i], NULL, order_cb, (void *)(INT_PTR)i, backwards ? 90 - 10 * i : 50, 0, flags[f]);
                WaitForSingleObject(done, 5000);
                for (i = 0; i < 8; i++)
                    DeleteTimerQueueTimer(NULL, timers[i], INVALID_HANDLE_VALUE);
                last[0] = 0;
                for (i = 0; i < 8; i++) {
                    in_order &= order[i] == (backwards ? 7 - i : i);
                    sprintf(last + strlen(last), "%d", order[i]);
                }
                ordered += in_order;
                together += most > 1;
                one += distinct(8) == 1;
            }
            printf("order flags=%lx backwards=%d in-order=%d/20 together=%d/20 one-thread=%d/20 last=%s\n", flags[f], backwards, ordered, together, one, last);
        }
}

/* A period shorter than its callback. */
static void CALLBACK late_cb(void *p, BOOLEAN fired)
{
    begin();
    Sleep(100);
    InterlockedDecrement(&running);
}
static void CALLBACK late_pool(PTP_CALLBACK_INSTANCE i, void *p, PTP_TIMER t)
{
    late_cb(p, TRUE);
}

static void late_round(void)
{
    static const ULONG flags[] = { 0, WT_EXECUTEINTIMERTHREAD, WT_EXECUTELONGFUNCTION };
    HANDLE timer;
    PTP_TIMER pool;
    int f;
    for (f = 0; f < 3; f++) {
        count = most = 0;
        CreateTimerQueueTimer(&timer, NULL, late_cb, NULL, 0, 20, flags[f]);
        Sleep(1000);
        printf("late flags=%lx about=%ld most-at-once=%ld", flags[f], count, most);
        DeleteTimerQueueTimer(NULL, timer, INVALID_HANDLE_VALUE);
        printf(" running-after-delete=%ld\n", running);
    }
    count = most = 0;
    pool = CreateThreadpoolTimer(late_pool, NULL, NULL);
    set_pool(pool, 0, 20);
    Sleep(1000);
    printf("late pool about=%ld most-at-once=%ld", count, most);
    SetThreadpoolTimer(pool, NULL, 0, 0);
    WaitForThreadpoolTimerCallbacks(pool, TRUE);
    printf(" running-after-wait=%ld\n", running);
}

/* Changing and deleting: what the calls say. */
static HANDLE the_timer, the_event;
static HANDLE with;
static void CALLBACK gate_cb(void *p, BOOLEAN fired)
{
    begin();
    SetEvent(done);
    WaitForSingleObject(gate, 5000);
    InterlockedDecrement(&running);
}
static void CALLBACK self_cb(void *p, BOOLEAN fired)
{
    BOOL ok;
    begin();
    WaitForSingleObject(gate, 5000);
    SetLastError(0);
    ok = DeleteTimerQueueTimer(NULL, the_timer, with);
    printf("delete inside with=%s ok=%d error=%lu event=%lx\n", (char *)p, ok, GetLastError(), WaitForSingleObject(the_event, 0));
    InterlockedDecrement(&running);
    SetEvent(done);
}

static void change_round(void)
{
    static const char *names[] = { "null", "event", "invalid" };
    BOOL ok;
    int i;
    CreateTimerQueueTimer(&the_timer, NULL, signal_cb, NULL, 0, 0, 0);
    WaitForSingleObject(done, 5000);
    Sleep(100);
    SetLastError(0);
    ok = ChangeTimerQueueTimer(NULL, the_timer, 10, 0);
    printf("change fired one-shot ok=%d error=%lu", ok, GetLastError());
    printf(" fires=%d", WaitForSingleObject(done, 500) == 0);
    ok = ChangeTimerQueueTimer(NULL, the_timer, 10, 10);
    printf(" with-period ok=%d fires=%d\n", ok, WaitForSingleObject(done, 500) == 0);
    SetLastError(0);
    ok = DeleteTimerQueueTimer(NULL, the_timer, NULL);
    printf("delete fired with=null ok=%d error=%lu\n", ok, GetLastError());
    ResetEvent(done);
    for (i = 0; i < 3; i++) {
        the_event = CreateEventW(NULL, TRUE, FALSE, NULL);
        with = i == 0 ? NULL : i == 1 ? the_event : INVALID_HANDLE_VALUE;
        /* one that has fired */
        CreateTimerQueueTimer(&the_timer, NULL, signal_cb, NULL, 0, 0, 0);
        WaitForSingleObject(done, 5000);
        Sleep(100);
        SetLastError(0);
        ok = DeleteTimerQueueTimer(NULL, the_timer, with);
        printf("delete fired with=%s ok=%d error=%lu event=%lx\n", names[i], ok, GetLastError(), WaitForSingleObject(the_event, 0));
        ResetEvent(the_event);
        /* one that waits */
        CreateTimerQueueTimer(&the_timer, NULL, signal_cb, NULL, 60000, 0, 0);
        SetLastError(0);
        ok = DeleteTimerQueueTimer(NULL, the_timer, with);
        printf("delete waiting with=%s ok=%d error=%lu event=%lx\n", names[i], ok, GetLastError(), WaitForSingleObject(the_event, 100));
        ResetEvent(the_event);
        /* one under way (not with INVALID_HANDLE_VALUE: it would wait) */
        if (i < 2) {
            ResetEvent(gate);
            CreateTimerQueueTimer(&the_timer, NULL, gate_cb, NULL, 0, 0, 0);
            WaitForSingleObject(done, 5000);
            SetLastError(0);
            ok = DeleteTimerQueueTimer(NULL, the_timer, with);
            printf("delete running with=%s ok=%d error=%lu event=%lx", names[i], ok, GetLastError(), WaitForSingleObject(the_event, 100));
            SetEvent(gate);
            printf(" then=%lx\n", WaitForSingleObject(the_event, 200));
            ResetEvent(the_event);
        }
    }
    for (i = 0; i < 3; i++) {
        ResetEvent(the_event);
        ResetEvent(gate);
        with = i == 0 ? NULL : i == 1 ? the_event : INVALID_HANDLE_VALUE;
        CreateTimerQueueTimer(&the_timer, NULL, self_cb, (void *)names[i], 0, 0, 0);
        SetEvent(gate);
        printf("delete inside with=%s came-back=%d", names[i], WaitForSingleObject(done, 2000) == 0);
        printf(" event-after=%lx\n", WaitForSingleObject(the_event, 200));
        fflush(stdout);
    }
}

static void queue_round(void)
{
    int i;
    for (i = 0; i < 2; i++) {
        HANDLE queue = CreateTimerQueue(), a, b, event = CreateEventW(NULL, TRUE, FALSE, NULL);
        BOOL ok;
        ResetEvent(gate);
        CreateTimerQueueTimer(&a, queue, gate_cb, NULL, 0, 0, 0);
        CreateTimerQueueTimer(&b, queue, signal_cb, NULL, 60000, 0, 0);
        WaitForSingleObject(done, 5000);
        SetLastError(0);
        ok = DeleteTimerQueueEx(queue, i ? event : NULL);
        printf("queue running with=%s ok=%d error=%lu event=%lx", i ? "event" : "null", ok, GetLastError(), WaitForSingleObject(event, 100));
        SetEvent(gate);
        printf(" then=%lx\n", WaitForSingleObject(event, 300));
    }
}

/* How long the threads stay, each half second. */
static void idle_round(void)
{
    HANDLE timers[6];
    int i, last = -1;
    DWORD start;
    printf("idle before=%d\n", threads());
    for (i = 0; i < 6; i++)
        CreateTimerQueueTimer(&timers[i], NULL, late_cb, NULL, 0, 0, 0);
    Sleep(50);
    printf("idle in callbacks=%d\n", threads());
    Sleep(1000);
    for (i = 0; i < 6; i++)
        DeleteTimerQueueTimer(NULL, timers[i], INVALID_HANDLE_VALUE);
    start = GetTickCount();
    while (GetTickCount() - start < 50000) {
        int now = threads();
        if (now != last)
            printf("idle at=%lu threads=%d\n", (GetTickCount() - start) / 1000, now);
        last = now;
        Sleep(500);
    }
}

/* The first thread ends; only the pool's are left. */
static void leave_round(int timers)
{
    HANDLE timer;
    if (timers) {
        CreateTimerQueueTimer(&timer, NULL, signal_cb, NULL, 0, 0, 0);
        WaitForSingleObject(done, 5000);
        if (timers == 1) DeleteTimerQueueTimer(NULL, timer, INVALID_HANDLE_VALUE);
    }
    fflush(stdout);
    ExitThread(5);
}

static void parent(const char *round)
{
    char line[MAX_PATH + 40], me[MAX_PATH];
    STARTUPINFOA si = { sizeof si };
    PROCESS_INFORMATION pi;
    DWORD start = GetTickCount(), code = 0, waited;
    GetModuleFileNameA(NULL, me, MAX_PATH);
    sprintf(line, "\"%s\" %s", me, round);
    CreateProcessA(me, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi);
    waited = WaitForSingleObject(pi.hProcess, 70000);
    GetExitCodeProcess(pi.hProcess, &code);
    printf("%s wait=%lx seconds=%lu code=%lu\n", round, waited, (GetTickCount() - start) / 1000, code);
    if (waited) TerminateProcess(pi.hProcess, 1);
}

int main(int argc, char **argv)
{
    const char *round = argc > 1 ? argv[1] : "";
    done = CreateEventW(NULL, FALSE, FALSE, NULL);
    gate = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!strcmp(round, "ids")) ids_round();
    else if (!strncmp(round, "state", 5)) state_round(atoi(round + 5));
    else if (!strcmp(round, "order")) order_round();
    else if (!strcmp(round, "late")) late_round();
    else if (!strcmp(round, "change")) change_round();
    else if (!strcmp(round, "queue")) queue_round();
    else if (!strcmp(round, "idle")) idle_round();
    else if (!strcmp(round, "exits")) { parent("leave0"); parent("leave1"); parent("leave2"); }
    else if (!strncmp(round, "leave", 5)) leave_round(atoi(round + 5));
    fflush(stdout);
    TerminateProcess(GetCurrentProcess(), 0);
    return 0;
}
