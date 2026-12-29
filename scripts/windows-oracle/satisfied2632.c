/* Who ends a wait, and when (#2632): what is signalled and at once
 * unsignalled, taken again or signalled once more by the same thread, with
 * others waiting for it. Events, semaphores, mutexes, waitable timers, a
 * thread's and a process's end; waits for any and for all, alertable, with
 * messages, of a suspended thread, of another process. (PulseEvent, and
 * SetEvent with ResetEvent alone, are in pulse2536.c.)
 *
 * Each line: CASE = what each waiter's wait returned, in the order they
 * began to wait (258: its time ran out, so it was not released) and what
 * the calls named returned, then `|` and the states left (a look takes
 * what it finds), then how many of the rounds said so. A case whose rounds
 * differ has a line for each answer. */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define ROUNDS 10
#define LIMIT 500

enum { PLAIN, ALERTABLE, MESSAGES };

typedef struct {
    HANDLE on[2];
    DWORD count;
    BOOL all;
    int kind;
    DWORD result;
    volatile LONG begun;
    HANDLE thread;
    DWORD id;
} WAITER;

static WAITER waiters[4];
static int started;
static HANDLE a, b;
static char answer[256];
static char child_name[64];

/* A mutex a wait gave is kept for a while, so that who else wants it
 * finds it taken. */
static void let_go(HANDLE h)
{
    typedef LONG (NTAPI *QUERY)(HANDLE, int, void *, ULONG, ULONG *);
    static QUERY query;
    struct { LONG count; BOOLEAN mine, abandoned; } basic;
    if (!query) query = (QUERY)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryMutant");
    if (query(h, 0, &basic, sizeof basic, NULL) != 0 || !basic.mine) return;
    Sleep(60);
    ReleaseMutex(h);
}

static DWORD WINAPI waiter(void *p)
{
    WAITER *w = p;
    MSG msg;
    DWORD i;

    if (w->kind == MESSAGES) PeekMessageW(&msg, NULL, 0, 0, PM_NOREMOVE);
    InterlockedIncrement(&w->begun);
    if (w->kind == MESSAGES)
        w->result = MsgWaitForMultipleObjectsEx(w->count, w->on, LIMIT, QS_ALLINPUT, (w->all ? MWMO_WAITALL : 0) | MWMO_INPUTAVAILABLE);
    else if (w->count == 1)
        w->result = WaitForSingleObjectEx(w->on[0], LIMIT, w->kind == ALERTABLE);
    else
        w->result = WaitForMultipleObjectsEx(w->count, w->on, w->all, LIMIT, w->kind == ALERTABLE);
    for (i = 0; i < w->count; i++) let_go(w->on[i]);
    return 0;
}

static WAITER *start(DWORD count, HANDLE first, HANDLE second, BOOL all, int kind)
{
    WAITER *w = &waiters[started++];
    memset(w, 0, sizeof *w);
    w->count = count;
    w->on[0] = first;
    w->on[1] = second;
    w->all = all;
    w->kind = kind;
    w->thread = CreateThread(NULL, 0, waiter, w, 0, &w->id);
    while (!w->begun) Sleep(1);
    Sleep(30);
    return w;
}

static WAITER *one(HANDLE h) { return start(1, h, NULL, FALSE, PLAIN); }
static WAITER *any(void) { return start(2, a, b, FALSE, PLAIN); }
static WAITER *all(void) { return start(2, a, b, TRUE, PLAIN); }

static void say(const char *format, unsigned long value) { sprintf(answer + strlen(answer), format, value); }
static int state(HANDLE h) { return WaitForSingleObject(h, 0) == WAIT_OBJECT_0; }
/* The calling thread wants it too, at once. */
static void take(HANDLE h) { say("took %lu ", WaitForSingleObject(h, 0)); }

static void release(HANDLE h, LONG count)
{
    LONG before = -1;
    BOOL ok = ReleaseSemaphore(h, count, &before);
    say("released %lu ", ok);
    if (ok) say("from %lu ", before);
}

static void events(BOOL manual_a, BOOL manual_b)
{
    a = CreateEventW(NULL, manual_a, FALSE, NULL);
    b = CreateEventW(NULL, manual_b, FALSE, NULL);
}
static void with(HANDLE object) { a = CreateEventW(NULL, TRUE, FALSE, NULL); b = object; }
static void semaphore(LONG most) { with(CreateSemaphoreW(NULL, 0, most, NULL)); }
static void mutex(void) { with(CreateMutexW(NULL, TRUE, NULL)); }
static void timer(BOOL manual) { with(CreateWaitableTimerW(NULL, manual, NULL)); }
static void set_timer(HANDLE h, LONGLONG ms) { LARGE_INTEGER due; due.QuadPart = -ms * 10000; SetWaitableTimer(h, &due, 0, NULL, NULL, FALSE); }

static void finish(void)
{
    int i;
    for (i = 0; i < started; i++) {
        WaitForSingleObject(waiters[i].thread, INFINITE);
        CloseHandle(waiters[i].thread);
        say("%lu ", waiters[i].result);
    }
    started = 0;
    say("| a%lu", state(a));
    say(" b%lu", state(b));
    CloseHandle(a);
    CloseHandle(b);
}

static void CALLBACK routine(ULONG_PTR unused) { (void)unused; }

/* ---- events ---- */
static void auto_set_twice(void) { events(TRUE, FALSE); one(b); one(b); SetEvent(b); SetEvent(b); finish(); }
static void auto_set_twice_three(void) { events(TRUE, FALSE); one(b); one(b); one(b); SetEvent(b); SetEvent(b); finish(); }
static void auto_set_twice_one(void) { events(TRUE, FALSE); one(b); SetEvent(b); SetEvent(b); finish(); }
static void auto_set_take(void) { events(TRUE, FALSE); one(b); SetEvent(b); take(b); finish(); }
static void auto_signal_and_wait(void) { events(TRUE, FALSE); one(b); say("own %lu ", SignalObjectAndWait(b, b, 0, FALSE)); finish(); }
static void any_second_then_first(void) { events(FALSE, FALSE); any(); SetEvent(b); SetEvent(a); finish(); }
static void any_first_then_second(void) { events(FALSE, FALSE); any(); SetEvent(a); SetEvent(b); finish(); }
static void any_set_reset(void) { events(TRUE, TRUE); any(); SetEvent(b); ResetEvent(b); finish(); }
static void any_then_next_one(void) { events(FALSE, FALSE); any(); one(b); SetEvent(a); SetEvent(b); finish(); }
static void all_set_reset(void) { events(TRUE, TRUE); all(); SetEvent(a); SetEvent(b); ResetEvent(a); ResetEvent(b); finish(); }
static void all_never_both(void) { events(TRUE, TRUE); all(); SetEvent(a); ResetEvent(a); SetEvent(b); finish(); }
static void all_auto_take(void) { events(FALSE, FALSE); all(); SetEvent(a); SetEvent(b); take(a); take(b); finish(); }
static void all_passed_over(void) { events(TRUE, FALSE); all(); one(b); SetEvent(b); SetEvent(a); finish(); }
static void all_waits_first_takes(void) { events(TRUE, FALSE); all(); one(b); SetEvent(a); SetEvent(b); ResetEvent(a); finish(); }

/* ---- semaphores ---- */
static void semaphore_take(void) { semaphore(9); one(b); release(b, 1); take(b); finish(); }
static void semaphore_two_of_three(void) { semaphore(9); one(b); one(b); one(b); release(b, 2); take(b); finish(); }
static void semaphore_more_than_wait(void) { semaphore(9); one(b); release(b, 3); take(b); finish(); }
static void semaphore_full_twice(void) { semaphore(1); one(b); one(b); release(b, 1); release(b, 1); release(b, 1); release(b, 1); finish(); }
static void semaphore_all_take(void) { semaphore(9); all(); SetEvent(a); release(b, 1); take(b); ResetEvent(a); finish(); }

/* ---- mutexes ---- */
static void mutex_take(void) { mutex(); one(b); ReleaseMutex(b); take(b); finish(); }
static void mutex_two_take(void) { mutex(); one(b); one(b); ReleaseMutex(b); take(b); finish(); }
static void mutex_all_take(void) { mutex(); all(); SetEvent(a); ReleaseMutex(b); take(b); ResetEvent(a); finish(); }
static void mutex_any_take(void) { mutex(); any(); ReleaseMutex(b); SetEvent(a); take(b); finish(); }
static HANDLE theirs;
static DWORD WINAPI owner(void *go) { WaitForSingleObject(theirs, INFINITE); WaitForSingleObject(go, INFINITE); return 0; }
static void mutex_abandoned(void)
{
    HANDLE go = CreateEventW(NULL, TRUE, FALSE, NULL), thread;
    with(theirs = CreateMutexW(NULL, FALSE, NULL));
    thread = CreateThread(NULL, 0, owner, go, 0, NULL);
    Sleep(30);
    one(b);
    one(b);
    SetEvent(go);
    WaitForSingleObject(thread, INFINITE);
    take(b);
    finish();
    CloseHandle(thread);
    CloseHandle(go);
}

/* ---- waitable timers ---- */
static void timer_now_cancel(void) { timer(TRUE); one(b); set_timer(b, 0); CancelWaitableTimer(b); finish(); }
static void timer_now_later(void) { timer(TRUE); one(b); set_timer(b, 0); set_timer(b, 60000); finish(); }
static void timer_auto_now_later(void) { timer(FALSE); one(b); one(b); set_timer(b, 0); set_timer(b, 60000); finish(); }
static void timer_auto_now_twice(void) { timer(FALSE); one(b); one(b); set_timer(b, 0); set_timer(b, 0); finish(); }
static void timer_fired_later(void) { timer(TRUE); one(b); set_timer(b, 20); Sleep(80); set_timer(b, 60000); finish(); }
static void timer_auto_fired_later(void) { timer(FALSE); one(b); one(b); set_timer(b, 20); Sleep(80); set_timer(b, 60000); finish(); }
static void timer_soon_cancel(void) { timer(TRUE); one(b); set_timer(b, 100); CancelWaitableTimer(b); finish(); }

/* ---- alertable, with messages, suspended ---- */
static void alertable_called_after(void)
{
    WAITER *w;
    events(TRUE, TRUE);
    w = start(1, b, NULL, FALSE, ALERTABLE);
    SetEvent(b);
    ResetEvent(b);
    QueueUserAPC(routine, w->thread, 0);
    finish();
}
static void alertable_called_next_one(void)
{
    WAITER *w;
    events(TRUE, FALSE);
    w = start(1, b, NULL, FALSE, ALERTABLE);
    one(b);
    QueueUserAPC(routine, w->thread, 0);
    SetEvent(b);
    ResetEvent(b);
    finish();
}
static void messages_set_reset(void) { events(TRUE, TRUE); start(1, b, NULL, FALSE, MESSAGES); SetEvent(b); ResetEvent(b); finish(); }
static void messages_all_set_reset(void)
{
    WAITER *w;
    events(TRUE, TRUE);
    w = start(1, b, NULL, TRUE, MESSAGES);
    SetEvent(b);
    ResetEvent(b);
    PostThreadMessageW(w->id, WM_APP, 0, 0);
    finish();
}
static void suspended_set_reset(void)
{
    WAITER *w;
    events(TRUE, TRUE);
    w = one(b);
    SuspendThread(w->thread);
    Sleep(30);
    SetEvent(b);
    ResetEvent(b);
    ResumeThread(w->thread);
    finish();
}
static void suspended_next_one(void)
{
    WAITER *w;
    events(TRUE, FALSE);
    w = one(b);
    one(b);
    SuspendThread(w->thread);
    Sleep(30);
    SetEvent(b);
    ResetEvent(b);
    ResumeThread(w->thread);
    finish();
}
static void suspended_twice_set(void)
{
    WAITER *w;
    events(TRUE, FALSE);
    w = one(b);
    one(b);
    SuspendThread(w->thread);
    Sleep(30);
    SetEvent(b);
    SetEvent(b);
    ResumeThread(w->thread);
    finish();
}
static void suspended_after(void)
{
    WAITER *w;
    events(TRUE, FALSE);
    w = one(b);
    SetEvent(b);
    SuspendThread(w->thread);
    ResetEvent(b);
    Sleep(30);
    ResumeThread(w->thread);
    finish();
}
/* Its place in the order after a suspension. */
static void resumed_order(void)
{
    WAITER *w;
    events(TRUE, FALSE);
    w = one(b);
    one(b);
    SuspendThread(w->thread);
    Sleep(30);
    ResumeThread(w->thread);
    Sleep(30);
    SetEvent(b);
    finish();
}

/* ---- another process, on the objects by name ---- */
static HANDLE child(const char *how)
{
    char line[600], path[400], name[96];
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi = {0};
    HANDLE ready;

    sprintf(name, "%s-ready", child_name);
    ready = CreateEventA(NULL, FALSE, FALSE, name);
    GetModuleFileNameA(NULL, path, sizeof path);
    sprintf(line, "\"%s\" child %s %s", path, child_name, how);
    CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi);
    WaitForSingleObject(ready, 10000);
    Sleep(30);
    CloseHandle(ready);
    CloseHandle(pi.hThread);
    return pi.hProcess;
}

enum { AUTO, MANUAL, SEMAPHORE, MUTEX };
static HANDLE named_one(const char *which, int kind)
{
    char name[96];
    sprintf(name, "%s-%s", child_name, which);
    switch (kind) {
    case SEMAPHORE: return CreateSemaphoreA(NULL, 0, 9, name);
    case MUTEX: return CreateMutexA(NULL, TRUE, name);
    }
    return CreateEventA(NULL, kind == MANUAL, FALSE, name);
}
static void named(int kind_a, int kind_b)
{
    static int number;
    sprintf(child_name, "satisfied2632-%lu-%d", GetCurrentProcessId(), number++);
    a = named_one("a", kind_a);
    b = named_one("b", kind_b);
}

static void ended(HANDLE process)
{
    DWORD code = 0;
    WaitForSingleObject(process, INFINITE);
    GetExitCodeProcess(process, &code);
    CloseHandle(process);
    say("child %lu ", code);
}

static void child_manual_set_reset(void) { HANDLE p; named(MANUAL, MANUAL); p = child("one"); SetEvent(b); ResetEvent(b); ended(p); finish(); }
static void child_auto_set_reset(void) { HANDLE p; named(MANUAL, AUTO); p = child("one"); one(b); SetEvent(b); ResetEvent(b); ended(p); finish(); }
static void child_auto_set_twice(void) { HANDLE p; named(MANUAL, AUTO); p = child("one"); one(b); SetEvent(b); SetEvent(b); ended(p); finish(); }
static void child_auto_take(void) { HANDLE p; named(MANUAL, AUTO); p = child("one"); SetEvent(b); take(b); ended(p); finish(); }
static void child_second(void) { HANDLE p; named(MANUAL, AUTO); one(b); p = child("one"); SetEvent(b); ResetEvent(b); ended(p); finish(); }
static void child_any(void) { HANDLE p; named(AUTO, AUTO); p = child("any"); SetEvent(b); SetEvent(a); ended(p); finish(); }
static void child_all(void) { HANDLE p; named(MANUAL, MANUAL); p = child("all"); SetEvent(a); SetEvent(b); ResetEvent(a); ResetEvent(b); ended(p); finish(); }
static void child_all_never_both(void) { HANDLE p; named(MANUAL, MANUAL); p = child("all"); SetEvent(a); ResetEvent(a); SetEvent(b); ended(p); finish(); }
static void child_semaphore_take(void) { HANDLE p; named(MANUAL, SEMAPHORE); p = child("one"); release(b, 1); take(b); ended(p); finish(); }
static void child_mutex_take(void) { HANDLE p; named(MANUAL, MUTEX); p = child("one"); ReleaseMutex(b); take(b); ended(p); finish(); }
/* The child's end, and at once an event of the same wait. */
static void process_end_then_event(void)
{
    HANDLE p;
    named(AUTO, AUTO);
    p = child("one");
    start(2, a, p, FALSE, PLAIN);
    TerminateProcess(p, 7);
    WaitForSingleObject(p, INFINITE);
    SetEvent(a);
    ended(p);
    finish();
}
static DWORD WINAPI until(void *go) { WaitForSingleObject(go, INFINITE); return 0; }
static void thread_end_then_event(void)
{
    HANDLE go = CreateEventW(NULL, TRUE, FALSE, NULL), thread = CreateThread(NULL, 0, until, go, 0, NULL);
    events(FALSE, FALSE);
    start(2, a, thread, FALSE, PLAIN);
    SetEvent(go);
    WaitForSingleObject(thread, INFINITE);
    SetEvent(a);
    finish();
    CloseHandle(thread);
    CloseHandle(go);
}

static HANDLE opened(const char *base, const char *which)
{
    char name[96];
    HANDLE h;
    sprintf(name, "%s-%s", base, which);
    if ((h = OpenEventA(SYNCHRONIZE | EVENT_MODIFY_STATE, FALSE, name))) return h;
    if ((h = OpenSemaphoreA(SYNCHRONIZE, FALSE, name))) return h;
    return OpenMutexA(MAXIMUM_ALLOWED, FALSE, name);
}

static int be_child(const char *base, const char *how)
{
    HANDLE on[2];
    DWORD result;
    on[0] = opened(base, "a");
    on[1] = opened(base, "b");
    SetEvent(opened(base, "ready"));
    if (!strcmp(how, "one")) result = WaitForSingleObject(on[1], LIMIT);
    else result = WaitForMultipleObjects(2, on, !strcmp(how, "all"), LIMIT);
    let_go(on[1]);
    return result;
}

static void run(const char *name, void (*act)(void))
{
    char seen[ROUNDS][256];
    int times[ROUNDS] = {0};
    int kinds = 0, round, i;

    for (round = 0; round < ROUNDS; round++) {
        answer[0] = 0;
        act();
        for (i = 0; i < kinds && strcmp(seen[i], answer); i++) ;
        if (i == kinds) strcpy(seen[kinds++], answer);
        times[i]++;
    }
    for (i = 0; i < kinds; i++) printf("%s = %s (%d of %d)\n", name, seen[i], times[i], ROUNDS);
    fflush(stdout);
}

#define RUN(name) run(#name, name)

int main(int argc, char **argv)
{
    if (argc == 4 && !strcmp(argv[1], "child")) return be_child(argv[2], argv[3]);
    RUN(auto_set_twice);
    RUN(auto_set_twice_three);
    RUN(auto_set_twice_one);
    RUN(auto_set_take);
    RUN(auto_signal_and_wait);
    RUN(any_second_then_first);
    RUN(any_first_then_second);
    RUN(any_set_reset);
    RUN(any_then_next_one);
    RUN(all_set_reset);
    RUN(all_never_both);
    RUN(all_auto_take);
    RUN(all_passed_over);
    RUN(all_waits_first_takes);
    RUN(semaphore_take);
    RUN(semaphore_two_of_three);
    RUN(semaphore_more_than_wait);
    RUN(semaphore_full_twice);
    RUN(semaphore_all_take);
    RUN(mutex_take);
    RUN(mutex_two_take);
    RUN(mutex_all_take);
    RUN(mutex_any_take);
    RUN(mutex_abandoned);
    RUN(timer_now_cancel);
    RUN(timer_now_later);
    RUN(timer_auto_now_later);
    RUN(timer_auto_now_twice);
    RUN(timer_fired_later);
    RUN(timer_auto_fired_later);
    RUN(timer_soon_cancel);
    RUN(alertable_called_after);
    RUN(alertable_called_next_one);
    RUN(messages_set_reset);
    RUN(messages_all_set_reset);
    RUN(suspended_set_reset);
    RUN(suspended_next_one);
    RUN(suspended_twice_set);
    RUN(suspended_after);
    RUN(resumed_order);
    RUN(child_manual_set_reset);
    RUN(child_auto_set_reset);
    RUN(child_auto_set_twice);
    RUN(child_auto_take);
    RUN(child_second);
    RUN(child_any);
    RUN(child_all);
    RUN(child_all_never_both);
    RUN(child_semaphore_take);
    RUN(child_mutex_take);
    RUN(process_end_then_event);
    RUN(thread_end_then_event);
    return 0;
}
