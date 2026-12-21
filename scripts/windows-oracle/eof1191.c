/* ReadFile at and past the end of a file (#1191): a read that starts before
 * the end and is cut short, one that starts exactly at the end, one past
 * it; without an OVERLAPPED, with one on a synchronous handle and with one
 * on a FILE_FLAG_OVERLAPPED handle (and GetOverlappedResult after); reads
 * of no bytes; NtReadFile's status and IO_STATUS_BLOCK for the same. And
 * (#1206, the `pend` lines) ReadFile and WriteFile on a
 * FILE_FLAG_OVERLAPPED handle.
 *
 * Each line: the result (`ok` or `err N`, GetLastError), what
 * lpNumberOfBytesRead holds (set to 12345 before), OVERLAPPED.Internal and
 * InternalHigh (set to 0xAAAA and 0xBBBB before), whether its event was
 * signaled, and the handle's position after (set to 7 before, a
 * synchronous handle only).
 *
 * cl /nologo /W3 eof1191.c ws2_32.lib */
#define _CRT_SECURE_NO_WARNINGS
#include <winsock2.h>
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <winternl.h>

#define DIR L"C:\\Eof1191Dir"
#define FILE0 DIR L"\\target.data"
#define SIZE 100

typedef LONG(NTAPI *NtReadFileFn)(HANDLE, HANDLE, PVOID, PVOID, IO_STATUS_BLOCK *, PVOID, ULONG, LARGE_INTEGER *, PULONG);

static const char *res(BOOL ok) {
    static char buf[16][32];
    static int at;
    char *b = buf[at++ & 15];
    if (ok)
        strcpy(b, "ok");
    else
        sprintf(b, "err %lu", GetLastError());
    return b;
}

static LONGLONG position(HANDLE h) {
    LARGE_INTEGER zero, at;
    zero.QuadPart = 0;
    if (!SetFilePointerEx(h, zero, &at, FILE_CURRENT))
        return -1;
    return at.QuadPart;
}

static void seek(HANDLE h, LONGLONG to) {
    LARGE_INTEGER at;
    at.QuadPart = to;
    SetFilePointerEx(h, at, NULL, FILE_BEGIN);
}

static HANDLE open_file(DWORD flags) {
    return CreateFileW(FILE0, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, flags, NULL);
}

/* ReadFile of `length` at `offset` (-1: no OVERLAPPED, from the position
 * `from`). */
static void read_sync(const char *what, LONGLONG from, LONGLONG offset, DWORD length, BOOL null_count) {
    HANDLE h = open_file(0);
    char buf[256];
    DWORD moved = 12345;
    OVERLAPPED o;
    BOOL ok;
    memset(&o, 0, sizeof o);
    o.Internal = 0xAAAA;
    o.InternalHigh = 0xBBBB;
    o.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
    seek(h, from);
    if (offset < 0) {
        ok = ReadFile(h, buf, length, null_count ? NULL : &moved, NULL);
        printf("sync  %-44s %s, moved %lu, position %lld\n", what, res(ok), moved, position(h));
    } else {
        o.Offset = (DWORD)offset;
        o.OffsetHigh = (DWORD)(offset >> 32);
        ok = ReadFile(h, buf, length, null_count ? NULL : &moved, &o);
        printf("sync  %-44s %s, moved %lu, Internal %#llx, InternalHigh %llu, event %s, position %lld\n", what, res(ok),
               moved, (unsigned long long)o.Internal, (unsigned long long)o.InternalHigh,
               WaitForSingleObject(o.hEvent, 0) == WAIT_OBJECT_0 ? "set" : "unset", position(h));
    }
    CloseHandle(o.hEvent);
    CloseHandle(h);
}

/* ReadFile of 10 at `offset` with an OVERLAPPED after a seek to `from`, on
 * a handle that may read (and write). */
static void read_from(const char *what, BOOL rw, LONGLONG from, LONGLONG offset) {
    HANDLE h = CreateFileW(FILE0, rw ? GENERIC_READ | GENERIC_WRITE : GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                           NULL, OPEN_EXISTING, 0, NULL);
    char buf[16];
    DWORD moved = 12345;
    OVERLAPPED o;
    BOOL ok;
    memset(&o, 0, sizeof o);
    o.Offset = (DWORD)offset;
    seek(h, from);
    ok = ReadFile(h, buf, 10, &moved, &o);
    printf("sync  %-44s %s, moved %lu, position %lld\n", what, res(ok), moved, position(h));
    CloseHandle(h);
}

/* ReadFile with an OVERLAPPED on a FILE_FLAG_OVERLAPPED handle, then
 * GetOverlappedResult (waiting). */
static void read_async(const char *what, LONGLONG offset, DWORD length, BOOL with_event) {
    HANDLE h = open_file(FILE_FLAG_OVERLAPPED);
    char buf[256];
    DWORD moved = 12345, got = 54321;
    OVERLAPPED o;
    BOOL ok, done;
    DWORD error;
    memset(&o, 0, sizeof o);
    o.Internal = 0xAAAA;
    o.InternalHigh = 0xBBBB;
    o.hEvent = with_event ? CreateEventW(NULL, TRUE, FALSE, NULL) : NULL;
    o.Offset = (DWORD)offset;
    o.OffsetHigh = (DWORD)(offset >> 32);
    ok = ReadFile(h, buf, length, &moved, &o);
    error = ok ? 0 : GetLastError();
    printf("async %-44s %s, moved %lu, Internal %#llx, InternalHigh %llu", what, ok ? "ok" : "err", moved,
           (unsigned long long)o.Internal, (unsigned long long)o.InternalHigh);
    if (!ok)
        printf(" (err %lu)", error);
    done = GetOverlappedResult(h, &o, &got, TRUE);
    printf("; GetOverlappedResult %s, bytes %lu, Internal %#llx, InternalHigh %llu, event %s\n", res(done), got,
           (unsigned long long)o.Internal, (unsigned long long)o.InternalHigh,
           !with_event ? "none" : WaitForSingleObject(o.hEvent, 0) == WAIT_OBJECT_0 ? "set" : "unset");
    if (with_event)
        CloseHandle(o.hEvent);
    CloseHandle(h);
}

/* Round 6 (#1206): ReadFile or WriteFile on a FILE_FLAG_OVERLAPPED handle
 * of FILE1 (made again with 100 bytes 'x' for each), at `offset` (-1: no
 * OVERLAPPED), then GetOverlappedResult without waiting. After the call:
 * the result, lpNumberOfBytes (12345 before), Internal and InternalHigh
 * (0xAAAA, 0xBBBB before), the event (made unsignaled; `preset`: made
 * signaled); then GetOverlappedResult's, the handle's position (7 before)
 * and the file's size. `locked`: another handle locks bytes 0-15
 * exclusively first. */
#define FILE1 DIR L"\\pending.data"
static void io_pending(const char *what, BOOL write, LONGLONG offset, DWORD length, BOOL with_event, BOOL preset,
                       BOOL locked) {
    HANDLE h, holder = INVALID_HANDLE_VALUE;
    char buf[256], data[SIZE];
    DWORD moved = 12345, got = 54321, error, written;
    OVERLAPPED o;
    LARGE_INTEGER size;
    BOOL ok, done;
    h = CreateFileW(FILE1, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    memset(data, 'x', SIZE);
    WriteFile(h, data, SIZE, &written, NULL);
    CloseHandle(h);
    h = CreateFileW(FILE1, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED, NULL);
    if (locked) {
        holder = CreateFileW(FILE1, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
        LockFile(holder, 0, 0, 16, 0);
    }
    seek(h, 7);
    memset(buf, 'y', sizeof buf);
    memset(&o, 0, sizeof o);
    o.Internal = 0xAAAA;
    o.InternalHigh = 0xBBBB;
    o.hEvent = with_event ? CreateEventW(NULL, TRUE, preset, NULL) : NULL;
    /* (-2: 0xFFFFFFFF:FFFFFFFF, FILE_WRITE_TO_END_OF_FILE) */
    o.Offset = offset == -2 ? 0xFFFFFFFF : (DWORD)offset;
    o.OffsetHigh = offset == -2 ? 0xFFFFFFFF : (DWORD)((ULONGLONG)offset >> 32);
    if (write)
        ok = WriteFile(h, buf, length, &moved, offset == -1 ? NULL : &o);
    else
        ok = ReadFile(h, buf, length, &moved, offset == -1 ? NULL : &o);
    error = ok ? 0 : GetLastError();
    printf("pend  %-44s %s %lu, moved %lu", what, ok ? "ok" : "err", error, moved);
    if (offset != -1) {
        printf(", Internal %#llx, InternalHigh %llu, event %s", (unsigned long long)o.Internal,
               (unsigned long long)o.InternalHigh,
               !with_event ? "none" : WaitForSingleObject(o.hEvent, 0) == WAIT_OBJECT_0 ? "set" : "unset");
        done = GetOverlappedResult(h, &o, &got, FALSE);
        printf("; GetOverlappedResult %s, bytes %lu", res(done), got);
    }
    GetFileSizeEx(h, &size);
    printf(", position %lld, size %lld\n", position(h), size.QuadPart);
    if (with_event)
        CloseHandle(o.hEvent);
    if (locked) {
        UnlockFile(holder, 0, 0, 16, 0);
        CloseHandle(holder);
    }
    CloseHandle(h);
    DeleteFileW(FILE1);
}

static void nt_read(NtReadFileFn nt, const char *what, LONGLONG from, LONGLONG offset, ULONG length) {
    HANDLE h = open_file(0);
    char buf[256];
    IO_STATUS_BLOCK io;
    LARGE_INTEGER at;
    LONG status;
    at.QuadPart = offset;
    io.Status = 0x1111;
    io.Information = 0x2222;
    seek(h, from);
    status = nt(h, NULL, NULL, NULL, &io, buf, length, offset < 0 ? NULL : &at, NULL);
    printf("nt    %-44s status %#lx, io %#lx, information %llu, position %lld\n", what, (unsigned long)status,
           (unsigned long)io.Status, (unsigned long long)io.Information, position(h));
    CloseHandle(h);
}

/* Round 4: lock1179.c's own sequence on a 4096-byte file (its read at 4500
 * left the position at 5000), and that sequence less one part at a time. */
#define FILE1 DIR L"\\big.data"

static void big_read(HANDLE h, const char *what, DWORD at, DWORD length) {
    char buf[64];
    DWORD moved = 12345;
    OVERLAPPED o;
    BOOL ok;
    memset(&o, 0, sizeof o);
    o.Offset = at;
    ok = ReadFile(h, buf, length, &moved, &o);
    printf("big   %-44s %s, moved %lu, position %lld\n", what, res(ok), moved, position(h));
}

static void big_round(const char *name, BOOL locks, BOOL refused_first, DWORD size) {
    static char data[4096];
    HANDLE w = CreateFileW(FILE1, GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, CREATE_ALWAYS, 0, NULL), holder,
           other;
    DWORD written;
    WriteFile(w, data, size, &written, NULL);
    CloseHandle(w);
    holder = CreateFileW(FILE1, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                         OPEN_EXISTING, 0, NULL);
    other = CreateFileW(FILE1, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                        OPEN_EXISTING, 0, NULL);
    printf("big   round: %s (size %lu)\n", name, size);
    if (locks) {
        LockFile(holder, 0, 0, 16, 0);
        LockFile(holder, 5000, 0, 16, 0);
    }
    big_read(other, "4 at 16", 16, 4);
    if (refused_first)
        big_read(other, "4 at 5000", 5000, 4);
    big_read(other, "4 at 4500", 4500, 4);
    big_read(other, "4 at 9000", 9000, 4);
    big_read(other, "4 at 4500 again", 4500, 4);
    if (locks) {
        UnlockFile(holder, 0, 0, 16, 0);
        UnlockFile(holder, 5000, 0, 16, 0);
    }
    CloseHandle(other);
    CloseHandle(holder);
    DeleteFileW(FILE1);
}

/* Round 5: which first call on a handle makes a later read past the end
 * leave the position where it was (round 4: a read that moved bytes did). */
static void first_round(const char *name, int first) {
    HANDLE h = CreateFileW(FILE0, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0,
                           NULL);
    char buf[16];
    DWORD moved;
    OVERLAPPED o;
    BOOL ok = TRUE;
    memset(&o, 0, sizeof o);
    memset(buf, 'x', sizeof buf);
    switch (first) {
    case 0: /* a read past the end */
        o.Offset = 150;
        ok = ReadFile(h, buf, 10, &moved, &o);
        break;
    case 1: /* a read of no bytes */
        o.Offset = 20;
        ok = ReadFile(h, buf, 0, &moved, &o);
        break;
    case 2: /* a read cut short */
        o.Offset = 95;
        ok = ReadFile(h, buf, 10, &moved, &o);
        break;
    case 3: /* a write over byte 0 */
        o.Offset = 0;
        ok = WriteFile(h, buf, 1, &moved, &o);
        break;
    case 4: /* a read without an OVERLAPPED past the end */
        seek(h, 150);
        ok = ReadFile(h, buf, 10, &moved, NULL);
        break;
    case 5: /* a read without an OVERLAPPED */
        ok = ReadFile(h, buf, 10, &moved, NULL);
        break;
    case 6: /* nothing */
        break;
    }
    printf("first %-44s %s, position %lld\n", name, res(ok), position(h));
    seek(h, 7);
    memset(&o, 0, sizeof o);
    o.Offset = 120;
    ok = ReadFile(h, buf, 10, &moved, &o);
    printf("first %-44s %s, position %lld\n", "then: 10 at 120 (past)", res(ok), position(h));
    CloseHandle(h);
}

/* Round 7 (#1238, `eof1191.exe port1238`, the `port` lines): a file
 * handle bound to an I/O completion port. After each ReadFile or WriteFile
 * (as io_pending: lpNumberOfBytes, Internal, InternalHigh, the event,
 * GetOverlappedResult without waiting), every packet the port holds
 * (GetQueuedCompletionStatus waiting 0 ms: its result and last error, the
 * bytes (12345 before), the key (0x5555 before) and the OVERLAPPED pointer
 * (`o`, `o2`, NULL, `untouched` or `other`)), until one has none. */
#define FILE2 DIR L"\\port.data"
#define KEY 0x1238

static void make_file2(void) {
    char data[SIZE];
    DWORD written;
    HANDLE h = CreateFileW(FILE2, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    memset(data, 'x', SIZE);
    WriteFile(h, data, SIZE, &written, NULL);
    CloseHandle(h);
}

static HANDLE open2(DWORD flags) {
    return CreateFileW(FILE2, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, flags,
                       NULL);
}

#define UNTOUCHED ((OVERLAPPED *)(ULONG_PTR)0x7770)

static void drain(HANDLE port, OVERLAPPED *o, OVERLAPPED *o2) {
    int i;
    for (i = 0; i < 4; i++) {
        DWORD bytes = 12345, error;
        ULONG_PTR key = 0x5555;
        OVERLAPPED *got = UNTOUCHED;
        BOOL ok = GetQueuedCompletionStatus(port, &bytes, &key, &got, 0);
        error = ok ? 0 : GetLastError();
        printf(" | packet %s %lu, bytes %lu, key %#llx, overlapped %s", ok ? "ok" : "err", error, bytes,
               (unsigned long long)key,
               got == o ? "o" : got == o2 && o2 ? "o2" : got == NULL ? "NULL" : got == UNTOUCHED ? "untouched" : "other");
        if (got != o && (got != o2 || !o2))
            break;
    }
}

/* `event`: 0 none, 1 an event, 2 the event with its low bit set, 3 none
 * and a Sleep(100) after the call. */
static void port_io(const char *what, HANDLE h, HANDLE port, BOOL write, LONGLONG offset, DWORD length, int event) {
    char buf[256];
    DWORD moved = 12345, got = 54321, error;
    OVERLAPPED o;
    HANDLE ev = NULL;
    BOOL ok, done;
    memset(buf, 'y', sizeof buf);
    memset(&o, 0, sizeof o);
    o.Internal = 0xAAAA;
    o.InternalHigh = 0xBBBB;
    if (event == 1 || event == 2) {
        ev = CreateEventW(NULL, TRUE, FALSE, NULL);
        o.hEvent = event == 2 ? (HANDLE)((ULONG_PTR)ev | 1) : ev;
    }
    o.Offset = offset == -2 ? 0xFFFFFFFF : (DWORD)offset;
    o.OffsetHigh = offset == -2 ? 0xFFFFFFFF : (DWORD)((ULONGLONG)offset >> 32);
    if (write)
        ok = WriteFile(h, buf, length, &moved, offset == -1 ? NULL : &o);
    else
        ok = ReadFile(h, buf, length, &moved, offset == -1 ? NULL : &o);
    error = ok ? 0 : GetLastError();
    if (event == 3)
        Sleep(100);
    printf("port  %-44s %s %lu, moved %lu", what, ok ? "ok" : "err", error, moved);
    if (offset != -1) {
        printf(", Internal %#llx, InternalHigh %llu, event %s", (unsigned long long)o.Internal,
               (unsigned long long)o.InternalHigh,
               !ev ? "none" : WaitForSingleObject(ev, 0) == WAIT_OBJECT_0 ? "set" : "unset");
        done = GetOverlappedResult(h, &o, &got, FALSE);
        printf("; GetOverlappedResult %s, bytes %lu", res(done), got);
    }
    drain(port, &o, NULL);
    if (offset != -1)
        printf(" | then Internal %#llx, InternalHigh %llu", (unsigned long long)o.Internal,
               (unsigned long long)o.InternalHigh);
    printf("\n");
    if (ev)
        CloseHandle(ev);
}

static void bound(const char *what, HANDLE r, HANDLE port) {
    if (r)
        printf("port  %-44s ok, %s\n", what, r == port ? "the port" : "another handle");
    else
        printf("port  %-44s err %lu\n", what, GetLastError());
}

/* Round 8 (#1247, `eof1191.exe bind1247`, the `bind` lines): which
 * handles CreateIoCompletionPort binds to a port, and its error for the
 * others; each made, bound to `port` (or to what is no port), closed. */
static void kind(const char *what, HANDLE h, HANDLE port) {
    HANDLE r;
    if (h == NULL || h == INVALID_HANDLE_VALUE) {
        printf("bind  %-44s not made, err %lu\n", what, GetLastError());
        return;
    }
    r = CreateIoCompletionPort(h, port, KEY, 0);
    if (r)
        printf("bind  %-44s ok, %s\n", what, r == port ? "the port" : "another handle");
    else
        printf("bind  %-44s err %lu\n", what, GetLastError());
}

static DWORD WINAPI idle(LPVOID p) {
    WaitForSingleObject((HANDLE)p, INFINITE);
    return 0;
}

#define PIPE L"\\\\.\\pipe\\otw1247"

/* #1251: a duplicate */
static HANDLE dup(HANDLE h) {
    HANDLE d = NULL;
    DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &d, 0, FALSE, DUPLICATE_SAME_ACCESS);
    return d;
}

typedef LONG(NTAPI *NtCreateFileFn)(HANDLE *, ACCESS_MASK, OBJECT_ATTRIBUTES *, IO_STATUS_BLOCK *, LARGE_INTEGER *, ULONG,
                                    ULONG, ULONG, ULONG, PVOID, ULONG);

/* A named pipe's client end opened by NtCreateFile with `options`. */
static HANDLE nt_client(ULONG options) {
    NtCreateFileFn nt = (NtCreateFileFn)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtCreateFile");
    WCHAR name[] = L"\\??\\pipe\\otw1247";
    UNICODE_STRING us;
    OBJECT_ATTRIBUTES oa;
    IO_STATUS_BLOCK io;
    HANDLE h = NULL;
    LONG status;
    us.Buffer = name;
    us.Length = (USHORT)(wcslen(name) * 2);
    us.MaximumLength = us.Length + 2;
    InitializeObjectAttributes(&oa, &us, OBJ_CASE_INSENSITIVE, NULL, NULL);
    status = nt(&h, GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE, &oa, &io, NULL, 0, 0, FILE_OPEN, options, NULL, 0);
    if (status) {
        printf("bind  NtCreateFile status %08lx\n", (unsigned long)status);
        return NULL;
    }
    return h;
}

/* #1251: the client end opened with and without FILE_FLAG_OVERLAPPED
 * against a server of the other kind, through NtCreateFile, duplicates,
 * inherited ends (a child of this program binds them), a pipe end bound
 * again. */
static void pipe_rounds(HANDLE port, HANDLE ev) {
    HANDLE h, h2, d, rd, wr, ours;
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    WCHAR cmd[MAX_PATH + 64], self[MAX_PATH];
    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX, 0, 1, 512, 512, 0, NULL);
    h2 = CreateFileW(PIPE, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
    kind("an overlapped client of a synchronous server", h2, port);
    CloseHandle(h2);
    CloseHandle(h);
    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, 0, 1, 512, 512, 0, NULL);
    h2 = CreateFileW(PIPE, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    kind("a synchronous client of an overlapped server", h2, port);
    CloseHandle(h2);
    CloseHandle(h);
    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, 0, 1, 512, 512, 0, NULL);
    h2 = nt_client(0);
    kind("a client from NtCreateFile, no sync option", h2, port);
    CloseHandle(h2);
    CloseHandle(h);
    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, 0, 1, 512, 512, 0, NULL);
    h2 = nt_client(0x20); /* FILE_SYNCHRONOUS_IO_NONALERT */
    kind("a client from NtCreateFile, synchronous", h2, port);
    CloseHandle(h2);
    CloseHandle(h);

    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, 0, 1, 512, 512, 0, NULL);
    d = dup(h);
    kind("a duplicate of an overlapped server", d, port);
    kind("the overlapped server, its duplicate bound", h, port);
    CloseHandle(d);
    CloseHandle(h);
    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, 0, 1, 512, 512, 0, NULL);
    kind("an overlapped server", h, port);
    kind("the overlapped server again, the port", h, port);
    kind("the overlapped server again, to an event", h, ev);
    CloseHandle(h);
    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX, 0, 1, 512, 512, 0, NULL);
    d = dup(h);
    kind("a duplicate of a synchronous server", d, port);
    CloseHandle(d);
    CloseHandle(h);
    CreatePipe(&rd, &wr, NULL, 0);
    d = dup(rd);
    kind("a duplicate of an anonymous pipe's read end", d, port);
    CloseHandle(d);
    CloseHandle(rd);
    CloseHandle(wr);

    /* Inherited: an anonymous pipe's read end and an overlapped server. */
    CreatePipe(&rd, &wr, NULL, 0);
    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, 0, 1, 512, 512, 0, NULL);
    SetHandleInformation(rd, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    swprintf(cmd, MAX_PATH + 64, L"\"%s\" child1251 %llx %llx", self, (unsigned long long)(ULONG_PTR)rd,
             (unsigned long long)(ULONG_PTR)h);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    if (CreateProcessW(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        DWORD code = 0;
        WaitForSingleObject(pi.hProcess, INFINITE);
        GetExitCodeProcess(pi.hProcess, &code);
        /* The child's errors, 0 for a new port: the first * 1000 + the second. */
        if (code / 1000)
            printf("bind  %-44s err %lu\n", "an inherited anonymous pipe's read end", code / 1000);
        else
            printf("bind  %-44s ok, a new port\n", "an inherited anonymous pipe's read end");
        if (code % 1000)
            printf("bind  %-44s err %lu\n", "an inherited overlapped server", code % 1000);
        else
            printf("bind  %-44s ok, a new port\n", "an inherited overlapped server");
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    } else {
        printf("bind  child not started, err %lu\n", GetLastError());
    }
    /* The parent's handles after the child bound them. */
    ours = CreateIoCompletionPort(h, NULL, KEY, 0);
    printf("bind  %-44s %s\n", "the server the child bound, no port", ours ? "ok, a new port" : res(FALSE));
    if (ours)
        CloseHandle(ours);
    CloseHandle(h);
    CloseHandle(rd);
    CloseHandle(wr);
}

/* The child: binds the handles it inherited to a new port; its exit code
 * is the first's error * 1000 + the second's (0 when bound). */
static int child_rounds(char **argv) {
    HANDLE rd = (HANDLE)(ULONG_PTR)_strtoui64(argv[2], NULL, 16), h = (HANDLE)(ULONG_PTR)_strtoui64(argv[3], NULL, 16);
    DWORD first = CreateIoCompletionPort(rd, NULL, KEY, 0) ? 0 : GetLastError(), second;
    second = CreateIoCompletionPort(h, NULL, KEY, 0) ? 0 : GetLastError();
    return (int)(first * 1000 + second);
}

/* #1251: accept()ed sockets, of a listener made by socket() and by
 * WSASocket without WSA_FLAG_OVERLAPPED; a synchronous socket bound to an
 * event (which error comes first). */
static void socket_rounds(HANDLE port, HANDLE ev) {
    int i;
    for (i = 0; i < 2; i++) {
        SOCKET l = i ? WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, 0) : socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
        SOCKET c = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP), a;
        struct sockaddr_in at;
        int size = sizeof at;
        memset(&at, 0, sizeof at);
        at.sin_family = AF_INET;
        at.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        bind(l, (struct sockaddr *)&at, sizeof at);
        listen(l, 1);
        getsockname(l, (struct sockaddr *)&at, &size);
        connect(c, (struct sockaddr *)&at, sizeof at);
        a = accept(l, NULL, NULL);
        kind(i ? "accept()ed, of a listener without the flag" : "accept()ed, of a socket() listener", (HANDLE)a, port);
        closesocket(a);
        closesocket(c);
        closesocket(l);
    }
    {
        SOCKET s = WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, 0);
        kind("a socket without the flag, to an event", (HANDLE)s, ev);
        closesocket(s);
    }
}

static void bind_rounds(void) {
    HANDLE port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1), r, h, h2, ev, t;
    HANDLE rd, wr;
    WSADATA wsa;
    SOCKET s;
    HANDLE ports[2];
    r = CreateIoCompletionPort((HANDLE)(ULONG_PTR)0x1234, port, KEY, 0);
    printf("bind  %-44s %s\n", "no handle (0x1234)", r ? "ok" : res(FALSE));
    r = CreateIoCompletionPort(NULL, port, KEY, 0);
    printf("bind  %-44s %s\n", "NULL", r ? "ok" : res(FALSE));
    r = CreateIoCompletionPort(NULL, NULL, KEY, 0);
    printf("bind  %-44s %s\n", "NULL, no port", r ? "ok" : res(FALSE));
    r = CreateIoCompletionPort(INVALID_HANDLE_VALUE, port, KEY, 0);
    printf("bind  %-44s %s\n", "INVALID_HANDLE_VALUE, a port", r == port ? "ok, the port" : r ? "ok, another" : res(FALSE));
    r = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, KEY, 0);
    printf("bind  %-44s %s\n", "INVALID_HANDLE_VALUE, no port", r ? "ok, a new port" : res(FALSE));
    if (r)
        CloseHandle(r);

    ev = CreateEventW(NULL, TRUE, FALSE, NULL);
    kind("an event", ev, port);
    CloseHandle(ev);
    ev = CreateEventW(NULL, TRUE, FALSE, L"otw1247event");
    kind("a named event", ev, port);
    CloseHandle(ev);
    h = CreateMutexW(NULL, FALSE, NULL);
    kind("a mutex", h, port);
    CloseHandle(h);
    h = CreateSemaphoreW(NULL, 0, 1, NULL);
    kind("a semaphore", h, port);
    CloseHandle(h);
    h = CreateWaitableTimerW(NULL, TRUE, NULL);
    kind("a waitable timer", h, port);
    CloseHandle(h);
    kind("GetCurrentThread()", GetCurrentThread(), port);
    kind("GetCurrentProcess()", GetCurrentProcess(), port);
    ev = CreateEventW(NULL, TRUE, FALSE, NULL);
    t = CreateThread(NULL, 0, idle, ev, 0, NULL);
    kind("a thread", t, port);
    SetEvent(ev);
    WaitForSingleObject(t, INFINITE);
    CloseHandle(t);
    CloseHandle(ev);
    h = OpenProcess(PROCESS_ALL_ACCESS, FALSE, GetCurrentProcessId());
    kind("a process (OpenProcess)", h, port);
    CloseHandle(h);
    kind("the port itself", port, port);
    h = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    kind("another port", h, port);
    CloseHandle(h);
    h = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 4096, NULL);
    kind("a file mapping", h, port);
    CloseHandle(h);
    h = CreateJobObjectW(NULL, NULL);
    kind("a job", h, port);
    CloseHandle(h);

    /* Files and devices. */
    make_file2();
    h = open2(FILE_FLAG_OVERLAPPED);
    ev = CreateEventW(NULL, TRUE, FALSE, NULL);
    kind("an overlapped file, to an event", h, ev);
    kind("an overlapped file", h, port);
    CloseHandle(h);
    h = open2(0);
    kind("a synchronous file", h, port);
    CloseHandle(h);
    h = CreateFileW(DIR, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, NULL);
    kind("an overlapped directory", h, port);
    CloseHandle(h);
    h = CreateFileW(DIR, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS, NULL);
    kind("a synchronous directory", h, port);
    CloseHandle(h);
    h = CreateFileW(L"NUL", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED, NULL);
    kind("an overlapped NUL", h, port);
    CloseHandle(h);
    h = CreateFileW(L"NUL", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0,
                    NULL);
    kind("a synchronous NUL", h, port);
    CloseHandle(h);
    AllocConsole();
    h = CreateFileW(L"CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED, NULL);
    kind("CONIN$, overlapped", h, port);
    CloseHandle(h);
    h = CreateFileW(L"CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED, NULL);
    kind("CONOUT$, overlapped", h, port);
    CloseHandle(h);
    h = CreateFileW(L"CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0,
                    NULL);
    kind("CONOUT$", h, port);
    CloseHandle(h);
    h = CreateFileW(L"CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0,
                    NULL);
    kind("CONIN$", h, port);
    CloseHandle(h);
    h = CreateMailslotW(L"\\\\.\\mailslot\\otw1247", 0, 0, NULL);
    kind("a mailslot", h, port);
    CloseHandle(h);

    /* Pipes. */
    CreatePipe(&rd, &wr, NULL, 0);
    kind("an anonymous pipe's read end", rd, port);
    kind("an anonymous pipe's write end", wr, port);
    CloseHandle(rd);
    CloseHandle(wr);
    CreatePipe(&rd, &wr, NULL, 0);
    kind("an anonymous pipe's read end, to an event", rd, ev);
    CloseHandle(rd);
    CloseHandle(wr);
    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, 0, 1, 512, 512, 0, NULL);
    h2 = CreateFileW(PIPE, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
    kind("an overlapped named pipe server", h, port);
    kind("an overlapped named pipe client", h2, port);
    CloseHandle(h2);
    CloseHandle(h);
    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX, 0, 1, 512, 512, 0, NULL);
    h2 = CreateFileW(PIPE, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    kind("a synchronous named pipe server", h, port);
    kind("a synchronous named pipe client", h2, port);
    CloseHandle(h2);
    CloseHandle(h);
    h = CreateNamedPipeW(PIPE, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, 0, 1, 512, 512, 0, NULL);
    kind("a named pipe server, to an event", h, ev);
    CloseHandle(h);
    pipe_rounds(port, ev);

    /* Sockets. */
    WSAStartup(MAKEWORD(2, 2), &wsa);
    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    kind("a socket (socket())", (HANDLE)s, port);
    closesocket(s);
    s = WSASocketW(AF_INET, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, WSA_FLAG_OVERLAPPED);
    kind("a UDP socket (WSA_FLAG_OVERLAPPED)", (HANDLE)s, port);
    closesocket(s);
    s = WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, 0);
    kind("a socket without WSA_FLAG_OVERLAPPED", (HANDLE)s, port);
    closesocket(s);
    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    kind("a socket, to an event", (HANDLE)s, ev);
    r = CreateIoCompletionPort((HANDLE)s, NULL, KEY, 0);
    printf("bind  %-44s %s\n", "a socket, no port", r ? "ok, a new port" : res(FALSE));
    ports[0] = r;
    kind("the socket again, the port", (HANDLE)s, port);
    kind("the socket again, to an event", (HANDLE)s, ev);
    r = CreateIoCompletionPort((HANDLE)s, NULL, KEY, 0);
    printf("bind  %-44s %s\n", "the socket again, no port", r ? "ok, a new port" : res(FALSE));
    closesocket(s);
    if (ports[0])
        CloseHandle(ports[0]);
    socket_rounds(port, ev);
    CloseHandle(ev);
    CloseHandle(port);
    DeleteFileW(FILE2);
}

static void port_rounds(void) {
    HANDLE port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1), port2, h, d, s, locker, ev;
    OVERLAPPED o, o2;
    char buf[16];
    DWORD moved;
    OVERLAPPED_ENTRY entries[4];
    ULONG removed, i;
    BOOL ok;

    make_file2();
    h = open2(FILE_FLAG_OVERLAPPED);
    bound("bind an overlapped handle", CreateIoCompletionPort(h, port, KEY, 0), port);
    port_io("read 10 at 0 (whole)", h, port, FALSE, 0, 10, 1);
    port_io("read 10 at 0, no event", h, port, FALSE, 0, 10, 0);
    port_io("read 10 at 0, no event, again", h, port, FALSE, 0, 10, 0);
    port_io("read 10 at 50, no event", h, port, FALSE, 50, 10, 0);
    port_io("read 10 at 0, no event, Sleep(100)", h, port, FALSE, 0, 10, 3);
    port_io("read 10 at 150 (past), no event", h, port, FALSE, 150, 10, 0);
    port_io("read 0 at 50, no event", h, port, FALSE, 50, 0, 0);
    port_io("read 10 at 0 (whole), again", h, port, FALSE, 0, 10, 1);
    port_io("read 10 at 95 (cut short)", h, port, FALSE, 95, 10, 1);
    port_io("read 10 at 100 (the end)", h, port, FALSE, 100, 10, 1);
    port_io("read 10 at 150 (past)", h, port, FALSE, 150, 10, 1);
    port_io("read 0 at 50", h, port, FALSE, 50, 0, 1);
    port_io("read 0 at 150 (past)", h, port, FALSE, 150, 0, 1);
    port_io("read 10, no OVERLAPPED", h, port, FALSE, -1, 10, 0);
    locker = open2(0);
    LockFile(locker, 0, 0, 16, 0);
    port_io("read 4 at 0 (locked)", h, port, FALSE, 0, 4, 1);
    port_io("read 4 at 0 (locked), no event", h, port, FALSE, 0, 4, 0);
    port_io("write 4 at 0 (locked)", h, port, TRUE, 0, 4, 1);
    port_io("low bit: read 4 at 0 (locked)", h, port, FALSE, 0, 4, 2);
    UnlockFile(locker, 0, 0, 16, 0);
    CloseHandle(locker);
    port_io("write 10 at 0 (inside)", h, port, TRUE, 0, 10, 1);
    port_io("write 10 at 0, no event", h, port, TRUE, 0, 10, 0);
    port_io("write 0 at 50", h, port, TRUE, 50, 0, 1);
    port_io("write 10, no OVERLAPPED", h, port, TRUE, -1, 10, 0);
    port_io("low bit: read 10 at 0", h, port, FALSE, 0, 10, 2);
    port_io("low bit: read 10 at 150 (past)", h, port, FALSE, 150, 10, 2);
    port_io("low bit: write 10 at 0", h, port, TRUE, 0, 10, 2);
    port_io("write 10 at 95 (extends)", h, port, TRUE, 95, 10, 1);
    port_io("write 10 at 0xFFFFFFFF:FFFFFFFF (to the end)", h, port, TRUE, -2, 10, 1);

    /* Two reads, then the packets in order; then the same by
     * GetQueuedCompletionStatusEx (an entry's Internal and bytes). */
    memset(&o, 0, sizeof o);
    memset(&o2, 0, sizeof o2);
    o2.Offset = 150;
    ReadFile(h, buf, 10, &moved, &o);
    ReadFile(h, buf, 10, &moved, &o2);
    printf("port  %-44s", "two reads: 10 at 0, 10 at 150");
    drain(port, &o, &o2);
    printf("\n");
    memset(&o, 0, sizeof o);
    memset(&o2, 0, sizeof o2);
    o2.Offset = 150;
    ReadFile(h, buf, 10, &moved, &o);
    ReadFile(h, buf, 10, &moved, &o2);
    memset(entries, 0x55, sizeof entries);
    removed = 77;
    ok = GetQueuedCompletionStatusEx(port, entries, 4, &removed, 0, FALSE);
    printf("port  %-44s %s, removed %lu", "two reads, GetQueuedCompletionStatusEx", res(ok), removed);
    for (i = 0; ok && i < removed; i++)
        printf(" | key %#llx, overlapped %s, Internal %#llx, bytes %lu", (unsigned long long)entries[i].lpCompletionKey,
               entries[i].lpOverlapped == &o ? "o" : entries[i].lpOverlapped == &o2 ? "o2" : "other",
               (unsigned long long)entries[i].Internal, entries[i].dwNumberOfBytesTransferred);
    printf(" | then o: Internal %#llx, InternalHigh %llu; o2: Internal %#llx, InternalHigh %llu\n",
           (unsigned long long)o.Internal, (unsigned long long)o.InternalHigh, (unsigned long long)o2.Internal,
           (unsigned long long)o2.InternalHigh);

    /* FILE_SKIP_COMPLETION_PORT_ON_SUCCESS. */
    printf("port  %-44s %s\n", "skip on success", res(SetFileCompletionNotificationModes(h, 1)));
    port_io("skip: read 10 at 0 (whole)", h, port, FALSE, 0, 10, 1);
    port_io("skip: read 10 at 150 (past)", h, port, FALSE, 150, 10, 1);
    port_io("skip: write 10 at 0 (inside)", h, port, TRUE, 0, 10, 1);
    port_io("skip: write 0 at 50", h, port, TRUE, 50, 0, 1);
    printf("port  %-44s %s\n", "skip on success off again", res(SetFileCompletionNotificationModes(h, 0)));
    port_io("skip off: write 10 at 0 (inside)", h, port, TRUE, 0, 10, 1);
    CloseHandle(h);
    h = open2(FILE_FLAG_OVERLAPPED);
    printf("port  %-44s %s\n", "skip on success, not bound", res(SetFileCompletionNotificationModes(h, 1)));
    bound("then bound", CreateIoCompletionPort(h, port, KEY + 1, 0), port);
    port_io("then: write 10 at 0 (inside)", h, port, TRUE, 0, 10, 1);
    port_io("then: read 10 at 0 (whole)", h, port, FALSE, 0, 10, 1);
    printf("port  %-44s %s\n", "skip set event on handle (2)", res(SetFileCompletionNotificationModes(h, 2)));
    printf("port  %-44s %s\n", "modes 8", res(SetFileCompletionNotificationModes(h, 8)));
    CloseHandle(h);

    /* Bound twice; a duplicate. */
    port2 = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    h = open2(FILE_FLAG_OVERLAPPED);
    bound("bind", CreateIoCompletionPort(h, port, KEY + 2, 0), port);
    bound("bind again, the same port", CreateIoCompletionPort(h, port, KEY + 3, 0), port);
    bound("bind again, another port", CreateIoCompletionPort(h, port2, KEY + 4, 0), port2);
    port_io("then: read 10 at 0 (whole)", h, port, FALSE, 0, 10, 1);
    port_io("then, port2: read 10 at 0 (whole)", h, port2, FALSE, 0, 10, 1);
    DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &d, 0, FALSE, DUPLICATE_SAME_ACCESS);
    port_io("duplicate: read 10 at 0 (whole)", d, port, FALSE, 0, 10, 1);
    port_io("duplicate: write 10 at 0 (inside)", d, port, TRUE, 0, 10, 1);
    bound("bind the duplicate, another port", CreateIoCompletionPort(d, port2, KEY + 5, 0), port2);
    CloseHandle(h);
    port_io("duplicate, the first closed: read 10 at 0", d, port, FALSE, 0, 10, 1);
    CloseHandle(d);
    h = open2(FILE_FLAG_OVERLAPPED);
    port_io("another handle of the file: read 10 at 0", h, port, FALSE, 0, 10, 1);
    port_io("not bound: read 10 at 0, no event", h, port, FALSE, 0, 10, 0);
    CloseHandle(h);

    /* A port made with the binding. */
    h = open2(FILE_FLAG_OVERLAPPED);
    port2 = CreateIoCompletionPort(h, NULL, KEY + 6, 0);
    bound("bind to a new port", port2, port2);
    port_io("new port: read 10 at 0 (whole)", h, port2, FALSE, 0, 10, 1);
    CloseHandle(port2);
    port_io("the port closed: read 10 at 0 (whole)", h, port, FALSE, 0, 10, 1);
    port_io("the port closed: write 10 at 0 (inside)", h, port, TRUE, 0, 10, 1);
    CloseHandle(h);

    /* A handle opened without FILE_FLAG_OVERLAPPED. */
    s = open2(0);
    bound("bind a synchronous handle", CreateIoCompletionPort(s, port, KEY + 7, 0), port);
    port_io("sync: read 10 at 0 (whole)", s, port, FALSE, 0, 10, 1);
    port_io("sync: read 10 at 150 (past)", s, port, FALSE, 150, 10, 1);
    port_io("sync: read 10, no OVERLAPPED", s, port, FALSE, -1, 10, 0);
    port_io("sync: write 10 at 0 (inside)", s, port, TRUE, 0, 10, 1);
    port_io("sync: write 10, no OVERLAPPED", s, port, TRUE, -1, 10, 0);
    port_io("sync low bit: read 10 at 0", s, port, FALSE, 0, 10, 2);
    printf("port  %-44s %s\n", "sync: skip on success", res(SetFileCompletionNotificationModes(s, 1)));
    port_io("sync skip: read 10 at 0 (whole)", s, port, FALSE, 0, 10, 1);
    port_io("sync skip: read 10 at 150 (past)", s, port, FALSE, 150, 10, 1);
    CloseHandle(s);

    /* What is not a file or not a port. */
    bound("bind no handle (0x1234)", CreateIoCompletionPort((HANDLE)(ULONG_PTR)0x1234, port, KEY, 0), port);
    ev = CreateEventW(NULL, TRUE, FALSE, NULL);
    h = open2(FILE_FLAG_OVERLAPPED);
    bound("bind to an event", CreateIoCompletionPort(h, ev, KEY, 0), ev);
    bound("bind an event", CreateIoCompletionPort(ev, port, KEY, 0), port);
    CloseHandle(h);
    CloseHandle(ev);
    CloseHandle(port);
    DeleteFileW(FILE2);
}

/* Round 9 (#1258, `eof1191.exe share1258`, the `share` lines): the
 * packets of an overlapped named pipe server bound to a port, through the
 * bound handle, a duplicate, a duplicate once the bound handle is closed
 * and a child's inherited handle; ConnectNamedPipe's; a read done at once
 * and one that pends; a broken pipe; FILE_SKIP_COMPLETION_PORT_ON_SUCCESS;
 * NUL and console handles bound a second time. */
#define PIPE2 L"\\\\.\\pipe\\otw1258"
#define KEY2 0x1258
static OVERLAPPED so, so2;
static char sbuf[64];

static HANDLE server2(void) {
    return CreateNamedPipeW(PIPE2, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, 0, 1, 512, 512, 0, NULL);
}

static HANDLE client2(void) {
    return CreateFileW(PIPE2, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
}

static void share_bind(const char *what, HANDLE h, HANDLE port) {
    HANDLE r = CreateIoCompletionPort(h, port, KEY2, 0);
    if (r)
        printf("share %-44s ok, %s\n", what, r == port ? "the port" : "another handle");
    else
        printf("share %-44s err %lu\n", what, GetLastError());
}

/* ReadFile or WriteFile of `length` through `h` into `so`; its packets. */
static void share_io(const char *what, HANDLE h, HANDLE port, BOOL write, DWORD length) {
    DWORD moved = 12345, error;
    BOOL ok;
    memset(sbuf, 'y', sizeof sbuf);
    memset(&so, 0, sizeof so);
    ok = write ? WriteFile(h, sbuf, length, &moved, &so) : ReadFile(h, sbuf, length, &moved, &so);
    error = ok ? 0 : GetLastError();
    printf("share %-44s %s %lu, moved %lu, Internal %#llx, InternalHigh %llu", what, ok ? "ok" : "err", error, moved,
           (unsigned long long)so.Internal, (unsigned long long)so.InternalHigh);
    drain(port, &so, NULL);
    printf("\n");
}

/* The client writes `length` bytes (into `so2`, unbound), no line. */
static void put(HANDLE c, DWORD length) {
    char data[64];
    DWORD moved;
    memset(data, 'z', sizeof data);
    memset(&so2, 0, sizeof so2);
    WriteFile(c, data, length, &moved, &so2);
}

/* The client writes what a pending read through the server waits for. */
static void feed(const char *what, HANDLE c, HANDLE port, DWORD length) {
    put(c, length);
    Sleep(50);
    printf("share %-44s", what);
    drain(port, &so, &so2);
    printf(" | then Internal %#llx, InternalHigh %llu\n", (unsigned long long)so.Internal,
           (unsigned long long)so.InternalHigh);
}

/* The three of a handle: a write, a read of what is there, a read that
 * pends until the client writes. */
static void three(const char *who, HANDLE h, HANDLE c, HANDLE port) {
    char what[64];
    sprintf(what, "%s: write 5", who);
    share_io(what, h, port, TRUE, 5);
    put(c, 5);
    sprintf(what, "%s: read 10, 5 there", who);
    share_io(what, h, port, FALSE, 10);
    sprintf(what, "%s: read 10, none there", who);
    share_io(what, h, port, FALSE, 10);
    sprintf(what, "%s: the client writes 3", who);
    feed(what, c, port, 3);
}

/* The child (`share1258c HANDLE`): a write of 4 and a read of 10 (6
 * there) through the server it inherited; its exit code is the bytes
 * each moved (or 900 + the error), the write's * 1000 + the read's. */
static int share_child(char **argv) {
    HANDLE h = (HANDLE)(ULONG_PTR)_strtoui64(argv[2], NULL, 16);
    OVERLAPPED o;
    char buf[16] = "wwww";
    DWORD moved, write, read;
    memset(&o, 0, sizeof o);
    o.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (WriteFile(h, buf, 4, &moved, &o) || GetLastError() == ERROR_IO_PENDING)
        write = GetOverlappedResult(h, &o, &moved, TRUE) ? moved : 900 + GetLastError();
    else
        write = 900 + GetLastError();
    ResetEvent(o.hEvent);
    if (ReadFile(h, buf, 10, &moved, &o) || GetLastError() == ERROR_IO_PENDING)
        read = GetOverlappedResult(h, &o, &moved, TRUE) ? moved : 900 + GetLastError();
    else
        read = 900 + GetLastError();
    return (int)(write * 1000 + read);
}

static void share_rounds(void) {
    HANDLE port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1), h, c, d, e, r;
    BOOL ok;
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    WCHAR cmd[MAX_PATH + 64], self[MAX_PATH];
    int i;

    /* ConnectNamedPipe before a client, and once one is there. */
    h = server2();
    share_bind("the server", h, port);
    memset(&so, 0, sizeof so);
    ok = ConnectNamedPipe(h, &so);
    printf("share %-44s %s, Internal %#llx", "ConnectNamedPipe, no client yet", res(ok), (unsigned long long)so.Internal);
    drain(port, &so, NULL);
    printf("\n");
    c = client2();
    Sleep(50);
    printf("share %-44s", "a client opens it");
    drain(port, &so, NULL);
    printf(" | then Internal %#llx, InternalHigh %llu\n", (unsigned long long)so.Internal,
           (unsigned long long)so.InternalHigh);
    memset(&so, 0, sizeof so);
    ok = ConnectNamedPipe(h, &so);
    printf("share %-44s %s, Internal %#llx", "ConnectNamedPipe, connected", res(ok), (unsigned long long)so.Internal);
    drain(port, &so, NULL);
    printf("\n");

    /* Through the bound handle, a duplicate, the duplicate alone. */
    three("bound", h, c, port);
    d = dup(h);
    three("a duplicate", d, c, port);
    CloseHandle(h);
    three("the duplicate, the bound one closed", d, c, port);

    /* A child's inherited handle (a duplicate made inheritable). */
    DuplicateHandle(GetCurrentProcess(), d, GetCurrentProcess(), &e, 0, TRUE, DUPLICATE_SAME_ACCESS);
    put(c, 6);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    swprintf(cmd, MAX_PATH + 64, L"\"%s\" share1258c %llx", self, (unsigned long long)(ULONG_PTR)e);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    if (CreateProcessW(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        DWORD code = 0;
        WaitForSingleObject(pi.hProcess, INFINITE);
        GetExitCodeProcess(pi.hProcess, &code);
        printf("share %-44s write %lu, read %lu", "the child's inherited handle", code / 1000, code % 1000);
        for (i = 0; i < 3; i++)
            drain(port, &so, NULL);
        printf("\n");
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    } else {
        printf("share child not started, err %lu\n", GetLastError());
    }
    CloseHandle(e);

    /* The pipe broken: a read pending as the client goes, then a read and
     * a write. */
    share_io("broken: read 10, none there", d, port, FALSE, 10);
    CloseHandle(c);
    Sleep(50);
    printf("share %-44s", "broken: the client closes");
    drain(port, &so, NULL);
    printf(" | then Internal %#llx, InternalHigh %llu\n", (unsigned long long)so.Internal,
           (unsigned long long)so.InternalHigh);
    share_io("broken: read 10", d, port, FALSE, 10);
    share_io("broken: write 5", d, port, TRUE, 5);
    CloseHandle(d);

    /* FILE_SKIP_COMPLETION_PORT_ON_SUCCESS, set through the bound handle
     * and through a duplicate; on an unbound end and a synchronous one. */
    for (i = 0; i < 2; i++) {
        h = server2();
        c = client2();
        share_bind(i ? "skip: the server (set through a duplicate)" : "skip: the server", h, port);
        d = dup(h);
        ok = SetFileCompletionNotificationModes(i ? d : h, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS);
        printf("share %-44s %s\n", i ? "skip: modes 1 through a duplicate" : "skip: modes 1", res(ok));
        three(i ? "skip, set by the duplicate" : "skip", h, c, port);
        three(i ? "skip, set by it, its duplicate" : "skip, a duplicate", d, c, port);
        ok = SetFileCompletionNotificationModes(h, 0);
        printf("share %-44s %s\n", "skip: modes 0", res(ok));
        share_io(i ? "skip, set by it, cleared: write 5" : "skip, cleared: write 5", d, port, TRUE, 5);
        CloseHandle(d);
        CloseHandle(c);
        CloseHandle(h);
    }
    h = server2();
    ok = SetFileCompletionNotificationModes(h, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS);
    printf("share %-44s %s\n", "skip: modes 1, an unbound server", res(ok));
    CloseHandle(h);
    CreatePipe(&h, &c, NULL, 0);
    ok = SetFileCompletionNotificationModes(h, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS);
    printf("share %-44s %s\n", "skip: modes 1, an anonymous pipe's read end", res(ok));
    CloseHandle(h);
    CloseHandle(c);

    /* NUL and console handles bound a second time. */
    AllocConsole();
    for (i = 0; i < 3; i++) {
        const WCHAR *name = i == 0 ? L"NUL" : i == 1 ? L"CONOUT$" : L"CONIN$";
        const char *label = i == 0 ? "NUL" : i == 1 ? "CONOUT$" : "CONIN$";
        char what[64];
        h = CreateFileW(name, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING,
                        FILE_FLAG_OVERLAPPED, NULL);
        sprintf(what, "an overlapped %s", label);
        share_bind(what, h, port);
        sprintf(what, "an overlapped %s again, the port", label);
        share_bind(what, h, port);
        r = CreateIoCompletionPort(h, NULL, KEY2, 0);
        sprintf(what, "an overlapped %s again, a new port", label);
        printf("share %-44s %s\n", what, r ? "ok, a new port" : res(FALSE));
        if (r)
            CloseHandle(r);
        d = dup(h);
        sprintf(what, "an overlapped %s, a duplicate", label);
        share_bind(what, d, port);
        CloseHandle(d);
        CloseHandle(h);
    }
    CloseHandle(port);
}

int main(int argc, char **argv) {
    char data[SIZE];
    DWORD written;
    HANDLE h;
    NtReadFileFn nt = (NtReadFileFn)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtReadFile");
    CreateDirectoryW(DIR, NULL);
    if (argc > 1 && !strcmp(argv[1], "port1238")) {
        printf("port  %d-bit\n", (int)sizeof(void *) * 8);
        port_rounds();
        RemoveDirectoryW(DIR);
        return 0;
    }
    if (argc > 3 && !strcmp(argv[1], "child1251")) {
        return child_rounds(argv);
    }
    if (argc > 2 && !strcmp(argv[1], "share1258c")) {
        return share_child(argv);
    }
    if (argc > 1 && !strcmp(argv[1], "share1258")) {
        printf("share %d-bit\n", (int)sizeof(void *) * 8);
        share_rounds();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "bind1247")) {
        printf("bind  %d-bit\n", (int)sizeof(void *) * 8);
        bind_rounds();
        RemoveDirectoryW(DIR);
        return 0;
    }
    h = CreateFileW(FILE0, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    memset(data, 'x', SIZE);
    WriteFile(h, data, SIZE, &written, NULL);
    CloseHandle(h);
    printf("file of %d bytes\n", SIZE);

    /* Round 2: the first read of a file just written, closed and opened
     * again; then with another handle's lock on the file (lock1179.c saw a
     * refused read past the end leave the position where it was). */
    first_round("10 at 150 (past)", 0);
    first_round("0 at 20", 1);
    first_round("10 at 95 (cut short)", 2);
    first_round("WriteFile 1 at 0", 3);
    first_round("10 at the position 150 (past)", 4);
    first_round("10 at the position 0", 5);
    first_round("nothing", 6);
    big_round("as lock1179.c", TRUE, TRUE, 4096);
    big_round("no refused read first", TRUE, FALSE, 4096);
    big_round("no locks", FALSE, FALSE, 4096);
    big_round("no locks, 4000 bytes", FALSE, FALSE, 4000);
    big_round("locks, 4000 bytes", TRUE, TRUE, 4000);
    read_sync("first: 10 at 150 (past)", 7, 150, 10, FALSE);
    /* Round 3: where the position was before (lock1179.c's read at 4500
     * came from 5000 and left it there), a handle that may also write, and
     * a lock-refused read on the same handle first. */
    read_from("from 200: 10 at 150 (past)", FALSE, 200, 150);
    read_from("from 120: 10 at 150 (past)", FALSE, 120, 150);
    read_from("from 150: 10 at 120 (past)", FALSE, 150, 120);
    read_from("from 50: 10 at 150 (past)", FALSE, 50, 150);
    read_from("from 200: 10 at 100 (the end)", FALSE, 200, 100);
    read_from("from 200: 10 at 95 (cut short)", FALSE, 200, 95);
    read_from("read-write, from 7: 10 at 150 (past)", TRUE, 7, 150);
    read_from("read-write, from 200: 10 at 150 (past)", TRUE, 200, 150);
    {
        HANDLE holder = open_file(0), other = CreateFileW(FILE0, GENERIC_READ | GENERIC_WRITE,
                                                          FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
        OVERLAPPED o;
        char buf[16];
        DWORD moved;
        BOOL ok;
        printf("holder: lock 1000-1015 exclusively %s\n", res(LockFile(holder, 1000, 0, 16, 0)));
        memset(&o, 0, sizeof o);
        o.Offset = 1000;
        ok = ReadFile(other, buf, 4, &moved, &o);
        printf("sync  %-44s %s, position %lld\n", "same handle: 4 at 1000 (locked)", res(ok), position(other));
        memset(&o, 0, sizeof o);
        o.Offset = 500;
        ok = ReadFile(other, buf, 4, &moved, &o);
        printf("sync  %-44s %s, position %lld\n", "same handle, then: 4 at 500 (past)", res(ok), position(other));
        UnlockFile(holder, 1000, 0, 16, 0);
        CloseHandle(other);
        CloseHandle(holder);
    }
    {
        HANDLE holder = open_file(0);
        OVERLAPPED lo;
        printf("holder: lock 1000-1015 exclusively %s\n", res(LockFile(holder, 1000, 0, 16, 0)));
        read_sync("locked far: 10 at 150 (past)", 7, 150, 10, FALSE);
        read_sync("locked far: 10 at 100 (the end)", 7, 100, 10, FALSE);
        read_sync("locked far: 10 at 95 (cut short)", 7, 95, 10, FALSE);
        read_sync("locked far: 10 at 0x1:00000000 (far past)", 7, 0x100000000LL, 10, FALSE);
        read_sync("locked far: 10 at the position 150 (past)", 150, -1, 10, FALSE);
        if (nt)
            nt_read(nt, "locked far: 10 at 150 (past)", 7, 150, 10);
        printf("holder: unlock %s\n", res(UnlockFile(holder, 1000, 0, 16, 0)));
        memset(&lo, 0, sizeof lo);
        lo.Offset = 1000;
        printf("holder: lock 1000-1015 shared %s\n", res(LockFileEx(holder, 0, 0, 16, 0, &lo)));
        read_sync("shared far: 10 at 150 (past)", 7, 150, 10, FALSE);
        printf("holder: unlock %s\n", res(UnlockFile(holder, 1000, 0, 16, 0)));
        read_sync("unlocked: 10 at 150 (past)", 7, 150, 10, FALSE);
        CloseHandle(holder);
    }

    read_sync("10 at the position 95 (cut short)", 95, -1, 10, FALSE);
    read_sync("10 at the position 100 (the end)", 100, -1, 10, FALSE);
    read_sync("10 at the position 150 (past)", 150, -1, 10, FALSE);
    read_sync("0 at the position 150 (past)", 150, -1, 0, FALSE);
    read_sync("10 at the position 150, no count", 150, -1, 10, TRUE);
    read_sync("10 at 95 (cut short)", 7, 95, 10, FALSE);
    read_sync("10 at 100 (the end)", 7, 100, 10, FALSE);
    read_sync("10 at 150 (past)", 7, 150, 10, FALSE);
    read_sync("0 at 100 (the end)", 7, 100, 0, FALSE);
    read_sync("0 at 150 (past)", 7, 150, 0, FALSE);
    read_sync("10 at 0x1:00000000 (far past)", 7, 0x100000000LL, 10, FALSE);
    read_sync("10 at 150, no count", 7, 150, 10, TRUE);
    read_sync("10 at 0 (whole)", 7, 0, 10, FALSE);

    read_async("10 at 95 (cut short)", 95, 10, TRUE);
    read_async("10 at 100 (the end)", 100, 10, TRUE);
    read_async("10 at 150 (past)", 150, 10, TRUE);
    read_async("0 at 150 (past)", 150, 0, TRUE);
    read_async("10 at 150 (past), no event", 150, 10, FALSE);

    io_pending("read 10 at 0 (whole)", FALSE, 0, 10, TRUE, FALSE, FALSE);
    io_pending("read 10 at 0, event set before", FALSE, 0, 10, TRUE, TRUE, FALSE);
    io_pending("read 10 at 0, no event", FALSE, 0, 10, FALSE, FALSE, FALSE);
    io_pending("read 10 at 95 (cut short)", FALSE, 95, 10, TRUE, FALSE, FALSE);
    io_pending("read 10 at 150 (past)", FALSE, 150, 10, TRUE, FALSE, FALSE);
    io_pending("read 0 at 50", FALSE, 50, 0, TRUE, FALSE, FALSE);
    io_pending("read 10, no OVERLAPPED", FALSE, -1, 10, TRUE, FALSE, FALSE);
    io_pending("read 4 at 0 (locked)", FALSE, 0, 4, TRUE, FALSE, TRUE);
    io_pending("write 10 at 0 (inside)", TRUE, 0, 10, TRUE, FALSE, FALSE);
    io_pending("write 10 at 0, event set before", TRUE, 0, 10, TRUE, TRUE, FALSE);
    io_pending("write 10 at 95 (extends)", TRUE, 95, 10, TRUE, FALSE, FALSE);
    io_pending("write 10 at 100 (the end)", TRUE, 100, 10, TRUE, FALSE, FALSE);
    io_pending("write 10 at 150 (past)", TRUE, 150, 10, TRUE, FALSE, FALSE);
    io_pending("write 10 at 0xFFFFFFFF:FFFFFFFF (to the end)", TRUE, -2, 10, TRUE, FALSE, FALSE);
    io_pending("write 0 at 50", TRUE, 50, 0, TRUE, FALSE, FALSE);
    io_pending("write 10, no OVERLAPPED", TRUE, -1, 10, TRUE, FALSE, FALSE);
    io_pending("write 4 at 0 (locked)", TRUE, 0, 4, TRUE, FALSE, TRUE);

    if (nt) {
        nt_read(nt, "10 at the position 95 (cut short)", 95, -1, 10);
        nt_read(nt, "10 at the position 100 (the end)", 100, -1, 10);
        nt_read(nt, "10 at the position 150 (past)", 150, -1, 10);
        nt_read(nt, "0 at the position 150 (past)", 150, -1, 0);
        nt_read(nt, "0 at the position 100 (the end)", 100, -1, 0);
        nt_read(nt, "10 at 95 (cut short)", 7, 95, 10);
        nt_read(nt, "10 at 100 (the end)", 7, 100, 10);
        nt_read(nt, "10 at 150 (past)", 7, 150, 10);
        nt_read(nt, "0 at 150 (past)", 7, 150, 0);
    }

    DeleteFileW(FILE0);
    RemoveDirectoryW(DIR);
    return 0;
}
