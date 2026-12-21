/* CreateFile's FILE_FLAG_DELETE_ON_CLOSE, measured for #1241: the access
 * and share modes it needs; what other opens answer while the handle is
 * open and once it closed while another handle is still open (open,
 * create, delete, move, attributes); a duplicate of the handle; a handle a
 * child inherited; a folder; a read-only file; a FileDispositionInfo
 * that clears the deletion; and what GetFileInformationByHandleEx's
 * FileStandardInfo says (DeletePending, NumberOfLinks).
 *
 * Each result is `ok` or `err N` (GetLastError); `there` or `gone N` is
 * GetFileAttributesW of the name (N its error).
 *
 * The child is this program run as `delete1241 child`: it reads
 * "close H" on its standard input (H the handle in hex) and answers
 * `ok` or `err N`; it ends when its input ends. One call per printf: the
 * compiler evaluates a call's arguments right to left.
 *
 * cl /nologo /W3 delete1241.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define DIR L"C:\\Delete1241Dir"
#define FILE0 DIR L"\\target.data"
#define MOVED DIR L"\\moved.data"
#define SUB DIR L"\\sub"
#define SUBFILE SUB L"\\inner.data"
#define ALL (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
#define RW (FILE_SHARE_READ | FILE_SHARE_WRITE)
#define DOC FILE_FLAG_DELETE_ON_CLOSE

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

static const char *ok_handle(HANDLE h) {
    return res(h != INVALID_HANDLE_VALUE);
}

static void make(const wchar_t *path) {
    char data[64];
    DWORD n;
    HANDLE h;
    SetFileAttributesW(path, FILE_ATTRIBUTE_NORMAL);
    h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    memset(data, 'x', sizeof data);
    WriteFile(h, data, sizeof data, &n, NULL);
    CloseHandle(h);
}

static void there(const char *when, const wchar_t *path) {
    DWORD a = GetFileAttributesW(path);
    if (a == INVALID_FILE_ATTRIBUTES)
        printf("  %s: gone %lu\n", when, GetLastError());
    else
        printf("  %s: there\n", when);
}

static void pending(const char *which, HANDLE h) {
    FILE_STANDARD_INFO info;
    BOOL ok;
    memset(&info, 0xCC, sizeof info);
    ok = GetFileInformationByHandleEx(h, FileStandardInfo, &info, sizeof info);
    printf("  %s: FileStandardInfo %s", which, res(ok));
    if (ok)
        printf(", DeletePending %d, links %lu, size %lld", info.DeletePending, info.NumberOfLinks,
               info.EndOfFile.QuadPart);
    printf("\n");
}

/* What others may do with FILE0 now. */
static void tries(const char *when, BOOL mutate) {
    HANDLE h;
    BOOL ok;
    WIN32_FIND_DATAW fd;
    printf("  %s:", when);
    h = CreateFileW(FILE0, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
    printf(" open read sharing all %s,", ok_handle(h));
    CloseHandle(h);
    h = CreateFileW(FILE0, GENERIC_READ, RW, NULL, OPEN_EXISTING, 0, NULL);
    printf(" sharing read+write %s,", ok_handle(h));
    CloseHandle(h);
    h = CreateFileW(FILE0, FILE_READ_ATTRIBUTES, 0, NULL, OPEN_EXISTING, 0, NULL);
    printf(" attributes %s,", ok_handle(h));
    CloseHandle(h);
    h = FindFirstFileW(FILE0, &fd);
    printf(" FindFirstFile %s,", ok_handle(h));
    if (h != INVALID_HANDLE_VALUE)
        FindClose(h);
    h = CreateFileW(FILE0, GENERIC_WRITE, ALL, NULL, CREATE_NEW, 0, NULL);
    printf(" CREATE_NEW %s,", ok_handle(h));
    CloseHandle(h);
    if (!mutate) {
        printf("\n");
        return;
    }
    ok = MoveFileW(FILE0, MOVED);
    printf(" MoveFile %s", res(ok));
    if (ok)
        printf(" (back %s)", res(MoveFileW(MOVED, FILE0)));
    ok = DeleteFileW(FILE0);
    printf(", DeleteFile %s\n", res(ok));
}

/* CREATE_ALWAYS on the name now (sharing all), closed again. */
static void recreate(const char *when) {
    HANDLE h = CreateFileW(FILE0, GENERIC_WRITE, ALL, NULL, CREATE_ALWAYS, 0, NULL);
    printf("  %s: CREATE_ALWAYS %s", when, ok_handle(h));
    printf(" (error %lu)\n", GetLastError());
    CloseHandle(h);
}

static int child(void) {
    char line[128], op[16];
    unsigned long long h;
    while (fgets(line, sizeof line, stdin)) {
        BOOL ok;
        h = 0;
        if (sscanf(line, "%15s %llx", op, &h) < 1)
            break;
        if (!strcmp(op, "close"))
            ok = CloseHandle((HANDLE)(ULONG_PTR)h);
        else
            break;
        printf("%s\n", res(ok));
        fflush(stdout);
    }
    return 0;
}

static wchar_t self[MAX_PATH];
static HANDLE to_child, from_child, child_process;

static const char *ask(const char *op, HANDLE h) {
    static char answer[8][64];
    static int at;
    char *a = answer[at++ & 7], line[96];
    DWORD n, got = 0;
    sprintf(line, "%s %llx\n", op, (unsigned long long)(ULONG_PTR)h);
    WriteFile(to_child, line, (DWORD)strlen(line), &n, NULL);
    while (got < 63 && ReadFile(from_child, a + got, 1, &n, NULL) && n == 1 && a[got] != '\n')
        if (a[got] != '\r')
            got++;
    a[got] = 0;
    return a;
}

static void spawn(void) {
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
    HANDLE in_read, in_write, out_read, out_write;
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    wchar_t cmd[MAX_PATH + 16];
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    CreatePipe(&in_read, &in_write, &sa, 0);
    CreatePipe(&out_read, &out_write, &sa, 0);
    SetHandleInformation(in_write, HANDLE_FLAG_INHERIT, 0);
    SetHandleInformation(out_read, HANDLE_FLAG_INHERIT, 0);
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = in_read;
    si.hStdOutput = out_write;
    si.hStdError = out_write;
    swprintf(cmd, MAX_PATH + 16, L"\"%s\" child", self);
    printf("  child: start %s\n", res(CreateProcessW(self, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)));
    CloseHandle(in_read);
    CloseHandle(out_write);
    CloseHandle(pi.hThread);
    to_child = in_write;
    from_child = out_read;
    child_process = pi.hProcess;
}

static void end_child(void) {
    CloseHandle(to_child);
    printf("  child: ended %s\n", WaitForSingleObject(child_process, 10000) == WAIT_OBJECT_0 ? "ok" : "timeout");
    CloseHandle(child_process);
    CloseHandle(from_child);
}

/* Round 1: FILE0 opened with the flag and `access`, `share`,
 * `disposition`; FileStandardInfo; closed; there? */
static void access_case(const char *what, DWORD access, DWORD share, DWORD disposition, BOOL exists) {
    HANDLE h;
    DeleteFileW(FILE0);
    if (exists)
        make(FILE0);
    h = CreateFileW(FILE0, access, share, NULL, disposition, DOC, NULL);
    printf("open %-48s %s\n", what, ok_handle(h));
    if (h != INVALID_HANDLE_VALUE) {
        pending("open", h);
        there("open", FILE0);
        CloseHandle(h);
    }
    there("closed", FILE0);
}

/* Round 2: a second handle (`access2`, `share2`) opened after the first
 * (with the flag, sharing `share1`) or before it (`before`); the first
 * closed, then the second. */
static void second_case(const char *what, DWORD share1, DWORD access2, DWORD share2, BOOL before, BOOL flag2, BOOL delete_first) {
    HANDLE first = INVALID_HANDLE_VALUE, second = INVALID_HANDLE_VALUE;
    DeleteFileW(FILE0);
    make(FILE0);
    printf("second %s\n", what);
    if (before) {
        second = CreateFileW(FILE0, access2, share2, NULL, OPEN_EXISTING, flag2 ? DOC : 0, NULL);
        printf("  second open %s\n", ok_handle(second));
    }
    first = CreateFileW(FILE0, GENERIC_READ | DELETE, share1, NULL, OPEN_EXISTING, DOC, NULL);
    printf("  first open %s\n", ok_handle(first));
    if (!before) {
        second = CreateFileW(FILE0, access2, share2, NULL, OPEN_EXISTING, flag2 ? DOC : 0, NULL);
        printf("  second open %s\n", ok_handle(second));
    }
    if (first == INVALID_HANDLE_VALUE || second == INVALID_HANDLE_VALUE) {
        CloseHandle(first);
        CloseHandle(second);
        there("closed", FILE0);
        return;
    }
    pending("first", first);
    pending("second", second);
    tries("both open", delete_first);
    printf("  first close %s\n", res(CloseHandle(first)));
    there("first closed", FILE0);
    pending("second", second);
    tries("first closed", TRUE);
    recreate("first closed");
    printf("  second close %s\n", res(CloseHandle(second)));
    there("second closed", FILE0);
    recreate("second closed");
    there("after", FILE0);
}

int main(int argc, char **argv) {
    HANDLE h, copy, h2;
    FILE_DISPOSITION_INFO di;
    if (argc > 1 && !strcmp(argv[1], "child"))
        return child();
    GetModuleFileNameW(NULL, self, MAX_PATH);
    CreateDirectoryW(DIR, NULL);

    access_case("GENERIC_READ|DELETE sharing all", GENERIC_READ | DELETE, ALL, OPEN_EXISTING, TRUE);
    access_case("GENERIC_READ sharing all", GENERIC_READ, ALL, OPEN_EXISTING, TRUE);
    access_case("GENERIC_WRITE sharing all", GENERIC_WRITE, ALL, OPEN_EXISTING, TRUE);
    access_case("GENERIC_READ|GENERIC_WRITE sharing all", GENERIC_READ | GENERIC_WRITE, ALL, OPEN_EXISTING, TRUE);
    access_case("GENERIC_ALL sharing all", GENERIC_ALL, ALL, OPEN_EXISTING, TRUE);
    access_case("DELETE sharing nothing", DELETE, 0, OPEN_EXISTING, TRUE);
    access_case("FILE_READ_ATTRIBUTES sharing all", FILE_READ_ATTRIBUTES, ALL, OPEN_EXISTING, TRUE);
    access_case("0 sharing all", 0, ALL, OPEN_EXISTING, TRUE);
    access_case("MAXIMUM_ALLOWED sharing all", MAXIMUM_ALLOWED, ALL, OPEN_EXISTING, TRUE);
    access_case("GENERIC_READ|DELETE sharing read+write", GENERIC_READ | DELETE, RW, OPEN_EXISTING, TRUE);
    access_case("GENERIC_READ|DELETE sharing read", GENERIC_READ | DELETE, FILE_SHARE_READ, OPEN_EXISTING, TRUE);
    access_case("GENERIC_READ|DELETE sharing nothing", GENERIC_READ | DELETE, 0, OPEN_EXISTING, TRUE);
    access_case("GENERIC_READ|GENERIC_WRITE|DELETE CREATE_NEW (new)", GENERIC_READ | GENERIC_WRITE | DELETE,
                FILE_SHARE_READ | FILE_SHARE_DELETE, CREATE_NEW, FALSE);
    access_case("GENERIC_READ|GENERIC_WRITE|DELETE CREATE_ALWAYS (new)", GENERIC_READ | GENERIC_WRITE | DELETE, 0,
                CREATE_ALWAYS, FALSE);
    access_case("GENERIC_READ|GENERIC_WRITE|DELETE CREATE_ALWAYS (there)", GENERIC_READ | GENERIC_WRITE | DELETE, 0,
                CREATE_ALWAYS, TRUE);
    access_case("GENERIC_READ|GENERIC_WRITE|DELETE OPEN_ALWAYS (new)", GENERIC_READ | GENERIC_WRITE | DELETE, 0,
                OPEN_ALWAYS, FALSE);
    access_case("GENERIC_READ|GENERIC_WRITE|DELETE CREATE_NEW (there)", GENERIC_READ | GENERIC_WRITE | DELETE, 0,
                CREATE_NEW, TRUE);
    access_case("GENERIC_READ|GENERIC_WRITE CREATE_ALWAYS (new)", GENERIC_READ | GENERIC_WRITE, 0, CREATE_ALWAYS,
                FALSE);
    access_case("GENERIC_READ|DELETE OPEN_EXISTING (not there)", GENERIC_READ | DELETE, ALL, OPEN_EXISTING, FALSE);

    second_case("after, GENERIC_READ sharing read+write", ALL, GENERIC_READ, RW, FALSE, FALSE, FALSE);
    second_case("after, GENERIC_READ sharing all", ALL, GENERIC_READ, ALL, FALSE, FALSE, FALSE);
    second_case("after, attributes sharing nothing", ALL, FILE_READ_ATTRIBUTES, 0, FALSE, FALSE, FALSE);
    second_case("after, GENERIC_READ sharing all, first sharing read+write", RW, GENERIC_READ, ALL, FALSE, FALSE, FALSE);
    second_case("after, GENERIC_READ|DELETE sharing all, flag too", ALL, GENERIC_READ | DELETE, ALL, FALSE, TRUE, FALSE);
    second_case("after, GENERIC_READ sharing all, DeleteFile while both open", ALL, GENERIC_READ, ALL, FALSE, FALSE, TRUE);
    second_case("after, GENERIC_READ|DELETE sharing all, flag too, DeleteFile while both open", ALL, GENERIC_READ | DELETE, ALL,
                FALSE, TRUE, TRUE);
    second_case("before, GENERIC_READ sharing read+write", ALL, GENERIC_READ, RW, TRUE, FALSE, FALSE);
    second_case("before, GENERIC_READ sharing all", ALL, GENERIC_READ, ALL, TRUE, FALSE, FALSE);
    second_case("before, GENERIC_WRITE sharing all, first sharing read", FILE_SHARE_READ, GENERIC_WRITE, ALL, TRUE, FALSE, FALSE);

    /* A duplicate of the handle. */
    printf("duplicate\n");
    make(FILE0);
    h = CreateFileW(FILE0, GENERIC_READ | DELETE, ALL, NULL, OPEN_EXISTING, DOC, NULL);
    printf("  open %s\n", ok_handle(h));
    printf("  DuplicateHandle %s\n",
           res(DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS)));
    printf("  first close %s\n", res(CloseHandle(h)));
    there("first closed", FILE0);
    pending("copy", copy);
    tries("first closed", FALSE);
    printf("  copy close %s\n", res(CloseHandle(copy)));
    there("copy closed", FILE0);

    /* The duplicate closed first. */
    printf("duplicate closed first\n");
    make(FILE0);
    h = CreateFileW(FILE0, GENERIC_READ | DELETE, ALL, NULL, OPEN_EXISTING, DOC, NULL);
    DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS);
    printf("  copy close %s\n", res(CloseHandle(copy)));
    there("copy closed", FILE0);
    pending("first", h);
    printf("  first close %s\n", res(CloseHandle(h)));
    there("first closed", FILE0);

    /* A handle a child inherited: the parent closes its own, then the
     * child closes it (or ends). */
    {
        SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
        int round;
        for (round = 0; round < 2; round++) {
            printf("inherited, the child %s\n", round ? "ends" : "closes it");
            make(FILE0);
            h = CreateFileW(FILE0, GENERIC_READ | DELETE, ALL, &sa, OPEN_EXISTING, DOC, NULL);
            printf("  open %s\n", ok_handle(h));
            spawn();
            printf("  parent close %s\n", res(CloseHandle(h)));
            there("parent closed", FILE0);
            tries("parent closed", FALSE);
            if (!round)
                printf("  child: close %s\n", ask("close", h));
            end_child();
            there("child done", FILE0);
        }
    }

    /* A folder: empty, and with a file in it. */
    printf("folder\n");
    CreateDirectoryW(SUB, NULL);
    h = CreateFileW(SUB, GENERIC_READ | DELETE, ALL, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | DOC, NULL);
    printf("  empty, backup semantics: open %s\n", ok_handle(h));
    if (h != INVALID_HANDLE_VALUE) {
        pending("open", h);
        printf("  CreateFile in it %s\n", ok_handle(h2 = CreateFileW(SUBFILE, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL)));
        CloseHandle(h2);
        DeleteFileW(SUBFILE);
        CloseHandle(h);
    }
    there("closed", SUB);
    CreateDirectoryW(SUB, NULL);
    h = CreateFileW(SUB, GENERIC_READ | DELETE, ALL, NULL, OPEN_EXISTING, DOC, NULL);
    printf("  empty, no backup semantics: open %s\n", ok_handle(h));
    CloseHandle(h);
    there("closed", SUB);
    CreateDirectoryW(SUB, NULL);
    make(SUBFILE);
    h = CreateFileW(SUB, GENERIC_READ | DELETE, ALL, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | DOC, NULL);
    printf("  not empty: open %s\n", ok_handle(h));
    if (h != INVALID_HANDLE_VALUE) {
        pending("open", h);
        CloseHandle(h);
    }
    there("closed", SUB);
    there("its file", SUBFILE);
    DeleteFileW(SUBFILE);
    RemoveDirectoryW(SUB);

    /* A read-only file. */
    printf("read-only\n");
    make(FILE0);
    SetFileAttributesW(FILE0, FILE_ATTRIBUTE_READONLY);
    h = CreateFileW(FILE0, GENERIC_READ | DELETE, ALL, NULL, OPEN_EXISTING, DOC, NULL);
    printf("  GENERIC_READ|DELETE: open %s\n", ok_handle(h));
    CloseHandle(h);
    there("closed", FILE0);
    h = CreateFileW(FILE0, GENERIC_READ, ALL, NULL, OPEN_EXISTING, DOC, NULL);
    printf("  GENERIC_READ: open %s\n", ok_handle(h));
    CloseHandle(h);
    there("closed", FILE0);
    h = CreateFileW(FILE0, GENERIC_READ | DELETE, ALL, NULL, CREATE_ALWAYS, DOC, NULL);
    printf("  CREATE_ALWAYS over it: open %s\n", ok_handle(h));
    CloseHandle(h);
    there("closed", FILE0);
    SetFileAttributesW(FILE0, FILE_ATTRIBUTE_NORMAL);
    DeleteFileW(FILE0);
    h = CreateFileW(FILE0, GENERIC_READ | GENERIC_WRITE | DELETE, ALL, NULL, CREATE_NEW, FILE_ATTRIBUTE_READONLY | DOC, NULL);
    printf("  CREATE_NEW read-only: open %s\n", ok_handle(h));
    if (h != INVALID_HANDLE_VALUE) {
        pending("open", h);
        CloseHandle(h);
    }
    there("closed", FILE0);
    SetFileAttributesW(FILE0, FILE_ATTRIBUTE_NORMAL);
    DeleteFileW(FILE0);

    /* FileDispositionInfo on the handle. */
    printf("disposition\n");
    make(FILE0);
    h = CreateFileW(FILE0, GENERIC_READ | DELETE, ALL, NULL, OPEN_EXISTING, DOC, NULL);
    di.DeleteFile = FALSE;
    printf("  DeleteFile FALSE %s\n", res(SetFileInformationByHandle(h, FileDispositionInfo, &di, sizeof di)));
    pending("open", h);
    CloseHandle(h);
    there("closed", FILE0);
    make(FILE0);
    h = CreateFileW(FILE0, GENERIC_READ | DELETE, ALL, NULL, OPEN_EXISTING, 0, NULL);
    di.DeleteFile = TRUE;
    printf("  no flag, DeleteFile TRUE %s\n", res(SetFileInformationByHandle(h, FileDispositionInfo, &di, sizeof di)));
    pending("open", h);
    there("set", FILE0);
    h2 = CreateFileW(FILE0, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
    printf("  open again %s\n", ok_handle(h2));
    CloseHandle(h2);
    CloseHandle(h);
    there("closed", FILE0);
    make(FILE0);
    h = CreateFileW(FILE0, GENERIC_READ | DELETE, ALL, NULL, OPEN_EXISTING, 0, NULL);
    h2 = CreateFileW(FILE0, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
    printf("  DeleteFile while open %s\n", res(DeleteFileW(FILE0)));
    there("deleted", FILE0);
    pending("open", h);
    CloseHandle(h);
    CloseHandle(h2);
    there("closed", FILE0);

    DeleteFileW(FILE0);
    RemoveDirectoryW(DIR);
    return 0;
}
