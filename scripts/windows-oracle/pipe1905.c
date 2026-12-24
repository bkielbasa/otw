/* What a pipe client waiting for a reply gets when the server writes the
 * reply and disconnects at once (#1905: Crashpad's handler answers a
 * client's TransactNamedPipe with WriteFile then DisconnectNamedPipe,
 * no FlushFileBuffers between):
 *
 * - wait-read: a client blocked in ReadFile when the server writes one
 *   message and disconnects; then its next ReadFile.
 * - wait-read2: the same with two messages written before the
 *   disconnect.
 * - late-read: a client that reads only after the write and the
 *   disconnect.
 * - transact: a client in TransactNamedPipe; the server reads the
 *   request, writes the reply and disconnects.
 * - transact-child: the same with the client in a child process.
 * - bytes-wait: a byte pipe, a client blocked in ReadFile of 64 bytes,
 *   two writes then the disconnect; its reads after.
 * - ov-read: a client's overlapped ReadFile pending when the server
 *   writes and disconnects.
 *
 * cl /nologo /W3 /MT pipe1905.c
 * `pipe1905 child NAME` is the child it starts.
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

static wchar_t pipe_name[128];
static HANDLE ready;

struct client {
    const char *label;
    int transact;
    int late;
    int reads;
    int overlapped;
};

static void show_read(const char *label, int n, BOOL r, DWORD gle, DWORD got, const char *buf)
{
    printf("%s read%d ret=%d gle=%lu got=%lu text=%.*s\n", label, n, r, r ? 0 : gle, got, (int)(got < 64 ? got : 64), buf);
}

static DWORD WINAPI client_proc(void *arg)
{
    struct client *c = (struct client *)arg;
    char buf[64];
    DWORD got = 0, mode = PIPE_READMODE_MESSAGE;
    BOOL r;
    int i;
    HANDLE h = CreateFileW(pipe_name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING,
                           c->overlapped ? FILE_FLAG_OVERLAPPED : 0, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        printf("%s open gle=%lu\n", c->label, GetLastError());
        SetEvent(ready);
        return 0;
    }
    if (c->transact) {
        SetNamedPipeHandleState(h, &mode, NULL, NULL);
        SetEvent(ready);
        memset(buf, 0, sizeof buf);
        SetLastError(0xBEEF);
        r = TransactNamedPipe(h, "request-36-bytes-long-xxxxxxxxxxxxxx", 36, buf, 12, &got, NULL);
        printf("%s transact ret=%d gle=%lu got=%lu text=%.*s\n", c->label, r, r ? 0 : GetLastError(), got, (int)got, buf);
        SetLastError(0xBEEF);
        r = ReadFile(h, buf, sizeof buf, &got, NULL);
        show_read(c->label, 2, r, GetLastError(), got, buf);
        CloseHandle(h);
        return 0;
    }
    if (c->overlapped) {
        OVERLAPPED ov;
        memset(&ov, 0, sizeof ov);
        ov.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
        SetLastError(0xBEEF);
        r = ReadFile(h, buf, sizeof buf, NULL, &ov);
        printf("%s start ret=%d gle=%lu\n", c->label, r, GetLastError());
        SetEvent(ready);
        WaitForSingleObject(ov.hEvent, 5000);
        SetLastError(0xBEEF);
        r = GetOverlappedResult(h, &ov, &got, FALSE);
        printf("%s result ret=%d gle=%lu got=%lu internal=%llx text=%.*s\n", c->label, r, r ? 0 : GetLastError(), got,
               (unsigned long long)ov.Internal, (int)got, buf);
        CloseHandle(h);
        return 0;
    }
    if (c->late) {
        SetEvent(ready);
        Sleep(1000);
    } else {
        SetEvent(ready);
    }
    for (i = 1; i <= c->reads; i++) {
        memset(buf, 0, sizeof buf);
        got = 0;
        SetLastError(0xBEEF);
        r = ReadFile(h, buf, sizeof buf, &got, NULL);
        show_read(c->label, i, r, GetLastError(), got, buf);
    }
    CloseHandle(h);
    return 0;
}

static HANDLE server(DWORD type)
{
    static int n;
    swprintf(pipe_name, 128, L"\\\\.\\pipe\\pipe1905-%lu-%d", GetCurrentProcessId(), ++n);
    return CreateNamedPipeW(pipe_name, PIPE_ACCESS_DUPLEX, type | PIPE_WAIT, 2, 512, 512, 0, NULL);
}

/* One case: the client started, the server connected; `writes` written
 * once the client waits, then the disconnect at once. */
static void run(struct client *c, DWORD type, int writes, int read_request, HANDLE child_process)
{
    HANDLE s = server(type);
    HANDLE t = NULL;
    BOOL r;
    DWORD n;
    char request[64];
    ResetEvent(ready);
    if (child_process == NULL) {
        t = CreateThread(NULL, 0, client_proc, c, 0, NULL);
    }
    r = ConnectNamedPipe(s, NULL);
    printf("%s connect ret=%d gle=%lu\n", c->label, r, r ? 0 : GetLastError());
    if (child_process == NULL) {
        WaitForSingleObject(ready, 5000);
    }
    Sleep(300);
    if (read_request) {
        r = ReadFile(s, request, sizeof request, &n, NULL);
        printf("%s server-read ret=%d got=%lu\n", c->label, r, n);
    }
    r = WriteFile(s, "reply-12byte", 12, &n, NULL);
    printf("%s write1 ret=%d gle=%lu wrote=%lu\n", c->label, r, r ? 0 : GetLastError(), n);
    if (writes > 1) {
        r = WriteFile(s, "two-5", 5, &n, NULL);
        printf("%s write2 ret=%d gle=%lu wrote=%lu\n", c->label, r, r ? 0 : GetLastError(), n);
    }
    r = DisconnectNamedPipe(s);
    printf("%s disconnect ret=%d gle=%lu\n", c->label, r, r ? 0 : GetLastError());
    if (t) {
        WaitForSingleObject(t, 10000);
        CloseHandle(t);
    } else {
        WaitForSingleObject(child_process, 10000);
    }
    CloseHandle(s);
}

int main(int argc, char **argv)
{
    struct client wait_read = {"wait-read", 0, 0, 2, 0};
    struct client wait_read2 = {"wait-read2", 0, 0, 3, 0};
    struct client late_read = {"late-read", 0, 1, 1, 0};
    struct client transact = {"transact", 1, 0, 0, 0};
    struct client bytes_wait = {"bytes-wait", 0, 0, 3, 0};
    struct client ov_read = {"ov-read", 0, 0, 0, 1};
    if (argc > 2 && strcmp(argv[1], "child") == 0) {
        struct client child = {"transact-child", 1, 0, 0, 0};
        MultiByteToWideChar(CP_ACP, 0, argv[2], -1, pipe_name, 128);
        ready = CreateEventW(NULL, TRUE, FALSE, NULL);
        client_proc(&child);
        return 0;
    }
    ready = CreateEventW(NULL, TRUE, FALSE, NULL);
    run(&wait_read, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 1, 0, NULL);
    run(&wait_read2, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 2, 0, NULL);
    run(&late_read, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 1, 0, NULL);
    run(&transact, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 1, 1, NULL);
    run(&bytes_wait, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE, 2, 0, NULL);
    run(&ov_read, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 1, 0, NULL);
    {
        /* The client in a child process: the server end made first, the
         * child started with its name. */
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        char line[400], module[MAX_PATH];
        struct client c = {"transact-child", 1, 0, 0, 0};
        HANDLE s = server(PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE);
        BOOL r;
        DWORD n;
        char request[64];
        GetModuleFileNameA(NULL, module, MAX_PATH);
        sprintf(line, "\"%s\" child %ls", module, pipe_name);
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
            printf("transact-child spawn gle=%lu\n", GetLastError());
            return 1;
        }
        fflush(stdout);
        r = ConnectNamedPipe(s, NULL);
        printf("%s connect ret=%d gle=%lu\n", c.label, r, r ? 0 : GetLastError());
        r = ReadFile(s, request, sizeof request, &n, NULL);
        printf("%s server-read ret=%d got=%lu\n", c.label, r, n);
        r = WriteFile(s, "reply-12byte", 12, &n, NULL);
        printf("%s write1 ret=%d wrote=%lu\n", c.label, r, n);
        r = DisconnectNamedPipe(s);
        printf("%s disconnect ret=%d\n", c.label, r);
        fflush(stdout);
        WaitForSingleObject(pi.hProcess, 10000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        CloseHandle(s);
    }
    return 0;
}
