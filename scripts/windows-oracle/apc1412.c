/* What an alertable wait does with queued APCs and thread alerts, and
 * how long an absolute (positive) timeout waits, measured for #1412.
 *
 * For each CASE, each CALL and alertable A (0 or 1), one line:
 *
 *   CASE CALL aA: ret 0xRESULT apcs N fast|slow test 0xT after M left L
 *
 * CALL is nwfso (NtWaitForSingleObject, the NTSTATUS), nwfmo-any /
 * nwfmo-all (NtWaitForMultipleObjects of the one handle), ndelay
 * (NtDelayExecution), wfsoex (WaitForSingleObjectEx), wfmoex-any /
 * wfmoex-all (WaitForMultipleObjectsEx of the one handle), sleepex
 * (SleepEx). The handle is a manual-reset event, not signalled unless the
 * case says `set`. apcs is how many APC routines ran during the call;
 * fast means the call returned within 500 ms (the timeouts are 1000 ms
 * unless the case says zero); test is what NtTestAlert returned right
 * after (it ends a kept alert), after how many more APCs had then run;
 * left is how many more ran in a SleepEx(0, TRUE) after that.
 *
 * CASEs: none (nothing queued), apc (one QueueUserAPC before the call),
 * ntapc (one NtQueueApcThread before), apc3 (three QueueUserAPC before),
 * apc-during (another thread queues one 100 ms into the call),
 * alert (NtAlertThread of the own thread before), alert-during (another
 * thread alerts it 100 ms in), set-apc (event signalled and an APC
 * queued), set-alert (signalled and alerted), zero-apc (an APC queued,
 * timeout 0), zero-alert (alerted, timeout 0), apc-alert (an APC queued
 * and alerted).
 *
 * Then `kept CALL: first 0xR1 second 0xR2`: NtAlertThread, the call not
 * alertable (0 ms), then the call alertable (0 ms).
 *
 * Then the absolute timeouts, `abs-past CALL: ret 0xR fast|slow` (a
 * system time 1 s gone) and `abs-300 CALL: ret 0xR early|ontime|late`
 * (300 ms ahead: early under 250 ms, late over 2000 ms), for the Nt calls.
 *
 * cl /nologo /W3 /MT apc1412.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef LONG (NTAPI *ntwfso_fn)(HANDLE, BOOLEAN, PLARGE_INTEGER);
typedef LONG (NTAPI *ntwfmo_fn)(ULONG, HANDLE *, int, BOOLEAN, PLARGE_INTEGER);
typedef LONG (NTAPI *ntdelay_fn)(BOOLEAN, PLARGE_INTEGER);
typedef LONG (NTAPI *ntalert_fn)(HANDLE);
typedef LONG (NTAPI *nttest_fn)(void);
typedef void (NTAPI *ntapc_routine)(PVOID, PVOID, PVOID);
typedef LONG (NTAPI *ntqueue_fn)(HANDLE, ntapc_routine, PVOID, PVOID, PVOID);

static ntwfso_fn ntwfso;
static ntwfmo_fn ntwfmo;
static ntdelay_fn ntdelay;
static ntalert_fn ntalert;
static nttest_fn nttest;
static ntqueue_fn ntqueue;

static HANDLE self;  /* a real handle to the main thread */
static HANDLE event; /* manual reset */
static volatile LONG ran;

static const char *calls[] = {
    "nwfso", "nwfmo-any", "nwfmo-all", "ndelay",
    "wfsoex", "wfmoex-any", "wfmoex-all", "sleepex",
};
#define NCALLS 8
#define NT_CALLS 4

static void CALLBACK user_apc(ULONG_PTR p) {
    (void)p;
    InterlockedIncrement(&ran);
}

static void NTAPI nt_apc(PVOID a, PVOID b, PVOID c) {
    (void)a; (void)b; (void)c;
    InterlockedIncrement(&ran);
}

/* timeout: ms (relative), or the LARGE_INTEGER itself when abs != NULL. */
static DWORD do_call(int call, int alertable, DWORD ms, LARGE_INTEGER *abs) {
    LARGE_INTEGER t;
    HANDLE hs[1];
    hs[0] = event;
    if (abs) t = *abs;
    else t.QuadPart = -(LONGLONG)ms * 10000;
    switch (call) {
    case 0: return (DWORD)ntwfso(event, (BOOLEAN)alertable, &t);
    case 1: return (DWORD)ntwfmo(1, hs, 1, (BOOLEAN)alertable, &t);
    case 2: return (DWORD)ntwfmo(1, hs, 0, (BOOLEAN)alertable, &t);
    case 3: return (DWORD)ntdelay((BOOLEAN)alertable, &t);
    case 4: return WaitForSingleObjectEx(event, ms, alertable);
    case 5: return WaitForMultipleObjectsEx(1, hs, FALSE, ms, alertable);
    case 6: return WaitForMultipleObjectsEx(1, hs, TRUE, ms, alertable);
    default: return SleepEx(ms, alertable);
    }
}

static DWORD WINAPI later(LPVOID p) {
    Sleep(100);
    if (p) ntalert(self);
    else QueueUserAPC(user_apc, self, 0);
    return 0;
}

static void drain(void) {
    nttest();
    while (SleepEx(0, TRUE) == WAIT_IO_COMPLETION) {}
    ResetEvent(event);
    ran = 0;
}

static void one(const char *name, int call, int alertable) {
    int set = !strncmp(name, "set-", 4);
    int zero = !strncmp(name, "zero-", 5);
    int napc = 0, alert = 0, during = 0;
    HANDLE th = NULL;
    DWORD r, t0, dt;
    LONG apcs, after, left, test;
    int i;

    if (!strcmp(name, "apc") || !strcmp(name, "set-apc") || !strcmp(name, "zero-apc") || !strcmp(name, "apc-alert")) napc = 1;
    if (!strcmp(name, "apc3")) napc = 3;
    if (!strcmp(name, "alert") || !strcmp(name, "set-alert") || !strcmp(name, "zero-alert") || !strcmp(name, "apc-alert")) alert = 1;
    if (!strcmp(name, "apc-during")) during = 1;
    if (!strcmp(name, "alert-during")) during = 2;

    drain();
    if (set) SetEvent(event);
    for (i = 0; i < napc; i++) QueueUserAPC(user_apc, self, 0);
    if (!strcmp(name, "ntapc")) ntqueue(self, nt_apc, 0, 0, 0);
    if (alert) ntalert(self);
    if (during) th = CreateThread(NULL, 0, later, (LPVOID)(ULONG_PTR)(during == 2), 0, NULL);

    t0 = GetTickCount();
    r = do_call(call, alertable, zero ? 0 : 1000, NULL);
    dt = GetTickCount() - t0;
    apcs = ran;
    if (th) { WaitForSingleObject(th, INFINITE); CloseHandle(th); }
    test = nttest();
    after = ran - apcs;
    while (SleepEx(0, TRUE) == WAIT_IO_COMPLETION) {}
    left = ran - apcs - after;
    printf("%s %s a%d: ret 0x%08lX apcs %ld %s test 0x%08lX after %ld left %ld\n",
           name, calls[call], alertable, r, apcs, dt < 500 ? "fast" : "slow",
           (DWORD)test, after, left);
}

int main(void) {
    static const char *cases[] = {
        "none", "apc", "ntapc", "apc3", "apc-during", "alert", "alert-during",
        "set-apc", "set-alert", "zero-apc", "zero-alert", "apc-alert",
    };
    HMODULE nt = GetModuleHandleA("ntdll.dll");
    int c, call, a;

    ntwfso = (ntwfso_fn)GetProcAddress(nt, "NtWaitForSingleObject");
    ntwfmo = (ntwfmo_fn)GetProcAddress(nt, "NtWaitForMultipleObjects");
    ntdelay = (ntdelay_fn)GetProcAddress(nt, "NtDelayExecution");
    ntalert = (ntalert_fn)GetProcAddress(nt, "NtAlertThread");
    nttest = (nttest_fn)GetProcAddress(nt, "NtTestAlert");
    ntqueue = (ntqueue_fn)GetProcAddress(nt, "NtQueueApcThread");
    DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &self, 0, FALSE, DUPLICATE_SAME_ACCESS);
    event = CreateEventA(NULL, TRUE, FALSE, NULL);
    printf("pointer %u\n", (unsigned)sizeof(void *));

    for (c = 0; c < (int)(sizeof cases / sizeof cases[0]); c++)
        for (call = 0; call < NCALLS; call++)
            for (a = 0; a <= 1; a++)
                one(cases[c], call, a);

    for (call = 0; call < NCALLS; call++) {
        DWORD r1, r2;
        drain();
        ntalert(self);
        r1 = do_call(call, 0, 0, NULL);
        r2 = do_call(call, 1, 0, NULL);
        printf("kept %s: first 0x%08lX second 0x%08lX\n", calls[call], r1, r2);
    }
    drain();

    for (call = 0; call < NT_CALLS; call++) {
        FILETIME ft;
        LARGE_INTEGER t;
        DWORD r, t0, dt;

        GetSystemTimeAsFileTime(&ft);
        t.LowPart = ft.dwLowDateTime;
        t.HighPart = (LONG)ft.dwHighDateTime;
        t.QuadPart -= 10000000;
        t0 = GetTickCount();
        r = do_call(call, 0, 0, &t);
        dt = GetTickCount() - t0;
        printf("abs-past %s: ret 0x%08lX %s\n", calls[call], r, dt < 500 ? "fast" : "slow");

        GetSystemTimeAsFileTime(&ft);
        t.LowPart = ft.dwLowDateTime;
        t.HighPart = (LONG)ft.dwHighDateTime;
        t.QuadPart += 3000000;
        t0 = GetTickCount();
        r = do_call(call, 0, 0, &t);
        dt = GetTickCount() - t0;
        printf("abs-300 %s: ret 0x%08lX %s\n", calls[call], r,
               dt < 250 ? "early" : dt > 2000 ? "late" : "ontime");
    }
    return 0;
}
