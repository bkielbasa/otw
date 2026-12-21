/* Locks and share modes measured for #1182 (left open by #1128 and #1127):
 *
 * - a byte-range lock on a handle inherited by a child (CreateProcess with
 *   bInheritHandles): does the child read in it, unlock it, and does it
 *   stay when the parent closes its handle;
 * - DuplicateHandle with DUPLICATE_CLOSE_SOURCE into another process: does
 *   the lock go with the source's handle, or stay with the open file the
 *   other process now holds;
 * - the C runtime's rename and _wrename of a file open without
 *   FILE_SHARE_DELETE (the result, errno and _doserrno), beside MoveFile;
 * - a holder with DELETE access through one name of a file against a new
 *   open of another name (a hard link) that does not share delete.
 *
 * The child is this program run as `lock1182 child`: it reads commands on
 * its standard input ("read H OFFSET", "write H OFFSET", "lock H OFFSET",
 * "unlock H OFFSET", "close H", all bytes 16 long from OFFSET, H the handle
 * in hex) and answers each with one line.
 *
 * Each result is `ok` or `err N` (GetLastError). One call per printf: the
 * compiler evaluates a call's arguments right to left.
 *
 * cl /nologo /W3 lock1182.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define DIR L"C:\\Lock1182Dir"
#define FILE0 DIR L"\\target.data"
#define LINK DIR L"\\hardlink.data"
#define MOVED DIR L"\\moved.data"
#define FILE0A "C:\\Lock1182Dir\\target.data"
#define MOVEDA "C:\\Lock1182Dir\\moved.data"
#define ALL (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
#define RW (FILE_SHARE_READ | FILE_SHARE_WRITE)

static const char *res(BOOL ok) {
    static char buf[8][32];
    static int at;
    char *b = buf[at++ & 7];
    if (ok)
        strcpy(b, "ok");
    else
        sprintf(b, "err %lu", GetLastError());
    return b;
}

static void make(const wchar_t *path) {
    char zero[4096] = {0};
    DWORD n;
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, zero, sizeof zero, &n, NULL);
    CloseHandle(h);
}

static BOOL io(HANDLE h, DWORD offset, BOOL write) {
    OVERLAPPED o = {0};
    char b[4] = {0};
    DWORD n = 0;
    o.Offset = offset;
    return write ? WriteFile(h, b, 4, &n, &o) : ReadFile(h, b, 4, &n, &o);
}

static int child(void) {
    char line[128], op[16];
    unsigned long long h;
    unsigned long offset;
    while (fgets(line, sizeof line, stdin)) {
        BOOL ok;
        offset = 0;
        if (sscanf(line, "%15s %llx %lu", op, &h, &offset) < 2)
            break;
        if (!strcmp(op, "read"))
            ok = io((HANDLE)(ULONG_PTR)h, offset, FALSE);
        else if (!strcmp(op, "write"))
            ok = io((HANDLE)(ULONG_PTR)h, offset, TRUE);
        else if (!strcmp(op, "lock"))
            ok = LockFile((HANDLE)(ULONG_PTR)h, offset, 0, 16, 0);
        else if (!strcmp(op, "unlock"))
            ok = UnlockFile((HANDLE)(ULONG_PTR)h, offset, 0, 16, 0);
        else if (!strcmp(op, "close"))
            ok = CloseHandle((HANDLE)(ULONG_PTR)h);
        else
            break;
        printf("%s\n", res(ok));
        fflush(stdout);
    }
    return 0;
}

static HANDLE to_child, from_child, child_process;

/* One command to the child and its answer. */
static const char *ask(const char *op, HANDLE h, DWORD offset) {
    static char answer[8][64];
    static int at;
    char *a = answer[at++ & 7], line[96];
    DWORD n, got = 0;
    sprintf(line, "%s %llx %lu\n", op, (unsigned long long)(ULONG_PTR)h, offset);
    WriteFile(to_child, line, (DWORD)strlen(line), &n, NULL);
    while (got < 63 && ReadFile(from_child, a + got, 1, &n, NULL) && n == 1 && a[got] != '\n')
        if (a[got] != '\r')
            got++;
    a[got] = 0;
    return a;
}

/* A read in the parent by a handle of its own, opened now. */
static const char *stranger(DWORD offset) {
    HANDLE h = CreateFileW(FILE0, GENERIC_READ | GENERIC_WRITE, ALL, NULL, OPEN_EXISTING, 0, NULL);
    const char *r = res(io(h, offset, FALSE));
    CloseHandle(h);
    return r;
}

static void spawn(const wchar_t *self) {
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
    HANDLE in_read, in_write, out_read, out_write;
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi;
    wchar_t cmd[MAX_PATH + 16];
    CreatePipe(&in_read, &in_write, &sa, 0);
    CreatePipe(&out_read, &out_write, &sa, 0);
    SetHandleInformation(in_write, HANDLE_FLAG_INHERIT, 0);
    SetHandleInformation(out_read, HANDLE_FLAG_INHERIT, 0);
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = in_read;
    si.hStdOutput = out_write;
    si.hStdError = out_write;
    swprintf(cmd, MAX_PATH + 16, L"\"%s\" child", self);
    printf("child: start %s\n", res(CreateProcessW(self, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)));
    CloseHandle(in_read);
    CloseHandle(out_write);
    CloseHandle(pi.hThread);
    to_child = in_write;
    from_child = out_read;
    child_process = pi.hProcess;
}

static void crt_rename(const char *what) {
    int r;
    BOOL moved;
    _doserrno = 0;
    errno = 0;
    r = rename(FILE0A, MOVEDA);
    printf("%s: rename %d, errno %d, _doserrno %lu", what, r, errno, _doserrno);
    if (r == 0)
        printf(", back %d", rename(MOVEDA, FILE0A));
    _doserrno = 0;
    errno = 0;
    r = _wrename(FILE0, MOVED);
    printf("; _wrename %d, errno %d, _doserrno %lu", r, errno, _doserrno);
    if (r == 0)
        printf(", back %d", _wrename(MOVED, FILE0));
    moved = MoveFileW(FILE0, MOVED);
    printf("; MoveFile %s", res(moved));
    if (moved)
        printf(", back %s", res(MoveFileW(MOVED, FILE0)));
    printf("\n");
}

static const char *try_open(const wchar_t *path, DWORD access, DWORD share) {
    HANDLE h = CreateFileW(path, access, share, NULL, OPEN_EXISTING, 0, NULL);
    const char *r = res(h != INVALID_HANDLE_VALUE);
    if (h != INVALID_HANDLE_VALUE)
        CloseHandle(h);
    return r;
}

int main(int argc, char **argv) {
    SECURITY_ATTRIBUTES inherit = {sizeof inherit, NULL, TRUE};
    OSVERSIONINFOW v = {sizeof v};
    wchar_t self[MAX_PATH];
    HANDLE h, g, g2, c, holder;
    size_t i, j;
    if (argc > 1 && !strcmp(argv[1], "child"))
        return child();
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("Windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    CreateDirectoryW(DIR, NULL);
    make(FILE0);

    printf("\n== an inherited handle of a locked file\n");
    h = CreateFileW(FILE0, GENERIC_READ | GENERIC_WRITE, ALL, &inherit, OPEN_EXISTING, 0, NULL);
    printf("parent: lock 0 %s\n", res(LockFile(h, 0, 0, 16, 0)));
    spawn(self);
    printf("child: read 4 %s", ask("read", h, 4));
    printf(", write 4 %s\n", ask("write", h, 4));
    printf("parent's own handle: read 4 %s", res(io(h, 4, FALSE)));
    printf(", write 4 %s\n", res(io(h, 4, TRUE)));
    printf("parent stranger: read 4 %s\n", stranger(4));
    printf("child: unlock 0 %s\n", ask("unlock", h, 0));
    printf("parent stranger: read 4 %s\n", stranger(4));
    printf("parent: unlock 0 %s\n", res(UnlockFile(h, 0, 0, 16, 0)));
    printf("child: lock 64 %s\n", ask("lock", h, 64));
    printf("parent's own handle: read 68 %s", res(io(h, 68, FALSE)));
    printf(", write 68 %s\n", res(io(h, 68, TRUE)));
    printf("parent stranger: read 68 %s\n", stranger(68));
    printf("parent: unlock 64 %s\n", res(UnlockFile(h, 64, 0, 16, 0)));
    printf("parent: lock 128 %s\n", res(LockFile(h, 128, 0, 16, 0)));
    printf("parent: close %s\n", res(CloseHandle(h)));
    printf("parent stranger: read 132 %s", stranger(132));
    printf(", read 68 %s\n", stranger(68));
    printf("child: read 132 %s", ask("read", h, 132));
    printf(", read 68 %s\n", ask("read", h, 68));
    printf("child: unlock 128 %s\n", ask("unlock", h, 128));
    printf("child: close %s\n", ask("close", h, 0));
    printf("parent stranger: read 132 %s", stranger(132));
    printf(", read 68 %s\n", stranger(68));

    printf("\n== DuplicateHandle with DUPLICATE_CLOSE_SOURCE into the child\n");
    g = CreateFileW(FILE0, GENERIC_READ | GENERIC_WRITE, ALL, NULL, OPEN_EXISTING, 0, NULL);
    printf("parent: lock 0 %s\n", res(LockFile(g, 0, 0, 16, 0)));
    printf("parent: duplicate %s\n",
           res(DuplicateHandle(GetCurrentProcess(), g, child_process, &c, 0, FALSE, DUPLICATE_SAME_ACCESS | DUPLICATE_CLOSE_SOURCE)));
    printf("parent stranger: read 4 %s\n", stranger(4));
    printf("child: read 4 %s", ask("read", c, 4));
    printf(", write 4 %s\n", ask("write", c, 4));
    printf("child: unlock 0 %s\n", ask("unlock", c, 0));
    printf("parent stranger: read 4 %s\n", stranger(4));
    printf("child: lock 64 %s\n", ask("lock", c, 64));
    printf("parent stranger: read 68 %s\n", stranger(68));
    printf("child: close %s\n", ask("close", c, 0));
    printf("parent stranger: read 4 %s", stranger(4));
    printf(", read 68 %s\n", stranger(68));

    printf("\n== DuplicateHandle into the child, then the parent closes its handle\n");
    g = CreateFileW(FILE0, GENERIC_READ | GENERIC_WRITE, ALL, NULL, OPEN_EXISTING, 0, NULL);
    printf("parent: lock 0 %s\n", res(LockFile(g, 0, 0, 16, 0)));
    printf("parent: duplicate %s\n", res(DuplicateHandle(GetCurrentProcess(), g, child_process, &c, 0, FALSE, DUPLICATE_SAME_ACCESS)));
    printf("parent stranger: read 4 %s\n", stranger(4));
    printf("parent: close %s\n", res(CloseHandle(g)));
    printf("parent stranger: read 4 %s\n", stranger(4));
    printf("child: read 4 %s", ask("read", c, 4));
    printf(", unlock 0 %s", ask("unlock", c, 0));
    printf(", close %s\n", ask("close", c, 0));

    printf("\n== DUPLICATE_CLOSE_SOURCE into the child while the parent keeps a duplicate of its own\n");
    g = CreateFileW(FILE0, GENERIC_READ | GENERIC_WRITE, ALL, NULL, OPEN_EXISTING, 0, NULL);
    printf("parent: lock 0 %s\n", res(LockFile(g, 0, 0, 16, 0)));
    printf("parent: own duplicate %s\n", res(DuplicateHandle(GetCurrentProcess(), g, GetCurrentProcess(), &g2, 0, FALSE, DUPLICATE_SAME_ACCESS)));
    printf("parent: duplicate %s\n",
           res(DuplicateHandle(GetCurrentProcess(), g, child_process, &c, 0, FALSE, DUPLICATE_SAME_ACCESS | DUPLICATE_CLOSE_SOURCE)));
    printf("parent stranger: read 4 %s\n", stranger(4));
    printf("parent's own duplicate: read 4 %s\n", res(io(g2, 4, FALSE)));
    printf("parent: close its duplicate %s\n", res(CloseHandle(g2)));
    printf("parent stranger: read 4 %s\n", stranger(4));
    printf("child: read 4 %s", ask("read", c, 4));
    printf(", unlock 0 %s", ask("unlock", c, 0));
    printf(", close %s\n", ask("close", c, 0));
    printf("parent stranger: read 4 %s\n", stranger(4));

    CloseHandle(to_child);
    WaitForSingleObject(child_process, 10000);
    CloseHandle(child_process);
    CloseHandle(from_child);

    printf("\n== the C runtime's rename while the file is open\n");
    {
        static const struct {
            const char *what;
            DWORD access, share;
        } holders[] = {
            {"read, sharing read and write (not delete)", GENERIC_READ, RW},
            {"read and write, sharing nothing", GENERIC_READ | GENERIC_WRITE, 0},
            {"read, sharing everything", GENERIC_READ, ALL},
            {"attributes only, sharing nothing", 0, 0},
            {"delete, sharing read and write", DELETE, RW},
        };
        crt_rename("not open");
        for (i = 0; i < sizeof holders / sizeof holders[0]; i++) {
            holder = CreateFileW(FILE0, holders[i].access, holders[i].share, NULL, OPEN_EXISTING, 0, NULL);
            printf("holder (%s): open %s\n", holders[i].what, res(holder != INVALID_HANDLE_VALUE));
            crt_rename(holders[i].what);
            CloseHandle(holder);
        }
        make(MOVED);
        crt_rename("the new name is there");
        holder = CreateFileW(MOVED, GENERIC_READ, RW, NULL, OPEN_EXISTING, 0, NULL);
        printf("holder of the new name (read, sharing read and write): open %s\n", res(holder != INVALID_HANDLE_VALUE));
        crt_rename("the new name is there and open");
        CloseHandle(holder);
        holder = CreateFileW(FILE0, GENERIC_READ, RW, NULL, OPEN_EXISTING, 0, NULL);
        printf("holder of the file (read, sharing read and write): open %s\n", res(holder != INVALID_HANDLE_VALUE));
        crt_rename("the new name is there and the file is open");
        CloseHandle(holder);
        DeleteFileW(MOVED);
    }

    printf("\n== a holder with delete access through one name, new opens through the other\n");
    printf("hard link: %s\n", res(CreateHardLinkW(LINK, FILE0, NULL)));
    {
        static const struct {
            const char *what;
            const wchar_t *path;
            DWORD access, share;
        } holders[] = {
            {"target, delete, sharing everything", FILE0, DELETE, ALL},
            {"target, delete, sharing read and write", FILE0, DELETE, RW},
            {"target, read and delete, sharing everything", FILE0, GENERIC_READ | DELETE, ALL},
            {"target, read and delete, sharing read and write", FILE0, GENERIC_READ | DELETE, RW},
            {"hard link, delete, sharing everything", LINK, DELETE, ALL},
            {"target, read, sharing everything", FILE0, GENERIC_READ, ALL},
        };
        static const struct {
            const char *what;
            const wchar_t *path;
            DWORD access, share;
        } opens[] = {
            {"hard-link read sharing read+write", LINK, GENERIC_READ, RW},
            {"hard-link read sharing all", LINK, GENERIC_READ, ALL},
            {"hard-link attributes sharing nothing", LINK, 0, 0},
            {"hard-link read sharing nothing", LINK, GENERIC_READ, 0},
            {"hard-link delete sharing read+write", LINK, DELETE, RW},
            {"hard-link delete sharing all", LINK, DELETE, ALL},
            {"target read sharing read+write", FILE0, GENERIC_READ, RW},
            {"target delete sharing all", FILE0, DELETE, ALL},
        };
        for (i = 0; i < sizeof holders / sizeof holders[0]; i++) {
            holder = CreateFileW(holders[i].path, holders[i].access, holders[i].share, NULL, OPEN_EXISTING, 0, NULL);
            printf("holder (%s): open %s\n", holders[i].what, res(holder != INVALID_HANDLE_VALUE));
            for (j = 0; j < sizeof opens / sizeof opens[0]; j++)
                printf("  %s: %s\n", opens[j].what, try_open(opens[j].path, opens[j].access, opens[j].share));
            CloseHandle(holder);
        }
    }

    DeleteFileW(LINK);
    DeleteFileW(FILE0);
    RemoveDirectoryW(DIR);
    return 0;
}
