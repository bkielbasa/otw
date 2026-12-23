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

int main(void)
{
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
    return 0;
}
