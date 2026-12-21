/* What the handle functions answer for a value that is no handle,
 * measured for #1223: a handle already closed, a value never handed out
 * and NULL; beside them the pseudo handles (-1 the process, -2 the
 * thread), the standard handle values (-10, -11, -12, after AllocConsole)
 * and real handles (a file, an event).
 *
 * For each value one line: GetFileType (`disk`, `char`, `pipe`,
 * `unknown`, with GetLastError when not NO_ERROR), GetHandleInformation
 * (its HANDLE_FLAG_INHERIT, or `err N`), then SetHandleInformation
 * (clearing HANDLE_FLAG_INHERIT), GetFileSizeEx, FlushFileBuffers,
 * DuplicateHandle (same access, into this process) and CloseHandle, each
 * `ok` or `err N` (GetLastError). The standard values are closed last of
 * all, after the others. The report goes to handle1223.txt, a file of
 * its own (the standard handles are among what is closed).
 *
 * cl /nologo /W3 handle1223.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>

static FILE *report;

static void err_or(const char *what, BOOL ok) {
    if (ok)
        fprintf(report, ", %s ok", what);
    else
        fprintf(report, ", %s err %lu", what, GetLastError());
}

static void describe(const char *name, HANDLE h, BOOL close) {
    DWORD type, flags;
    LARGE_INTEGER size;
    HANDLE copy = NULL;
    BOOL ok;
    fprintf(report, "%s:", name);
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
    err_or("set information", SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0));
    SetLastError(0);
    err_or("size", GetFileSizeEx(h, &size));
    SetLastError(0);
    err_or("flush", FlushFileBuffers(h));
    SetLastError(0);
    ok = DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS);
    err_or("duplicate", ok);
    if (ok)
        CloseHandle(copy);
    if (close) {
        SetLastError(0);
        err_or("close", CloseHandle(h));
    }
    fprintf(report, "\n");
}

int main(void) {
    HANDLE closed, file, event;
    report = fopen("handle1223.txt", "w");
    if (!report)
        return 1;
    fprintf(report, "AllocConsole %s\n", AllocConsole() ? "ok" : "failed");
    closed = CreateFileW(L"handle1223.data", GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    CloseHandle(closed);
    describe("closed", closed, TRUE);
    describe("never handed out", (HANDLE)(ULONG_PTR)0x7FFC, TRUE);
    describe("null", NULL, TRUE);
    describe("-1", (HANDLE)(LONG_PTR)-1, TRUE);
    describe("-2", (HANDLE)(LONG_PTR)-2, TRUE);
    file = CreateFileW(L"handle1223.data", GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    describe("file", file, TRUE);
    event = CreateEventW(NULL, TRUE, FALSE, NULL);
    describe("event", event, TRUE);
    describe("-10", (HANDLE)(LONG_PTR)-10, FALSE);
    describe("-11", (HANDLE)(LONG_PTR)-11, FALSE);
    describe("-12", (HANDLE)(LONG_PTR)-12, FALSE);
    describe("-10", (HANDLE)(LONG_PTR)-10, TRUE);
    describe("-11", (HANDLE)(LONG_PTR)-11, TRUE);
    describe("-12", (HANDLE)(LONG_PTR)-12, TRUE);
    describe("-11 after its close", (HANDLE)(LONG_PTR)-11, FALSE);
    fclose(report);
    DeleteFileW(L"handle1223.data");
    return 0;
}
