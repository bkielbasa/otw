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
    return 0;
}
