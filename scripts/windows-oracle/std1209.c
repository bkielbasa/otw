/* The standard handles a child process gets, measured for #1209: a file,
 * a pipe, NUL or the console passed as its standard output, the handle
 * inheritable or not, bInheritHandles TRUE or FALSE; with
 * STARTF_USESTDHANDLES or as the parent's own standard output
 * (SetStdHandle) without it; with a PROC_THREAD_ATTRIBUTE_HANDLE_LIST
 * naming it or not; and with CREATE_NEW_CONSOLE, DETACHED_PROCESS and
 * CREATE_NO_WINDOW; for a console program and for a window program
 * (the same source as std1209w.exe, /SUBSYSTEM:WINDOWS).
 *
 * The child is this program run as `std1209 child REPORT IN OUT ERR` (the
 * values it was given, in hex). For each of its standard handles it
 * writes one line to the file REPORT: GetStdHandle's value (`null`, `-1`,
 * `same` as given or `other`), GetFileType (`disk`, `char`, `pipe`,
 * `unknown`, with GetLastError when not NO_ERROR), GetHandleInformation's
 * HANDLE_FLAG_INHERIT, GetConsoleMode, and (output and error) WriteFile
 * of one byte. The parent prints the lines, then what reached its file or
 * pipe (bytes). Each result is `ok` or `err N` (GetLastError). One call
 * per printf: the compiler evaluates a call's arguments right to left.
 *
 * cl /nologo /W3 std1209.c
 * cl /nologo /W3 /Fe:std1209w.exe std1209.c /link /subsystem:windows /entry:mainCRTStartup */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define DIR L"C:\\Std1209Dir"
#define REPORT DIR L"\\report.txt"
#define OUT DIR L"\\out.data"
#define OTHER DIR L"\\other.data"

static FILE *report;

static void err_or(const char *what, BOOL ok) {
    if (ok)
        fprintf(report, ", %s ok", what);
    else
        fprintf(report, ", %s err %lu", what, GetLastError());
}

static void describe(const char *name, DWORD which, unsigned long long given, BOOL write) {
    HANDLE h = GetStdHandle(which);
    DWORD type, flags, mode, n;
    unsigned long long v = (unsigned long long)(ULONG_PTR)h;
    fprintf(report, "  %s: %s", name, h == NULL ? "null" : h == INVALID_HANDLE_VALUE ? "-1" : v == given ? "same" : "other");
    SetLastError(0);
    type = GetFileType(h);
    fprintf(report, ", type %s", type == FILE_TYPE_DISK ? "disk" : type == FILE_TYPE_CHAR ? "char" : type == FILE_TYPE_PIPE ? "pipe" : "unknown");
    if (GetLastError())
        fprintf(report, " (err %lu)", GetLastError());
    if (GetHandleInformation(h, &flags))
        fprintf(report, ", %s", flags & HANDLE_FLAG_INHERIT ? "inheritable" : "not inheritable");
    else
        fprintf(report, ", information err %lu", GetLastError());
    err_or("console mode", GetConsoleMode(h, &mode));
    if (write)
        err_or("write", WriteFile(h, "x", 1, &n, NULL));
    fprintf(report, "\n");
}

static int child(char **argv) {
    report = _wfopen(REPORT, L"w");
    if (!report)
        return 1;
    describe("input", STD_INPUT_HANDLE, _strtoui64(argv[3], NULL, 16), FALSE);
    describe("output", STD_OUTPUT_HANDLE, _strtoui64(argv[4], NULL, 16), TRUE);
    describe("error", STD_ERROR_HANDLE, _strtoui64(argv[5], NULL, 16), TRUE);
    fclose(report);
    return 0;
}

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

static wchar_t self[MAX_PATH];

enum kind { FILE_, PIPE, NUL_, CONSOLE, KINDS };
static const char *kind_names[KINDS] = {"file", "pipe", "NUL", "console"};

/* The handle of `kind` the child is to write to; `*read` the pipe's read
 * end (not inheritable). */
static HANDLE make(enum kind kind, BOOL inheritable, HANDLE *read) {
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, inheritable};
    HANDLE h = NULL;
    *read = NULL;
    switch (kind) {
    case FILE_:
        h = CreateFileW(OUT, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, CREATE_ALWAYS, 0, NULL);
        break;
    case PIPE:
        CreatePipe(read, &h, &sa, 0);
        SetHandleInformation(*read, HANDLE_FLAG_INHERIT, 0);
        break;
    case NUL_:
        h = CreateFileW(L"NUL", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, 0, NULL);
        break;
    case CONSOLE:
        h = CreateFileW(L"CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, 0, NULL);
        break;
    default:
        break;
    }
    return h;
}

/* Bytes that reached the handle of `kind`. */
static void arrived(enum kind kind, HANDLE h, HANDLE read) {
    LARGE_INTEGER size;
    DWORD avail = 0;
    if (kind == FILE_) {
        if (GetFileSizeEx(h, &size))
            printf("  arrived: %lld bytes\n", size.QuadPart);
        else
            printf("  arrived: err %lu\n", GetLastError());
    } else if (kind == PIPE) {
        if (PeekNamedPipe(read, NULL, 0, NULL, &avail, NULL))
            printf("  arrived: %lu bytes\n", avail);
        else
            printf("  arrived: err %lu\n", GetLastError());
    }
}

/* Start the child and print its report. `std` its STARTF_USESTDHANDLES
 * handles (else none), `list` (with `count`) its handle list. */
static wchar_t *child_exe = self;

static void run(BOOL inherit, DWORD flags, HANDLE *std, HANDLE *list, int count) {
    STARTUPINFOEXW si;
    PROCESS_INFORMATION pi;
    wchar_t cmd[MAX_PATH + 128];
    HANDLE given[3];
    SIZE_T size = 0;
    char line[512];
    FILE *f;
    int i;
    memset(&si, 0, sizeof si);
    si.StartupInfo.cb = sizeof si;
    for (i = 0; i < 3; i++)
        given[i] = std ? std[i] : GetStdHandle(STD_INPUT_HANDLE - i);
    if (std) {
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = std[0];
        si.StartupInfo.hStdOutput = std[1];
        si.StartupInfo.hStdError = std[2];
    }
    if (list) {
        InitializeProcThreadAttributeList(NULL, 1, 0, &size);
        si.lpAttributeList = (LPPROC_THREAD_ATTRIBUTE_LIST)malloc(size);
        InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &size);
        UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, list, count * sizeof(HANDLE), NULL, NULL);
        flags |= EXTENDED_STARTUPINFO_PRESENT;
    }
    DeleteFileW(REPORT);
    swprintf(cmd, MAX_PATH + 128, L"\"%s\" child \"%s\" %llx %llx %llx", child_exe, REPORT, (unsigned long long)(ULONG_PTR)given[0],
             (unsigned long long)(ULONG_PTR)given[1], (unsigned long long)(ULONG_PTR)given[2]);
    if (!CreateProcessW(child_exe, cmd, NULL, NULL, inherit, flags, NULL, NULL, &si.StartupInfo, &pi)) {
        printf("  start err %lu\n", GetLastError());
    } else {
        WaitForSingleObject(pi.hProcess, 10000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        f = _wfopen(REPORT, L"r");
        if (!f) {
            printf("  no report\n");
        } else {
            while (fgets(line, sizeof line, f))
                fputs(line, stdout);
            fclose(f);
        }
    }
    if (list) {
        DeleteProcThreadAttributeList(si.lpAttributeList);
        free(si.lpAttributeList);
    }
}

static const char *yes(BOOL b) { return b ? "TRUE" : "FALSE"; }

int main(int argc, char **argv) {
    OSVERSIONINFOW v = {sizeof v};
    HANDLE saved[3], h, read, other, std[3], list[2];
    int k, inheritable, inherit, i, n;
    static wchar_t gui[MAX_PATH];
    static const DWORD flags[3] = {CREATE_NEW_CONSOLE, DETACHED_PROCESS, CREATE_NO_WINDOW};
    static const char *flag_names[3] = {"CREATE_NEW_CONSOLE", "DETACHED_PROCESS", "CREATE_NO_WINDOW"};
    if (argc > 5 && !strcmp(argv[1], "child"))
        return child(argv);
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("Windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    CreateDirectoryW(DIR, NULL);
    /* A console of its own for CONOUT$ (the runner's may have none); the
     * C runtime keeps writing where it wrote. */
    for (i = 0; i < 3; i++)
        saved[i] = GetStdHandle(STD_INPUT_HANDLE - i);
    FreeConsole();
    printf("AllocConsole %s\n", res(AllocConsole()));
    for (i = 0; i < 3; i++)
        SetStdHandle(STD_INPUT_HANDLE - i, saved[i]);

    for (k = 0; k < KINDS; k++)
        for (inheritable = 1; inheritable >= 0; inheritable--)
            for (inherit = 1; inherit >= 0; inherit--) {
                printf("\n== STARTF_USESTDHANDLES, output %s, %s, bInheritHandles %s\n", kind_names[k],
                       inheritable ? "inheritable" : "not inheritable", yes(inherit));
                h = make((enum kind)k, inheritable, &read);
                std[0] = NULL;
                std[1] = h;
                std[2] = NULL;
                run(inherit, 0, std, NULL, 0);
                arrived((enum kind)k, h, read);
                CloseHandle(h);
                if (read)
                    CloseHandle(read);
            }

    for (k = 0; k < KINDS; k++)
        for (inheritable = 1; inheritable >= 0; inheritable--)
            for (inherit = 1; inherit >= 0; inherit--) {
                printf("\n== no STARTF_USESTDHANDLES, the parent's output %s, %s, bInheritHandles %s\n", kind_names[k],
                       inheritable ? "inheritable" : "not inheritable", yes(inherit));
                h = make((enum kind)k, inheritable, &read);
                SetStdHandle(STD_INPUT_HANDLE, NULL);
                SetStdHandle(STD_OUTPUT_HANDLE, h);
                SetStdHandle(STD_ERROR_HANDLE, NULL);
                run(inherit, 0, NULL, NULL, 0);
                for (i = 0; i < 3; i++)
                    SetStdHandle(STD_INPUT_HANDLE - i, saved[i]);
                arrived((enum kind)k, h, read);
                CloseHandle(h);
                if (read)
                    CloseHandle(read);
            }

    for (k = 0; k < 2; k++)
        for (i = 0; i < 2; i++) {
            printf("\n== a handle list %s, output %s, inheritable, bInheritHandles TRUE\n", i ? "naming another file only" : "naming it",
                   kind_names[k]);
            h = make((enum kind)k, TRUE, &read);
            {
                SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
                other = CreateFileW(OTHER, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, CREATE_ALWAYS, 0, NULL);
            }
            list[0] = i ? other : h;
            std[0] = NULL;
            std[1] = h;
            std[2] = NULL;
            run(TRUE, 0, std, list, 1);
            arrived((enum kind)k, h, read);
            CloseHandle(h);
            CloseHandle(other);
            if (read)
                CloseHandle(read);
        }

    for (i = 0; i < 3; i++)
        for (k = 0; k < 2; k++) {
            printf("\n== %s, %s, output file, inheritable, bInheritHandles TRUE\n", flag_names[i],
                   k ? "no STARTF_USESTDHANDLES (the parent's output)" : "STARTF_USESTDHANDLES");
            h = make(FILE_, TRUE, &read);
            std[0] = NULL;
            std[1] = h;
            std[2] = NULL;
            if (k) {
                SetStdHandle(STD_INPUT_HANDLE, NULL);
                SetStdHandle(STD_OUTPUT_HANDLE, h);
                SetStdHandle(STD_ERROR_HANDLE, NULL);
            }
            run(TRUE, flags[i], k ? NULL : std, NULL, 0);
            for (inherit = 0; inherit < 3; inherit++)
                SetStdHandle(STD_INPUT_HANDLE - inherit, saved[inherit]);
            arrived(FILE_, h, read);
            CloseHandle(h);
        }

    /* The same as a window program (std1209w.exe, /SUBSYSTEM:WINDOWS). */
    wcscpy(gui, self);
    wcscpy(wcsrchr(gui, L'\\') + 1, L"std1209w.exe");
    child_exe = gui;
    for (k = 0; k < 2; k++)
        for (i = 0; i < 2; i++)
            for (inheritable = 1; inheritable >= 0; inheritable--)
                for (inherit = 1; inherit >= 0; inherit--) {
                    printf("\n== window program, %s, output %s, %s, bInheritHandles %s\n",
                           i ? "no STARTF_USESTDHANDLES (the parent's output)" : "STARTF_USESTDHANDLES", kind_names[k],
                           inheritable ? "inheritable" : "not inheritable", yes(inherit));
                    h = make((enum kind)k, inheritable, &read);
                    std[0] = NULL;
                    std[1] = h;
                    std[2] = NULL;
                    if (i) {
                        SetStdHandle(STD_INPUT_HANDLE, NULL);
                        SetStdHandle(STD_OUTPUT_HANDLE, h);
                        SetStdHandle(STD_ERROR_HANDLE, NULL);
                    }
                    run(inherit, 0, i ? NULL : std, NULL, 0);
                    for (n = 0; n < 3; n++)
                        SetStdHandle(STD_INPUT_HANDLE - n, saved[n]);
                    arrived((enum kind)k, h, read);
                    CloseHandle(h);
                    if (read)
                        CloseHandle(read);
                }
    for (i = 0; i < 3; i++) {
        printf("\n== window program, %s, no STARTF_USESTDHANDLES (the parent's output), output file, inheritable, bInheritHandles TRUE\n",
               flag_names[i]);
        h = make(FILE_, TRUE, &read);
        SetStdHandle(STD_INPUT_HANDLE, NULL);
        SetStdHandle(STD_OUTPUT_HANDLE, h);
        SetStdHandle(STD_ERROR_HANDLE, NULL);
        run(TRUE, flags[i], NULL, NULL, 0);
        for (n = 0; n < 3; n++)
            SetStdHandle(STD_INPUT_HANDLE - n, saved[n]);
        arrived(FILE_, h, read);
        CloseHandle(h);
    }

    DeleteFileW(REPORT);
    DeleteFileW(OUT);
    DeleteFileW(OTHER);
    RemoveDirectoryW(DIR);
    return 0;
}
