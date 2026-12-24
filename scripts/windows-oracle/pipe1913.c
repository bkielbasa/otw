/* An overlapped ConnectNamedPipe of a pipe whose client is already there,
 * and GetOverlappedResult of an OVERLAPPED still marked pending whose event
 * the program set itself (#1913): CPython's multiprocessing.Pipe connects
 * the client with CreateFileW first, then ConnectNamedPipe(overlapped),
 * which says ERROR_PIPE_CONNECTED; CPython sets the event and calls
 * GetOverlappedResult(wait=TRUE).
 *
 * Built: cl /nologo /W3 pipe1913.c
 * Prints lines of
 *   CASE -> ret=R err=E internal=I high=H n=N
 */
#include <windows.h>
#include <stdio.h>

static void show(const char *what, BOOL ret, DWORD err, OVERLAPPED *ov, DWORD n)
{
    printf("%s -> ret=%d err=%lu internal=%#lx high=%lu n=%lu\n", what, ret, err,
        (unsigned long)ov->Internal, (unsigned long)ov->InternalHigh, n);
}

int main(void)
{
    const char *name = "\\\\.\\pipe\\otw-pipe1913";
    HANDLE server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT, 1, 0x10000, 0x10000, 0, NULL);
    HANDLE client = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
    OVERLAPPED ov;
    DWORD n = 77;
    BOOL ret;
    DWORD err;
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    printf("client %s\n", client == INVALID_HANDLE_VALUE ? "failed" : "open");

    SetLastError(0);
    ret = ConnectNamedPipe(server, &ov);
    err = GetLastError();
    show("connect-connected", ret, err, &ov, 0);
    printf("event after connect: %s\n", WaitForSingleObject(ov.hEvent, 0) == WAIT_OBJECT_0 ? "set" : "clear");

    SetLastError(0);
    ret = GetOverlappedResult(server, &ov, &n, FALSE);
    err = GetLastError();
    show("result-nowait", ret, err, &ov, n);

    SetEvent(ov.hEvent);
    n = 77;
    SetLastError(0);
    ret = GetOverlappedResult(server, &ov, &n, TRUE);
    err = GetLastError();
    show("result-wait-event-set", ret, err, &ov, n);

    /* An OVERLAPPED filled in by hand: still pending, its event set. */
    ZeroMemory(&ov, sizeof ov);
    ov.hEvent = CreateEventA(NULL, TRUE, TRUE, NULL);
    ov.Internal = 0x103; /* STATUS_PENDING */
    ov.InternalHigh = 5;
    n = 77;
    SetLastError(0);
    ret = GetOverlappedResult(server, &ov, &n, TRUE);
    err = GetLastError();
    show("hand-pending-event-set", ret, err, &ov, n);

    /* The same, pending and the event clear, without waiting. */
    ResetEvent(ov.hEvent);
    n = 77;
    SetLastError(0);
    ret = GetOverlappedResult(server, &ov, &n, FALSE);
    err = GetLastError();
    show("hand-pending-nowait", ret, err, &ov, n);

    /* A failure status by hand, the event set. */
    ov.Internal = 0xC000014B; /* STATUS_PIPE_BROKEN */
    SetEvent(ov.hEvent);
    n = 77;
    SetLastError(0);
    ret = GetOverlappedResult(server, &ov, &n, TRUE);
    err = GetLastError();
    show("hand-broken", ret, err, &ov, n);
    return 0;
}
