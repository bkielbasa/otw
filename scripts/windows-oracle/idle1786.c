/* What WaitForInputIdle answers, and when (#1786). Firefox's launcher
 * process starts the browser process and waits with WaitForInputIdle
 * (10 s at most, again while it fails with ERROR_NOT_GUI_PROCESS) before
 * it exits; the browser looks for its parent at once to know it was
 * started by its launcher.
 *
 * The parent starts copies of itself (`idle1786.exe child MODE MS`) and
 * prints, for each case, WaitForInputIdle's result, the last error and
 * how long it took (in buckets, so the output does not depend on the
 * runner's speed), and whether the child was still running then:
 *
 * - child modes: `gui MS` sleeps MS, makes a window, then waits in
 *   GetMessage; `none MS` sleeps MS and never calls USER; `busy MS`
 *   makes a window at once, then spins MS without looking for messages,
 *   then waits in GetMessage; `peek MS` sleeps MS, then looks with
 *   PeekMessage (PM_REMOVE) every 10 ms without waiting; `msgwait MS`
 *   sleeps MS, then waits in MsgWaitForMultipleObjects; `exit` ends at
 *   once.
 * - the suspended child, before it is resumed; a child that has ended;
 *   the parent itself (no window, then with one); NULL, a bad handle, a
 *   thread handle; a second wait after the first one returned.
 *
 * The children are a GUI copy of the probe (idle1786g.exe, the same
 * source linked for the GUI subsystem): a console program's process is
 * no GUI process for WaitForInputIdle whatever it does (the first run:
 * ERROR_NOT_GUI_PROCESS at once for every console child). The `con-`
 * cases start the console copy itself.
 *
 * cl /nologo /W3 /MD idle1786.c user32.lib
 * cl /nologo /W3 /MD /Feidle1786g.exe idle1786.c user32.lib /link /SUBSYSTEM:WINDOWS /ENTRY:mainCRTStartup
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *bucket(DWORD ms) {
    if (ms < 300) return "<0.3s";
    if (ms < 1300) return "0.3-1.3s";
    if (ms < 2300) return "1.3-2.3s";
    if (ms < 3300) return "2.3-3.3s";
    return ">=3.3s";
}

static LRESULT CALLBACK proc(HWND w, UINT m, WPARAM wp, LPARAM lp) {
    return DefWindowProcA(w, m, wp, lp);
}

static HWND make_window(void) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "idle1786";
    RegisterClassA(&wc);
    return CreateWindowA("idle1786", "idle1786", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, NULL, NULL, wc.hInstance, NULL);
}

static int child(const char *mode, DWORD ms) {
    MSG msg;
    DWORD start;
    if (!strcmp(mode, "exit")) return 3;
    if (!strcmp(mode, "busy")) {
        make_window();
        start = GetTickCount();
        while (GetTickCount() - start < ms) {
        }
    } else {
        Sleep(ms);
    }
    if (!strcmp(mode, "none")) {
        Sleep(10000);
        return 0;
    }
    if (strcmp(mode, "busy")) make_window();
    start = GetTickCount();
    if (!strcmp(mode, "peek")) {
        while (GetTickCount() - start < 10000) {
            PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE);
            Sleep(10);
        }
        return 0;
    }
    if (!strcmp(mode, "msgwait")) {
        MsgWaitForMultipleObjects(0, NULL, FALSE, 10000, QS_ALLINPUT);
        return 0;
    }
    SetTimer(NULL, 0, 10000, NULL);
    GetMessageA(&msg, NULL, 0, 0);
    return 0;
}

static BOOL start(const char *self, const char *args, DWORD flags, PROCESS_INFORMATION *pi) {
    char line[MAX_PATH + 64];
    STARTUPINFOA si = {sizeof si};
    sprintf(line, "\"%s\" child %s", self, args);
    return CreateProcessA(self, line, NULL, NULL, FALSE, flags, NULL, NULL, &si, pi);
}

static void show(const char *tag, HANDLE h, DWORD timeout, HANDLE alive) {
    DWORD t0, r, err, code = 0;
    SetLastError(0xdead);
    t0 = GetTickCount();
    r = WaitForInputIdle(h, timeout);
    err = GetLastError();
    t0 = GetTickCount() - t0;
    if (alive) GetExitCodeProcess(alive, &code);
    printf("%s ret=%ld err=%lu took=%s child=%s\n", tag, (long)r, err == 0xdead ? 99999 : err, bucket(t0),
           alive ? (code == STILL_ACTIVE ? "running" : "ended") : "-");
}

static void case_of(const char *self, const char *tag, const char *args, DWORD timeout) {
    PROCESS_INFORMATION pi;
    if (!start(self, args, 0, &pi)) {
        printf("%s start-failed %lu\n", tag, GetLastError());
        return;
    }
    show(tag, pi.hProcess, timeout, pi.hProcess);
    if (!strcmp(tag, "gui1500-again")) show("gui1500-again2", pi.hProcess, 0, pi.hProcess);
    TerminateProcess(pi.hProcess, 0);
    WaitForSingleObject(pi.hProcess, INFINITE);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

int main(int argc, char **argv) {
    char self[MAX_PATH];
    PROCESS_INFORMATION pi;
    if (argc >= 3 && !strcmp(argv[1], "child")) return child(argv[2], argc > 3 ? atoi(argv[3]) : 0);
    GetModuleFileNameA(NULL, self, MAX_PATH);
    case_of(self, "con-gui1500-inf", "gui 1500", INFINITE);
    case_of(self, "con-exit-t1000", "exit", 1000);
    /* The GUI copy next to this one. */
    strcpy(strrchr(self, '.'), "g.exe");
    case_of(self, "gui1500-inf", "gui 1500", INFINITE);
    case_of(self, "gui1500-again", "gui 1500", INFINITE);
    case_of(self, "gui3000-t500", "gui 3000", 500);
    case_of(self, "gui0-t5000", "gui 0", 5000);
    case_of(self, "none1500-t1000", "none 1500", 1000);
    case_of(self, "none0-t2000", "none 0", 2000);
    case_of(self, "busy1500-inf", "busy 1500", INFINITE);
    case_of(self, "peek1500-t5000", "peek 1500", 5000);
    case_of(self, "msgwait1500-t5000", "msgwait 1500", 5000);
    case_of(self, "exit-inf", "exit", INFINITE);
    /* Suspended: no thread has run. */
    if (start(self, "gui 0", CREATE_SUSPENDED, &pi)) {
        show("suspended-t1000", pi.hProcess, 1000, pi.hProcess);
        ResumeThread(pi.hThread);
        show("resumed-t5000", pi.hProcess, 5000, pi.hProcess);
        TerminateProcess(pi.hProcess, 0);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    /* Ended before the wait. */
    if (start(self, "exit", 0, &pi)) {
        WaitForSingleObject(pi.hProcess, INFINITE);
        show("ended-t1000", pi.hProcess, 1000, pi.hProcess);
        show("thread-handle-t1000", pi.hThread, 1000, NULL);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    show("null-t0", NULL, 0, NULL);
    show("bad-t0", (HANDLE)(ULONG_PTR)0x1234, 0, NULL);
    show("self-nowindow-t0", GetCurrentProcess(), 0, NULL);
    make_window();
    show("self-window-t0", GetCurrentProcess(), 0, NULL);
    return 0;
}
