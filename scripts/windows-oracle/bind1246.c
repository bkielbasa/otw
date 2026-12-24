/* BindIoCompletionCallback (#1246): what the callback is given
 * (dwErrorCode, dwNumberOfBytesTransfered, lpOverlapped) and on which
 * thread, for overlapped I/O on a file and on a named pipe; and what the
 * call itself returns for handles it refuses.
 *
 * Each line: a case, what the call made returned (ret, GetLastError), then
 * the callback: "cb err=X bytes=N ov=same|other pool=1|0" (pool=1: not the
 * thread that started the I/O), or "cb none" when none came within a
 * second.
 *
 * cl /nologo /W3 /MT bind1246.c ws2_32.lib
 */
#include <winsock2.h>
#include <mswsock.h>
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>

#pragma comment(lib, "ws2_32.lib")

static HANDLE g_event;
static volatile LONG g_calls;
static DWORD g_err, g_bytes, g_tid, g_main;
static LPOVERLAPPED g_ov;

static VOID CALLBACK done(DWORD err, DWORD bytes, LPOVERLAPPED ov)
{
    g_err = err;
    g_bytes = bytes;
    g_ov = ov;
    g_tid = GetCurrentThreadId();
    InterlockedIncrement(&g_calls);
    SetEvent(g_event);
}

static void reset(OVERLAPPED *ov, DWORD offset)
{
    ZeroMemory(ov, sizeof *ov);
    ov->Offset = offset;
    ResetEvent(g_event);
}

/* The callback of the I/O just started with `ov`. */
static void cb(const char *label, BOOL ret, DWORD error, OVERLAPPED *ov)
{
    DWORD w = WaitForSingleObject(g_event, 1000);
    printf("%s ret=%d gle=%lu ", label, ret, ret ? 0 : error);
    if (w != WAIT_OBJECT_0) {
        printf("cb none\n");
        return;
    }
    printf("cb err=0x%lx bytes=%lu ov=%s pool=%d internal=0x%llx\n", g_err, g_bytes, g_ov == ov ? "same" : "other",
           g_tid != g_main, (unsigned long long)ov->Internal);
}

static void bindcb(const char *label, HANDLE h, ULONG flags)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = BindIoCompletionCallback(h, done, flags);
    printf("%s ret=%d gle=%lu\n", label, ret, ret ? 0 : GetLastError());
}

static HANDLE open_file(const char *path, DWORD flags)
{
    return CreateFileA(path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                       OPEN_ALWAYS, flags, NULL);
}

static void files(void)
{
    char dir[MAX_PATH], path[MAX_PATH];
    HANDLE h, plain, other, lock;
    OVERLAPPED ov;
    char buf[64];
    BOOL ret;
    DWORD gle;

    GetTempPathA(MAX_PATH, dir);
    sprintf(path, "%sbind1246.bin", dir);
    DeleteFileA(path);
    h = open_file(path, FILE_FLAG_OVERLAPPED);
    bindcb("file-bind", h, 0);

    reset(&ov, 0);
    ret = WriteFile(h, "0123456789", 10, NULL, &ov);
    gle = GetLastError();
    cb("file-write", ret, gle, &ov);

    reset(&ov, 2);
    ret = ReadFile(h, buf, 5, NULL, &ov);
    gle = GetLastError();
    cb("file-read", ret, gle, &ov);

    reset(&ov, 8);
    ret = ReadFile(h, buf, 5, NULL, &ov);
    gle = GetLastError();
    cb("file-read-short", ret, gle, &ov);

    reset(&ov, 100);
    ret = ReadFile(h, buf, 5, NULL, &ov);
    gle = GetLastError();
    cb("file-read-eof", ret, gle, &ov);

    reset(&ov, 10);
    ret = ReadFile(h, buf, 5, NULL, &ov);
    gle = GetLastError();
    cb("file-read-at-end", ret, gle, &ov);

    /* A read a lock of another handle refuses, and a write. */
    lock = open_file(path, 0);
    LockFile(lock, 0, 0, 4, 0);
    reset(&ov, 0);
    ret = ReadFile(h, buf, 3, NULL, &ov);
    gle = GetLastError();
    cb("file-read-locked", ret, gle, &ov);
    reset(&ov, 0);
    ret = WriteFile(h, "ab", 2, NULL, &ov);
    gle = GetLastError();
    cb("file-write-locked", ret, gle, &ov);
    UnlockFile(lock, 0, 0, 4, 0);
    CloseHandle(lock);

    /* An event with its low bit set asks for no packet. */
    reset(&ov, 0);
    ov.hEvent = (HANDLE)((ULONG_PTR)CreateEventA(NULL, TRUE, FALSE, NULL) | 1);
    ret = WriteFile(h, "01", 2, NULL, &ov);
    gle = GetLastError();
    cb("file-write-event-bit", ret, gle, &ov);
    CloseHandle((HANDLE)((ULONG_PTR)ov.hEvent & ~1));

    /* Done in the call with FILE_SKIP_COMPLETION_PORT_ON_SUCCESS. */
    printf("file-skip-mode ret=%d\n", SetFileCompletionNotificationModes(h, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS));
    reset(&ov, 0);
    ret = WriteFile(h, "01", 2, NULL, &ov);
    gle = GetLastError();
    cb("file-write-skip", ret, gle, &ov);
    reset(&ov, 0);
    ret = ReadFile(h, buf, 2, NULL, &ov);
    gle = GetLastError();
    cb("file-read-skip", ret, gle, &ov);
    reset(&ov, 100);
    ret = ReadFile(h, buf, 2, NULL, &ov);
    gle = GetLastError();
    cb("file-read-eof-skip", ret, gle, &ov);

    /* Bound again; to a port after; a duplicate. */
    bindcb("file-bind-again", h, 0);
    SetLastError(0xdead);
    printf("file-port-after ret=%d gle=%lu\n", CreateIoCompletionPort(h, NULL, 1, 0) != NULL, GetLastError());
    {
        HANDLE dup;
        DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &dup, 0, FALSE, DUPLICATE_SAME_ACCESS);
        bindcb("file-bind-duplicate", dup, 0);
        reset(&ov, 0);
        ret = WriteFile(dup, "01", 2, NULL, &ov);
        gle = GetLastError();
        cb("file-write-duplicate", ret, gle, &ov);
        CloseHandle(dup);
    }
    CloseHandle(h);

    /* Not overlapped; bound to a port before; flags. */
    plain = open_file(path, 0);
    bindcb("file-bind-plain", plain, 0);
    CloseHandle(plain);
    other = open_file(path, FILE_FLAG_OVERLAPPED);
    SetLastError(0xdead);
    printf("file-port-before ret=%d gle=%lu\n", CreateIoCompletionPort(other, NULL, 1, 0) != NULL, GetLastError());
    bindcb("file-bind-ported", other, 0);
    CloseHandle(other);
    other = open_file(path, FILE_FLAG_OVERLAPPED);
    bindcb("file-bind-flags1", other, 1);
    bindcb("file-bind-flags1-again", other, 1);
    reset(&ov, 0);
    ret = WriteFile(other, "01", 2, NULL, &ov);
    gle = GetLastError();
    cb("file-write-flags1", ret, gle, &ov);
    CloseHandle(other);
    other = open_file(path, FILE_FLAG_OVERLAPPED);
    bindcb("file-bind-flags-high", other, 0x80000000);
    CloseHandle(other);

    bindcb("bind-null", NULL, 0);
    bindcb("bind-invalid", INVALID_HANDLE_VALUE, 0);
    bindcb("bind-event", g_event, 0);
    {
        HANDLE port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
        bindcb("bind-port", port, 0);
        CloseHandle(port);
    }
    other = open_file(path, FILE_FLAG_OVERLAPPED);
    SetLastError(0xdead);
    printf("bind-null-function ret=%d gle=%lu\n", BindIoCompletionCallback(other, NULL, 0), GetLastError());
    CloseHandle(other);
    DeleteFileA(path);
}

static void pipes(void)
{
    const char *name = "\\\\.\\pipe\\bind1246";
    HANDLE server, client;
    OVERLAPPED ov;
    char buf[64];
    BOOL ret;
    DWORD gle, n;

    server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 4, 512,
                              512, 0, NULL);
    bindcb("pipe-bind", server, 0);

    reset(&ov, 0);
    ret = ConnectNamedPipe(server, &ov);
    gle = GetLastError();
    printf("pipe-connect-call ret=%d gle=%lu\n", ret, ret ? 0 : gle);
    client = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    cb("pipe-connect", ret, gle, &ov);

    reset(&ov, 0);
    ret = ReadFile(server, buf, sizeof buf, NULL, &ov);
    gle = GetLastError();
    WriteFile(client, "abcd", 4, &n, NULL);
    cb("pipe-read", ret, gle, &ov);

    /* Data there already: done in the call. */
    WriteFile(client, "xyz", 3, &n, NULL);
    reset(&ov, 0);
    ret = ReadFile(server, buf, sizeof buf, NULL, &ov);
    gle = GetLastError();
    cb("pipe-read-ready", ret, gle, &ov);

    /* A message longer than the buffer. */
    WriteFile(client, "0123456789", 10, &n, NULL);
    reset(&ov, 0);
    ret = ReadFile(server, buf, 4, NULL, &ov);
    gle = GetLastError();
    cb("pipe-read-more", ret, gle, &ov);
    reset(&ov, 0);
    ret = ReadFile(server, buf, sizeof buf, NULL, &ov);
    gle = GetLastError();
    cb("pipe-read-rest", ret, gle, &ov);

    reset(&ov, 0);
    ret = WriteFile(server, "hi", 2, NULL, &ov);
    gle = GetLastError();
    cb("pipe-write", ret, gle, &ov);
    ReadFile(client, buf, sizeof buf, &n, NULL);

    reset(&ov, 0);
    ret = ReadFile(server, buf, sizeof buf, NULL, &ov);
    gle = GetLastError();
    printf("pipe-cancel-call ret=%d gle=%lu cancel=%d\n", ret, ret ? 0 : gle, CancelIoEx(server, &ov));
    cb("pipe-cancel", ret, gle, &ov);

    reset(&ov, 0);
    ret = ReadFile(server, buf, sizeof buf, NULL, &ov);
    gle = GetLastError();
    printf("pipe-cancelio-call ret=%d gle=%lu cancel=%d\n", ret, ret ? 0 : gle, CancelIo(server));
    cb("pipe-cancelio", ret, gle, &ov);

    reset(&ov, 0);
    ret = ReadFile(server, buf, sizeof buf, NULL, &ov);
    gle = GetLastError();
    CloseHandle(client);
    cb("pipe-broken", ret, gle, &ov);

    reset(&ov, 0);
    ret = ReadFile(server, buf, sizeof buf, NULL, &ov);
    gle = GetLastError();
    cb("pipe-read-after-broken", ret, gle, &ov);
    CloseHandle(server);

    /* The handle closed with a read pending. */
    server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 4, 512, 512, 0, NULL);
    bindcb("pipe2-bind", server, 0);
    client = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    reset(&ov, 0);
    ret = ConnectNamedPipe(server, &ov);
    gle = GetLastError();
    cb("pipe2-connect-there", ret, gle, &ov);
    reset(&ov, 0);
    ret = ReadFile(server, buf, sizeof buf, NULL, &ov);
    gle = GetLastError();
    CloseHandle(server);
    cb("pipe2-closed-pending", ret, gle, &ov);
    CloseHandle(client);

    /* A client end opened overlapped. */
    server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 4, 512, 512, 0, NULL);
    bindcb("pipe3-bind-plain-server", server, 0);
    client = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
    bindcb("pipe3-bind-client", client, 0);
    reset(&ov, 0);
    ret = ReadFile(client, buf, sizeof buf, NULL, &ov);
    gle = GetLastError();
    WriteFile(server, "q", 1, &n, NULL);
    cb("pipe3-client-read", ret, gle, &ov);
    CloseHandle(client);
    CloseHandle(server);

    {
        HANDLE r, w;
        CreatePipe(&r, &w, NULL, 0);
        bindcb("anon-bind", r, 0);
        CloseHandle(r);
        CloseHandle(w);
    }
}

static void sockets(void)
{
    WSADATA wsa;
    SOCKET s, t;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    s = WSASocketA(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    bindcb("socket-bind", (HANDLE)s, 0);
    bindcb("socket-bind-again", (HANDLE)s, 0);
    closesocket(s);
    t = WSASocketA(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, 0);
    bindcb("socket-bind-plain", (HANDLE)t, 0);
    closesocket(t);
}

/* Round iocp1517 (#1517): overlapped WSARecv, WSASend, ReadFile and
 * WriteFile of a socket of a loopback TCP pair, bound to a completion port
 * (CreateIoCompletionPort), to an event only, or to the pool
 * (BindIoCompletionCallback): what the call returns, what it writes to
 * the byte count (0xdead before) and the OVERLAPPED, and the packet that
 * comes (GetQueuedCompletionStatus: its result, error, bytes, key, the
 * OVERLAPPED's Internal and InternalHigh), for data there already, data
 * that comes later, two buffers, two receives pending, a cancel, a
 * graceful close, a reset and the socket closed under a receive.
 *
 * Each line: "iocp-CASE ret=R gle=G n=N flags=F internal=X" (as the call
 * left them), then "before=X" (Internal 100 ms after what ends it, before
 * the packet is taken) and "pkt ok=.. gle=.. bytes=.. key=.. ov=same|other
 * internal=.. high=.." or "pkt none" (none within a second). */
static HANDLE g_port;
static SOCKET g_listener;

static void pair(SOCKET *a, SOCKET *c, ULONG_PTR key)
{
    struct sockaddr_in sa;
    int len = sizeof sa;
    getsockname(g_listener, (struct sockaddr *)&sa, &len);
    *c = WSASocketA(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    connect(*c, (struct sockaddr *)&sa, sizeof sa);
    *a = accept(g_listener, NULL, NULL);
    if (key)
        CreateIoCompletionPort((HANDLE)*a, g_port, key, 0);
}

static DWORD g_n, g_flags;
static int g_ret, g_gle;

static void wrecv(SOCKET s, char *buf, ULONG len, OVERLAPPED *ov)
{
    WSABUF b;
    b.len = len;
    b.buf = buf;
    g_n = 0xdead;
    g_flags = 0;
    g_ret = WSARecv(s, &b, 1, &g_n, &g_flags, ov, NULL);
    g_gle = g_ret ? WSAGetLastError() : 0;
}

static void wsend(SOCKET s, const char *text, OVERLAPPED *ov)
{
    WSABUF b;
    b.len = (ULONG)strlen(text);
    b.buf = (char *)text;
    g_n = 0xdead;
    g_flags = 0;
    g_ret = WSASend(s, &b, 1, &g_n, 0, ov, NULL);
    g_gle = g_ret ? WSAGetLastError() : 0;
}

static void call_line(const char *label, OVERLAPPED *ov)
{
    printf("iocp-%s ret=%d gle=%d n=%lu flags=%lu internal=0x%llx ", label, g_ret, g_gle, g_n, g_flags,
           (unsigned long long)ov->Internal);
}

static void pkt_line(OVERLAPPED *ov)
{
    DWORD bytes = 0xdead, e;
    ULONG_PTR key = 0;
    LPOVERLAPPED got = NULL;
    BOOL ok;
    Sleep(100);
    printf("before=0x%llx ", (unsigned long long)ov->Internal);
    ok = GetQueuedCompletionStatus(g_port, &bytes, &key, &got, 1000);
    e = GetLastError();
    if (!ok && got == NULL) {
        printf("pkt none\n");
        return;
    }
    printf("pkt ok=%d gle=%lu bytes=%lu key=0x%lx ov=%s internal=0x%llx high=%llu\n", ok, ok ? 0 : e, bytes,
           (unsigned long)key, got == ov ? "same" : "other", (unsigned long long)got->Internal,
           (unsigned long long)got->InternalHigh);
}

static void drain(SOCKET c)
{
    char buf[64];
    recv(c, buf, sizeof buf, 0);
}

static void reset_socket(SOCKET c)
{
    struct linger l;
    l.l_onoff = 1;
    l.l_linger = 0;
    setsockopt(c, SOL_SOCKET, SO_LINGER, (char *)&l, sizeof l);
    closesocket(c);
}

static void iocp1517(void)
{
    struct sockaddr_in sa;
    SOCKET a, c;
    OVERLAPPED ov, ov2;
    char buf[64], buf2[64];
    HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL);
    DWORD n, flags;
    BOOL ret;

    g_port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    g_listener = socket(AF_INET, SOCK_STREAM, 0);
    ZeroMemory(&sa, sizeof sa);
    sa.sin_family = AF_INET;
    sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(g_listener, (struct sockaddr *)&sa, sizeof sa);
    listen(g_listener, 8);

    pair(&a, &c, 0x11);
    send(c, "abc", 3, 0);
    Sleep(100);
    ZeroMemory(&ov, sizeof ov);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("recv-ready", &ov);
    pkt_line(&ov);

    ZeroMemory(&ov, sizeof ov);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("recv-pending", &ov);
    send(c, "hello", 5, 0);
    pkt_line(&ov);

    ZeroMemory(&ov, sizeof ov);
    wsend(a, "xyz", &ov);
    call_line("send", &ov);
    pkt_line(&ov);
    drain(c);

    {
        WSABUF b[2];
        b[0].len = 2;
        b[0].buf = "ab";
        b[1].len = 3;
        b[1].buf = "cde";
        ZeroMemory(&ov, sizeof ov);
        g_n = 0xdead;
        g_flags = 0;
        g_ret = WSASend(a, b, 2, &g_n, 0, &ov, NULL);
        g_gle = g_ret ? WSAGetLastError() : 0;
        call_line("send-two-buffers", &ov);
        pkt_line(&ov);
        Sleep(50);
        n = recv(c, buf, sizeof buf, 0);
        printf("iocp-send-two-buffers-peer got=%.*s\n", (int)n, buf);

        ZeroMemory(buf, sizeof buf);
        ZeroMemory(buf2, sizeof buf2);
        b[0].len = 2;
        b[0].buf = buf;
        b[1].len = 64;
        b[1].buf = buf2;
        ZeroMemory(&ov, sizeof ov);
        g_n = 0xdead;
        g_flags = 0;
        g_ret = WSARecv(a, b, 2, &g_n, &g_flags, &ov, NULL);
        g_gle = g_ret ? WSAGetLastError() : 0;
        call_line("recv-two-buffers", &ov);
        send(c, "abcdef", 6, 0);
        pkt_line(&ov);
        printf("iocp-recv-two-buffers-got first=%s second=%s\n", buf, buf2);
    }

    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    SetEvent(ev);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("recv-event", &ov);
    printf("event-at-call=%lu ", WaitForSingleObject(ev, 0));
    n = 0xdead;
    flags = 0xdead;
    ret = WSAGetOverlappedResult(a, &ov, &n, FALSE, &flags);
    printf("result-at-call=%d gle=%d n=%lu ", ret, ret ? 0 : WSAGetLastError(), n);
    send(c, "q", 1, 0);
    Sleep(100);
    printf("event=%lu ", WaitForSingleObject(ev, 0));
    n = 0xdead;
    flags = 0xdead;
    ret = WSAGetOverlappedResult(a, &ov, &n, FALSE, &flags);
    printf("result=%d gle=%d n=%lu flags=%lu ", ret, ret ? 0 : WSAGetLastError(), n, flags);
    pkt_line(&ov);

    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    wrecv(a, buf, sizeof buf, &ov);
    call_line("cancel", &ov);
    printf("cancel=%d ", CancelIoEx((HANDLE)a, &ov));
    pkt_line(&ov);
    n = 0xdead;
    flags = 0xdead;
    ret = WSAGetOverlappedResult(a, &ov, &n, FALSE, &flags);
    printf("iocp-cancel-result ret=%d gle=%d n=%lu event=%lu\n", ret, ret ? 0 : WSAGetLastError(), n,
           WaitForSingleObject(ev, 0));

    ZeroMemory(&ov, sizeof ov);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("cancelio", &ov);
    printf("cancel=%d ", CancelIo((HANDLE)a));
    pkt_line(&ov);

    send(c, "e", 1, 0);
    Sleep(100);
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = (HANDLE)((ULONG_PTR)ev | 1);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("recv-event-bit", &ov);
    pkt_line(&ov);

    ZeroMemory(&ov, sizeof ov);
    ZeroMemory(&ov2, sizeof ov2);
    wrecv(a, buf, 2, &ov);
    call_line("recv-first-of-two", &ov);
    printf("\n");
    wrecv(a, buf2, sizeof buf2, &ov2);
    call_line("recv-second-of-two", &ov2);
    send(c, "abcdef", 6, 0);
    pkt_line(&ov);
    printf("iocp-recv-two-next ");
    pkt_line(&ov2);

    ZeroMemory(&ov, sizeof ov);
    g_n = 0xdead;
    g_flags = 0;
    g_ret = ReadFile((HANDLE)a, buf, sizeof buf, NULL, &ov);
    g_gle = g_ret ? 0 : GetLastError();
    call_line("readfile", &ov);
    send(c, "rf", 2, 0);
    pkt_line(&ov);

    ZeroMemory(&ov, sizeof ov);
    g_n = 0xdead;
    g_flags = 0;
    g_ret = WriteFile((HANDLE)a, "wf", 2, NULL, &ov);
    g_gle = g_ret ? 0 : GetLastError();
    call_line("writefile", &ov);
    pkt_line(&ov);
    drain(c);

    printf("iocp-skip-mode ret=%d\n", SetFileCompletionNotificationModes((HANDLE)a, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS));
    send(c, "s", 1, 0);
    Sleep(100);
    ZeroMemory(&ov, sizeof ov);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("recv-ready-skip", &ov);
    pkt_line(&ov);
    ZeroMemory(&ov, sizeof ov);
    wsend(a, "s", &ov);
    call_line("send-skip", &ov);
    pkt_line(&ov);
    drain(c);
    ZeroMemory(&ov, sizeof ov);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("recv-pending-skip", &ov);
    send(c, "t", 1, 0);
    pkt_line(&ov);
    closesocket(a);
    closesocket(c);

    pair(&a, &c, 0x22);
    ZeroMemory(&ov, sizeof ov);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("graceful", &ov);
    shutdown(c, SD_SEND);
    pkt_line(&ov);
    ZeroMemory(&ov, sizeof ov);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("recv-after-graceful", &ov);
    pkt_line(&ov);
    ZeroMemory(&ov, sizeof ov);
    wsend(a, "gs", &ov);
    call_line("send-after-graceful", &ov);
    pkt_line(&ov);
    closesocket(a);
    closesocket(c);

    pair(&a, &c, 0x33);
    ZeroMemory(&ov, sizeof ov);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("reset", &ov);
    reset_socket(c);
    pkt_line(&ov);
    ZeroMemory(&ov, sizeof ov);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("recv-after-reset", &ov);
    pkt_line(&ov);
    ZeroMemory(&ov, sizeof ov);
    wsend(a, "rs", &ov);
    call_line("send-after-reset", &ov);
    pkt_line(&ov);
    closesocket(a);

    pair(&a, &c, 0x44);
    ZeroMemory(&ov, sizeof ov);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("closed-pending", &ov);
    closesocket(a);
    pkt_line(&ov);
    closesocket(c);

    /* Bound to no port: the event and the OVERLAPPED. */
    pair(&a, &c, 0);
    send(c, "u", 1, 0);
    Sleep(100);
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    ResetEvent(ev);
    wrecv(a, buf, sizeof buf, &ov);
    call_line("unbound-ready", &ov);
    printf("high=%llu event=%lu\n", (unsigned long long)ov.InternalHigh, WaitForSingleObject(ev, 0));
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    wrecv(a, buf, sizeof buf, &ov);
    call_line("unbound-pending", &ov);
    send(c, "uv", 2, 0);
    Sleep(100);
    printf("internal=0x%llx high=%llu event=%lu\n", (unsigned long long)ov.Internal,
           (unsigned long long)ov.InternalHigh, WaitForSingleObject(ev, 0));
    ZeroMemory(&ov, sizeof ov);
    wsend(a, "us", &ov);
    call_line("unbound-send", &ov);
    printf("high=%llu\n", (unsigned long long)ov.InternalHigh);
    drain(c);
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    wrecv(a, buf, sizeof buf, &ov);
    call_line("unbound-reset", &ov);
    reset_socket(c);
    Sleep(100);
    n = 0xdead;
    ret = WSAGetOverlappedResult(a, &ov, &n, FALSE, &flags);
    printf("internal=0x%llx event=%lu result=%d gle=%d n=%lu\n", (unsigned long long)ov.Internal,
           WaitForSingleObject(ev, 0), ret, ret ? 0 : WSAGetLastError(), n);
    closesocket(a);

    /* BindIoCompletionCallback's pool. */
    pair(&a, &c, 0);
    bindcb("iocp-pool-bind", (HANDLE)a, 0);
    reset(&ov, 0);
    wrecv(a, buf, sizeof buf, &ov);
    send(c, "pool", 4, 0);
    cb("iocp-pool-recv", g_ret == 0, g_gle, &ov);
    reset(&ov, 0);
    wsend(a, "ps", &ov);
    cb("iocp-pool-send", g_ret == 0, g_gle, &ov);
    drain(c);
    reset(&ov, 0);
    wrecv(a, buf, sizeof buf, &ov);
    CancelIoEx((HANDLE)a, &ov);
    cb("iocp-pool-cancel", g_ret == 0, g_gle, &ov);
    reset(&ov, 0);
    wrecv(a, buf, sizeof buf, &ov);
    shutdown(c, SD_SEND);
    cb("iocp-pool-graceful", g_ret == 0, g_gle, &ov);
    closesocket(a);
    closesocket(c);
    pair(&a, &c, 0);
    bindcb("iocp-pool-bind2", (HANDLE)a, 0);
    reset(&ov, 0);
    wrecv(a, buf, sizeof buf, &ov);
    reset_socket(c);
    cb("iocp-pool-reset", g_ret == 0, g_gle, &ov);
    reset(&ov, 0);
    wrecv(a, buf, sizeof buf, &ov);
    cb("iocp-pool-after-reset", g_ret == 0, g_gle, &ov);
    closesocket(a);
    pair(&a, &c, 0);
    bindcb("iocp-pool-bind3", (HANDLE)a, 0);
    reset(&ov, 0);
    wrecv(a, buf, sizeof buf, &ov);
    closesocket(a);
    cb("iocp-pool-closed-pending", g_ret == 0, g_gle, &ov);
    closesocket(c);
    printf("iocp-calls=%ld\n", g_calls);
}

/* Round ex1531 (#1531): the Microsoft extension functions of a loopback
 * TCP or UDP socket: how WSAIoctl(SIO_GET_EXTENSION_FUNCTION_POINTER)
 * hands them out, then AcceptEx (with and without first data),
 * GetAcceptExSockaddrs, ConnectEx (with and without data), DisconnectEx,
 * overlapped WSARecvFrom/WSASendTo, WSARecvMsg and WSASendMsg, and how each
 * ends: the call ("ex-CASE ret= gle= n= internal="), then x_pkt's
 * "before= pkt ..." (no "before=" for what Windows takes seconds over).
 * Each case has an OVERLAPPED of its own; a packet for another one that
 * comes first is printed as "stray(...)" before the case's own. Ports are
 * the system's: a dump of bytes writes the listener's port as LLLL and the
 * peer's as RRRR. */
static int x_ret, x_gle;
static DWORD x_n;

static void x_line(const char *label, OVERLAPPED *ov)
{
    printf("ex-%s ret=%d gle=%d n=%lu internal=0x%llx ", label, x_ret, x_gle, x_n, (unsigned long long)ov->Internal);
}

static void x_bool(BOOL ret)
{
    x_ret = ret;
    x_gle = ret ? 0 : WSAGetLastError();
}

static void x_int(int ret)
{
    x_ret = ret;
    x_gle = ret ? WSAGetLastError() : 0;
}

static OVERLAPPED x_ovs[128];
static int x_next;

/* An OVERLAPPED no case used before. */
static OVERLAPPED *fresh(void)
{
    OVERLAPPED *ov = &x_ovs[x_next++ % 128];
    ZeroMemory(ov, sizeof *ov);
    return ov;
}

/* The packet of `ov` within `ms` (after 100 ms and "before=" if `before`);
 * packets of other cases first are "stray(...)". */
static void x_pkt(OVERLAPPED *ov, DWORD ms, int before)
{
    DWORD bytes, e;
    ULONG_PTR key;
    LPOVERLAPPED got;
    BOOL ok;
    if (before) {
        Sleep(100);
        printf("before=0x%llx ", (unsigned long long)ov->Internal);
    }
    for (;;) {
        bytes = 0xdead;
        key = 0;
        got = NULL;
        ok = GetQueuedCompletionStatus(g_port, &bytes, &key, &got, ms);
        e = GetLastError();
        if (!ok && got == NULL) {
            printf("pkt none\n");
            return;
        }
        if (got == ov)
            break;
        printf("stray(case=%d ok=%d gle=%lu bytes=%lu key=0x%lx) ", (int)(got - x_ovs), ok, ok ? 0 : e, bytes,
               (unsigned long)key);
    }
    printf("pkt ok=%d gle=%lu bytes=%lu key=0x%lx ov=same internal=0x%llx high=%llu\n", ok, ok ? 0 : e, bytes,
           (unsigned long)key, (unsigned long long)got->Internal, (unsigned long long)got->InternalHigh);
}

/* What is left in the port: printed as "ex-left ...". */
static void x_drain(const char *where)
{
    DWORD bytes;
    ULONG_PTR key;
    LPOVERLAPPED got;
    BOOL ok;
    for (;;) {
        got = NULL;
        ok = GetQueuedCompletionStatus(g_port, &bytes, &key, &got, 200);
        if (!ok && got == NULL)
            return;
        printf("ex-left-%s case=%d ok=%d gle=%lu bytes=%lu key=0x%lx internal=0x%llx\n", where, (int)(got - x_ovs), ok,
               ok ? 0 : GetLastError(), bytes, (unsigned long)key, (unsigned long long)got->Internal);
    }
}

/* Datagrams left for `u`, read and printed ("ex-flushed ..."). */
static void flush_udp(SOCKET u)
{
    char b[64];
    fd_set set;
    struct timeval tv = {0, 200000};
    for (;;) {
        int r;
        FD_ZERO(&set);
        FD_SET(u, &set);
        if (select(0, &set, NULL, NULL, &tv) != 1)
            return;
        r = recv(u, b, sizeof b, 0);
        printf("ex-flushed r=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
        if (r < 0 && WSAGetLastError() != WSAECONNRESET && WSAGetLastError() != WSAEMSGSIZE)
            return;
    }
}

/* Whether `s` has something to read (or a connection) within a second. */
static int ready(SOCKET s)
{
    fd_set set;
    struct timeval tv = {1, 0};
    if (s == INVALID_SOCKET)
        return 0;
    FD_ZERO(&set);
    FD_SET(s, &set);
    return select(0, &set, NULL, NULL, &tv) == 1;
}

static void *x_ptr(const char *label, SOCKET s, GUID g, DWORD out_len)
{
    void *fn = NULL;
    DWORD got = 0xdead;
    int r = WSAIoctl(s, SIO_GET_EXTENSION_FUNCTION_POINTER, &g, sizeof g, &fn, out_len, &got, NULL, NULL);
    printf("ex-ptr-%s ret=%d gle=%d got=%lu null=%d\n", label, r, r ? WSAGetLastError() : 0, got, fn == NULL);
    return fn;
}

static unsigned short port_of(SOCKET s, int peer)
{
    struct sockaddr_in sa;
    int len = sizeof sa;
    ZeroMemory(&sa, sizeof sa);
    if ((peer ? getpeername(s, (struct sockaddr *)&sa, &len) : getsockname(s, (struct sockaddr *)&sa, &len)) != 0)
        return 0;
    return ntohs(sa.sin_port);
}

static void dump(const char *label, const unsigned char *p, int n, unsigned short lport, unsigned short rport)
{
    int i;
    printf("%s=", label);
    for (i = 0; i < n; i++) {
        unsigned short two = i + 1 < n ? (unsigned short)((p[i] << 8) | p[i + 1]) : 0;
        if (i + 1 < n && lport && two == lport) {
            printf("LLLL");
            i++;
        } else if (i + 1 < n && rport && two == rport) {
            printf("RRRR");
            i++;
        } else {
            printf("%02x", p[i]);
        }
    }
    printf(" ");
}

/* getpeername and getsockname: "R/G" and whether the port is `want`. */
static void names(const char *label, SOCKET s, unsigned short peer, unsigned short self)
{
    struct sockaddr_in sa;
    int len = sizeof sa, r;
    r = getpeername(s, (struct sockaddr *)&sa, &len);
    printf("%s-peer=%d/%d", label, r, r ? WSAGetLastError() : 0);
    if (!r)
        printf("/%d", ntohs(sa.sin_port) == peer);
    len = sizeof sa;
    r = getsockname(s, (struct sockaddr *)&sa, &len);
    printf(" %s-name=%d/%d", label, r, r ? WSAGetLastError() : 0);
    if (!r)
        printf("/%d", self == 0 || ntohs(sa.sin_port) == self);
    printf(" ");
}

static void connect_time(const char *label, SOCKET s)
{
    DWORD t = 0xdead;
    int len = sizeof t;
    int r = getsockopt(s, SOL_SOCKET, SO_CONNECT_TIME, (char *)&t, &len);
    printf("%s=%d/%d/0x%lx/%d ", label, r, r ? WSAGetLastError() : 0, t, len);
}

static SOCKET x_listener(ULONG_PTR key, struct sockaddr_in *sa)
{
    int len = sizeof *sa;
    SOCKET l = WSASocketA(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    ZeroMemory(sa, sizeof *sa);
    sa->sin_family = AF_INET;
    sa->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(l, (struct sockaddr *)sa, sizeof *sa);
    listen(l, 8);
    getsockname(l, (struct sockaddr *)sa, &len);
    if (key)
        CreateIoCompletionPort((HANDLE)l, g_port, key, 0);
    return l;
}

static SOCKET x_socket(int type, ULONG_PTR key)
{
    SOCKET s = WSASocketA(AF_INET, type, type == SOCK_STREAM ? IPPROTO_TCP : IPPROTO_UDP, NULL, 0, WSA_FLAG_OVERLAPPED);
    if (key)
        CreateIoCompletionPort((HANDLE)s, g_port, key, 0);
    return s;
}

static void bind_any(SOCKET s, ULONG address)
{
    struct sockaddr_in sa;
    ZeroMemory(&sa, sizeof sa);
    sa.sin_family = AF_INET;
    sa.sin_addr.s_addr = htonl(address);
    bind(s, (struct sockaddr *)&sa, sizeof sa);
}

static SOCKET x_client(struct sockaddr_in *to)
{
    SOCKET c = socket(AF_INET, SOCK_STREAM, 0);
    connect(c, (struct sockaddr *)to, sizeof *to);
    return c;
}

/* A loopback port no one listens on. */
static struct sockaddr_in closed_port(void)
{
    struct sockaddr_in sa;
    int len = sizeof sa;
    SOCKET t = socket(AF_INET, SOCK_STREAM, 0);
    ZeroMemory(&sa, sizeof sa);
    sa.sin_family = AF_INET;
    sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(t, (struct sockaddr *)&sa, sizeof sa);
    getsockname(t, (struct sockaddr *)&sa, &len);
    closesocket(t);
    return sa;
}

static void ex1531(void)
{
    GUID g_accept = WSAID_ACCEPTEX, g_connect = WSAID_CONNECTEX, g_addrs = WSAID_GETACCEPTEXSOCKADDRS;
    GUID g_disconnect = WSAID_DISCONNECTEX, g_transmit = WSAID_TRANSMITFILE, g_packets = WSAID_TRANSMITPACKETS;
    GUID g_recvmsg = WSAID_WSARECVMSG, g_sendmsg = WSAID_WSASENDMSG, g_none = {0x12345678, 1, 2, {3, 4, 5, 6, 7, 8, 9, 10}};
    LPFN_ACCEPTEX acceptex;
    LPFN_CONNECTEX connectex;
    LPFN_GETACCEPTEXSOCKADDRS addrs;
    LPFN_DISCONNECTEX disconnectex;
    LPFN_WSARECVMSG recvmsg_;
    HMODULE mswsock;
    struct sockaddr_in lsa, dead;
    SOCKET t, u, l, a, c, s;
    OVERLAPPED *ov;
    HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL);
    unsigned char buf[256];
    char text[64];
    DWORD n, flags;
    BOOL ret;
    int r, len;
    unsigned short lport, cport;

    g_port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);

    /* The lookup, and the GUIDs as the SDK's header has them. */
    {
        struct { const char *name; GUID *g; } all[] = {{"acceptex", &g_accept}, {"connectex", &g_connect},
            {"getacceptexsockaddrs", &g_addrs}, {"disconnectex", &g_disconnect}, {"transmitfile", &g_transmit},
            {"transmitpackets", &g_packets}, {"wsarecvmsg", &g_recvmsg}, {"wsasendmsg", &g_sendmsg}};
        int i;
        for (i = 0; i < (int)(sizeof all / sizeof all[0]); i++) {
            printf("ex-guid-%s ", all[i].name);
            dump("bytes", (const unsigned char *)all[i].g, 16, 0, 0);
            printf("\n");
        }
    }
    t = x_socket(SOCK_STREAM, 0);
    u = x_socket(SOCK_DGRAM, 0);
    acceptex = (LPFN_ACCEPTEX)x_ptr("acceptex", t, g_accept, sizeof(void *));
    connectex = (LPFN_CONNECTEX)x_ptr("connectex", t, g_connect, sizeof(void *));
    addrs = (LPFN_GETACCEPTEXSOCKADDRS)x_ptr("getacceptexsockaddrs", t, g_addrs, sizeof(void *));
    disconnectex = (LPFN_DISCONNECTEX)x_ptr("disconnectex", t, g_disconnect, sizeof(void *));
    x_ptr("transmitfile", t, g_transmit, sizeof(void *));
    x_ptr("transmitpackets", t, g_packets, sizeof(void *));
    recvmsg_ = (LPFN_WSARECVMSG)x_ptr("wsarecvmsg", t, g_recvmsg, sizeof(void *));
    x_ptr("wsasendmsg", t, g_sendmsg, sizeof(void *));
    x_ptr("unknown", t, g_none, sizeof(void *));
    x_ptr("short", t, g_accept, 2);
    x_ptr("udp-acceptex", u, g_accept, sizeof(void *));
    x_ptr("udp-connectex", u, g_connect, sizeof(void *));
    x_ptr("udp-wsarecvmsg", u, g_recvmsg, sizeof(void *));
    {
        void *fn = (void *)1;
        DWORD got = 0xdead;
        r = WSAIoctl(t, SIO_GET_EXTENSION_FUNCTION_POINTER, NULL, 0, &fn, sizeof fn, &got, NULL, NULL);
        printf("ex-ptr-no-guid ret=%d gle=%d got=%lu\n", r, r ? WSAGetLastError() : 0, got);
    }
    mswsock = LoadLibraryA("mswsock.dll");
    printf("ex-exports acceptex=%s getacceptexsockaddrs=%s transmitfile=%s connectex=%s disconnectex=%s wsarecvmsg=%s\n",
           GetProcAddress(mswsock, "AcceptEx") == NULL ? "none" : GetProcAddress(mswsock, "AcceptEx") == (FARPROC)acceptex ? "same" : "other",
           GetProcAddress(mswsock, "GetAcceptExSockaddrs") == NULL ? "none" : GetProcAddress(mswsock, "GetAcceptExSockaddrs") == (FARPROC)addrs ? "same" : "other",
           GetProcAddress(mswsock, "TransmitFile") == NULL ? "none" : "some",
           GetProcAddress(mswsock, "ConnectEx") == NULL ? "none" : "some",
           GetProcAddress(mswsock, "DisconnectEx") == NULL ? "none" : "some",
           GetProcAddress(mswsock, "WSARecvMsg") == NULL ? "none" : "some");
    connect_time("ex-time-fresh", t);
    printf("\n");
    closesocket(t);
    closesocket(u);
    if (!acceptex || !connectex || !addrs || !disconnectex || !recvmsg_)
        return;

    /* AcceptEx: a connection there already, no first data. */
    l = x_listener(0x51, &lsa);
    lport = ntohs(lsa.sin_port);
    c = x_client(&lsa);
    cport = port_of(c, 0);
    Sleep(100);
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    memset(buf, 0xcc, sizeof buf);
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 0, sizeof(struct sockaddr_in) + 16, sizeof(struct sockaddr_in) + 16, &x_n, ov));
    x_line("accept-ready", ov);
    x_pkt(ov, 1000, 1);
    names("ex-accept-names before", a, cport, lport);
    connect_time("time", a);
    printf("\n");
    {
        struct sockaddr *local = NULL, *remote = NULL;
        int ll = 0xdead, rl = 0xdead;
        addrs(buf, 0, sizeof(struct sockaddr_in) + 16, sizeof(struct sockaddr_in) + 16, &local, &ll, &remote, &rl);
        printf("ex-accept-addrs local-at=%d local-len=%d local-port=%d remote-at=%d remote-len=%d remote-port=%d ",
               (int)((unsigned char *)local - buf), ll, ntohs(((struct sockaddr_in *)local)->sin_port) == lport,
               (int)((unsigned char *)remote - buf), rl, ntohs(((struct sockaddr_in *)remote)->sin_port) == cport);
        dump("bytes", buf, 2 * (sizeof(struct sockaddr_in) + 16) + 4, lport, cport);
        printf("\n");
    }
    send(c, "z", 1, 0);
    Sleep(50);
    r = ready(a) ? recv(a, text, sizeof text, 0) : -2;
    printf("ex-accept-io-before-update recv=%d ", r);
    r = setsockopt(a, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, (char *)&l, sizeof l);
    printf("update=%d/%d ", r, r ? WSAGetLastError() : 0);
    names("after", a, cport, lport);
    r = setsockopt(a, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, (char *)&l, 2);
    printf("update-short=%d/%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(a);
    closesocket(c);

    /* No connection yet. */
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 0, 32, 32, &x_n, ov));
    x_line("accept-pending", ov);
    c = x_client(&lsa);
    x_pkt(ov, 1000, 1);
    closesocket(a);
    closesocket(c);

    /* First data there already. */
    c = x_client(&lsa);
    cport = port_of(c, 0);
    send(c, "hello", 5, 0);
    Sleep(100);
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    memset(buf, 0xcc, sizeof buf);
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 64, 32, 32, &x_n, ov));
    x_line("accept-data-ready", ov);
    x_pkt(ov, 1000, 1);
    {
        struct sockaddr *local = NULL, *remote = NULL;
        int ll = 0xdead, rl = 0xdead;
        addrs(buf, 64, 32, 32, &local, &ll, &remote, &rl);
        printf("ex-accept-data-addrs data=%.5s local-at=%d local-len=%d local-port=%d remote-at=%d remote-len=%d remote-port=%d ",
               (char *)buf, (int)((unsigned char *)local - buf), ll, ntohs(((struct sockaddr_in *)local)->sin_port) == lport,
               (int)((unsigned char *)remote - buf), rl, ntohs(((struct sockaddr_in *)remote)->sin_port) == cport);
        dump("bytes", buf + 64, 2 * 32, lport, cport);
        printf("\n");
    }
    closesocket(a);
    closesocket(c);

    /* First data to come: the connection is made, the accept waits. */
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 64, 32, 32, &x_n, ov));
    x_line("accept-data-pending", ov);
    c = x_client(&lsa);
    Sleep(100);
    printf("internal=0x%llx ", (unsigned long long)ov->Internal);
    connect_time("time", a);
    names("names", a, 0, 0);
    send(c, "hi", 2, 0);
    x_pkt(ov, 1000, 1);
    closesocket(a);
    closesocket(c);

    /* The peer closes before it sends. */
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 64, 32, 32, &x_n, ov));
    x_line("accept-data-closed", ov);
    c = x_client(&lsa);
    Sleep(50);
    closesocket(c);
    x_pkt(ov, 1000, 1);
    closesocket(a);

    /* With an event, bound to no port. */
    {
        struct sockaddr_in l2sa;
        SOCKET l2 = x_listener(0, &l2sa);
        a = x_socket(SOCK_STREAM, 0);
        ov = fresh();
        ov->hEvent = ev;
        SetEvent(ev);
        x_n = 0xdead;
        x_bool(acceptex(l2, a, buf, 0, 32, 32, &x_n, ov));
        x_line("accept-event", ov);
        printf("event-at-call=%lu ", WaitForSingleObject(ev, 0));
        c = x_client(&l2sa);
        Sleep(100);
        n = 0xdead;
        flags = 0xdead;
        ret = WSAGetOverlappedResult(l2, ov, &n, FALSE, &flags);
        printf("internal=0x%llx high=%llu event=%lu result=%d gle=%d n=%lu flags=%lu ", (unsigned long long)ov->Internal,
               (unsigned long long)ov->InternalHigh, WaitForSingleObject(ev, 0), ret, ret ? 0 : WSAGetLastError(), n, flags);
        n = 0xdead;
        ret = WSAGetOverlappedResult(a, ov, &n, FALSE, &flags);
        printf("by-accept=%d gle=%d n=%lu\n", ret, ret ? 0 : WSAGetLastError(), n);
        closesocket(a);
        closesocket(c);
        closesocket(l2);
    }

    /* Cancelled, through the listener and through the accept socket. */
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 0, 32, 32, &x_n, ov));
    x_line("accept-cancel", ov);
    printf("cancel=%d ", CancelIoEx((HANDLE)l, ov));
    x_pkt(ov, 1000, 1);
    ov = fresh();
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 0, 32, 32, &x_n, ov));
    x_line("accept-cancel-by-accept", ov);
    ret = CancelIoEx((HANDLE)a, ov);
    printf("cancel=%d gle=%lu ", ret, ret ? 0 : GetLastError());
    x_pkt(ov, 1000, 1);
    ret = CancelIo((HANDLE)l);
    printf("ex-accept-cancelio cancel=%d ", ret);
    x_pkt(ov, 1000, 1);
    closesocket(a);

    /* The accept socket closed under it. */
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 0, 32, 32, &x_n, ov));
    x_line("accept-close-accept", ov);
    closesocket(a);
    x_pkt(ov, 1000, 1);
    a = x_socket(SOCK_STREAM, 0x52);
    c = x_client(&lsa);
    ov = fresh();
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 0, 32, 32, &x_n, ov));
    x_line("accept-after-close-accept", ov);
    x_pkt(ov, 1000, 1);
    closesocket(a);
    closesocket(c);

    /* What it refuses. */
    {
        SOCKET b = x_socket(SOCK_STREAM, 0);
        bind_any(b, INADDR_LOOPBACK);
        a = x_socket(SOCK_STREAM, 0);
        ov = fresh();
        x_n = 0xdead;
        x_bool(acceptex(b, a, buf, 0, 32, 32, &x_n, ov));
        x_line("accept-not-listening", ov);
        printf("\n");
        ov = fresh();
        x_n = 0xdead;
        x_bool(acceptex(l, b, buf, 0, 32, 32, &x_n, ov));
        x_line("accept-bound-accept", ov);
        printf("\n");
        c = x_client(&lsa);
        ov = fresh();
        x_n = 0xdead;
        x_bool(acceptex(l, c, buf, 0, 32, 32, &x_n, ov));
        x_line("accept-connected-accept", ov);
        printf("\n");
        u = x_socket(SOCK_DGRAM, 0);
        ov = fresh();
        x_n = 0xdead;
        x_bool(acceptex(l, u, buf, 0, 32, 32, &x_n, ov));
        x_line("accept-udp-accept", ov);
        printf("\n");
        closesocket(u);
        closesocket(c);
        closesocket(a);
        closesocket(b);
        /* (the connection made above waits for the next accept) */
        a = x_socket(SOCK_STREAM, 0x52);
        ov = fresh();
        x_n = 0xdead;
        x_bool(acceptex(l, a, buf, 0, 32, 32, &x_n, ov));
        x_line("accept-leftover", ov);
        x_pkt(ov, 1000, 1);
        closesocket(a);
        x_drain("refused");
    }

    /* Room for the local address short of sizeof(SOCKADDR_IN) + 16. */
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 0, 16, 32, &x_n, ov));
    x_line("accept-short-local", ov);
    c = x_client(&lsa);
    x_pkt(ov, 1000, 1);
    names("ex-accept-short-names", a, 0, 0);
    printf("\n");
    closesocket(a);
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 0, 32, 32, &x_n, ov));
    x_line("accept-after-short", ov);
    x_pkt(ov, 1000, 1);
    closesocket(a);
    closesocket(c);
    x_drain("short");

    /* The address blocks' layout with other lengths (40 and 48). */
    c = x_client(&lsa);
    cport = port_of(c, 0);
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    memset(buf, 0xcc, sizeof buf);
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 0, 40, 48, &x_n, ov));
    x_line("accept-lengths", ov);
    x_pkt(ov, 1000, 1);
    {
        struct sockaddr *local = NULL, *remote = NULL;
        int ll = 0xdead, rl = 0xdead;
        addrs(buf, 0, 40, 48, &local, &ll, &remote, &rl);
        printf("ex-accept-lengths-addrs local-at=%d local-len=%d local-port=%d remote-at=%d remote-len=%d remote-port=%d ",
               (int)((unsigned char *)local - buf), ll, ntohs(((struct sockaddr_in *)local)->sin_port) == lport,
               (int)((unsigned char *)remote - buf), rl, ntohs(((struct sockaddr_in *)remote)->sin_port) == cport);
        dump("bytes", buf, 40 + 48 + 4, lport, cport);
        printf("\n");
        /* GetAcceptExSockaddrs told other lengths than AcceptEx was. */
        local = remote = NULL;
        ll = rl = 0xdead;
        addrs(buf, 0, 32, 32, &local, &ll, &remote, &rl);
        printf("ex-accept-lengths-other local-at=%d local-len=%d remote-at=%d remote-len=%d\n",
               local ? (int)((unsigned char *)local - buf) : -1, ll, remote ? (int)((unsigned char *)remote - buf) : -1, rl);
    }
    closesocket(a);
    closesocket(c);
    x_drain("lengths");

    /* Done in the call with FILE_SKIP_COMPLETION_PORT_ON_SUCCESS. */
    {
        struct sockaddr_in l3sa;
        SOCKET l3 = x_listener(0x54, &l3sa);
        printf("ex-accept-skip-mode ret=%d\n", SetFileCompletionNotificationModes((HANDLE)l3, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS));
        c = x_client(&l3sa);
        Sleep(100);
        a = x_socket(SOCK_STREAM, 0);
        ov = fresh();
        x_n = 0xdead;
        x_bool(acceptex(l3, a, buf, 0, 32, 32, &x_n, ov));
        x_line("accept-ready-skip", ov);
        x_pkt(ov, 1000, 1);
        closesocket(a);
        closesocket(c);
        closesocket(l3);
    }

    /* The listener closed under it. */
    a = x_socket(SOCK_STREAM, 0x52);
    ov = fresh();
    x_n = 0xdead;
    x_bool(acceptex(l, a, buf, 0, 32, 32, &x_n, ov));
    x_line("accept-close-listener", ov);
    closesocket(l);
    x_pkt(ov, 1000, 1);
    closesocket(a);

    /* ConnectEx. */
    x_drain("accept");
    l = x_listener(0, &lsa);
    lport = ntohs(lsa.sin_port);
    s = x_socket(SOCK_STREAM, 0x53);
    ov = fresh();
    x_n = 0xdead;
    x_bool(connectex(s, (struct sockaddr *)&lsa, sizeof lsa, NULL, 0, &x_n, ov));
    x_line("connect-unbound", ov);
    printf("\n");
    bind_any(s, INADDR_ANY);
    cport = port_of(s, 0);
    ov = fresh();
    x_n = 0xdead;
    x_bool(connectex(s, (struct sockaddr *)&lsa, sizeof lsa, NULL, 0, &x_n, ov));
    x_line("connect", ov);
    x_pkt(ov, 1000, 1);
    c = ready(l) ? accept(l, NULL, NULL) : INVALID_SOCKET;
    names("ex-connect-names before", s, lport, cport);
    connect_time("time", s);
    r = setsockopt(s, SOL_SOCKET, SO_UPDATE_CONNECT_CONTEXT, NULL, 0);
    printf("update=%d/%d ", r, r ? WSAGetLastError() : 0);
    names("after", s, lport, cport);
    send(s, "y", 1, 0);
    Sleep(50);
    r = ready(c) ? recv(c, text, sizeof text, 0) : -2;
    printf("peer=%d\n", r);
    ov = fresh();
    x_n = 0xdead;
    x_bool(connectex(s, (struct sockaddr *)&lsa, sizeof lsa, NULL, 0, &x_n, ov));
    x_line("connect-connected", ov);
    printf("\n");

    /* DisconnectEx of it, then of one not connected. */
    ov = fresh();
    x_n = 0xdead;
    x_bool(disconnectex(s, ov, 0, 0));
    x_line("disconnect", ov);
    x_pkt(ov, 1000, 1);
    Sleep(50);
    r = ready(c) ? recv(c, text, sizeof text, 0) : -2;
    printf("ex-disconnect-after peer=%d ", r);
    r = send(s, "w", 1, 0);
    printf("send=%d/%d ", r, r < 0 ? WSAGetLastError() : 0);
    ov = fresh();
    x_n = 0xdead;
    x_bool(disconnectex(s, ov, 0, 0));
    printf("again=%d/%d ", x_ret, x_gle);
    if (!x_ret && x_gle == WSA_IO_PENDING)
        x_pkt(ov, 1000, 1);
    else
        printf("\n");
    closesocket(s);
    closesocket(c);
    s = x_socket(SOCK_STREAM, 0x53);
    bind_any(s, INADDR_ANY);
    ov = fresh();
    x_n = 0xdead;
    x_bool(disconnectex(s, ov, 0, 0));
    x_line("disconnect-not-connected", ov);
    printf("\n");

    /* With first data. */
    ov = fresh();
    x_n = 0xdead;
    x_bool(connectex(s, (struct sockaddr *)&lsa, sizeof lsa, "hi", 2, &x_n, ov));
    x_line("connect-data", ov);
    x_pkt(ov, 1000, 1);
    c = ready(l) ? accept(l, NULL, NULL) : INVALID_SOCKET;
    Sleep(50);
    r = ready(c) ? recv(c, text, sizeof text, 0) : -2;
    printf("ex-connect-data-peer got=%.*s\n", r > 0 ? r : 0, text);

    /* DisconnectEx with TF_REUSE_SOCKET (the peer closed first), then
     * ConnectEx again, bound no more. */
    closesocket(c);
    Sleep(100);
    ov = fresh();
    x_bool(disconnectex(s, ov, 0x123, 0));
    x_line("disconnect-bad-flags", ov);
    printf("\n");
    ov = fresh();
    x_n = 0xdead;
    x_bool(disconnectex(s, ov, TF_REUSE_SOCKET, 0));
    x_line("disconnect-reuse", ov);
    x_pkt(ov, 3000, 0);
    names("ex-reuse-names", s, 0, 0);
    ov = fresh();
    x_n = 0xdead;
    x_bool(connectex(s, (struct sockaddr *)&lsa, sizeof lsa, NULL, 0, &x_n, ov));
    printf("\n");
    x_line("connect-reused", ov);
    x_pkt(ov, 3000, 0);
    c = ready(l) ? accept(l, NULL, NULL) : INVALID_SOCKET;
    closesocket(c);
    closesocket(s);

    /* No one listens. */
    dead = closed_port();
    s = x_socket(SOCK_STREAM, 0x53);
    bind_any(s, INADDR_ANY);
    ov = fresh();
    x_n = 0xdead;
    x_bool(connectex(s, (struct sockaddr *)&dead, sizeof dead, NULL, 0, &x_n, ov));
    x_line("connect-refused", ov);
    x_pkt(ov, 5000, 0);
    n = 0xdead;
    ret = WSAGetOverlappedResult(s, ov, &n, FALSE, &flags);
    printf("ex-connect-refused-result ret=%d gle=%d n=%lu ", ret, ret ? 0 : WSAGetLastError(), n);
    names("names", s, 0, 0);
    connect_time("time", s);
    ov = fresh();
    x_n = 0xdead;
    x_bool(connectex(s, (struct sockaddr *)&lsa, sizeof lsa, NULL, 0, &x_n, ov));
    printf("again=%d/%d ", x_ret, x_gle);
    if (!x_ret && x_gle == WSA_IO_PENDING)
        x_pkt(ov, 3000, 0);
    else
        printf("\n");
    closesocket(s);

    /* Cancelled, and the socket closed under it. */
    s = x_socket(SOCK_STREAM, 0x53);
    bind_any(s, INADDR_ANY);
    ov = fresh();
    x_n = 0xdead;
    x_bool(connectex(s, (struct sockaddr *)&dead, sizeof dead, NULL, 0, &x_n, ov));
    x_line("connect-cancel", ov);
    printf("cancel=%d ", CancelIoEx((HANDLE)s, ov));
    x_pkt(ov, 3000, 0);
    closesocket(s);
    s = x_socket(SOCK_STREAM, 0x53);
    bind_any(s, INADDR_ANY);
    ov = fresh();
    x_n = 0xdead;
    x_bool(connectex(s, (struct sockaddr *)&dead, sizeof dead, NULL, 0, &x_n, ov));
    x_line("connect-close", ov);
    closesocket(s);
    x_pkt(ov, 3000, 0);
    u = x_socket(SOCK_DGRAM, 0);
    bind_any(u, INADDR_LOOPBACK);
    ov = fresh();
    x_n = 0xdead;
    x_bool(connectex(u, (struct sockaddr *)&lsa, sizeof lsa, NULL, 0, &x_n, ov));
    x_line("connect-udp", ov);
    printf("\n");
    closesocket(u);
    closesocket(l);
    x_drain("connect");

    /* Overlapped WSARecvFrom and WSASendTo of UDP. */
    {
        struct sockaddr_in usa, vsa, from;
        int fromlen;
        WSABUF b;
        SOCKET v = socket(AF_INET, SOCK_DGRAM, 0);
        unsigned short vport;
        u = x_socket(SOCK_DGRAM, 0x61);
        bind_any(u, INADDR_LOOPBACK);
        bind_any(v, INADDR_LOOPBACK);
        len = sizeof usa;
        getsockname(u, (struct sockaddr *)&usa, &len);
        len = sizeof vsa;
        getsockname(v, (struct sockaddr *)&vsa, &len);
        vport = ntohs(vsa.sin_port);

#define RECVFROM(LABEL, SIZE)                                                                                  \
    do {                                                                                                       \
        b.len = (SIZE);                                                                                        \
        b.buf = (char *)buf;                                                                                   \
        memset(buf, 0, sizeof buf);                                                                            \
        memset(&from, 0xcc, sizeof from);                                                                      \
        fromlen = 32;                                                                                          \
        flags = 0;                                                                                             \
        ov = fresh();                                                                            \
        x_n = 0xdead;                                                                                          \
        x_int(WSARecvFrom(u, &b, 1, &x_n, &flags, (struct sockaddr *)&from, &fromlen, ov, NULL));            \
        x_line(LABEL, ov);                                                                                    \
        printf("flags=0x%lx fromlen=%d ", flags, fromlen);                                                     \
    } while (0)
#define FROM() printf("ex-udp-from fromlen=%d port=%d family=%d data=%s\n", fromlen, ntohs(from.sin_port) == vport, from.sin_family, (char *)buf)

        RECVFROM("udp-recv-pending", 64);
        sendto(v, "dgram", 5, 0, (struct sockaddr *)&usa, sizeof usa);
        x_pkt(ov, 1000, 1);
        FROM();

        sendto(v, "ready", 5, 0, (struct sockaddr *)&usa, sizeof usa);
        Sleep(100);
        RECVFROM("udp-recv-ready", 64);
        x_pkt(ov, 1000, 1);
        FROM();

        sendto(v, "0123456789", 10, 0, (struct sockaddr *)&usa, sizeof usa);
        Sleep(100);
        RECVFROM("udp-big-ready", 4);
        x_pkt(ov, 1000, 1);
        FROM();

        RECVFROM("udp-big-pending", 4);
        sendto(v, "abcdefghij", 10, 0, (struct sockaddr *)&usa, sizeof usa);
        x_pkt(ov, 1000, 1);
        n = 0xdead;
        flags = 0xdead;
        ret = WSAGetOverlappedResult(u, ov, &n, FALSE, &flags);
        printf("ex-udp-big-result ret=%d gle=%d n=%lu flags=0x%lx\n", ret, ret ? 0 : WSAGetLastError(), n, flags);

        /* No address asked for. */
        b.len = 64;
        b.buf = (char *)buf;
        flags = 0;
        ov = fresh();
        x_n = 0xdead;
        x_int(WSARecvFrom(u, &b, 1, &x_n, &flags, NULL, NULL, ov, NULL));
        x_line("udp-recv-no-from", ov);
        sendto(v, "nf", 2, 0, (struct sockaddr *)&usa, sizeof usa);
        x_pkt(ov, 1000, 1);

        /* An address too short. */
        fromlen = 8;
        flags = 0;
        ov = fresh();
        x_n = 0xdead;
        x_int(WSARecvFrom(u, &b, 1, &x_n, &flags, (struct sockaddr *)&from, &fromlen, ov, NULL));
        x_line("udp-recv-short-from", ov);
        printf("fromlen=%d ", fromlen);
        if (x_ret && x_gle == WSA_IO_PENDING) {
            sendto(v, "sf", 2, 0, (struct sockaddr *)&usa, sizeof usa);
            x_pkt(ov, 1000, 1);
        } else {
            printf("\n");
        }

        /* The send. */
        b.len = 2;
        b.buf = "dg";
        ov = fresh();
        x_n = 0xdead;
        x_int(WSASendTo(u, &b, 1, &x_n, 0, (struct sockaddr *)&vsa, sizeof vsa, ov, NULL));
        x_line("udp-send", ov);
        x_pkt(ov, 1000, 1);
        len = sizeof from;
        r = ready(v) ? recvfrom(v, text, sizeof text, 0, (struct sockaddr *)&from, &len) : -2;
        printf("ex-udp-send-peer got=%.*s port=%d\n", r > 0 ? r : 0, text, ntohs(from.sin_port) == ntohs(usa.sin_port));
        ov = fresh();
        x_n = 0xdead;
        x_int(WSASendTo(u, &b, 1, &x_n, 0, (struct sockaddr *)&vsa, 8, ov, NULL));
        x_line("udp-send-short-to", ov);
        printf("\n");

        /* A port no one listens on: the ICMP that comes back. */
        {
            struct sockaddr_in nobody;
            SOCKET w = socket(AF_INET, SOCK_DGRAM, 0);
            bind_any(w, INADDR_LOOPBACK);
            len = sizeof nobody;
            getsockname(w, (struct sockaddr *)&nobody, &len);
            closesocket(w);
            sendto(u, "x", 1, 0, (struct sockaddr *)&nobody, sizeof nobody);
            Sleep(100);
            RECVFROM("udp-reset-ready", 64);
            if (x_ret && x_gle == WSA_IO_PENDING) {
                sendto(v, "r1", 2, 0, (struct sockaddr *)&usa, sizeof usa);
                x_pkt(ov, 1000, 1);
            } else {
                printf("\n");
            }
            RECVFROM("udp-reset-pending", 64);
            sendto(u, "x", 1, 0, (struct sockaddr *)&nobody, sizeof nobody);
            x_pkt(ov, 1000, 1);
            if (ov->Internal == 0x103) {
                sendto(v, "r2", 2, 0, (struct sockaddr *)&usa, sizeof usa);
                printf("ex-udp-reset-drain ");
                x_pkt(ov, 1000, 1);
            }
        }

        x_drain("reset");
        flush_udp(u);

        /* Cancelled, then the socket closed under it. */
        RECVFROM("udp-cancel", 64);
        printf("cancel=%d ", CancelIoEx((HANDLE)u, ov));
        x_pkt(ov, 1000, 1);

        /* WSARecvMsg and WSASendMsg. */
        {
            WSAMSG msg;
            WSABUF mb;
            sendto(v, "msg", 3, 0, (struct sockaddr *)&usa, sizeof usa);
            Sleep(100);
            mb.len = 64;
            mb.buf = (char *)buf;
            ZeroMemory(&msg, sizeof msg);
            memset(&from, 0xcc, sizeof from);
            msg.name = (struct sockaddr *)&from;
            msg.namelen = 32;
            msg.lpBuffers = &mb;
            msg.dwBufferCount = 1;
            msg.dwFlags = 0;
            ov = fresh();
            x_n = 0xdead;
            x_int(recvmsg_(u, &msg, &x_n, ov, NULL));
            x_line("recvmsg-ready", ov);
            printf("namelen=%d flags=0x%lx control=%lu port=%d ", msg.namelen, msg.dwFlags, msg.Control.len,
                   ntohs(from.sin_port) == vport);
            x_pkt(ov, 1000, 1);
            flush_udp(u);
            ov = fresh();
            msg.namelen = 32;
            msg.dwFlags = 0;
            x_n = 0xdead;
            x_int(recvmsg_(u, &msg, &x_n, ov, NULL));
            x_line("recvmsg-pending", ov);
            sendto(v, "msg2", 4, 0, (struct sockaddr *)&usa, sizeof usa);
            x_pkt(ov, 1000, 1);
            printf("ex-recvmsg-pending-after namelen=%d flags=0x%lx data=%.4s\n", msg.namelen, msg.dwFlags, (char *)buf);
            {
                SOCKET tcp = x_socket(SOCK_STREAM, 0);
                ov = fresh();
                x_n = 0xdead;
                x_int(recvmsg_(tcp, &msg, &x_n, ov, NULL));
                x_line("recvmsg-tcp", ov);
                printf("\n");
                closesocket(tcp);
            }
            mb.len = 3;
            mb.buf = "smg";
            ZeroMemory(&msg, sizeof msg);
            msg.name = (struct sockaddr *)&vsa;
            msg.namelen = sizeof vsa;
            msg.lpBuffers = &mb;
            msg.dwBufferCount = 1;
            ov = fresh();
            x_n = 0xdead;
            x_int(WSASendMsg(u, &msg, 0, &x_n, ov, NULL));
            x_line("sendmsg", ov);
            x_pkt(ov, 1000, 1);
            len = sizeof from;
            r = ready(v) ? recvfrom(v, text, sizeof text, 0, (struct sockaddr *)&from, &len) : -2;
            printf("ex-sendmsg-peer got=%.*s\n", r > 0 ? r : 0, text);
        }

        RECVFROM("udp-closed", 64);
        closesocket(u);
        x_pkt(ov, 1000, 1);
        closesocket(v);
    }
    printf("ex-end\n");
}

static void sock1529(void);
static void apc1530(void);
static int sock_child(void);
static void share1551(void);
static int share_child(int argc, char **argv);
static void tf1547(void);
static void dup1553(void);
static void ev1594(void);
static void sd1620(void);
static void tf1646(void);
static void rd1618(void);
static void ms1665(void);
static void ra1575(void);
static int ra_child(int argc, char **argv);
static void cx1579(void);
static void cl1715(void);
static void sp1699(void);
static void cm1785(void);
static void rm1786(void);
static void pk1550(void);

int main(int argc, char **argv)
{
    /* (`bind1246 pk1550`: that round alone; it is not in the full run.) */
    if (argc > 1 && !strcmp(argv[1], "pk1550")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        pk1550();
        return 0;
    }
    if (argc > 1 && !strncmp(argv[1], "share-", 6))
        return share_child(argc, argv);
    if (argc > 1 && !strcmp(argv[1], "ra-child"))
        return ra_child(argc, argv);
    if (argc > 1 && strcmp(argv[1], "tf1547") == 0) {
        setvbuf(stdout, NULL, _IONBF, 0);
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        tf1547();
        return 0;
    }
    setvbuf(stdout, NULL, _IONBF, 0);
    g_main = GetCurrentThreadId();
    g_event = CreateEventA(NULL, TRUE, FALSE, NULL);
    /* (`bind1246 apc1530`: that round alone.) */
    if (argc > 1 && !strcmp(argv[1], "apc1530")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        apc1530();
        return 0;
    }
    /* (`bind1246 ev1594`: that round alone.) */
    if (argc > 1 && !strcmp(argv[1], "ev1594")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        ev1594();
        return 0;
    }
    /* (`bind1246 sd1620`: that round alone.) */
    if (argc > 1 && !strcmp(argv[1], "sd1620")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        sd1620();
        return 0;
    }
    /* (`bind1246 tf1646`: that round alone; it is not in the full run.) */
    if (argc > 1 && !strcmp(argv[1], "tf1646")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        tf1646();
        return 0;
    }
    /* (`bind1246 rd1618`: that round alone; it is not in the full run.) */
    if (argc > 1 && !strcmp(argv[1], "rd1618")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        rd1618();
        return 0;
    }
    /* (`bind1246 ms1665`: that round alone; it is not in the full run.) */
    if (argc > 1 && !strcmp(argv[1], "ms1665")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        ms1665();
        return 0;
    }
    /* (`bind1246 ra1575`: that round alone; it is not in the full run.) */
    if (argc > 1 && !strcmp(argv[1], "ra1575")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        ra1575();
        return 0;
    }
    /* (`bind1246 cx1579`: that round alone; it is not in the full run.) */
    if (argc > 1 && !strcmp(argv[1], "cx1579")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        cx1579();
        return 0;
    }
    /* (`bind1246 cl1715`: that round alone; it is not in the full run.) */
    if (argc > 1 && !strcmp(argv[1], "cl1715")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        cl1715();
        return 0;
    }
    /* (`bind1246 cm1785`: that round alone; it is not in the full run.) */
    if (argc > 1 && !strcmp(argv[1], "cm1785")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        cm1785();
        return 0;
    }
    /* (`bind1246 sp1699`: that round alone; it is not in the full run.) */
    if (argc > 1 && !strcmp(argv[1], "sp1699")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        sp1699();
        return 0;
    }
    /* (`bind1246 rm1786`: that round alone; it is not in the full run.) */
    if (argc > 1 && !strcmp(argv[1], "rm1786")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        rm1786();
        return 0;
    }
    if (argc > 1)
        return sock_child();
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    files();
    pipes();
    sockets();
    printf("calls=%ld\n", g_calls);
    iocp1517();
    ex1531();
    tf1547();
    sock1529();
    share1551();
    apc1530();
    dup1553();
    ev1594();
    sd1620();
    return 0;
}

/* Round sock1529 (#1529): a socket as a file handle. ReadFile and
 * WriteFile of a loopback TCP pair's accepted socket (overlapped, as
 * accept makes it) without an OVERLAPPED (data there, data to come, a
 * short read, the peer's shutdown, a reset), with one (an event, no port),
 * of a non-blocking socket, and of a socket made without
 * WSA_FLAG_OVERLAPPED; GetFileType, Get/SetHandleInformation,
 * FlushFileBuffers, GetFileSize(Ex), SetFilePointer, WaitForSingleObject,
 * NtQueryObject; DuplicateHandle in the process (the copy used, either
 * closed), CloseHandle beside closesocket; a child given the socket as
 * its standard input and output with bInheritHandles.
 *
 * Lines "sock-CASE ret= gle= n= got= waited=" (waited=1: the call took
 * 150 ms or more), with an OVERLAPPED " internal= high= event=". Data
 * "to come" is sent by a thread 300 ms after the call starts. */
static char g_rbuf[64];
static struct {
    SOCKET s;
    const char *text;
} g_later;

static DWORD WINAPI later_main(LPVOID unused)
{
    (void)unused;
    Sleep(300);
    if (g_later.text)
        send(g_later.s, g_later.text, (int)strlen(g_later.text), 0);
    else
        shutdown(g_later.s, SD_SEND);
    return 0;
}

/* `text` sent to `s` (NULL: its sending shut down) 300 ms from now. */
static HANDLE later(SOCKET s, const char *text)
{
    g_later.s = s;
    g_later.text = text;
    return CreateThread(NULL, 0, later_main, NULL, 0, NULL);
}

static void joined(HANDLE t)
{
    WaitForSingleObject(t, 5000);
    CloseHandle(t);
}

static DWORD WINAPI watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(120000);
    printf("sock-watchdog\n");
    ExitProcess(3);
    return 0;
}

static void ov_tail(OVERLAPPED *ov)
{
    if (ov)
        printf(" internal=0x%llx high=%llu event=%lu", (unsigned long long)ov->Internal, (unsigned long long)ov->InternalHigh,
               ov->hEvent ? WaitForSingleObject(ov->hEvent, 0) : 999);
    printf("\n");
}

static void rf(const char *label, SOCKET s, DWORD len, OVERLAPPED *ov)
{
    DWORD n = 0xdead, t = GetTickCount(), e;
    BOOL ret;
    memset(g_rbuf, 0, sizeof g_rbuf);
    SetLastError(0xbeef);
    ret = ReadFile((HANDLE)s, g_rbuf, len, &n, ov);
    e = GetLastError();
    printf("sock-%s ret=%d gle=%lu n=%lu got=%s waited=%d", label, ret, e, n, ret ? g_rbuf : "", GetTickCount() - t >= 150);
    ov_tail(ov);
}

static void wf(const char *label, SOCKET s, const char *text, OVERLAPPED *ov)
{
    DWORD n = 0xdead, e;
    BOOL ret;
    SetLastError(0xbeef);
    ret = WriteFile((HANDLE)s, text, (DWORD)strlen(text), &n, ov);
    e = GetLastError();
    printf("sock-%s ret=%d gle=%lu n=%lu", label, ret, e, n);
    ov_tail(ov);
}

/* What the peer `c` receives within a second. */
static void peer(const char *label, SOCKET c)
{
    char b[128];
    int r;
    DWORD ms = 1000;
    setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
    memset(b, 0, sizeof b);
    r = recv(c, b, sizeof b - 1, 0);
    printf("sock-%s ret=%d gle=%d got=%s\n", label, r, r < 0 ? WSAGetLastError() : 0, r > 0 ? b : "");
}

static void result(const char *label, SOCKET s, OVERLAPPED *ov)
{
    DWORD n = 0xdead;
    BOOL ret;
    SetLastError(0xbeef);
    ret = GetOverlappedResult((HANDLE)s, ov, &n, FALSE);
    printf("sock-%s ret=%d gle=%lu n=%lu got=%s", label, ret, ret ? 0 : GetLastError(), n, ret ? g_rbuf : "");
    ov_tail(ov);
}

static void handle_calls(const char *label, SOCKET s)
{
    DWORD type, e, flags = 0xdead, high = 0xdead, low;
    BOOL ret;
    LARGE_INTEGER size;
    SetLastError(0xbeef);
    type = GetFileType((HANDLE)s);
    e = GetLastError();
    ret = GetHandleInformation((HANDLE)s, &flags);
    printf("sock-%s type=%lu gle=%lu info=%d flags=%lu\n", label, type, e, ret, flags);
    SetLastError(0xbeef);
    ret = FlushFileBuffers((HANDLE)s);
    printf("sock-%s-flush ret=%d gle=%lu\n", label, ret, GetLastError());
    SetLastError(0xbeef);
    low = GetFileSize((HANDLE)s, &high);
    printf("sock-%s-size ret=0x%lx gle=%lu high=0x%lx", label, low, GetLastError(), high);
    size.QuadPart = 0x1234;
    SetLastError(0xbeef);
    ret = GetFileSizeEx((HANDLE)s, &size);
    printf(" ex=%d gle=%lu size=0x%llx\n", ret, GetLastError(), (unsigned long long)size.QuadPart);
    SetLastError(0xbeef);
    low = SetFilePointer((HANDLE)s, 0, NULL, FILE_CURRENT);
    printf("sock-%s-seek ret=0x%lx gle=%lu\n", label, low, GetLastError());
}

typedef LONG(WINAPI *query_object_t)(HANDLE, int, PVOID, ULONG, PULONG);

static void object(SOCKET s)
{
    query_object_t query = (query_object_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryObject");
    union {
        char raw[1024];
        struct {
            USHORT Length, MaximumLength;
            PWSTR Buffer;
        } name;
    } info;
    ULONG got = 0;
    LONG status;
    int k;
    for (k = 1; k <= 2; k++) {
        memset(&info, 0, sizeof info);
        status = query((HANDLE)s, k, &info, sizeof info, &got);
        printf("sock-object-%s status=0x%lx name=%.*ls\n", k == 1 ? "name" : "type", (unsigned long)status,
               status ? 0 : info.name.Length / 2, info.name.Buffer ? info.name.Buffer : L"");
    }
}

/* The child (`bind1246 sock-child`): its standard input and output are
 * its parent's socket; it says what it saw on it. */
static int sock_child(void)
{
    WSADATA w;
    HANDLE in = GetStdHandle(STD_INPUT_HANDLE), out = GetStdHandle(STD_OUTPUT_HANDLE);
    char buf[16], line[160];
    DWORD n = 0, type, written, flags = 0xdead;
    BOOL r;
    int s;
    WSAStartup(MAKEWORD(2, 2), &w);
    type = GetFileType(in);
    GetHandleInformation(in, &flags);
    memset(buf, 0, sizeof buf);
    r = ReadFile(in, buf, 2, &n, NULL);
    s = send((SOCKET)in, "sd", 2, 0);
    sprintf(line, "type=%lu flags=%lu read=%d:%s send=%d gle=%d same=%d|", type, flags, r, r ? buf : "", s,
            s < 0 ? WSAGetLastError() : 0, in == out);
    WriteFile(out, line, (DWORD)strlen(line), &written, NULL);
    return 0;
}

/* A socket made without WSA_FLAG_OVERLAPPED (`s`) and its accepted peer. */
static void sync_pair(SOCKET *s, SOCKET *p)
{
    struct sockaddr_in sa;
    int len = sizeof sa;
    getsockname(g_listener, (struct sockaddr *)&sa, &len);
    *s = WSASocketA(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, 0);
    connect(*s, (struct sockaddr *)&sa, sizeof sa);
    *p = accept(g_listener, NULL, NULL);
}

/* What the peer `p` received until a '|' or a second went by. */
static void child_line(const char *label, SOCKET p, BOOL ret)
{
    char got[256];
    int len = 0, r;
    DWORD ms = 1000;
    memset(got, 0, sizeof got);
    setsockopt(p, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
    while (len < (int)sizeof got - 1 && !strchr(got, '|')) {
        r = recv(p, got + len, (int)sizeof got - 1 - len, 0);
        if (r <= 0)
            break;
        len += r;
    }
    printf("sock-%s ret=%d got=%s\n", label, ret, got);
}

/* Round sock1529, part two: the socket made without WSA_FLAG_OVERLAPPED,
 * whose ReadFile and WriteFile wait (part one: an overlapped socket's
 * fail without an OVERLAPPED). */
static void sock1529b(void)
{
    SOCKET s, p;
    OVERLAPPED ov;
    HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL), t;
    u_long one = 1, zero = 0;
    char b[64], path[MAX_PATH], cmd[MAX_PATH + 32];
    BOOL ret;
    int r;
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;

    sync_pair(&s, &p);
    printf("sock-sync-wait-fresh ret=%lu\n", WaitForSingleObject((HANDLE)s, 0));
    t = later(p, "lw");
    rf("sync-read-wait", s, sizeof g_rbuf, NULL);
    joined(t);
    printf("sock-sync-wait-after-read ret=%lu\n", WaitForSingleObject((HANDLE)s, 0));
    send(p, "abcdef", 6, 0);
    Sleep(100);
    rf("sync-read-short", s, 4, NULL);
    rf("sync-read-rest", s, sizeof g_rbuf, NULL);
    send(p, "z", 1, 0);
    Sleep(100);
    rf("sync-read-zero", s, 0, NULL);
    rf("sync-read-after-zero", s, sizeof g_rbuf, NULL);
    wf("sync-write", s, "wy", NULL);
    peer("sync-write-peer", p);
    wf("sync-write-zero", s, "", NULL);
    ioctlsocket(s, FIONBIO, &one);
    t = later(p, "x");
    rf("sync-nb-read", s, sizeof g_rbuf, NULL);
    joined(t);
    Sleep(100);
    while (recv(s, b, sizeof b, 0) > 0)
        ;
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    t = later(p, "y");
    rf("sync-nb-ov-read", s, sizeof g_rbuf, &ov);
    joined(t);
    Sleep(100);
    while (recv(s, b, sizeof b, 0) > 0)
        ;
    wf("sync-nb-write", s, "nv", NULL);
    peer("sync-nb-write-peer", p);
    ioctlsocket(s, FIONBIO, &zero);
    t = later(p, NULL);
    rf("sync-read-graceful", s, sizeof g_rbuf, NULL);
    joined(t);
    rf("sync-read-after-graceful", s, sizeof g_rbuf, NULL);
    wf("sync-write-after-graceful", s, "g", NULL);
    peer("sync-write-after-graceful-peer", p);
    closesocket(s);
    closesocket(p);

    sync_pair(&s, &p);
    reset_socket(p);
    Sleep(100);
    rf("sync-read-reset", s, sizeof g_rbuf, NULL);
    rf("sync-read-after-reset", s, sizeof g_rbuf, NULL);
    wf("sync-write-after-reset", s, "r", NULL);
    closesocket(s);

    /* CloseHandle of a socket with nothing unread; closesocket after it,
     * twice. */
    sync_pair(&s, &p);
    SetLastError(0xbeef);
    ret = CloseHandle((HANDLE)s);
    printf("sock-sync-closehandle ret=%d gle=%lu\n", ret, GetLastError());
    peer("sync-closehandle-peer", p);
    r = closesocket(s);
    printf("sock-sync-closesocket-after ret=%d gle=%d", r, r ? WSAGetLastError() : 0);
    r = closesocket(s);
    printf(" again=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(p);

    /* A child given it as its standard input and output. */
    sync_pair(&s, &p);
    GetModuleFileNameA(NULL, path, MAX_PATH);
    sprintf(cmd, "\"%s\" sock-child", path);
    ZeroMemory(&si, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = si.hStdOutput = (HANDLE)s;
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    send(p, "in", 2, 0);
    ret = CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi);
    if (ret) {
        WaitForSingleObject(pi.hProcess, 10000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    child_line("sync-child", p, ret);
    closesocket(s);
    closesocket(p);
}

static void sock1529(void)
{
    SOCKET a, c, s, p, d;
    OVERLAPPED ov;
    HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL), t, dup;
    u_long one = 1, zero = 0;
    BOOL ret;
    int r, len;
    DWORD flags;
    char b[64], path[MAX_PATH], cmd[MAX_PATH + 32], got[256];
    struct sockaddr_in sa, sb;
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;

    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));

    /* The handle calls, of an accepted socket, one WSASocket made with
     * WSA_FLAG_OVERLAPPED, one without, one with
     * WSA_FLAG_NO_HANDLE_INHERIT, and the listener. */
    pair(&a, &c, 0);
    handle_calls("accepted", a);
    handle_calls("made", c);
    s = WSASocketA(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, 0);
    handle_calls("sync", s);
    closesocket(s);
    s = WSASocketA(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED | 0x80);
    handle_calls("noinherit", s);
    closesocket(s);
    handle_calls("listener", g_listener);
    printf("sock-set-info ret=%d", SetHandleInformation((HANDLE)a, HANDLE_FLAG_INHERIT, 0));
    flags = 0xdead;
    GetHandleInformation((HANDLE)a, &flags);
    printf(" flags=%lu", flags);
    SetHandleInformation((HANDLE)a, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    flags = 0xdead;
    GetHandleInformation((HANDLE)a, &flags);
    printf(" back=%lu\n", flags);
    object(a);
    printf("sock-wait-fresh ret=%lu\n", WaitForSingleObject((HANDLE)a, 0));

    /* Without an OVERLAPPED. */
    send(c, "abc", 3, 0);
    Sleep(100);
    rf("read-ready", a, sizeof g_rbuf, NULL);
    t = later(c, "late");
    rf("read-wait", a, sizeof g_rbuf, NULL);
    joined(t);
    send(c, "abcdef", 6, 0);
    Sleep(100);
    rf("read-short", a, 4, NULL);
    rf("read-rest", a, sizeof g_rbuf, NULL);
    send(c, "z", 1, 0);
    Sleep(100);
    rf("read-zero", a, 0, NULL);
    rf("read-after-zero", a, sizeof g_rbuf, NULL);
    wf("write", a, "wx", NULL);
    peer("write-peer", c);
    wf("write-zero", a, "", NULL);
    printf("sock-wait-after-sync ret=%lu\n", WaitForSingleObject((HANDLE)a, 0));

    /* With an OVERLAPPED and an event, bound to no port. */
    send(c, "ov", 2, 0);
    Sleep(100);
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    SetEvent(ev);
    rf("ov-read-ready", a, sizeof g_rbuf, &ov);
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    rf("ov-read-pending", a, sizeof g_rbuf, &ov);
    send(c, "pq", 2, 0);
    Sleep(100);
    result("ov-read-result", a, &ov);
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    wf("ov-write", a, "ow", &ov);
    peer("ov-write-peer", c);
    ZeroMemory(&ov, sizeof ov);
    rf("ov-read-noevent", a, sizeof g_rbuf, &ov);
    printf("sock-wait-pending ret=%lu\n", WaitForSingleObject((HANDLE)a, 0));
    send(c, "w", 1, 0);
    printf("sock-wait-ended ret=%lu internal=0x%llx\n", WaitForSingleObject((HANDLE)a, 1000), (unsigned long long)ov.Internal);
    Sleep(100);

    /* Non-blocking (a thread sends 300 ms on, should a call wait). */
    ioctlsocket(a, FIONBIO, &one);
    t = later(c, "x");
    rf("nb-read", a, sizeof g_rbuf, NULL);
    joined(t);
    Sleep(100);
    while (recv(a, b, sizeof b, 0) > 0)
        ;
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    rf("nb-ov-read", a, sizeof g_rbuf, &ov);
    send(c, "nb", 2, 0);
    Sleep(100);
    result("nb-ov-result", a, &ov);
    while (recv(a, b, sizeof b, 0) > 0)
        ;
    wf("nb-write", a, "nw", NULL);
    peer("nb-write-peer", c);
    ioctlsocket(a, FIONBIO, &zero);

    /* The peer's shutdown, then a reset. */
    t = later(c, NULL);
    rf("read-graceful", a, sizeof g_rbuf, NULL);
    joined(t);
    rf("read-after-graceful", a, sizeof g_rbuf, NULL);
    wf("write-after-graceful", a, "g", NULL);
    peer("write-after-graceful-peer", c);
    closesocket(a);
    closesocket(c);
    pair(&a, &c, 0);
    reset_socket(c);
    Sleep(100);
    rf("read-reset", a, sizeof g_rbuf, NULL);
    rf("read-after-reset", a, sizeof g_rbuf, NULL);
    wf("write-after-reset", a, "r", NULL);
    closesocket(a);
    pair(&a, &c, 0);
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    rf("ov-read-to-reset", a, sizeof g_rbuf, &ov);
    reset_socket(c);
    Sleep(100);
    result("ov-read-reset-result", a, &ov);
    closesocket(a);

    /* A socket made without WSA_FLAG_OVERLAPPED. */
    len = sizeof sa;
    getsockname(g_listener, (struct sockaddr *)&sa, &len);
    s = WSASocketA(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, 0);
    connect(s, (struct sockaddr *)&sa, sizeof sa);
    p = accept(g_listener, NULL, NULL);
    send(p, "sy", 2, 0);
    Sleep(100);
    rf("sync-read", s, sizeof g_rbuf, NULL);
    send(p, "so", 2, 0);
    Sleep(100);
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    rf("sync-ov-read-ready", s, sizeof g_rbuf, &ov);
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    t = later(p, "sl");
    rf("sync-ov-read-wait", s, sizeof g_rbuf, &ov);
    joined(t);
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    wf("sync-ov-write", s, "sw", &ov);
    peer("sync-ov-write-peer", p);
    closesocket(s);
    closesocket(p);

    /* DuplicateHandle in the process, CloseHandle. */
    pair(&a, &c, 0);
    dup = NULL;
    ret = DuplicateHandle(GetCurrentProcess(), (HANDLE)a, GetCurrentProcess(), &dup, 0, FALSE, DUPLICATE_SAME_ACCESS);
    d = (SOCKET)dup;
    flags = 0xdead;
    GetHandleInformation(dup, &flags);
    printf("sock-dup ret=%d other=%d type=%lu flags=%lu\n", ret, dup != (HANDLE)a, GetFileType(dup), flags);
    r = send(d, "dd", 2, 0);
    printf("sock-dup-send ret=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
    peer("dup-send-peer", c);
    send(c, "dr", 2, 0);
    Sleep(100);
    memset(b, 0, sizeof b);
    r = recv(d, b, sizeof b - 1, 0);
    printf("sock-dup-recv ret=%d got=%s\n", r, r > 0 ? b : "");
    len = sizeof sa;
    r = getsockname(d, (struct sockaddr *)&sa, &len);
    len = sizeof sb;
    getsockname(a, (struct sockaddr *)&sb, &len);
    printf("sock-dup-name ret=%d same=%d\n", r, sa.sin_port == sb.sin_port);
    send(c, "rf", 2, 0);
    Sleep(100);
    rf("dup-readfile", d, sizeof g_rbuf, NULL);
    printf("sock-dup-closesocket-original ret=%d\n", closesocket(a));
    r = send(d, "da", 2, 0);
    printf("sock-dup-after-original ret=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
    peer("dup-after-original-peer", c);
    r = send(a, "x", 1, 0);
    printf("sock-original-after-close ret=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
    SetLastError(0xbeef);
    ret = CloseHandle(dup);
    printf("sock-dup-closehandle ret=%d gle=%lu\n", ret, GetLastError());
    r = send(d, "x", 1, 0);
    printf("sock-after-closehandle ret=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
    peer("closehandle-peer", c);
    r = closesocket(d);
    printf("sock-closesocket-after-closehandle ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(c);
    pair(&a, &c, 0);
    closesocket(a);
    SetLastError(0xbeef);
    ret = CloseHandle((HANDLE)a);
    printf("sock-closehandle-after-closesocket ret=%d gle=%lu\n", ret, ret ? 0 : GetLastError());
    closesocket(c);
    /* A copy that is inherited; then the original closed by CloseHandle
     * while the copy stays. */
    pair(&a, &c, 0);
    dup = NULL;
    ret = DuplicateHandle(GetCurrentProcess(), (HANDLE)a, GetCurrentProcess(), &dup, 0, TRUE, DUPLICATE_SAME_ACCESS);
    flags = 0xdead;
    GetHandleInformation(dup, &flags);
    printf("sock-dup-inherit ret=%d flags=%lu\n", ret, flags);
    printf("sock-closehandle-original ret=%d\n", CloseHandle((HANDLE)a));
    r = send((SOCKET)dup, "ci", 2, 0);
    printf("sock-dup-after-closehandle ret=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
    peer("dup-after-closehandle-peer", c);
    closesocket((SOCKET)dup);
    peer("dup-closed-peer", c);
    closesocket(c);

    /* A child given the socket as its standard input and output. */
    pair(&a, &c, 0);
    GetModuleFileNameA(NULL, path, MAX_PATH);
    sprintf(cmd, "\"%s\" sock-child", path);
    ZeroMemory(&si, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = si.hStdOutput = (HANDLE)a;
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    send(c, "in", 2, 0);
    ret = CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi);
    if (ret) {
        WaitForSingleObject(pi.hProcess, 10000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    memset(got, 0, sizeof got);
    len = 0;
    flags = 1000;
    setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, (char *)&flags, sizeof flags);
    while (len < (int)sizeof got - 1 && !strchr(got, '|')) {
        r = recv(c, got + len, (int)sizeof got - 1 - len, 0);
        if (r <= 0)
            break;
        len += r;
    }
    printf("sock-child ret=%d got=%s\n", ret, got);
    closesocket(a);
    closesocket(c);
    sock1529b();
    printf("sock-done\n");
}

/* Round share1551 (#1551): a socket handed to another process. A child
 * (`bind1246 share-MODE [SOCKET]`) reports into a section the parent
 * prints from after it ended: `share-wsa` takes the parent's connected
 * socket from the WSAPROTOCOL_INFO WSADuplicateSocketA made for it (twice;
 * the parent set FIONBIO and SO_RCVTIMEO 555 first, and sent "pw");
 * `share-inherit` is the same socket inherited (the parent then sets it
 * blocking with SO_RCVTIMEO 300 while the child waits); `share-iocp` one
 * the parent bound to its completion port (key 77) before, used with
 * overlapped WSASend and WSARecv in the child; `share-accept` an inherited
 * listener the child accepts on. In the parent: WSADuplicateSocket's
 * refusals and one into its own process. */
#define SHARE_MAP "Local\\bind1246-share1551"
struct share_block
{
    WSAPROTOCOL_INFOA info;
    char report[2048];
};

static struct share_block *share_map(HANDLE *h, BOOL create)
{
    *h = create ? CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, sizeof(struct share_block), SHARE_MAP)
                : OpenFileMappingA(FILE_MAP_ALL_ACCESS, FALSE, SHARE_MAP);
    return *h ? (struct share_block *)MapViewOfFile(*h, FILE_MAP_ALL_ACCESS, 0, 0, 0) : NULL;
}

static void say(struct share_block *b, const char *line)
{
    size_t at = strlen(b->report);
    if (at + strlen(line) + 1 < sizeof b->report)
        strcpy(b->report + at, line);
}

/* What the child sees of socket `s`: its type, SO_RCVTIMEO, its name, the
 * data there ("pw"), then a receive with nothing there (WSAEWOULDBLOCK at
 * once if non-blocking came along, WSAETIMEDOUT after SO_RCVTIMEO). */
static void share_state(struct share_block *b, const char *label, SOCKET s)
{
    char line[256], buf[16];
    struct sockaddr_in sa;
    DWORD type = 0, ms = 0, t;
    int len = sizeof type, r, e;
    r = getsockopt(s, SOL_SOCKET, SO_TYPE, (char *)&type, &len);
    len = sizeof ms;
    getsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, &len);
    sprintf(line, "share-%s-opts ret=%d type=%lu rcvtimeo=%lu", label, r, type, ms);
    say(b, line);
    len = sizeof sa;
    r = getsockname(s, (struct sockaddr *)&sa, &len);
    sprintf(line, " name=%d port=%d", r, r ? 0 : ntohs(sa.sin_port) != 0);
    say(b, line);
    len = sizeof sa;
    r = getpeername(s, (struct sockaddr *)&sa, &len);
    sprintf(line, " peer=%d\n", r);
    say(b, line);
    Sleep(100);
    memset(buf, 0, sizeof buf);
    r = recv(s, buf, sizeof buf - 1, 0);
    sprintf(line, "share-%s-recv ret=%d gle=%d got=%s\n", label, r, r < 0 ? WSAGetLastError() : 0, r > 0 ? buf : "");
    say(b, line);
    t = GetTickCount();
    r = recv(s, buf, sizeof buf - 1, 0);
    e = r < 0 ? WSAGetLastError() : 0;
    t = GetTickCount() - t;
    sprintf(line, "share-%s-recv-empty ret=%d gle=%d waited=%s\n", label, r, e, t < 150 ? "0" : t < 450 ? "300" : t < 900 ? "555" : "long");
    say(b, line);
}

static int share_child(int argc, char **argv)
{
    WSADATA w;
    HANDLE h;
    struct share_block *b = share_map(&h, FALSE);
    char line[512], buf[16];
    SOCKET s, s2;
    DWORD flags, n, got;
    int r;
    WSAStartup(MAKEWORD(2, 2), &w);
    if (!b)
        return 3;
    if (!strcmp(argv[1], "share-wsa")) {
        WSAPROTOCOL_INFOA *i = &b->info;
        sprintf(line, "share-wsa-info af=%d type=%d proto=%d version=%d reserved=%s flags1=0x%lx catalog=%s maxaddr=%d minaddr=%d protocol=%s\n",
                i->iAddressFamily, i->iSocketType, i->iProtocol, i->iVersion, i->dwProviderReserved ? "set" : "0", i->dwServiceFlags1,
                i->dwCatalogEntryId ? "set" : "0", i->iMaxSockAddr, i->iMinSockAddr, i->szProtocol);
        say(b, line);
        s = WSASocketA(FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, i, 0, WSA_FLAG_OVERLAPPED);
        flags = 0xdead;
        GetHandleInformation((HANDLE)s, &flags);
        sprintf(line, "share-wsa-socket valid=%d gle=%d same=%d flags=%lu\n", s != INVALID_SOCKET, s == INVALID_SOCKET ? WSAGetLastError() : 0,
                (ULONG_PTR)s == (ULONG_PTR)i->dwProviderReserved, flags);
        say(b, line);
        s2 = WSASocketA(FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, i, 0, WSA_FLAG_OVERLAPPED);
        sprintf(line, "share-wsa-again valid=%d gle=%d same=%d\n", s2 != INVALID_SOCKET, s2 == INVALID_SOCKET ? WSAGetLastError() : 0, s2 == s);
        say(b, line);
        if (s == INVALID_SOCKET)
            return 4;
        share_state(b, "wsa", s);
        r = send(s, "wd", 2, 0);
        sprintf(line, "share-wsa-send ret=%d gle=%d", r, r < 0 ? WSAGetLastError() : 0);
        say(b, line);
        r = closesocket(s);
        sprintf(line, " close=%d\n", r);
        say(b, line);
        if (s2 != INVALID_SOCKET && s2 != s)
            closesocket(s2);
        return 0;
    }
    if (argc < 3)
        return 5;
    s = (SOCKET)_strtoui64(argv[2], NULL, 10);
    if (!strcmp(argv[1], "share-inherit")) {
        HANDLE ready = OpenEventA(EVENT_ALL_ACCESS, FALSE, "Local\\bind1246-share-ready");
        HANDLE go = OpenEventA(EVENT_ALL_ACCESS, FALSE, "Local\\bind1246-share-go");
        flags = 0xdead;
        GetHandleInformation((HANDLE)s, &flags);
        sprintf(line, "share-inherit-flags flags=%lu type=%lu\n", flags, GetFileType((HANDLE)s));
        say(b, line);
        share_state(b, "inherit", s);
        SetEvent(ready);
        WaitForSingleObject(go, 5000);
        share_state(b, "inherit-changed", s);
        r = send(s, "id", 2, 0);
        sprintf(line, "share-inherit-send ret=%d\n", r);
        say(b, line);
        return 0;
    }
    if (!strcmp(argv[1], "share-iocp")) {
        OVERLAPPED ov;
        WSABUF wb;
        HANDLE port = CreateIoCompletionPort((HANDLE)s, NULL, 5, 0);
        sprintf(line, "share-iocp-bind ret=%d gle=%lu\n", port != NULL, port ? 0 : GetLastError());
        say(b, line);
        ZeroMemory(&ov, sizeof ov);
        ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
        wb.buf = "io";
        wb.len = 2;
        r = WSASend(s, &wb, 1, &n, 0, &ov, NULL);
        sprintf(line, "share-iocp-send ret=%d gle=%d event=%lu", r, r ? WSAGetLastError() : 0, WaitForSingleObject(ov.hEvent, 1000));
        say(b, line);
        flags = 0;
        r = WSAGetOverlappedResult(s, &ov, &got, FALSE, &flags);
        sprintf(line, " result=%d bytes=%lu\n", r, r ? got : 0);
        say(b, line);
        Sleep(100);
        ZeroMemory(&ov, sizeof ov);
        ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
        memset(buf, 0, sizeof buf);
        wb.buf = buf;
        wb.len = sizeof buf - 1;
        flags = 0;
        r = WSARecv(s, &wb, 1, &n, &flags, &ov, NULL);
        sprintf(line, "share-iocp-recv ret=%d gle=%d event=%lu", r, r ? WSAGetLastError() : 0, WaitForSingleObject(ov.hEvent, 1000));
        say(b, line);
        r = WSAGetOverlappedResult(s, &ov, &got, FALSE, &flags);
        sprintf(line, " result=%d bytes=%lu got=%s\n", r, r ? got : 0, buf);
        say(b, line);
        return 0;
    }
    if (!strcmp(argv[1], "share-accept")) {
        SOCKET x = accept(s, NULL, NULL);
        r = x == INVALID_SOCKET ? -1 : send(x, "ac", 2, 0);
        sprintf(line, "share-accept-child valid=%d send=%d\n", x != INVALID_SOCKET, r);
        say(b, line);
        closesocket(x);
        return 0;
    }
    return 6;
}

/* Start `mode` (with socket `s` on its command line when given) and wait
 * for it; what it reported printed. */
static void share_run(struct share_block *b, const char *mode, SOCKET s, BOOL inherit, BOOL suspended, PROCESS_INFORMATION *pi)
{
    char path[MAX_PATH], cmd[MAX_PATH + 64];
    STARTUPINFOA si;
    GetModuleFileNameA(NULL, path, MAX_PATH);
    if (s)
        sprintf(cmd, "\"%s\" %s %llu", path, mode, (unsigned long long)s);
    else
        sprintf(cmd, "\"%s\" %s", path, mode);
    ZeroMemory(&si, sizeof si);
    si.cb = sizeof si;
    b->report[0] = 0;
    if (!CreateProcessA(NULL, cmd, NULL, NULL, inherit, suspended ? CREATE_SUSPENDED : 0, NULL, NULL, &si, pi)) {
        printf("%s-start gle=%lu\n", mode, GetLastError());
        pi->hProcess = NULL;
    }
}

static void share_end(struct share_block *b, const char *mode, PROCESS_INFORMATION *pi)
{
    DWORD code = 0;
    if (!pi->hProcess)
        return;
    if (WaitForSingleObject(pi->hProcess, 8000) != WAIT_OBJECT_0) {
        TerminateProcess(pi->hProcess, 9);
        WaitForSingleObject(pi->hProcess, 2000);
        printf("%s-hung\n", mode);
    }
    GetExitCodeProcess(pi->hProcess, &code);
    printf("%s%s-exit code=%lu\n", b->report, mode, code);
    CloseHandle(pi->hProcess);
    CloseHandle(pi->hThread);
}

static void share_peer(const char *label, SOCKET c)
{
    char got[64];
    int r;
    DWORD ms = 1000;
    setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
    memset(got, 0, sizeof got);
    r = recv(c, got, sizeof got - 1, 0);
    printf("share-%s ret=%d gle=%d got=%s\n", label, r, r < 0 ? WSAGetLastError() : 0, r > 0 ? got : "");
}

static void share1551(void)
{
    HANDLE h, ready, go, port;
    struct share_block *b = share_map(&h, TRUE);
    PROCESS_INFORMATION pi;
    WSAPROTOCOL_INFOA info;
    WSAPROTOCOL_INFOW infow;
    struct sockaddr_in sa;
    SOCKET a, c, s, l, c1, c2, x;
    u_long on = 1;
    DWORD ms = 555, n;
    ULONG_PTR key;
    OVERLAPPED *pov;
    BOOL ok;
    int r, len, i;
    if (!b) {
        printf("share-map gle=%lu\n", GetLastError());
        return;
    }

    /* WSADuplicateSocket's refusals, and one into this process. */
    pair(&a, &c, 0);
    r = WSADuplicateSocketA((SOCKET)0x1235, GetCurrentProcessId(), &info);
    printf("share-dup-notsock ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    r = WSADuplicateSocketA(a, GetCurrentProcessId(), NULL);
    printf("share-dup-null ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    r = WSADuplicateSocketA(a, 0, &info);
    printf("share-dup-pid0 ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    r = WSADuplicateSocketA(a, 0xFFFFFFF0, &info);
    printf("share-dup-badpid ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    r = WSADuplicateSocketW(a, GetCurrentProcessId(), &infow);
    printf("share-dupw-self ret=%d gle=%d af=%d type=%d proto=%d reserved=%s protocol=%ls\n", r, r ? WSAGetLastError() : 0, infow.iAddressFamily,
           infow.iSocketType, infow.iProtocol, infow.dwProviderReserved ? "set" : "0", infow.szProtocol);
    memset(&info, 0, sizeof info);
    r = WSADuplicateSocketA(a, GetCurrentProcessId(), &info);
    s = WSASocketA(FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, &info, 0, WSA_FLAG_OVERLAPPED);
    printf("share-dup-self ret=%d valid=%d same=%d other=%d", r, s != INVALID_SOCKET, (ULONG_PTR)s == (ULONG_PTR)info.dwProviderReserved, s != a);
    r = s == INVALID_SOCKET ? -1 : send(s, "sf", 2, 0);
    printf(" send=%d close=%d\n", r, s == INVALID_SOCKET ? -1 : closesocket(s));
    share_peer("dup-self-peer", c);
    r = send(a, "so", 2, 0);
    printf("share-dup-self-after ret=%d\n", r);
    share_peer("dup-self-after-peer", c);

    /* Into a child, which takes it with WSASocket. */
    ioctlsocket(a, FIONBIO, &on);
    setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
    send(c, "pw", 2, 0);
    share_run(b, "share-wsa", 0, FALSE, TRUE, &pi);
    if (pi.hProcess) {
        memset(&b->info, 0, sizeof b->info);
        r = WSADuplicateSocketA(a, pi.dwProcessId, &b->info);
        printf("share-dup-child ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
        ResumeThread(pi.hThread);
        share_end(b, "share-wsa", &pi);
    }
    share_peer("wsa-peer", c);
    r = send(a, "pa", 2, 0);
    printf("share-wsa-parent-send ret=%d\n", r);
    share_peer("wsa-parent-peer", c);
    closesocket(a);
    share_peer("wsa-closed-peer", c);
    closesocket(c);

    /* Inherited, its mode changed while the child has it. */
    pair(&a, &c, 0);
    ms = 555;
    ioctlsocket(a, FIONBIO, &on);
    setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
    send(c, "pw", 2, 0);
    ready = CreateEventA(NULL, FALSE, FALSE, "Local\\bind1246-share-ready");
    go = CreateEventA(NULL, FALSE, FALSE, "Local\\bind1246-share-go");
    share_run(b, "share-inherit", a, TRUE, FALSE, &pi);
    if (pi.hProcess) {
        printf("share-inherit-ready wait=%lu\n", WaitForSingleObject(ready, 5000));
        on = 0;
        ioctlsocket(a, FIONBIO, &on);
        on = 1;
        ms = 300;
        setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
        SetEvent(go);
        share_end(b, "share-inherit", &pi);
    }
    share_peer("inherit-peer", c);
    closesocket(a);
    closesocket(c);
    CloseHandle(ready);
    CloseHandle(go);

    /* Bound to this process's completion port, used in the child. */
    pair(&a, &c, 0);
    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    CreateIoCompletionPort((HANDLE)a, port, 77, 0);
    send(c, "pr", 2, 0);
    share_run(b, "share-iocp", a, TRUE, FALSE, &pi);
    share_end(b, "share-iocp", &pi);
    for (i = 0; i < 3; i++) {
        n = 0xdead;
        key = 0xdead;
        pov = NULL;
        ok = GetQueuedCompletionStatus(port, &n, &key, &pov, 500);
        printf("share-iocp-packet%d ret=%d gle=%lu bytes=%lu key=%lu ov=%s\n", i, ok, ok ? 0 : GetLastError(), n, (unsigned long)key, pov ? "set" : "null");
    }
    share_peer("iocp-peer", c);
    closesocket(a);
    closesocket(c);
    CloseHandle(port);

    /* An inherited listener: the child accepts the first connection, this
     * process the second. */
    l = socket(AF_INET, SOCK_STREAM, 0);
    ZeroMemory(&sa, sizeof sa);
    sa.sin_family = AF_INET;
    sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(l, (struct sockaddr *)&sa, sizeof sa);
    listen(l, 8);
    len = sizeof sa;
    getsockname(l, (struct sockaddr *)&sa, &len);
    share_run(b, "share-accept", l, TRUE, FALSE, &pi);
    Sleep(200);
    c1 = socket(AF_INET, SOCK_STREAM, 0);
    r = connect(c1, (struct sockaddr *)&sa, sizeof sa);
    printf("share-accept-connect1 ret=%d\n", r);
    share_end(b, "share-accept", &pi);
    c2 = socket(AF_INET, SOCK_STREAM, 0);
    r = connect(c2, (struct sockaddr *)&sa, sizeof sa);
    x = accept(l, NULL, NULL);
    printf("share-accept-parent connect=%d valid=%d\n", r, x != INVALID_SOCKET);
    share_peer("accept-peer1", c1);
    share_peer("accept-peer1-after", c1);
    closesocket(x);
    closesocket(c1);
    closesocket(c2);
    closesocket(l);
    UnmapViewOfFile(b);
    CloseHandle(h);
    printf("share-done\n");
}

/* Round tf1547 (#1547): TransmitFile and TransmitPackets (their pointers
 * from WSAIoctl) of a loopback TCP pair: the socket made by WSASocket with
 * WSA_FLAG_OVERLAPPED, bound to the port with key 0x61, connected to a
 * listener here; the file 100 bytes "ABC...Z" repeated (tf1547.bin), opened
 * without FILE_FLAG_OVERLAPPED unless the case says so.
 *
 * Lines "tf-CASE ret= gle= pos=" (pos: the file's position after the call,
 * from SetFilePointer), with an OVERLAPPED " internal=" and x_pkt's packet;
 * then "tf-CASE-peer got=N text=... eof=E" (what the peer received within
 * 300 ms of quiet, and whether its recv said the end). `bind1246.exe
 * tf1547` runs this round alone. */
static char g_tfdata[100];
static LPFN_TRANSMITFILE g_tf;
static LPFN_TRANSMITPACKETS g_tp;
static LPFN_CONNECTEX g_tfconnect;
static SOCKET g_tfl;
static struct sockaddr_in g_tfsa;

static int tf_ready(SOCKET s, int ms)
{
    fd_set set;
    struct timeval tv;
    tv.tv_sec = ms / 1000;
    tv.tv_usec = (ms % 1000) * 1000;
    FD_ZERO(&set);
    FD_SET(s, &set);
    return select(0, &set, NULL, NULL, &tv) == 1;
}

static void tf_peer(const char *label, SOCKET c)
{
    char b[512], text[128];
    int total = 0, r, eof = 0, err = 0, i;
    text[0] = 0;
    while (tf_ready(c, 300)) {
        r = recv(c, b, sizeof b, 0);
        if (r == 0) {
            eof = 1;
            break;
        }
        if (r < 0) {
            err = WSAGetLastError();
            break;
        }
        for (i = 0; i < r && total + i < (int)sizeof text - 1; i++)
            text[total + i] = b[i];
        total += r;
        text[total < (int)sizeof text - 1 ? total : (int)sizeof text - 1] = 0;
    }
    printf("tf-%s-peer got=%d text=%s eof=%d err=%d\n", label, total, text, eof, err);
}

static long tf_pos(HANDLE f)
{
    return f && f != INVALID_HANDLE_VALUE ? (long)SetFilePointer(f, 0, NULL, FILE_CURRENT) : -1;
}

static void tf_line(const char *label, BOOL ret, HANDLE f)
{
    int gle = ret ? 0 : WSAGetLastError();
    printf("tf-%s ret=%d gle=%d pos=%ld ", label, ret, gle, tf_pos(f));
}

static void tf_pair(SOCKET *s, SOCKET *c)
{
    *s = x_socket(SOCK_STREAM, 0x61);
    connect(*s, (struct sockaddr *)&g_tfsa, sizeof g_tfsa);
    *c = accept(g_tfl, NULL, NULL);
}

static HANDLE tf_open(DWORD access, DWORD flags)
{
    return CreateFileA("tf1547.bin", access, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, flags, NULL);
}

/* A synchronous TransmitFile of `f` from `pos` (-1: where it is). */
static void tf_sync(const char *label, SOCKET s, SOCKET c, HANDLE f, long pos, DWORD count, DWORD per_send,
                    TRANSMIT_FILE_BUFFERS *tb, DWORD flags)
{
    BOOL ret;
    if (pos >= 0)
        SetFilePointer(f, pos, NULL, FILE_BEGIN);
    ret = g_tf(s, f, count, per_send, NULL, tb, flags);
    tf_line(label, ret, f);
    printf("\n");
    tf_peer(label, c);
}

/* An overlapped TransmitFile: the OVERLAPPED's Offset `offset`. */
static void tf_ov(const char *label, SOCKET s, SOCKET c, HANDLE f, long pos, DWORD offset, DWORD count,
                  TRANSMIT_FILE_BUFFERS *tb, DWORD flags)
{
    BOOL ret;
    OVERLAPPED *ov = fresh();
    if (pos >= 0)
        SetFilePointer(f, pos, NULL, FILE_BEGIN);
    ov->Offset = offset;
    ret = g_tf(s, f, count, 0, ov, tb, flags);
    tf_line(label, ret, f);
    printf("internal=0x%llx ", (unsigned long long)ov->Internal);
    x_pkt(ov, 2000, 0);
    printf("tf-%s-after pos=%ld\n", label, tf_pos(f));
    tf_peer(label, c);
}

static void tp_call(const char *label, SOCKET s, SOCKET c, HANDLE f, TRANSMIT_PACKETS_ELEMENT *els, DWORD n,
                    DWORD flags, int overlapped)
{
    BOOL ret;
    OVERLAPPED *ov = overlapped ? fresh() : NULL;
    ret = g_tp(s, els, n, 0, ov, flags);
    tf_line(label, ret, f);
    if (ov) {
        printf("internal=0x%llx ", (unsigned long long)ov->Internal);
        x_pkt(ov, 2000, 0);
    } else {
        printf("\n");
    }
    if (c != INVALID_SOCKET)
        tf_peer(label, c);
}

static void tf_after(const char *label, SOCKET s)
{
    int r = send(s, "x", 1, 0);
    printf("tf-%s send=%d/%d ", label, r, r < 0 ? WSAGetLastError() : 0);
    names("names", s, 0, 0);
    printf("\n");
}

static DWORD WINAPI tf_watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(90000);
    printf("tf-watchdog\n");
    ExitProcess(3);
    return 0;
}

static void tf1547(void)
{
    GUID g_transmit = WSAID_TRANSMITFILE, g_packets = WSAID_TRANSMITPACKETS, g_connect = WSAID_CONNECTEX;
    TRANSMIT_FILE_BUFFERS tb, head_only;
    TRANSMIT_PACKETS_ELEMENT els[3];
    SOCKET s, c, u;
    HANDLE f, fo, fw, big;
    OVERLAPPED *ov;
    DWORD written, i, size = 3 * 1024 * 1024 + 123, hash = 2166136261u, got_hash = 2166136261u, total = 0;
    unsigned char *data;
    char b[4096];
    BOOL ret;
    int r;
    struct sockaddr_in usa;
    WSADATA wsa;

    WSAStartup(MAKEWORD(2, 2), &wsa);
    CloseHandle(CreateThread(NULL, 0, tf_watchdog, NULL, 0, NULL));
    if (!g_port)
        g_port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    for (i = 0; i < sizeof g_tfdata; i++)
        g_tfdata[i] = (char)('A' + i % 26);
    f = CreateFileA("tf1547.bin", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(f, g_tfdata, sizeof g_tfdata, &written, NULL);
    CloseHandle(f);
    g_tfl = x_listener(0, &g_tfsa);
    tf_pair(&s, &c);
    g_tf = (LPFN_TRANSMITFILE)x_ptr("tf-transmitfile", s, g_transmit, sizeof(void *));
    g_tp = (LPFN_TRANSMITPACKETS)x_ptr("tf-transmitpackets", s, g_packets, sizeof(void *));
    g_tfconnect = (LPFN_CONNECTEX)x_ptr("tf-connectex", s, g_connect, sizeof(void *));
    f = tf_open(GENERIC_READ, 0);
    tb.Head = "HEAD";
    tb.HeadLength = 4;
    tb.Tail = "TAIL";
    tb.TailLength = 4;
    head_only = tb;
    head_only.Tail = NULL;
    head_only.TailLength = 0;

    /* Synchronous: the whole file, from where it is, a count, past the end,
     * at the end, head and tail, no file, nothing, a size per send. */
    tf_sync("sync-whole", s, c, f, 0, 0, 0, NULL, 0);
    tf_sync("sync-again", s, c, f, -1, 0, 0, NULL, 0);
    tf_sync("sync-from-30", s, c, f, 30, 0, 0, NULL, 0);
    tf_sync("sync-count", s, c, f, 10, 20, 0, NULL, 0);
    tf_sync("sync-past-end", s, c, f, 90, 1000, 0, NULL, 0);
    tf_sync("sync-at-end", s, c, f, 100, 0, 0, NULL, 0);
    tf_sync("sync-buffers", s, c, f, 0, 5, 0, &tb, 0);
    tf_sync("sync-no-file", s, c, NULL, -1, 0, 0, &tb, 0);
    tf_sync("sync-no-file-count", s, c, NULL, -1, 7, 0, &tb, 0);
    tf_sync("sync-nothing", s, c, NULL, -1, 0, 0, NULL, 0);
    tf_sync("sync-per-send", s, c, f, 0, 30, 7, NULL, 0);
    tf_sync("sync-write-behind", s, c, f, 0, 3, 0, NULL, TF_WRITE_BEHIND);
    tf_sync("sync-system-thread", s, c, f, 0, 3, 0, NULL, TF_USE_SYSTEM_THREAD);
    tf_sync("sync-kernel-apc", s, c, f, 0, 3, 0, NULL, TF_USE_KERNEL_APC);
    tf_sync("sync-bad-flags", s, c, f, 0, 3, 0, NULL, 0x1000);
    tf_sync("sync-bad-handle", s, c, (HANDLE)(ULONG_PTR)0x1234, -1, 0, 0, &head_only, 0);
    fw = tf_open(GENERIC_WRITE, 0);
    tf_sync("sync-write-only", s, c, fw, 0, 0, 0, &head_only, 0);
    CloseHandle(fw);
    fo = tf_open(GENERIC_READ, FILE_FLAG_OVERLAPPED);
    tf_sync("sync-ov-file", s, c, fo, -1, 0, 0, NULL, 0);

    /* Overlapped: the OVERLAPPED's Offset and the file's position, head and
     * tail, a file opened for overlapped I/O, no file. */
    tf_ov("ov-offset", s, c, f, 7, 40, 0, NULL, 0);
    tf_ov("ov-zero", s, c, f, 30, 0, 0, NULL, 0);
    tf_ov("ov-count", s, c, f, 0, 10, 5, &tb, 0);
    tf_ov("ov-file", s, c, fo, -1, 50, 0, NULL, 0);
    tf_ov("ov-file-count", s, c, fo, -1, 95, 20, NULL, 0);
    tf_ov("ov-no-file", s, c, NULL, -1, 0, 0, &tb, 0);
    tf_ov("ov-bad-flags", s, c, f, 0, 0, 3, NULL, 0x1000);
    tf_ov("ov-past-end", s, c, f, 0, 90, 1000, NULL, 0);
    tf_sync("sync-ov-file-past-end", s, c, fo, -1, 1000, 0, NULL, 0);

    /* TransmitPackets: memory, a file piece, the whole file, from where it
     * is (offset -1), overlapped, end of packet, bad elements. */
    ZeroMemory(els, sizeof els);
    els[0].dwElFlags = TP_ELEMENT_MEMORY;
    els[0].cLength = 2;
    els[0].pBuffer = "ab";
    els[1].dwElFlags = TP_ELEMENT_MEMORY;
    els[1].cLength = 2;
    els[1].pBuffer = "cd";
    tp_call("tp-mem", s, c, f, els, 2, 0, 0);
    SetFilePointer(f, 3, NULL, FILE_BEGIN);
    els[0].dwElFlags = TP_ELEMENT_FILE;
    els[0].cLength = 5;
    els[0].nFileOffset.QuadPart = 10;
    els[0].hFile = f;
    els[1].dwElFlags = TP_ELEMENT_MEMORY;
    els[1].cLength = 1;
    els[1].pBuffer = "!";
    tp_call("tp-file", s, c, f, els, 2, 0, 0);
    els[0].cLength = 0;
    els[0].nFileOffset.QuadPart = 0;
    tp_call("tp-file-whole", s, c, f, els, 1, 0, 0);
    SetFilePointer(f, 20, NULL, FILE_BEGIN);
    els[0].cLength = 10;
    els[0].nFileOffset.QuadPart = -1;
    tp_call("tp-file-current", s, c, f, els, 1, 0, 0);
    els[0].cLength = 0;
    els[0].nFileOffset.QuadPart = -1;
    tp_call("tp-file-current-whole", s, c, f, els, 1, 0, 0);
    els[0].cLength = 5;
    els[0].nFileOffset.QuadPart = 200;
    tp_call("tp-file-past-end", s, c, f, els, 1, 0, 0);
    els[0].cLength = 3;
    els[0].nFileOffset.QuadPart = 0;
    els[1].dwElFlags = TP_ELEMENT_MEMORY | TP_ELEMENT_EOP;
    els[1].cLength = 2;
    els[1].pBuffer = "ov";
    tp_call("tp-ov", s, c, f, els, 2, 0, 1);
    els[0].hFile = fo;
    els[0].nFileOffset.QuadPart = 60;
    tp_call("tp-ov-file", s, c, fo, els, 1, 0, 1);
    els[0].hFile = f;
    els[0].nFileOffset.QuadPart = 200;
    els[0].cLength = 5;
    tp_call("tp-ov-past-end", s, c, f, els, 1, 0, 1);
    els[0].hFile = f;
    els[0].dwElFlags = 0;
    tp_call("tp-no-kind", s, c, f, els, 1, 0, 0);
    els[0].dwElFlags = TP_ELEMENT_MEMORY | TP_ELEMENT_FILE;
    els[0].pBuffer = "zz";
    els[0].cLength = 2;
    tp_call("tp-both-kinds", s, c, f, els, 1, 0, 0);
    els[0].dwElFlags = TP_ELEMENT_MEMORY;
    els[0].cLength = 0;
    tp_call("tp-mem-empty", s, c, f, els, 1, 0, 0);
    tp_call("tp-none", s, c, f, NULL, 0, 0, 0);
    els[0].cLength = 2;
    tp_call("tp-bad-flags", s, c, f, els, 1, 0x1000, 0);
    els[0].hFile = (HANDLE)(ULONG_PTR)0x1234;
    els[0].dwElFlags = TP_ELEMENT_FILE;
    els[0].nFileOffset.QuadPart = 0;
    tp_call("tp-bad-handle", s, c, f, els, 1, 0, 0);

    /* A large file, overlapped, read by the peer as it comes. */
    data = (unsigned char *)HeapAlloc(GetProcessHeap(), 0, size);
    for (i = 0; i < size; i++) {
        data[i] = (unsigned char)(i * 7 + i / 251);
        hash = (hash ^ data[i]) * 16777619u;
    }
    big = CreateFileA("tf1547big.bin", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(big, data, size, &written, NULL);
    CloseHandle(big);
    HeapFree(GetProcessHeap(), 0, data);
    big = CreateFileA("tf1547big.bin", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    ov = fresh();
    ret = g_tf(s, big, 0, 0, ov, NULL, 0);
    tf_line("big", ret, big);
    while (total < size && tf_ready(c, 2000)) {
        r = recv(c, b, sizeof b, 0);
        if (r <= 0)
            break;
        for (i = 0; i < (DWORD)r; i++)
            got_hash = (got_hash ^ (unsigned char)b[i]) * 16777619u;
        total += r;
    }
    printf("got=%lu same=%d ", total, total == size && got_hash == hash);
    x_pkt(ov, 3000, 0);
    printf("tf-big-after pos=%ld\n", tf_pos(big));
    CloseHandle(big);

    /* TF_DISCONNECT, then TF_DISCONNECT | TF_REUSE_SOCKET (overlapped and
     * not: it ends once the peer has closed too) and ConnectEx again;
     * TP_DISCONNECT. */
    tf_sync("disconnect", s, c, f, 0, 4, 0, NULL, TF_DISCONNECT);
    tf_after("disconnect-after", s);
    tf_sync("disconnect-again", s, c, f, 0, 4, 0, NULL, 0);
    closesocket(s);
    closesocket(c);
    tf_pair(&s, &c);
    ov = fresh();
    ret = g_tf(s, f, 4, 0, ov, &tb, TF_DISCONNECT | TF_REUSE_SOCKET);
    tf_line("reuse", ret, f);
    x_pkt(ov, 500, 0);
    tf_peer("reuse", c);
    tf_after("reuse-open", s);
    closesocket(c);
    printf("tf-reuse-closed ");
    x_pkt(ov, 3000, 0);
    tf_after("reuse-after", s);
    ov = fresh();
    x_n = 0xdead;
    x_bool(g_tfconnect(s, (struct sockaddr *)&g_tfsa, sizeof g_tfsa, NULL, 0, &x_n, ov));
    x_line("tf-reuse-connect", ov);
    x_pkt(ov, 3000, 0);
    c = tf_ready(g_tfl, 1000) ? accept(g_tfl, NULL, NULL) : INVALID_SOCKET;
    tf_sync("reused", s, c, f, 0, 4, 0, NULL, 0);
    {
        HANDLE t = later(c, NULL);
        tf_sync("reuse-sync", s, c, f, 0, 4, 0, NULL, TF_DISCONNECT | TF_REUSE_SOCKET);
        joined(t);
    }
    tf_after("reuse-sync-after", s);
    closesocket(s);
    closesocket(c);
    tf_pair(&s, &c);
    els[0].dwElFlags = TP_ELEMENT_MEMORY;
    els[0].cLength = 2;
    els[0].pBuffer = "tp";
    tp_call("tp-disconnect", s, c, f, els, 1, TP_DISCONNECT, 0);
    tf_after("tp-disconnect-after", s);
    closesocket(s);
    closesocket(c);
    tf_pair(&s, &c);
    ov = fresh();
    ret = g_tp(s, els, 1, 0, ov, TP_DISCONNECT | TP_REUSE_SOCKET);
    tf_line("tp-reuse", ret, f);
    x_pkt(ov, 500, 0);
    tf_peer("tp-reuse", c);
    closesocket(c);
    printf("tf-tp-reuse-closed ");
    x_pkt(ov, 3000, 0);
    tf_after("tp-reuse-after", s);
    closesocket(s);

    /* TF_REUSE_SOCKET without TF_DISCONNECT (a synchronous call of it does
     * not return): overlapped, its packet before and after the peer
     * closes. */
    tf_pair(&s, &c);
    ov = fresh();
    ret = g_tf(s, f, 3, 0, ov, NULL, TF_REUSE_SOCKET);
    tf_line("reuse-alone", ret, f);
    x_pkt(ov, 500, 0);
    tf_peer("reuse-alone", c);
    closesocket(c);
    printf("tf-reuse-alone-closed ");
    x_pkt(ov, 2000, 0);
    tf_after("reuse-alone-after", s);
    closesocket(s);
    tf_pair(&s, &c);
    ov = fresh();
    ret = g_tp(s, els, 1, 0, ov, TP_REUSE_SOCKET);
    tf_line("tp-reuse-alone", ret, f);
    x_pkt(ov, 500, 0);
    tf_peer("tp-reuse-alone", c);
    closesocket(c);
    printf("tf-tp-reuse-alone-closed ");
    x_pkt(ov, 2000, 0);
    tf_after("tp-reuse-alone-after", s);
    closesocket(s);

    /* Sockets not connected: a TCP one bound and not, a UDP one connected. */
    s = x_socket(SOCK_STREAM, 0);
    tf_sync("unconnected", s, INVALID_SOCKET, f, 0, 4, 0, NULL, 0);
    tp_call("tp-unconnected", s, INVALID_SOCKET, f, els, 1, 0, 0);
    bind_any(s, INADDR_LOOPBACK);
    tf_sync("bound", s, INVALID_SOCKET, f, 0, 4, 0, NULL, 0);
    closesocket(s);
    /* UDP: the datagrams TransmitPackets makes (one per element? EOP?). */
    {
        SOCKET v = x_socket(SOCK_DGRAM, 0);
        int len = sizeof usa;
        ZeroMemory(&usa, sizeof usa);
        usa.sin_family = AF_INET;
        usa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        bind(v, (struct sockaddr *)&usa, sizeof usa);
        getsockname(v, (struct sockaddr *)&usa, &len);
        u = x_socket(SOCK_DGRAM, 0);
        connect(u, (struct sockaddr *)&usa, sizeof usa);
        tf_sync("udp", u, INVALID_SOCKET, f, 0, 4, 0, NULL, 0);
        ZeroMemory(els, sizeof els);
        els[0].dwElFlags = TP_ELEMENT_MEMORY;
        els[0].cLength = 2;
        els[0].pBuffer = "ab";
        els[1].dwElFlags = TP_ELEMENT_MEMORY | TP_ELEMENT_EOP;
        els[1].cLength = 2;
        els[1].pBuffer = "cd";
        els[2].dwElFlags = TP_ELEMENT_FILE;
        els[2].cLength = 3;
        els[2].nFileOffset.QuadPart = 1;
        els[2].hFile = f;
        tp_call("tp-udp", u, INVALID_SOCKET, f, els, 3, 0, 0);
        printf("tf-tp-udp-peer");
        while (tf_ready(v, 300)) {
            r = recv(v, b, sizeof b - 1, 0);
            if (r < 0)
                break;
            b[r] = 0;
            printf(" %s", b);
        }
        printf("\n");
        closesocket(u);
        closesocket(v);
    }
    x_drain("tf");
    CloseHandle(f);
    CloseHandle(fo);
    closesocket(g_tfl);
    DeleteFileA("tf1547.bin");
    DeleteFileA("tf1547big.bin");
    printf("tf-end\n");
}

/* Round apc1530 (#1530): completion routines. WSARecv, WSASend,
 * WSARecvFrom, WSASendTo, WSARecvMsg, WSASendMsg and WSAIoctl with an
 * lpCompletionRoutine, ReadFileEx and WriteFileEx of a socket, a named
 * pipe, an anonymous pipe and a file: what the call returns (the last
 * error set to 0xdead before, so a success that leaves it shows), when
 * the routine runs (not in a wait that is not alertable; in SleepEx,
 * WaitForSingleObjectEx, WaitForMultipleObjectsEx,
 * MsgWaitForMultipleObjectsEx, WSAWaitForMultipleEvents and
 * SignalObjectAndWait that are), with what (dwError, cbTransferred,
 * lpOverlapped, dwFlags) and in which order; done in the call, pending
 * then done, with an hEvent, bound to a completion port, cancelled, reset,
 * closed under, the thread that started it ended first.
 *
 * Lines "apc-CASE ret= gle= n= internal= event=" then each wait,
 * " WAIT=R took=0|1 calls=N" (took=1: 150 ms or more) and its calls,
 * " [err=X bytes=N ov=I flags=F tid=same|other internal=X high=N
 * gor=RET/N/GLE]": ov the index of the case's OVERLAPPED (-1 another,
 * -2 none), flags 999 for a file routine, 998 for a QueueUserAPC call
 * (bytes its data), gor what WSAGetOverlappedResult (of a socket) or
 * GetOverlappedResult (of ReadFileEx/WriteFileEx's handle) said of it
 * inside the routine. */
#define A_MAX 16
static struct a_call {
    DWORD err, bytes, flags, tid, gor_ret, gor_n, gor_gle;
    ULONGLONG internal, high;
    LPOVERLAPPED ov;
} a_log[A_MAX];
static int a_n;
static SOCKET a_sock = INVALID_SOCKET;
static HANDLE a_handle;
static OVERLAPPED a_ovs[4];
static int a_ret, a_gle;
static DWORD a_cnt, a_fl;

static void a_note(DWORD err, DWORD bytes, LPOVERLAPPED ov, DWORD flags)
{
    struct a_call *c;
    if (a_n >= A_MAX)
        return;
    c = &a_log[a_n++];
    c->err = err;
    c->bytes = bytes;
    c->ov = ov;
    c->flags = flags;
    c->tid = GetCurrentThreadId();
    c->internal = ov ? ov->Internal : 0;
    c->high = ov ? ov->InternalHigh : 0;
    c->gor_n = 0xdead;
    c->gor_ret = 999;
    c->gor_gle = 0;
    if (ov && a_sock != INVALID_SOCKET) {
        DWORD f = 0xdead;
        c->gor_ret = WSAGetOverlappedResult(a_sock, ov, &c->gor_n, FALSE, &f);
        c->gor_gle = c->gor_ret ? 0 : WSAGetLastError();
    } else if (ov && a_handle) {
        c->gor_ret = GetOverlappedResult(a_handle, ov, &c->gor_n, FALSE);
        c->gor_gle = c->gor_ret ? 0 : GetLastError();
    }
}

static void CALLBACK a_routine(DWORD err, DWORD bytes, LPWSAOVERLAPPED ov, DWORD flags)
{
    a_note(err, bytes, ov, flags);
}

static VOID CALLBACK a_file(DWORD err, DWORD bytes, LPOVERLAPPED ov)
{
    a_note(err, bytes, ov, 999);
}

static VOID CALLBACK a_user(ULONG_PTR data)
{
    a_note(0, (DWORD)data, NULL, 998);
}

static OVERLAPPED *a_ov(int i, HANDLE ev)
{
    ZeroMemory(&a_ovs[i], sizeof a_ovs[i]);
    a_ovs[i].hEvent = ev;
    return &a_ovs[i];
}

static int a_ix(LPOVERLAPPED ov)
{
    int i;
    if (!ov)
        return -2;
    for (i = 0; i < 4; i++)
        if (ov == &a_ovs[i])
            return i;
    return -1;
}

static void a_calls(void)
{
    int i;
    printf(" calls=%d", a_n);
    for (i = 0; i < a_n; i++) {
        struct a_call *c = &a_log[i];
        printf(" [err=0x%lx bytes=%lu ov=%d flags=%lu tid=%s internal=0x%llx high=%llu gor=%lu/%lu/%lu]", c->err, c->bytes,
               a_ix(c->ov), c->flags, c->tid == g_main ? "same" : "other", c->internal, c->high, c->gor_ret, c->gor_n,
               c->gor_gle);
    }
    a_n = 0;
}

/* A wait's result, whether it took 150 ms or more, and the calls made. */
static void a_waited(const char *kind, DWORD w, ULONGLONG start)
{
    printf(" %s=%lu took=%d", kind, w, GetTickCount64() - start >= 150);
    a_calls();
}

static void a_sleepex(DWORD ms)
{
    ULONGLONG t = GetTickCount64();
    DWORD w = SleepEx(ms, TRUE);
    a_waited("sleepex", w, t);
}

/* A wait that is not alertable (100 ms): the calls it made. */
static void a_plain(void)
{
    Sleep(100);
    printf(" sleep");
    a_calls();
}

static void a_recv(SOCKET s, char *buf, ULONG len, OVERLAPPED *ov, LPWSAOVERLAPPED_COMPLETION_ROUTINE r)
{
    WSABUF b;
    b.len = len;
    b.buf = buf;
    a_cnt = 0xdead;
    a_fl = 0;
    a_sock = s;
    a_handle = NULL;
    WSASetLastError(0xdead);
    a_ret = WSARecv(s, &b, 1, &a_cnt, &a_fl, ov, r);
    a_gle = WSAGetLastError();
}

static void a_send(SOCKET s, const char *text, OVERLAPPED *ov, LPWSAOVERLAPPED_COMPLETION_ROUTINE r)
{
    WSABUF b;
    b.len = (ULONG)strlen(text);
    b.buf = (char *)text;
    a_cnt = 0xdead;
    a_sock = s;
    a_handle = NULL;
    WSASetLastError(0xdead);
    a_ret = WSASend(s, &b, 1, &a_cnt, 0, ov, r);
    a_gle = WSAGetLastError();
}

static void a_line(const char *label, OVERLAPPED *ov)
{
    printf("apc-%s ret=%d gle=%d n=%lu", label, a_ret, a_gle, a_cnt);
    if (ov)
        printf(" internal=0x%llx event=%lu", (unsigned long long)ov->Internal,
               ov->hEvent ? WaitForSingleObject(ov->hEvent, 0) : 999);
}

static void a_state(OVERLAPPED *ov)
{
    printf(" now internal=0x%llx high=%llu event=%lu", (unsigned long long)ov->Internal, (unsigned long long)ov->InternalHigh,
           ov->hEvent ? WaitForSingleObject(ov->hEvent, 0) : 999);
}

/* The packet the port has (within 200 ms), if any. */
static void a_pkt(void)
{
    DWORD bytes = 0xdead;
    ULONG_PTR key = 0;
    LPOVERLAPPED got = NULL;
    BOOL ok = GetQueuedCompletionStatus(g_port, &bytes, &key, &got, 200);
    if (!ok && got == NULL)
        printf(" pkt none");
    else
        printf(" pkt ok=%d bytes=%lu key=0x%lx ov=%d", ok, bytes, (unsigned long)key, a_ix(got));
}

/* ReadFileEx/WriteFileEx(h, ...) with a_file. */
static void a_rfex(HANDLE h, char *buf, DWORD len, OVERLAPPED *ov)
{
    a_sock = INVALID_SOCKET;
    a_handle = h;
    a_cnt = 0xdead;
    SetLastError(0xdead);
    a_ret = ReadFileEx(h, buf, len, ov, a_file);
    a_gle = GetLastError();
}

static void a_wfex(HANDLE h, const char *text, OVERLAPPED *ov)
{
    a_sock = INVALID_SOCKET;
    a_handle = h;
    a_cnt = 0xdead;
    SetLastError(0xdead);
    a_ret = WriteFileEx(h, text, (DWORD)strlen(text), ov, a_file);
    a_gle = GetLastError();
}

static struct {
    SOCKET s;
    int send;
} a_thr;
static char a_tbuf[64];

/* A thread that starts a receive (or a send) with a routine and ends
 * without waiting alertably. */
static DWORD WINAPI a_thread(LPVOID unused)
{
    (void)unused;
    if (a_thr.send)
        a_send(a_thr.s, "thr", a_ov(0, NULL), a_routine);
    else
        a_recv(a_thr.s, a_tbuf, sizeof a_tbuf, a_ov(0, NULL), a_routine);
    return 0;
}

static void apc1530(void)
{
    WSADATA wsa;
    SOCKET a, c, a2, c2, s, p, u, v;
    HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL), ev2 = CreateEventA(NULL, TRUE, FALSE, NULL), t, srv, cli, rd, wr, f;
    OVERLAPPED *ov;
    struct sockaddr_in sa, from;
    int len, fromlen;
    char buf[64], buf2[64], path[MAX_PATH];
    ULONGLONG start;
    DWORD w, n, ret;
    WSABUF b;
    WSAMSG msg;
    GUID g_recvmsg = WSAID_WSARECVMSG, g_sendmsg = WSAID_WSASENDMSG, g_connectex = WSAID_CONNECTEX;
    LPFN_WSARECVMSG recvmsg_ = NULL;
    LPFN_WSASENDMSG sendmsg_ = NULL;
    void *fn = NULL;

    WSAStartup(MAKEWORD(2, 2), &wsa);
    if (!g_port)
        g_port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    if (!g_listener) {
        g_listener = socket(AF_INET, SOCK_STREAM, 0);
        ZeroMemory(&sa, sizeof sa);
        sa.sin_family = AF_INET;
        sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        bind(g_listener, (struct sockaddr *)&sa, sizeof sa);
        listen(g_listener, 8);
    }

    /* Done in the call: a receive of data there, a send. */
    pair(&a, &c, 0);
    send(c, "abc", 3, 0);
    Sleep(100);
    ov = a_ov(0, NULL);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("recv-ready", ov);
    a_plain();
    start = GetTickCount64();
    w = WaitForSingleObjectEx(ev, 100, FALSE);
    a_waited("wfso-plain", w, start);
    a_sleepex(500);
    a_sleepex(0);
    printf("\n");

    ov = a_ov(0, NULL);
    a_send(a, "xyz", ov, a_routine);
    a_line("send", ov);
    a_sleepex(500);
    printf("\n");
    drain(c);

    /* With an event of the program's (set before the call). */
    send(c, "def", 3, 0);
    Sleep(100);
    SetEvent(ev);
    ov = a_ov(0, ev);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("recv-ready-event", ov);
    a_sleepex(500);
    a_state(ov);
    printf("\n");

    /* Pending, then done: the routine waits for an alertable wait. */
    ov = a_ov(0, NULL);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("recv-pending", ov);
    send(c, "later", 5, 0);
    a_plain();
    a_state(ov);
    {
        DWORD gn = 0xdead, gf = 0xdead;
        BOOL gr = WSAGetOverlappedResult(a, ov, &gn, FALSE, &gf);
        printf(" gor=%d/%lu/%d", gr, gn, gr ? 0 : WSAGetLastError());
    }
    a_sleepex(500);
    printf("\n");

    ResetEvent(ev);
    ov = a_ov(0, ev);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("recv-pending-event", ov);
    send(c, "evt", 3, 0);
    Sleep(100);
    a_state(ov);
    a_sleepex(500);
    printf("\n");

    /* Data comes 300 ms into the alertable wait. */
    ov = a_ov(0, NULL);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("recv-pending-wait", ov);
    t = later(c, "thr");
    a_sleepex(3000);
    printf("\n");
    joined(t);

    /* The alertable waits, each after a send done in the call. */
    ResetEvent(ev);
    ov = a_ov(0, NULL);
    a_send(a, "w1", ov, a_routine);
    a_line("wait-wfsoex", ov);
    start = GetTickCount64();
    w = WaitForSingleObjectEx(ev, 1000, TRUE);
    a_waited("wait", w, start);
    printf("\n");
    ov = a_ov(0, NULL);
    a_send(a, "w2", ov, a_routine);
    a_line("wait-wfmoex", ov);
    start = GetTickCount64();
    w = WaitForMultipleObjectsEx(1, &ev, FALSE, 1000, TRUE);
    a_waited("wait", w, start);
    printf("\n");
    ov = a_ov(0, NULL);
    a_send(a, "w3", ov, a_routine);
    a_line("wait-msgwait", ov);
    start = GetTickCount64();
    w = MsgWaitForMultipleObjectsEx(1, &ev, 1000, QS_ALLINPUT, MWMO_ALERTABLE);
    a_waited("wait", w, start);
    printf("\n");
    ov = a_ov(0, NULL);
    a_send(a, "w4", ov, a_routine);
    a_line("wait-wsawait", ov);
    start = GetTickCount64();
    w = WSAWaitForMultipleEvents(1, &ev, FALSE, 1000, TRUE);
    a_waited("wait", w, start);
    printf("\n");
    ov = a_ov(0, NULL);
    a_send(a, "w5", ov, a_routine);
    a_line("wait-signal-and-wait", ov);
    start = GetTickCount64();
    w = SignalObjectAndWait(ev2, ev, 1000, TRUE);
    a_waited("wait", w, start);
    printf(" signalled=%lu\n", WaitForSingleObject(ev2, 0));
    ResetEvent(ev2);
    ov = a_ov(0, NULL);
    a_send(a, "w6", ov, a_routine);
    a_line("wait-msgwait-plain", ov);
    start = GetTickCount64();
    w = MsgWaitForMultipleObjectsEx(1, &ev, 100, QS_ALLINPUT, 0);
    a_waited("wait", w, start);
    a_sleepex(0);
    printf("\n");
    /* A signalled object and a routine to call: which wins. */
    SetEvent(ev);
    ov = a_ov(0, NULL);
    a_send(a, "w7", ov, a_routine);
    a_line("wait-signalled", ov);
    start = GetTickCount64();
    w = WaitForSingleObjectEx(ev, 0, TRUE);
    a_waited("wait", w, start);
    a_sleepex(0);
    printf("\n");
    ResetEvent(ev);
    Sleep(100);
    drain(c);

    /* The order of several: a's receive, a2's, a QueueUserAPC call between
     * their ends, a2's data first. */
    pair(&a2, &c2, 0);
    a_recv(a, buf, sizeof buf, a_ov(0, NULL), a_routine);
    a_recv(a2, buf2, sizeof buf2, a_ov(1, NULL), a_routine);
    a_sock = INVALID_SOCKET;
    a_line("order", NULL);
    send(c2, "two", 3, 0);
    Sleep(100);
    QueueUserAPC(a_user, GetCurrentThread(), 7);
    send(c, "one", 3, 0);
    Sleep(100);
    a_sleepex(500);
    printf("\n");

    /* Two receives of one socket. */
    a_recv(a, buf, 2, a_ov(0, NULL), a_routine);
    a_recv(a, buf2, sizeof buf2, a_ov(1, NULL), a_routine);
    a_line("two", NULL);
    send(c, "abcd", 4, 0);
    Sleep(100);
    a_sleepex(500);
    printf("\n");

    /* Ended: cancelled (CancelIo, CancelIoEx), the peer's close, a reset,
     * the socket's own close. */
    ov = a_ov(0, NULL);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("cancel", ov);
    printf(" cancelio=%d", CancelIo((HANDLE)a));
    a_plain();
    a_state(ov);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("cancelex", ov);
    printf(" cancelioex=%d", CancelIoEx((HANDLE)a, ov));
    a_sleepex(500);
    printf("\n");

    ov = a_ov(0, NULL);
    a_recv(a2, buf, sizeof buf, ov, a_routine);
    a_line("peer-close", ov);
    closesocket(c2);
    Sleep(100);
    a_sleepex(500);
    printf("\n");
    closesocket(a2);

    ov = a_ov(0, NULL);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("reset", ov);
    reset_socket(c);
    Sleep(100);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("reset-again", ov);
    a_sleepex(100);
    printf("\n");
    ov = a_ov(0, NULL);
    a_send(a, "x", ov, a_routine);
    a_line("reset-send", ov);
    a_sleepex(100);
    printf("\n");
    closesocket(a);

    pair(&a, &c, 0);
    ov = a_ov(0, NULL);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("closed", ov);
    closesocket(a);
    a_plain();
    a_sleepex(500);
    printf("\n");
    closesocket(c);

    /* Bound to a completion port: refused, or a packet too? */
    pair(&a, &c, 0x30);
    send(c, "abc", 3, 0);
    Sleep(100);
    ov = a_ov(0, NULL);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("port-ready", ov);
    a_pkt();
    a_sleepex(100);
    printf("\n");
    ov = a_ov(0, NULL);
    a_recv(a, buf, sizeof buf, ov, a_routine);
    a_line("port-pending", ov);
    send(c, "abc", 3, 0);
    a_sleepex(300);
    a_pkt();
    printf("\n");
    closesocket(a);
    closesocket(c);

    /* No OVERLAPPED: the routine is not used? A socket without
     * WSA_FLAG_OVERLAPPED. */
    pair(&a, &c, 0);
    send(c, "abc", 3, 0);
    Sleep(100);
    a_recv(a, buf, sizeof buf, NULL, a_routine);
    a_line("no-overlapped", NULL);
    a_sleepex(100);
    printf("\n");
    sync_pair(&s, &p);
    send(p, "abc", 3, 0);
    Sleep(100);
    ov = a_ov(0, NULL);
    a_recv(s, buf, sizeof buf, ov, a_routine);
    a_line("sync-socket", ov);
    a_sleepex(100);
    printf("\n");
    closesocket(s);
    closesocket(p);

    /* The thread that started it ends before an alertable wait: pending
     * then data, and done in the call. */
    a_thr.s = a;
    a_thr.send = 0;
    t = CreateThread(NULL, 0, a_thread, NULL, 0, NULL);
    joined(t);
    a_sock = a;
    a_line("thread-pending", &a_ovs[0]);
    Sleep(100);
    a_state(&a_ovs[0]);
    send(c, "abc", 3, 0);
    Sleep(100);
    a_state(&a_ovs[0]);
    a_sleepex(100);
    {
        u_long avail = 0;
        ioctlsocket(a, FIONREAD, &avail);
        printf(" unread=%lu\n", avail);
    }
    a_thr.send = 1;
    t = CreateThread(NULL, 0, a_thread, NULL, 0, NULL);
    joined(t);
    a_line("thread-done", &a_ovs[0]);
    a_sleepex(100);
    printf("\n");
    drain(c);
    drain(a);

    /* ReadFileEx and WriteFileEx of a socket. */
    send(c, "abc", 3, 0);
    Sleep(100);
    ov = a_ov(0, NULL);
    a_rfex((HANDLE)a, buf, sizeof buf, ov);
    a_line("rfex-ready", ov);
    a_plain();
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, ev);
    SetEvent(ev);
    a_rfex((HANDLE)a, buf, sizeof buf, ov);
    a_line("rfex-pending", ov);
    send(c, "later", 5, 0);
    Sleep(100);
    a_state(ov);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_wfex((HANDLE)a, "wfex", ov);
    a_line("wfex", ov);
    a_sleepex(500);
    printf("\n");
    drain(c);
    ov = a_ov(0, NULL);
    a_rfex((HANDLE)a, buf, sizeof buf, ov);
    a_line("rfex-cancel", ov);
    CancelIo((HANDLE)a);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_rfex((HANDLE)a, buf, sizeof buf, ov);
    a_line("rfex-reset", ov);
    reset_socket(c);
    Sleep(100);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_rfex((HANDLE)a, buf, sizeof buf, ov);
    a_line("rfex-reset-again", ov);
    a_sleepex(100);
    printf("\n");
    closesocket(a);

    /* UDP: WSASendTo, WSARecvFrom (pending, a datagram longer than the
     * buffer), WSARecvMsg, WSASendMsg, WSAIoctl. */
    u = WSASocketA(AF_INET, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, WSA_FLAG_OVERLAPPED);
    v = WSASocketA(AF_INET, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, WSA_FLAG_OVERLAPPED);
    bind_any(u, INADDR_LOOPBACK);
    bind_any(v, INADDR_LOOPBACK);
    len = sizeof sa;
    getsockname(v, (struct sockaddr *)&sa, &len);
    b.buf = buf;
    b.len = sizeof buf;
    ov = a_ov(0, NULL);
    a_sock = v;
    a_cnt = 0xdead;
    a_fl = 0;
    fromlen = sizeof from;
    WSASetLastError(0xdead);
    a_ret = WSARecvFrom(v, &b, 1, &a_cnt, &a_fl, (struct sockaddr *)&from, &fromlen, ov, a_routine);
    a_gle = WSAGetLastError();
    a_line("recvfrom-pending", ov);
    {
        WSABUF sb;
        OVERLAPPED *ov1 = a_ov(1, NULL);
        sb.buf = "dgram";
        sb.len = 5;
        a_sock = u;
        WSASetLastError(0xdead);
        ret = WSASendTo(u, &sb, 1, &n, 0, (struct sockaddr *)&sa, sizeof sa, ov1, a_routine);
        printf(" sendto=%d/%d/%lu", (int)ret, WSAGetLastError(), n);
    }
    Sleep(100);
    a_sock = v;
    a_sleepex(500);
    printf(" fromlen=%d\n", fromlen);
    b.len = 4;
    ov = a_ov(0, NULL);
    a_cnt = 0xdead;
    a_fl = 0;
    fromlen = sizeof from;
    WSASetLastError(0xdead);
    a_ret = WSARecvFrom(v, &b, 1, &a_cnt, &a_fl, (struct sockaddr *)&from, &fromlen, ov, a_routine);
    a_gle = WSAGetLastError();
    a_line("recvfrom-long", ov);
    sendto(u, "123456789", 9, 0, (struct sockaddr *)&sa, sizeof sa);
    Sleep(100);
    a_sleepex(500);
    printf(" flags=%lu\n", a_fl);

    n = 0;
    WSAIoctl(v, SIO_GET_EXTENSION_FUNCTION_POINTER, &g_recvmsg, sizeof g_recvmsg, &recvmsg_, sizeof recvmsg_, &n, NULL, NULL);
    WSAIoctl(v, SIO_GET_EXTENSION_FUNCTION_POINTER, &g_sendmsg, sizeof g_sendmsg, &sendmsg_, sizeof sendmsg_, &n, NULL, NULL);
    if (recvmsg_ && sendmsg_) {
        b.len = sizeof buf;
        ZeroMemory(&msg, sizeof msg);
        msg.name = (LPSOCKADDR)&from;
        msg.namelen = sizeof from;
        msg.lpBuffers = &b;
        msg.dwBufferCount = 1;
        ov = a_ov(0, NULL);
        a_cnt = 0xdead;
        a_fl = 0;
        WSASetLastError(0xdead);
        a_ret = recvmsg_(v, &msg, &a_cnt, ov, a_routine);
        a_gle = WSAGetLastError();
        a_line("recvmsg-pending", ov);
        sendto(u, "msg", 3, 0, (struct sockaddr *)&sa, sizeof sa);
        Sleep(100);
        a_sleepex(500);
        printf(" msgflags=%lu namelen=%d\n", msg.dwFlags, msg.namelen);
        {
            WSABUF sb;
            WSAMSG sm;
            sb.buf = "smsg";
            sb.len = 4;
            ZeroMemory(&sm, sizeof sm);
            sm.name = (LPSOCKADDR)&sa;
            sm.namelen = sizeof sa;
            sm.lpBuffers = &sb;
            sm.dwBufferCount = 1;
            ov = a_ov(0, NULL);
            a_sock = u;
            a_cnt = 0xdead;
            WSASetLastError(0xdead);
            a_ret = sendmsg_(u, &sm, 0, &a_cnt, ov, a_routine);
            a_gle = WSAGetLastError();
            a_line("sendmsg", ov);
            a_sleepex(500);
            printf("\n");
        }
    } else {
        printf("apc-recvmsg none\n");
    }
    ov = a_ov(0, NULL);
    a_sock = u;
    a_cnt = 0xdead;
    WSASetLastError(0xdead);
    a_ret = WSAIoctl(u, SIO_GET_EXTENSION_FUNCTION_POINTER, &g_connectex, sizeof g_connectex, &fn, sizeof fn, &a_cnt, ov,
                     a_routine);
    a_gle = WSAGetLastError();
    a_line("ioctl", ov);
    printf(" fn=%d", fn != NULL);
    a_sleepex(500);
    printf("\n");
    closesocket(u);
    closesocket(v);

    /* ReadFileEx and WriteFileEx of a named pipe (byte mode). */
    srv = CreateNamedPipeA("\\\\.\\pipe\\otw-apc1530", PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 1, 4096, 4096,
                           0, NULL);
    cli = CreateFileA("\\\\.\\pipe\\otw-apc1530", GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED,
                      NULL);
    ConnectNamedPipe(srv, a_ov(3, NULL));
    WriteFile(cli, "abc", 3, &n, a_ov(3, NULL));
    Sleep(100);
    ov = a_ov(0, NULL);
    a_rfex(srv, buf, sizeof buf, ov);
    a_line("pipe-rfex-ready", ov);
    a_plain();
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_rfex(srv, buf, sizeof buf, ov);
    a_line("pipe-rfex-pending", ov);
    WriteFile(cli, "later", 5, &n, a_ov(3, NULL));
    Sleep(100);
    a_state(ov);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_wfex(srv, "back", ov);
    a_line("pipe-wfex", ov);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_rfex(srv, buf, 2, ov);
    a_line("pipe-rfex-short", ov);
    WriteFile(cli, "abcd", 4, &n, a_ov(3, NULL));
    Sleep(100);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_rfex(srv, buf, sizeof buf, ov);
    a_line("pipe-rfex-rest", ov);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_rfex(srv, buf, sizeof buf, ov);
    a_line("pipe-rfex-cancel", ov);
    CancelIo(srv);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_rfex(srv, buf, sizeof buf, ov);
    a_line("pipe-rfex-broken", ov);
    CloseHandle(cli);
    Sleep(100);
    a_sleepex(500);
    printf("\n");
    ov = a_ov(0, NULL);
    a_rfex(srv, buf, sizeof buf, ov);
    a_line("pipe-rfex-after", ov);
    a_sleepex(100);
    printf("\n");
    CloseHandle(srv);

    /* An anonymous pipe (no overlapped I/O). */
    CreatePipe(&rd, &wr, NULL, 0);
    WriteFile(wr, "abc", 3, &n, NULL);
    ov = a_ov(0, NULL);
    a_rfex(rd, buf, sizeof buf, ov);
    a_line("anon-rfex", ov);
    a_sleepex(100);
    printf("\n");
    CloseHandle(rd);
    CloseHandle(wr);

    /* A file opened with overlapped I/O: write, read, the end, and an
     * event given. */
    GetTempPathA(MAX_PATH, path);
    strcat(path, "otw-apc1530.txt");
    f = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE,
                    NULL);
    ov = a_ov(0, NULL);
    a_wfex(f, "hello", ov);
    a_line("file-wfex", ov);
    a_plain();
    a_sleepex(500);
    printf("\n");
    ResetEvent(ev);
    ov = a_ov(0, ev);
    a_rfex(f, buf, sizeof buf, ov);
    a_line("file-rfex", ov);
    a_sleepex(500);
    a_state(ov);
    printf("\n");
    ov = a_ov(0, NULL);
    ov->Offset = 5;
    a_rfex(f, buf, sizeof buf, ov);
    a_line("file-rfex-eof", ov);
    a_sleepex(100);
    printf("\n");
    ov = a_ov(0, NULL);
    ov->Offset = 2;
    a_rfex(f, buf, 2, ov);
    a_line("file-rfex-offset", ov);
    a_sleepex(500);
    printf(" got=%.2s\n", buf);
    CloseHandle(f);
    f = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE, NULL);
    ov = a_ov(0, NULL);
    a_wfex(f, "sync", ov);
    a_line("file-sync-wfex", ov);
    a_sleepex(100);
    printf("\n");
    CloseHandle(f);
    printf("apc-end\n");
}

/* Round dup1553 (#1553, #1552), run last. A socket's copy made by
 * DuplicateHandle in the process: in select's sets, WSAAsyncSelect of it,
 * a completion port bound through it or through the socket (I/O on
 * either, SetFileCompletionNotificationModes, the copy closed). Then
 * waits on a socket's handle (the file object's event) before and after
 * each kind of I/O, a copy's, timed, among others and with messages; and
 * what NtQueryObject, GetFinalPathNameByHandleW, GetFileInformationByHandleEx
 * and NtQueryInformationFile tell of sockets of each kind.
 *
 * Lines "dup-CASE ..." (#1553) and "fobj-CASE ..." (#1552); a wait's
 * ret is WaitForSingleObject's with timeout 0 unless named; "before" and
 * "after" a step's. Data from the peer is sent 100 ms before the call. */
#pragma comment(lib, "user32.lib")
#include <tlhelp32.h>

static char g_dbuf[64];

static int d_io(SOCKET s, int receive, OVERLAPPED *ov)
{
    WSABUF wb;
    DWORD n = 0, fl = 0;
    int r;
    wb.len = receive ? sizeof g_dbuf : 2;
    wb.buf = receive ? g_dbuf : (char *)"dw";
    if (receive)
        memset(g_dbuf, 0, sizeof g_dbuf);
    r = receive ? WSARecv(s, &wb, 1, &n, &fl, ov, NULL) : WSASend(s, &wb, 1, &n, 0, ov, NULL);
    return r == 0 ? 0 : WSAGetLastError();
}

static DWORD d_w(SOCKET s)
{
    return WaitForSingleObject((HANDLE)s, 0);
}

static void d_data(SOCKET c, const char *text)
{
    send(c, text, (int)strlen(text), 0);
    Sleep(100);
}

static void d_pkt(const char *label, HANDLE port, OVERLAPPED *mine)
{
    DWORD n = 0xdead, e;
    ULONG_PTR key = 0xdead;
    OVERLAPPED *got = NULL;
    BOOL r;
    SetLastError(0);
    r = GetQueuedCompletionStatus(port, &n, &key, &got, 500);
    e = GetLastError();
    printf("dup-%s ret=%d gle=%lu bytes=%lu key=%lu ov=%s\n", label, r, r ? 0 : e, n, (unsigned long)key,
           got == NULL ? "null" : got == mine ? "same" : "other");
}

static void d_select(const char *label, SOCKET s1, SOCKET s2, int write, SOCKET a, SOCKET d)
{
    fd_set set;
    struct timeval tv = {1, 0};
    int r;
    FD_ZERO(&set);
    FD_SET(s1, &set);
    if (s2 != INVALID_SOCKET)
        FD_SET(s2, &set);
    r = select(0, write ? NULL : &set, write ? &set : NULL, NULL, &tv);
    printf("dup-%s ret=%d gle=%d count=%u first=%s isset-copy=%d isset-original=%d\n", label, r, r < 0 ? WSAGetLastError() : 0,
           set.fd_count, set.fd_count == 0 ? "none" : set.fd_array[0] == d ? "copy" : set.fd_array[0] == a ? "original" : "other",
           FD_ISSET(d, &set) != 0, FD_ISSET(a, &set) != 0);
}

static SOCKET d_copy(SOCKET s)
{
    HANDLE h = NULL;
    DuplicateHandle(GetCurrentProcess(), (HANDLE)s, GetCurrentProcess(), &h, 0, FALSE, DUPLICATE_SAME_ACCESS);
    return (SOCKET)h;
}

static void d_async(const char *label, HWND w, SOCKET a, SOCKET d)
{
    MSG m;
    int got = 0;
    char which[64] = "";
    while (PeekMessageA(&m, w, WM_USER + 7, WM_USER + 8, PM_REMOVE)) {
        got++;
        sprintf(which + strlen(which), "%s%u:%s:0x%x", got > 1 ? "," : "", m.message - WM_USER, m.wParam == d ? "copy" : m.wParam == a ? "original" : "other",
                (unsigned)WSAGETSELECTEVENT(m.lParam));
        if (got >= 3)
            break;
    }
    printf("dup-%s got=%d msgs=%s\n", label, got, which);
}

static void dup_part(void)
{
    SOCKET a, c, d, x;
    HANDLE port, h;
    OVERLAPPED ov1, ov2;
    HWND w;
    u_long zero = 0;
    int r;
    BOOL b;
    char buf[64];

    /* select of a copy. */
    pair(&a, &c, 0);
    d = d_copy(a);
    d_data(c, "se");
    d_select("select-copy", d, INVALID_SOCKET, 0, a, d);
    d_select("select-both", a, d, 0, a, d);
    d_select("select-write-copy", d, INVALID_SOCKET, 1, a, d);
    recv(a, buf, sizeof buf, 0);
    d_select("select-copy-empty", d, INVALID_SOCKET, 0, a, d);

    /* WSAAsyncSelect of the copy, then of the socket. */
    w = CreateWindowExA(0, "STATIC", "", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
    r = WSAAsyncSelect(d, w, WM_USER + 7, FD_READ);
    d_data(c, "as");
    printf("dup-async-copy ret=%d\n", r);
    d_async("async-copy-msgs", w, a, d);
    recv(a, buf, sizeof buf, 0);
    d_async("async-copy-after-recv", w, a, d);
    r = WSAAsyncSelect(a, w, WM_USER + 8, FD_READ);
    d_data(c, "ao");
    printf("dup-async-original ret=%d\n", r);
    d_async("async-original-msgs", w, a, d);
    recv(d, buf, sizeof buf, 0);
    d_async("async-original-after-recv", w, a, d);
    WSAAsyncSelect(a, w, 0, 0);
    WSAAsyncSelect(d, w, 0, 0);
    r = ioctlsocket(a, FIONBIO, &zero);
    printf("dup-async-off ret=%d\n", r);
    DestroyWindow(w);
    closesocket(d);
    closesocket(a);
    closesocket(c);

    /* A completion port bound through the copy. */
    pair(&a, &c, 0);
    d = d_copy(a);
    port = CreateIoCompletionPort((HANDLE)d, NULL, 55, 0);
    printf("dup-iocp-bind-copy valid=%d\n", port != NULL);
    SetLastError(0);
    h = CreateIoCompletionPort((HANDLE)a, port, 66, 0);
    printf("dup-iocp-bind-original ret=%d gle=%lu\n", h != NULL, GetLastError());
    SetLastError(0);
    b = BindIoCompletionCallback((HANDLE)a, done, 0);
    printf("dup-iocp-bind-pool ret=%d gle=%lu\n", b, GetLastError());
    d_data(c, "ab");
    ZeroMemory(&ov1, sizeof ov1);
    printf("dup-iocp-recv-original ret=%d\n", d_io(a, 1, &ov1));
    d_pkt("iocp-recv-original-packet", port, &ov1);
    ZeroMemory(&ov2, sizeof ov2);
    printf("dup-iocp-send-copy ret=%d\n", d_io(d, 0, &ov2));
    d_pkt("iocp-send-copy-packet", port, &ov2);
    ZeroMemory(&ov1, sizeof ov1);
    printf("dup-iocp-pending-copy ret=%d\n", d_io(d, 1, &ov1));
    d_data(c, "cd");
    d_pkt("iocp-pending-copy-packet", port, &ov1);
    printf("dup-iocp-close-copy ret=%d\n", closesocket(d));
    ZeroMemory(&ov2, sizeof ov2);
    printf("dup-iocp-send-after-close ret=%d\n", d_io(a, 0, &ov2));
    d_pkt("iocp-send-after-close-packet", port, &ov2);
    d_pkt("iocp-none", port, NULL);
    closesocket(a);
    closesocket(c);
    CloseHandle(port);

    /* Bound through the socket, then a copy made; the copy's notification
     * mode. */
    pair(&a, &c, 0);
    port = CreateIoCompletionPort((HANDLE)a, NULL, 66, 0);
    d = d_copy(a);
    SetLastError(0);
    h = CreateIoCompletionPort((HANDLE)d, port, 55, 0);
    printf("dup-iocp2-bind-copy ret=%d gle=%lu\n", h != NULL, GetLastError());
    ZeroMemory(&ov2, sizeof ov2);
    printf("dup-iocp2-send-copy ret=%d\n", d_io(d, 0, &ov2));
    d_pkt("iocp2-send-copy-packet", port, &ov2);
    printf("dup-iocp2-skip-copy ret=%d\n", SetFileCompletionNotificationModes((HANDLE)d, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS));
    ZeroMemory(&ov2, sizeof ov2);
    printf("dup-iocp2-send-original ret=%d\n", d_io(a, 0, &ov2));
    d_pkt("iocp2-send-original-packet", port, &ov2);
    /* The socket's value closed, the copy's I/O. */
    closesocket(a);
    ZeroMemory(&ov1, sizeof ov1);
    printf("dup-iocp2-pending-after-close ret=%d\n", d_io(d, 1, &ov1));
    d_data(c, "ef");
    d_pkt("iocp2-pending-after-close-packet", port, &ov1);
    x = d;
    closesocket(x);
    closesocket(c);
    CloseHandle(port);
}

typedef LONG(WINAPI *query_file_t)(HANDLE, PVOID, PVOID, ULONG, int);

static void d_name(const char *label, SOCKET s)
{
    query_object_t query = (query_object_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryObject");
    union {
        char raw[1024];
        struct {
            USHORT Length, MaximumLength;
            PWSTR Buffer;
        } name;
    } info;
    ULONG got;
    LONG status;
    int k;
    for (k = 1; k <= 2; k++) {
        memset(&info, 0, sizeof info);
        got = 0xdead;
        status = query((HANDLE)s, k, &info, sizeof info, &got);
        printf("fobj-%s-%s status=0x%lx got=%lu length=%u max=%u name=%.*ls\n", label, k == 1 ? "name" : "type", (unsigned long)status, got,
               info.name.Length, info.name.MaximumLength, status ? 0 : info.name.Length / 2, info.name.Buffer ? info.name.Buffer : L"");
    }
}

static void d_paths(SOCKET s)
{
    query_object_t query = (query_object_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryObject");
    query_file_t file = (query_file_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryInformationFile");
    WCHAR path[MAX_PATH];
    union {
        char raw[1024];
        FILE_NAME_INFO name;
    } info;
    struct {
        ULONG_PTR status;
        ULONG_PTR information;
    } iosb;
    DWORD flags[] = {0, 1, 2, 4}, ret, e;
    ULONG got;
    LONG status;
    int k;
    BOOL b;
    for (k = 0; k < 2; k++) {
        got = 0xdead;
        status = query((HANDLE)s, k + 1, info.raw, 8, &got);
        printf("fobj-small-%s status=0x%lx got=%lu\n", k ? "type" : "name", (unsigned long)status, got);
        got = 0xdead;
        status = query((HANDLE)s, k + 1, NULL, 0, &got);
        printf("fobj-zero-%s status=0x%lx got=%lu\n", k ? "type" : "name", (unsigned long)status, got);
    }
    for (k = 0; k < 4; k++) {
        memset(path, 0, sizeof path);
        SetLastError(0xbeef);
        ret = GetFinalPathNameByHandleW((HANDLE)s, path, MAX_PATH, flags[k]);
        e = GetLastError();
        printf("fobj-final-path flags=%lu ret=%lu gle=%lu path=%ls\n", flags[k], ret, e, path);
    }
    memset(&info, 0, sizeof info);
    SetLastError(0xbeef);
    b = GetFileInformationByHandleEx((HANDLE)s, FileNameInfo, &info, sizeof info);
    e = GetLastError();
    printf("fobj-file-name-info ret=%d gle=%lu length=%lu name=%.*ls\n", b, e, b ? info.name.FileNameLength : 0,
           b ? (int)(info.name.FileNameLength / 2) : 0, b ? info.name.FileName : L"");
    memset(&info, 0, sizeof info);
    memset(&iosb, 0xee, sizeof iosb);
    status = file((HANDLE)s, &iosb, &info, sizeof info, 9);
    printf("fobj-query-file-name status=0x%lx info=0x%llx length=%lu\n", (unsigned long)status, (unsigned long long)iosb.information,
           status ? 0 : info.name.FileNameLength);
    memset(&iosb, 0xee, sizeof iosb);
    status = file((HANDLE)s, &iosb, &info, sizeof info, 16);
    printf("fobj-query-file-mode status=0x%lx mode=0x%lx\n", (unsigned long)status, status ? 0 : *(ULONG *)info.raw);
}

/* Step `label` on `s`: its wait before, the step's return, the wait after. */
#define D_STEP(label, s, call)                                                                                                                 \
    do {                                                                                                                                       \
        DWORD before_ = d_w(s);                                                                                                                \
        int r_ = (call);                                                                                                                       \
        printf("fobj-%s before=%lu ret=%d after=%lu\n", label, before_, r_, d_w(s));                                                         \
    } while (0)

static void fobj_part(void)
{
    SOCKET a, c, d, l, u, un, cl, s, p, x;
    OVERLAPPED ov, ov2;
    HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL), t, port, two[2];
    struct sockaddr_in sa;
    int len = sizeof sa, r;
    DWORD n, began, fl;
    char buf[64];
    OVERLAPPED *got;
    ULONG_PTR key;

    pair(&a, &c, 0);
    d = d_copy(a);
    printf("fobj-fresh ret=%lu copy=%lu peer=%lu\n", d_w(a), d_w(d), d_w(c));
    l = socket(AF_INET, SOCK_STREAM, 0);
    ZeroMemory(&sa, sizeof sa);
    sa.sin_family = AF_INET;
    sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(l, (struct sockaddr *)&sa, sizeof sa);
    listen(l, 4);
    getsockname(l, (struct sockaddr *)&sa, &len);
    un = socket(AF_INET, SOCK_STREAM, 0);
    u = socket(AF_INET, SOCK_DGRAM, 0);
    printf("fobj-kinds listener=%lu unconnected=%lu udp=%lu\n", d_w(l), d_w(un), d_w(u));
    cl = socket(AF_INET, SOCK_STREAM, 0);
    r = connect(cl, (struct sockaddr *)&sa, sizeof sa);
    printf("fobj-connected ret=%d wait=%lu listener=%lu\n", r, d_w(cl), d_w(l));
    x = accept(l, NULL, NULL);
    printf("fobj-accept wait=%lu listener=%lu accepted=%lu\n", d_w(x), d_w(l), d_w(x));
    closesocket(x);
    closesocket(cl);

    /* Each kind of I/O on the accepted socket `a`. */
    d_data(c, "e1");
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    D_STEP("recv-event-done", a, d_io(a, 1, &ov));
    d_data(c, "n1");
    ZeroMemory(&ov, sizeof ov);
    D_STEP("recv-noevent-done", a, d_io(a, 1, &ov));
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    D_STEP("recv-event-pending", a, d_io(a, 1, &ov));
    d_data(c, "e2");
    printf("fobj-recv-event-ended event=%lu wait=%lu\n", WaitForSingleObject(ev, 0), d_w(a));
    ZeroMemory(&ov, sizeof ov);
    D_STEP("recv-noevent-pending", a, d_io(a, 1, &ov));
    d_data(c, "n2");
    printf("fobj-recv-noevent-ended wait=%lu\n", d_w(a));
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    D_STEP("recv-event-pending2", a, d_io(a, 1, &ov));
    d_data(c, "e3");
    printf("fobj-recv-event-ended2 event=%lu wait=%lu\n", WaitForSingleObject(ev, 0), d_w(a));
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    D_STEP("send-event", a, d_io(a, 0, &ov));
    ZeroMemory(&ov, sizeof ov);
    D_STEP("send-noevent", a, d_io(a, 0, &ov));
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    D_STEP("send-event2", a, d_io(a, 0, &ov));
    d_data(c, "b1");
    D_STEP("recv-blocking", a, recv(a, buf, sizeof buf, 0));
    D_STEP("send-blocking", a, send(a, "sb", 2, 0));
    ZeroMemory(&ov, sizeof ov);
    D_STEP("recv-noevent-pending3", a, d_io(a, 1, &ov));
    d_data(c, "n3");
    printf("fobj-recv-noevent-ended3 wait=%lu\n", d_w(a));
    d_data(c, "b2");
    D_STEP("recv-blocking2", a, recv(a, buf, sizeof buf, 0));
    d_data(c, "b3");
    D_STEP("wsarecv-blocking", a, d_io(a, 1, NULL) == 0 ? 0 : -1);
    d_data(c, "rf");
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    D_STEP("readfile-event", a, ReadFile((HANDLE)a, buf, sizeof buf, &n, &ov));
    d_data(c, "rn");
    ZeroMemory(&ov, sizeof ov);
    D_STEP("readfile-noevent", a, ReadFile((HANDLE)a, buf, sizeof buf, &n, &ov));
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    D_STEP("recv-event-pending3", a, d_io(a, 1, &ov));
    D_STEP("recv-event-cancel", a, CancelIoEx((HANDLE)a, &ov));
    printf("fobj-recv-event-cancelled event=%lu internal=0x%llx\n", WaitForSingleObject(ev, 100), (unsigned long long)ov.Internal);
    ZeroMemory(&ov, sizeof ov);
    D_STEP("recv-noevent-pending4", a, d_io(a, 1, &ov));
    D_STEP("recv-noevent-cancel", a, CancelIoEx((HANDLE)a, &ov));
    Sleep(100);
    printf("fobj-recv-noevent-cancelled wait=%lu internal=0x%llx\n", d_w(a), (unsigned long long)ov.Internal);

    /* The copy is the same file object. */
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    d_io(a, 1, &ov);
    d_data(c, "cz");
    printf("fobj-copy-unset wait=%lu copy=%lu\n", d_w(a), d_w(d));
    ZeroMemory(&ov, sizeof ov);
    D_STEP("copy-pending", d, d_io(d, 1, &ov));
    printf("fobj-copy-pending-original wait=%lu\n", d_w(a));
    d_data(c, "cp");
    printf("fobj-copy-ended wait=%lu copy=%lu\n", d_w(a), d_w(d));

    /* A timed wait, ended by data 300 ms on. */
    ZeroMemory(&ov, sizeof ov);
    d_io(a, 1, &ov);
    t = later(c, "tw");
    began = GetTickCount();
    r = (int)WaitForSingleObject((HANDLE)a, 3000);
    printf("fobj-timed ret=%d waited=%d\n", r, GetTickCount() - began >= 150);
    joined(t);
    ZeroMemory(&ov, sizeof ov);
    d_io(a, 1, &ov);
    began = GetTickCount();
    r = (int)WaitForSingleObject((HANDLE)a, 300);
    printf("fobj-timed-out ret=%d waited=%d\n", r, GetTickCount() - began >= 150);

    /* Among others (the receive above still pending: not signalled). */
    ResetEvent(ev);
    two[0] = ev;
    two[1] = (HANDLE)a;
    printf("fobj-multi-unset any=%lu msg=%lu\n", WaitForMultipleObjects(2, two, FALSE, 0), MsgWaitForMultipleObjects(1, &two[1], FALSE, 0, QS_ALLINPUT));
    t = later(c, "mw");
    began = GetTickCount();
    r = (int)WaitForMultipleObjects(2, two, FALSE, 3000);
    printf("fobj-multi-ended ret=%d waited=%d\n", r, GetTickCount() - began >= 150);
    joined(t);
    printf("fobj-multi-set any=%lu all=%lu msg=%lu\n", WaitForMultipleObjects(2, two, FALSE, 0), WaitForMultipleObjects(2, two, TRUE, 0),
           MsgWaitForMultipleObjects(1, &two[1], FALSE, 0, QS_ALLINPUT));
    two[0] = (HANDLE)d;
    SetLastError(0);
    r = (int)WaitForMultipleObjects(2, two, TRUE, 0);
    printf("fobj-multi-copy-all ret=%d gle=%lu any=%lu\n", r, GetLastError(), WaitForMultipleObjects(2, two, FALSE, 0));

    /* Bound to a completion port. */
    port = CreateIoCompletionPort((HANDLE)a, NULL, 9, 0);
    d_data(c, "p1");
    ZeroMemory(&ov, sizeof ov);
    D_STEP("port-recv-done", a, d_io(a, 1, &ov));
    GetQueuedCompletionStatus(port, &n, &key, &got, 500);
    ZeroMemory(&ov, sizeof ov);
    D_STEP("port-recv-pending", a, d_io(a, 1, &ov));
    d_data(c, "p2");
    r = GetQueuedCompletionStatus(port, &n, &key, &got, 500);
    printf("fobj-port-recv-ended packet=%d wait=%lu\n", r, d_w(a));
    ZeroMemory(&ov2, sizeof ov2);
    D_STEP("port-send", a, d_io(a, 0, &ov2));
    GetQueuedCompletionStatus(port, &n, &key, &got, 500);

    /* A socket made without WSA_FLAG_OVERLAPPED, during its blocking
     * receive (another thread waits on it). */
    sync_pair(&s, &p);
    t = later(p, "sy");
    Sleep(50);
    {
        DWORD before = d_w(s);
        fl = 0;
        n = (DWORD)recv(s, buf, sizeof buf, 0);
        printf("fobj-sync-recv before=%lu ret=%ld after=%lu\n", before, (long)n, d_w(s));
    }
    joined(t);

    /* Names. */
    d_name("accepted", a);
    d_name("copy", d);
    d_name("listener", l);
    d_name("udp", u);
    d_name("unconnected", un);
    d_name("sync", s);
    d_paths(a);

    /* A socket closed. */
    closesocket(un);
    SetLastError(0);
    r = (int)WaitForSingleObject((HANDLE)un, 0);
    printf("fobj-closed ret=%d gle=%lu\n", r, GetLastError());

    closesocket(s);
    closesocket(p);
    closesocket(u);
    closesocket(l);
    closesocket(d);
    closesocket(a);
    closesocket(c);
    CloseHandle(port);
    CloseHandle(ev);
}

typedef LONG(WINAPI *query_thread_t)(HANDLE, int, PVOID, ULONG, PULONG);

static DWORD WINAPI dup_watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(60000);
    printf("dup-watchdog\n");
    ExitProcess(4);
    return 0;
}

/* sock1529's watchdog suspended (found by its start address: the rounds
 * before took most of its two minutes), this round's own started. */
static void dup_watch(void)
{
    query_thread_t query = (query_thread_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryInformationThread");
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0), t;
    THREADENTRY32 e;
    PVOID start;
    e.dwSize = sizeof e;
    if (snap != INVALID_HANDLE_VALUE && Thread32First(snap, &e)) {
        do {
            if (e.th32OwnerProcessID != GetCurrentProcessId() || !(t = OpenThread(THREAD_ALL_ACCESS, FALSE, e.th32ThreadID)))
                continue;
            start = NULL;
            query(t, 9, &start, sizeof start, NULL);
            if (start == (PVOID)watchdog)
                SuspendThread(t);
            CloseHandle(t);
        } while (Thread32Next(snap, &e));
    }
    if (snap != INVALID_HANDLE_VALUE)
        CloseHandle(snap);
    CloseHandle(CreateThread(NULL, 0, dup_watchdog, NULL, 0, NULL));
}

static void dup1553(void)
{
    dup_watch();
    dup_part();
    fobj_part();
    printf("dup-done\n");
}

/* Round ev1594 (#1594, #1595): WSAEventSelect and WSAEnumNetworkEvents
 * (what each FD_ event records and what re-enables it, the event's state,
 * the socket's non-blocking mode, an accepted socket's selection, a copy),
 * WSAAsyncSelect's messages as data and connections come and as
 * WSAEventSelect replaces it (and back), and WSAPoll (each events bit, a
 * negative fd, a closed value, a copy, a peer's close and reset, listening,
 * connecting, refused, UDP, the timeouts). Run last (`bind1246 ev1594`:
 * this round alone), under a watchdog of its own (the others' suspended).
 *
 * Lines "ev-LABEL ..."; an enumeration "before=W ret= gle= events=0xE
 * errs=BIT:CODE,.. others=zero|untouched|mixed after=W" (W: the event's
 * WaitForSingleObject(0) before and after: 0 set, 258 not; errs the
 * iErrorCode of each event recorded; others those of the rest, given
 * 0xcccccccc); messages "got=N msgs=EVENT:ERROR:s|o,..." (s: wParam the
 * socket); a poll "ret= gle= revents=0xR,.. waited=0|1|2" (1: 150 ms or
 * more, 2: 1.5 s or more; revents given 0x7777). */
#define EV_MSG (WM_USER + 20)
static WSAEVENT g_ev;
static HWND g_evw;

static DWORD ev_w(WSAEVENT e)
{
    return WaitForSingleObject(e, 0);
}

static void ev_enum(const char *label, SOCKET s, WSAEVENT e)
{
    WSANETWORKEVENTS ne;
    char errs[160] = "";
    int r, i, zero = 0, untouched = 0;
    DWORD before = ev_w(g_ev);
    memset(&ne, 0xcc, sizeof ne);
    r = WSAEnumNetworkEvents(s, e, &ne);
    for (i = 0; r == 0 && i < FD_MAX_EVENTS; i++) {
        if (ne.lNetworkEvents & (1 << i))
            sprintf(errs + strlen(errs), "%s%d:%d", *errs ? "," : "", i, ne.iErrorCode[i]);
        else if (ne.iErrorCode[i] == 0)
            zero++;
        else if (ne.iErrorCode[i] == (int)0xcccccccc)
            untouched++;
    }
    printf("ev-%s before=%lu ret=%d gle=%d events=0x%lx errs=%s others=%s after=%lu\n", label, before, r, r ? WSAGetLastError() : 0,
           r ? 0 : (unsigned long)ne.lNetworkEvents, errs, r ? "-" : untouched == 0 ? "zero" : zero == 0 ? "untouched" : "mixed", ev_w(g_ev));
}

static void ev_msgs(const char *label, SOCKET s)
{
    MSG m;
    int got = 0;
    char which[160] = "";
    while (got < 6 && PeekMessageA(&m, g_evw, EV_MSG, EV_MSG, PM_REMOVE)) {
        got++;
        sprintf(which + strlen(which), "%s0x%x:%u:%s", got > 1 ? "," : "", (unsigned)WSAGETSELECTEVENT(m.lParam),
                (unsigned)WSAGETSELECTERROR(m.lParam), m.wParam == s ? "s" : "o");
    }
    printf("ev-%s got=%d msgs=%s\n", label, got, which);
}

static void ev_poll(const char *label, WSAPOLLFD *fds, ULONG n, INT timeout)
{
    ULONGLONG start = GetTickCount64();
    int r = WSAPoll(fds, n, timeout), i;
    DWORD took = (DWORD)(GetTickCount64() - start);
    char rev[128] = "";
    for (i = 0; i < (int)n; i++)
        sprintf(rev + strlen(rev), "%s0x%x", i ? "," : "", (unsigned)(unsigned short)fds[i].revents);
    printf("ev-%s ret=%d gle=%d revents=%s waited=%d\n", label, r, r < 0 ? WSAGetLastError() : 0, rev, took >= 1500 ? 2 : took >= 150);
}

static void ev_poll1(const char *label, SOCKET s, SHORT events, INT timeout)
{
    WSAPOLLFD f;
    f.fd = s;
    f.events = events;
    f.revents = 0x7777;
    ev_poll(label, &f, 1, timeout);
}

static void ev_reset(SOCKET c)
{
    struct linger l = {1, 0};
    setsockopt(c, SOL_SOCKET, SO_LINGER, (char *)&l, sizeof l);
    closesocket(c);
}

static SOCKET ev_listener(struct sockaddr_in *sa)
{
    SOCKET l = socket(AF_INET, SOCK_STREAM, 0);
    int len = sizeof *sa;
    ZeroMemory(sa, sizeof *sa);
    sa->sin_family = AF_INET;
    sa->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(l, (struct sockaddr *)sa, sizeof *sa);
    listen(l, 8);
    getsockname(l, (struct sockaddr *)sa, &len);
    return l;
}

static SOCKET ev_connected(struct sockaddr_in *sa)
{
    SOCKET c = socket(AF_INET, SOCK_STREAM, 0);
    connect(c, (struct sockaddr *)sa, sizeof *sa);
    return c;
}

/* A loopback port nothing listens on. */
static void ev_refused_port(struct sockaddr_in *sa)
{
    SOCKET x = socket(AF_INET, SOCK_STREAM, 0);
    int len = sizeof *sa;
    ZeroMemory(sa, sizeof *sa);
    sa->sin_family = AF_INET;
    sa->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(x, (struct sockaddr *)sa, sizeof *sa);
    getsockname(x, (struct sockaddr *)sa, &len);
    closesocket(x);
}

static SOCKET ev_udp(struct sockaddr_in *sa)
{
    SOCKET u = socket(AF_INET, SOCK_DGRAM, 0);
    int len = sizeof *sa;
    ZeroMemory(sa, sizeof *sa);
    sa->sin_family = AF_INET;
    sa->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(u, (struct sockaddr *)sa, sizeof *sa);
    getsockname(u, (struct sockaddr *)sa, &len);
    return u;
}

static void ev_fionbio(const char *label, SOCKET s)
{
    u_long zero = 0;
    int r = ioctlsocket(s, FIONBIO, &zero);
    printf("ev-%s ret=%d gle=%d\n", label, r, r ? WSAGetLastError() : 0);
}

static void ev_select_part(void)
{
    SOCKET a, c, d, l, s, s2, x, u, v;
    WSAEVENT e2 = WSACreateEvent();
    struct sockaddr_in sa, la, ra, ua;
    char buf[64], *big;
    int r, len = sizeof sa, sndbuf = 4096, blocked = 0, i;
    long sent = 0, got = 0;
    DWORD w;
    ULONGLONG start;
    HANDLE t;

    getsockname(g_listener, (struct sockaddr *)&sa, &len);

    /* A connected socket: FD_READ as data comes, re-enabled by recv. */
    pair(&a, &c, 0);
    r = WSAEventSelect(a, g_ev, FD_READ | FD_WRITE | FD_CLOSE);
    printf("ev-sel ret=%d gle=%d signalled=%lu\n", r, r ? WSAGetLastError() : 0, ev_w(g_ev));
    ev_enum("sel-enum", a, g_ev);
    ev_enum("sel-enum-again", a, g_ev);
    d_data(c, "ab");
    printf("ev-data signalled=%lu\n", ev_w(g_ev));
    ev_enum("data-enum", a, g_ev);
    d_data(c, "cd");
    ev_enum("more-data-enum", a, g_ev);
    r = recv(a, buf, 2, 0);
    printf("ev-recv-part ret=%d signalled=%lu\n", r, ev_w(g_ev));
    ev_enum("recv-part-enum", a, g_ev);
    r = recv(a, buf, sizeof buf, 0);
    printf("ev-recv-rest ret=%d signalled=%lu\n", r, ev_w(g_ev));
    ev_enum("recv-rest-enum", a, g_ev);
    r = recv(a, buf, sizeof buf, 0);
    printf("ev-recv-empty ret=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
    ev_fionbio("fionbio", a);
    /* WSAEnumNetworkEvents without an event, and with another. */
    d_data(c, "gh");
    ev_enum("enum-null", a, NULL);
    printf("ev-enum-null-left signalled=%lu\n", ev_w(g_ev));
    ResetEvent(g_ev);
    recv(a, buf, sizeof buf, 0);
    d_data(c, "ij");
    SetEvent(e2);
    ev_enum("enum-other", a, e2);
    printf("ev-enum-other-e2 signalled=%lu\n", ev_w(e2));
    ResetEvent(g_ev);
    recv(a, buf, sizeof buf, 0);
    /* A wait for data another thread sends. */
    start = GetTickCount64();
    t = later(c, "zz");
    w = WSAWaitForMultipleEvents(1, &g_ev, FALSE, 3000, FALSE);
    printf("ev-wait-later w=%lu waited=%d\n", w, GetTickCount64() - start >= 150);
    joined(t);
    ev_enum("wait-later-enum", a, g_ev);
    recv(a, buf, sizeof buf, 0);
    /* Off: with the event kept, then with none. */
    r = WSAEventSelect(a, g_ev, 0);
    printf("ev-off-event ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    ev_fionbio("off-event-fionbio", a);
    WSAEventSelect(a, g_ev, FD_READ);
    r = WSAEventSelect(a, NULL, 0);
    printf("ev-off ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    ev_fionbio("off-fionbio", a);
    /* The peer sends and closes. */
    ResetEvent(g_ev);
    WSAEventSelect(a, g_ev, FD_READ | FD_CLOSE);
    ev_enum("close-pre", a, g_ev);
    send(c, "kl", 2, 0);
    closesocket(c);
    Sleep(100);
    ev_enum("close-data-enum", a, g_ev);
    r = recv(a, buf, sizeof buf, 0);
    printf("ev-close-recv ret=%d\n", r);
    ev_enum("close-after-recv", a, g_ev);
    r = recv(a, buf, sizeof buf, 0);
    printf("ev-close-recv-eof ret=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
    ev_enum("close-after-eof", a, g_ev);
    r = WSAEventSelect(a, g_ev, FD_READ | FD_CLOSE);
    ev_enum("close-reselect", a, g_ev);
    closesocket(a);

    /* The peer resets. */
    pair(&a, &c, 0);
    ResetEvent(g_ev);
    WSAEventSelect(a, g_ev, FD_READ | FD_CLOSE);
    ev_reset(c);
    Sleep(100);
    ev_enum("reset-enum", a, g_ev);
    r = recv(a, buf, sizeof buf, 0);
    printf("ev-reset-recv ret=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
    ev_enum("reset-after", a, g_ev);
    closesocket(a);

    /* Data there before WSAEventSelect; selected again. */
    pair(&a, &c, 0);
    d_data(c, "mn");
    ResetEvent(g_ev);
    r = WSAEventSelect(a, g_ev, FD_READ);
    printf("ev-before ret=%d signalled=%lu\n", r, ev_w(g_ev));
    ev_enum("before-enum", a, g_ev);
    WSAEventSelect(a, g_ev, FD_READ);
    ev_enum("before-reselect", a, g_ev);
    closesocket(c);
    Sleep(100);
    WSAEventSelect(a, g_ev, FD_READ | FD_CLOSE);
    ev_enum("before-close-select", a, g_ev);
    closesocket(a);

    /* A listener: FD_ACCEPT, re-enabled by accept; the accepted socket
     * selected as the listener is. */
    l = ev_listener(&la);
    r = WSAEventSelect(l, g_ev, FD_ACCEPT | FD_READ | FD_WRITE | FD_CLOSE);
    ev_enum("accept-pre", l, g_ev);
    c = ev_connected(&la);
    Sleep(100);
    ev_enum("accept-enum", l, g_ev);
    x = ev_connected(&la);
    Sleep(100);
    ev_enum("accept-second", l, g_ev);
    s = accept(l, NULL, NULL);
    printf("ev-accepted valid=%d signalled=%lu\n", s != INVALID_SOCKET, ev_w(g_ev));
    ev_enum("accept-again", l, g_ev);
    ev_enum("accepted-enum", s, g_ev);
    ev_fionbio("accepted-fionbio", s);
    ResetEvent(g_ev);
    d_data(c, "op");
    printf("ev-accepted-data signalled=%lu\n", ev_w(g_ev));
    ev_enum("accepted-data-enum", s, NULL);
    s2 = accept(l, NULL, NULL);
    closesocket(s2);
    closesocket(x);
    closesocket(s);
    closesocket(c);
    closesocket(l);

    /* connect: FD_CONNECT and FD_WRITE; FD_WRITE again once a send that
     * would block has room. */
    s = socket(AF_INET, SOCK_STREAM, 0);
    ResetEvent(g_ev);
    WSAEventSelect(s, g_ev, FD_CONNECT | FD_WRITE | FD_READ | FD_CLOSE);
    ev_enum("connect-pre", s, g_ev);
    r = connect(s, (struct sockaddr *)&sa, sizeof sa);
    printf("ev-connect ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    w = WaitForSingleObject(g_ev, 2000);
    printf("ev-connect-wait w=%lu\n", w);
    a = accept(g_listener, NULL, NULL);
    ev_enum("connect-enum", s, g_ev);
    setsockopt(s, SOL_SOCKET, SO_SNDBUF, (char *)&sndbuf, sizeof sndbuf);
    setsockopt(a, SOL_SOCKET, SO_RCVBUF, (char *)&sndbuf, sizeof sndbuf);
    big = (char *)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, 65536);
    for (i = 0; i < 4096; i++) {
        r = send(s, big, 65536, 0);
        if (r < 0) {
            blocked = WSAGetLastError();
            break;
        }
        sent += r;
    }
    printf("ev-full gle=%d\n", blocked);
    ev_enum("full-enum", s, g_ev);
    while (got < sent && (r = recv(a, big, 65536, 0)) > 0)
        got += r;
    Sleep(100);
    printf("ev-drained all=%d\n", got == sent);
    ev_enum("drained-enum", s, g_ev);
    HeapFree(GetProcessHeap(), 0, big);
    closesocket(s);
    closesocket(a);

    ev_refused_port(&ra);
    s = socket(AF_INET, SOCK_STREAM, 0);
    ResetEvent(g_ev);
    WSAEventSelect(s, g_ev, FD_CONNECT | FD_WRITE | FD_READ | FD_CLOSE);
    r = connect(s, (struct sockaddr *)&ra, sizeof ra);
    w = WaitForSingleObject(g_ev, 5000);
    printf("ev-refused ret=%d gle=%d w=%lu\n", r, r ? WSAGetLastError() : 0, w);
    ev_enum("refused-enum", s, g_ev);
    closesocket(s);

    /* UDP. */
    u = ev_udp(&ua);
    v = socket(AF_INET, SOCK_DGRAM, 0);
    ResetEvent(g_ev);
    WSAEventSelect(u, g_ev, FD_READ | FD_WRITE);
    ev_enum("udp-pre", u, g_ev);
    sendto(v, "qr", 2, 0, (struct sockaddr *)&ua, sizeof ua);
    Sleep(100);
    ev_enum("udp-enum", u, g_ev);
    sendto(v, "st", 2, 0, (struct sockaddr *)&ua, sizeof ua);
    Sleep(100);
    ev_enum("udp-more", u, g_ev);
    r = recvfrom(u, buf, sizeof buf, 0, NULL, NULL);
    ev_enum("udp-recv-part", u, g_ev);
    closesocket(u);
    closesocket(v);

    /* Through a copy (#1553). */
    pair(&a, &c, 0);
    d = d_copy(a);
    ResetEvent(g_ev);
    r = WSAEventSelect(d, g_ev, FD_READ);
    d_data(c, "uv");
    printf("ev-copy ret=%d signalled=%lu\n", r, ev_w(g_ev));
    ev_enum("copy-enum-original", a, g_ev);
    recv(a, buf, 1, 0);
    ev_enum("copy-enum-copy", d, g_ev);
    ev_fionbio("copy-fionbio-original", a);
    closesocket(d);
    closesocket(a);
    closesocket(c);
}

static void ev_async_part(void)
{
    SOCKET a, c, l, s;
    WSAEVENT e = g_ev;
    struct sockaddr_in la;
    char buf[64];
    int r;

    g_evw = CreateWindowExA(0, "STATIC", "", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
    pair(&a, &c, 0);
    r = WSAAsyncSelect(a, g_evw, EV_MSG, FD_READ | FD_WRITE | FD_CLOSE);
    printf("ev-async ret=%d\n", r);
    ev_msgs("async-start", a);
    d_data(c, "uv");
    ev_msgs("async-data", a);
    d_data(c, "wx");
    ev_msgs("async-more", a);
    recv(a, buf, 1, 0);
    ev_msgs("async-recv-part", a);
    recv(a, buf, sizeof buf, 0);
    ev_msgs("async-recv-rest", a);
    ev_fionbio("async-fionbio", a);
    /* WSAEventSelect replaces it, and back. */
    ResetEvent(e);
    r = WSAEventSelect(a, e, FD_READ);
    printf("ev-async-then-event ret=%d\n", r);
    d_data(c, "yz");
    ev_msgs("async-then-event-msgs", a);
    printf("ev-async-then-event-signalled signalled=%lu\n", ev_w(e));
    recv(a, buf, sizeof buf, 0);
    ResetEvent(e);
    r = WSAAsyncSelect(a, g_evw, EV_MSG, FD_READ | FD_CLOSE);
    printf("ev-event-then-async ret=%d\n", r);
    d_data(c, "01");
    ev_msgs("event-then-async-msgs", a);
    printf("ev-event-then-async-signalled signalled=%lu\n", ev_w(e));
    ev_enum("event-then-async-enum", a, NULL);
    recv(a, buf, sizeof buf, 0);
    ev_msgs("async-recv-after", a);
    closesocket(c);
    Sleep(100);
    ev_msgs("async-close", a);
    WSAAsyncSelect(a, g_evw, 0, 0);
    closesocket(a);

    /* A reset. */
    pair(&a, &c, 0);
    WSAAsyncSelect(a, g_evw, EV_MSG, FD_READ | FD_CLOSE);
    ev_reset(c);
    Sleep(100);
    ev_msgs("async-reset", a);
    WSAAsyncSelect(a, g_evw, 0, 0);
    closesocket(a);

    /* A listener's FD_ACCEPT; the accepted socket's messages. */
    l = ev_listener(&la);
    WSAAsyncSelect(l, g_evw, EV_MSG, FD_ACCEPT | FD_READ | FD_CLOSE);
    c = ev_connected(&la);
    Sleep(100);
    ev_msgs("async-accept", l);
    s = accept(l, NULL, NULL);
    ev_msgs("async-accepted", s);
    d_data(c, "23");
    ev_msgs("async-accepted-data", s);
    WSAAsyncSelect(s, g_evw, 0, 0);
    WSAAsyncSelect(l, g_evw, 0, 0);
    closesocket(s);
    closesocket(c);
    closesocket(l);
    DestroyWindow(g_evw);
}

static void ev_poll_part(void)
{
    SOCKET a, c, d, l, s, x, u, v;
    struct sockaddr_in sa, la, ra, ua;
    WSAPOLLFD fds[3];
    char buf[64];
    u_long one = 1;
    int len = sizeof sa, i, e = 0;
    HANDLE t;

    getsockname(g_listener, (struct sockaddr *)&sa, &len);
    printf("ev-pollfd size=%u\n", (unsigned)sizeof(WSAPOLLFD));
    pair(&a, &c, 0);
    ev_poll1("poll-idle", a, POLLRDNORM | POLLWRNORM, 0);
    ev_poll1("poll-idle-rd", a, POLLRDNORM, 0);
    ev_poll1("poll-idle-rd-wait", a, POLLRDNORM, 200);
    d_data(c, "pq");
    ev_poll1("poll-data", a, POLLRDNORM | POLLWRNORM, 0);
    ev_poll1("poll-in", a, POLLIN, 0);
    ev_poll1("poll-out", a, POLLOUT, 0);
    ev_poll1("poll-rdband", a, POLLRDBAND, 0);
    ev_poll1("poll-pri", a, POLLPRI, 0);
    ev_poll1("poll-wrband", a, POLLWRBAND, 0);
    ev_poll1("poll-none", a, 0, 0);
    ev_poll1("poll-err-asked", a, POLLRDNORM | POLLERR | POLLHUP, 0);
    recv(a, buf, sizeof buf, 0);
    t = later(c, "rs");
    ev_poll1("poll-later", a, POLLRDNORM, -1);
    joined(t);
    recv(a, buf, sizeof buf, 0);
    x = socket(AF_INET, SOCK_STREAM, 0);
    closesocket(x);
    for (i = 0; i < 3; i++)
        fds[i].revents = 0x7777;
    fds[0].fd = INVALID_SOCKET;
    fds[0].events = POLLRDNORM;
    fds[1].fd = a;
    fds[1].events = POLLWRNORM;
    fds[2].fd = x;
    fds[2].events = POLLRDNORM;
    ev_poll("poll-mixed", fds, 3, 0);
    fds[0].revents = 0x7777;
    ev_poll("poll-only-negative", fds, 1, 0);
    ev_poll("poll-only-negative-wait", fds, 1, 200);
    fds[2].revents = 0x7777;
    ev_poll("poll-closed-value", fds + 2, 1, 0);
    ev_poll("poll-zero", fds, 0, 0);
    d = d_copy(a);
    d_data(c, "tu");
    ev_poll1("poll-copy", d, POLLRDNORM, 0);
    recv(a, buf, sizeof buf, 0);
    closesocket(d);
    closesocket(c);
    Sleep(100);
    ev_poll1("poll-closed", a, POLLRDNORM | POLLWRNORM, 0);
    ev_poll1("poll-closed-wr", a, POLLWRNORM, 0);
    closesocket(a);
    pair(&a, &c, 0);
    d_data(c, "vw");
    closesocket(c);
    Sleep(100);
    ev_poll1("poll-closed-data", a, POLLRDNORM | POLLWRNORM, 0);
    closesocket(a);
    pair(&a, &c, 0);
    ev_reset(c);
    Sleep(100);
    ev_poll1("poll-reset", a, POLLRDNORM | POLLWRNORM, 0);
    ev_poll1("poll-reset-none", a, 0, 0);
    closesocket(a);
    pair(&a, &c, 0);
    shutdown(a, SD_SEND);
    Sleep(50);
    ev_poll1("poll-shut-send", a, POLLRDNORM | POLLWRNORM, 0);
    closesocket(a);
    closesocket(c);

    s = socket(AF_INET, SOCK_STREAM, 0);
    ev_poll1("poll-fresh", s, POLLRDNORM | POLLWRNORM, 0);
    closesocket(s);
    l = ev_listener(&la);
    ev_poll1("poll-listen", l, POLLRDNORM | POLLWRNORM, 0);
    c = ev_connected(&la);
    Sleep(100);
    ev_poll1("poll-listen-pending", l, POLLRDNORM | POLLWRNORM, 0);
    ev_poll1("poll-listen-pending-in", l, POLLIN, 0);
    closesocket(c);
    closesocket(l);

    s = socket(AF_INET, SOCK_STREAM, 0);
    ioctlsocket(s, FIONBIO, &one);
    connect(s, (struct sockaddr *)&sa, sizeof sa);
    ev_poll1("poll-connect", s, POLLWRNORM, 1000);
    a = accept(g_listener, NULL, NULL);
    closesocket(a);
    closesocket(s);
    ev_refused_port(&ra);
    s = socket(AF_INET, SOCK_STREAM, 0);
    ioctlsocket(s, FIONBIO, &one);
    connect(s, (struct sockaddr *)&ra, sizeof ra);
    ev_poll1("poll-refused", s, POLLWRNORM, 5000);
    ev_poll1("poll-refused-rd", s, POLLRDNORM | POLLWRNORM, 0);
    len = sizeof e;
    getsockopt(s, SOL_SOCKET, SO_ERROR, (char *)&e, &len);
    printf("ev-poll-refused-soerror error=%d\n", e);
    closesocket(s);

    u = ev_udp(&ua);
    v = socket(AF_INET, SOCK_DGRAM, 0);
    ev_poll1("poll-udp", u, POLLRDNORM | POLLWRNORM, 0);
    sendto(v, "xy", 2, 0, (struct sockaddr *)&ua, sizeof ua);
    Sleep(100);
    ev_poll1("poll-udp-data", u, POLLRDNORM | POLLWRNORM, 0);
    ev_poll1("poll-udp-fresh", v, POLLRDNORM | POLLWRNORM, 0);
    x = socket(AF_INET, SOCK_DGRAM, 0);
    ev_poll1("poll-udp-unbound", x, POLLRDNORM | POLLWRNORM, 0);
    closesocket(x);
    closesocket(u);
    closesocket(v);
}

/* What the parts above left open: the event after closesocket of a
 * selected socket and after selecting a listener; WSAEventSelect with no
 * events and the socket's mode; a UDP datagram enumerated and left; an
 * asynchronous recv that leaves data, a moment after; closesocket's
 * messages; a closed value; no WSANETWORKEVENTS. */
static void ev_more_part(void)
{
    SOCKET a, c, l, u, v;
    struct sockaddr_in la, ua;
    char buf[64];
    int r;
    ULONGLONG start;
    HANDLE t;

    pair(&a, &c, 0);
    WSAEventSelect(a, g_ev, FD_READ);
    ResetEvent(g_ev);
    closesocket(a);
    printf("ev-closed-selected signalled=%lu\n", ev_w(g_ev));
    r = WSAEventSelect(a, g_ev, FD_READ);
    printf("ev-closed-value-select ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(c);
    ResetEvent(g_ev);
    l = ev_listener(&la);
    WSAEventSelect(l, g_ev, FD_ACCEPT);
    printf("ev-listener-select signalled=%lu\n", ev_w(g_ev));
    closesocket(l);

    pair(&a, &c, 0);
    WSAEventSelect(a, g_ev, 0);
    t = later(c, "nb");
    start = GetTickCount64();
    r = recv(a, buf, sizeof buf, 0);
    printf("ev-zero-select-recv ret=%d gle=%d waited=%d\n", r, r < 0 ? WSAGetLastError() : 0, GetTickCount64() - start >= 150);
    joined(t);
    closesocket(a);
    closesocket(c);

    u = ev_udp(&ua);
    v = socket(AF_INET, SOCK_DGRAM, 0);
    ResetEvent(g_ev);
    WSAEventSelect(u, g_ev, FD_READ);
    sendto(v, "ab", 2, 0, (struct sockaddr *)&ua, sizeof ua);
    Sleep(100);
    ev_enum("udp-left", u, g_ev);
    Sleep(100);
    ev_enum("udp-left-again", u, g_ev);
    closesocket(u);
    closesocket(v);

    g_evw = CreateWindowExA(0, "STATIC", "", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
    pair(&a, &c, 0);
    WSAAsyncSelect(a, g_evw, EV_MSG, FD_READ | FD_CLOSE);
    d_data(c, "abcd");
    ev_msgs("more-async-data", a);
    recv(a, buf, 1, 0);
    Sleep(100);
    ev_msgs("more-async-recv-part-later", a);
    closesocket(a);
    Sleep(100);
    ev_msgs("more-async-closed", a);
    closesocket(c);
    DestroyWindow(g_evw);

    pair(&a, &c, 0);
    WSAEventSelect(a, g_ev, FD_READ);
    __try {
        r = WSAEnumNetworkEvents(a, NULL, NULL);
        printf("ev-enum-no-struct ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("ev-enum-no-struct fault=1\n");
    }
    closesocket(a);
    closesocket(c);
}

static DWORD WINAPI ev_watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(90000);
    printf("ev-watchdog\n");
    ExitProcess(5);
    return 0;
}

/* The other rounds' watchdogs suspended, this round's own started. */
static void ev_watch(void)
{
    query_thread_t query = (query_thread_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryInformationThread");
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0), t;
    THREADENTRY32 e;
    PVOID start;
    e.dwSize = sizeof e;
    if (snap != INVALID_HANDLE_VALUE && Thread32First(snap, &e)) {
        do {
            if (e.th32OwnerProcessID != GetCurrentProcessId() || !(t = OpenThread(THREAD_ALL_ACCESS, FALSE, e.th32ThreadID)))
                continue;
            start = NULL;
            query(t, 9, &start, sizeof start, NULL);
            if (start == (PVOID)watchdog || start == (PVOID)dup_watchdog)
                SuspendThread(t);
            CloseHandle(t);
        } while (Thread32Next(snap, &e));
    }
    if (snap != INVALID_HANDLE_VALUE)
        CloseHandle(snap);
    CloseHandle(CreateThread(NULL, 0, ev_watchdog, NULL, 0, NULL));
}

static void ev1594(void)
{
    WSADATA wsa;
    struct sockaddr_in sa;
    ev_watch();
    WSAStartup(MAKEWORD(2, 2), &wsa);
    if (!g_listener) {
        g_listener = socket(AF_INET, SOCK_STREAM, 0);
        ZeroMemory(&sa, sizeof sa);
        sa.sin_family = AF_INET;
        sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        bind(g_listener, (struct sockaddr *)&sa, sizeof sa);
        listen(g_listener, 8);
    }
    g_ev = WSACreateEvent();
    ev_select_part();
    ev_async_part();
    ev_poll_part();
    ev_more_part();
    printf("ev-done\n");
}

/* Round sd1620 (#1620): what a send of a loopback TCP socket whose peer
 * does not read returns when it is more than the buffers hold. Run last
 * (`bind1246 sd1620`: this round alone), under a watchdog of its own (the
 * others' suspended). Each pair: a listener of its own, `s` the
 * connecting socket (made by socket(): overlapped), `a` the accepted
 * one. The bytes sent follow a pattern of their position, so the reader
 * counts those out of place (bad=) and what it got.
 *
 * Lines "sd-LABEL ..."; a run of sends "chunk= calls= full= short=
 * first_short= gle= total= capped=" (full: the count asked, short: fewer
 * but some; gle the error that ended the run, 0 if the cap did); a read
 * "got= bad=" (got as a count, `want` what was sent); an enumeration as
 * ev1594's ("events=0xE", FD_WRITE 0x2); waited= the milliseconds. */
static char *sd_big;
#define SD_BIG (32 * 1024 * 1024)

static unsigned char sd_byte(ULONGLONG pos)
{
    return (unsigned char)(pos * 131 + (pos >> 9) * 7 + (pos >> 17));
}

static void sd_fill(char *buf, ULONGLONG from, DWORD n)
{
    DWORD i;
    for (i = 0; i < n; i++)
        buf[i] = (char)sd_byte(from + i);
}

static void sd_pair(SOCKET *l, SOCKET *s, SOCKET *a)
{
    struct sockaddr_in sa;
    *l = ev_listener(&sa);
    *s = ev_connected(&sa);
    *a = accept(*l, NULL, NULL);
}

static void sd_close(SOCKET l, SOCKET s, SOCKET a)
{
    closesocket(s);
    closesocket(a);
    closesocket(l);
}

/* Reads from `a` (giving up after 2 s of nothing) until `want` bytes from
 * `*at`, checking the pattern. */
static int sd_read(SOCKET a, ULONGLONG *at, ULONGLONG want)
{
    static char buf[65536];
    DWORD t = 2000;
    int r, i, bad = 0;
    setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (char *)&t, sizeof t);
    while (*at < want) {
        r = recv(a, buf, (int)(want - *at < sizeof buf ? want - *at : sizeof buf), 0);
        if (r <= 0)
            break;
        for (i = 0; i < r; i++)
            if ((unsigned char)buf[i] != sd_byte(*at + i))
                bad++;
        *at += r;
    }
    return bad;
}

static void sd_read_line(const char *label, SOCKET a, ULONGLONG want)
{
    ULONGLONG at = 0;
    int bad = sd_read(a, &at, want);
    printf("sd-%s got=%s bad=%d\n", label, at == want ? "want" : "less", bad);
    if (at != want)
        printf("sd-%s-counts got=%llu want=%llu\n", label, at, want);
}

/* Non-blocking sends of `chunk` until one is not whole or `cap` calls;
 * the total sent (in order) through *total. */
static int sd_run(const char *label, SOCKET s, DWORD chunk, int cap, ULONGLONG *total, int stop_short)
{
    int calls = 0, full = 0, shorts = 0, first_short = -1, gle = 0, r;
    while (calls < cap) {
        sd_fill(sd_big, *total, chunk);
        r = send(s, sd_big, (int)chunk, 0);
        calls++;
        if (r < 0) {
            gle = WSAGetLastError();
            break;
        }
        *total += r;
        if ((DWORD)r == chunk) {
            full++;
            continue;
        }
        shorts++;
        if (first_short < 0)
            first_short = r;
        if (stop_short)
            break;
    }
    printf("sd-%s chunk=%lu calls=%d full=%d short=%d first_short=%d gle=%d total=%llu capped=%d\n", label, chunk, calls, full, shorts,
           first_short, gle, *total, calls == cap && !gle);
    return gle;
}

static void sd_bufs(const char *label, SOCKET s, SOCKET a)
{
    int snd = -1, rcv = -1, len = sizeof snd;
    getsockopt(s, SOL_SOCKET, SO_SNDBUF, (char *)&snd, &len);
    len = sizeof rcv;
    getsockopt(a, SOL_SOCKET, SO_RCVBUF, (char *)&rcv, &len);
    printf("sd-%s sndbuf=%d rcvbuf=%d\n", label, snd, rcv);
}

/* Non-blocking sends of each chunk size, the peer not reading, then the
 * peer reading everything. `bufs` >= 0: SO_SNDBUF and SO_RCVBUF set. */
static void sd_nonblocking(const char *label, DWORD chunk, int cap, int bufs)
{
    SOCKET l, s, a;
    ULONGLONG total = 0;
    u_long one = 1;
    char name[64];
    int r;
    sd_pair(&l, &s, &a);
    if (bufs >= 0) {
        setsockopt(s, SOL_SOCKET, SO_SNDBUF, (char *)&bufs, sizeof bufs);
        setsockopt(a, SOL_SOCKET, SO_RCVBUF, (char *)&bufs, sizeof bufs);
    }
    sprintf(name, "%s-bufs", label);
    sd_bufs(name, s, a);
    ioctlsocket(s, FIONBIO, &one);
    sd_run(label, s, chunk, cap, &total, 0);
    /* Once more, a second later (room that came meanwhile?). */
    Sleep(1000);
    sprintf(name, "%s-later", label);
    sd_run(name, s, chunk, 1, &total, 0);
    sprintf(name, "%s-one", label);
    sd_fill(sd_big, total, 1);
    r = send(s, sd_big, 1, 0);
    printf("sd-%s ret=%d gle=%d\n", name, r, r < 0 ? WSAGetLastError() : 0);
    if (r > 0)
        total += r;
    sprintf(name, "%s-read", label);
    sd_read_line(name, a, total);
    sd_close(l, s, a);
}

/* After the sends filled the buffers: the peer reads `part` bytes, then a
 * send of `chunk` (room for some of it). */
static void sd_part(const char *label, DWORD part, DWORD chunk, int bufs)
{
    SOCKET l, s, a;
    ULONGLONG total = 0, at = 0;
    u_long one = 1;
    char name[64];
    int bad;
    sd_pair(&l, &s, &a);
    if (bufs >= 0) {
        setsockopt(s, SOL_SOCKET, SO_SNDBUF, (char *)&bufs, sizeof bufs);
        setsockopt(a, SOL_SOCKET, SO_RCVBUF, (char *)&bufs, sizeof bufs);
    }
    ioctlsocket(s, FIONBIO, &one);
    sprintf(name, "%s-fill", label);
    sd_run(name, s, 65536, 1024, &total, 0);
    bad = sd_read(a, &at, part);
    Sleep(200);
    sprintf(name, "%s-send", label);
    sd_run(name, s, chunk, 1, &total, 0);
    sprintf(name, "%s-again", label);
    sd_run(name, s, chunk, 1, &total, 0);
    bad += sd_read(a, &at, total);
    printf("sd-%s-read got=%s bad=%d\n", label, at == total ? "want" : "less", bad);
    sd_close(l, s, a);
}

/* FD_WRITE: `mode` 0 one send of SD_BIG (no WSAEWOULDBLOCK after it);
 * 1 sends of 1 MB until one is not whole, short or refused, and no send
 * after; 2 as 1, then sends until WSAEWOULDBLOCK. Enumerated after, then
 * after the peer read everything. */
static void sd_fdwrite(const char *label, int mode, int bufs)
{
    SOCKET l, s, a;
    ULONGLONG total = 0;
    WSAEVENT e = WSACreateEvent();
    char name[64];
    int r;
    sd_pair(&l, &s, &a);
    if (bufs >= 0) {
        setsockopt(s, SOL_SOCKET, SO_SNDBUF, (char *)&bufs, sizeof bufs);
        setsockopt(a, SOL_SOCKET, SO_RCVBUF, (char *)&bufs, sizeof bufs);
    }
    WSAEventSelect(s, e, FD_WRITE);
    sprintf(name, "%s-start", label);
    g_ev = e;
    ev_enum(name, s, e);
    sprintf(name, "%s-send", label);
    if (mode == 0)
        sd_run(name, s, SD_BIG, 1, &total, 0);
    else
        sd_run(name, s, 1024 * 1024, 512, &total, 1);
    if (mode == 2) {
        sprintf(name, "%s-more", label);
        sd_run(name, s, 1024 * 1024, 512, &total, 0);
    }
    sprintf(name, "%s-full-enum", label);
    ev_enum(name, s, e);
    sprintf(name, "%s-read", label);
    sd_read_line(name, a, total);
    Sleep(200);
    sprintf(name, "%s-drained-enum", label);
    ev_enum(name, s, e);
    sprintf(name, "%s-after", label);
    sd_fill(sd_big, total, 1000);
    r = send(s, sd_big, 1000, 0);
    printf("sd-%s ret=%d gle=%d\n", name, r, r < 0 ? WSAGetLastError() : 0);
    sd_close(l, s, a);
    WSACloseEvent(e);
}

struct sd_reader {
    SOCKET a;
    DWORD delay;
    ULONGLONG want, got;
    int bad, slow;
};

static DWORD WINAPI sd_reader_main(LPVOID p)
{
    struct sd_reader *r = (struct sd_reader *)p;
    static char buf[65536];
    DWORD t = 4000;
    int n, i;
    Sleep(r->delay);
    setsockopt(r->a, SOL_SOCKET, SO_RCVTIMEO, (char *)&t, sizeof t);
    while (r->got < r->want) {
        n = recv(r->a, buf, r->slow ? 4096 : (int)sizeof buf, 0);
        if (n <= 0)
            break;
        for (i = 0; i < n; i++)
            if ((unsigned char)buf[i] != sd_byte(r->got + i))
                r->bad++;
        r->got += n;
        if (r->slow && (r->got & 0xfffff) < 4096)
            Sleep(1);
    }
    return 0;
}

static HANDLE sd_reader_start(struct sd_reader *r, SOCKET a, DWORD delay, ULONGLONG want, int slow)
{
    r->a = a;
    r->delay = delay;
    r->want = want;
    r->got = 0;
    r->bad = 0;
    r->slow = slow;
    return CreateThread(NULL, 0, sd_reader_main, r, 0, NULL);
}

static void sd_reader_line(const char *label, HANDLE t, struct sd_reader *r)
{
    WaitForSingleObject(t, 30000);
    CloseHandle(t);
    printf("sd-%s got=%s bad=%d\n", label, r->got == r->want ? "want" : "less", r->bad);
    if (r->got != r->want)
        printf("sd-%s-counts got=%llu want=%llu\n", label, r->got, r->want);
}

/* A blocking send of SD_BIG, a reader thread reading slowly from the
 * start (`delay` ms later). */
static void sd_blocking(void)
{
    SOCKET l, s, a;
    struct sd_reader rd;
    HANDLE t;
    ULONGLONG start;
    DWORD to = 300;
    int r, gle;
    char one = (char)sd_byte(0);
    sd_pair(&l, &s, &a);
    sd_fill(sd_big, 0, SD_BIG);
    t = sd_reader_start(&rd, a, 300, SD_BIG, 1);
    start = GetTickCount64();
    r = send(s, sd_big, SD_BIG, 0);
    gle = r < 0 ? WSAGetLastError() : 0;
    printf("sd-blocking ret=%s gle=%d waited=%d\n", r == SD_BIG ? "all" : "less", gle, GetTickCount64() - start >= 250);
    if (r != SD_BIG)
        printf("sd-blocking-ret ret=%d\n", r);
    sd_reader_line("blocking-read", t, &rd);
    sd_close(l, s, a);

    /* SO_SNDTIMEO 300 ms, the peer not reading. */
    sd_pair(&l, &s, &a);
    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, (char *)&to, sizeof to);
    start = GetTickCount64();
    r = send(s, sd_big, SD_BIG, 0);
    gle = r < 0 ? WSAGetLastError() : 0;
    printf("sd-sndtimeo ret=%s gle=%d waited=%llu\n", r == SD_BIG ? "all" : r < 0 ? "-1" : "less", gle, (GetTickCount64() - start) / 100 * 100);
    if (r >= 0 && r != SD_BIG)
        printf("sd-sndtimeo-ret ret=%d\n", r);
    r = send(s, &one, 1, 0);
    printf("sd-sndtimeo-next ret=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
    {
        ULONGLONG at = 0;
        int bad = sd_read(a, &at, (ULONGLONG)SD_BIG + 1);
        printf("sd-sndtimeo-read got=%llu bad=%d\n", at, bad);
    }
    sd_close(l, s, a);
}

static DWORD sd_routine_err, sd_routine_bytes;
static int sd_routine_calls;
static void CALLBACK sd_routine(DWORD err, DWORD bytes, LPWSAOVERLAPPED ov, DWORD flags)
{
    (void)ov;
    (void)flags;
    sd_routine_err = err;
    sd_routine_bytes = bytes;
    sd_routine_calls++;
}

/* Overlapped WSASend of SD_BIG and then of 1 MB with the peer not
 * reading (`nonblocking`: after FIONBIO 1), then the peer reading all;
 * `routine`: one WSASend of SD_BIG with a completion routine. */
static void sd_overlapped(const char *label, int nonblocking, int routine)
{
    SOCKET l, s, a;
    OVERLAPPED ov1, ov2;
    WSABUF b1, b2;
    DWORD n1 = 0xdead, n2 = 0xdead, n, fl;
    struct sd_reader rd;
    HANDLE t;
    u_long one = 1;
    char name[64];
    char *second = (char *)HeapAlloc(GetProcessHeap(), 0, 1024 * 1024);
    int r1, g1, r2 = 0, g2 = 0, ok;
    ULONGLONG start;
    sd_pair(&l, &s, &a);
    if (nonblocking)
        ioctlsocket(s, FIONBIO, &one);
    sd_fill(sd_big, 0, SD_BIG);
    sd_fill(second, SD_BIG, 1024 * 1024);
    ZeroMemory(&ov1, sizeof ov1);
    ZeroMemory(&ov2, sizeof ov2);
    ov1.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    ov2.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    b1.buf = sd_big;
    b1.len = SD_BIG;
    b2.buf = second;
    b2.len = 1024 * 1024;
    sd_routine_calls = 0;
    r1 = WSASend(s, &b1, 1, &n1, 0, &ov1, routine ? sd_routine : NULL);
    g1 = r1 ? WSAGetLastError() : 0;
    if (!routine) {
        r2 = WSASend(s, &b2, 1, &n2, 0, &ov2, NULL);
        g2 = r2 ? WSAGetLastError() : 0;
    }
    printf("sd-%s ret=%d gle=%d n=%s ret2=%d gle2=%d n2=%s\n", label, r1, g1, n1 == 0xdead ? "left" : n1 == SD_BIG ? "all" : "other", r2, g2,
           n2 == 0xdead ? "left" : n2 == 1024 * 1024 ? "all" : "other");
    Sleep(300);
    printf("sd-%s-later internal=0x%lx high=%s event=%lu internal2=0x%lx event2=%lu routine=%d\n", label, (unsigned long)ov1.Internal,
           ov1.InternalHigh == SD_BIG ? "all" : ov1.InternalHigh == 0 ? "0" : "other", WaitForSingleObject(ov1.hEvent, 0),
           (unsigned long)ov2.Internal, WaitForSingleObject(ov2.hEvent, 0), sd_routine_calls);
    if (ov1.InternalHigh != SD_BIG && ov1.InternalHigh != 0)
        printf("sd-%s-later-high high=%lu\n", label, (unsigned long)ov1.InternalHigh);
    t = sd_reader_start(&rd, a, 0, (ULONGLONG)SD_BIG + (routine ? 0 : 1024 * 1024), 0);
    start = GetTickCount64();
    if (routine) {
        while (!sd_routine_calls && GetTickCount64() - start < 20000)
            SleepEx(100, TRUE);
        printf("sd-%s-routine calls=%d err=%lu bytes=%s\n", label, sd_routine_calls, sd_routine_err, sd_routine_bytes == SD_BIG ? "all" : "other");
    } else {
        WaitForSingleObject(ov1.hEvent, 20000);
        WaitForSingleObject(ov2.hEvent, 20000);
        n = 0;
        ok = WSAGetOverlappedResult(s, &ov1, &n, FALSE, &fl);
        printf("sd-%s-result ok=%d n=%s", label, ok, n == SD_BIG ? "all" : "other");
        n = 0;
        ok = WSAGetOverlappedResult(s, &ov2, &n, FALSE, &fl);
        printf(" ok2=%d n2=%s\n", ok, n == 1024 * 1024 ? "all" : "other");
    }
    sprintf(name, "%s-read", label);
    sd_reader_line(name, t, &rd);
    CloseHandle(ov1.hEvent);
    CloseHandle(ov2.hEvent);
    HeapFree(GetProcessHeap(), 0, second);
    sd_close(l, s, a);
}

/* A non-blocking socket's WSASend of 16 buffers of 1 MB, twice, then a
 * WriteFile of SD_BIG without an OVERLAPPED, a reader starting 300 ms
 * later. */
static void sd_gather(void)
{
    SOCKET l, s, a;
    WSABUF b[16];
    DWORD n = 0xdead, w = 0xdead;
    ULONGLONG total = 0, start;
    u_long one = 1;
    struct sd_reader rd;
    HANDLE t;
    int r, i;
    BOOL ok;
    sd_pair(&l, &s, &a);
    ioctlsocket(s, FIONBIO, &one);
    sd_fill(sd_big, 0, 16 * 1024 * 1024);
    for (i = 0; i < 16; i++) {
        b[i].buf = sd_big + i * 1024 * 1024;
        b[i].len = 1024 * 1024;
    }
    r = WSASend(s, b, 16, &n, 0, NULL, NULL);
    printf("sd-gather ret=%d gle=%d n=%s\n", r, r ? WSAGetLastError() : 0, n == 0xdead ? "left" : n == 16 * 1024 * 1024 ? "all" : "other");
    if (r == 0)
        total = n;
    if (r == 0 && n != 16 * 1024 * 1024)
        printf("sd-gather-n n=%lu\n", n);
    sd_fill(sd_big, total, 16 * 1024 * 1024);
    n = 0xdead;
    r = WSASend(s, b, 16, &n, 0, NULL, NULL);
    printf("sd-gather-again ret=%d gle=%d n=%s\n", r, r ? WSAGetLastError() : 0, n == 0xdead ? "left" : n == 16 * 1024 * 1024 ? "all" : "other");
    if (r == 0)
        total += n;
    sd_read_line("gather-read", a, total);
    sd_close(l, s, a);

    /* WriteFile, the socket non-blocking, the reader 300 ms later. */
    sd_pair(&l, &s, &a);
    ioctlsocket(s, FIONBIO, &one);
    sd_fill(sd_big, 0, SD_BIG);
    t = sd_reader_start(&rd, a, 300, SD_BIG, 0);
    start = GetTickCount64();
    ok = WriteFile((HANDLE)s, sd_big, SD_BIG, &w, NULL);
    printf("sd-writefile ok=%d gle=%lu n=%s waited=%d\n", ok, ok ? 0 : GetLastError(), w == SD_BIG ? "all" : w == 0xdead ? "left" : "other",
           GetTickCount64() - start >= 250);
    if (w != SD_BIG && w != 0xdead)
        printf("sd-writefile-n n=%lu\n", w);
    if (!ok || w != SD_BIG) {
        /* (The reader then wants only what went.) */
        rd.want = ok ? w : 0;
    }
    sd_reader_line("writefile-read", t, &rd);
    sd_close(l, s, a);
}

static DWORD WINAPI sd_watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(240000);
    printf("sd-watchdog\n");
    ExitProcess(6);
    return 0;
}

static void sd1620(void)
{
    WSADATA wsa;
    query_thread_t query = (query_thread_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryInformationThread");
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0), t;
    THREADENTRY32 e;
    PVOID start;
    e.dwSize = sizeof e;
    if (snap != INVALID_HANDLE_VALUE && Thread32First(snap, &e)) {
        do {
            if (e.th32OwnerProcessID != GetCurrentProcessId() || !(t = OpenThread(THREAD_ALL_ACCESS, FALSE, e.th32ThreadID)))
                continue;
            start = NULL;
            query(t, 9, &start, sizeof start, NULL);
            if (start == (PVOID)watchdog || start == (PVOID)dup_watchdog || start == (PVOID)ev_watchdog)
                SuspendThread(t);
            CloseHandle(t);
        } while (Thread32Next(snap, &e));
    }
    if (snap != INVALID_HANDLE_VALUE)
        CloseHandle(snap);
    CloseHandle(CreateThread(NULL, 0, sd_watchdog, NULL, 0, NULL));
    WSAStartup(MAKEWORD(2, 2), &wsa);
    sd_big = (char *)VirtualAlloc(NULL, SD_BIG, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    sd_nonblocking("nb-32m", SD_BIG, 8, -1);
    sd_nonblocking("nb-1m", 1024 * 1024, 64, -1);
    sd_nonblocking("nb-64k", 65536, 1024, -1);
    sd_nonblocking("nb-1000", 1000, 65536, -1);
    sd_nonblocking("small-64k", 65536, 4096, 8192);
    sd_nonblocking("small-1000", 1000, 100000, 8192);
    sd_part("part", 4096, 1024 * 1024, -1);
    sd_part("small-part", 4096, 1024 * 1024, 8192);
    sd_fdwrite("fdw-big", 0, -1);
    sd_fdwrite("fdw-short", 1, -1);
    sd_fdwrite("fdw-blocked", 2, -1);
    sd_fdwrite("fdw-small-short", 1, 8192);
    sd_blocking();
    sd_overlapped("ov", 0, 0);
    sd_overlapped("ov-nb", 1, 0);
    sd_overlapped("ov-routine", 0, 1);
    sd_gather();
    printf("sd-done\n");
    /* Last: with SO_SNDBUF 0 a non-blocking send did not come back (run
     * 51313416788: the watchdog ended it). */
    sd_nonblocking("zero-1m", 1024 * 1024, 4, 0);
    printf("sd-zero-done\n");
}

/* Round tf1646 (#1646, #1576): a synchronous TransmitFile of a 32 MB file
 * (tf1646.bin, sd_byte's pattern) to a loopback peer that does not read
 * yet. `bind1246 tf1646` runs this round alone. Each case: a pair of
 * sd_pair's, the calls made by a thread of their own (`calls` of them, one
 * after another, each from the file's start, until one fails), the main
 * thread reading or not, closing or cancelling meanwhile.
 *
 * Lines "tf6-LABEL-call I ret= gle= when=" (when: early, the call returned
 * before the peer began to read; late, after; none, not yet returned when
 * the line was printed), "tf6-LABEL-read got= bad= eof= err=" (got as
 * `want` for what all the calls that returned TRUE sent, else the count)
 * and what else the case prints. */
static LPFN_TRANSMITFILE tf6_fn;

struct tf6_call {
    SOCKET s;
    HANDLE f;
    TRANSMIT_FILE_BUFFERS *tb;
    DWORD flags;
    int calls;
    volatile LONG made;
    BOOL ret[4];
    int gle[4];
    volatile LONG late[4];
    volatile LONG reading;
};

static DWORD WINAPI tf6_main(LPVOID p)
{
    struct tf6_call *c = (struct tf6_call *)p;
    int i;
    for (i = 0; i < c->calls; i++) {
        SetFilePointer(c->f, 0, NULL, FILE_BEGIN);
        c->ret[i] = tf6_fn(c->s, c->f, 0, 0, NULL, c->tb, c->flags);
        c->gle[i] = c->ret[i] ? 0 : WSAGetLastError();
        c->late[i] = c->reading;
        InterlockedIncrement(&c->made);
        if (!c->ret[i])
            break;
    }
    return 0;
}

static HANDLE tf6_start(struct tf6_call *c, SOCKET s, HANDLE f, TRANSMIT_FILE_BUFFERS *tb, DWORD flags, int calls)
{
    ZeroMemory(c, sizeof *c);
    c->s = s;
    c->f = f;
    c->tb = tb;
    c->flags = flags;
    c->calls = calls;
    return CreateThread(NULL, 0, tf6_main, c, 0, NULL);
}

static void tf6_calls(const char *label, struct tf6_call *c)
{
    int i;
    for (i = 0; i < c->calls && i < c->made + 1 && i < 4; i++) {
        if (i < c->made)
            printf("tf6-%s-call %d ret=%d gle=%d when=%s\n", label, i, c->ret[i], c->gle[i], c->late[i] ? "late" : "early");
        else
            printf("tf6-%s-call %d when=none\n", label, i);
    }
}

/* Reads `a` until 2 s of nothing or the end: the pattern from 0 again
 * every SD_BIG bytes (each call sends the file from its start). */
static void tf6_read(const char *label, SOCKET a, ULONGLONG want)
{
    static char buf[65536];
    DWORD t = 2000;
    ULONGLONG got = 0;
    int r, i, bad = 0, eof = 0, err = 0;
    setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (char *)&t, sizeof t);
    for (;;) {
        r = recv(a, buf, sizeof buf, 0);
        if (r == 0) {
            eof = 1;
            break;
        }
        if (r < 0) {
            err = WSAGetLastError();
            break;
        }
        for (i = 0; i < r; i++)
            if ((unsigned char)buf[i] != sd_byte((got + i) % SD_BIG))
                bad++;
        got += r;
    }
    if (got == want)
        printf("tf6-%s-read got=want bad=%d eof=%d err=%d\n", label, bad, eof, err);
    else
        printf("tf6-%s-read got=%llu want=%llu bad=%d eof=%d err=%d\n", label, got, want, bad, eof, err);
}

static ULONGLONG tf6_sent(struct tf6_call *c)
{
    ULONGLONG n = 0;
    int i;
    for (i = 0; i < c->made; i++)
        if (c->ret[i])
            n += SD_BIG;
    return n;
}

static DWORD WINAPI tf6_watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(200000);
    printf("tf6-watchdog\n");
    ExitProcess(7);
    return 0;
}

/* A case where the main thread does `what` while the calls wait: 0 reads
 * after 1.5 s, 1 closes `s`, 2 CancelIoEx(s, NULL), 3 CancelSynchronousIo
 * of the calls' thread, 4 only waits (SO_SNDTIMEO set by the caller). */
static void tf6_case(const char *label, SOCKET l, SOCKET s, SOCKET a, HANDLE f, TRANSMIT_FILE_BUFFERS *tb, DWORD flags, int calls, int what)
{
    struct tf6_call c;
    HANDLE t = tf6_start(&c, s, f, tb, flags, calls);
    BOOL ok;
    int r;
    DWORD w = WaitForSingleObject(t, 1500);
    printf("tf6-%s-wait returned=%d made=%ld\n", label, w == WAIT_OBJECT_0, c.made);
    switch (what) {
    case 1:
        r = closesocket(s);
        printf("tf6-%s-close ret=%d gle=%d\n", label, r, r ? WSAGetLastError() : 0);
        s = INVALID_SOCKET;
        break;
    case 2:
        ok = CancelIoEx((HANDLE)s, NULL);
        printf("tf6-%s-cancelex ret=%d gle=%lu\n", label, ok, ok ? 0 : GetLastError());
        break;
    case 3:
        ok = CancelSynchronousIo(t);
        printf("tf6-%s-cancelsync ret=%d gle=%lu\n", label, ok, ok ? 0 : GetLastError());
        break;
    case 4:
        w = WaitForSingleObject(t, 3000);
        printf("tf6-%s-wait2 returned=%d made=%ld\n", label, w == WAIT_OBJECT_0, c.made);
        break;
    }
    if (what) {
        w = WaitForSingleObject(t, 2000);
        printf("tf6-%s-after returned=%d made=%ld\n", label, w == WAIT_OBJECT_0, c.made);
    }
    tf6_calls(label, &c);
    c.reading = 1;
    if (tb) {
        char head[4] = {0}, tail[5] = {0};
        DWORD to = 4000;
        int got;
        setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (char *)&to, sizeof to);
        got = recv(a, head, 4, MSG_WAITALL);
        printf("tf6-%s-head got=%d text=%.4s\n", label, got, head);
        {
            ULONGLONG at = 0;
            int bad = sd_read(a, &at, SD_BIG);
            printf("tf6-%s-file got=%s bad=%d\n", label, at == SD_BIG ? "want" : "less", bad);
        }
        got = recv(a, tail, 4, MSG_WAITALL);
        printf("tf6-%s-tail got=%d text=%s\n", label, got, tail);
        tf6_read(label, a, 0);
    } else {
        tf6_read(label, a, 0);
    }
    w = WaitForSingleObject(t, 10000);
    CloseHandle(t);
    printf("tf6-%s-end returned=%d made=%ld sent=%s\n", label, w == WAIT_OBJECT_0, c.made, tf6_sent(&c) ? "some" : "none");
    tf6_calls(label, &c);
    if (s != INVALID_SOCKET) {
        r = send(s, "x", 1, 0);
        printf("tf6-%s-send ret=%d gle=%d\n", label, r, r < 0 ? WSAGetLastError() : 0);
        closesocket(s);
    }
    closesocket(a);
    closesocket(l);
}

static void tf1646(void)
{
    GUID g_transmit = WSAID_TRANSMITFILE;
    TRANSMIT_FILE_BUFFERS tb;
    SOCKET l, s, a;
    HANDLE f;
    DWORD written, to = 300;
    WSADATA wsa;

    CloseHandle(CreateThread(NULL, 0, tf6_watchdog, NULL, 0, NULL));
    WSAStartup(MAKEWORD(2, 2), &wsa);
    if (!sd_big)
        sd_big = (char *)VirtualAlloc(NULL, SD_BIG, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    sd_fill(sd_big, 0, SD_BIG);
    f = CreateFileA("tf1646.bin", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(f, sd_big, SD_BIG, &written, NULL);
    CloseHandle(f);
    f = CreateFileA("tf1646.bin", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    tb.Head = "HEAD";
    tb.HeadLength = 4;
    tb.Tail = "TAIL";
    tb.TailLength = 4;

    sd_pair(&l, &s, &a);
    tf6_fn = (LPFN_TRANSMITFILE)x_ptr("tf6-transmitfile", s, g_transmit, sizeof(void *));
    /* One call, the peer reading 1.5 s later; then two. */
    tf6_case("one", l, s, a, f, NULL, 0, 1, 0);
    sd_pair(&l, &s, &a);
    tf6_case("two", l, s, a, f, NULL, 0, 2, 0);
    /* Head, tail and TF_DISCONNECT: the end after the tail. */
    sd_pair(&l, &s, &a);
    tf6_case("ht-disc", l, s, a, f, &tb, TF_DISCONNECT, 1, 0);
    /* SO_SNDTIMEO 300 ms, three calls, the peer not reading for 4.5 s. */
    sd_pair(&l, &s, &a);
    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, (char *)&to, sizeof to);
    tf6_case("timeo", l, s, a, f, NULL, 0, 3, 4);
    /* Three calls; closesocket, CancelIoEx, CancelSynchronousIo after 1.5 s. */
    sd_pair(&l, &s, &a);
    tf6_case("close", l, s, a, f, NULL, 0, 3, 1);
    sd_pair(&l, &s, &a);
    tf6_case("cancelex", l, s, a, f, NULL, 0, 3, 2);
    sd_pair(&l, &s, &a);
    tf6_case("cancelsync", l, s, a, f, NULL, 0, 3, 3);
    CloseHandle(f);
    DeleteFileA("tf1646.bin");
    printf("tf6-done\n");
}

/* Round rd1618 (#1618, #1649): readiness behind unread data and resets.
 * `bind1246 rd1618` runs this round alone (it is not in the full run).
 * A peer's FIN that comes after FD_READ was recorded (data still unread)
 * and a send-and-close, for WSAEventSelect, WSAAsyncSelect, WSAPoll,
 * select and FIONREAD as the data is read in parts; UDP datagrams queued
 * behind an unread one (WSAEventSelect, WSAAsyncSelect, FIONREAD, a short
 * buffer, MSG_PEEK); FD_WRITE's message and POLLWRNORM after a send that
 * would block; SO_LINGER and SO_DONTLINGER (defaults, what each sets,
 * what the peer sees after closesocket) and a close with data unread; and
 * a socket whose synchronous TransmitFile CancelIoEx ended: its sends,
 * recv, WSAPoll, getpeername, shutdown and its peer.
 *
 * Lines "ev-rd-LABEL ..." as ev1594's (enumerations, messages, polls),
 * and "ev-rd-LABEL ret= gle= ..." for the other calls. */
static void rd_select(const char *label, SOCKET s)
{
    fd_set r, w, e;
    struct timeval tv = {0, 0};
    int n;
    FD_ZERO(&r);
    FD_ZERO(&w);
    FD_ZERO(&e);
    FD_SET(s, &r);
    FD_SET(s, &w);
    FD_SET(s, &e);
    n = select(0, &r, &w, &e, &tv);
    printf("ev-rd-%s ret=%d gle=%d r=%d w=%d e=%d\n", label, n, n < 0 ? WSAGetLastError() : 0, FD_ISSET(s, &r) != 0, FD_ISSET(s, &w) != 0,
           FD_ISSET(s, &e) != 0);
}

static void rd_fionread(const char *label, SOCKET s)
{
    u_long n = 0xdead;
    int r = ioctlsocket(s, FIONREAD, &n);
    printf("ev-rd-%s ret=%d gle=%d n=%lu\n", label, r, r ? WSAGetLastError() : 0, n);
}

static void rd_recv(const char *label, SOCKET s, int len, int flags)
{
    char buf[256];
    int r = recv(s, buf, len, flags);
    if (r > 0)
        printf("ev-rd-%s ret=%d gle=0 data=%.*s\n", label, r, r, buf);
    else
        printf("ev-rd-%s ret=%d gle=%d\n", label, r, r < 0 ? WSAGetLastError() : 0);
}

static void rd_send(const char *label, SOCKET s, const char *text)
{
    int r = send(s, text, (int)strlen(text), 0);
    printf("ev-rd-%s ret=%d gle=%d\n", label, r, r < 0 ? WSAGetLastError() : 0);
}

static void rd_linger(const char *label, SOCKET s)
{
    struct linger l;
    int len = sizeof l, r;
    BOOL dont = 7;
    int dlen = sizeof dont, r2;
    memset(&l, 0x77, sizeof l);
    r = getsockopt(s, SOL_SOCKET, SO_LINGER, (char *)&l, &len);
    r2 = getsockopt(s, SOL_SOCKET, SO_DONTLINGER, (char *)&dont, &dlen);
    printf("ev-rd-%s ret=%d gle=%d onoff=%u linger=%u len=%d dont-ret=%d dont=%d dont-len=%d\n", label, r, r ? WSAGetLastError() : 0, l.l_onoff,
           l.l_linger, len, r2, dont, dlen);
}

/* What the peer `a` of a closed socket reads: each recv until the end or
 * an error (at most four), with SO_RCVTIMEO 1 s. */
static void rd_peer(const char *label, SOCKET a)
{
    char buf[256], line[400] = "";
    DWORD t = 1000;
    int r, i;
    setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (char *)&t, sizeof t);
    for (i = 0; i < 4; i++) {
        r = recv(a, buf, sizeof buf, 0);
        if (r > 0)
            sprintf(line + strlen(line), "%s%d:%.*s", i ? "," : "", r, r > 32 ? 32 : r, buf);
        else
            sprintf(line + strlen(line), "%s%d:%d", i ? "," : "", r, r < 0 ? WSAGetLastError() : 0);
        if (r <= 0)
            break;
    }
    printf("ev-rd-%s reads=%s\n", label, line);
}

static void rd_stream_events(void)
{
    SOCKET l, s, a;
    /* Data recorded, then the FIN behind it while it is unread. */
    sd_pair(&l, &s, &a);
    WSAEventSelect(a, g_ev, FD_READ | FD_CLOSE);
    ev_enum("rd-sel", a, g_ev);
    send(s, "abcd", 4, 0);
    Sleep(100);
    ev_enum("rd-late-data", a, g_ev);
    closesocket(s);
    Sleep(100);
    ev_enum("rd-late-fin", a, g_ev);
    ev_poll1("rd-late-poll", a, POLLRDNORM | POLLWRNORM, 0);
    rd_select("late-select", a);
    rd_fionread("late-fionread", a);
    rd_recv("late-recv-part", a, 2, 0);
    ev_enum("rd-late-part-enum", a, g_ev);
    ev_poll1("rd-late-part-poll", a, POLLRDNORM, 0);
    rd_recv("late-recv-rest", a, 64, 0);
    ev_enum("rd-late-rest-enum", a, g_ev);
    ev_poll1("rd-late-rest-poll", a, POLLRDNORM, 0);
    rd_select("late-rest-select", a);
    rd_recv("late-recv-eof", a, 64, 0);
    ev_enum("rd-late-eof-enum", a, g_ev);
    ev_poll1("rd-late-eof-poll", a, POLLRDNORM | POLLWRNORM, 0);
    rd_fionread("late-eof-fionread", a);
    closesocket(a);
    closesocket(l);

    /* Sent and closed together, read in parts. */
    sd_pair(&l, &s, &a);
    WSAEventSelect(a, g_ev, FD_READ | FD_CLOSE);
    send(s, "efgh", 4, 0);
    closesocket(s);
    Sleep(100);
    ev_enum("rd-both-enum", a, g_ev);
    rd_select("both-select", a);
    rd_fionread("both-fionread", a);
    rd_recv("both-recv-part", a, 1, 0);
    ev_enum("rd-both-part-enum", a, g_ev);
    rd_recv("both-recv-peek", a, 64, MSG_PEEK);
    ev_enum("rd-both-peek-enum", a, g_ev);
    rd_recv("both-recv-rest", a, 64, 0);
    ev_enum("rd-both-rest-enum", a, g_ev);
    ev_poll1("rd-both-rest-poll", a, POLLRDNORM, 0);
    rd_recv("both-recv-eof", a, 64, 0);
    ev_enum("rd-both-eof-enum", a, g_ev);
    closesocket(a);
    closesocket(l);

    /* WSAAsyncSelect: sent and closed together, read in parts. */
    sd_pair(&l, &s, &a);
    WSAAsyncSelect(a, g_evw, EV_MSG, FD_READ | FD_CLOSE);
    Sleep(100);
    ev_msgs("rd-async-start", a);
    send(s, "ijkl", 4, 0);
    closesocket(s);
    Sleep(100);
    ev_msgs("rd-async-both", a);
    rd_recv("async-both-part", a, 2, 0);
    Sleep(100);
    ev_msgs("rd-async-both-part", a);
    rd_recv("async-both-rest", a, 64, 0);
    Sleep(100);
    ev_msgs("rd-async-both-rest", a);
    rd_recv("async-both-eof", a, 64, 0);
    Sleep(100);
    ev_msgs("rd-async-both-eof", a);
    WSAAsyncSelect(a, g_evw, 0, 0);
    closesocket(a);
    closesocket(l);

    /* WSAAsyncSelect: data posted, the FIN later while it is unread. */
    sd_pair(&l, &s, &a);
    WSAAsyncSelect(a, g_evw, EV_MSG, FD_READ | FD_CLOSE);
    send(s, "mn", 2, 0);
    Sleep(100);
    ev_msgs("rd-async-late-data", a);
    closesocket(s);
    Sleep(100);
    ev_msgs("rd-async-late-fin", a);
    rd_recv("async-late-recv", a, 64, 0);
    Sleep(100);
    ev_msgs("rd-async-late-recv", a);
    WSAAsyncSelect(a, g_evw, 0, 0);
    closesocket(a);
    closesocket(l);
}

static void rd_sendto(SOCKET v, struct sockaddr_in *to, const char *text)
{
    sendto(v, text, (int)strlen(text), 0, (struct sockaddr *)to, sizeof *to);
}

static void rd_udp(void)
{
    struct sockaddr_in ua, va;
    SOCKET u = ev_udp(&ua), v = ev_udp(&va);
    rd_sendto(v, &ua, "one");
    rd_sendto(v, &ua, "two2");
    Sleep(100);
    WSAEventSelect(u, g_ev, FD_READ);
    ev_enum("rd-udp-sel-enum", u, g_ev);
    ev_enum("rd-udp-again", u, g_ev);
    rd_fionread("udp-fionread", u);
    ev_poll1("rd-udp-poll", u, POLLRDNORM, 0);
    rd_select("udp-select", u);
    rd_sendto(v, &ua, "three");
    Sleep(100);
    ev_enum("rd-udp-third", u, g_ev);
    rd_recv("udp-peek", u, 64, MSG_PEEK);
    ev_enum("rd-udp-peek-enum", u, g_ev);
    rd_recv("udp-recv1", u, 64, 0);
    ev_enum("rd-udp-recv1-enum", u, g_ev);
    rd_fionread("udp-recv1-fionread", u);
    rd_recv("udp-recv2", u, 64, 0);
    ev_enum("rd-udp-recv2-enum", u, g_ev);
    rd_recv("udp-recv3", u, 64, 0);
    ev_enum("rd-udp-recv3-enum", u, g_ev);
    rd_recv("udp-recv-empty", u, 64, 0);
    ev_enum("rd-udp-empty-enum", u, g_ev);
    rd_fionread("udp-empty-fionread", u);
    /* A short buffer: the datagram's start, WSAEMSGSIZE; then the next. */
    rd_sendto(v, &ua, "hello");
    rd_sendto(v, &ua, "world");
    Sleep(100);
    ev_enum("rd-udp-short-pre", u, g_ev);
    rd_recv("udp-short", u, 2, 0);
    ev_enum("rd-udp-short-enum", u, g_ev);
    rd_recv("udp-short-next", u, 64, 0);
    ev_enum("rd-udp-short-next-enum", u, g_ev);
    /* WSAAsyncSelect: two datagrams, then each read. */
    WSAAsyncSelect(u, g_evw, EV_MSG, FD_READ);
    Sleep(100);
    ev_msgs("rd-udp-async-start", u);
    rd_sendto(v, &ua, "four");
    Sleep(100);
    rd_sendto(v, &ua, "five");
    Sleep(100);
    ev_msgs("rd-udp-async-two", u);
    rd_recv("udp-async-recv1", u, 64, 0);
    Sleep(100);
    ev_msgs("rd-udp-async-recv1", u);
    rd_recv("udp-async-recv2", u, 64, 0);
    Sleep(100);
    ev_msgs("rd-udp-async-recv2", u);
    WSAAsyncSelect(u, g_evw, 0, 0);
    closesocket(u);
    closesocket(v);
}

static void rd_fdwrite(void)
{
    SOCKET l, s, a;
    char *buf = sd_big;
    int i, r = 0, blocked = 0, took = 0;
    DWORD t = 1000;
    sd_pair(&l, &s, &a);
    WSAAsyncSelect(s, g_evw, EV_MSG, FD_WRITE | FD_READ);
    Sleep(100);
    ev_msgs("rd-fdw-start", s);
    for (i = 0; i < 200; i++) {
        r = send(s, buf, 1 << 20, 0);
        if (r < 0) {
            blocked = WSAGetLastError();
            break;
        }
        took++;
    }
    printf("ev-rd-fdw-sends blocked=%d some=%d\n", blocked, took > 0);
    Sleep(300);
    ev_msgs("rd-fdw-full", s);
    ev_poll1("rd-fdw-full-poll", s, POLLWRNORM, 0);
    rd_select("fdw-full-select", s);
    setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (char *)&t, sizeof t);
    while (recv(a, buf, 1 << 20, 0) > 0)
        ;
    Sleep(300);
    ev_msgs("rd-fdw-drained", s);
    ev_poll1("rd-fdw-drained-poll", s, POLLWRNORM, 0);
    rd_select("fdw-drained-select", s);
    rd_send("fdw-again", s, "x");
    Sleep(100);
    ev_msgs("rd-fdw-again", s);
    WSAAsyncSelect(s, g_evw, 0, 0);
    sd_close(l, s, a);
}

static void rd_lingers(void)
{
    SOCKET l, s, a, x = socket(AF_INET, SOCK_STREAM, 0);
    struct linger lg;
    BOOL b;
    int r;
    rd_linger("default", x);
    closesocket(x);

    /* SO_LINGER {1, 0}: data sent, the peer not reading yet. */
    sd_pair(&l, &s, &a);
    rd_linger("pair-default", s);
    lg.l_onoff = 1;
    lg.l_linger = 0;
    r = setsockopt(s, SOL_SOCKET, SO_LINGER, (char *)&lg, sizeof lg);
    printf("ev-rd-linger0-set ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    rd_linger("linger0-get", s);
    send(s, "abcd", 4, 0);
    Sleep(100);
    r = closesocket(s);
    printf("ev-rd-linger0-close ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    Sleep(100);
    ev_poll1("rd-linger0-poll", a, POLLRDNORM | POLLWRNORM, 0);
    rd_peer("linger0-peer", a);
    rd_send("linger0-peer-send", a, "y");
    closesocket(a);
    closesocket(l);

    /* SO_DONTLINGER FALSE alone, then closesocket. */
    sd_pair(&l, &s, &a);
    b = FALSE;
    r = setsockopt(s, SOL_SOCKET, SO_DONTLINGER, (char *)&b, sizeof b);
    printf("ev-rd-dont0-set ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    rd_linger("dont0-get", s);
    send(s, "efgh", 4, 0);
    Sleep(100);
    closesocket(s);
    Sleep(100);
    rd_peer("dont0-peer", a);
    closesocket(a);
    closesocket(l);

    /* SO_LINGER {1, 0}, then SO_DONTLINGER TRUE. */
    sd_pair(&l, &s, &a);
    setsockopt(s, SOL_SOCKET, SO_LINGER, (char *)&lg, sizeof lg);
    b = TRUE;
    r = setsockopt(s, SOL_SOCKET, SO_DONTLINGER, (char *)&b, sizeof b);
    printf("ev-rd-dont1-set ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    rd_linger("dont1-get", s);
    send(s, "ijkl", 4, 0);
    Sleep(100);
    closesocket(s);
    Sleep(100);
    rd_peer("dont1-peer", a);
    closesocket(a);
    closesocket(l);

    /* SO_LINGER {1, 1}: a graceful close that may wait. */
    sd_pair(&l, &s, &a);
    lg.l_linger = 1;
    setsockopt(s, SOL_SOCKET, SO_LINGER, (char *)&lg, sizeof lg);
    rd_linger("linger1-get", s);
    send(s, "mnop", 4, 0);
    Sleep(100);
    r = closesocket(s);
    printf("ev-rd-linger1-close ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    Sleep(100);
    rd_peer("linger1-peer", a);
    closesocket(a);
    closesocket(l);

    /* SO_LINGER with a short length. */
    x = socket(AF_INET, SOCK_STREAM, 0);
    lg.l_onoff = 1;
    lg.l_linger = 0;
    r = setsockopt(x, SOL_SOCKET, SO_LINGER, (char *)&lg, 2);
    printf("ev-rd-linger-short ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(x);

    /* A close with data received and not read (no SO_LINGER). */
    sd_pair(&l, &s, &a);
    send(a, "wxyz", 4, 0);
    Sleep(100);
    r = closesocket(s);
    printf("ev-rd-unread-close ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    Sleep(100);
    ev_poll1("rd-unread-poll", a, POLLRDNORM | POLLWRNORM, 0);
    rd_peer("unread-peer", a);
    rd_send("unread-peer-send", a, "y");
    closesocket(a);
    closesocket(l);

    /* The same, read first: a graceful close. */
    sd_pair(&l, &s, &a);
    send(a, "wxyz", 4, 0);
    Sleep(100);
    rd_recv("read-first-recv", s, 64, 0);
    closesocket(s);
    Sleep(100);
    rd_peer("read-first-peer", a);
    closesocket(a);
    closesocket(l);

    /* shutdown(SD_SEND) first, then SO_LINGER {1, 0} and closesocket. */
    sd_pair(&l, &s, &a);
    send(s, "qrst", 4, 0);
    shutdown(s, SD_SEND);
    Sleep(100);
    setsockopt(s, SOL_SOCKET, SO_LINGER, (char *)&lg, sizeof lg);
    closesocket(s);
    Sleep(100);
    rd_peer("shut-linger0-peer", a);
    closesocket(a);
    closesocket(l);
}

/* A synchronous TransmitFile CancelIoEx ended: what the socket does next. */
static void rd_cancelled(void)
{
    GUID g_transmit = WSAID_TRANSMITFILE;
    struct tf6_call c;
    SOCKET l, s, a;
    HANDLE f, t;
    DWORD written;
    BOOL ok;
    struct sockaddr_in sa;
    int len = sizeof sa, r;

    f = CreateFileA("rd1618.bin", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(f, sd_big, SD_BIG, &written, NULL);
    CloseHandle(f);
    f = CreateFileA("rd1618.bin", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    sd_pair(&l, &s, &a);
    tf6_fn = (LPFN_TRANSMITFILE)x_ptr("rd-transmitfile", s, g_transmit, sizeof(void *));
    t = tf6_start(&c, s, f, NULL, 0, 1);
    WaitForSingleObject(t, 1500);
    ok = CancelIoEx((HANDLE)s, NULL);
    WaitForSingleObject(t, 2000);
    printf("ev-rd-cancel ret=%d call=%d gle=%d made=%ld\n", ok, c.ret[0], c.gle[0], c.made);
    CloseHandle(t);
    rd_send("cancel-send1", s, "x");
    rd_send("cancel-send2", s, "x");
    rd_recv("cancel-recv", s, 64, 0);
    ev_poll1("rd-cancel-poll", s, POLLRDNORM | POLLWRNORM, 0);
    rd_select("cancel-select", s);
    r = getpeername(s, (struct sockaddr *)&sa, &len);
    printf("ev-rd-cancel-peername ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    r = shutdown(s, SD_SEND);
    printf("ev-rd-cancel-shutdown ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    rd_send("cancel-send3", s, "x");
    WSAEventSelect(s, g_ev, FD_READ | FD_WRITE | FD_CLOSE);
    ev_enum("rd-cancel-enum", s, g_ev);
    WSAEventSelect(s, NULL, 0);
    ev_poll1("rd-cancel-peer-poll", a, POLLRDNORM | POLLWRNORM, 0);
    rd_peer("cancel-peer", a);
    r = closesocket(s);
    printf("ev-rd-cancel-close ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(a);
    closesocket(l);
    CloseHandle(f);
    DeleteFileA("rd1618.bin");
}

static DWORD WINAPI rd_watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(120000);
    printf("ev-rd-watchdog\n");
    ExitProcess(8);
    return 0;
}

static void rd1618(void)
{
    WSADATA wsa;
    CloseHandle(CreateThread(NULL, 0, rd_watchdog, NULL, 0, NULL));
    WSAStartup(MAKEWORD(2, 2), &wsa);
    if (!sd_big)
        sd_big = (char *)VirtualAlloc(NULL, SD_BIG, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    sd_fill(sd_big, 0, SD_BIG);
    g_ev = WSACreateEvent();
    g_evw = CreateWindowExA(0, "STATIC", "", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
    rd_stream_events();
    rd_udp();
    rd_fdwrite();
    rd_lingers();
    rd_cancelled();
    DestroyWindow(g_evw);
    printf("ev-rd-done\n");
}

/* Round ms1665 (#1665, #1597): a datagram longer than the buffer, and
 * WriteFile's effect on a socket's file object. `bind1246 ms1665` runs
 * this round alone; it is not in the full run.
 *
 * Datagrams: UDP sockets of ev_udp's (`u` the receiver, made by `socket`,
 * so overlapped; `v` the sender), "hello" then "world" sent before each
 * call (5 bytes each) and a buffer of 2 asked. Lines "ms-LABEL ret= gle=
 * n= fl= buf=" (n and fl as the call left them, 0xdead and the flags given
 * otherwise; buf the 8 bytes of the buffer, '.' those not written), then
 * "ms-LABEL-next ..." the datagram a recv of 64 gets next (or none).
 * Overlapped ones: "ms-LABEL-end event= internal= high= wait=" (wait: the
 * socket's handle), "ms-LABEL-gor" GetOverlappedResult, "ms-LABEL-wgor"
 * WSAGetOverlappedResult (its flags given as 0x77), "ms-LABEL-port"
 * GetQueuedCompletionStatus.
 *
 * WriteFile: a loopback TCP pair of sd_pair's (`s` made by `socket`),
 * lines "ms-wf-LABEL before= ret= gle= after=" (the waits on `s` before
 * and after the call: 0 set, 258 not). */
static SOCKET ms_u, ms_v;
static struct sockaddr_in ms_ua;
static char ms_buf[8];
static LPFN_WSARECVMSG ms_recvmsg;
static DWORD ms_rt_err, ms_rt_bytes, ms_rt_flags;
static int ms_rt_calls;

static void ms_fill(void)
{
    memset(ms_buf, '.', sizeof ms_buf);
}

static void ms_send(struct sockaddr_in *to, const char *text)
{
    sendto(ms_v, text, (int)strlen(text), 0, (struct sockaddr *)to, sizeof *to);
}

static void ms_two(struct sockaddr_in *to)
{
    ms_send(to, "hello");
    ms_send(to, "world");
    Sleep(100);
}

static void ms_show(const char *label, int r, int gle, DWORD n, DWORD fl)
{
    printf("ms-%s ret=%d gle=%d n=0x%lx fl=0x%lx buf=%.8s\n", label, r, gle, (unsigned long)n, (unsigned long)fl, ms_buf);
}

/* The next datagram (within 300 ms), then drop any left. */
static void ms_next(const char *label, SOCKET s)
{
    fd_set r;
    struct timeval tv = {0, 300000}, none = {0, 0};
    char buf[64];
    int n;
    FD_ZERO(&r);
    FD_SET(s, &r);
    if (select(0, &r, NULL, NULL, &tv) != 1) {
        printf("ms-%s-next none\n", label);
        return;
    }
    n = recv(s, buf, sizeof buf, 0);
    printf("ms-%s-next ret=%d gle=%d data=%.*s\n", label, n, n < 0 ? WSAGetLastError() : 0, n > 0 ? n : 0, buf);
    for (;;) {
        FD_ZERO(&r);
        FD_SET(s, &r);
        if (select(0, &r, NULL, NULL, &none) != 1)
            break;
        recv(s, buf, sizeof buf, 0);
    }
}

static void ms_end(const char *label, SOCKET s, OVERLAPPED *ov)
{
    DWORD n = 0xdead, fl = 0x77;
    BOOL ok;
    if (ov->hEvent)
        WaitForSingleObject(ov->hEvent, 1000);
    else
        Sleep(300);
    printf("ms-%s-end event=%lu internal=0x%lx high=%lu wait=%lu\n", label, ov->hEvent ? WaitForSingleObject(ov->hEvent, 0) : 999,
           (unsigned long)ov->Internal, (unsigned long)ov->InternalHigh, d_w(s));
    ok = GetOverlappedResult((HANDLE)s, ov, &n, FALSE);
    printf("ms-%s-gor ret=%d gle=%lu n=0x%lx\n", label, ok, ok ? 0 : GetLastError(), (unsigned long)n);
    n = 0xdead;
    ok = WSAGetOverlappedResult(s, ov, &n, FALSE, &fl);
    printf("ms-%s-wgor ret=%d gle=%d n=0x%lx fl=0x%lx\n", label, ok, ok ? 0 : WSAGetLastError(), (unsigned long)n, (unsigned long)fl);
}

static void CALLBACK ms_routine(DWORD err, DWORD bytes, LPWSAOVERLAPPED ov, DWORD flags)
{
    (void)ov;
    ms_rt_err = err;
    ms_rt_bytes = bytes;
    ms_rt_flags = flags;
    ms_rt_calls++;
}

static DWORD WINAPI ms_later(LPVOID p)
{
    Sleep(200);
    ms_two((struct sockaddr_in *)p);
    return 0;
}

/* recv, recvfrom, WSARecv, WSARecvFrom and WSARecvMsg without an
 * OVERLAPPED. */
static void ms_calls(void)
{
    SOCKET u = ms_u;
    struct sockaddr_in from;
    int r, flen;
    u_long one = 1, zero = 0;
    WSABUF wb[2];
    DWORD n, fl;
    WSAMSG m;
    HANDLE t;
    char big[2000], pat[1500];
    int i, same;

    ms_two(&ms_ua);
    ms_fill();
    r = recv(u, ms_buf, 2, 0);
    ms_show("recv", r, r < 0 ? WSAGetLastError() : 0, 0xdead, 0);
    ms_next("recv", u);

    ioctlsocket(u, FIONBIO, &one);
    ms_two(&ms_ua);
    ms_fill();
    r = recv(u, ms_buf, 2, 0);
    ms_show("recv-nb", r, r < 0 ? WSAGetLastError() : 0, 0xdead, 0);
    ms_next("recv-nb", u);
    ioctlsocket(u, FIONBIO, &zero);

    t = CreateThread(NULL, 0, ms_later, &ms_ua, 0, NULL);
    ms_fill();
    r = recv(u, ms_buf, 2, 0);
    ms_show("recv-wait", r, r < 0 ? WSAGetLastError() : 0, 0xdead, 0);
    WaitForSingleObject(t, 5000);
    CloseHandle(t);
    ms_next("recv-wait", u);

    ms_two(&ms_ua);
    ms_fill();
    r = recv(u, ms_buf, 2, MSG_PEEK);
    ms_show("recv-peek", r, r < 0 ? WSAGetLastError() : 0, 0xdead, 0);
    ms_fill();
    r = recv(u, ms_buf, 2, MSG_PEEK);
    ms_show("recv-peek2", r, r < 0 ? WSAGetLastError() : 0, 0xdead, 0);
    ms_next("recv-peek", u);

    ms_two(&ms_ua);
    ms_fill();
    r = recv(u, ms_buf, 0, 0);
    ms_show("recv-zero", r, r < 0 ? WSAGetLastError() : 0, 0xdead, 0);
    ms_next("recv-zero", u);

    ms_send(&ms_ua, "");
    ms_send(&ms_ua, "world");
    Sleep(100);
    ms_fill();
    r = recv(u, ms_buf, 0, 0);
    ms_show("recv-empty-zero", r, r < 0 ? WSAGetLastError() : 0, 0xdead, 0);
    ms_next("recv-empty-zero", u);

    ms_send(&ms_ua, "");
    Sleep(100);
    ms_fill();
    r = recv(u, ms_buf, 2, 0);
    ms_show("recv-empty", r, r < 0 ? WSAGetLastError() : 0, 0xdead, 0);
    ms_next("recv-empty", u);

    for (i = 0; i < (int)sizeof pat; i++)
        pat[i] = (char)(i * 7 + 1);
    sendto(ms_v, pat, sizeof pat, 0, (struct sockaddr *)&ms_ua, sizeof ms_ua);
    Sleep(100);
    memset(big, 0, sizeof big);
    r = recv(u, big, 1000, 0);
    same = memcmp(big, pat, 1000) == 0 && big[1000] == 0;
    printf("ms-recv-big ret=%d gle=%d start=%d\n", r, r < 0 ? WSAGetLastError() : 0, same);
    ms_next("recv-big", u);

    ms_two(&ms_ua);
    ms_fill();
    memset(&from, 0x77, sizeof from);
    flen = sizeof from;
    r = recvfrom(u, ms_buf, 2, 0, (struct sockaddr *)&from, &flen);
    ms_show("recvfrom", r, r < 0 ? WSAGetLastError() : 0, 0xdead, 0);
    printf("ms-recvfrom-from family=0x%x port=%s len=%d\n", from.sin_family, from.sin_port == 0x7777 ? "left" : "set", flen);
    ms_next("recvfrom", u);

    ms_two(&ms_ua);
    ms_fill();
    wb[0].buf = ms_buf;
    wb[0].len = 2;
    n = 0xdead;
    fl = 0;
    r = WSARecv(u, wb, 1, &n, &fl, NULL, NULL);
    ms_show("wsarecv", r, r ? WSAGetLastError() : 0, n, fl);
    ms_next("wsarecv", u);

    ms_two(&ms_ua);
    ms_fill();
    n = 0xdead;
    fl = MSG_PARTIAL;
    r = WSARecv(u, wb, 1, &n, &fl, NULL, NULL);
    ms_show("wsarecv-partial", r, r ? WSAGetLastError() : 0, n, fl);
    ms_next("wsarecv-partial", u);

    ms_two(&ms_ua);
    ms_fill();
    n = 0xdead;
    fl = MSG_PEEK;
    r = WSARecv(u, wb, 1, &n, &fl, NULL, NULL);
    ms_show("wsarecv-peek", r, r ? WSAGetLastError() : 0, n, fl);
    ms_next("wsarecv-peek", u);

    ms_two(&ms_ua);
    ms_fill();
    wb[1].buf = ms_buf + 4;
    wb[1].len = 2;
    n = 0xdead;
    fl = 0;
    r = WSARecv(u, wb, 2, &n, &fl, NULL, NULL);
    ms_show("wsarecv-two", r, r ? WSAGetLastError() : 0, n, fl);
    ms_next("wsarecv-two", u);

    ms_two(&ms_ua);
    ms_fill();
    n = 0xdead;
    fl = 0;
    memset(&from, 0x77, sizeof from);
    flen = sizeof from;
    r = WSARecvFrom(u, wb, 1, &n, &fl, (struct sockaddr *)&from, &flen, NULL, NULL);
    ms_show("wsarecvfrom", r, r ? WSAGetLastError() : 0, n, fl);
    printf("ms-wsarecvfrom-from family=0x%x port=%s len=%d\n", from.sin_family, from.sin_port == 0x7777 ? "left" : "set", flen);
    ms_next("wsarecvfrom", u);

    if (ms_recvmsg) {
        ms_two(&ms_ua);
        ms_fill();
        memset(&from, 0x77, sizeof from);
        ZeroMemory(&m, sizeof m);
        m.name = (LPSOCKADDR)&from;
        m.namelen = sizeof from;
        m.lpBuffers = wb;
        m.dwBufferCount = 1;
        m.dwFlags = 0;
        n = 0xdead;
        r = ms_recvmsg(u, &m, &n, NULL, NULL);
        ms_show("wsarecvmsg", r, r ? WSAGetLastError() : 0, n, m.dwFlags);
        printf("ms-wsarecvmsg-from family=0x%x namelen=%d\n", from.sin_family, m.namelen);
        ms_next("wsarecvmsg", u);
    }
}

/* Overlapped WSARecv, ReadFile, WSARecvFrom and WSARecvMsg of `u`. */
static void ms_overlapped(void)
{
    SOCKET u = ms_u;
    OVERLAPPED ov;
    HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL);
    WSABUF wb;
    DWORD n, fl;
    WSAMSG m;
    struct sockaddr_in from;
    int r, flen, gle;
    BOOL ok;
    DWORD before;

    wb.buf = ms_buf;
    wb.len = 2;

    ms_two(&ms_ua);
    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    n = 0xdead;
    fl = 0;
    r = WSARecv(u, &wb, 1, &n, &fl, &ov, NULL);
    gle = r ? WSAGetLastError() : 0;
    ms_show("ov-wsarecv", r, gle, n, fl);
    ms_end("ov-wsarecv", u, &ov);
    ms_next("ov-wsarecv", u);

    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    n = 0xdead;
    fl = 0;
    r = WSARecv(u, &wb, 1, &n, &fl, &ov, NULL);
    gle = r ? WSAGetLastError() : 0;
    ms_two(&ms_ua);
    ms_show("ov-wsarecv-later", r, gle, n, fl);
    ms_end("ov-wsarecv-later", u, &ov);
    ms_next("ov-wsarecv-later", u);

    ms_two(&ms_ua);
    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    n = 0xdead;
    fl = 0;
    r = WSARecv(u, &wb, 1, &n, &fl, &ov, NULL);
    gle = r ? WSAGetLastError() : 0;
    ms_show("ov-wsarecv-noevent", r, gle, n, fl);
    ms_end("ov-wsarecv-noevent", u, &ov);
    ms_next("ov-wsarecv-noevent", u);

    ms_two(&ms_ua);
    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    n = 0xdead;
    fl = MSG_PEEK;
    r = WSARecv(u, &wb, 1, &n, &fl, &ov, NULL);
    gle = r ? WSAGetLastError() : 0;
    ms_show("ov-wsarecv-peek", r, gle, n, fl);
    ms_end("ov-wsarecv-peek", u, &ov);
    ms_next("ov-wsarecv-peek", u);

    ms_two(&ms_ua);
    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    wb.len = 0;
    n = 0xdead;
    fl = 0;
    r = WSARecv(u, &wb, 1, &n, &fl, &ov, NULL);
    gle = r ? WSAGetLastError() : 0;
    wb.len = 2;
    ms_show("ov-wsarecv-zero", r, gle, n, fl);
    ms_end("ov-wsarecv-zero", u, &ov);
    ms_next("ov-wsarecv-zero", u);

    ms_two(&ms_ua);
    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    n = 0xdead;
    before = d_w(u);
    ok = ReadFile((HANDLE)u, ms_buf, 2, &n, &ov);
    gle = ok ? 0 : (int)GetLastError();
    printf("ms-ov-readfile-wait before=%lu after=%lu\n", before, d_w(u));
    ms_show("ov-readfile", ok, gle, n, 0);
    ms_end("ov-readfile", u, &ov);
    ms_next("ov-readfile", u);

    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    n = 0xdead;
    ok = ReadFile((HANDLE)u, ms_buf, 2, &n, &ov);
    gle = ok ? 0 : (int)GetLastError();
    ms_two(&ms_ua);
    ms_show("ov-readfile-later", ok, gle, n, 0);
    ms_end("ov-readfile-later", u, &ov);
    ms_next("ov-readfile-later", u);

    ms_two(&ms_ua);
    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    n = 0xdead;
    ok = ReadFile((HANDLE)u, ms_buf, 2, &n, &ov);
    gle = ok ? 0 : (int)GetLastError();
    ms_show("ov-readfile-noevent", ok, gle, n, 0);
    ms_end("ov-readfile-noevent", u, &ov);
    ms_next("ov-readfile-noevent", u);

    ms_two(&ms_ua);
    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    n = 0xdead;
    fl = 0;
    memset(&from, 0x77, sizeof from);
    flen = sizeof from;
    r = WSARecvFrom(u, &wb, 1, &n, &fl, (struct sockaddr *)&from, &flen, &ov, NULL);
    gle = r ? WSAGetLastError() : 0;
    ms_show("ov-wsarecvfrom", r, gle, n, fl);
    ms_end("ov-wsarecvfrom", u, &ov);
    printf("ms-ov-wsarecvfrom-from family=0x%x len=%d\n", from.sin_family, flen);
    ms_next("ov-wsarecvfrom", u);

    if (ms_recvmsg) {
        ms_two(&ms_ua);
        ms_fill();
        ZeroMemory(&ov, sizeof ov);
        ov.hEvent = ev;
        memset(&from, 0x77, sizeof from);
        ZeroMemory(&m, sizeof m);
        m.name = (LPSOCKADDR)&from;
        m.namelen = sizeof from;
        m.lpBuffers = &wb;
        m.dwBufferCount = 1;
        n = 0xdead;
        r = ms_recvmsg(u, &m, &n, &ov, NULL);
        gle = r ? WSAGetLastError() : 0;
        ms_show("ov-wsarecvmsg", r, gle, n, m.dwFlags);
        ms_end("ov-wsarecvmsg", u, &ov);
        printf("ms-ov-wsarecvmsg-msg flags=0x%lx namelen=%d\n", (unsigned long)m.dwFlags, m.namelen);
        ms_next("ov-wsarecvmsg", u);
    }

    /* With a completion routine. */
    ms_two(&ms_ua);
    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    n = 0xdead;
    fl = 0;
    ms_rt_calls = 0;
    r = WSARecv(u, &wb, 1, &n, &fl, &ov, ms_routine);
    gle = r ? WSAGetLastError() : 0;
    ms_show("ov-routine", r, gle, n, fl);
    SleepEx(500, TRUE);
    printf("ms-ov-routine-ran calls=%d err=%lu bytes=%lu flags=0x%lx internal=0x%lx\n", ms_rt_calls, ms_rt_err, ms_rt_bytes, ms_rt_flags,
           (unsigned long)ov.Internal);
    ms_next("ov-routine", u);

    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    n = 0xdead;
    fl = 0;
    ms_rt_calls = 0;
    r = WSARecvFrom(u, &wb, 1, &n, &fl, NULL, NULL, &ov, ms_routine);
    gle = r ? WSAGetLastError() : 0;
    ms_two(&ms_ua);
    ms_show("ov-routine-from-later", r, gle, n, fl);
    SleepEx(500, TRUE);
    printf("ms-ov-routine-from-later-ran calls=%d err=%lu bytes=%lu flags=0x%lx internal=0x%lx\n", ms_rt_calls, ms_rt_err, ms_rt_bytes,
           ms_rt_flags, (unsigned long)ov.Internal);
    ms_next("ov-routine-from-later", u);
    CloseHandle(ev);
}

static void ms_port_one(const char *label, SOCKET p, struct sockaddr_in *pa, HANDLE port, int kind)
{
    OVERLAPPED ov, *got = NULL;
    WSABUF wb;
    DWORD n = 0xdead, fl = 0, pn = 0xdead;
    ULONG_PTR key = 0;
    BOOL ok;
    int r, gle;
    wb.buf = ms_buf;
    wb.len = 2;
    ms_two(pa);
    ms_fill();
    ZeroMemory(&ov, sizeof ov);
    if (kind == 0)
        r = WSARecv(p, &wb, 1, &n, &fl, &ov, NULL);
    else if (kind == 1)
        r = WSARecvFrom(p, &wb, 1, &n, &fl, NULL, NULL, &ov, NULL);
    else
        r = ReadFile((HANDLE)p, ms_buf, 2, &n, &ov) ? 0 : -1;
    gle = r ? (kind == 2 ? (int)GetLastError() : WSAGetLastError()) : 0;
    ms_show(label, r, gle, n, fl);
    ok = GetQueuedCompletionStatus(port, &pn, &key, &got, 1000);
    printf("ms-%s-port ret=%d gle=%lu n=0x%lx key=%lu ov=%s internal=0x%lx\n", label, ok, ok ? 0 : GetLastError(), (unsigned long)pn,
           (unsigned long)key, got == &ov ? "same" : got ? "other" : "none", (unsigned long)ov.Internal);
    ok = GetQueuedCompletionStatus(port, &pn, &key, &got, 0);
    printf("ms-%s-port2 ret=%d gle=%lu\n", label, ok, ok ? 0 : GetLastError());
    ms_next(label, p);
}

static void ms_ports(void)
{
    struct sockaddr_in pa;
    SOCKET p = ev_udp(&pa);
    HANDLE port = CreateIoCompletionPort((HANDLE)p, NULL, 77, 0);
    ms_port_one("port-wsarecv", p, &pa, port, 0);
    ms_port_one("port-wsarecvfrom", p, &pa, port, 1);
    ms_port_one("port-readfile", p, &pa, port, 2);
    closesocket(p);
    CloseHandle(port);
}

/* A UDP socket made without overlapped I/O: ReadFile with and without an
 * OVERLAPPED, WSARecv. */
static void ms_synchronous(void)
{
    struct sockaddr_in wa;
    SOCKET w = WSASocketA(AF_INET, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, 0);
    int len = sizeof wa, r;
    DWORD n, fl;
    OVERLAPPED ov;
    WSABUF wb;
    BOOL ok;
    HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL);
    ZeroMemory(&wa, sizeof wa);
    wa.sin_family = AF_INET;
    wa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(w, (struct sockaddr *)&wa, sizeof wa);
    getsockname(w, (struct sockaddr *)&wa, &len);

    ms_two(&wa);
    ms_fill();
    n = 0xdead;
    ok = ReadFile((HANDLE)w, ms_buf, 2, &n, NULL);
    ms_show("sync-readfile", ok, ok ? 0 : (int)GetLastError(), n, 0);
    ms_next("sync-readfile", w);

    ms_two(&wa);
    ms_fill();
    n = 0xdead;
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    ok = ReadFile((HANDLE)w, ms_buf, 2, &n, &ov);
    ms_show("sync-readfile-ov", ok, ok ? 0 : (int)GetLastError(), n, 0);
    printf("ms-sync-readfile-ov-end event=%lu internal=0x%lx high=%lu\n", WaitForSingleObject(ev, 0), (unsigned long)ov.Internal,
           (unsigned long)ov.InternalHigh);
    ms_next("sync-readfile-ov", w);

    ms_two(&wa);
    ms_fill();
    n = 0xdead;
    fl = 0;
    wb.buf = ms_buf;
    wb.len = 2;
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    r = WSARecv(w, &wb, 1, &n, &fl, &ov, NULL);
    ms_show("sync-wsarecv-ov", r, r ? WSAGetLastError() : 0, n, fl);
    printf("ms-sync-wsarecv-ov-end event=%lu internal=0x%lx high=%lu\n", WaitForSingleObject(ev, 0), (unsigned long)ov.Internal,
           (unsigned long)ov.InternalHigh);
    ms_next("sync-wsarecv-ov", w);
    closesocket(w);
    CloseHandle(ev);
}

/* Sets `s`'s file object: a ReadFile without an hEvent done in the call
 * (dup1553's readfile-noevent). */
static void ms_wf_set(SOCKET s, SOCKET a)
{
    OVERLAPPED ov;
    char buf[64];
    DWORD n;
    send(a, "rn", 2, 0);
    Sleep(100);
    ZeroMemory(&ov, sizeof ov);
    ReadFile((HANDLE)s, buf, sizeof buf, &n, &ov);
}

/* Unsets it: a WSARecv with an hEvent that pends, cancelled. */
static void ms_wf_unset(SOCKET s, HANDLE ev)
{
    static OVERLAPPED ov;
    static char buf[64];
    WSABUF wb;
    DWORD n, fl = 0;
    wb.buf = buf;
    wb.len = sizeof buf;
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    WSARecv(s, &wb, 1, &n, &fl, &ov, NULL);
    CancelIoEx((HANDLE)s, &ov);
    WaitForSingleObject(ev, 1000);
    ResetEvent(ev);
}

static void ms_wf_step(const char *label, SOCKET s, HANDLE ev, int wsasend)
{
    OVERLAPPED ov;
    DWORD before = d_w(s), n = 0xdead;
    WSABUF wb;
    int r, gle;
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = ev;
    if (wsasend) {
        wb.buf = (char *)"ws";
        wb.len = 2;
        r = WSASend(s, &wb, 1, &n, 0, &ov, NULL);
        gle = r ? WSAGetLastError() : 0;
    } else {
        r = WriteFile((HANDLE)s, "wf", 2, &n, &ov);
        gle = r ? 0 : (int)GetLastError();
    }
    printf("ms-wf-%s before=%lu ret=%d gle=%d after=%lu n=%lu internal=0x%lx high=%lu\n", label, before, r, gle, d_w(s), (unsigned long)n,
           (unsigned long)ov.Internal, (unsigned long)ov.InternalHigh);
    if (ev)
        ResetEvent(ev);
}

/* WriteFile of SD_BIG (done in the call, as sd1620's WSASend was), then
 * one of 1 MB that pends, the peer reading all 300 ms later. */
static void ms_wf_pending(const char *label, HANDLE ev, int with_event, int wsasend)
{
    SOCKET l, s, a;
    OVERLAPPED ov1, ov2;
    DWORD n1 = 0xdead, n2 = 0xdead, b1, a1, b2, a2;
    char *second = (char *)HeapAlloc(GetProcessHeap(), 0, 1024 * 1024);
    struct sd_reader rd;
    HANDLE t;
    WSABUF wb;
    int r1, g1, r2, g2;
    ULONGLONG start;
    sd_pair(&l, &s, &a);
    sd_fill(sd_big, 0, SD_BIG);
    sd_fill(second, SD_BIG, 1024 * 1024);
    ms_wf_set(s, a);
    ZeroMemory(&ov1, sizeof ov1);
    ZeroMemory(&ov2, sizeof ov2);
    ov1.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    ov2.hEvent = with_event ? ev : NULL;
    b1 = d_w(s);
    r1 = WriteFile((HANDLE)s, sd_big, SD_BIG, &n1, &ov1);
    g1 = r1 ? 0 : (int)GetLastError();
    a1 = d_w(s);
    b2 = a1;
    if (wsasend) {
        wb.buf = second;
        wb.len = 1024 * 1024;
        r2 = WSASend(s, &wb, 1, &n2, 0, &ov2, NULL);
        g2 = r2 ? WSAGetLastError() : 0;
    } else {
        r2 = WriteFile((HANDLE)s, second, 1024 * 1024, &n2, &ov2);
        g2 = r2 ? 0 : (int)GetLastError();
    }
    a2 = d_w(s);
    printf("ms-wf-%s first before=%lu ret=%d gle=%d after=%lu n=%s second before=%lu ret=%d gle=%d after=%lu internal=0x%lx\n", label, b1, r1, g1,
           a1, n1 == SD_BIG ? "all" : n1 == 0xdead ? "left" : "other", b2, r2, g2, a2, (unsigned long)ov2.Internal);
    Sleep(300);
    printf("ms-wf-%s-later wait=%lu internal=0x%lx\n", label, d_w(s), (unsigned long)ov2.Internal);
    t = sd_reader_start(&rd, a, 0, (ULONGLONG)SD_BIG + 1024 * 1024, 0);
    start = GetTickCount64();
    while (ov2.Internal == STATUS_PENDING && GetTickCount64() - start < 20000)
        Sleep(10);
    Sleep(100);
    printf("ms-wf-%s-ended wait=%lu internal=0x%lx high=%s event=%lu\n", label, d_w(s), (unsigned long)ov2.Internal,
           ov2.InternalHigh == 1024 * 1024 ? "all" : "other", with_event ? WaitForSingleObject(ev, 0) : 999);
    if (with_event)
        ResetEvent(ev);
    sd_reader_line("ms-wf-read", t, &rd);
    CloseHandle(ov1.hEvent);
    HeapFree(GetProcessHeap(), 0, second);
    sd_close(l, s, a);
}

static void ms_writefile(void)
{
    SOCKET l, s, a;
    HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL);
    sd_pair(&l, &s, &a);
    printf("ms-wf-fresh wait=%lu\n", d_w(s));
    ms_wf_set(s, a);
    ms_wf_step("event-done-set", s, ev, 0);
    ms_wf_set(s, a);
    ms_wf_step("noevent-done-set", s, NULL, 0);
    ms_wf_unset(s, ev);
    ms_wf_step("event-done-unset", s, ev, 0);
    ms_wf_unset(s, ev);
    ms_wf_step("noevent-done-unset", s, NULL, 0);
    ms_wf_unset(s, ev);
    ms_wf_step("wsasend-noevent-done-unset", s, NULL, 1);
    sd_close(l, s, a);
    ms_wf_pending("pend-event", ev, 1, 0);
    ms_wf_pending("pend-noevent", ev, 0, 0);
    ms_wf_pending("wsasend-pend-noevent", ev, 0, 1);
    CloseHandle(ev);
}

static DWORD WINAPI ms_watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(180000);
    printf("ms-watchdog\n");
    ExitProcess(8);
    return 0;
}

static void ms1665(void)
{
    WSADATA wsa;
    struct sockaddr_in va;
    GUID g = WSAID_WSARECVMSG;
    DWORD got = 0;
    CloseHandle(CreateThread(NULL, 0, ms_watchdog, NULL, 0, NULL));
    WSAStartup(MAKEWORD(2, 2), &wsa);
    if (!sd_big)
        sd_big = (char *)VirtualAlloc(NULL, SD_BIG, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    ms_u = ev_udp(&ms_ua);
    ms_v = ev_udp(&va);
    if (WSAIoctl(ms_u, SIO_GET_EXTENSION_FUNCTION_POINTER, &g, sizeof g, &ms_recvmsg, sizeof ms_recvmsg, &got, NULL, NULL))
        ms_recvmsg = NULL;
    printf("ms-start recvmsg=%d\n", ms_recvmsg != NULL);
    ms_calls();
    ms_overlapped();
    ms_ports();
    ms_synchronous();
    closesocket(ms_u);
    closesocket(ms_v);
    ms_writefile();
    printf("ms-done\n");
}

/* Round ra1575 (#1575, #1546, #1549): which binds of a port in use
 * succeed (SO_REUSEADDR, SO_EXCLUSIVEADDRUSE, none; wildcard, 127.0.0.1
 * and 127.0.0.2; a socket only bound, listening, connected, accepted, in
 * TIME_WAIT; another process), the options themselves, a bound connect
 * whose pair is in TIME_WAIT; an unconnected and a connected UDP socket
 * after a datagram to a closed port (recvfrom, select, WSAPoll, events,
 * SIO_UDP_CONNRESET); connect and ConnectEx to an address that drops SYNs
 * and to addresses with no route. `bind1246 ra1575` runs it alone.
 *
 * Lines "ra-...": the case, then ret= gle= of each call (gle 0: it
 * succeeded). */
#include <ws2tcpip.h>
#ifndef SIO_UDP_CONNRESET
#define SIO_UDP_CONNRESET _WSAIOW(IOC_VENDOR, 12)
#endif
#ifndef TCP_MAXRT
#define TCP_MAXRT 5
#endif

static const char *ra_opts[3] = {"none", "reuse", "excl"};
static const char *ra_addrs[3] = {"any", "lo", "lo2"};
static SOCKET ra_l, ra_l2;
static LPFN_CONNECTEX ra_cx;

static ULONG ra_ip(int a)
{
    return a == 0 ? INADDR_ANY : a == 1 ? 0x7F000001 : 0x7F000002;
}

static void ra_opt(SOCKET s, int opt)
{
    BOOL one = TRUE;
    if (opt == 1)
        setsockopt(s, SOL_SOCKET, SO_REUSEADDR, (char *)&one, sizeof one);
    if (opt == 2)
        setsockopt(s, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (char *)&one, sizeof one);
}

static SOCKET ra_socket(int type, int opt)
{
    SOCKET s = WSASocketA(AF_INET, type, 0, NULL, 0, WSA_FLAG_OVERLAPPED);
    ra_opt(s, opt);
    return s;
}

static struct sockaddr_in ra_sa(int addr, USHORT port)
{
    struct sockaddr_in sa;
    ZeroMemory(&sa, sizeof sa);
    sa.sin_family = AF_INET;
    sa.sin_addr.s_addr = htonl(ra_ip(addr));
    sa.sin_port = htons(port);
    return sa;
}

/* 0, or the error. */
static int ra_bind(SOCKET s, int addr, USHORT port)
{
    struct sockaddr_in sa = ra_sa(addr, port);
    return bind(s, (struct sockaddr *)&sa, sizeof sa) ? WSAGetLastError() : 0;
}

static int ra_connect(SOCKET s, USHORT port)
{
    struct sockaddr_in sa = ra_sa(1, port);
    return connect(s, (struct sockaddr *)&sa, sizeof sa) ? WSAGetLastError() : 0;
}

static int ra_listen(SOCKET s)
{
    return listen(s, SOMAXCONN) ? WSAGetLastError() : 0;
}

static USHORT ra_port(SOCKET s)
{
    struct sockaddr_in sa;
    int len = sizeof sa;
    ZeroMemory(&sa, sizeof sa);
    getsockname(s, (struct sockaddr *)&sa, &len);
    return ntohs(sa.sin_port);
}

static int ra_ready(SOCKET s, int ms)
{
    fd_set r;
    struct timeval tv;
    FD_ZERO(&r);
    FD_SET(s, &r);
    tv.tv_sec = ms / 1000;
    tv.tv_usec = (ms % 1000) * 1000;
    return select(0, &r, NULL, NULL, &tv) == 1;
}

/* Close every connection waiting on a listener. */
static void ra_drain(SOCKET l)
{
    while (ra_ready(l, 0)) {
        SOCKET a = accept(l, NULL, NULL);
        if (a == INVALID_SOCKET)
            break;
        closesocket(a);
    }
}

static SOCKET ra_accept(SOCKET l)
{
    return ra_ready(l, 2000) ? accept(l, NULL, NULL) : INVALID_SOCKET;
}

/* Which of two listeners on one port takes a connection. */
static const char *ra_which_accepts(SOCKET one, SOCKET two, USHORT port)
{
    SOCKET c = socket(AF_INET, SOCK_STREAM, 0);
    int e = ra_connect(c, port);
    int r1, r2;
    Sleep(100);
    r1 = ra_ready(one, 200);
    r2 = ra_ready(two, 200);
    ra_drain(one);
    ra_drain(two);
    closesocket(c);
    return e ? "refused" : r1 && r2 ? "both" : r1 ? "first" : r2 ? "second" : "none";
}

/* Which of two UDP sockets on one port gets a datagram to 127.0.0.1. */
static const char *ra_which_gets(SOCKET one, SOCKET two, USHORT port)
{
    SOCKET c = socket(AF_INET, SOCK_DGRAM, 0);
    struct sockaddr_in to = ra_sa(1, port);
    char buf[8];
    int r1, r2;
    sendto(c, "u", 1, 0, (struct sockaddr *)&to, sizeof to);
    Sleep(100);
    r1 = ra_ready(one, 100);
    r2 = ra_ready(two, 100);
    if (r1)
        recv(one, buf, sizeof buf, 0);
    if (r2)
        recv(two, buf, sizeof buf, 0);
    closesocket(c);
    return r1 && r2 ? "both" : r1 ? "first" : r2 ? "second" : "none";
}

/* A socket bound and listening, connected, accepted or in TIME_WAIT on a
 * port; the first socket and the port. `state`: 0 bound, 1 listening,
 * 2 udp, 3 connected (bound to any first), 4 accepted (listener closed),
 * 5 TIME_WAIT of the connecting side, 6 TIME_WAIT of the accepted side. */
static SOCKET ra_first(int state, int opt, int addr, USHORT *port, SOCKET *extra)
{
    SOCKET s, c, a;
    char b[4];
    *extra = INVALID_SOCKET;
    if (state == 2) {
        s = ra_socket(SOCK_DGRAM, opt);
        ra_bind(s, addr, 0);
        *port = ra_port(s);
        return s;
    }
    s = ra_socket(SOCK_STREAM, opt);
    ra_bind(s, addr, 0);
    *port = ra_port(s);
    if (state == 0)
        return s;
    if (state == 1) {
        ra_listen(s);
        return s;
    }
    if (state == 3 || state == 5) {
        ra_connect(s, ra_port(ra_l));
        a = ra_accept(ra_l);
        if (state == 3) {
            *extra = a;
            return s;
        }
        shutdown(s, SD_SEND);
        recv(a, b, sizeof b, 0);
        closesocket(a);
        recv(s, b, sizeof b, 0);
        closesocket(s);
        Sleep(50);
        return INVALID_SOCKET;
    }
    ra_listen(s);
    c = socket(AF_INET, SOCK_STREAM, 0);
    ra_connect(c, *port);
    a = ra_accept(s);
    closesocket(s);
    if (state == 4) {
        *extra = c;
        return a;
    }
    shutdown(a, SD_SEND);
    recv(c, b, sizeof b, 0);
    closesocket(c);
    recv(a, b, sizeof b, 0);
    closesocket(a);
    Sleep(50);
    return INVALID_SOCKET;
}

static const char *ra_states[7] = {"tcp-bound", "tcp-listen", "udp", "tcp-conn", "tcp-accepted", "tcp-timewait", "tcp-timewait-accepted"};

static void ra_case(int state, int o1, int a1, int o2, int a2)
{
    USHORT port;
    SOCKET extra, first = ra_first(state, o1, a1, &port, &extra);
    SOCKET second = ra_socket(state == 2 ? SOCK_DGRAM : SOCK_STREAM, o2);
    int e = ra_bind(second, a2, port);
    printf("ra-bind %s %s/%s %s/%s ret=%d", ra_states[state], ra_opts[o1], ra_addrs[a1], ra_opts[o2], ra_addrs[a2], e);
    if (!e && state == 0) {
        int l2 = ra_listen(second), l1 = ra_listen(first);
        printf(" listen2=%d listen1=%d", l2, l1);
        if (!l1 && !l2 && a2 != 2)
            printf(" accepts=%s", ra_which_accepts(first, second, port));
    }
    if (!e && state == 1) {
        int l2 = ra_listen(second);
        printf(" listen2=%d", l2);
        if (!l2 && a2 != 2)
            printf(" accepts=%s", ra_which_accepts(first, second, port));
    }
    if (!e && state == 2 && a2 != 2)
        printf(" gets=%s", ra_which_gets(first, second, port));
    if (!e && state >= 3) {
        /* Connect from the port: to the peer of the connection (or of the
         * one in TIME_WAIT) and to another. */
        int same, other;
        SOCKET third;
        if (state == 3 || state == 5) {
            same = ra_connect(second, ra_port(ra_l));
            closesocket(second);
            third = ra_socket(SOCK_STREAM, o2);
            other = ra_bind(third, a2, port);
            if (!other)
                other = ra_connect(third, ra_port(ra_l2));
            closesocket(third);
            printf(" same=%d other=%d", same, other);
        } else {
            other = ra_connect(second, ra_port(ra_l2));
            printf(" other=%d", other);
        }
        second = INVALID_SOCKET;
    }
    printf("\n");
    ra_drain(ra_l);
    ra_drain(ra_l2);
    if (second != INVALID_SOCKET)
        closesocket(second);
    if (first != INVALID_SOCKET)
        closesocket(first);
    if (extra != INVALID_SOCKET)
        closesocket(extra);
}

/* setsockopt and getsockopt of the two options. */
static void ra_get(SOCKET s, const char *label)
{
    int r, len, v;
    v = 0x55555555;
    len = sizeof v;
    r = getsockopt(s, SOL_SOCKET, SO_REUSEADDR, (char *)&v, &len);
    printf(" %s-reuse=%d/%d/0x%x/%d", label, r, r ? WSAGetLastError() : 0, v, len);
    v = 0x55555555;
    len = sizeof v;
    r = getsockopt(s, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (char *)&v, &len);
    printf(" %s-excl=%d/%d/0x%x/%d", label, r, r ? WSAGetLastError() : 0, v, len);
}

static int ra_set(SOCKET s, int option, int value, int len)
{
    return setsockopt(s, SOL_SOCKET, option, (char *)&value, len) ? WSAGetLastError() : 0;
}

static void ra_options(void)
{
    SOCKET s;
    int r1, r2, r3, len;
    char c;
    int types[2] = {SOCK_STREAM, SOCK_DGRAM};
    int t;
    for (t = 0; t < 2; t++) {
        const char *k = t ? "udp" : "tcp";
        s = socket(AF_INET, types[t], 0);
        printf("ra-opt %s fresh", k);
        ra_get(s, "get");
        printf("\n");
        r1 = ra_set(s, SO_REUSEADDR, 1, 4);
        r2 = ra_set(s, SO_EXCLUSIVEADDRUSE, 1, 4);
        printf("ra-opt %s reuse-then-excl set1=%d set2=%d", k, r1, r2);
        ra_get(s, "get");
        printf("\n");
        closesocket(s);
        s = socket(AF_INET, types[t], 0);
        r1 = ra_set(s, SO_EXCLUSIVEADDRUSE, 1, 4);
        r2 = ra_set(s, SO_REUSEADDR, 1, 4);
        printf("ra-opt %s excl-then-reuse set1=%d set2=%d", k, r1, r2);
        ra_get(s, "get");
        printf("\n");
        closesocket(s);
        s = socket(AF_INET, types[t], 0);
        r1 = ra_set(s, SO_REUSEADDR, 1, 4);
        r2 = ra_set(s, SO_REUSEADDR, 0, 4);
        r3 = ra_set(s, SO_EXCLUSIVEADDRUSE, 1, 4);
        printf("ra-opt %s reuse-off-then-excl set1=%d set2=%d set3=%d", k, r1, r2, r3);
        ra_get(s, "get");
        printf("\n");
        closesocket(s);
        s = socket(AF_INET, types[t], 0);
        r1 = ra_set(s, SO_EXCLUSIVEADDRUSE, 1, 4);
        r2 = ra_set(s, SO_EXCLUSIVEADDRUSE, 0, 4);
        r3 = ra_set(s, SO_REUSEADDR, 1, 4);
        printf("ra-opt %s excl-off-then-reuse set1=%d set2=%d set3=%d", k, r1, r2, r3);
        ra_get(s, "get");
        printf("\n");
        closesocket(s);
        s = socket(AF_INET, types[t], 0);
        r1 = ra_set(s, SO_REUSEADDR, 2, 4);
        printf("ra-opt %s reuse-two set=%d", k, r1);
        ra_get(s, "get");
        printf("\n");
        c = 1;
        r1 = setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &c, 1) ? WSAGetLastError() : 0;
        r2 = ra_set(s, SO_REUSEADDR, 1, 0);
        r3 = setsockopt(s, SOL_SOCKET, SO_REUSEADDR, NULL, 4) ? WSAGetLastError() : 0;
        printf("ra-opt %s lengths one=%d zero=%d null=%d", k, r1, r2, r3);
        ra_get(s, "get");
        len = 1;
        c = 0x55;
        r1 = getsockopt(s, SOL_SOCKET, SO_REUSEADDR, &c, &len);
        printf(" get-one=%d/%d/0x%x/%d\n", r1, r1 ? WSAGetLastError() : 0, (unsigned char)c, len);
        closesocket(s);
        s = socket(AF_INET, types[t], 0);
        ra_bind(s, 1, 0);
        r1 = ra_set(s, SO_REUSEADDR, 1, 4);
        r2 = ra_set(s, SO_EXCLUSIVEADDRUSE, 1, 4);
        printf("ra-opt %s after-bind reuse=%d excl=%d", k, r1, r2);
        ra_get(s, "get");
        printf("\n");
        closesocket(s);
        if (!t) {
            s = socket(AF_INET, SOCK_STREAM, 0);
            ra_bind(s, 1, 0);
            ra_listen(s);
            r1 = ra_set(s, SO_REUSEADDR, 1, 4);
            r2 = ra_set(s, SO_EXCLUSIVEADDRUSE, 1, 4);
            printf("ra-opt tcp after-listen reuse=%d excl=%d\n", r1, r2);
            closesocket(s);
            s = socket(AF_INET, SOCK_STREAM, 0);
            ra_connect(s, ra_port(ra_l));
            r1 = ra_set(s, SO_REUSEADDR, 1, 4);
            r2 = ra_set(s, SO_EXCLUSIVEADDRUSE, 1, 4);
            printf("ra-opt tcp after-connect reuse=%d excl=%d\n", r1, r2);
            closesocket(s);
            ra_drain(ra_l);
        }
    }
}

/* Child: bind a socket (type, option, address, port); the error is the
 * exit code. */
static int ra_child(int argc, char **argv)
{
    WSADATA wsa;
    SOCKET s;
    if (argc < 6)
        return 1;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    s = ra_socket(atoi(argv[2]), atoi(argv[3]));
    return ra_bind(s, atoi(argv[4]), (USHORT)atoi(argv[5]));
}

static void ra_other_process(void)
{
    char path[MAX_PATH], cmd[MAX_PATH + 64];
    int state, o1, a1, o2, a2;
    GetModuleFileNameA(NULL, path, MAX_PATH);
    for (state = 0; state < 3; state++)
        for (o1 = 0; o1 < 3; o1++)
            for (a1 = 0; a1 < 2; a1++)
                for (o2 = 0; o2 < 3; o2++)
                    for (a2 = 0; a2 < 2; a2++) {
                        USHORT port;
                        SOCKET extra, first = ra_first(state, o1, a1, &port, &extra);
                        STARTUPINFOA si;
                        PROCESS_INFORMATION pi;
                        DWORD code = 0xdead;
                        sprintf(cmd, "\"%s\" ra-child %d %d %d %u", path, state == 2 ? SOCK_DGRAM : SOCK_STREAM, o2, a2, port);
                        ZeroMemory(&si, sizeof si);
                        si.cb = sizeof si;
                        if (CreateProcessA(NULL, cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
                            WaitForSingleObject(pi.hProcess, 10000);
                            GetExitCodeProcess(pi.hProcess, &code);
                            CloseHandle(pi.hProcess);
                            CloseHandle(pi.hThread);
                        }
                        printf("ra-child %s %s/%s %s/%s ret=%lu\n", ra_states[state], ra_opts[o1], ra_addrs[a1], ra_opts[o2], ra_addrs[a2], code);
                        closesocket(first);
                    }
}

/* A bound socket's ConnectEx from a port whose connection to the same
 * peer is in TIME_WAIT. */
static void ra_tw_connectex(void)
{
    int o1, o2;
    for (o1 = 0; o1 < 2; o1++)
        for (o2 = 0; o2 < 3; o2++) {
            USHORT port;
            SOCKET extra, n;
            WSAOVERLAPPED ov;
            struct sockaddr_in to = ra_sa(1, ra_port(ra_l));
            DWORD sent = 0, n2 = 0, flags = 0;
            BOOL r;
            int e, g, w;
            ra_first(5, o1, 0, &port, &extra);
            n = ra_socket(SOCK_STREAM, o2);
            e = ra_bind(n, 0, port);
            printf("ra-tw-connectex %s %s bind=%d", ra_opts[o1], ra_opts[o2], e);
            if (!e) {
                ZeroMemory(&ov, sizeof ov);
                ov.hEvent = WSACreateEvent();
                r = ra_cx(n, (struct sockaddr *)&to, sizeof to, NULL, 0, &sent, &ov);
                g = r ? 0 : WSAGetLastError();
                WaitForSingleObject(ov.hEvent, 5000);
                w = WSAGetOverlappedResult(n, &ov, &n2, FALSE, &flags);
                printf(" ret=%d gle=%d internal=0x%lx result=%d/%d", r, g, (unsigned long)ov.Internal, w, w ? 0 : WSAGetLastError());
                WSACloseEvent(ov.hEvent);
            }
            printf("\n");
            closesocket(n);
            ra_drain(ra_l);
        }
}

/* UDP: a datagram to a closed port. */
static struct sockaddr_in ra_nobody;

static void ra_make_nobody(void)
{
    SOCKET x = socket(AF_INET, SOCK_DGRAM, 0);
    ra_bind(x, 1, 0);
    ra_nobody = ra_sa(1, ra_port(x));
    closesocket(x);
}

static SOCKET ra_udp(int nonblocking)
{
    SOCKET u = socket(AF_INET, SOCK_DGRAM, 0);
    u_long nb = (u_long)nonblocking;
    ra_bind(u, 1, 0);
    ioctlsocket(u, FIONBIO, &nb);
    return u;
}

static void ra_to_nobody(SOCKET u)
{
    sendto(u, "x", 1, 0, (struct sockaddr *)&ra_nobody, sizeof ra_nobody);
}

static void ra_from(SOCKET v, SOCKET u, const char *text)
{
    struct sockaddr_in to = ra_sa(1, ra_port(u));
    sendto(v, text, (int)strlen(text), 0, (struct sockaddr *)&to, sizeof to);
}

/* recvfrom: what it returns, the error, the text, whose address. */
static void ra_recvfrom(SOCKET u, SOCKET v, int flags)
{
    struct sockaddr_in from;
    char buf[16];
    int len = sizeof from, r;
    memset(&from, 0xcc, sizeof from);
    r = recvfrom(u, buf, sizeof buf, flags, (struct sockaddr *)&from, &len);
    printf(" recvfrom=%d/%d", r, r < 0 ? WSAGetLastError() : 0);
    if (r >= 0)
        printf("/%.*s", r, buf);
    printf("/from=%s/%d", from.sin_family == 0xcccc ? "untouched" : from.sin_port == ra_nobody.sin_port ? "nobody"
           : v != INVALID_SOCKET && ntohs(from.sin_port) == ra_port(v) ? "peer" : "other", len);
}

static void ra_udp_state(SOCKET u)
{
    int err = 0x5555, len = sizeof err, r;
    u_long n = 0xdead;
    fd_set rd, ex;
    struct timeval tv = {0, 0};
    WSAPOLLFD p;
    r = getsockopt(u, SOL_SOCKET, SO_ERROR, (char *)&err, &len);
    printf(" soerror=%d/%d", r, err);
    ioctlsocket(u, FIONREAD, &n);
    printf(" fionread=%lu", n);
    FD_ZERO(&rd);
    FD_ZERO(&ex);
    FD_SET(u, &rd);
    FD_SET(u, &ex);
    r = select(0, &rd, NULL, &ex, &tv);
    printf(" select=%d/%d/%d", r, FD_ISSET(u, &rd) != 0, FD_ISSET(u, &ex) != 0);
    p.fd = u;
    p.events = POLLRDNORM;
    p.revents = 0;
    r = WSAPoll(&p, 1, 0);
    printf(" poll=%d/0x%x", r, p.revents);
}

static int ra_connreset(SOCKET u, BOOL on)
{
    DWORD got = 0xdead;
    return WSAIoctl(u, SIO_UDP_CONNRESET, &on, sizeof on, NULL, 0, &got, NULL, NULL) ? WSAGetLastError() : 0;
}

struct ra_blocked {
    SOCKET u;
    int ret, gle;
    DWORD ms;
};

static DWORD WINAPI ra_blocked_main(LPVOID p)
{
    struct ra_blocked *b = (struct ra_blocked *)p;
    char buf[16];
    DWORD t0 = GetTickCount();
    b->ret = recvfrom(b->u, buf, sizeof buf, 0, NULL, NULL);
    b->gle = b->ret < 0 ? WSAGetLastError() : 0;
    b->ms = GetTickCount() - t0;
    return 0;
}

static void ra_udp_cases(void)
{
    SOCKET u, v = ra_udp(0);
    int i, r;
    ra_make_nobody();

    u = ra_udp(1);
    ra_to_nobody(u);
    Sleep(200);
    printf("ra-udp unconnected");
    ra_udp_state(u);
    ra_recvfrom(u, v, 0);
    ra_udp_state(u);
    ra_recvfrom(u, v, 0);
    printf("\n");
    closesocket(u);

    u = ra_udp(1);
    ra_to_nobody(u);
    ra_to_nobody(u);
    Sleep(200);
    printf("ra-udp two-sends");
    for (i = 0; i < 3; i++)
        ra_recvfrom(u, v, 0);
    printf("\n");
    closesocket(u);

    u = ra_udp(1);
    ra_to_nobody(u);
    Sleep(200);
    ra_from(v, u, "d1");
    Sleep(100);
    printf("ra-udp reset-then-data");
    for (i = 0; i < 3; i++)
        ra_recvfrom(u, v, 0);
    printf("\n");
    closesocket(u);

    u = ra_udp(1);
    ra_from(v, u, "d1");
    Sleep(100);
    ra_to_nobody(u);
    Sleep(200);
    printf("ra-udp data-then-reset");
    ra_udp_state(u);
    for (i = 0; i < 3; i++)
        ra_recvfrom(u, v, 0);
    printf("\n");
    closesocket(u);

    u = ra_udp(1);
    ra_to_nobody(u);
    Sleep(200);
    printf("ra-udp peek");
    ra_recvfrom(u, v, MSG_PEEK);
    ra_recvfrom(u, v, 0);
    ra_recvfrom(u, v, 0);
    printf("\n");
    closesocket(u);

    u = ra_udp(1);
    ra_to_nobody(u);
    Sleep(200);
    {
        struct sockaddr_in to = ra_sa(1, ra_port(v));
        int s1 = sendto(u, "s", 1, 0, (struct sockaddr *)&to, sizeof to);
        int g1 = s1 < 0 ? WSAGetLastError() : 0;
        int s2 = sendto(u, "x", 1, 0, (struct sockaddr *)&ra_nobody, sizeof ra_nobody);
        int g2 = s2 < 0 ? WSAGetLastError() : 0;
        printf("ra-udp sendto-after sendto=%d/%d sendto-nobody=%d/%d", s1, g1, s2, g2);
        Sleep(200);
        for (i = 0; i < 3; i++)
            ra_recvfrom(u, v, 0);
        printf("\n");
        while (ra_ready(v, 0))
            recv(v, (char *)&to, sizeof to, 0);
    }
    closesocket(u);

    u = ra_udp(1);
    ra_to_nobody(u);
    Sleep(200);
    {
        char buf[16];
        r = recv(u, buf, sizeof buf, 0);
        printf("ra-udp recv recv=%d/%d", r, r < 0 ? WSAGetLastError() : 0);
        ra_to_nobody(u);
        Sleep(200);
        {
            WSABUF b;
            DWORD got = 0xdead, flags = 0;
            b.buf = buf;
            b.len = sizeof buf;
            r = WSARecvFrom(u, &b, 1, &got, &flags, NULL, NULL, NULL, NULL);
            printf(" wsarecvfrom=%d/%d/%lu", r, r ? WSAGetLastError() : 0, got);
        }
        printf("\n");
    }
    closesocket(u);

    /* Blocking: the reset there before, and one that comes while the
     * receive waits. */
    u = ra_udp(0);
    {
        DWORD ms = 2000, t0;
        char buf[16];
        setsockopt(u, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
        ra_to_nobody(u);
        Sleep(200);
        t0 = GetTickCount();
        r = recvfrom(u, buf, sizeof buf, 0, NULL, NULL);
        printf("ra-udp blocking-ready recvfrom=%d/%d t=%s\n", r, r < 0 ? WSAGetLastError() : 0, GetTickCount() - t0 < 1000 ? "fast" : "slow");
    }
    closesocket(u);
    u = ra_udp(0);
    {
        DWORD ms = 3000;
        struct ra_blocked b;
        HANDLE t;
        setsockopt(u, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
        b.u = u;
        t = CreateThread(NULL, 0, ra_blocked_main, &b, 0, NULL);
        Sleep(300);
        ra_to_nobody(u);
        WaitForSingleObject(t, 6000);
        CloseHandle(t);
        printf("ra-udp blocking-waiting recvfrom=%d/%d t=%s\n", b.ret, b.gle, b.ms < 2500 ? "fast" : "slow");
    }
    closesocket(u);

    /* WSAEventSelect. */
    u = ra_udp(1);
    {
        WSAEVENT e = WSACreateEvent();
        WSANETWORKEVENTS ne;
        WSAEventSelect(u, e, FD_READ | FD_WRITE);
        WSAEnumNetworkEvents(u, e, &ne);
        ra_to_nobody(u);
        Sleep(200);
        printf("ra-udp events signalled=%d", WaitForSingleObject(e, 0) == WAIT_OBJECT_0);
        memset(&ne, 0, sizeof ne);
        r = WSAEnumNetworkEvents(u, e, &ne);
        printf(" enum=%d/0x%lx/%d", r, (unsigned long)ne.lNetworkEvents, ne.iErrorCode[FD_READ_BIT]);
        ra_recvfrom(u, v, 0);
        memset(&ne, 0, sizeof ne);
        r = WSAEnumNetworkEvents(u, e, &ne);
        printf(" enum=%d/0x%lx/%d\n", r, (unsigned long)ne.lNetworkEvents, ne.iErrorCode[FD_READ_BIT]);
        WSAEventSelect(u, NULL, 0);
        WSACloseEvent(e);
    }
    closesocket(u);

    /* SIO_UDP_CONNRESET. */
    u = ra_udp(1);
    r = ra_connreset(u, FALSE);
    ra_to_nobody(u);
    Sleep(200);
    printf("ra-udp connreset-off ioctl=%d", r);
    ra_udp_state(u);
    ra_recvfrom(u, v, 0);
    r = ra_connreset(u, TRUE);
    printf(" on=%d", r);
    ra_recvfrom(u, v, 0);
    ra_to_nobody(u);
    Sleep(200);
    ra_recvfrom(u, v, 0);
    printf("\n");
    closesocket(u);

    /* Turned off after the reset came. */
    u = ra_udp(1);
    ra_to_nobody(u);
    Sleep(200);
    r = ra_connreset(u, FALSE);
    printf("ra-udp connreset-off-late ioctl=%d", r);
    ra_recvfrom(u, v, 0);
    printf("\n");
    closesocket(u);

    /* Its arguments. */
    u = ra_udp(1);
    {
        BOOL off = FALSE, two = 2;
        DWORD got;
        char out[8];
        SOCKET t = socket(AF_INET, SOCK_STREAM, 0);
        printf("ra-udp connreset-args");
        got = 0xdead;
        r = WSAIoctl(u, SIO_UDP_CONNRESET, NULL, 4, NULL, 0, &got, NULL, NULL);
        printf(" null=%d/%d/%lx", r, r ? WSAGetLastError() : 0, got);
        got = 0xdead;
        r = WSAIoctl(u, SIO_UDP_CONNRESET, &off, 0, NULL, 0, &got, NULL, NULL);
        printf(" len0=%d/%d/%lx", r, r ? WSAGetLastError() : 0, got);
        got = 0xdead;
        r = WSAIoctl(u, SIO_UDP_CONNRESET, &off, 1, NULL, 0, &got, NULL, NULL);
        printf(" len1=%d/%d/%lx", r, r ? WSAGetLastError() : 0, got);
        got = 0xdead;
        r = WSAIoctl(u, SIO_UDP_CONNRESET, &off, 8, NULL, 0, &got, NULL, NULL);
        printf(" len8=%d/%d/%lx", r, r ? WSAGetLastError() : 0, got);
        got = 0xdead;
        r = WSAIoctl(u, SIO_UDP_CONNRESET, &off, 4, out, sizeof out, &got, NULL, NULL);
        printf(" out=%d/%d/%lx", r, r ? WSAGetLastError() : 0, got);
        got = 0xdead;
        r = WSAIoctl(u, SIO_UDP_CONNRESET, &two, 4, NULL, 0, &got, NULL, NULL);
        printf(" two=%d/%d/%lx", r, r ? WSAGetLastError() : 0, got);
        ra_to_nobody(u);
        Sleep(200);
        ra_recvfrom(u, v, 0);
        got = 0xdead;
        r = WSAIoctl(t, SIO_UDP_CONNRESET, &off, 4, NULL, 0, &got, NULL, NULL);
        printf(" tcp=%d/%d/%lx", r, r ? WSAGetLastError() : 0, got);
        got = 0xdead;
        r = WSAIoctl(u, SIO_UDP_CONNRESET, NULL, 0, NULL, 0, &got, NULL, NULL);
        printf(" none=%d/%d/%lx\n", r, r ? WSAGetLastError() : 0, got);
        closesocket(t);
    }
    closesocket(u);

    /* Connected. */
    {
        int c;
        for (c = 0; c < 2; c++) {
            char buf[16];
            int s1, s2;
            u = ra_udp(1);
            if (c)
                ra_connreset(u, FALSE);
            connect(u, (struct sockaddr *)&ra_nobody, sizeof ra_nobody);
            send(u, "x", 1, 0);
            Sleep(200);
            printf("ra-udp connected%s", c ? "-off" : "");
            ra_udp_state(u);
            r = recv(u, buf, sizeof buf, 0);
            printf(" recv=%d/%d", r, r < 0 ? WSAGetLastError() : 0);
            r = recv(u, buf, sizeof buf, 0);
            printf(" recv=%d/%d", r, r < 0 ? WSAGetLastError() : 0);
            s1 = send(u, "x", 1, 0);
            printf(" send=%d/%d", s1, s1 < 0 ? WSAGetLastError() : 0);
            Sleep(200);
            s2 = send(u, "x", 1, 0);
            printf(" send=%d/%d", s2, s2 < 0 ? WSAGetLastError() : 0);
            Sleep(200);
            ra_recvfrom(u, v, 0);
            ra_recvfrom(u, v, 0);
            printf("\n");
            closesocket(u);
        }
    }

    /* Overlapped: pending when the reset comes, and with the reports
     * off. */
    {
        int c;
        for (c = 0; c < 2; c++) {
            WSAOVERLAPPED ov;
            WSABUF b;
            char buf[16];
            DWORD got = 0xdead, flags = 0, n2 = 0;
            struct sockaddr_in from;
            int fl = sizeof from, w;
            u = WSASocketA(AF_INET, SOCK_DGRAM, 0, NULL, 0, WSA_FLAG_OVERLAPPED);
            ra_bind(u, 1, 0);
            if (c)
                ra_connreset(u, FALSE);
            ZeroMemory(&ov, sizeof ov);
            ov.hEvent = WSACreateEvent();
            b.buf = buf;
            b.len = sizeof buf;
            r = WSARecvFrom(u, &b, 1, &got, &flags, (struct sockaddr *)&from, &fl, &ov, NULL);
            printf("ra-udp overlapped%s ret=%d/%d", c ? "-off" : "", r, r ? WSAGetLastError() : 0);
            ra_to_nobody(u);
            Sleep(300);
            printf(" internal=0x%lx", (unsigned long)ov.Internal);
            if (ov.Internal == 0x103) {
                CancelIoEx((HANDLE)u, &ov);
                WaitForSingleObject(ov.hEvent, 1000);
                printf(" cancelled=0x%lx", (unsigned long)ov.Internal);
            }
            w = WSAGetOverlappedResult(u, &ov, &n2, FALSE, &flags);
            printf(" result=%d/%d", w, w ? 0 : WSAGetLastError());
            if (!c) {
                /* The next one after: at once? */
                ZeroMemory(&ov, sizeof ov);
                ov.hEvent = WSACreateEvent();
                ra_to_nobody(u);
                Sleep(200);
                flags = 0;
                fl = sizeof from;
                r = WSARecvFrom(u, &b, 1, &got, &flags, (struct sockaddr *)&from, &fl, &ov, NULL);
                printf(" next=%d/%d/0x%lx", r, r ? WSAGetLastError() : 0, (unsigned long)ov.Internal);
                if (ov.Internal == 0x103) {
                    CancelIoEx((HANDLE)u, &ov);
                    WaitForSingleObject(ov.hEvent, 1000);
                }
            }
            printf("\n");
            closesocket(u);
        }
    }
    closesocket(v);
}

/* Connects that time out or have no route, all at once (each its own
 * thread; the lines printed in order when all are done). */
struct ra_conn {
    const char *label;
    int mode; /* 0 blocking connect, 1 non-blocking + select, 2 ConnectEx through a port */
    int v6, maxrt;
    const char *addr;
    char out[300];
};

static DWORD WINAPI ra_conn_main(LPVOID p)
{
    struct ra_conn *c = (struct ra_conn *)p;
    struct sockaddr_storage to;
    int tolen, r, g;
    DWORD t0 = GetTickCount(), ms;
    SOCKET s;
    char *o = c->out;
    ZeroMemory(&to, sizeof to);
    if (c->v6) {
        struct sockaddr_in6 *a = (struct sockaddr_in6 *)&to;
        a->sin6_family = AF_INET6;
        a->sin6_port = htons(80);
        inet_pton(AF_INET6, c->addr, &a->sin6_addr);
        tolen = sizeof *a;
    } else {
        struct sockaddr_in *a = (struct sockaddr_in *)&to;
        a->sin_family = AF_INET;
        a->sin_port = htons(80);
        inet_pton(AF_INET, c->addr, &a->sin_addr);
        tolen = sizeof *a;
    }
    s = WSASocketA(c->v6 ? AF_INET6 : AF_INET, SOCK_STREAM, 0, NULL, 0, WSA_FLAG_OVERLAPPED);
    if (c->maxrt) {
        DWORD v = (DWORD)c->maxrt;
        r = setsockopt(s, IPPROTO_TCP, TCP_MAXRT, (char *)&v, sizeof v);
        o += sprintf(o, " maxrt=%d", r ? WSAGetLastError() : 0);
    }
    if (c->mode == 0) {
        r = connect(s, (struct sockaddr *)&to, tolen);
        g = r ? WSAGetLastError() : 0;
        o += sprintf(o, " connect=%d/%d", r, g);
    } else if (c->mode == 1) {
        u_long nb = 1;
        fd_set w, e;
        struct timeval tv = {40, 0};
        int err = 0x5555, len = sizeof err;
        ioctlsocket(s, FIONBIO, &nb);
        r = connect(s, (struct sockaddr *)&to, tolen);
        g = r ? WSAGetLastError() : 0;
        o += sprintf(o, " connect=%d/%d", r, g);
        if (g == WSAEWOULDBLOCK) {
            FD_ZERO(&w);
            FD_ZERO(&e);
            FD_SET(s, &w);
            FD_SET(s, &e);
            r = select(0, NULL, &w, &e, &tv);
            getsockopt(s, SOL_SOCKET, SO_ERROR, (char *)&err, &len);
            o += sprintf(o, " select=%d/%d/%d soerror=%d", r, FD_ISSET(s, &w) != 0, FD_ISSET(s, &e) != 0, err);
        }
    } else {
        HANDLE port = CreateIoCompletionPort((HANDLE)s, NULL, 7, 0);
        WSAOVERLAPPED ov;
        struct sockaddr_storage any;
        DWORD sent = 0, n = 0, flags = 0;
        ULONG_PTR key = 0;
        LPOVERLAPPED got = NULL;
        BOOL q;
        ZeroMemory(&any, sizeof any);
        any.ss_family = (ADDRESS_FAMILY)(c->v6 ? AF_INET6 : AF_INET);
        r = bind(s, (struct sockaddr *)&any, tolen);
        ZeroMemory(&ov, sizeof ov);
        q = ra_cx(s, (struct sockaddr *)&to, tolen, NULL, 0, &sent, &ov);
        g = q ? 0 : WSAGetLastError();
        o += sprintf(o, " bind=%d connectex=%d/%d", r, q, g);
        if (q || g == WSA_IO_PENDING) {
            SetLastError(0);
            q = GetQueuedCompletionStatus(port, &n, &key, &got, 40000);
            o += sprintf(o, " gqcs=%d/%lu/%d internal=0x%lx", q, q ? 0 : GetLastError(), got == (LPOVERLAPPED)&ov, (unsigned long)ov.Internal);
            r = WSAGetOverlappedResult(s, &ov, &n, FALSE, &flags);
            o += sprintf(o, " result=%d/%d", r, r ? 0 : WSAGetLastError());
        }
        CloseHandle(port);
    }
    ms = GetTickCount() - t0;
    sprintf(o, " t=%s", ms < 2000 ? "fast" : ms < 10000 ? "secs" : "slow");
    printf("ra-time %s %lu\n", c->label, ms);
    closesocket(s);
    return 0;
}

static void ra_unreachable(void)
{
    static struct ra_conn cases[] = {
        {"blackhole-connect", 0, 0, 0, "192.0.2.1"},
        {"blackhole-nonblocking", 1, 0, 0, "192.0.2.1"},
        {"blackhole-connectex", 2, 0, 0, "192.0.2.1"},
        {"blackhole-maxrt-connect", 0, 0, 3, "192.0.2.1"},
        {"blackhole-maxrt-connectex", 2, 0, 3, "192.0.2.1"},
        {"multicast-connect", 0, 0, 0, "224.0.0.1"},
        {"multicast-connectex", 2, 0, 0, "224.0.0.1"},
        {"broadcast-connect", 0, 0, 0, "255.255.255.255"},
        {"broadcast-connectex", 2, 0, 0, "255.255.255.255"},
        {"zero-connect", 0, 0, 0, "0.0.0.0"},
        {"zero-connectex", 2, 0, 0, "0.0.0.0"},
        {"net0-connect", 0, 0, 0, "0.1.2.3"},
        {"net0-connectex", 2, 0, 0, "0.1.2.3"},
        {"classe-connect", 0, 0, 0, "240.0.0.1"},
        {"classe-connectex", 2, 0, 0, "240.0.0.1"},
        {"linklocal-connect", 0, 0, 0, "169.254.1.1"},
        {"linklocal-connectex", 2, 0, 0, "169.254.1.1"},
        {"v6doc-connect", 0, 1, 0, "2001:db8::1"},
        {"v6doc-nonblocking", 1, 1, 0, "2001:db8::1"},
        {"v6doc-connectex", 2, 1, 0, "2001:db8::1"},
    };
    HANDLE t[sizeof cases / sizeof cases[0]];
    int i, n = sizeof cases / sizeof cases[0];
    for (i = 0; i < n; i++)
        t[i] = CreateThread(NULL, 0, ra_conn_main, &cases[i], 0, NULL);
    for (i = 0; i < n; i++) {
        WaitForSingleObject(t[i], 90000);
        CloseHandle(t[i]);
        printf("ra-unreach %s%s\n", cases[i].label, cases[i].out);
    }
}

static DWORD WINAPI ra_watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(300000);
    printf("ra-watchdog\n");
    ExitProcess(8);
    return 0;
}

static void ra1575(void)
{
    WSADATA wsa;
    GUID g = WSAID_CONNECTEX;
    DWORD got = 0;
    int state, o1, a1, o2, a2;
    CloseHandle(CreateThread(NULL, 0, ra_watchdog, NULL, 0, NULL));
    WSAStartup(MAKEWORD(2, 2), &wsa);
    ra_l = socket(AF_INET, SOCK_STREAM, 0);
    ra_bind(ra_l, 1, 0);
    ra_listen(ra_l);
    ra_l2 = socket(AF_INET, SOCK_STREAM, 0);
    ra_bind(ra_l2, 1, 0);
    ra_listen(ra_l2);
    WSAIoctl(ra_l, SIO_GET_EXTENSION_FUNCTION_POINTER, &g, sizeof g, &ra_cx, sizeof ra_cx, &got, NULL, NULL);
    ra_options();
    for (state = 0; state < 3; state++)
        for (o1 = 0; o1 < 3; o1++)
            for (a1 = 0; a1 < 2; a1++)
                for (o2 = 0; o2 < 3; o2++)
                    for (a2 = 0; a2 < 3; a2++)
                        ra_case(state, o1, a1, o2, a2);
    for (state = 3; state < 7; state++)
        for (o1 = 0; o1 < 3; o1++)
            for (o2 = 0; o2 < 3; o2++)
                for (a2 = 0; a2 < 2; a2++)
                    ra_case(state, o1, 0, o2, a2);
    ra_other_process();
    ra_tw_connectex();
    ra_udp_cases();
    ra_unreachable();
    printf("ra-done\n");
}

/* Round cx1579 (#1579, #1584), only as `bind1246.exe cx1579`: a thread
 * blocked in recv, WSARecv, ReadFile, recvfrom (UDP), accept, connect (to
 * a loopback port nothing listens on, and to 10.255.255.1), send (after a
 * send of 32 MB the peer does not read) or select of a socket made by
 * socket() (`ov`) or by WSASocket without WSA_FLAG_OVERLAPPED (`sync`),
 * then CancelSynchronousIo of its thread (`csi`), CancelIoEx(s, NULL)
 * (`cix`) or closesocket (`close`) from the main thread; whether the call
 * ended within a second and with what (`-end`; else the socket is closed
 * and `-then` says how it ended), then what the socket does after it
 * (`-after-*`). Then (#1584) the WSAOVERLAPPED of WSARecv, WSASend and
 * WSARecvFrom with a completion routine while under way, its Internal,
 * InternalHigh and hEvent set to 0x1111, 0x2222 and 0x3330 before. */
enum { CX_RECV, CX_WSARECV, CX_READFILE, CX_RECVFROM, CX_ACCEPT, CX_CONNECT, CX_CONNECT_FAR, CX_SEND, CX_SELECT };
static const char *const cx_names[] = { "recv", "wsarecv", "readfile", "recvfrom", "accept", "connect", "connectfar", "send", "select" };
enum { CX_CSI, CX_CIX, CX_CLOSE };
static const char *const cx_hows[] = { "csi", "cix", "close" };

struct cx {
    int kind;
    SOCKET s;
    struct sockaddr_in to;
    int ret;
    DWORD err, n;
    char got[64];
};

static DWORD WINAPI cx_thread(void *p)
{
    struct cx *o = p;
    WSABUF b;
    DWORD flags = 0;
    fd_set r;
    SOCKET x;
    o->n = 0xdead;
    WSASetLastError(0xdead);
    switch (o->kind) {
    case CX_RECV:
        o->ret = recv(o->s, o->got, sizeof o->got, 0);
        break;
    case CX_WSARECV:
        b.len = sizeof o->got;
        b.buf = o->got;
        o->ret = WSARecv(o->s, &b, 1, &o->n, &flags, NULL, NULL);
        break;
    case CX_READFILE:
        SetLastError(0xdead);
        o->ret = ReadFile((HANDLE)o->s, o->got, sizeof o->got, &o->n, NULL) ? 1 : -1;
        o->err = GetLastError();
        return 0;
    case CX_RECVFROM:
        o->ret = recvfrom(o->s, o->got, sizeof o->got, 0, NULL, NULL);
        break;
    case CX_ACCEPT:
        x = accept(o->s, NULL, NULL);
        o->ret = x == INVALID_SOCKET ? -1 : 1;
        if (x != INVALID_SOCKET)
            closesocket(x);
        break;
    case CX_CONNECT:
    case CX_CONNECT_FAR:
        o->ret = connect(o->s, (struct sockaddr *)&o->to, sizeof o->to);
        break;
    case CX_SEND:
        o->ret = send(o->s, "x", 1, 0);
        break;
    default:
        FD_ZERO(&r);
        FD_SET(o->s, &r);
        o->ret = select(0, &r, NULL, NULL, NULL);
        break;
    }
    o->err = WSAGetLastError();
    return 0;
}

static void cx_res(const char *label, BOOL ret, DWORD gle)
{
    printf("%s ret=%d gle=%lu", label, ret ? 1 : 0, ret ? 0 : gle);
}

static void cx_result(struct cx *o)
{
    printf(" ret=%d err=%lu", o->ret, o->ret < 0 ? o->err : 0);
    if (o->kind == CX_WSARECV || o->kind == CX_READFILE)
        printf(" n=%lu", o->n);
}

static void cx_last(const char *label, int ret)
{
    printf("%s ret=%d err=%d\n", label, ret, ret < 0 ? WSAGetLastError() : 0);
}

static void cx_recv_after(const char *label, SOCKET s)
{
    char b[64];
    DWORD t = 1000;
    int r;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (char *)&t, sizeof t);
    WSASetLastError(0xdead);
    r = recv(s, b, sizeof b, 0);
    printf("%s ret=%d err=%d", label, r, r < 0 ? WSAGetLastError() : 0);
    if (r > 0)
        printf(" data=\"%.*s\"", r, b);
    printf("\n");
}

static SOCKET cx_tcp(int sync)
{
    return sync ? WSASocketA(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, 0) : socket(AF_INET, SOCK_STREAM, 0);
}

static DWORD WINAPI cx_close_thread(void *p)
{
    int *r = p;
    WSASetLastError(0xdead);
    r[1] = closesocket((SOCKET)(ULONG_PTR)*(ULONG_PTR *)(r + 2));
    r[0] = WSAGetLastError();
    return 0;
}

/* closesocket on a thread of its own (it may wait for a call under way). */
static void cx_close(const char *label, SOCKET s)
{
    int *r = calloc(8, sizeof(int));
    HANDLE t;
    DWORD w;
    *(ULONG_PTR *)(r + 2) = (ULONG_PTR)s;
    t = CreateThread(NULL, 0, cx_close_thread, r, 0, NULL);
    w = WaitForSingleObject(t, 1500);
    if (w != WAIT_OBJECT_0) {
        printf("%s close-waits=1", label);
        return;
    }
    printf("%s ret=%d err=%d", label, r[1], r[1] < 0 ? r[0] : 0);
    CloseHandle(t);
}

static void cx_soerror(const char *label, SOCKET s)
{
    int e = 0xdead, len = sizeof e;
    int r = getsockopt(s, SOL_SOCKET, SO_ERROR, (char *)&e, &len);
    printf("%s ret=%d so_error=%d\n", label, r, e);
}

static void cx_case(int kind, int sync, int how)
{
    char p[96], l[128];
    struct sockaddr_in sa, ua;
    SOCKET lst = INVALID_SOCKET, s = INVALID_SOCKET, a = INVALID_SOCKET, u = INVALID_SOCKET, x;
    struct cx *o = calloc(1, sizeof *o);
    HANDLE t;
    DWORD w, n;
    BOOL ret;
    int len = sizeof sa, r;
    fd_set rs;
    struct timeval zero = { 0, 0 };
    sprintf(p, "cx-%s-%s-%s", cx_names[kind], sync ? "sync" : "ov", cx_hows[how]);
    o->kind = kind;
    lst = ev_listener(&sa);
    switch (kind) {
    case CX_RECVFROM:
        s = sync ? WSASocketA(AF_INET, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, 0) : socket(AF_INET, SOCK_DGRAM, 0);
        ZeroMemory(&ua, sizeof ua);
        ua.sin_family = AF_INET;
        ua.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        bind(s, (struct sockaddr *)&ua, sizeof ua);
        len = sizeof ua;
        getsockname(s, (struct sockaddr *)&ua, &len);
        u = socket(AF_INET, SOCK_DGRAM, 0);
        break;
    case CX_ACCEPT:
        closesocket(lst);
        lst = INVALID_SOCKET;
        s = cx_tcp(sync);
        ZeroMemory(&sa, sizeof sa);
        sa.sin_family = AF_INET;
        sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        bind(s, (struct sockaddr *)&sa, sizeof sa);
        listen(s, 8);
        len = sizeof sa;
        getsockname(s, (struct sockaddr *)&sa, &len);
        break;
    case CX_CONNECT:
        s = cx_tcp(sync);
        ev_refused_port(&o->to);
        break;
    case CX_CONNECT_FAR:
        s = cx_tcp(sync);
        ZeroMemory(&o->to, sizeof o->to);
        o->to.sin_family = AF_INET;
        o->to.sin_port = htons(80);
        o->to.sin_addr.s_addr = inet_addr("10.255.255.1");
        break;
    default:
        s = cx_tcp(sync);
        connect(s, (struct sockaddr *)&sa, sizeof sa);
        a = accept(lst, NULL, NULL);
        break;
    }
    if (kind == CX_SEND) {
        DWORD tmo = 3000;
        setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, (char *)&tmo, sizeof tmo);
        WSASetLastError(0xdead);
        r = send(s, sd_big, SD_BIG, 0);
        sprintf(l, "%s-fill", p);
        cx_last(l, r);
        tmo = 0;
        setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, (char *)&tmo, sizeof tmo);
    }
    o->s = s;
    t = CreateThread(NULL, 0, cx_thread, o, 0, NULL);
    w = WaitForSingleObject(t, 300);
    printf("%s-waits waits=%d\n", p, w == WAIT_TIMEOUT);
    SetLastError(0xdead);
    switch (how) {
    case CX_CSI:
        ret = CancelSynchronousIo(t);
        cx_res(p, ret, GetLastError());
        break;
    case CX_CIX:
        ret = CancelIoEx((HANDLE)s, NULL);
        cx_res(p, ret, GetLastError());
        break;
    default:
        cx_close(p, s);
        break;
    }
    printf("\n");
    w = WaitForSingleObject(t, 1000);
    printf("%s-end ended=%d", p, w == WAIT_OBJECT_0);
    if (w == WAIT_OBJECT_0)
        cx_result(o);
    printf("\n");
    if (w != WAIT_OBJECT_0) {
        CancelIoEx((HANDLE)s, NULL);
        if (how != CX_CLOSE) {
            sprintf(l, "%s-cleanup", p);
            cx_close(l, s);
            printf("\n");
        }
        how = CX_CLOSE;
        w = WaitForSingleObject(t, 3000);
        printf("%s-then ended=%d", p, w == WAIT_OBJECT_0);
        if (w == WAIT_OBJECT_0)
            cx_result(o);
        printf("\n");
    }
    if (how != CX_CLOSE) {
        sprintf(l, "%s-after-soerror", p);
        cx_soerror(l, s);
        switch (kind) {
        case CX_RECVFROM:
            sendto(u, "go", 2, 0, (struct sockaddr *)&ua, sizeof ua);
            sprintf(l, "%s-after-recv", p);
            cx_recv_after(l, s);
            break;
        case CX_ACCEPT:
            x = ev_connected(&sa);
            sprintf(l, "%s-after-accept", p);
            a = accept(s, NULL, NULL);
            cx_last(l, a == INVALID_SOCKET ? -1 : 1);
            closesocket(x);
            break;
        case CX_CONNECT:
        case CX_CONNECT_FAR:
            sprintf(l, "%s-after-connect", p);
            WSASetLastError(0xdead);
            cx_last(l, connect(s, (struct sockaddr *)&sa, sizeof sa));
            a = accept(lst, NULL, NULL);
            sprintf(l, "%s-after-connect-send", p);
            cx_last(l, send(s, "up", 2, 0));
            break;
        case CX_SEND:
            n = 0;
            {
                ULONGLONG at = 0;
                sd_read(a, &at, SD_BIG + 2);
                printf("%s-after-peer got=%llu\n", p, at);
            }
            sprintf(l, "%s-after-send", p);
            cx_last(l, send(s, "z", 1, 0));
            break;
        case CX_SELECT:
            FD_ZERO(&rs);
            FD_SET(s, &rs);
            sprintf(l, "%s-after-select", p);
            cx_last(l, select(0, &rs, NULL, NULL, &zero));
            send(a, "go", 2, 0);
            Sleep(100);
            FD_ZERO(&rs);
            FD_SET(s, &rs);
            sprintf(l, "%s-after-select-data", p);
            cx_last(l, select(0, &rs, NULL, NULL, &zero));
            sprintf(l, "%s-after-recv", p);
            cx_recv_after(l, s);
            break;
        default:
            send(a, "go", 2, 0);
            sprintf(l, "%s-after-recv", p);
            cx_recv_after(l, s);
            sprintf(l, "%s-after-send", p);
            cx_last(l, send(s, "up", 2, 0));
            sprintf(l, "%s-after-peer", p);
            cx_recv_after(l, a);
            break;
        }
        closesocket(s);
    }
    if (w == WAIT_OBJECT_0) {
        CloseHandle(t);
        free(o);
    }
    if (a != INVALID_SOCKET)
        closesocket(a);
    if (u != INVALID_SOCKET)
        closesocket(u);
    if (lst != INVALID_SOCKET)
        closesocket(lst);
}

static void CALLBACK cx_routine(DWORD err, DWORD n, LPWSAOVERLAPPED ov, DWORD flags)
{
    printf(" routine err=%lu n=%lu flags=%lu internal=%#lx high=%lu event=%#lx", err, n, flags, (unsigned long)ov->Internal, (unsigned long)ov->InternalHigh, (unsigned long)(ULONG_PTR)ov->hEvent);
}

static void cx_preset(WSAOVERLAPPED *ov)
{
    ZeroMemory(ov, sizeof *ov);
    ov->Internal = 0x1111;
    ov->InternalHigh = 0x2222;
    ov->hEvent = (HANDLE)(ULONG_PTR)0x3330;
}

static void cx_fields(const char *label, WSAOVERLAPPED *ov)
{
    printf("%s internal=%#lx high=%lu event=%#lx\n", label, (unsigned long)ov->Internal, (unsigned long)ov->InternalHigh, (unsigned long)(ULONG_PTR)ov->hEvent);
}

static void cx_alert(const char *label)
{
    DWORD r;
    printf("%s", label);
    r = SleepEx(1000, TRUE);
    printf(" sleep=%lu\n", r);
}

/* `call` (0 WSARecv, 1 WSASend of 1 MB after one of 32 MB, 2 WSARecvFrom,
 * 3 WSARecv of data there already, 4 WSARecv then CancelIoEx of it). */
static void cx_apc(const char *p, int call)
{
    char l[96];
    static char rb[64];
    struct sockaddr_in sa, ua;
    SOCKET lst = INVALID_SOCKET, s, a = INVALID_SOCKET, u = INVALID_SOCKET;
    WSAOVERLAPPED ov, first;
    WSABUF b;
    DWORD n = 0xdead, flags = 0;
    int r, from = sizeof ua;
    ULONGLONG at = 0;
    if (call == 2) {
        s = socket(AF_INET, SOCK_DGRAM, 0);
        ZeroMemory(&ua, sizeof ua);
        ua.sin_family = AF_INET;
        ua.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        bind(s, (struct sockaddr *)&ua, sizeof ua);
        getsockname(s, (struct sockaddr *)&ua, &from);
        u = socket(AF_INET, SOCK_DGRAM, 0);
    } else {
        sd_pair(&lst, &s, &a);
    }
    if (call == 1) {
        cx_preset(&first);
        b.len = SD_BIG;
        b.buf = sd_big;
        r = WSASend(s, &b, 1, &n, 0, &first, cx_routine);
        sprintf(l, "%s-first", p);
        printf("%s ret=%d err=%d n=%lu\n", l, r, r < 0 ? WSAGetLastError() : 0, n);
        sprintf(l, "%s-first-alert", p);
        cx_alert(l);
    }
    if (call == 3) {
        send(a, "there", 5, 0);
        Sleep(100);
    }
    cx_preset(&ov);
    n = 0xdead;
    WSASetLastError(0xdead);
    if (call == 1) {
        b.len = 1024 * 1024;
        b.buf = sd_big;
        r = WSASend(s, &b, 1, &n, 0, &ov, cx_routine);
    } else {
        b.len = sizeof rb;
        b.buf = rb;
        from = sizeof ua;
        r = call == 2 ? WSARecvFrom(s, &b, 1, &n, &flags, (struct sockaddr *)&ua, &from, &ov, cx_routine) : WSARecv(s, &b, 1, &n, &flags, &ov, cx_routine);
    }
    printf("%s ret=%d err=%d n=%lu\n", p, r, r < 0 ? WSAGetLastError() : 0, n);
    sprintf(l, "%s-pending", p);
    cx_fields(l, &ov);
    Sleep(100);
    sprintf(l, "%s-later", p);
    cx_fields(l, &ov);
    switch (call) {
    case 0:
        send(a, "hi", 2, 0);
        break;
    case 1:
        sd_read(a, &at, SD_BIG + 1024 * 1024);
        break;
    case 2:
        sendto(u, "dg", 2, 0, (struct sockaddr *)&ua, sizeof ua);
        break;
    case 4:
        CancelIoEx((HANDLE)s, &ov);
        break;
    }
    Sleep(200);
    sprintf(l, "%s-ended", p);
    cx_fields(l, &ov);
    sprintf(l, "%s-alert", p);
    cx_alert(l);
    sprintf(l, "%s-after", p);
    cx_fields(l, &ov);
    closesocket(s);
    if (a != INVALID_SOCKET)
        closesocket(a);
    if (u != INVALID_SOCKET)
        closesocket(u);
    if (lst != INVALID_SOCKET)
        closesocket(lst);
}

static DWORD WINAPI cx_watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(300000);
    printf("cx-watchdog\n");
    ExitProcess(8);
    return 0;
}

static void cx1579(void)
{
    static const int kinds[][2] = {
        { CX_RECV, 0 }, { CX_RECV, 1 }, { CX_WSARECV, 0 }, { CX_WSARECV, 1 }, { CX_READFILE, 1 }, { CX_RECVFROM, 0 }, { CX_RECVFROM, 1 },
        { CX_ACCEPT, 0 }, { CX_ACCEPT, 1 }, { CX_CONNECT, 0 }, { CX_CONNECT, 1 }, { CX_CONNECT_FAR, 0 }, { CX_SEND, 0 }, { CX_SEND, 1 }, { CX_SELECT, 0 },
    };
    WSADATA wsa;
    struct sockaddr_in sa;
    SOCKET lst, s, a;
    int i, how;
    CloseHandle(CreateThread(NULL, 0, cx_watchdog, NULL, 0, NULL));
    WSAStartup(MAKEWORD(2, 2), &wsa);
    if (!sd_big)
        sd_big = (char *)VirtualAlloc(NULL, SD_BIG, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    sd_fill(sd_big, 0, SD_BIG);
    (void)sa;
    sd_pair(&lst, &s, &a);
    SetLastError(0xdead);
    cx_res("cx-idle-cix", CancelIoEx((HANDLE)s, NULL), GetLastError());
    printf("\n");
    SetLastError(0xdead);
    cx_res("cx-idle-cix-peer", CancelIoEx((HANDLE)a, NULL), GetLastError());
    printf("\n");
    sd_close(lst, s, a);
    s = cx_tcp(1);
    SetLastError(0xdead);
    cx_res("cx-idle-cix-sync", CancelIoEx((HANDLE)s, NULL), GetLastError());
    printf("\n");
    closesocket(s);
    for (i = 0; i < (int)(sizeof kinds / sizeof kinds[0]); i++)
        for (how = 0; how < 3; how++)
            cx_case(kinds[i][0], kinds[i][1], how);
    cx_apc("cx-apc-recv", 0);
    cx_apc("cx-apc-send", 1);
    cx_apc("cx-apc-recvfrom", 2);
    cx_apc("cx-apc-recv-there", 3);
    cx_apc("cx-apc-recv-cancel", 4);
    printf("cx-done\n");
}

/* Round cl1715 (#1715), only as `bind1246.exe cl1715`: a thread blocked in
 * a call of a socket made by socket() (`ov`) or by WSASocket without
 * WSA_FLAG_OVERLAPPED (`sync`), then from another thread (300 ms later)
 * closesocket (`close`), CloseHandle (`handle`), or shutdown SD_RECEIVE,
 * SD_SEND or SD_BOTH (`shrd`, `shwr`, `shboth`); `-how` what that call
 * returned (`waits=1`: it had not returned within 1.5 s), `-end` whether
 * the blocked call ended within a second and with what: its result, error,
 * count (`n`, preset 0xdead), whether its buffer changed (`buf`, preset
 * 'Q'), recvfrom's address length (`fromlen`, preset 77), select's set
 * (`fds` count, `same` the socket's value still in it), WSAPoll's
 * revents; else CancelIoEx ends it (`-then`). After a close: whether a new
 * socket took the old value (`reuse`). */
enum { CL_RECV, CL_WSARECV, CL_READFILE, CL_RECVFROM, CL_RECVFROM_TCP, CL_RECV_UDP, CL_ACCEPT, CL_CONNECT, CL_CONNECT_FAR, CL_SEND, CL_SELECT, CL_POLL, CL_WSARECVFROM };
static const char *const cl_names[] = { "recv", "wsarecv", "readfile", "recvfrom", "recvfromtcp", "recvudp", "accept", "connect", "connectfar", "send", "select", "wsapoll", "wsarecvfrom" };
enum { CL_CLOSE, CL_HANDLE, CL_SHRD, CL_SHWR, CL_SHBOTH };
static const char *const cl_hows[] = { "close", "handle", "shrd", "shwr", "shboth" };

struct cl {
    int kind;
    SOCKET s;
    struct sockaddr_in to;
    int ret, fromlen;
    DWORD err, n;
    char got[64];
    fd_set set;
    WSAPOLLFD pfd;
};

static DWORD WINAPI cl_thread(void *p)
{
    struct cl *o = p;
    WSABUF b;
    DWORD flags = 0;
    SOCKET x;
    struct sockaddr_in from;
    o->n = 0xdead;
    o->fromlen = 77;
    memset(o->got, 'Q', sizeof o->got);
    WSASetLastError(0xdead);
    switch (o->kind) {
    case CL_RECV:
    case CL_RECV_UDP:
        o->ret = recv(o->s, o->got, sizeof o->got, 0);
        break;
    case CL_WSARECV:
        b.len = sizeof o->got;
        b.buf = o->got;
        o->ret = WSARecv(o->s, &b, 1, &o->n, &flags, NULL, NULL);
        break;
    case CL_WSARECVFROM:
        b.len = sizeof o->got;
        b.buf = o->got;
        o->fromlen = sizeof from;
        o->ret = WSARecvFrom(o->s, &b, 1, &o->n, &flags, (struct sockaddr *)&from, &o->fromlen, NULL, NULL);
        break;
    case CL_READFILE:
        SetLastError(0xdead);
        o->ret = ReadFile((HANDLE)o->s, o->got, sizeof o->got, &o->n, NULL) ? 1 : -1;
        o->err = GetLastError();
        return 0;
    case CL_RECVFROM:
    case CL_RECVFROM_TCP:
        o->fromlen = sizeof from;
        o->ret = recvfrom(o->s, o->got, sizeof o->got, 0, (struct sockaddr *)&from, &o->fromlen);
        break;
    case CL_ACCEPT:
        x = accept(o->s, NULL, NULL);
        o->ret = x == INVALID_SOCKET ? -1 : 1;
        if (x != INVALID_SOCKET)
            closesocket(x);
        break;
    case CL_CONNECT:
    case CL_CONNECT_FAR:
        o->ret = connect(o->s, (struct sockaddr *)&o->to, sizeof o->to);
        break;
    case CL_SEND:
        o->ret = send(o->s, "x", 1, 0);
        break;
    case CL_POLL:
        o->pfd.fd = o->s;
        o->pfd.events = POLLRDNORM;
        o->pfd.revents = 0x7777;
        o->ret = WSAPoll(&o->pfd, 1, -1);
        break;
    default:
        FD_ZERO(&o->set);
        FD_SET(o->s, &o->set);
        o->ret = select(0, &o->set, NULL, NULL, NULL);
        break;
    }
    o->err = WSAGetLastError();
    return 0;
}

static void cl_result(struct cl *o)
{
    int i, changed = 0;
    for (i = 0; i < (int)sizeof o->got; i++)
        changed |= o->got[i] != 'Q';
    printf(" ret=%d err=%lu", o->ret, o->ret < 0 ? o->err : 0);
    switch (o->kind) {
    case CL_WSARECV:
    case CL_READFILE:
    case CL_WSARECVFROM:
        printf(" n=%lu", o->n);
        break;
    case CL_SELECT:
        printf(" fds=%u same=%d", (unsigned)o->set.fd_count, o->set.fd_count > 0 && o->set.fd_array[0] == o->s);
        break;
    case CL_POLL:
        printf(" revents=%#x", (unsigned)(unsigned short)o->pfd.revents);
        break;
    }
    if (o->kind == CL_RECVFROM || o->kind == CL_RECVFROM_TCP || o->kind == CL_WSARECVFROM)
        printf(" fromlen=%d", o->fromlen);
    if (o->kind <= CL_RECV_UDP || o->kind == CL_WSARECVFROM)
        printf(" buf=%d", changed);
}

static DWORD WINAPI cl_how_thread(void *p)
{
    int *r = p;
    SOCKET s = (SOCKET)(ULONG_PTR)*(ULONG_PTR *)(r + 4);
    WSASetLastError(0xdead);
    SetLastError(0xdead);
    switch (r[3]) {
    case CL_CLOSE:
        r[1] = closesocket(s);
        r[0] = WSAGetLastError();
        break;
    case CL_HANDLE:
        r[1] = CloseHandle((HANDLE)s) ? 0 : -1;
        r[0] = GetLastError();
        break;
    default:
        r[1] = shutdown(s, r[3] == CL_SHRD ? SD_RECEIVE : r[3] == CL_SHWR ? SD_SEND : SD_BOTH);
        r[0] = WSAGetLastError();
        break;
    }
    return 0;
}

/* The close or shutdown on a thread of its own (it may wait); whether it
 * returned. */
static int cl_how(const char *label, SOCKET s, int how)
{
    int *r = calloc(8, sizeof(int));
    HANDLE t;
    *(ULONG_PTR *)(r + 4) = (ULONG_PTR)s;
    r[3] = how;
    t = CreateThread(NULL, 0, cl_how_thread, r, 0, NULL);
    if (WaitForSingleObject(t, 1500) != WAIT_OBJECT_0) {
        printf("%s waits=1\n", label);
        return 0;
    }
    printf("%s ret=%d err=%d\n", label, r[1], r[1] < 0 ? r[0] : 0);
    CloseHandle(t);
    return 1;
}

static void cl_case(int kind, int sync, int how)
{
    char p[96], l[128];
    struct sockaddr_in sa, ua;
    SOCKET lst = INVALID_SOCKET, s = INVALID_SOCKET, a = INVALID_SOCKET, u = INVALID_SOCKET, n;
    struct cl *o = calloc(1, sizeof *o);
    HANDLE t;
    DWORD w;
    int len = sizeof sa, r, done, closes = how == CL_CLOSE || how == CL_HANDLE;
    sprintf(p, "cl-%s-%s-%s", cl_names[kind], sync ? "sync" : "ov", cl_hows[how]);
    o->kind = kind;
    lst = ev_listener(&sa);
    switch (kind) {
    case CL_RECVFROM:
    case CL_RECV_UDP:
    case CL_WSARECVFROM:
        s = sync ? WSASocketA(AF_INET, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, 0) : socket(AF_INET, SOCK_DGRAM, 0);
        ZeroMemory(&ua, sizeof ua);
        ua.sin_family = AF_INET;
        ua.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        bind(s, (struct sockaddr *)&ua, sizeof ua);
        len = sizeof ua;
        getsockname(s, (struct sockaddr *)&ua, &len);
        if (kind == CL_RECV_UDP)
            connect(s, (struct sockaddr *)&ua, sizeof ua);
        break;
    case CL_ACCEPT:
        closesocket(lst);
        lst = INVALID_SOCKET;
        s = cx_tcp(sync);
        ZeroMemory(&sa, sizeof sa);
        sa.sin_family = AF_INET;
        sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        bind(s, (struct sockaddr *)&sa, sizeof sa);
        listen(s, 8);
        break;
    case CL_CONNECT:
        s = cx_tcp(sync);
        ev_refused_port(&o->to);
        break;
    case CL_CONNECT_FAR:
        s = cx_tcp(sync);
        ZeroMemory(&o->to, sizeof o->to);
        o->to.sin_family = AF_INET;
        o->to.sin_port = htons(80);
        o->to.sin_addr.s_addr = inet_addr("10.255.255.1");
        break;
    default:
        s = cx_tcp(sync);
        connect(s, (struct sockaddr *)&sa, sizeof sa);
        a = accept(lst, NULL, NULL);
        break;
    }
    if (kind == CL_SEND) {
        DWORD tmo = 3000;
        setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, (char *)&tmo, sizeof tmo);
        WSASetLastError(0xdead);
        r = send(s, sd_big, SD_BIG, 0);
        sprintf(l, "%s-fill", p);
        cx_last(l, r);
        tmo = 0;
        setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, (char *)&tmo, sizeof tmo);
    }
    o->s = s;
    t = CreateThread(NULL, 0, cl_thread, o, 0, NULL);
    w = WaitForSingleObject(t, 300);
    printf("%s-waits waits=%d\n", p, w == WAIT_TIMEOUT);
    done = cl_how(p, s, how);
    if (done && closes) {
        n = socket(AF_INET, SOCK_STREAM, 0);
        printf("%s-reuse reuse=%d\n", p, n == s);
        closesocket(n);
    }
    w = WaitForSingleObject(t, 1000);
    printf("%s-end ended=%d", p, w == WAIT_OBJECT_0);
    if (w == WAIT_OBJECT_0)
        cl_result(o);
    printf("\n");
    if (w != WAIT_OBJECT_0) {
        CancelIoEx((HANDLE)s, NULL);
        w = WaitForSingleObject(t, 3000);
        printf("%s-then ended=%d", p, w == WAIT_OBJECT_0);
        if (w == WAIT_OBJECT_0)
            cl_result(o);
        printf("\n");
    }
    if (!closes)
        closesocket(s);
    if (w == WAIT_OBJECT_0) {
        CloseHandle(t);
        free(o);
    }
    if (a != INVALID_SOCKET)
        closesocket(a);
    if (u != INVALID_SOCKET)
        closesocket(u);
    if (lst != INVALID_SOCKET)
        closesocket(lst);
}

static DWORD WINAPI cl_watchdog(LPVOID unused)
{
    (void)unused;
    Sleep(900000);
    printf("cl-watchdog\n");
    ExitProcess(8);
    return 0;
}

static void cl1715(void)
{
    WSADATA wsa;
    int kind, how;
    CloseHandle(CreateThread(NULL, 0, cl_watchdog, NULL, 0, NULL));
    WSAStartup(MAKEWORD(2, 2), &wsa);
    if (!sd_big)
        sd_big = (char *)VirtualAlloc(NULL, SD_BIG, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    sd_fill(sd_big, 0, SD_BIG);
    for (kind = 0; kind <= CL_WSARECVFROM; kind++)
        for (how = 0; how <= CL_SHBOTH; how++)
            cl_case(kind, 0, how);
    /* (Without overlapped I/O: the close is measured by cx1579.) */
    for (kind = 0; kind <= CL_WSARECVFROM; kind++)
        cl_case(kind, 1, CL_HANDLE);
    printf("cl-done\n");
}

/* Round sp1699 (#1699, #1697): two UDP sockets of one port (SO_REUSEADDR
 * on both) and a datagram one of them sends to a loopback port no one has
 * (UDP port 1): which socket's receives fail with WSAECONNRESET for the
 * ICMP port unreachable, and how often. `first`/`second`: the sockets in
 * bind order; `sp-report CASE first=N second=M`, N and M the receives
 * that failed so before one would block. `bind1246 sp1699` runs it. */
static int sp_resets(SOCKET s)
{
    char buf[8];
    struct sockaddr_in from;
    int n = 0, len, r;
    for (;;) {
        len = sizeof from;
        r = recvfrom(s, buf, sizeof buf, 0, (struct sockaddr *)&from, &len);
        if (r != SOCKET_ERROR || WSAGetLastError() != WSAECONNRESET || n > 8)
            return n;
        n++;
    }
}

static void sp_send(SOCKET s, USHORT port)
{
    struct sockaddr_in to = ra_sa(1, port);
    sendto(s, "u", 1, 0, (struct sockaddr *)&to, sizeof to);
}

/* `a1`, `a2`: the addresses (ra_addrs); `who`: 1 the first sends, 2 the
 * second, 3 the first then the second (to the same port), 4 the second
 * then the first. */
static void sp_case(const char *label, int a1, int a2, int who)
{
    SOCKET one = ra_socket(SOCK_DGRAM, 1), two = ra_socket(SOCK_DGRAM, 1);
    u_long nb = 1;
    USHORT port;
    int r1, r2;
    ra_bind(one, a1, 0);
    port = ra_port(one);
    r2 = ra_bind(two, a2, port);
    ioctlsocket(one, FIONBIO, &nb);
    ioctlsocket(two, FIONBIO, &nb);
    if (who == 1 || who == 3)
        sp_send(one, 1);
    if (who >= 2)
        sp_send(two, 1);
    if (who == 4)
        sp_send(one, 1);
    Sleep(200);
    r1 = sp_resets(one);
    r2 = r2 ? -r2 : sp_resets(two);
    printf("sp-report %s first=%d second=%d\n", label, r1, r2);
    closesocket(one);
    closesocket(two);
}

static void sp1699(void)
{
    WSADATA wsa;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    sp_case("any-any-first", 0, 0, 1);
    sp_case("any-any-second", 0, 0, 2);
    sp_case("any-any-both", 0, 0, 3);
    sp_case("any-any-both-rev", 0, 0, 4);
    sp_case("any-lo-first", 0, 1, 1);
    sp_case("any-lo-second", 0, 1, 2);
    sp_case("lo-any-first", 1, 0, 1);
    sp_case("lo-any-second", 1, 0, 2);
    sp_case("lo-lo-first", 1, 1, 1);
    sp_case("lo-lo-second", 1, 1, 2);
    printf("sp-done\n");
}

/* Round cm1785 (#1785): what WSARecvMsg leaves in WSAMSG.Control. Firefox's
 * QUIC code walks the control data by each header's length: a Control.len
 * left as the program passed it, over bytes never written, is a header of
 * length 0 it walks for good. A blocking receive of a loopback datagram
 * into a 64-byte control buffer filled with 0xcc, for an IPv4 socket, an
 * IPv6 one and a dual-stack IPv6 one receiving from IPv4, with no option,
 * IP_PKTINFO / IPV6_PKTINFO (19), IP_RECVECN / IPV6_RECVECN (50) or both;
 * then a control buffer of 8 bytes with packet info asked, and a NULL
 * control buffer with a length. Each: the return, the error, the bytes,
 * Control.len and dwFlags after, and the control bytes. */
static void cm_case(LPFN_WSARECVMSG recvmsg_, const char *label, int family, int dual, int pktinfo, int ecn, ULONG room, int null_buf)
{
    SOCKET r = socket(family, SOCK_DGRAM, 0), s;
    struct sockaddr_storage rsa, from;
    int rlen = sizeof rsa, one = 1, zero = 0, ret, i, o1 = 0, o2 = 0, o3 = 0;
    unsigned char control[64], data[16];
    WSABUF wb;
    WSAMSG msg;
    DWORD n = 0xdead;
    int level = family == AF_INET ? IPPROTO_IP : IPPROTO_IPV6;

    ZeroMemory(&rsa, sizeof rsa);
    if (family == AF_INET) {
        struct sockaddr_in *a = (struct sockaddr_in *)&rsa;
        a->sin_family = AF_INET;
        a->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        rlen = sizeof *a;
    } else {
        struct sockaddr_in6 *a = (struct sockaddr_in6 *)&rsa;
        a->sin6_family = AF_INET6;
        if (!dual)
            a->sin6_addr.s6_addr[15] = 1;
        rlen = sizeof *a;
        o3 = setsockopt(r, IPPROTO_IPV6, IPV6_V6ONLY, (char *)(dual ? &zero : &one), sizeof one);
    }
    if (bind(r, (struct sockaddr *)&rsa, rlen)) {
        printf("cm-%s bind gle=%d\n", label, WSAGetLastError());
        closesocket(r);
        return;
    }
    getsockname(r, (struct sockaddr *)&rsa, &rlen);
    if (pktinfo) {
        o1 = setsockopt(r, level, 19, (char *)&one, sizeof one);
        if (dual)
            o1 = o1 * 10 + setsockopt(r, IPPROTO_IP, 19, (char *)&one, sizeof one);
    }
    if (ecn) {
        o2 = setsockopt(r, level, 50, (char *)&one, sizeof one);
        if (dual)
            o2 = o2 * 10 + setsockopt(r, IPPROTO_IP, 50, (char *)&one, sizeof one);
    }
    if (dual) {
        /* From IPv4 to the dual-stack socket's port on 127.0.0.1. */
        struct sockaddr_in to;
        ZeroMemory(&to, sizeof to);
        to.sin_family = AF_INET;
        to.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        to.sin_port = ((struct sockaddr_in6 *)&rsa)->sin6_port;
        s = socket(AF_INET, SOCK_DGRAM, 0);
        sendto(s, "cm", 2, 0, (struct sockaddr *)&to, sizeof to);
    } else {
        s = socket(family, SOCK_DGRAM, 0);
        sendto(s, "cm", 2, 0, (struct sockaddr *)&rsa, rlen);
    }
    Sleep(50);
    memset(control, 0xcc, sizeof control);
    wb.len = sizeof data;
    wb.buf = (char *)data;
    ZeroMemory(&msg, sizeof msg);
    msg.name = (struct sockaddr *)&from;
    msg.namelen = sizeof from;
    msg.lpBuffers = &wb;
    msg.dwBufferCount = 1;
    msg.Control.buf = null_buf ? NULL : (char *)control;
    msg.Control.len = room;
    ret = recvmsg_(r, &msg, &n, NULL, NULL);
    printf("cm-%s opts=%d,%d,%d ret=%d gle=%d n=%lu namelen=%d control=%lu flags=0x%lx bytes=", label, o1, o2, o3, ret,
           ret ? WSAGetLastError() : 0, n, msg.namelen, msg.Control.len, msg.dwFlags);
    for (i = 0; i < (int)(room < sizeof control ? room : sizeof control); i++)
        printf("%02x", control[i]);
    printf("\n");
    closesocket(s);
    closesocket(r);
}

static void cm1785(void)
{
    WSADATA wsa;
    GUID g = WSAID_WSARECVMSG;
    LPFN_WSARECVMSG recvmsg_ = NULL;
    DWORD got = 0;
    SOCKET t;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    t = socket(AF_INET, SOCK_DGRAM, 0);
    WSAIoctl(t, SIO_GET_EXTENSION_FUNCTION_POINTER, &g, sizeof g, &recvmsg_, sizeof recvmsg_, &got, NULL, NULL);
    closesocket(t);
    if (!recvmsg_) {
        printf("cm-no-wsarecvmsg\n");
        return;
    }
    cm_case(recvmsg_, "v4-none", AF_INET, 0, 0, 0, 64, 0);
    cm_case(recvmsg_, "v4-pktinfo", AF_INET, 0, 1, 0, 64, 0);
    cm_case(recvmsg_, "v4-ecn", AF_INET, 0, 0, 1, 64, 0);
    cm_case(recvmsg_, "v4-both", AF_INET, 0, 1, 1, 64, 0);
    cm_case(recvmsg_, "v4-pktinfo-short", AF_INET, 0, 1, 0, 8, 0);
    cm_case(recvmsg_, "v4-none-null", AF_INET, 0, 0, 0, 64, 1);
    cm_case(recvmsg_, "v4-none-zero", AF_INET, 0, 0, 0, 0, 0);
    cm_case(recvmsg_, "v6-none", AF_INET6, 0, 0, 0, 64, 0);
    cm_case(recvmsg_, "v6-pktinfo", AF_INET6, 0, 1, 0, 64, 0);
    cm_case(recvmsg_, "v6-ecn", AF_INET6, 0, 0, 1, 64, 0);
    cm_case(recvmsg_, "v6-both", AF_INET6, 0, 1, 1, 64, 0);
    cm_case(recvmsg_, "dual-none", AF_INET6, 1, 0, 0, 64, 0);
    cm_case(recvmsg_, "dual-pktinfo", AF_INET6, 1, 1, 0, 64, 0);
    cm_case(recvmsg_, "dual-both", AF_INET6, 1, 1, 1, 64, 0);
    printf("cm-done\n");
}

/* Round rm1786 (#1786): what WSARecvMsg of a UDP socket writes into the
 * WSAMSG's Control (its len and the control messages there) and its other
 * fields: no options set, IP_PKTINFO, IP_RECVECN and
 * UDP_RECV_MAX_COALESCED_SIZE set (as QUIC stacks set them), no control
 * buffer, one too short for a message, nothing there (non-blocking), and
 * overlapped (done in the call, and pending until a datagram comes). The
 * control buffer is filled with 0xCC first, so bytes left alone show. */
#ifndef IP_PKTINFO
#define IP_PKTINFO 19
#endif
#ifndef IP_RECVECN
#define IP_RECVECN 50
#endif
#ifndef UDP_RECV_MAX_COALESCED_SIZE
#define UDP_RECV_MAX_COALESCED_SIZE 3
#endif

static LPFN_WSARECVMSG rm_recvmsg;
static unsigned char rm_ctl[256];
static unsigned char rm_name[28];
static char rm_data[64];
/* The data buffer's length (2: a datagram longer than it). */
static ULONG rm_data_len = sizeof rm_data;

static void rm_prep(WSAMSG *m, WSABUF *data, ULONG ctl_len, int ctl_null)
{
    memset(rm_ctl, 0xCC, sizeof rm_ctl);
    memset(rm_name, 0xCC, sizeof rm_name);
    memset(rm_data, 0, sizeof rm_data);
    data->buf = rm_data;
    data->len = rm_data_len;
    ZeroMemory(m, sizeof *m);
    m->name = (LPSOCKADDR)rm_name;
    m->namelen = sizeof rm_name;
    m->lpBuffers = data;
    m->dwBufferCount = 1;
    m->Control.buf = ctl_null ? NULL : (char *)rm_ctl;
    m->Control.len = ctl_len;
    m->dwFlags = 0;
}

/* The fields after the call, and the control bytes it says it wrote (or
 * the first 24 when it said more than there is room for). */
static void rm_show(const char *label, int r, int gle, DWORD n, WSAMSG *m)
{
    ULONG i, shown = m->Control.len <= sizeof rm_ctl ? m->Control.len : 24;
    printf("rm-%s ret=%d gle=%d bytes=%lu namelen=%d family=%u flags=0x%lx ctllen=%lu data=%.5s ctl=", label, r, gle,
           (unsigned long)n, m->namelen, (unsigned)*(USHORT *)rm_name, (unsigned long)m->dwFlags,
           (unsigned long)m->Control.len, rm_data);
    for (i = 0; i < shown; i++)
        printf("%02x", rm_ctl[i]);
    printf(" next=%02x\n", shown < sizeof rm_ctl ? rm_ctl[shown] : 0);
}

static void rm_send(SOCKET v, struct sockaddr_in *to)
{
    sendto(v, "hello", 5, 0, (struct sockaddr *)to, sizeof *to);
    Sleep(50);
}

static void rm_case(const char *label, SOCKET u, SOCKET v, struct sockaddr_in *ua, ULONG ctl_len, int ctl_null, int send)
{
    WSAMSG m;
    WSABUF data;
    DWORD n = 0xdead;
    int r, gle;
    rm_prep(&m, &data, ctl_len, ctl_null);
    if (send)
        rm_send(v, ua);
    r = rm_recvmsg(u, &m, &n, NULL, NULL);
    gle = r ? WSAGetLastError() : 0;
    rm_show(label, r, gle, n, &m);
}

static void rm_opt(const char *label, SOCKET u, int level, int name, DWORD value)
{
    int r = setsockopt(u, level, name, (const char *)&value, sizeof value);
    printf("rm-opt-%s ret=%d gle=%d\n", label, r, r ? WSAGetLastError() : 0);
}

static void rm_overlapped(const char *label, SOCKET u, SOCKET v, struct sockaddr_in *ua, int pend)
{
    WSAMSG m;
    WSABUF data;
    WSAOVERLAPPED ov;
    DWORD n = 0xdead, n2 = 0xdead, flags = 0;
    int r, gle;
    BOOL ok;
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = WSACreateEvent();
    rm_prep(&m, &data, 128, 0);
    if (!pend)
        rm_send(v, ua);
    r = rm_recvmsg(u, &m, &n, &ov, NULL);
    gle = r ? WSAGetLastError() : 0;
    rm_show(label, r, gle, n, &m);
    if (pend)
        rm_send(v, ua);
    WaitForSingleObject(ov.hEvent, 2000);
    ok = WSAGetOverlappedResult(u, &ov, &n2, FALSE, &flags);
    printf("rm-%s-result ok=%d bytes=%lu flags=0x%lx internal=0x%lx\n", label, ok, (unsigned long)n2, (unsigned long)flags,
           (unsigned long)ov.Internal);
    rm_show(label, r, gle, n, &m);
    WSACloseEvent(ov.hEvent);
}

static void rm1786(void)
{
    WSADATA wsa;
    struct sockaddr_in ua, va;
    GUID g = WSAID_WSARECVMSG;
    DWORD got = 0;
    u_long one = 1, zero = 0;
    SOCKET u, v;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    u = ev_udp(&ua);
    v = ev_udp(&va);
    if (WSAIoctl(u, SIO_GET_EXTENSION_FUNCTION_POINTER, &g, sizeof g, &rm_recvmsg, sizeof rm_recvmsg, &got, NULL, NULL))
        rm_recvmsg = NULL;
    printf("rm-start recvmsg=%d\n", rm_recvmsg != NULL);
    if (!rm_recvmsg)
        return;
    rm_case("plain", u, v, &ua, 128, 0, 1);
    rm_case("plain-noctl", u, v, &ua, 0, 1, 1);
    rm_case("plain-short", u, v, &ua, 8, 0, 1);
    ioctlsocket(u, FIONBIO, &one);
    rm_case("plain-empty", u, v, &ua, 128, 0, 0);
    ioctlsocket(u, FIONBIO, &zero);
    rm_opt("pktinfo", u, IPPROTO_IP, IP_PKTINFO, 1);
    rm_case("pktinfo", u, v, &ua, 128, 0, 1);
    rm_case("pktinfo-noctl", u, v, &ua, 0, 1, 1);
    rm_case("pktinfo-short", u, v, &ua, 8, 0, 1);
    rm_case("pktinfo-exact", u, v, &ua, 28, 0, 1);
    ioctlsocket(u, FIONBIO, &one);
    rm_case("pktinfo-empty", u, v, &ua, 128, 0, 0);
    ioctlsocket(u, FIONBIO, &zero);
    rm_opt("recvecn", u, IPPROTO_IP, IP_RECVECN, 1);
    rm_case("pktinfo-ecn", u, v, &ua, 128, 0, 1);
    rm_opt("coalesced", u, IPPROTO_UDP, UDP_RECV_MAX_COALESCED_SIZE, 65527);
    rm_case("pktinfo-ecn-coalesced", u, v, &ua, 128, 0, 1);
    rm_opt("pktinfo-off", u, IPPROTO_IP, IP_PKTINFO, 0);
    rm_case("ecn-coalesced", u, v, &ua, 128, 0, 1);
    rm_opt("recvecn-off", u, IPPROTO_IP, IP_RECVECN, 0);
    rm_case("coalesced", u, v, &ua, 128, 0, 1);
    rm_data_len = 2;
    rm_case("trunc", u, v, &ua, 128, 0, 1);
    rm_opt("trunc-pktinfo", u, IPPROTO_IP, IP_PKTINFO, 1);
    rm_case("trunc-pktinfo", u, v, &ua, 128, 0, 1);
    rm_data_len = sizeof rm_data;
    closesocket(u);
    u = ev_udp(&ua);
    rm_overlapped("ov-plain", u, v, &ua, 0);
    rm_overlapped("ov-plain-pend", u, v, &ua, 1);
    rm_opt("ov-pktinfo", u, IPPROTO_IP, IP_PKTINFO, 1);
    rm_overlapped("ov-pktinfo", u, v, &ua, 0);
    rm_overlapped("ov-pktinfo-pend", u, v, &ua, 1);
    closesocket(u);
    u = ev_udp(&ua);
    rm_data_len = 2;
    rm_overlapped("ov-trunc", u, v, &ua, 0);
    rm_overlapped("ov-trunc-pend", u, v, &ua, 1);
    rm_data_len = sizeof rm_data;
    closesocket(u);
    closesocket(v);
    printf("rm-done\n");
}

/* Round pk1550 (#1550): the control data WSARecvMsg gives with the packet
 * information and the other per-datagram options QUIC stacks ask for. A
 * blocking WSARecvMsg of a datagram "pk" into a 128-byte control buffer
 * filled with 0xCC, the socket bound to the wildcard, to 127.0.0.1 or to the
 * machine's own address ("own", the first IPv4 address of its name that is
 * not 127.x), sent to 127.0.0.1, 127.0.0.2 or the own address. Each line:
 * the return, error, count, flags, Control.len, the sender, each message
 * (level, type, cmsg_len and offset; packet information as its address and
 * interface index, "lo" GetBestInterface of 127.0.0.1, "ownif" that of the
 * own address; other data as hex), and the raw bytes when no own address is
 * in them. Then setsockopt/getsockopt of IP_PKTINFO, IP_RECVECN, IP_RECVTOS,
 * IP_TOS, IP_DONTFRAGMENT, IP_MTU_DISCOVER and the IPv6 options on an IPv4
 * socket, an IPv6 socket's IPV6_PKTINFO and IPV6_RECVTCLASS from ::1, and a
 * control buffer with room for the first message only. Loopback only. */
#include <iphlpapi.h>
#pragma comment(lib, "iphlpapi.lib")
#ifndef IP_RECVTOS
#define IP_RECVTOS 40
#endif
#ifndef IP_MTU_DISCOVER
#define IP_MTU_DISCOVER 71
#endif
#ifndef IPV6_RECVTCLASS
#define IPV6_RECVTCLASS 40
#endif

static LPFN_WSARECVMSG pk_recvmsg;
static ULONG pk_own, pk_lo_if, pk_own_if;

static const char *pk_addr(ULONG a, char *out)
{
    unsigned char *b = (unsigned char *)&a;
    if (pk_own && a == pk_own)
        return "own";
    sprintf(out, "%u.%u.%u.%u", b[0], b[1], b[2], b[3]);
    return out;
}

static const char *pk_if(ULONG i, char *out)
{
    if (i == pk_lo_if)
        return "lo";
    if (i == pk_own_if)
        return "ownif";
    sprintf(out, "%lu", (unsigned long)i);
    return out;
}

static SOCKET pk_udp(ULONG address, struct sockaddr_in *sa)
{
    SOCKET u = socket(AF_INET, SOCK_DGRAM, 0);
    int len = sizeof *sa;
    DWORD ms = 2000;
    ZeroMemory(sa, sizeof *sa);
    sa->sin_family = AF_INET;
    sa->sin_addr.s_addr = address;
    bind(u, (struct sockaddr *)sa, sizeof *sa);
    getsockname(u, (struct sockaddr *)sa, &len);
    setsockopt(u, SOL_SOCKET, SO_RCVTIMEO, (const char *)&ms, sizeof ms);
    return u;
}

static void pk_opt(const char *label, SOCKET u, int level, int name, DWORD value)
{
    int r = setsockopt(u, level, name, (const char *)&value, sizeof value), r2, gle2;
    DWORD got = 0xdeadbeef;
    int len = sizeof got;
    int gle = r ? WSAGetLastError() : 0;
    r2 = getsockopt(u, level, name, (char *)&got, &len);
    gle2 = r2 ? WSAGetLastError() : 0;
    printf("pk-opt-%s set=%d gle=%d get=%d gle=%d value=0x%lx len=%d\n", label, r, gle, r2, gle2, (unsigned long)got, len);
}

/* A datagram to `to` (port of r) from s, received by r into `room` bytes. */
static void pk_case(const char *label, SOCKET r, SOCKET s, ULONG to, ULONG room)
{
    unsigned char ctl[128];
    char data[16], t1[32], t2[32];
    struct sockaddr_in from, dest, mine;
    int mlen = sizeof mine, ret, gle, raw = 1;
    WSABUF wb;
    WSAMSG m;
    DWORD n = 0xdead;
    WSACMSGHDR *h;
    ULONG i;
    getsockname(r, (struct sockaddr *)&mine, &mlen);
    ZeroMemory(&dest, sizeof dest);
    dest.sin_family = AF_INET;
    dest.sin_addr.s_addr = to;
    dest.sin_port = mine.sin_port;
    sendto(s, "pk", 2, 0, (struct sockaddr *)&dest, sizeof dest);
    Sleep(50);
    memset(ctl, 0xCC, sizeof ctl);
    memset(&from, 0, sizeof from);
    wb.buf = data;
    wb.len = sizeof data;
    ZeroMemory(&m, sizeof m);
    m.name = (struct sockaddr *)&from;
    m.namelen = sizeof from;
    m.lpBuffers = &wb;
    m.dwBufferCount = 1;
    m.Control.buf = (char *)ctl;
    m.Control.len = room;
    ret = pk_recvmsg(r, &m, &n, NULL, NULL);
    gle = ret ? WSAGetLastError() : 0;
    printf("pk-%s ret=%d gle=%d bytes=%lu flags=0x%lx ctllen=%lu from=%s msgs=", label, ret, gle, (unsigned long)n,
           (unsigned long)m.dwFlags, (unsigned long)m.Control.len, pk_addr(from.sin_addr.s_addr, t1));
    /* (Only what a receive that took a datagram wrote: one that failed
     * leaves the WSAMSG as it was, 0xCC headers.) */
    if (ret == 0 && m.Control.len <= room) {
        for (h = WSA_CMSG_FIRSTHDR(&m); h; h = WSA_CMSG_NXTHDR(&m, h)) {
            unsigned char *d = WSA_CMSG_DATA(h);
            printf("[at=%u level=%d type=%d len=%lu", (unsigned)((unsigned char *)h - ctl), h->cmsg_level, h->cmsg_type,
                   (unsigned long)h->cmsg_len);
            if (h->cmsg_level == IPPROTO_IP && h->cmsg_type == IP_PKTINFO) {
                IN_PKTINFO *p = (IN_PKTINFO *)d;
                printf(" addr=%s if=%s", pk_addr(p->ipi_addr.s_addr, t1), pk_if(p->ipi_ifindex, t2));
                if (pk_own && p->ipi_addr.s_addr == pk_own)
                    raw = 0;
            } else if (h->cmsg_level == IPPROTO_IPV6 && h->cmsg_type == IPV6_PKTINFO) {
                IN6_PKTINFO *p = (IN6_PKTINFO *)d;
                printf(" addr6=");
                for (i = 0; i < 16; i++)
                    printf("%02x", p->ipi6_addr.s6_addr[i]);
                printf(" if=%s", pk_if(p->ipi6_ifindex, t2));
            } else {
                printf(" data=");
                for (i = 0; i < h->cmsg_len - WSA_CMSG_LEN(0); i++)
                    printf("%02x", d[i]);
            }
            printf("]");
        }
    }
    printf(" raw=");
    if (raw)
        for (i = 0; i < (m.Control.len < sizeof ctl ? m.Control.len : sizeof ctl) + 4 && i < sizeof ctl; i++)
            printf("%02x", ctl[i]);
    else
        printf("(own)");
    printf("\n");
}

/* An overlapped WSARecvMsg (an event) into `room` bytes of control
 * buffer, the datagram there first or (`pend`) sent after the call: the
 * call, then once it ended WSAGetOverlappedResult's answer, Internal and
 * the WSAMSG. */
static void pk_ov(const char *label, SOCKET r, SOCKET s, ULONG to, ULONG room, int pend)
{
    unsigned char ctl[128];
    char data[16];
    struct sockaddr_in from, dest, mine;
    int mlen = sizeof mine, ret, gle;
    WSABUF wb;
    WSAMSG m;
    WSAOVERLAPPED ov;
    DWORD n = 0xdead, n2 = 0xdead, flags = 0, i, at;
    BOOL ok;
    getsockname(r, (struct sockaddr *)&mine, &mlen);
    ZeroMemory(&dest, sizeof dest);
    dest.sin_family = AF_INET;
    dest.sin_addr.s_addr = to;
    dest.sin_port = mine.sin_port;
    if (!pend) {
        sendto(s, "pk", 2, 0, (struct sockaddr *)&dest, sizeof dest);
        Sleep(50);
    }
    memset(ctl, 0xCC, sizeof ctl);
    wb.buf = data;
    wb.len = sizeof data;
    ZeroMemory(&m, sizeof m);
    m.name = (struct sockaddr *)&from;
    m.namelen = sizeof from;
    m.lpBuffers = &wb;
    m.dwBufferCount = 1;
    m.Control.buf = (char *)ctl;
    m.Control.len = room;
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = WSACreateEvent();
    ret = pk_recvmsg(r, &m, &n, &ov, NULL);
    gle = ret ? WSAGetLastError() : 0;
    printf("pk-%s ret=%d gle=%d bytes=%lu flags=0x%lx ctllen=%lu\n", label, ret, gle, (unsigned long)n, (unsigned long)m.dwFlags,
           (unsigned long)m.Control.len);
    if (pend) {
        sendto(s, "pk", 2, 0, (struct sockaddr *)&dest, sizeof dest);
        Sleep(50);
    }
    at = WaitForSingleObject(ov.hEvent, 2000);
    ok = WSAGetOverlappedResult(r, &ov, &n2, FALSE, &flags);
    printf("pk-%s-result wait=%lu ok=%d gle=%d bytes=%lu flags=0x%lx internal=0x%lx high=%lu ctllen=%lu msgflags=0x%lx raw=", label,
           (unsigned long)at, ok, ok ? 0 : WSAGetLastError(), (unsigned long)n2, (unsigned long)flags, (unsigned long)ov.Internal,
           (unsigned long)ov.InternalHigh, (unsigned long)m.Control.len, (unsigned long)m.dwFlags);
    for (i = 0; i < room + 4 && i < sizeof ctl; i++)
        printf("%02x", ctl[i]);
    printf("\n");
    WSACloseEvent(ov.hEvent);
}

static void pk_v6(void)
{
    SOCKET r = socket(AF_INET6, SOCK_DGRAM, 0), s = socket(AF_INET6, SOCK_DGRAM, 0);
    struct sockaddr_in6 a;
    int len = sizeof a, one = 1, r1, r2, ret, gle;
    unsigned char ctl[128];
    char data[16];
    WSABUF wb;
    WSAMSG m;
    DWORD n = 0xdead, ms = 2000;
    ULONG i;
    ZeroMemory(&a, sizeof a);
    a.sin6_family = AF_INET6;
    a.sin6_addr.s6_addr[15] = 1;
    bind(r, (struct sockaddr *)&a, sizeof a);
    getsockname(r, (struct sockaddr *)&a, &len);
    setsockopt(r, SOL_SOCKET, SO_RCVTIMEO, (const char *)&ms, sizeof ms);
    r1 = setsockopt(r, IPPROTO_IPV6, IPV6_PKTINFO, (const char *)&one, sizeof one);
    r2 = setsockopt(r, IPPROTO_IPV6, IPV6_RECVTCLASS, (const char *)&one, sizeof one);
    printf("pk-v6-opts pktinfo=%d tclass=%d gle=%d\n", r1, r2, (r1 || r2) ? WSAGetLastError() : 0);
    sendto(s, "pk", 2, 0, (struct sockaddr *)&a, sizeof a);
    Sleep(50);
    memset(ctl, 0xCC, sizeof ctl);
    wb.buf = data;
    wb.len = sizeof data;
    ZeroMemory(&m, sizeof m);
    m.name = (struct sockaddr *)&a;
    m.namelen = sizeof a;
    m.lpBuffers = &wb;
    m.dwBufferCount = 1;
    m.Control.buf = (char *)ctl;
    m.Control.len = sizeof ctl;
    ret = pk_recvmsg(r, &m, &n, NULL, NULL);
    gle = ret ? WSAGetLastError() : 0;
    printf("pk-v6 ret=%d gle=%d bytes=%lu flags=0x%lx ctllen=%lu raw=", ret, gle, (unsigned long)n, (unsigned long)m.dwFlags,
           (unsigned long)m.Control.len);
    for (i = 0; i < m.Control.len + 4 && i < sizeof ctl; i++)
        printf("%02x", ctl[i]);
    printf(" lo=%s\n", pk_lo_if == 1 ? "1" : "other");
    closesocket(r);
    closesocket(s);
}

static void pk1550(void)
{
    WSADATA wsa;
    GUID g = WSAID_WSARECVMSG;
    DWORD got = 0;
    struct sockaddr_in ra, sa;
    struct addrinfo hints, *list = NULL, *ai;
    char host[256];
    SOCKET r, s, t;
    ULONG lo = htonl(INADDR_LOOPBACK), lo2 = htonl(0x7f000002);
    WSAStartup(MAKEWORD(2, 2), &wsa);
    t = socket(AF_INET, SOCK_DGRAM, 0);
    if (WSAIoctl(t, SIO_GET_EXTENSION_FUNCTION_POINTER, &g, sizeof g, &pk_recvmsg, sizeof pk_recvmsg, &got, NULL, NULL))
        pk_recvmsg = NULL;
    closesocket(t);
    printf("pk-start recvmsg=%d\n", pk_recvmsg != NULL);
    if (!pk_recvmsg)
        return;
    ZeroMemory(&hints, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_DGRAM;
    if (!gethostname(host, sizeof host) && !getaddrinfo(host, NULL, &hints, &list))
        for (ai = list; ai && !pk_own; ai = ai->ai_next) {
            ULONG a = ((struct sockaddr_in *)ai->ai_addr)->sin_addr.s_addr;
            if ((ntohl(a) >> 24) != 127)
                pk_own = a;
        }
    if (list)
        freeaddrinfo(list);
    GetBestInterface(lo, &pk_lo_if);
    if (pk_own)
        GetBestInterface(pk_own, &pk_own_if);
    printf("pk-machine own=%d lo_if=%lu own_if_is_lo=%d\n", pk_own != 0, (unsigned long)pk_lo_if, pk_own_if == pk_lo_if);

    /* Bound to the wildcard. */
    r = pk_udp(INADDR_ANY, &ra);
    s = pk_udp(INADDR_ANY, &sa);
    pk_opt("pktinfo", r, IPPROTO_IP, IP_PKTINFO, 1);
    pk_case("any-lo", r, s, lo, 128);
    pk_case("any-lo2", r, s, lo2, 128);
    if (pk_own)
        pk_case("any-own", r, s, pk_own, 128);
    pk_opt("pktinfo-2", r, IPPROTO_IP, IP_PKTINFO, 2);
    pk_case("any-lo-2", r, s, lo, 128);
    pk_opt("pktinfo-off", r, IPPROTO_IP, IP_PKTINFO, 0);
    pk_case("any-lo-off", r, s, lo, 128);
    closesocket(s);
    /* A sender bound to 127.0.0.1 and to the own address. */
    s = pk_udp(lo, &sa);
    pk_opt("pktinfo-on", r, IPPROTO_IP, IP_PKTINFO, 1);
    pk_case("any-lo-from-lo", r, s, lo, 128);
    if (pk_own)
        pk_case("any-own-from-lo", r, s, pk_own, 128);
    closesocket(s);
    if (pk_own) {
        s = pk_udp(pk_own, &sa);
        pk_case("any-own-from-own", r, s, pk_own, 128);
        pk_case("any-lo-from-own", r, s, lo, 128);
        closesocket(s);
    }
    closesocket(r);
    /* Bound to 127.0.0.1 and to the own address. */
    s = pk_udp(INADDR_ANY, &sa);
    r = pk_udp(lo, &ra);
    pk_opt("lo-pktinfo", r, IPPROTO_IP, IP_PKTINFO, 1);
    pk_case("lo-lo", r, s, lo, 128);
    closesocket(r);
    if (pk_own) {
        r = pk_udp(pk_own, &ra);
        pk_opt("own-pktinfo", r, IPPROTO_IP, IP_PKTINFO, 1);
        pk_case("own-own", r, s, pk_own, 128);
        closesocket(r);
    }
    /* The other options, alone and together (their order). */
    r = pk_udp(lo, &ra);
    pk_opt("recvtos", r, IPPROTO_IP, IP_RECVTOS, 1);
    pk_case("tos", r, s, lo, 128);
    pk_opt("tos-pktinfo", r, IPPROTO_IP, IP_PKTINFO, 1);
    pk_opt("tos-recvecn", r, IPPROTO_IP, IP_RECVECN, 1);
    pk_case("tos-pktinfo-ecn", r, s, lo, 128);
    pk_opt("sender-tos", s, IPPROTO_IP, IP_TOS, 0x28);
    pk_case("tos-sent", r, s, lo, 128);
    pk_case("room-first", r, s, lo, sizeof(void *) == 8 ? 24 : 20);
    pk_case("room-two", r, s, lo, sizeof(void *) == 8 ? 48 : 36);
    pk_case("room-header", r, s, lo, sizeof(void *) == 8 ? 16 : 12);
    pk_case("room-mid", r, s, lo, sizeof(void *) == 8 ? 20 : 16);
    pk_case("room-4", r, s, lo, 4);
    pk_ov("ov-room-8", r, s, lo, 8, 0);
    pk_ov("ov-room-8-pend", r, s, lo, 8, 1);
    pk_ov("ov-room-full", r, s, lo, 128, 0);
    pk_opt("recvtos-off", r, IPPROTO_IP, IP_RECVTOS, 0);
    pk_opt("recvecn-off", r, IPPROTO_IP, IP_RECVECN, 0);
    pk_opt("dontfragment", r, IPPROTO_IP, IP_DONTFRAGMENT, 1);
    pk_opt("dontfragment-off", r, IPPROTO_IP, IP_DONTFRAGMENT, 0);
    pk_opt("mtu-discover", r, IPPROTO_IP, IP_MTU_DISCOVER, 1);
    pk_opt("v6-pktinfo-on-v4", r, IPPROTO_IPV6, IPV6_PKTINFO, 1);
    pk_opt("v6-recvtclass-on-v4", r, IPPROTO_IPV6, IPV6_RECVTCLASS, 1);
    pk_case("after-opts", r, s, lo, 128);
    closesocket(r);
    closesocket(s);
    /* A TCP socket's IP_PKTINFO. */
    t = socket(AF_INET, SOCK_STREAM, 0);
    pk_opt("tcp-pktinfo", t, IPPROTO_IP, IP_PKTINFO, 1);
    closesocket(t);
    pk_v6();
    printf("pk-done\n");
}
