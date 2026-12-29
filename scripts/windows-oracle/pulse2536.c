/* Whom PulseEvent releases (#2536): one or all of the threads that wait
 * when it is made, waits for any and for all, with messages, alertable,
 * of a suspended thread, of another process; and what the calls made
 * right after it (or right before) change.
 *
 * Each line: CASE = what each waiter's wait returned, in the order they
 * began to wait (258: its time ran out, so it was not released), then
 * `|` and the states left, then how many of the rounds said so. A case
 * whose rounds differ has a line for each answer. */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define ROUNDS 10
#define LIMIT 500

typedef LONG (NTAPI *NTEVENT)(HANDLE, LONG *);
static NTEVENT nt_pulse;

enum { PLAIN, ALERTABLE, MESSAGES, INPUT_THERE };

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
static HANDLE a, b;             /* b is the one pulsed */
static char answer[256];
static char child_name[64];

static DWORD WINAPI waiter(void *p)
{
    WAITER *w = p;
    MSG msg;

    if (w->kind >= MESSAGES) PeekMessageW(&msg, NULL, 0, 0, PM_NOREMOVE);
    if (w->kind == INPUT_THERE) PostThreadMessageW(GetCurrentThreadId(), WM_APP, 0, 0);
    InterlockedIncrement(&w->begun);
    if (w->kind >= MESSAGES)
        w->result = MsgWaitForMultipleObjectsEx(w->count, w->on, LIMIT, QS_ALLINPUT, (w->all ? MWMO_WAITALL : 0) | MWMO_INPUTAVAILABLE);
    else if (w->count == 1)
        w->result = WaitForSingleObjectEx(w->on[0], LIMIT, w->kind == ALERTABLE);
    else
        w->result = WaitForMultipleObjectsEx(w->count, w->on, w->all, LIMIT, w->kind == ALERTABLE);
    /* What an all-wait took is seen by the states; a mutex goes with it. */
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

/* The state of an event or a semaphore: a look takes it. */
static int state(HANDLE h) { return WaitForSingleObject(h, 0) == WAIT_OBJECT_0; }

static void say(const char *format, unsigned long value)
{
    sprintf(answer + strlen(answer), format, value);
}

static void events(BOOL manual_a, BOOL manual_b)
{
    a = CreateEventW(NULL, manual_a, FALSE, NULL);
    b = CreateEventW(NULL, manual_b, FALSE, NULL);
}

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

/* ---- the cases ---- */
static void manual_none(void) { events(TRUE, TRUE); PulseEvent(b); one(b); finish(); }
static void auto_none(void) { events(TRUE, FALSE); PulseEvent(b); one(b); finish(); }
static void manual_three(void) { events(TRUE, TRUE); one(b); one(b); one(b); PulseEvent(b); finish(); }
static void auto_three(void) { events(TRUE, FALSE); one(b); one(b); one(b); PulseEvent(b); finish(); }
static void auto_three_twice(void) { events(TRUE, FALSE); one(b); one(b); one(b); PulseEvent(b); PulseEvent(b); finish(); }
static void auto_one_twice_later(void) { events(TRUE, FALSE); one(b); PulseEvent(b); PulseEvent(b); one(b); finish(); }
static void auto_set_pulse(void) { events(TRUE, FALSE); one(b); one(b); one(b); SetEvent(b); PulseEvent(b); finish(); }
static void manual_set_pulse(void) { events(TRUE, TRUE); one(b); SetEvent(b); PulseEvent(b); finish(); }
static void manual_set_reset(void) { events(TRUE, TRUE); one(b); one(b); SetEvent(b); ResetEvent(b); finish(); }
static void auto_set_reset(void) { events(TRUE, FALSE); one(b); one(b); SetEvent(b); ResetEvent(b); finish(); }
static void pulse_of_set(void) { events(TRUE, TRUE); SetEvent(b); PulseEvent(b); one(b); finish(); }

static void any(void) { events(TRUE, TRUE); start(2, a, b, FALSE, PLAIN); PulseEvent(b); finish(); }
static void any_set_then_pulse(void) { events(FALSE, TRUE); start(2, a, b, FALSE, PLAIN); SetEvent(a); PulseEvent(b); finish(); }
static void any_pulse_then_set(void) { events(FALSE, TRUE); start(2, a, b, FALSE, PLAIN); PulseEvent(b); SetEvent(a); finish(); }
static void any_over_next_one(void) { events(TRUE, FALSE); start(2, a, b, FALSE, PLAIN); one(b); SetEvent(a); PulseEvent(b); finish(); }

static void all_other_unset(void) { events(TRUE, TRUE); start(2, a, b, TRUE, PLAIN); PulseEvent(b); finish(); }
static void all_other_set_after(void) { events(TRUE, TRUE); start(2, a, b, TRUE, PLAIN); PulseEvent(b); SetEvent(a); finish(); }
static void all_other_set(void) { events(TRUE, TRUE); start(2, a, b, TRUE, PLAIN); SetEvent(a); PulseEvent(b); finish(); }
static void all_other_auto_taken(void) { events(FALSE, TRUE); start(2, a, b, TRUE, PLAIN); SetEvent(a); PulseEvent(b); finish(); }
static void all_other_reset_after(void) { events(TRUE, TRUE); start(2, a, b, TRUE, PLAIN); SetEvent(a); PulseEvent(b); ResetEvent(a); finish(); }
static void all_two_one_auto(void) { events(FALSE, TRUE); start(2, a, b, TRUE, PLAIN); start(2, a, b, TRUE, PLAIN); SetEvent(a); PulseEvent(b); finish(); }
static void all_not_ready_next_one(void) { events(TRUE, FALSE); start(2, a, b, TRUE, PLAIN); one(b); PulseEvent(b); finish(); }

/* The other object signalled well before the pulse: the waiter is not on
 * its way out of or back into its wait. */
static void all_other_set_long_before(void) { events(TRUE, TRUE); SetEvent(a); start(2, a, b, TRUE, PLAIN); PulseEvent(b); finish(); }
static void all_other_set_pause(void) { events(TRUE, TRUE); start(2, a, b, TRUE, PLAIN); SetEvent(a); Sleep(50); PulseEvent(b); finish(); }
static void all_other_auto_pause(void) { events(FALSE, FALSE); start(2, a, b, TRUE, PLAIN); SetEvent(a); Sleep(50); PulseEvent(b); finish(); }
static void all_pulsed_first(void) { events(TRUE, TRUE); SetEvent(a); start(2, b, a, TRUE, PLAIN); PulseEvent(b); finish(); }
static void all_ten_pulses(void)
{
    int i;
    events(TRUE, TRUE);
    SetEvent(a);
    start(2, a, b, TRUE, PLAIN);
    for (i = 0; i < 10; i++) { PulseEvent(b); Sleep(5); }
    finish();
}
static void all_other_free_mutex(void)
{
    HANDLE mutex = CreateMutexW(NULL, FALSE, NULL);
    events(TRUE, TRUE);
    start(2, mutex, b, TRUE, PLAIN);
    PulseEvent(b);
    finish();
    CloseHandle(mutex);
}
static void all_alertable(void) { events(TRUE, TRUE); SetEvent(a); start(2, a, b, TRUE, ALERTABLE); PulseEvent(b); finish(); }
/* A wait for all of one object; and one that SetEvent ends, to compare. */
static DWORD WINAPI one_of_all(void *p)
{
    WAITER *w = p;
    InterlockedIncrement(&w->begun);
    w->result = WaitForMultipleObjects(1, w->on, TRUE, LIMIT);
    return 0;
}
static void all_of_only_one(void)
{
    WAITER *w = &waiters[started++];
    events(TRUE, TRUE);
    memset(w, 0, sizeof *w);
    w->on[0] = b;
    w->thread = CreateThread(NULL, 0, one_of_all, w, 0, &w->id);
    while (!w->begun) Sleep(1);
    Sleep(30);
    PulseEvent(b);
    finish();
}
static void all_set_for_compare(void) { events(TRUE, FALSE); SetEvent(a); start(2, a, b, TRUE, PLAIN); SetEvent(b); finish(); }
static void all_ready_next_one(void) { events(TRUE, FALSE); SetEvent(a); start(2, a, b, TRUE, PLAIN); one(b); PulseEvent(b); finish(); }

static void messages_any(void) { events(TRUE, TRUE); start(1, b, NULL, FALSE, MESSAGES); PulseEvent(b); finish(); }
static void messages_all_none(void) { events(TRUE, TRUE); start(1, b, NULL, TRUE, MESSAGES); PulseEvent(b); finish(); }
static void messages_all_there(void) { events(TRUE, TRUE); start(1, b, NULL, TRUE, INPUT_THERE); PulseEvent(b); finish(); }
static void messages_all_after(void)
{
    WAITER *w;
    events(TRUE, TRUE);
    w = start(1, b, NULL, TRUE, MESSAGES);
    PulseEvent(b);
    PostThreadMessageW(w->id, WM_APP, 0, 0);
    finish();
}

static void alertable(void) { events(TRUE, TRUE); start(1, b, NULL, FALSE, ALERTABLE); PulseEvent(b); finish(); }
static void alertable_called_after(void)
{
    WAITER *w;
    events(TRUE, TRUE);
    w = start(1, b, NULL, FALSE, ALERTABLE);
    PulseEvent(b);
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
    PulseEvent(b);
    finish();
}

static void suspended(void)
{
    WAITER *w;
    events(TRUE, TRUE);
    w = one(b);
    SuspendThread(w->thread);
    Sleep(30);
    PulseEvent(b);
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
    PulseEvent(b);
    ResumeThread(w->thread);
    finish();
}
static void suspended_after(void)
{
    WAITER *w;
    events(TRUE, TRUE);
    w = one(b);
    PulseEvent(b);
    SuspendThread(w->thread);
    Sleep(30);
    ResumeThread(w->thread);
    finish();
}

static void nt_previous(void)
{
    LONG before[3] = {-1, -1, -1};
    LONG status;
    events(TRUE, TRUE);
    nt_pulse(b, &before[0]);
    SetEvent(b);
    nt_pulse(b, &before[1]);
    one(b);
    nt_pulse(b, &before[2]);
    status = nt_pulse(b, NULL);
    say("unset %lu ", before[0]);
    say("set %lu ", before[1]);
    say("waited %lu ", before[2]);
    say("null %lx ", status);
    finish();
}

/* Another process waits, on the events by name: its result its exit code. */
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

static void named(BOOL manual_a, BOOL manual_b)
{
    static int number;
    char name[96];
    sprintf(child_name, "pulse2536-%lu-%d", GetCurrentProcessId(), number++);
    sprintf(name, "%s-a", child_name);
    a = CreateEventA(NULL, manual_a, FALSE, name);
    sprintf(name, "%s-b", child_name);
    b = CreateEventA(NULL, manual_b, FALSE, name);
}

static void ended(HANDLE process)
{
    DWORD code = 0;
    WaitForSingleObject(process, INFINITE);
    GetExitCodeProcess(process, &code);
    CloseHandle(process);
    say("child %lu ", code);
}

static void child_manual(void) { HANDLE p; named(TRUE, TRUE); p = child("one"); one(b); PulseEvent(b); ended(p); finish(); }
static void child_auto(void) { HANDLE p; named(TRUE, FALSE); p = child("one"); PulseEvent(b); ended(p); finish(); }
static void child_auto_first(void) { HANDLE p; named(TRUE, FALSE); p = child("one"); one(b); PulseEvent(b); ended(p); finish(); }
static void child_auto_second(void) { HANDLE p; named(TRUE, FALSE); one(b); p = child("one"); PulseEvent(b); ended(p); finish(); }
static void child_any(void) { HANDLE p; named(TRUE, TRUE); p = child("any"); PulseEvent(b); ended(p); finish(); }
static void child_all_set(void) { HANDLE p; named(FALSE, TRUE); p = child("all"); SetEvent(a); PulseEvent(b); ended(p); finish(); }
static void child_all_reset_after(void) { HANDLE p; named(TRUE, TRUE); p = child("all"); SetEvent(a); PulseEvent(b); ResetEvent(a); ended(p); finish(); }
static void child_all_set_after(void) { HANDLE p; named(TRUE, TRUE); p = child("all"); PulseEvent(b); SetEvent(a); ended(p); finish(); }

static int be_child(const char *base, const char *how)
{
    char name[96];
    HANDLE on[2], ready;
    sprintf(name, "%s-a", base);
    on[0] = OpenEventA(SYNCHRONIZE, FALSE, name);
    sprintf(name, "%s-b", base);
    on[1] = OpenEventA(SYNCHRONIZE, FALSE, name);
    sprintf(name, "%s-ready", base);
    ready = OpenEventA(EVENT_MODIFY_STATE, FALSE, name);
    SetEvent(ready);
    if (!strcmp(how, "one")) return WaitForSingleObject(on[1], LIMIT);
    return WaitForMultipleObjects(2, on, !strcmp(how, "all"), LIMIT);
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
    nt_pulse = (NTEVENT)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtPulseEvent");
    RUN(manual_none);
    RUN(auto_none);
    RUN(manual_three);
    RUN(auto_three);
    RUN(auto_three_twice);
    RUN(auto_one_twice_later);
    RUN(auto_set_pulse);
    RUN(manual_set_pulse);
    RUN(manual_set_reset);
    RUN(auto_set_reset);
    RUN(pulse_of_set);
    RUN(any);
    RUN(any_set_then_pulse);
    RUN(any_pulse_then_set);
    RUN(any_over_next_one);
    RUN(all_other_unset);
    RUN(all_other_set_after);
    RUN(all_other_set);
    RUN(all_other_auto_taken);
    RUN(all_other_reset_after);
    RUN(all_two_one_auto);
    RUN(all_not_ready_next_one);
    RUN(all_other_set_long_before);
    RUN(all_other_set_pause);
    RUN(all_other_auto_pause);
    RUN(all_pulsed_first);
    RUN(all_ten_pulses);
    RUN(all_other_free_mutex);
    RUN(all_alertable);
    RUN(all_of_only_one);
    RUN(all_set_for_compare);
    RUN(all_ready_next_one);
    RUN(messages_any);
    RUN(messages_all_none);
    RUN(messages_all_there);
    RUN(messages_all_after);
    RUN(alertable);
    RUN(alertable_called_after);
    RUN(alertable_called_next_one);
    RUN(suspended);
    RUN(suspended_next_one);
    RUN(suspended_after);
    RUN(nt_previous);
    RUN(child_manual);
    RUN(child_auto);
    RUN(child_auto_first);
    RUN(child_auto_second);
    RUN(child_any);
    RUN(child_all_set);
    RUN(child_all_reset_after);
    RUN(child_all_set_after);
    return 0;
}
