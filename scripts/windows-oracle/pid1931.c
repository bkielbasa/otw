/* Process ids and the processes behind them (#1931): KeePassXC's
 * QLockFile judges its lock file stale by OpenProcess and
 * GetExitCodeProcess of the pid written in it.
 *
 * Prints, with no raw ids (they differ every run):
 *   - whether this process's and its children's ids are multiples of 4
 *     and above 4, and whether two children got different ids;
 *   - OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION) and
 *     GetExitCodeProcess of a running child, of an ended child whose
 *     handles are still open, of one with only its thread handle open,
 *     and of one whose every handle was closed;
 *   - OpenProcess of ids no process has: 0, 1, 2, 3, 0x7FFFFFFC,
 *     0xFFFFFFFC, and this process's id + 1, + 2, + 3.
 *
 * pid1931.exe child N: exits with N at once; pid1931.exe wait: waits
 * for its standard input to close (a running child).
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define LIMITED PROCESS_QUERY_LIMITED_INFORMATION

static void open_line(const char *key, DWORD pid) {
    HANDLE h;
    DWORD err, code = 0xDEAD;
    BOOL got = FALSE;
    SetLastError(0xBEEF);
    h = OpenProcess(LIMITED, FALSE, pid);
    err = GetLastError();
    if (h) {
        SetLastError(0xBEEF);
        got = GetExitCodeProcess(h, &code);
        printf("%s open=ok err=%lu exitcode_ret=%d exitcode=%lu exitcode_err=%lu\n", key, err, got, code, got ? 0 : GetLastError());
        CloseHandle(h);
    } else {
        printf("%s open=fail err=%lu\n", key, err);
    }
}

static BOOL start(const char *how, PROCESS_INFORMATION *pi, HANDLE *in_write) {
    char path[MAX_PATH], line[MAX_PATH + 32];
    STARTUPINFOA si;
    HANDLE in_read = NULL;
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
    GetModuleFileNameA(NULL, path, MAX_PATH);
    snprintf(line, sizeof line, "\"%s\" %s", path, how);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    if (in_write) {
        if (!CreatePipe(&in_read, in_write, &sa, 0)) return FALSE;
        SetHandleInformation(*in_write, HANDLE_FLAG_INHERIT, 0);
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdInput = in_read;
        si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    }
    if (!CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, pi)) return FALSE;
    if (in_read) CloseHandle(in_read);
    return TRUE;
}

static const char *shape(DWORD pid) {
    return pid % 4 == 0 && pid > 4 ? "yes" : "no";
}

int main(int argc, char **argv) {
    PROCESS_INFORMATION a, b, c, run;
    HANDLE feed;
    DWORD me = GetCurrentProcessId(), code;
    char buffer[8];
    DWORD read;
    if (argc > 2 && !strcmp(argv[1], "child")) return atoi(argv[2]);
    if (argc > 1 && !strcmp(argv[1], "wait")) {
        ReadFile(GetStdHandle(STD_INPUT_HANDLE), buffer, sizeof buffer, &read, NULL);
        return 3;
    }
    printf("self multiple_of_4_above_4=%s\n", shape(me));

    /* A running child. */
    if (!start("wait", &run, &feed)) { printf("start wait failed %lu\n", GetLastError()); return 1; }
    printf("running multiple_of_4_above_4=%s differs_from_self=%s\n", shape(run.dwProcessId), run.dwProcessId != me ? "yes" : "no");
    open_line("running", run.dwProcessId);
    CloseHandle(feed);
    WaitForSingleObject(run.hProcess, 10000);
    open_line("running-ended-handles-open", run.dwProcessId);
    CloseHandle(run.hThread);
    CloseHandle(run.hProcess);
    open_line("running-ended-handles-closed", run.dwProcessId);

    /* Ended, its handles open. */
    if (!start("child 7", &a, NULL)) { printf("start a failed %lu\n", GetLastError()); return 1; }
    WaitForSingleObject(a.hProcess, 10000);
    GetExitCodeProcess(a.hProcess, &code);
    printf("ended own-handle exitcode=%lu\n", code);
    open_line("ended-handles-open", a.dwProcessId);
    /* Only its thread handle open. */
    CloseHandle(a.hProcess);
    open_line("ended-thread-handle-open", a.dwProcessId);
    CloseHandle(a.hThread);
    /* Every handle closed. */
    open_line("ended-handles-closed", a.dwProcessId);

    /* Two children: their ids. */
    if (!start("child 0", &b, NULL) || !start("child 0", &c, NULL)) { printf("start b/c failed %lu\n", GetLastError()); return 1; }
    printf("two-children multiple_of_4_above_4=%s,%s differ=%s\n", shape(b.dwProcessId), shape(c.dwProcessId), b.dwProcessId != c.dwProcessId ? "yes" : "no");
    WaitForSingleObject(b.hProcess, 10000);
    WaitForSingleObject(c.hProcess, 10000);
    CloseHandle(b.hProcess); CloseHandle(b.hThread);
    CloseHandle(c.hProcess); CloseHandle(c.hThread);

    /* Ids no process has. */
    open_line("id-0", 0);
    open_line("id-1", 1);
    open_line("id-2", 2);
    open_line("id-3", 3);
    open_line("id-7ffffffc", 0x7FFFFFFC);
    open_line("id-fffffffc", 0xFFFFFFFC);
    open_line("self", me);
    open_line("self+1", me + 1);
    open_line("self+2", me + 2);
    open_line("self+3", me + 3);
    return 0;
}
