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
 * Round two (#1419), SignalObjectAndWait (sow) and
 * NtSignalAndWaitForSingleObject (ntsaw), alertable A, signalling an event
 * (ev), a mutex owned once (mx) or a semaphore of count 0, maximum 5 (sm),
 * waiting for a manual-reset event W:
 *
 *   sw CASE CALL KIND aA: ret 0xR ran N fast|slow sig S test 0xT after M left L
 *
 * CASEs as above: none, apc, alert, apc-alert, set (W signalled), set-apc,
 * set-alert, zero (timeout 0), zero-apc, zero-alert. sig is the signal
 * object's state after the call: ev 1 if signalled, mx how many times the
 * thread still owns it, sm its count. Then
 *
 *   swkept CALL: first 0xR1 second 0xR2   (alerted, not alertable, alertable)
 *   swerr CASE CALL aA: ret 0xR error E ran N sig S
 *
 * the errors: mx-unowned, sm-full (count 1 of maximum 1), thread (a thread
 * handle to signal), apc-mx-unowned (as mx-unowned with an APC queued),
 * apc-sm-full, apc-thread, same-ev, same-mx, same-sm (one handle both
 * ways), same-apc-sm (that with an APC queued).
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
typedef LONG (NTAPI *ntsaw_fn)(HANDLE, HANDLE, BOOLEAN, PLARGE_INTEGER);
typedef LONG (NTAPI *nttest_fn)(void);
typedef void (NTAPI *ntapc_routine)(PVOID, PVOID, PVOID);
typedef LONG (NTAPI *ntqueue_fn)(HANDLE, ntapc_routine, PVOID, PVOID, PVOID);

static ntwfso_fn ntwfso;
static ntwfmo_fn ntwfmo;
static ntdelay_fn ntdelay;
static ntalert_fn ntalert;
static ntsaw_fn ntsaw;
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

/* ---- round two (#1419) ---- */

static const char *kinds[] = { "ev", "mx", "sm" };

static HANDLE make_signal(int kind) {
    if (kind == 0) return CreateEventA(NULL, TRUE, FALSE, NULL);
    if (kind == 1) return CreateMutexA(NULL, TRUE, NULL);
    return CreateSemaphoreA(NULL, 0, 5, NULL);
}

static int state_of(int kind, HANDLE s) {
    int n = 0;
    if (kind == 0) return WaitForSingleObject(s, 0) == WAIT_OBJECT_0;
    if (kind == 1) {
        while (n < 10 && ReleaseMutex(s)) n++;
        return n;
    }
    while (n < 10 && WaitForSingleObject(s, 0) == WAIT_OBJECT_0) n++;
    return n;
}

static DWORD do_sw(int call, HANDLE s, HANDLE w, int alertable, DWORD ms) {
    LARGE_INTEGER t;
    if (call == 0) return SignalObjectAndWait(s, w, ms, alertable);
    t.QuadPart = -(LONGLONG)ms * 10000;
    return (DWORD)ntsaw(s, w, (BOOLEAN)alertable, &t);
}

static void sw_one(const char *name, int call, int kind, int alertable) {
    int set = !strncmp(name, "set", 3);
    int zero = !strncmp(name, "zero", 4);
    int apc = strstr(name, "apc") != NULL;
    int alert = strstr(name, "alert") != NULL;
    HANDLE s, w;
    DWORD r, t0, dt;
    LONG ran0, after, left, test;
    int sig;

    drain();
    s = make_signal(kind);
    w = CreateEventA(NULL, TRUE, set, NULL);
    if (apc) QueueUserAPC(user_apc, self, 0);
    if (alert) ntalert(self);
    t0 = GetTickCount();
    r = do_sw(call, s, w, alertable, zero ? 0 : 1000);
    dt = GetTickCount() - t0;
    ran0 = ran;
    sig = state_of(kind, s);
    test = nttest();
    after = ran - ran0;
    while (SleepEx(0, TRUE) == WAIT_IO_COMPLETION) {}
    left = ran - ran0 - after;
    printf("sw %s %s %s a%d: ret 0x%08lX ran %ld %s sig %d test 0x%08lX after %ld left %ld\n",
           name, call ? "ntsaw" : "sow", kinds[kind], alertable, r, ran0,
           dt < 500 ? "fast" : "slow", sig, (DWORD)test, after, left);
    CloseHandle(s);
    CloseHandle(w);
}

static void sw_err(const char *name, int call, int alertable) {
    const char *k = !strncmp(name, "apc-", 4) ? name + 4 : name;
    int apc = strstr(name, "apc") != NULL;
    HANDLE s, w;
    DWORD r, e, t0, dt;
    LONG ran0;
    int sig = -1, kind = 0;

    drain();
    w = CreateEventA(NULL, TRUE, FALSE, NULL);
    if (!strcmp(k, "mx-unowned")) { s = CreateMutexA(NULL, FALSE, NULL); kind = 1; }
    else if (!strcmp(k, "sm-full")) { s = CreateSemaphoreA(NULL, 1, 1, NULL); kind = 2; }
    else if (!strcmp(k, "thread")) s = self;
    else {
        kind = !strcmp(k, "same-ev") ? 0 : !strcmp(k, "same-mx") ? 1 : 2;
        s = make_signal(kind);
        w = s;
    }
    if (strstr(name, "same-apc")) apc = 1;
    if (apc) QueueUserAPC(user_apc, self, 0);
    SetLastError(0);
    t0 = GetTickCount();
    r = do_sw(call, s, w, alertable, 1000);
    e = call ? 0 : GetLastError();
    dt = GetTickCount() - t0;
    ran0 = ran;
    if (s != self) sig = state_of(kind, s);
    printf("swerr %s %s a%d: ret 0x%08lX error %lu ran %ld %s sig %d\n", name,
           call ? "ntsaw" : "sow", alertable, r, e, ran0, dt < 500 ? "fast" : "slow", sig);
    drain();
    if (s != self) CloseHandle(s);
    if (w != s) CloseHandle(w);
}

static void round_two(void) {
    static const char *cases[] = {
        "none", "apc", "alert", "apc-alert", "set", "set-apc", "set-alert",
        "zero", "zero-apc", "zero-alert",
    };
    static const char *errs[] = {
        "mx-unowned", "sm-full", "thread", "apc-mx-unowned", "apc-sm-full",
        "apc-thread", "same-ev", "same-mx", "same-sm", "same-apc-sm",
    };
    int c, call, k, a;

    for (c = 0; c < (int)(sizeof cases / sizeof cases[0]); c++)
        for (call = 0; call < 2; call++)
            for (k = 0; k < 3; k++)
                for (a = 0; a <= 1; a++)
                    sw_one(cases[c], call, k, a);
    for (call = 0; call < 2; call++) {
        HANDLE s, w;
        DWORD r1, r2;
        drain();
        s = CreateEventA(NULL, TRUE, FALSE, NULL);
        w = CreateEventA(NULL, TRUE, FALSE, NULL);
        ntalert(self);
        r1 = do_sw(call, s, w, 0, 0);
        r2 = do_sw(call, s, w, 1, 0);
        printf("swkept %s: first 0x%08lX second 0x%08lX\n", call ? "ntsaw" : "sow", r1, r2);
        CloseHandle(s);
        CloseHandle(w);
    }
    drain();
    for (c = 0; c < (int)(sizeof errs / sizeof errs[0]); c++)
        for (call = 0; call < 2; call++)
            for (a = 0; a <= 1; a++)
                sw_err(errs[c], call, a);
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
    ntsaw = (ntsaw_fn)GetProcAddress(nt, "NtSignalAndWaitForSingleObject");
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
    round_two();
    return 0;
}
