/* pool2595.c: the stacks of the threads Windows makes for a program's
 * callbacks (#2595), beyond those stack2587.c looked at, and how many of
 * them there are when many timers are due at once.
 *
 *   pool2595 stacks        the stack each callback runs on: thread-pool
 *                          work, timers and waits, timeSetEvent,
 *                          NotifyIpInterfaceChange, WinHTTP, a console
 *                          control handler, waveOutOpen
 *   pool2595 blocked N     N timers due at once, each callback waiting
 *                          until no more start: how many ran at once, on
 *                          how many threads, and whether all ran in the end
 *   pool2595 quick N       N timers due at once whose callbacks return
 *
 * cl /nologo /W3 /MT /GS- /Od pool2595.c /link /STACK:0x800000,0x1000
 */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <winsock2.h>
#include <windows.h>
#include <mmsystem.h>
#include <winhttp.h>
#include <ws2ipdef.h>
#include <iphlpapi.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#pragma comment(lib, "winmm.lib")
#pragma comment(lib, "winhttp.lib")
#pragma comment(lib, "iphlpapi.lib")

#ifdef _WIN64
#define OFF_DEALLOC 0x1478
#else
#define OFF_DEALLOC 0xE0C
#endif

typedef unsigned long long U;

static HANDLE seen_it;
static U seen_size, seen_low_same;
static DWORD seen_thread;

/* The callback's thread and stack; the first call's is kept. */
static void look(void)
{
    ULONG_PTR low = 0, high = 0;
    if (seen_thread)
        return;
    GetCurrentThreadStackLimits(&low, &high);
    seen_size = (U)(high - low);
    seen_low_same = low == *(ULONG_PTR *)((BYTE *)NtCurrentTeb() + OFF_DEALLOC);
    seen_thread = GetCurrentThreadId();
    SetEvent(seen_it);
}

static void show(const char *what)
{
    if (WaitForSingleObject(seen_it, 10000) == WAIT_OBJECT_0)
        printf("%s: size %llx bounds %s thread %s\n", what, seen_size, seen_low_same ? "same" : "DIFFER",
               seen_thread == GetCurrentThreadId() ? "the caller's" : "another");
    else
        printf("%s: nothing\n", what);
    fflush(stdout);
    ResetEvent(seen_it);
    seen_thread = 0;
}

static void CALLBACK on_work(PTP_CALLBACK_INSTANCE i, void *c, PTP_WORK w) { (void)i; (void)c; (void)w; look(); }
static void CALLBACK on_timer(PTP_CALLBACK_INSTANCE i, void *c, PTP_TIMER t) { (void)i; (void)c; (void)t; look(); }
static void CALLBACK on_wait(PTP_CALLBACK_INSTANCE i, void *c, PTP_WAIT w, TP_WAIT_RESULT r) { (void)i; (void)c; (void)w; (void)r; look(); }
static void CALLBACK on_mm(UINT id, UINT m, DWORD_PTR u, DWORD_PTR a, DWORD_PTR b) { (void)id; (void)m; (void)u; (void)a; (void)b; look(); }
static void WINAPI on_ip(void *c, PMIB_IPINTERFACE_ROW row, MIB_NOTIFICATION_TYPE type) { (void)c; (void)row; (void)type; look(); }
static void CALLBACK on_wave(HWAVEOUT h, UINT m, DWORD_PTR i, DWORD_PTR a, DWORD_PTR b) { (void)h; (void)m; (void)i; (void)a; (void)b; look(); }
static BOOL WINAPI on_control(DWORD what) { (void)what; look(); return TRUE; }

static DWORD wanted;
static void CALLBACK on_http(HINTERNET h, DWORD_PTR context, DWORD status, void *info, DWORD length)
{
    (void)h; (void)context; (void)info; (void)length;
    if (status & wanted)
        look();
}

static void http(void)
{
    HINTERNET session = WinHttpOpen(L"probe", WINHTTP_ACCESS_TYPE_NO_PROXY, NULL, NULL, WINHTTP_FLAG_ASYNC);
    HINTERNET connection, request;
    WinHttpSetStatusCallback(session, on_http, WINHTTP_CALLBACK_FLAG_ALL_NOTIFICATIONS, 0);
    connection = WinHttpConnect(session, L"127.0.0.1", 9, 0);
    request = WinHttpOpenRequest(connection, L"GET", L"/", NULL, NULL, NULL, 0);
    /* Nothing listens on the port: the request fails, in a callback. */
    wanted = WINHTTP_CALLBACK_STATUS_REQUEST_ERROR;
    if (!WinHttpSendRequest(request, NULL, 0, NULL, 0, 0, 0))
        printf("WinHttpSendRequest: error %lu\n", GetLastError());
    show("WinHTTP request error");
    WinHttpCloseHandle(request);
    WinHttpCloseHandle(connection);
    WinHttpCloseHandle(session);
}

static void stacks(void)
{
    PTP_WORK work = CreateThreadpoolWork(on_work, NULL, NULL);
    PTP_TIMER timer = CreateThreadpoolTimer(on_timer, NULL, NULL);
    PTP_WAIT wait = CreateThreadpoolWait(on_wait, NULL, NULL);
    HANDLE fired = CreateEventW(NULL, TRUE, TRUE, NULL), change = NULL;
    ULARGE_INTEGER due;
    FILETIME at;
    MMRESULT made;
    DWORD error;
    HWAVEOUT wave = NULL;
    WAVEFORMATEX format = {WAVE_FORMAT_PCM, 2, 44100, 176400, 4, 16, 0};

    SubmitThreadpoolWork(work);
    show("SubmitThreadpoolWork");
    due.QuadPart = (ULONGLONG)-10000;
    at.dwLowDateTime = due.LowPart;
    at.dwHighDateTime = due.HighPart;
    SetThreadpoolTimer(timer, &at, 0, 0);
    show("SetThreadpoolTimer");
    SetThreadpoolWait(wait, fired, NULL);
    show("SetThreadpoolWait");
    made = timeSetEvent(1, 1, on_mm, 0, TIME_ONESHOT);
    if (!made)
        printf("timeSetEvent: none\n");
    show("timeSetEvent");
    error = NotifyIpInterfaceChange(AF_UNSPEC, on_ip, NULL, TRUE, &change);
    if (error)
        printf("NotifyIpInterfaceChange: error %lu\n", error);
    show("NotifyIpInterfaceChange");
    if (change)
        CancelMibChangeNotify2(change);
    http();
    made = waveOutOpen(&wave, WAVE_MAPPER, &format, (DWORD_PTR)on_wave, 0, CALLBACK_FUNCTION);
    if (made)
        printf("waveOutOpen: error %u of %u devices\n", made, waveOutGetNumDevs());
    else
        show("waveOutOpen");
    /* A console of its own: the event is for it alone. */
    FreeConsole();
    if (!AllocConsole() || !SetConsoleCtrlHandler(on_control, TRUE) || !GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0))
        printf("console: error %lu\n", GetLastError());
    show("console control handler");
}

#define MOST 1000
static volatile LONG started, running, most_running, returned, threads_seen;
static volatile LONG thread_ids[MOST];
static HANDLE release_them;
static int blocked;

static void CALLBACK on_many(void *context, BOOLEAN fired)
{
    LONG now = InterlockedIncrement(&running), most, i, id = (LONG)GetCurrentThreadId();
    (void)context; (void)fired;
    while ((most = most_running) < now && InterlockedCompareExchange(&most_running, now, most) != most)
        ;
    for (i = 0; i < MOST; i++) {
        LONG was = InterlockedCompareExchange(&thread_ids[i], id, 0);
        if (was == 0)
            InterlockedIncrement(&threads_seen);
        if (was == 0 || was == id)
            break;
    }
    InterlockedIncrement(&started);
    if (blocked)
        WaitForSingleObject(release_them, INFINITE);
    InterlockedDecrement(&running);
    InterlockedIncrement(&returned);
}

static void many(int count)
{
    int i, made = 0, quiet;
    LONG before;
    release_them = CreateEventW(NULL, TRUE, FALSE, NULL);
    for (i = 0; i < count; i++) {
        HANDLE timer;
        made += CreateTimerQueueTimer(&timer, NULL, on_many, NULL, 50, 0, WT_EXECUTEDEFAULT) != 0;
    }
    /* Until none has started for five seconds. */
    for (quiet = 0, before = -1; quiet < 50; quiet++) {
        if (started != before)
            quiet = 0;
        before = started;
        Sleep(100);
    }
    printf("%d timers: made %d, started %ld, at once %ld, threads %ld\n", count, made, started, most_running, threads_seen);
    SetEvent(release_them);
    for (i = 0; i < 300 && returned < made; i++)
        Sleep(100);
    printf("in the end: returned %ld\n", returned);
}

int main(int argc, char **argv)
{
    const char *round = argc > 1 ? argv[1] : "";
    seen_it = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!strcmp(round, "stacks")) {
        stacks();
    } else if (argc > 2 && atoi(argv[2]) <= MOST) {
        blocked = !strcmp(round, "blocked");
        many(atoi(argv[2]));
    }
    fflush(stdout);
    return 0;
}
