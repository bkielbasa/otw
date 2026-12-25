/* What GetProcessTimes answers for a child process that runs and for
 * one that has ended, measured for #2046 (VS Code's main process stops
 * at Chromium's CHECK when GetProcessTimes of an ended child's handle
 * fails: ProcessMetrics::GetCumulativeCPUUsage).
 *
 * The child is this program again (`pt2046 child N`), which spins a
 * little and exits with N. One line per call:
 * `CASE: ret R err E creation C exit X kernel K user U` with each time
 * told as 0, "set" (nonzero) or "seed" (the value put there before the
 * call, unchanged); exit compared with creation as `exit>=creation`.
 *
 * cl /nologo /W3 /MT pt2046.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const ULONGLONG SEED = 0x1122334455667788ULL;

static ULONGLONG u(FILETIME f) {
    return ((ULONGLONG)f.dwHighDateTime << 32) | f.dwLowDateTime;
}

static FILETIME seeded(void) {
    FILETIME f;
    f.dwLowDateTime = (DWORD)SEED;
    f.dwHighDateTime = (DWORD)(SEED >> 32);
    return f;
}

static const char *what(ULONGLONG v) {
    return v == SEED ? "seed" : v == 0 ? "0" : "set";
}

static void times(const char *label, HANDLE process) {
    FILETIME c = seeded(), x = seeded(), k = seeded(), us = seeded();
    SetLastError(0);
    BOOL r = GetProcessTimes(process, &c, &x, &k, &us);
    DWORD e = GetLastError();
    printf("%s: ret %d err %lu creation %s exit %s kernel %s user %s", label, r, e, what(u(c)), what(u(x)), what(u(k)), what(u(us)));
    if (r && u(x) != SEED && u(x) != 0) {
        printf(" exit>=creation %d", u(x) >= u(c));
    }
    printf("\n");
}

int main(int argc, char **argv) {
    if (argc == 3 && strcmp(argv[1], "child") == 0) {
        volatile unsigned long spin = 0;
        for (unsigned long i = 0; i < 50000000UL; i++) {
            spin += i;
        }
        return atoi(argv[2]);
    }
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer %u\n", (unsigned)sizeof(void *));
    char self[MAX_PATH];
    GetModuleFileNameA(NULL, self, MAX_PATH);
    char line[MAX_PATH + 32];
    sprintf(line, "\"%s\" child 3", self);
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, CREATE_SUSPENDED, NULL, NULL, &si, &pi)) {
        printf("CreateProcess failed %lu\n", GetLastError());
        return 1;
    }
    times("suspended", pi.hProcess);
    HANDLE limited = NULL, none = NULL;
    DuplicateHandle(GetCurrentProcess(), pi.hProcess, GetCurrentProcess(), &limited, PROCESS_QUERY_LIMITED_INFORMATION, FALSE, 0);
    DuplicateHandle(GetCurrentProcess(), pi.hProcess, GetCurrentProcess(), &none, SYNCHRONIZE, FALSE, 0);
    ResumeThread(pi.hThread);
    times("running", pi.hProcess);
    printf("wait: %lu\n", WaitForSingleObject(pi.hProcess, 30000));
    DWORD code = 0;
    GetExitCodeProcess(pi.hProcess, &code);
    printf("exit code: %lu\n", code);
    times("ended", pi.hProcess);
    times("ended limited copy", limited);
    times("ended synchronize copy", none);
    CloseHandle(pi.hThread);
    times("ended thread closed", pi.hProcess);
    HANDLE again = NULL;
    DuplicateHandle(GetCurrentProcess(), pi.hProcess, GetCurrentProcess(), &again, 0, FALSE, DUPLICATE_SAME_ACCESS);
    CloseHandle(pi.hProcess);
    times("ended copy after original closed", again);
    CloseHandle(limited);
    times("closed handle", limited);
    times("null", NULL);
    times("self", GetCurrentProcess());
    CloseHandle(again);
    CloseHandle(none);
    return 0;
}
