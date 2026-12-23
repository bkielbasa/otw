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
static int sock_child(void);
static void share1551(void);
static int share_child(int argc, char **argv);

int main(int argc, char **argv)
{
    if (argc > 1 && !strncmp(argv[1], "share-", 6))
        return share_child(argc, argv);
    if (argc > 1)
        return sock_child();
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    g_main = GetCurrentThreadId();
    g_event = CreateEventA(NULL, TRUE, FALSE, NULL);
    files();
    pipes();
    sockets();
    printf("calls=%ld\n", g_calls);
    iocp1517();
    ex1531();
    sock1529();
    share1551();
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
