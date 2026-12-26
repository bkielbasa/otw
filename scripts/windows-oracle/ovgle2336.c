/* ovgle2336.c: which I/O calls set the last error when they succeed
 * (#2336). GetOverlappedResult that is TRUE sets it to 0 (the MSYS2
 * runtime reads it after); this asks the same of the calls around it:
 * each is made after SetLastError(0xdead) and prints what it returned
 * and the last error then (57005: left alone).
 *
 * A file opened for overlapped I/O and one that is not, a named pipe
 * with both ends in this process, a completion port, events.
 *
 * cl /nologo /W3 ovgle2336.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

static void say(const char *label, DWORD ret)
{
    DWORD gle = GetLastError();
    printf("%s ret=%lu gle=%lu\n", label, ret, gle);
}

#define ASK(label, call) do { DWORD r_; SetLastError(0xdead); r_ = (DWORD)(call); say(label, r_); } while (0)

static void CALLBACK routine(DWORD error, DWORD count, OVERLAPPED *ov)
{
    (void)error; (void)count; (void)ov;
}

int main(void)
{
    char path[MAX_PATH], buffer[64];
    DWORD n;
    OVERLAPPED ov, ov2;
    HANDLE file, plain, server, client, port, event, copy;
    ULONG_PTR key;
    OVERLAPPED *got;
    LARGE_INTEGER zero = {0};

    setvbuf(stdout, NULL, _IONBF, 0);
    printf("arch %d\n", (int)(sizeof(void *) * 8));
    GetTempPathA(MAX_PATH, path);
    strcat(path, "ovgle2336.data");

    /* A file opened for overlapped I/O. */
    file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 7, NULL, CREATE_ALWAYS, FILE_FLAG_OVERLAPPED, NULL);
    event = CreateEventA(NULL, TRUE, FALSE, NULL);
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    SetLastError(0xdead);
    {
        /* (TRUE at once or FALSE with ERROR_IO_PENDING: both are a
         * write under way to the calls after it.) */
        BOOL ok = WriteFile(file, "0123456789", 10, NULL, &ov);
        DWORD gle = GetLastError();
        printf("ov-file write %s\n", ok ? (gle == 0xdead ? "done, gle left" : "done, gle set") : gle == ERROR_IO_PENDING ? "pending" : "failed");
    }
    n = 77;
    ASK("ov-file result wait", GetOverlappedResult(file, &ov, &n, TRUE));
    printf("ov-file result n=%lu\n", n);
    ASK("ov-file result again", GetOverlappedResult(file, &ov, &n, FALSE));
    ASK("ov-file result ex", GetOverlappedResultEx(file, &ov, &n, 0, FALSE));
    ASK("ov-file result ex alertable", GetOverlappedResultEx(file, &ov, &n, 100, TRUE));
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    ReadFile(file, buffer, 4, NULL, &ov);
    ASK("ov-file read result", GetOverlappedResult(file, &ov, &n, TRUE));
    /* A read at the end of the file. */
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    ov.Offset = 10;
    SetLastError(0xdead);
    {
        BOOL ok = ReadFile(file, buffer, 4, NULL, &ov);
        DWORD gle = GetLastError();
        printf("ov-file read at end %s\n", ok ? "done" : gle == ERROR_IO_PENDING ? "pending" : gle == ERROR_HANDLE_EOF ? "eof" : "failed");
    }
    ASK("ov-file read at end result", GetOverlappedResult(file, &ov, &n, TRUE));
    /* An OVERLAPPED no call was made with: all zeros, and still pending. */
    memset(&ov2, 0, sizeof ov2);
    ASK("zero overlapped result", GetOverlappedResult(file, &ov2, &n, FALSE));
    ov2.Internal = 0x103;
    ASK("pending overlapped result", GetOverlappedResult(file, &ov2, &n, FALSE));
    ASK("pending overlapped result ex", GetOverlappedResultEx(file, &ov2, &n, 0, FALSE));
    ov2.Internal = 0xC0000011;
    ASK("eof overlapped result", GetOverlappedResult(file, &ov2, &n, FALSE));
    ov2.Internal = 0x80000005;
    ASK("overflow overlapped result", GetOverlappedResult(file, &ov2, &n, FALSE));
    ov2.Internal = 0xC0000120;
    ASK("cancelled overlapped result", GetOverlappedResult(file, &ov2, &n, FALSE));
    ov2.Internal = 0;
    ASK("zero overlapped bad handle", GetOverlappedResult((HANDLE)(ULONG_PTR)0x7FF8, &ov2, &n, FALSE));
    ASK("ov-file cancel none", CancelIo(file));
    ASK("ov-file cancel ex none", CancelIoEx(file, NULL));
    ASK("ov-file flush", FlushFileBuffers(file));
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    ASK("ov-file lock", LockFileEx(file, LOCKFILE_EXCLUSIVE_LOCK, 0, 4, 0, &ov));
    ASK("ov-file unlock", UnlockFileEx(file, 0, 4, 0, &ov));
    memset(&ov, 0, sizeof ov);
    ASK("ov-file write ex", WriteFileEx(file, "ab", 2, &ov, routine));
    ASK("ov-file sleep alertable", SleepEx(1000, TRUE));
    memset(&ov, 0, sizeof ov);
    ASK("ov-file read ex", ReadFileEx(file, buffer, 2, &ov, routine));
    ASK("ov-file sleep alertable again", SleepEx(1000, TRUE));
    CloseHandle(file);

    /* A file opened without. */
    plain = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 7, NULL, OPEN_EXISTING, 0, NULL);
    ASK("file write", WriteFile(plain, "abcd", 4, &n, NULL));
    ASK("file seek", SetFilePointer(plain, 0, NULL, FILE_BEGIN));
    ASK("file seek ex", SetFilePointerEx(plain, zero, NULL, FILE_BEGIN));
    ASK("file read", ReadFile(plain, buffer, 4, &n, NULL));
    ASK("file seek end", SetFilePointer(plain, 0, NULL, FILE_END));
    ASK("file read at end", ReadFile(plain, buffer, 4, &n, NULL));
    printf("file read at end n=%lu\n", n);
    ASK("file size", GetFileSize(plain, NULL));
    ASK("file size ex", GetFileSizeEx(plain, &zero));
    ASK("file type", GetFileType(plain));
    ASK("file flush", FlushFileBuffers(plain));
    ASK("file set end", SetEndOfFile(plain));
    ASK("file lock", LockFile(plain, 0, 0, 4, 0));
    ASK("file unlock", UnlockFile(plain, 0, 0, 4, 0));
    memset(&ov, 0, sizeof ov);
    ASK("file write overlapped", WriteFile(plain, "abcd", 4, &n, &ov));
    ASK("file write overlapped result", GetOverlappedResult(plain, &ov, &n, FALSE));
    memset(&ov, 0, sizeof ov);
    ASK("file read overlapped", ReadFile(plain, buffer, 4, &n, &ov));
    ASK("file read overlapped result", GetOverlappedResult(plain, &ov, &n, TRUE));
    ASK("file cancel", CancelIo(plain));
    ASK("file cancel ex", CancelIoEx(plain, NULL));
    ASK("file duplicate", DuplicateHandle(GetCurrentProcess(), plain, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS));
    ASK("file close copy", CloseHandle(copy));
    ASK("file close", CloseHandle(plain));
    ASK("file delete", DeleteFileA(path));

    /* A named pipe, both ends overlapped. */
    server = CreateNamedPipeA("\\\\.\\pipe\\otw-ovgle2336", PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 1, 512, 512, 0, NULL);
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    ResetEvent(event);
    ASK("pipe connect", ConnectNamedPipe(server, &ov));
    ASK("pipe connect result early", GetOverlappedResult(server, &ov, &n, FALSE));
    ASK("pipe open client", (client = CreateFileA("\\\\.\\pipe\\otw-ovgle2336", GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL)) != INVALID_HANDLE_VALUE);
    ASK("pipe connect result", GetOverlappedResult(server, &ov, &n, TRUE));
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    ResetEvent(event);
    ASK("pipe connect again", ConnectNamedPipe(server, &ov));
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    ResetEvent(event);
    ASK("pipe read", ReadFile(server, buffer, 8, NULL, &ov));
    ASK("pipe read result early", GetOverlappedResult(server, &ov, &n, FALSE));
    memset(&ov2, 0, sizeof ov2);
    ASK("pipe write", WriteFile(client, "hello", 5, &n, &ov2));
    ASK("pipe write result", GetOverlappedResult(client, &ov2, &n, FALSE));
    ASK("pipe read wait", WaitForSingleObject(event, 1000));
    ASK("pipe read result", GetOverlappedResult(server, &ov, &n, FALSE));
    printf("pipe read result n=%lu\n", n);
    memset(&ov2, 0, sizeof ov2);
    WriteFile(client, "more", 4, &n, &ov2);
    ASK("pipe peek", PeekNamedPipe(server, buffer, 8, &n, NULL, NULL));
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    ASK("pipe read ready", ReadFile(server, buffer, 8, &n, &ov));
    ASK("pipe read ready result", GetOverlappedResult(server, &ov, &n, FALSE));
    ASK("pipe peek empty", PeekNamedPipe(server, buffer, 8, &n, NULL, NULL));
    /* A read under way, cancelled. */
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    ResetEvent(event);
    ReadFile(server, buffer, 8, NULL, &ov);
    ASK("pipe cancel ex", CancelIoEx(server, &ov));
    ASK("pipe cancelled result", GetOverlappedResult(server, &ov, &n, TRUE));
    ASK("pipe cancel ex none", CancelIoEx(server, &ov));
    ReadFile(server, buffer, 8, NULL, &ov);
    ASK("pipe cancel", CancelIo(server));
    ASK("pipe cancelled result again", GetOverlappedResult(server, &ov, &n, TRUE));
    n = PIPE_READMODE_BYTE;
    ASK("pipe set state", SetNamedPipeHandleState(client, &n, NULL, NULL));
    ASK("pipe info", GetNamedPipeInfo(server, &n, NULL, NULL, NULL));
    ASK("pipe flush", FlushFileBuffers(server));
    ASK("pipe disconnect", DisconnectNamedPipe(server));
    ASK("pipe close client", CloseHandle(client));
    ASK("pipe close server", CloseHandle(server));

    /* A completion port. */
    ASK("port create", (port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1)) != NULL);
    ASK("port post", PostQueuedCompletionStatus(port, 5, 7, NULL));
    ASK("port get", GetQueuedCompletionStatus(port, &n, &key, &got, 0));
    ASK("port get none", GetQueuedCompletionStatus(port, &n, &key, &got, 0));
    PostQueuedCompletionStatus(port, 5, 7, NULL);
    {
        OVERLAPPED_ENTRY entries[2];
        ULONG count = 0;
        ASK("port get ex", GetQueuedCompletionStatusEx(port, entries, 2, &count, 0, FALSE));
        ASK("port get ex none", GetQueuedCompletionStatusEx(port, entries, 2, &count, 0, FALSE));
    }
    ASK("port close", CloseHandle(port));

    /* Events and waits. */
    ASK("event set", SetEvent(event));
    ASK("event wait", WaitForSingleObject(event, 0));
    ASK("event reset", ResetEvent(event));
    ASK("event wait timeout", WaitForSingleObject(event, 0));
    ASK("event wait many timeout", WaitForMultipleObjects(1, &event, FALSE, 0));
    ASK("event close", CloseHandle(event));
    printf("done\n");
    return 0;
}
