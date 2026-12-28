/* pipe2493.c: GetOverlappedResultEx and GetOverlappedResult of a pipe read
 * while user APCs are queued to the calling thread (#2493): alertable or
 * not, with no time, a short one and INFINITE, the read pending, done, or
 * its event set by the program. The steps are in notes/pipe2493.md.
 * Numbers only.
 *
 * cl /nologo /W3 /MT pipe2493.c
 */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef LONG (WINAPI *AlertThread)(HANDLE);

static AlertThread nt_alert;
static HANDLE server, client, self_thread;
static OVERLAPPED ov;
static int ran;

static void CALLBACK count_apc(ULONG_PTR arg)
{
    (void)arg;
    ran++;
}

static void feed(void)
{
    DWORD n;
    WriteFile(client, "abcde", 5, &n, NULL);
}

/* The routine that ends the read itself. */
static void CALLBACK feed_apc(ULONG_PTR arg)
{
    (void)arg;
    ran++;
    feed();
}

typedef struct {
    int queue_at, feed_at;
} Plan;

static DWORD WINAPI helper(void *p)
{
    Plan *plan = p;
    int at = 0;
    if (plan->queue_at) {
        Sleep(plan->queue_at);
        at = plan->queue_at;
        QueueUserAPC(count_apc, self_thread, 0);
    }
    if (plan->feed_at) {
        Sleep(plan->feed_at - at);
        feed();
    }
    return 0;
}

/* op: p pending, n pending with no event, d done, e pending with its event
 * set. call: x GetOverlappedResultEx, o GetOverlappedResult. queued: 0, 1, 3
 * before the call; f one whose routine ends the read; w one while it waits;
 * a NtAlertThread before it; b both. */
static void one(char op, char call, DWORD ms, int alertable, char queued)
{
    char name[64], buf[16], time[16];
    DWORD count = 0xDEAD, gle, n = 0, id, count2 = 0xDEAD, gle2;
    BOOL ret, ret2;
    int in_call, after;
    LONG_PTR status;
    HANDLE thread = NULL, event = NULL;
    Plan plan = {0, 0};

    sprintf(name, "\\\\.\\pipe\\pipe2493-%lu", GetCurrentProcessId());
    server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 1, 64, 64, 0, NULL);
    client = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    memset(&ov, 0, sizeof ov);
    if (op != 'n') event = CreateEventA(NULL, TRUE, FALSE, NULL);
    ov.hEvent = event;
    ran = 0;
    if (op == 'd') feed();
    ReadFile(server, buf, 5, &n, &ov);
    if (op == 'e') SetEvent(event);
    if (queued == '1' || queued == 'b') QueueUserAPC(count_apc, GetCurrentThread(), 0);
    if (queued == '3') {
        int i;
        for (i = 0; i < 3; i++) QueueUserAPC(count_apc, GetCurrentThread(), 0);
    }
    if (queued == 'f') QueueUserAPC(feed_apc, GetCurrentThread(), 0);
    if (queued == 'a' || queued == 'b') nt_alert(GetCurrentThread());
    if (queued == 'w') plan.queue_at = 150;
    /* What would never end is ended. */
    if (ms == INFINITE && op != 'd') plan.feed_at = 600;
    if (plan.queue_at || plan.feed_at) thread = CreateThread(NULL, 0, helper, &plan, 0, &id);

    SetLastError(0xDEAD);
    if (call == 'x')
        ret = GetOverlappedResultEx(server, &ov, &count, ms, alertable);
    else
        ret = GetOverlappedResult(server, &ov, &count, ms != 0);
    gle = GetLastError();
    in_call = ran;
    status = (LONG_PTR)ov.Internal;
    /* The same call again, without waiting. */
    SetLastError(0xDEAD);
    ret2 = GetOverlappedResultEx(server, &ov, &count2, 0, TRUE);
    gle2 = GetLastError();
    if (thread) {
        WaitForSingleObject(thread, INFINITE);
        CloseHandle(thread);
    }
    SleepEx(0, TRUE);
    after = ran - in_call;
    if (ms == INFINITE) strcpy(time, "inf");
    else sprintf(time, "%lu", ms);
    printf("%c %c %s a%d q%c: ret %d gle %lu count %lx ran %d status %lx again %d %lu after %d\n", op, call, time, alertable, queued, ret, gle, count, in_call,
           (unsigned long)status, ret2, gle2, after);
    fflush(stdout);
    CancelIo(server);
    CloseHandle(client);
    CloseHandle(server);
    if (event) CloseHandle(event);
}

int main(void)
{
    static const DWORD times[] = {0, 50, INFINITE};
    const char *op, *q;
    int t, a;

    nt_alert = (AlertThread)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtAlertThread");
    DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &self_thread, 0, FALSE, DUPLICATE_SAME_ACCESS);
    for (op = "pnde"; *op; op++)
        for (t = 0; t < 3; t++)
            for (a = 0; a < 2; a++)
                for (q = "013fab"; *q; q++) one(*op, 'x', times[t], a, *q);
    for (op = "pn"; *op; op++)
        for (a = 0; a < 2; a++) {
            one(*op, 'x', INFINITE, a, 'w');
            one(*op, 'x', 5000, a, 'w');
        }
    for (op = "pnde"; *op; op++)
        for (q = "01"; *q; q++) {
            one(*op, 'o', 0, 0, *q);
            one(*op, 'o', INFINITE, 0, *q);
        }
    one('p', 'o', INFINITE, 0, 'w');
    return 0;
}
