/* Whether a wake-up no thread waits for is kept for a later wait (#2525):
 * WakeByAddressSingle/All before WaitOnAddress, WakeConditionVariable and
 * WakeAllConditionVariable before SleepConditionVariableSRW/CS, more
 * single wakes than there are waiters, and a thread that comes to wait
 * after the wake meant for another.
 *
 * Each line: CASE = what the wait returned, its last error. A wait that
 * finds no kept wake runs out of its 200 ms: `0 1460`. */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>

#pragma comment(lib, "synchronization.lib")

static LONG value, other;
static CONDITION_VARIABLE condition;
static SRWLOCK srw = SRWLOCK_INIT;
static CRITICAL_SECTION section;
static volatile LONG entered, ended;

static void show(const char *what, BOOL result)
{
    DWORD error = result ? 0 : GetLastError();
    printf("%s = %d %lu\n", what, result, error);
    fflush(stdout);
}

static void address_wait(const char *what)
{
    LONG expected = value;
    show(what, WaitOnAddress(&value, &expected, sizeof value, 200));
}

static DWORD WINAPI address_waiter(void *unused)
{
    LONG expected = value;
    (void)unused;
    InterlockedIncrement(&entered);
    WaitOnAddress(&value, &expected, sizeof value, 1500);
    if (GetLastError() != ERROR_TIMEOUT) InterlockedIncrement(&ended);
    return 0;
}

static DWORD WINAPI condition_waiter(void *unused)
{
    (void)unused;
    AcquireSRWLockExclusive(&srw);
    InterlockedIncrement(&entered);
    if (SleepConditionVariableSRW(&condition, &srw, 1500, 0)) InterlockedIncrement(&ended);
    ReleaseSRWLockExclusive(&srw);
    return 0;
}

/* `threads` waiters asleep, `wakes` single wakes, then a wait of this
 * thread's, made after them. */
static void after_waiters(const char *what, int on_address, int threads, int wakes)
{
    HANDLE thread[4];
    char line[96];
    int i;

    entered = ended = 0;
    for (i = 0; i < threads; i++) {
        thread[i] = CreateThread(NULL, 0, on_address ? address_waiter : condition_waiter, NULL, 0, NULL);
        SetLastError(0);
    }
    while (entered < threads) Sleep(1);
    Sleep(300);
    for (i = 0; i < wakes; i++) {
        if (on_address) WakeByAddressSingle(&value);
        else WakeConditionVariable(&condition);
    }
    sprintf(line, "%s later", what);
    if (on_address) {
        address_wait(line);
    } else {
        AcquireSRWLockExclusive(&srw);
        show(line, SleepConditionVariableSRW(&condition, &srw, 200, 0));
        ReleaseSRWLockExclusive(&srw);
    }
    WaitForMultipleObjects(threads, thread, TRUE, INFINITE);
    printf("%s woke %ld of %d\n", what, ended, threads);
    for (i = 0; i < threads; i++) CloseHandle(thread[i]);
}

int main(void)
{
    int i;
    BOOL result;

    InitializeCriticalSection(&section);
    InitializeConditionVariable(&condition);

    address_wait("address none");
    WakeByAddressSingle(&value);
    address_wait("address single");
    address_wait("address single again");
    for (i = 0; i < 5; i++) WakeByAddressSingle(&value);
    address_wait("address five singles");
    WakeByAddressAll(&value);
    address_wait("address all");
    WakeByAddressSingle(&other);
    address_wait("address another's");

    WakeConditionVariable(&condition);
    AcquireSRWLockExclusive(&srw);
    result = SleepConditionVariableSRW(&condition, &srw, 200, 0);
    show("condition srw single", result);
    for (i = 0; i < 5; i++) WakeConditionVariable(&condition);
    result = SleepConditionVariableSRW(&condition, &srw, 200, 0);
    show("condition srw five singles", result);
    WakeAllConditionVariable(&condition);
    result = SleepConditionVariableSRW(&condition, &srw, 200, 0);
    show("condition srw all", result);
    ReleaseSRWLockExclusive(&srw);

    EnterCriticalSection(&section);
    WakeConditionVariable(&condition);
    result = SleepConditionVariableCS(&condition, &section, 200);
    show("condition cs single", result);
    LeaveCriticalSection(&section);

    after_waiters("address 1 waiter 1 wake", 1, 1, 1);
    after_waiters("address 1 waiter 4 wakes", 1, 1, 4);
    after_waiters("address 3 waiters 2 wakes", 1, 3, 2);
    after_waiters("condition 1 waiter 1 wake", 0, 1, 1);
    after_waiters("condition 1 waiter 4 wakes", 0, 1, 4);
    after_waiters("condition 3 waiters 2 wakes", 0, 3, 2);
    return 0;
}
