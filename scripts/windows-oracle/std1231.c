/* What the handle calls do with the standard values -10, -11 and -12, and
 * what CloseHandle((HANDLE)-11) does to the standard output, measured for
 * #1231: with a console and with redirected handles (pipes, files).
 *
 * The runner's own process has no console of its own to get (AllocConsole
 * failed in #1223's probe), so each case is a child of this program, run
 * with a timeout:
 *   console      CREATE_NEW_CONSOLE, no STARTF_USESTDHANDLES
 *   allocconsole DETACHED_PROCESS, the child calls AllocConsole first
 *   pipes        STARTF_USESTDHANDLES: an inherited pipe for each
 *   files        STARTF_USESTDHANDLES: an inherited file for each
 * The child writes its report to a file named on its command line; the
 * parent copies it into std1231.txt, then what reached the pipes or
 * files.
 *
 * A child's line per value: GetStdHandle (`itself` when it answers the
 * value, `null`, `invalid`, or `handle`), GetFileType (with GetLastError
 * when set), GetHandleInformation's flags, GetConsoleMode, FlushFileBuffers,
 * WriteFile of one byte and DuplicateHandle (same access, into this
 * process), each `ok` or `err N`. Then CloseHandle(-11) and the lines
 * again, the handle GetStdHandle(-11) answered before (`old -11`) too,
 * then CloseHandle(-11) once more, CloseHandle(-10) and (-12).
 *
 * cl /nologo /W3 std1231.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

static FILE *report;

static void err_or(const char *what, BOOL ok) {
    if (ok)
        fprintf(report, ", %s ok", what);
    else
        fprintf(report, ", %s err %lu", what, GetLastError());
}

static const char *std_kind(DWORD which, HANDLE before) {
    HANDLE h = GetStdHandle(which);
    if (h == NULL)
        return "null";
    if (h == INVALID_HANDLE_VALUE)
        return "invalid";
    if (h == (HANDLE)(LONG_PTR)(LONG)which)
        return "itself";
    if (before && h == before)
        return "handle as before";
    return "handle";
}

static void describe(const char *name, HANDLE h, DWORD which, HANDLE before) {
    DWORD type, flags, mode, written;
    HANDLE copy = NULL;
    BOOL ok;
    fprintf(report, "%s:", name);
    if (which)
        fprintf(report, " getstd %s,", std_kind(which, before));
    SetLastError(0);
    type = GetFileType(h);
    fprintf(report, " type %s", type == FILE_TYPE_DISK ? "disk" : type == FILE_TYPE_CHAR ? "char" : type == FILE_TYPE_PIPE ? "pipe" : "unknown");
    if (GetLastError())
        fprintf(report, " (err %lu)", GetLastError());
    SetLastError(0);
    if (GetHandleInformation(h, &flags))
        fprintf(report, ", information %lu", flags);
    else
        fprintf(report, ", information err %lu", GetLastError());
    SetLastError(0);
    err_or("console mode", GetConsoleMode(h, &mode));
    SetLastError(0);
    err_or("flush", FlushFileBuffers(h));
    SetLastError(0);
    err_or("write", WriteFile(h, "x", 1, &written, NULL));
    SetLastError(0);
    ok = DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS);
    err_or("duplicate", ok);
    if (ok)
        CloseHandle(copy);
    fprintf(report, "\n");
    fflush(report);
}

static void close_line(const char *name, HANDLE h) {
    SetLastError(0);
    fprintf(report, "%s:", name);
    if (CloseHandle(h))
        fprintf(report, " ok\n");
    else
        fprintf(report, " err %lu\n", GetLastError());
    fflush(report);
}

static void all_three(const char *when, HANDLE out_before) {
    char name[64];
    sprintf(name, "-10 %s", when);
    describe(name, (HANDLE)(LONG_PTR)-10, STD_INPUT_HANDLE, NULL);
    sprintf(name, "-11 %s", when);
    describe(name, (HANDLE)(LONG_PTR)-11, STD_OUTPUT_HANDLE, out_before);
    sprintf(name, "-12 %s", when);
    describe(name, (HANDLE)(LONG_PTR)-12, STD_ERROR_HANDLE, NULL);
}

static int child(const char *mode, const char *path) {
    HANDLE out;
    report = fopen(path, "w");
    if (!report)
        return 1;
    if (strcmp(mode, "allocconsole") == 0)
        fprintf(report, "AllocConsole %s\n", AllocConsole() ? "ok" : "failed");
    all_three("before", NULL);
    out = GetStdHandle(STD_OUTPUT_HANDLE);
    describe("real -11 before", out, 0, NULL);
    close_line("close -11", (HANDLE)(LONG_PTR)-11);
    all_three("after closing -11", out);
    describe("old -11", out, 0, NULL);
    close_line("close -11 again", (HANDLE)(LONG_PTR)-11);
    close_line("close old -11", out);
    close_line("close -10", (HANDLE)(LONG_PTR)-10);
    close_line("close -12", (HANDLE)(LONG_PTR)-12);
    all_three("after closing all", out);
    fclose(report);
    return 0;
}

static FILE *main_report;

static void copy_child(const char *path) {
    char line[1024];
    FILE *f = fopen(path, "r");
    if (!f) {
        fprintf(main_report, "(no report)\n");
        return;
    }
    while (fgets(line, sizeof line, f))
        fputs(line, main_report);
    fclose(f);
    DeleteFileA(path);
}

/* A pipe read while the child runs (FlushFileBuffers of a pipe waits for
 * its reader). */
struct drained {
    HANDLE pipe;
    DWORD total;
};

static DWORD WINAPI drain(void *arg) {
    struct drained *d = arg;
    char buf[256];
    DWORD got;
    while (ReadFile(d->pipe, buf, sizeof buf, &got, NULL) && got)
        d->total += got;
    return 0;
}

static void file_size(const char *name, const char *path) {
    WIN32_FILE_ATTRIBUTE_DATA data;
    if (GetFileAttributesExA(path, GetFileExInfoStandard, &data))
        fprintf(main_report, "%s received %lu bytes\n", name, data.nFileSizeLow);
    else
        fprintf(main_report, "%s missing\n", name);
    DeleteFileA(path);
}

static void run(const char *mode) {
    char self[MAX_PATH], line[2 * MAX_PATH];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
    HANDLE in_r = NULL, in_w = NULL, out_r = NULL, out_w = NULL, err_r = NULL, err_w = NULL;
    DWORD flags = 0, code = 0;
    BOOL inherit = FALSE, ok;
    struct drained out_d = {NULL, 0}, err_d = {NULL, 0};
    HANDLE readers[2] = {NULL, NULL};
    const char *path = "std1231-child.txt";
    GetModuleFileNameA(NULL, self, MAX_PATH);
    sprintf(line, "\"%s\" child %s %s", self, mode, path);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    fprintf(main_report, "== %s ==\n", mode);
    fflush(main_report);
    if (strcmp(mode, "console") == 0) {
        flags = CREATE_NEW_CONSOLE;
    } else if (strcmp(mode, "allocconsole") == 0) {
        flags = DETACHED_PROCESS;
    } else if (strcmp(mode, "pipes") == 0) {
        CreatePipe(&in_r, &in_w, &sa, 0);
        CreatePipe(&out_r, &out_w, &sa, 0);
        CreatePipe(&err_r, &err_w, &sa, 0);
        SetHandleInformation(in_w, HANDLE_FLAG_INHERIT, 0);
        SetHandleInformation(out_r, HANDLE_FLAG_INHERIT, 0);
        SetHandleInformation(err_r, HANDLE_FLAG_INHERIT, 0);
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdInput = in_r;
        si.hStdOutput = out_w;
        si.hStdError = err_w;
        inherit = TRUE;
    } else {
        in_r = CreateFileA("std1231-in.data", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, &sa, CREATE_ALWAYS, 0, NULL);
        out_w = CreateFileA("std1231-out.data", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, &sa, CREATE_ALWAYS, 0, NULL);
        err_w = CreateFileA("std1231-err.data", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, &sa, CREATE_ALWAYS, 0, NULL);
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdInput = in_r;
        si.hStdOutput = out_w;
        si.hStdError = err_w;
        inherit = TRUE;
    }
    ok = CreateProcessA(NULL, line, NULL, NULL, inherit, flags, NULL, NULL, &si, &pi);
    if (in_r) CloseHandle(in_r);
    if (out_w) CloseHandle(out_w);
    if (err_w) CloseHandle(err_w);
    if (!ok) {
        fprintf(main_report, "CreateProcess err %lu\n", GetLastError());
        return;
    }
    if (out_r) {
        out_d.pipe = out_r;
        err_d.pipe = err_r;
        readers[0] = CreateThread(NULL, 0, drain, &out_d, 0, NULL);
        readers[1] = CreateThread(NULL, 0, drain, &err_d, 0, NULL);
    }
    if (WaitForSingleObject(pi.hProcess, 30000) != WAIT_OBJECT_0) {
        TerminateProcess(pi.hProcess, 99);
        WaitForSingleObject(pi.hProcess, 5000);
        fprintf(main_report, "timed out\n");
    }
    GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    copy_child(path);
    fprintf(main_report, "exit %lu\n", code);
    if (strcmp(mode, "pipes") == 0) {
        WaitForMultipleObjects(2, readers, TRUE, 5000);
        fprintf(main_report, "stdout pipe received %lu bytes\n", out_d.total);
        fprintf(main_report, "stderr pipe received %lu bytes\n", err_d.total);
        CloseHandle(out_r);
        CloseHandle(err_r);
        CloseHandle(in_w);
    } else if (strcmp(mode, "files") == 0) {
        file_size("stdin file", "std1231-in.data");
        file_size("stdout file", "std1231-out.data");
        file_size("stderr file", "std1231-err.data");
    }
}

int main(int argc, char **argv) {
    if (argc == 4 && strcmp(argv[1], "child") == 0)
        return child(argv[2], argv[3]);
    main_report = fopen("std1231.txt", "w");
    if (!main_report)
        return 1;
    fprintf(main_report, "%d-bit\n", (int)sizeof(void *) * 8);
    run("console");
    run("allocconsole");
    run("pipes");
    run("files");
    fclose(main_report);
    return 0;
}
