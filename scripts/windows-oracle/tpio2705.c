/* tpio2705.c: the thread pool's I/O objects (#2705): CreateThreadpoolIo,
 * StartThreadpoolIo, CancelThreadpoolIo, WaitForThreadpoolIoCallbacks and
 * CloseThreadpoolIo.
 *
 *   tpio2705 main        everything but what may end the process
 *   tpio2705 NAME        one case in a process of its own (`alone`)
 *
 * Each line: a case, what the call made returned (ret, GetLastError), then
 * its callback: "cb res=ERROR bytes=N ov=same|other io=same|other ctx=C
 * inst=1|0 pool=1|0 internal=STATUS" (pool=1: not the thread that started
 * the I/O), or "cb none" when none came within half a second.
 *
 * cl /nologo /W3 /MT tpio2705.c ws2_32.lib
 */
#define _WIN32_WINNT 0x0A00
#include <winsock2.h>
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "ws2_32.lib")

#define PIPE "\\\\.\\pipe\\tpio2705"
#define FILENAME "tpio2705.bin"

static HANDLE g_event, g_gate;
static volatile LONG g_calls, g_blocks;
static ULONG g_res;
static ULONG_PTR g_bytes;
static DWORD g_tid, g_main;
static void *g_ov, *g_ctx, *g_inst;
static PTP_IO g_io;
static OVERLAPPED ov;
static char buffer[256];

static VOID CALLBACK done(PTP_CALLBACK_INSTANCE inst, PVOID ctx, PVOID o, ULONG res, ULONG_PTR bytes, PTP_IO io)
{
    g_res = res;
    g_bytes = bytes;
    g_ov = o;
    g_ctx = ctx;
    g_inst = inst;
    g_io = io;
    g_tid = GetCurrentThreadId();
    InterlockedIncrement(&g_calls);
    SetEvent(g_event);
    if (g_blocks)
        WaitForSingleObject(g_gate, 5000);
    InterlockedIncrement(&g_calls);
}

static void CALLBACK bound(DWORD e, DWORD n, LPOVERLAPPED o) { (void)e; (void)n; (void)o; }

static void reset(DWORD offset)
{
    ZeroMemory(&ov, sizeof ov);
    ov.Offset = offset;
    ResetEvent(g_event);
}

static void cb(const char *label, BOOL ret, DWORD error, PTP_IO io)
{
    printf("%s ret=%d gle=%lu ", label, ret != 0, ret ? 0 : error);
    if (WaitForSingleObject(g_event, 500) != WAIT_OBJECT_0)
        printf("cb none\n");
    else
        printf("cb res=%lu bytes=%lu ov=%s io=%s ctx=%lx inst=%d pool=%d internal=0x%lx\n", g_res, (unsigned long)g_bytes, g_ov == &ov ? "same" : "other",
               g_io == io ? "same" : "other", (unsigned long)(ULONG_PTR)g_ctx, g_inst != NULL, g_tid != g_main, (unsigned long)ov.Internal);
    fflush(stdout);
}

/* What the thread pool raised, for `make`. */
static int look(EXCEPTION_RECORD *e)
{
    DWORD i;
    printf("raises 0x%lx flags=%lx parameters=%lu", e->ExceptionCode, e->ExceptionFlags, e->NumberParameters);
    for (i = 0; i < e->NumberParameters; i++)
        printf(" %lx", (unsigned long)e->ExceptionInformation[i]);
    printf("\n");
    return EXCEPTION_EXECUTE_HANDLER;
}

static PTP_IO make_with(const char *label, HANDLE h, PTP_WIN32_IO_CALLBACK callback)
{
    PTP_IO io = NULL;
    DWORD error;
    SetLastError(0xdead);
    __try {
        io = CreateThreadpoolIo(h, callback, (void *)0x1234, NULL);
        error = GetLastError();
        printf("%s ret=%d gle=%lu\n", label, io != NULL, error);
    } __except (printf("%s ", label), look(GetExceptionInformation()->ExceptionRecord)) {
    }
    fflush(stdout);
    return io;
}

static PTP_IO make(const char *label, HANDLE h) { return make_with(label, h, done); }

/* WaitForThreadpoolIoCallbacks on a thread of its own: whether it is back
 * within half a second; `finish` waits for it. */
struct wait { PTP_IO io; BOOL cancel; HANDLE thread; };
static DWORD WINAPI waiter(void *p)
{
    struct wait *w = p;
    WaitForThreadpoolIoCallbacks(w->io, w->cancel);
    return 0;
}
static void wait_starts(const char *label, struct wait *w, PTP_IO io, BOOL cancel)
{
    w->io = io;
    w->cancel = cancel;
    w->thread = CreateThread(NULL, 0, waiter, w, 0, NULL);
    printf("%s cancel=%d %s\n", label, cancel, WaitForSingleObject(w->thread, 500) == WAIT_OBJECT_0 ? "back" : "waits");
    fflush(stdout);
}
static void wait_ends(const char *label, struct wait *w)
{
    printf("%s %s\n", label, WaitForSingleObject(w->thread, 1000) == WAIT_OBJECT_0 ? "back" : "waits");
    fflush(stdout);
    CloseHandle(w->thread);
}

static HANDLE open_file(DWORD flags) { return CreateFileA(FILENAME, GENERIC_READ | GENERIC_WRITE, 7, NULL, OPEN_ALWAYS, flags, NULL); }

static BOOL io_call(PTP_IO io, BOOL write, HANDLE h, DWORD offset, DWORD n, DWORD *error)
{
    BOOL ret;
    reset(offset);
    StartThreadpoolIo(io);
    memcpy(buffer, "0123456789", 10);
    ret = write ? WriteFile(h, buffer, n, NULL, &ov) : ReadFile(h, buffer, n, NULL, &ov);
    *error = GetLastError();
    return ret;
}

static void refusals(void)
{
    HANDLE h, port, event;
    PTP_IO io;
    make("make-null", NULL);
    make("make-invalid", INVALID_HANDLE_VALUE);
    event = CreateEventA(NULL, TRUE, FALSE, NULL);
    make("make-event", event);
    CloseHandle(event);
    h = open_file(0);
    make("make-plain", h);
    CloseHandle(h);
    h = open_file(FILE_FLAG_OVERLAPPED);
    port = CreateIoCompletionPort(h, NULL, 1, 0);
    make("make-ported", h);
    CloseHandle(h);
    CloseHandle(port);
    h = open_file(FILE_FLAG_OVERLAPPED);
    BindIoCompletionCallback(h, bound, 0);
    make("make-bound", h);
    CloseHandle(h);
    h = open_file(FILE_FLAG_OVERLAPPED);
    io = make("make", h);
    make("make-again", h);
    SetLastError(0xdead);
    printf("bind-after ret=%d gle=%lu\n", BindIoCompletionCallback(h, bound, 0), GetLastError());
    port = CreateIoCompletionPort(h, NULL, 1, 0);
    printf("port-after ret=%d gle=%lu\n", port != NULL, GetLastError());
    CloseThreadpoolIo(io);
    make("make-after-close", h);
    CloseHandle(h);
}

static void files(void)
{
    HANDLE h, lock;
    PTP_IO io;
    struct wait w;
    DWORD error;
    BOOL ret;
    h = open_file(FILE_FLAG_OVERLAPPED);
    io = make("file-make", h);
    ret = io_call(io, TRUE, h, 0, 10, &error);
    cb("file-write", ret, error, io);
    ret = io_call(io, FALSE, h, 2, 5, &error);
    cb("file-read", ret, error, io);
    ret = io_call(io, FALSE, h, 8, 5, &error);
    cb("file-read-short", ret, error, io);
    ret = io_call(io, FALSE, h, 100, 5, &error);
    cb("file-read-eof", ret, error, io);
    lock = open_file(0);
    LockFile(lock, 0, 0, 4, 0);
    ret = io_call(io, FALSE, h, 0, 3, &error);
    cb("file-read-locked", ret, error, io);
    ret = io_call(io, TRUE, h, 0, 2, &error);
    cb("file-write-locked", ret, error, io);
    wait_starts("file-write-locked-wait", &w, io, FALSE);
    CancelThreadpoolIo(io);
    wait_ends("file-write-locked-cancelled", &w);
    UnlockFile(lock, 0, 0, 4, 0);
    CloseHandle(lock);

    printf("file-skip-mode ret=%d\n", SetFileCompletionNotificationModes(h, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS));
    ret = io_call(io, TRUE, h, 0, 10, &error);
    cb("file-write-skip", ret, error, io);
    wait_starts("file-write-skip-wait", &w, io, FALSE);
    CancelThreadpoolIo(io);
    wait_ends("file-write-skip-cancelled", &w);
    ret = io_call(io, FALSE, h, 0, 10, &error);
    cb("file-read-skip", ret, error, io);
    ret = io_call(io, FALSE, h, 100, 10, &error);
    cb("file-read-eof-skip", ret, error, io);
    wait_starts("file-idle-wait", &w, io, FALSE);
    wait_ends("file-idle-wait", &w);
    wait_starts("file-idle-wait", &w, io, TRUE);
    wait_ends("file-idle-wait", &w);
    CloseThreadpoolIo(io);
    CloseHandle(h);
}

static HANDLE server, client;
static PTP_IO pipe_io;

static void pipe_open(const char *label)
{
    server = CreateNamedPipeA(PIPE, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 4, 512, 512, 0, NULL);
    client = CreateFileA(PIPE, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    pipe_io = make(label, server);
}

static void say(const char *text)
{
    DWORD n;
    WriteFile(client, text, (DWORD)strlen(text), &n, NULL);
}

static void pipes(void)
{
    struct wait w;
    DWORD error;
    BOOL ret;
    pipe_open("pipe-make");
    ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
    wait_starts("pipe-read-wait", &w, pipe_io, FALSE);
    say("abcd");
    cb("pipe-read", ret, error, pipe_io);
    wait_ends("pipe-read-done", &w);

    /* fCancelPendingCallbacks with the read under way. */
    ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
    wait_starts("pipe-read-wait", &w, pipe_io, TRUE);
    say("abcd");
    cb("pipe-read-after-cancelling-wait", ret, error, pipe_io);
    wait_ends("pipe-read-cancelling-done", &w);
    wait_starts("pipe-idle-wait", &w, pipe_io, FALSE);
    wait_ends("pipe-idle-wait", &w);

    say("0123456789");
    ret = io_call(pipe_io, FALSE, server, 0, 4, &error);
    cb("pipe-read-more", ret, error, pipe_io);
    ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
    cb("pipe-read-rest", ret, error, pipe_io);

    ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
    printf("pipe-cancelioex ret=%d\n", CancelIoEx(server, &ov));
    cb("pipe-read-cancelled", ret, error, pipe_io);

    /* The callback under way: a wait waits for it, CloseThreadpoolIo not. */
    g_blocks = 1;
    ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
    say("abcd");
    cb("pipe-read-blocked", ret, error, pipe_io);
    wait_starts("pipe-blocked-wait", &w, pipe_io, FALSE);
    SetEvent(g_gate);
    wait_ends("pipe-blocked-done", &w);
    ResetEvent(g_gate);
    ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
    say("abcd");
    cb("pipe-read-blocked", ret, error, pipe_io);
    wait_starts("pipe-blocked-wait", &w, pipe_io, TRUE);
    SetEvent(g_gate);
    wait_ends("pipe-blocked-done", &w);
    g_blocks = 0;

    ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
    CloseHandle(client);
    cb("pipe-read-broken", ret, error, pipe_io);
    ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
    cb("pipe-read-after-broken", ret, error, pipe_io);
    CancelThreadpoolIo(pipe_io);
    CloseThreadpoolIo(pipe_io);
    CloseHandle(server);

    /* The handle closed with a read under way. */
    pipe_open("pipe2-make");
    ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
    CloseHandle(server);
    cb("pipe2-handle-closed", ret, error, pipe_io);
    wait_starts("pipe2-wait", &w, pipe_io, FALSE);
    wait_ends("pipe2-wait", &w);
    CloseThreadpoolIo(pipe_io);
    CloseHandle(client);

    /* An event with its low bit set asks for no packet. */
    pipe_open("pipe3-make");
    say("abcd");
    reset(0);
    ov.hEvent = (HANDLE)((ULONG_PTR)CreateEventA(NULL, TRUE, FALSE, NULL) | 1);
    StartThreadpoolIo(pipe_io);
    ret = ReadFile(server, buffer, 64, NULL, &ov);
    cb("pipe3-event-bit", ret, GetLastError(), pipe_io);
    CancelThreadpoolIo(pipe_io);
    CloseThreadpoolIo(pipe_io);
    CloseHandle(client);
    CloseHandle(server);
}

static void sockets(void)
{
    WSADATA data;
    SOCKET a = WSASocketW(AF_INET, SOCK_DGRAM, 0, NULL, 0, WSA_FLAG_OVERLAPPED), b = INVALID_SOCKET;
    struct sockaddr_in at = {0};
    int length = sizeof at, ret;
    DWORD flags = 0, error;
    WSABUF buf;
    PTP_IO io;
    if (a == INVALID_SOCKET) {
        WSAStartup(0x202, &data);
        a = WSASocketW(AF_INET, SOCK_DGRAM, 0, NULL, 0, WSA_FLAG_OVERLAPPED);
    }
    b = socket(AF_INET, SOCK_DGRAM, 0);
    at.sin_family = AF_INET;
    at.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(a, (struct sockaddr *)&at, sizeof at);
    getsockname(a, (struct sockaddr *)&at, &length);
    io = make("socket-make", (HANDLE)a);
    reset(0);
    buf.buf = buffer;
    buf.len = 64;
    StartThreadpoolIo(io);
    ret = WSARecv(a, &buf, 1, NULL, &flags, &ov, NULL);
    error = WSAGetLastError();
    sendto(b, "abc", 3, 0, (struct sockaddr *)&at, sizeof at);
    cb("socket-recv", ret == 0, error, io);
    reset(0);
    StartThreadpoolIo(io);
    flags = 0;
    ret = WSARecv(a, &buf, 1, NULL, &flags, &ov, NULL);
    error = WSAGetLastError();
    closesocket(a);
    cb("socket-closed", ret == 0, error, io);
    CloseThreadpoolIo(io);
    closesocket(b);
}

/* Cases that may end the process, each alone. */
static void alone(const char *name)
{
    DWORD error = 0;
    BOOL ret;
    struct wait w;
    if (!strcmp(name, "null-callback")) {
        make_with("null-callback", open_file(FILE_FLAG_OVERLAPPED), NULL);
        return;
    }
    if (!strcmp(name, "extra-cancel")) {
        HANDLE h = open_file(FILE_FLAG_OVERLAPPED);
        PTP_IO io = CreateThreadpoolIo(h, done, NULL, NULL);
        CancelThreadpoolIo(io);
        printf("extra-cancel back\n");
        return;
    }
    pipe_open("alone-make");
    if (!strcmp(name, "close-pending")) {
        /* The object closed with a read under way, which then ends. */
        ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
        CloseThreadpoolIo(pipe_io);
        printf("close-pending back\n");
        fflush(stdout);
        say("abcd");
        cb("close-pending-read", ret, error, pipe_io);
    } else if (!strcmp(name, "close-pending-cancel")) {
        ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
        CloseThreadpoolIo(pipe_io);
        CancelIoEx(server, &ov);
        cb("close-pending-cancel", ret, error, pipe_io);
    } else if (!strcmp(name, "close-running")) {
        LONG before;
        g_blocks = 1;
        ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
        say("abcd");
        cb("close-running", ret, error, pipe_io);
        before = g_calls;
        CloseThreadpoolIo(pipe_io);
        printf("close-running back calls=%ld\n", before);
        SetEvent(g_gate);
        Sleep(300);
        printf("close-running then calls=%ld\n", g_calls);
    } else if (!strcmp(name, "no-start")) {
        /* The I/O started without StartThreadpoolIo. */
        say("abcd");
        reset(0);
        ret = ReadFile(server, buffer, 64, NULL, &ov);
        cb("no-start", ret, GetLastError(), pipe_io);
    } else if (!strcmp(name, "extra-start")) {
        StartThreadpoolIo(pipe_io);
        wait_starts("extra-start-wait", &w, pipe_io, FALSE);
        CancelThreadpoolIo(pipe_io);
        wait_ends("extra-start-cancelled", &w);
    } else if (!strcmp(name, "two-starts")) {
        /* Two reads under way, one cancelled by CancelThreadpoolIo's count. */
        StartThreadpoolIo(pipe_io);
        ret = io_call(pipe_io, FALSE, server, 0, 64, &error);
        say("abcd");
        cb("two-starts-read", ret, error, pipe_io);
        wait_starts("two-starts-wait", &w, pipe_io, FALSE);
        CancelThreadpoolIo(pipe_io);
        wait_ends("two-starts-cancelled", &w);
    } else if (!strcmp(name, "wait-cancel-start")) {
        /* fCancelPendingCallbacks with a start and no I/O. */
        StartThreadpoolIo(pipe_io);
        wait_starts("wait-cancel-start", &w, pipe_io, TRUE);
        CancelThreadpoolIo(pipe_io);
        wait_ends("wait-cancel-start-cancelled", &w);
    }
}

int main(int argc, char **argv)
{
    const char *round = argc > 1 ? argv[1] : "main";
    SetErrorMode(SEM_NOGPFAULTERRORBOX | SEM_FAILCRITICALERRORS);
    g_main = GetCurrentThreadId();
    g_event = CreateEventA(NULL, TRUE, FALSE, NULL);
    g_gate = CreateEventA(NULL, TRUE, FALSE, NULL);
    if (strcmp(round, "main")) {
        alone(round);
    } else {
        refusals();
        files();
        pipes();
        sockets();
    }
    fflush(stdout);
    return 0;
}
