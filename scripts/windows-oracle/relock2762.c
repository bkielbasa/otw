/* Who gets a lock that its holder gives back and takes again at once
 * (#2762): a mutex made of an interlocked word and an auto-reset event,
 * as many programs carry one (a winner takes the word, a loser marks it
 * and waits for the event; the owner sets the event if the word was
 * marked). The holder keeps it 5 ms, gives it back, is busy with its own
 * work for GAP microseconds and takes it again; another thread asks for
 * it. How often was it given back before that thread had it?
 *
 * Each line: SETTING gap GAP = the median and the most times given back
 * over the rounds, the rounds given up (after 400), then the
 * microseconds from SetEvent's call to the waiter's return, median and
 * most. SETTING: free (the other CPUs have nothing to do) or busy (a
 * thread of the same priority spins on each CPU); boost or noboost (the
 * waiter's priority boost, SetThreadPriorityBoost). */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>

#define ROUNDS 15
#define MOST 400

static volatile LONG word;
static HANDLE event, go, done;
static volatile LONG asking, has, stop, tries;
static volatile LONGLONG set_at, woke_after[ROUNDS * MOST];
static volatile LONG woken;
static LARGE_INTEGER frequency;

static LONGLONG now_us(void)
{
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return t.QuadPart * 1000000 / frequency.QuadPart;
}

static void busy(LONGLONG us)
{
    LONGLONG until = now_us() + us;
    while (now_us() < until) YieldProcessor();
}

static void lock_it(int waiter)
{
    if (InterlockedExchange(&word, 1) == 0) return;
    while (InterlockedExchange(&word, -1) != 0) {
        WaitForSingleObject(event, INFINITE);
        if (waiter && woken < ROUNDS * MOST) woke_after[woken++] = now_us() - set_at;
    }
}

static void unlock_it(void)
{
    if (InterlockedExchange(&word, 0) < 0) {
        set_at = now_us();
        SetEvent(event);
    }
}

static DWORD WINAPI waiter(void *unused)
{
    (void)unused;
    for (;;) {
        WaitForSingleObject(go, INFINITE);
        if (stop) return 0;
        InterlockedExchange(&asking, 1);
        lock_it(1);
        InterlockedExchange(&has, 1);
        unlock_it();
        SetEvent(done);
    }
}

static volatile LONG spin;

static DWORD WINAPI spinner(void *unused)
{
    (void)unused;
    while (!spin) YieldProcessor();
    return 0;
}

static int by_size(const void *a, const void *b)
{
    LONGLONG x = *(const LONGLONG *)a, y = *(const LONGLONG *)b;
    return x < y ? -1 : x > y;
}

static void measure(const char *setting, LONGLONG gap)
{
    LONGLONG given[ROUNDS];
    int round, lost = 0;
    woken = 0;
    for (round = 0; round < ROUNDS; round++) {
        int times = 0;
        has = asking = 0;
        lock_it(0);
        SetEvent(go);
        while (!asking) SwitchToThread();
        while (!has && times < MOST) {
            busy(5000);
            unlock_it();
            times++;
            busy(gap);
            lock_it(0);
        }
        if (!has) lost++;
        unlock_it();
        WaitForSingleObject(done, INFINITE);
        given[round] = times;
    }
    qsort(given, ROUNDS, sizeof given[0], by_size);
    qsort((void *)woke_after, woken, sizeof woke_after[0], by_size);
    printf("%s gap %lld = %lld %lld %d, woken %lld %lld us\n", setting, gap, given[ROUNDS / 2], given[ROUNDS - 1], lost,
        woken ? woke_after[woken / 2] : -1, woken ? woke_after[woken - 1] : -1);
    fflush(stdout);
}

int main(void)
{
    static const LONGLONG gaps[] = { 0, 2, 5, 10, 20, 50, 200 };
    HANDLE thread, spinners[64];
    SYSTEM_INFO info;
    DWORD i;
    int boost, load;

    QueryPerformanceFrequency(&frequency);
    GetSystemInfo(&info);
    printf("cpus %lu\n", info.dwNumberOfProcessors);
    event = CreateEventW(NULL, FALSE, FALSE, NULL);
    go = CreateEventW(NULL, FALSE, FALSE, NULL);
    done = CreateEventW(NULL, FALSE, FALSE, NULL);
    thread = CreateThread(NULL, 0, waiter, NULL, 0, NULL);
    for (load = 0; load < 2; load++) {
        if (load) for (i = 0; i < info.dwNumberOfProcessors && i < 64; i++) spinners[i] = CreateThread(NULL, 0, spinner, NULL, 0, NULL);
        for (boost = 1; boost >= 0; boost--) {
            char setting[32];
            SetThreadPriorityBoost(thread, !boost);
            sprintf(setting, "%s %s", load ? "busy" : "free", boost ? "boost" : "noboost");
            for (i = 0; i < sizeof gaps / sizeof gaps[0]; i++) measure(setting, gaps[i]);
        }
    }
    spin = 1;
    stop = 1;
    SetEvent(go);
    WaitForSingleObject(thread, 5000);
    return 0;
}
