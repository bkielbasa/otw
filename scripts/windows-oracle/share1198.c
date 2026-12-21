/* Share modes of a file handle a child process holds once its parent has
 * closed its own, measured for #1198: a handle the child inherited
 * (bInheritHandles, a PROC_THREAD_ATTRIBUTE_HANDLE_LIST naming it or
 * not), passed as its standard error (inheritable or not), or duplicated
 * into it with DuplicateHandle; and what is left when the child closes it
 * or ends.
 *
 * After each step the parent tries, on the file: an open for reading
 * sharing everything, one sharing read and write, one for its attributes
 * only sharing nothing, MoveFile to another name (and back), DeleteFile
 * (and the file made again). Each result is `ok` or `err N`
 * (GetLastError).
 *
 * The child is this program run as `share1198 child`: it reads commands
 * on its standard input ("size H", "close H", "sizestd", "closestd"; H
 * the handle in hex, "std" its standard error) and answers each with one
 * line; `share1198 idle` only waits to be ended. One call per printf: the
 * compiler evaluates a call's arguments right to left.
 *
 * cl /nologo /W3 share1198.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define DIR L"C:\\Share1198Dir"
#define FILE0 DIR L"\\target.data"
#define FILE2 DIR L"\\other.data"
#define MOVED DIR L"\\moved.data"
#define ALL (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
#define RW (FILE_SHARE_READ | FILE_SHARE_WRITE)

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

static void make(const wchar_t *path) {
    char zero[64] = {0};
    DWORD n;
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, zero, sizeof zero, &n, NULL);
    CloseHandle(h);
}

static BOOL size_of(HANDLE h) {
    LARGE_INTEGER size;
    return GetFileSizeEx(h, &size);
}

static int child(void) {
    char line[128], op[16];
    unsigned long long h;
    while (fgets(line, sizeof line, stdin)) {
        BOOL ok;
        h = 0;
        if (sscanf(line, "%15s %llx", op, &h) < 1)
            break;
        if (!strcmp(op, "size"))
            ok = size_of((HANDLE)(ULONG_PTR)h);
        else if (!strcmp(op, "close"))
            ok = CloseHandle((HANDLE)(ULONG_PTR)h);
        else if (!strcmp(op, "sizestd"))
            ok = size_of(GetStdHandle(STD_ERROR_HANDLE));
        else if (!strcmp(op, "closestd"))
            ok = CloseHandle(GetStdHandle(STD_ERROR_HANDLE));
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

/* What the parent may do with `path` now. */
static void tries(const char *when, const wchar_t *path) {
    HANDLE h;
    BOOL ok;
    printf("  %s:", when);
    h = CreateFileW(path, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
    printf(" open read sharing all %s,", res(h != INVALID_HANDLE_VALUE));
    CloseHandle(h);
    h = CreateFileW(path, GENERIC_READ, RW, NULL, OPEN_EXISTING, 0, NULL);
    printf(" sharing read+write %s,", res(h != INVALID_HANDLE_VALUE));
    CloseHandle(h);
    h = CreateFileW(path, 0, 0, NULL, OPEN_EXISTING, 0, NULL);
    printf(" attributes sharing nothing %s,", res(h != INVALID_HANDLE_VALUE));
    CloseHandle(h);
    ok = MoveFileW(path, MOVED);
    printf(" MoveFile %s", res(ok));
    if (ok)
        printf(" (back %s)", res(MoveFileW(MOVED, path)));
    ok = DeleteFileW(path);
    printf(", DeleteFile %s\n", res(ok));
    if (ok)
        make(path);
}

/* The child, talking through pipes; `inherit` its bInheritHandles,
 * `list` (with `count`) its PROC_THREAD_ATTRIBUTE_HANDLE_LIST (the pipes
 * are added), `err` its standard error (else the pipe). */
static void spawn(BOOL inherit, HANDLE *list, int count, HANDLE err) {
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
    HANDLE in_read, in_write, out_read, out_write, handles[8];
    STARTUPINFOEXW si;
    PROCESS_INFORMATION pi;
    wchar_t cmd[MAX_PATH + 16];
    SIZE_T size = 0;
    DWORD flags = 0;
    int i;
    memset(&si, 0, sizeof si);
    si.StartupInfo.cb = sizeof si;
    CreatePipe(&in_read, &in_write, &sa, 0);
    CreatePipe(&out_read, &out_write, &sa, 0);
    SetHandleInformation(in_write, HANDLE_FLAG_INHERIT, 0);
    SetHandleInformation(out_read, HANDLE_FLAG_INHERIT, 0);
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = in_read;
    si.StartupInfo.hStdOutput = out_write;
    si.StartupInfo.hStdError = err ? err : out_write;
    if (list) {
        handles[0] = in_read;
        handles[1] = out_write;
        for (i = 0; i < count; i++)
            handles[2 + i] = list[i];
        InitializeProcThreadAttributeList(NULL, 1, 0, &size);
        si.lpAttributeList = (LPPROC_THREAD_ATTRIBUTE_LIST)malloc(size);
        InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &size);
        UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles, (2 + count) * sizeof(HANDLE), NULL, NULL);
        flags = EXTENDED_STARTUPINFO_PRESENT;
    }
    swprintf(cmd, MAX_PATH + 16, L"\"%s\" child", self);
    printf("child: start %s\n", res(CreateProcessW(self, cmd, NULL, NULL, inherit, flags, NULL, NULL, &si.StartupInfo, &pi)));
    if (list) {
        DeleteProcThreadAttributeList(si.lpAttributeList);
        free(si.lpAttributeList);
    }
    CloseHandle(in_read);
    CloseHandle(out_write);
    CloseHandle(pi.hThread);
    to_child = in_write;
    from_child = out_read;
    child_process = pi.hProcess;
}

static void end_child(void) {
    CloseHandle(to_child);
    printf("child: ended %s\n", WaitForSingleObject(child_process, 10000) == WAIT_OBJECT_0 ? "ok" : "timeout");
    CloseHandle(child_process);
    CloseHandle(from_child);
}

static HANDLE open_file(const wchar_t *path, DWORD access, DWORD share, BOOL inheritable) {
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, inheritable};
    return CreateFileW(path, access, share, &sa, OPEN_EXISTING, 0, NULL);
}

int main(int argc, char **argv) {
    OSVERSIONINFOW v = {sizeof v};
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi;
    wchar_t cmd[MAX_PATH + 16];
    HANDLE h, h2, c;
    if (argc > 1 && !strcmp(argv[1], "child"))
        return child();
    if (argc > 1 && !strcmp(argv[1], "idle")) {
        Sleep(INFINITE);
        return 0;
    }
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("Windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    CreateDirectoryW(DIR, NULL);
    make(FILE0);
    make(FILE2);

    printf("\n== inherited, read and write, sharing nothing\n");
    h = open_file(FILE0, GENERIC_READ | GENERIC_WRITE, 0, TRUE);
    printf("parent: open %s\n", res(h != INVALID_HANDLE_VALUE));
    spawn(TRUE, NULL, 0, NULL);
    tries("both hold it", FILE0);
    printf("parent: close %s\n", res(CloseHandle(h)));
    tries("the child holds it", FILE0);
    printf("child: size %s", ask("size", h));
    printf(", close %s\n", ask("close", h));
    tries("nobody holds it", FILE0);
    end_child();

    printf("\n== inherited, read, sharing read and write; the child ends\n");
    h = open_file(FILE0, GENERIC_READ, RW, TRUE);
    printf("parent: open %s\n", res(h != INVALID_HANDLE_VALUE));
    spawn(TRUE, NULL, 0, NULL);
    printf("parent: close %s\n", res(CloseHandle(h)));
    tries("the child holds it", FILE0);
    printf("child: size %s\n", ask("size", h));
    end_child();
    tries("the child ended", FILE0);

    printf("\n== inheritable, but bInheritHandles FALSE\n");
    h = open_file(FILE0, GENERIC_READ | GENERIC_WRITE, 0, TRUE);
    printf("parent: open %s\n", res(h != INVALID_HANDLE_VALUE));
    swprintf(cmd, MAX_PATH + 16, L"\"%s\" idle", self);
    printf("child: start %s\n", res(CreateProcessW(self, cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)));
    printf("parent: close %s\n", res(CloseHandle(h)));
    tries("only the parent held it", FILE0);
    TerminateProcess(pi.hProcess, 0);
    WaitForSingleObject(pi.hProcess, 10000);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);

    printf("\n== a handle list naming the other file only\n");
    h = open_file(FILE0, GENERIC_READ | GENERIC_WRITE, 0, TRUE);
    h2 = open_file(FILE2, GENERIC_READ | GENERIC_WRITE, 0, TRUE);
    printf("parent: open %s, other %s\n", res(h != INVALID_HANDLE_VALUE), res(h2 != INVALID_HANDLE_VALUE));
    spawn(TRUE, &h2, 1, NULL);
    printf("parent: close %s, other %s\n", res(CloseHandle(h)), res(CloseHandle(h2)));
    tries("not listed", FILE0);
    tries("listed", FILE2);
    printf("child: size %s", ask("size", h));
    printf(", other %s\n", ask("size", h2));
    printf("child: close other %s\n", ask("close", h2));
    tries("listed, closed by the child", FILE2);
    end_child();

    printf("\n== standard error, inheritable\n");
    h = open_file(FILE0, GENERIC_READ | GENERIC_WRITE, 0, TRUE);
    printf("parent: open %s\n", res(h != INVALID_HANDLE_VALUE));
    spawn(TRUE, NULL, 0, h);
    printf("parent: close %s\n", res(CloseHandle(h)));
    tries("the child holds it", FILE0);
    printf("child: size %s", ask("sizestd", NULL));
    printf(", close %s\n", ask("closestd", NULL));
    tries("nobody holds it", FILE0);
    end_child();

    printf("\n== standard error, not inheritable\n");
    h = open_file(FILE0, GENERIC_READ | GENERIC_WRITE, 0, FALSE);
    printf("parent: open %s\n", res(h != INVALID_HANDLE_VALUE));
    spawn(TRUE, NULL, 0, h);
    tries("both hold it", FILE0);
    printf("parent: close %s\n", res(CloseHandle(h)));
    tries("the parent closed it", FILE0);
    printf("child: size %s\n", ask("sizestd", NULL));
    end_child();

    printf("\n== DuplicateHandle into the child\n");
    h = open_file(FILE0, GENERIC_READ | GENERIC_WRITE, 0, FALSE);
    printf("parent: open %s\n", res(h != INVALID_HANDLE_VALUE));
    spawn(TRUE, NULL, 0, NULL);
    printf("parent: duplicate %s\n", res(DuplicateHandle(GetCurrentProcess(), h, child_process, &c, 0, FALSE, DUPLICATE_SAME_ACCESS)));
    printf("parent: close %s\n", res(CloseHandle(h)));
    tries("the child holds it", FILE0);
    printf("child: size %s", ask("size", c));
    printf(", close %s\n", ask("close", c));
    tries("nobody holds it", FILE0);
    end_child();

    DeleteFileW(FILE0);
    DeleteFileW(FILE2);
    DeleteFileW(MOVED);
    RemoveDirectoryW(DIR);
    return 0;
}
