/* condwake2003: which thread a single wake of a condition variable is for
 * (#2003). GIMP 3's paint thread and its first thread sleep on the same
 * condition variable: the first thread queues the end of a stroke, wakes
 * one thread, still holding the lock, and then sleeps on that variable
 * itself for 10 ms at a time until the paint thread is done.
 *
 * cl /nologo /W3 condwake2003.c synchronization.lib
 *
 * Every case is run ROUNDS times and prints how often each sleep returned
 * TRUE (woken). "other" is a second thread known to be asleep: it says so
 * with the lock held, which only its sleep gives up. */
#include <windows.h>
#include <stdio.h>

#define ROUNDS 100

static CONDITION_VARIABLE cv;
static SRWLOCK lock = SRWLOCK_INIT;
static CRITICAL_SECTION section;
static int use_section, asleep;
static volatile LONG word;

static void take(void) { if (use_section) EnterCriticalSection(&section); else AcquireSRWLockExclusive(&lock); }
static void give(void) { if (use_section) LeaveCriticalSection(&section); else ReleaseSRWLockExclusive(&lock); }
static BOOL nap(DWORD ms) { return use_section ? SleepConditionVariableCS(&cv, &section, ms) : SleepConditionVariableSRW(&cv, &lock, ms, 0); }

static DWORD WINAPI other(void *unused)
{
    BOOL woken;
    (void)unused;
    take();
    asleep++;
    woken = nap(1000);
    give();
    return woken;
}

/* `n` threads asleep on the variable, the lock held. */
static void start(HANDLE *threads, int n)
{
    int i, now = 0;
    InitializeConditionVariable(&cv);
    asleep = 0;
    for (i = 0; i < n; i++)
        threads[i] = CreateThread(NULL, 0, other, NULL, 0, NULL);
    for (;;) {
        take();
        now = asleep;
        if (now == n)
            return;
        give();
        Sleep(0);
    }
}

static int finish(HANDLE *threads, int n)
{
    int i, woken = 0;
    for (i = 0; i < n; i++) {
        DWORD code = 0;
        WaitForSingleObject(threads[i], INFINITE);
        GetExitCodeThread(threads[i], &code);
        CloseHandle(threads[i]);
        woken += code != 0;
    }
    return woken;
}

static void run(const char *kind)
{
    HANDLE threads[2];
    int i, own, others;

    for (i = own = 0; i < ROUNDS; i++) {
        InitializeConditionVariable(&cv);
        take();
        WakeConditionVariable(&cv);
        own += nap(10) != 0;
        give();
    }
    printf("%s a wake nobody waits for, then a sleep: woken %d of %d\n", kind, own, ROUNDS);

    for (i = own = others = 0; i < ROUNDS; i++) {
        start(threads, 1);
        WakeConditionVariable(&cv);
        own += nap(10) != 0;
        give();
        others += finish(threads, 1);
    }
    printf("%s one asleep, a wake, then the waker sleeps: the waker woken %d, the other %d of %d\n", kind, own, others, ROUNDS);

    for (i = own = others = 0; i < ROUNDS; i++) {
        start(threads, 1);
        WakeConditionVariable(&cv);
        WakeConditionVariable(&cv);
        own += nap(10) != 0;
        give();
        others += finish(threads, 1);
    }
    printf("%s one asleep, two wakes, then the waker sleeps: the waker woken %d, the other %d of %d\n", kind, own, others, ROUNDS);

    for (i = own = others = 0; i < ROUNDS; i++) {
        start(threads, 2);
        WakeConditionVariable(&cv);
        WakeConditionVariable(&cv);
        own += nap(10) != 0;
        give();
        others += finish(threads, 2);
    }
    printf("%s two asleep, two wakes, then the waker sleeps: the waker woken %d, the others %d of %d\n", kind, own, others, 2 * ROUNDS);
}

int main(void)
{
    int i, own;
    LONG same = 0;
    InitializeCriticalSection(&section);
    run("SRW");
    use_section = 1;
    run("CS");
    for (i = own = 0; i < ROUNDS; i++) {
        WakeByAddressSingle((void *)&word);
        own += WaitOnAddress(&word, &same, sizeof same, 10) != 0;
    }
    printf("address a wake nobody waits for, then a wait: woken %d of %d\n", own, ROUNDS);
    return 0;
}
