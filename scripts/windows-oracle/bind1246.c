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
    return 0;
}
