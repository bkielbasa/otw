/* What libuv's pipe reads get from Windows when the pipe's other end
 * goes away (#2131: VS Code's agent host reads its child's stdio pipe,
 * the child exits, and libuv reports `read UNKNOWN` where Windows gives
 * it EOF). libuv (src/win/pipe.c) reads an overlapped pipe with a
 * zero-byte ReadFile bound to its completion port, takes the completion's
 * OVERLAPPED.Internal (an NTSTATUS) and turns it into a Win32 error with
 * ntdll's RtlNtStatusToDosError; a ReadFile that fails at once is stored
 * as NTSTATUS_FROM_WIN32(GetLastError()) and turned back the same way.
 *
 * - status: RtlNtStatusToDosError of every status in a few ranges (only
 *   those whose answer is not ERROR_MR_MID_NOT_FOUND, 317), of
 *   FACILITY_NTWIN32 statuses (0xC007xxxx, 0x8007xxxx, 0x4007xxxx) and
 *   of HRESULT_FROM_WIN32 values; and the last error it leaves.
 * - shapes: a server end made as libuv makes it (CreateNamedPipeW,
 *   FILE_FLAG_OVERLAPPED, bound to a port) with its client end:
 *   pending-zero (a zero-byte read pending when the client closes),
 *   late-zero (a zero-byte read after the close), late-data (a 64-byte
 *   overlapped read after the close), data-then-close (5 bytes written,
 *   the client closed, then reads), child-exit (the client end inherited
 *   by a child process that exits), sync-zero (a zero-byte read on a
 *   pipe opened without FILE_FLAG_OVERLAPPED), peek (PeekNamedPipe after
 *   the close), ntread (NtReadFile after the close). Each prints what
 *   the call returned, its last error, the OVERLAPPED's Internal and
 *   InternalHigh, and GetQueuedCompletionStatus's answer.
 * - dlls (`pipe2131 dlls`): whether the system DLLs copilot-runtime's
 *   runtime.node imports and OTW lacked load by name, with the function.
 *
 * cl /nologo /W3 /MT pipe2131.c
 * `pipe2131 child` is the child it starts (it exits at once).
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef ULONG (WINAPI *to_dos_fn)(LONG);
typedef struct { union { LONG Status; PVOID Pointer; }; ULONG_PTR Information; } IOSB;
typedef LONG (WINAPI *nt_read_fn)(HANDLE, HANDLE, PVOID, PVOID, IOSB *, PVOID, ULONG, PLARGE_INTEGER, PULONG);

static to_dos_fn to_dos;
static int serial;

static void sweep(DWORD from, DWORD to)
{
    DWORD s;
    for (s = from; s <= to; s++) {
        ULONG e = to_dos((LONG)s);
        if (e != 317)
            printf("status %08lx -> %lu\n", s, e);
    }
}

static void status_part(void)
{
    static const DWORD win32[] = { 0, 2, 5, 6, 38, 87, 109, 232, 233, 234, 535, 536, 995, 997, 1236, 10054, 0xFFFF };
    static const DWORD facility[] = { 0xC0070000, 0x80070000, 0x40070000, 0x00070000, 0xC0010000, 0xC0020000, 0xC0080000, 0xE0070000 };
    size_t i, j;
    sweep(0x00000000, 0x00000400);
    sweep(0x40000000, 0x40000100);
    sweep(0x80000000, 0x80000100);
    sweep(0xC0000000, 0xC0000800);
    for (i = 0; i < sizeof facility / sizeof facility[0]; i++)
        for (j = 0; j < sizeof win32 / sizeof win32[0]; j++) {
            DWORD s = facility[i] | win32[j];
            printf("facility %08lx -> %lu\n", s, to_dos((LONG)s));
        }
    SetLastError(1234);
    to_dos((LONG)0xC000014B);
    printf("lasterror after %lu\n", GetLastError());
}

struct pair { HANDLE server, client, port; OVERLAPPED ov; };

static int make_pair(struct pair *p, BOOL inherit_client, BOOL overlapped_server)
{
    wchar_t name[128];
    SECURITY_ATTRIBUTES sa = { sizeof sa, NULL, TRUE };
    swprintf(name, 128, L"\\\\.\\pipe\\uv\\pipe2131-%lu-%d", GetCurrentProcessId(), ++serial);
    memset(p, 0, sizeof *p);
    p->server = CreateNamedPipeW(name, PIPE_ACCESS_INBOUND | PIPE_ACCESS_OUTBOUND | WRITE_DAC | FILE_FLAG_FIRST_PIPE_INSTANCE
                                 | (overlapped_server ? FILE_FLAG_OVERLAPPED : 0),
                                 PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT, 1, 65536, 65536, 0, NULL);
    if (p->server == INVALID_HANDLE_VALUE) {
        printf("CreateNamedPipeW gle=%lu\n", GetLastError());
        return 0;
    }
    p->client = CreateFileW(name, GENERIC_READ | GENERIC_WRITE, 0, inherit_client ? &sa : NULL, OPEN_EXISTING, 0, NULL);
    if (p->client == INVALID_HANDLE_VALUE) {
        printf("CreateFileW gle=%lu\n", GetLastError());
        return 0;
    }
    if (overlapped_server) {
        p->port = CreateIoCompletionPort(p->server, NULL, 0x2131, 1);
        if (!p->port) {
            printf("CreateIoCompletionPort gle=%lu\n", GetLastError());
            return 0;
        }
    }
    return 1;
}

static void show(const char *label, const char *step, BOOL r, DWORD gle, DWORD got, OVERLAPPED *ov)
{
    printf("%s %s ret=%d gle=%lu got=%lu internal=%08lx high=%lu\n", label, step, r, r ? 0 : gle, got,
           ov ? (DWORD)ov->Internal : 0, ov ? (DWORD)ov->InternalHigh : 0);
}

static void dequeue(const char *label, struct pair *p, DWORD wait)
{
    DWORD bytes = 0xAAAA;
    ULONG_PTR key = 0;
    OVERLAPPED *got = NULL;
    BOOL r;
    SetLastError(0);
    r = GetQueuedCompletionStatus(p->port, &bytes, &key, &got, wait);
    printf("%s gqcs ret=%d gle=%lu bytes=%lu key=%lx ours=%d internal=%08lx dos=%lu\n", label, r, r ? 0 : GetLastError(),
           bytes, (unsigned long)key, got == &p->ov, got ? (DWORD)got->Internal : 0, got ? to_dos((LONG)got->Internal) : 0);
}

static void read_once(const char *label, const char *step, struct pair *p, DWORD size)
{
    static char buf[64];
    DWORD got = 0xAAAA;
    BOOL r;
    memset(&p->ov, 0, sizeof p->ov);
    SetLastError(0);
    r = ReadFile(p->server, size ? buf : (char *)"", size, &got, &p->ov);
    show(label, step, r, GetLastError(), got, &p->ov);
}

static void close_pair(struct pair *p)
{
    if (p->client && p->client != INVALID_HANDLE_VALUE)
        CloseHandle(p->client);
    CloseHandle(p->server);
    if (p->port)
        CloseHandle(p->port);
}

static void shapes_part(const char *self)
{
    struct pair p;
    char buf[64];
    DWORD got, avail;
    BOOL r;

    /* pending-zero */
    if (make_pair(&p, FALSE, TRUE)) {
        read_once("pending-zero", "read", &p, 0);
        CloseHandle(p.client);
        p.client = NULL;
        dequeue("pending-zero", &p, 2000);
        got = 0xAAAA;
        SetLastError(0);
        r = GetOverlappedResult(p.server, &p.ov, &got, FALSE);
        show("pending-zero", "gor", r, GetLastError(), got, &p.ov);
        read_once("pending-zero", "again", &p, 0);
        dequeue("pending-zero", &p, 200);
        close_pair(&p);
    }
    /* late-zero and late-data */
    if (make_pair(&p, FALSE, TRUE)) {
        CloseHandle(p.client);
        p.client = NULL;
        read_once("late-zero", "read", &p, 0);
        dequeue("late-zero", &p, 200);
        read_once("late-data", "read", &p, 64);
        dequeue("late-data", &p, 200);
        close_pair(&p);
    }
    /* data-then-close */
    if (make_pair(&p, FALSE, TRUE)) {
        WriteFile(p.client, "hello", 5, &got, NULL);
        CloseHandle(p.client);
        p.client = NULL;
        read_once("data-then-close", "zero", &p, 0);
        dequeue("data-then-close", &p, 200);
        avail = 0xAAAA;
        SetLastError(0);
        r = PeekNamedPipe(p.server, NULL, 0, NULL, &avail, NULL);
        printf("data-then-close peek ret=%d gle=%lu avail=%lu\n", r, r ? 0 : GetLastError(), avail);
        read_once("data-then-close", "data", &p, 64);
        dequeue("data-then-close", &p, 200);
        read_once("data-then-close", "zero2", &p, 0);
        dequeue("data-then-close", &p, 200);
        avail = 0xAAAA;
        SetLastError(0);
        r = PeekNamedPipe(p.server, NULL, 0, NULL, &avail, NULL);
        printf("data-then-close peek2 ret=%d gle=%lu avail=%lu\n", r, r ? 0 : GetLastError(), avail);
        close_pair(&p);
    }
    /* child-exit */
    if (make_pair(&p, TRUE, TRUE)) {
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        char line[600];
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdInput = p.client;
        si.hStdOutput = p.client;
        si.hStdError = p.client;
        read_once("child-exit", "read", &p, 0);
        _snprintf(line, sizeof line, "\"%s\" child", self);
        if (CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
            CloseHandle(p.client);
            p.client = NULL;
            WaitForSingleObject(pi.hProcess, 10000);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            dequeue("child-exit", &p, 2000);
        } else {
            printf("child-exit CreateProcess gle=%lu\n", GetLastError());
        }
        close_pair(&p);
    }
    /* sync-zero and peek, a server end without FILE_FLAG_OVERLAPPED */
    if (make_pair(&p, FALSE, FALSE)) {
        CloseHandle(p.client);
        p.client = NULL;
        got = 0xAAAA;
        SetLastError(0);
        r = ReadFile(p.server, buf, 0, &got, NULL);
        show("sync-zero", "read", r, GetLastError(), got, NULL);
        got = 0xAAAA;
        SetLastError(0);
        r = ReadFile(p.server, buf, sizeof buf, &got, NULL);
        show("sync-data", "read", r, GetLastError(), got, NULL);
        avail = 0xAAAA;
        SetLastError(0);
        r = PeekNamedPipe(p.server, NULL, 0, NULL, &avail, NULL);
        printf("peek ret=%d gle=%lu avail=%lu\n", r, r ? 0 : GetLastError(), avail);
        {
            nt_read_fn nt_read = (nt_read_fn)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtReadFile");
            IOSB io;
            LONG st;
            io.Status = 0x1111;
            io.Information = 0x2222;
            st = nt_read(p.server, NULL, NULL, NULL, &io, buf, sizeof buf, NULL, NULL);
            printf("ntread status=%08lx iosb=%08lx info=%lx\n", (DWORD)st, (DWORD)io.Status, (unsigned long)io.Information);
        }
        close_pair(&p);
    }
}

int main(int argc, char **argv)
{
    if (argc > 1 && !strcmp(argv[1], "child"))
        return 0;
    to_dos = (to_dos_fn)GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlNtStatusToDosError");
    if (argc > 1 && !strcmp(argv[1], "dlls")) {
        /* the DLLs copilot-runtime's runtime.node imports that OTW lacked */
        static const char *const dlls[][2] = { { "tdh.dll", "TdhGetEventInformation" } };
        size_t i;
        for (i = 0; i < sizeof dlls / sizeof dlls[0]; i++) {
            HMODULE m = LoadLibraryA(dlls[i][0]);
            printf("%s %s %s %s\n", dlls[i][0], m ? "loaded" : "missing", dlls[i][1], m && GetProcAddress(m, dlls[i][1]) ? "found" : "missing");
        }
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "status")) {
        status_part();
        return 0;
    }
    shapes_part(argv[0]);
    return 0;
}
