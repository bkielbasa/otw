/* What tasklist.exe and taskkill.exe print and do (#3053). The probe starts
   its own harmless processes, copies of itself named tkchild.exe (modes:
   win and ignore (a window), hang (a window that never pumps messages),
   console (no window), tree (a console child of its own)), and ends only
   those. Every command runs through cmd /c with its output in a file, which
   the probe reads back and prints, with the exit code. Lines run as
   "unelevated" use the linked token of an elevated admin, or else a
   restricted medium-integrity copy of the probe's token. Run on Server 2025
   and 2022 (proctools3053.yml). Build: cl proctools3053.c user32.lib
   advapi32.lib */

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <sddl.h>
#include <stdio.h>
#include <string.h>

static char g_dir[MAX_PATH];
static char g_child[MAX_PATH];
static HANDLE g_low = NULL;
static int g_ignore_close = 0;

/* ---- the child: one of the modes; it stops by itself after 90 s ---- */

static LRESULT CALLBACK wndproc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_CLOSE) {
        if (g_ignore_close)
            return 0;
        DestroyWindow(hwnd);
        return 0;
    }
    if (msg == WM_DESTROY || msg == WM_TIMER) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

/* Starts a copy of this image (`args` after "child") and returns its
   process handle; `pid` gets its id. `hidden`: no console window. */
static HANDLE spawn_image(const char *image, const char *args, int low, int hidden, DWORD *pid)
{
    char cmd[1024];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD flags = hidden ? CREATE_NO_WINDOW : 0;
    BOOL ok;

    snprintf(cmd, sizeof cmd, "\"%s\" child %s", image, args);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    memset(&pi, 0, sizeof pi);
    if (low && g_low)
        ok = CreateProcessAsUserA(g_low, image, cmd, NULL, NULL, FALSE, flags, NULL, NULL, &si, &pi);
    else
        ok = CreateProcessA(image, cmd, NULL, NULL, FALSE, flags, NULL, NULL, &si, &pi);
    if (!ok) {
        printf("SPAWN %s FAILED %lu\n", args, GetLastError());
        *pid = 0;
        return NULL;
    }
    CloseHandle(pi.hThread);
    *pid = pi.dwProcessId;
    printf("SPAWNED %s%s pid %lu\n", args, low ? " (unelevated)" : "", *pid);
    return pi.hProcess;
}

static int child_main(const char *mode, const char *title)
{
    DWORD end = GetTickCount() + 90000;

    if (!strcmp(mode, "win") || !strcmp(mode, "ignore") || !strcmp(mode, "hang")) {
        WNDCLASSA wc;
        HWND hwnd;
        MSG msg;

        memset(&wc, 0, sizeof wc);
        wc.lpfnWndProc = wndproc;
        wc.hInstance = GetModuleHandleA(NULL);
        wc.lpszClassName = "TkChildWindow";
        RegisterClassA(&wc);
        g_ignore_close = !strcmp(mode, "ignore");
        hwnd = CreateWindowExA(0, "TkChildWindow", title, WS_OVERLAPPEDWINDOW, 100, 100, 200, 100, NULL, NULL, wc.hInstance, NULL);
        if (!hwnd)
            return 3;
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if (!strcmp(mode, "hang")) {
            Sleep(90000);
            return 0;
        }
        SetTimer(hwnd, 1, 90000, NULL);
        while (GetMessageA(&msg, NULL, 0, 0) > 0)
            DispatchMessageA(&msg);
        return 0;
    }
    if (!strcmp(mode, "tree")) {
        char self[MAX_PATH], file[MAX_PATH + 64], dir[MAX_PATH], *slash;
        DWORD child = 0;
        FILE *f;
        HANDLE h;

        GetModuleFileNameA(NULL, self, sizeof self);
        strncpy(dir, self, sizeof dir - 1);
        dir[sizeof dir - 1] = 0;
        slash = strrchr(dir, '\\');
        if (slash)
            *slash = 0;
        h = spawn_image(self, "console", 0, 1, &child);
        if (h)
            CloseHandle(h);
        snprintf(file, sizeof file, "%s\\tree-%lu.txt", dir, GetCurrentProcessId());
        f = fopen(file, "w");
        if (f) {
            fprintf(f, "%lu\n", child);
            fclose(f);
        }
        Sleep(90000);
        return 0;
    }
    /* console */
    while (GetTickCount() < end)
        Sleep(200);
    return 0;
}

/* ---- the probe ---- */

static void state(const char *label, DWORD pid)
{
    int i;
    const char *text = "gone";

    /* Up to 3 s for an ending process to be gone. */
    for (i = 0; i < 30; i++) {
        HANDLE h = OpenProcess(SYNCHRONIZE, FALSE, pid);
        if (!h) {
            text = "gone";
            break;
        }
        if (WaitForSingleObject(h, 0) == WAIT_TIMEOUT)
            text = "alive";
        else
            text = "gone";
        CloseHandle(h);
        if (!strcmp(text, "gone"))
            break;
        Sleep(100);
    }
    printf("STATE %s %lu %s\n", label, pid, text);
}

/* Runs a command line through cmd /c with its output into a file, then
   prints the file and the exit code. */
static void run(const char *cmd, int low)
{
    char line[1600], out[MAX_PATH + 16];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD code = 999;
    BOOL ok;
    FILE *f;
    char buf[4096];
    size_t n;

    snprintf(out, sizeof out, "%s\\out.txt", g_dir);
    DeleteFileA(out);
    snprintf(line, sizeof line, "cmd /c \"%s > \"%s\" 2>&1\"", cmd, out);
    printf("\n$ %s%s\n", cmd, low ? "   (unelevated)" : "");
    fflush(stdout);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    memset(&pi, 0, sizeof pi);
    if (low) {
        if (!g_low) {
            printf("NO LOW TOKEN\n");
            return;
        }
        ok = CreateProcessAsUserA(g_low, NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi);
    } else {
        ok = CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi);
    }
    if (!ok) {
        printf("RUN FAILED %lu\n", GetLastError());
        return;
    }
    CloseHandle(pi.hThread);
    if (WaitForSingleObject(pi.hProcess, 30000) == WAIT_TIMEOUT) {
        TerminateProcess(pi.hProcess, 1);
        printf("TIMEOUT (30 s)\n");
    }
    GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(pi.hProcess);
    f = fopen(out, "rb");
    if (f) {
        while ((n = fread(buf, 1, sizeof buf, f)) > 0)
            fwrite(buf, 1, n, stdout);
        fclose(f);
        DeleteFileA(out);
    } else {
        printf("(no output file)\n");
    }
    printf("EXIT %lu\n", code);
    fflush(stdout);
}

/* The token for the unelevated lines. */
static void setup_low_token(void)
{
    HANDLE tok = NULL;
    TOKEN_ELEVATION_TYPE et = 0;
    TOKEN_ELEVATION te;
    DWORD n = 0;

    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &tok)) {
        printf("OpenProcessToken FAILED %lu\n", GetLastError());
        return;
    }
    GetTokenInformation(tok, TokenElevationType, &et, sizeof et, &n);
    GetTokenInformation(tok, TokenElevation, &te, sizeof te, &n);
    printf("ELEVATION_TYPE %d ELEVATED %lu\n", (int)et, (unsigned long)te.TokenIsElevated);
    if (et == TokenElevationTypeFull) {
        TOKEN_LINKED_TOKEN linked;
        if (GetTokenInformation(tok, TokenLinkedToken, &linked, sizeof linked, &n)) {
            if (DuplicateTokenEx(linked.LinkedToken, TOKEN_ALL_ACCESS, NULL, SecurityImpersonation, TokenPrimary, &g_low))
                printf("LOW TOKEN linked (filtered admin token)\n");
            else
                printf("DuplicateTokenEx FAILED %lu\n", GetLastError());
        }
    }
    if (!g_low) {
        HANDLE r = NULL;
        PSID sid = NULL;
        TOKEN_MANDATORY_LABEL label;

        if (CreateRestrictedToken(tok, DISABLE_MAX_PRIVILEGE, 0, NULL, 0, NULL, 0, NULL, &r)) {
            if (ConvertStringSidToSidA("S-1-16-8192", &sid)) {
                label.Label.Sid = sid;
                label.Label.Attributes = SE_GROUP_INTEGRITY;
                if (SetTokenInformation(r, TokenIntegrityLevel, &label, sizeof label)) {
                    g_low = r;
                    printf("LOW TOKEN restricted, medium integrity\n");
                } else {
                    printf("SetTokenInformation FAILED %lu\n", GetLastError());
                }
            }
        } else {
            printf("CreateRestrictedToken FAILED %lu\n", GetLastError());
        }
    }
    CloseHandle(tok);
}

static DWORD tree_child_pid(const char *dir, DWORD tree)
{
    char file[MAX_PATH + 64];
    int i;

    snprintf(file, sizeof file, "%s\\tree-%lu.txt", dir, tree);
    for (i = 0; i < 40; i++) {
        FILE *f = fopen(file, "r");
        if (f) {
            DWORD pid = 0;
            if (fscanf(f, "%lu", &pid) != 1)
                pid = 0;
            fclose(f);
            if (pid)
                return pid;
        }
        Sleep(100);
    }
    return 0;
}

static void tasklist_lines(void)
{
    static const char IM[] = "tasklist /fi \"IMAGENAME eq tkchild.exe\"";
    char c[512];

    run(IM, 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /nh", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fo table", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fo list", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fo csv", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fo csv /nh", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fo list /v", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /v", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fo csv /v", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /svc", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fo csv /svc", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /m", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /m kernel32.dll", 0);
    run("tasklist /fi \"IMAGENAME eq tkc*\"", 0);
    run("tasklist /fi \"IMAGENAME eq TKCHILD.EXE\"", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild\"", 0);
    run("tasklist /fi \"IMAGENAME eq tkchi*.exe\" /nh", 0);
    run("tasklist /fi \"IMAGENAME ne tkchild.exe\" /fi \"IMAGENAME eq tkchild.exe\"", 0);
    run("tasklist /fi \"IMAGENAME eq nosuch.exe\"", 0);
    run("tasklist /fi \"IMAGENAME eq nosuch.exe\" /fo csv", 0);
    run("tasklist /fi \"IMAGENAME eq nosuch.exe\" /fo list", 0);
    run("tasklist /fi \"IMAGENAME eq nosuch.exe\" /nh", 0);
    run("tasklist /fi \"IMAGENAME eq nosuch.exe\" /v", 0);
    run("tasklist /fi \"PID eq 999999\"", 0);
    run("tasklist /fi \"PID eq abc\"", 0);
    run("tasklist /fi \"BOGUS eq x\"", 0);
    run("tasklist /fi \"IMAGENAME\"", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fi \"WINDOWTITLE eq TKPROBE-WIN-A\"", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fi \"IMAGENAME eq nosuch.exe\"", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fi \"STATUS eq running\"", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fi \"STATUS eq not responding\"", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fi \"STATUS ne running\" /v", 0);
    run("tasklist /fi \"STATUS eq bogus\"", 0);
    run("tasklist /fi \"WINDOWTITLE eq TKPROBE-WIN-A\"", 0);
    run("tasklist /fi \"WINDOWTITLE eq TKPROBE-*\"", 0);
    run("tasklist /fi \"WINDOWTITLE eq TKPROBE-*\" /v", 0);
    run("tasklist /fi \"WINDOWTITLE eq tkprobe-win-a\"", 0);
    run("tasklist /fi \"WINDOWTITLE ne TKPROBE-WIN-A\" /fi \"IMAGENAME eq tkchild.exe\"", 0);
    run("tasklist /fi \"MEMUSAGE gt 1\" /fi \"IMAGENAME eq tkchild.exe\"", 0);
    run("tasklist /fi \"MEMUSAGE gt 100000000\" /fi \"IMAGENAME eq tkchild.exe\"", 0);
    run("tasklist /fi \"SESSION eq 0\" /fi \"IMAGENAME eq tkchild.exe\"", 0);
    run("tasklist /fi \"SESSION eq 1\" /fi \"IMAGENAME eq tkchild.exe\"", 0);
    run("tasklist /fi \"USERNAME ne nobody\" /fi \"IMAGENAME eq tkchild.exe\" /v", 0);
    run("tasklist /fi \"CPUTIME gt 00:00:00\" /fi \"IMAGENAME eq tkchild.exe\"", 0);
    run("tasklist /fi \"MODULES eq kernel32.dll\" /fi \"IMAGENAME eq tkchild.exe\"", 0);
    run("tasklist /fi \"SERVICES eq N/A\" /fi \"IMAGENAME eq tkchild.exe\"", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /fo bogus", 0);
    run("tasklist /fo xml /fi \"IMAGENAME eq tkchild.exe\"", 0);
    run("tasklist /bogus", 0);
    run("tasklist /fi", 0);
    run("tasklist /?", 0);
    run("tasklist /fi \"IMAGENAME eq tkchild.exe\" /nh /fo table /v", 0);
    run("tasklist /m /fi \"IMAGENAME eq nosuch.exe\"", 0);
    run("tasklist", 0);
    (void)c;
    (void)IM;
}

int main(int argc, char **argv)
{
    char self[MAX_PATH], tmp[MAX_PATH], c[512];
    DWORD a = 0, b = 0, cc = 0, d = 0, e = 0, f = 0, g = 0, h = 0, w = 0, l = 0, a2 = 0, e2 = 0, f2 = 0, x = 0, y = 0;
    HANDLE hA, hB, hC, hD, hE, hG, hH, hW, hL, hA2, hE2, hX, hY;

    if (argc >= 3 && !strcmp(argv[1], "child"))
        return child_main(argv[2], argc > 3 ? argv[3] : "");

    GetModuleFileNameA(NULL, self, sizeof self);
    GetTempPathA(sizeof tmp, tmp);
    snprintf(g_dir, sizeof g_dir, "%stkprobe3053-%lu", tmp, GetTickCount());
    CreateDirectoryA(g_dir, NULL);
    snprintf(g_child, sizeof g_child, "%s\\tkchild.exe", g_dir);
    CopyFileA(self, g_child, FALSE);
    setup_low_token();

    /* The processes the tests end: windows, a window that ignores close, a
       hung window, console ones and a tree. */
    hA = spawn_image(g_child, "win TKPROBE-WIN-A", 0, 0, &a);
    hB = spawn_image(g_child, "ignore TKPROBE-IGN-B", 0, 0, &b);
    hC = spawn_image(g_child, "hang TKPROBE-HANG-C", 0, 0, &cc);
    hD = spawn_image(g_child, "console", 0, 1, &d);
    hE = spawn_image(g_child, "tree", 0, 1, &e);
    f = tree_child_pid(g_dir, e);
    printf("TREE child pid %lu\n", f);
    hG = spawn_image(g_child, "console", 0, 1, &g);
    hH = spawn_image(g_child, "console", 0, 1, &h);
    hW = spawn_image(g_child, "win TKPROBE-FI-W", 0, 0, &w);
    hL = spawn_image(g_child, "console", 1, 1, &l);
    hX = NULL;
    hY = NULL;
    hA2 = NULL;

    /* Let the hung window stop answering (about 5 s). */
    Sleep(6000);

    /* Round 2: do the STATUS and WINDOWTITLE filters match live windows?
       Against Notepad, a control the probe started itself and ends by PID. */
    printf("\n== FILTER CONTROLS ==\n");
    {
        STARTUPINFOA ns;
        PROCESS_INFORMATION np;
        memset(&ns, 0, sizeof ns);
        ns.cb = sizeof ns;
        memset(&np, 0, sizeof np);
        if (CreateProcessA(NULL, "notepad.exe", NULL, NULL, FALSE, 0, NULL, NULL, &ns, &np)) {
            CloseHandle(np.hThread);
            printf("SPAWNED notepad.exe pid %lu\n", np.dwProcessId);
            Sleep(3000);
            snprintf(c, sizeof c, "tasklist /fi \"PID eq %lu\" /v", np.dwProcessId);
            run(c, 0);
            run("tasklist /fi \"WINDOWTITLE eq Untitled - Notepad\"", 0);
            run("tasklist /fi \"WINDOWTITLE eq *Notepad\"", 0);
            run("tasklist /fi \"WINDOWTITLE eq *Notepad*\"", 0);
            run("tasklist /fi \"STATUS eq running\" /fi \"IMAGENAME eq notepad.exe\"", 0);
            run("tasklist /fi \"STATUS eq running\" /fi \"IMAGENAME eq tkchild.exe\"", 0);
            run("tasklist /fi \"STATUS eq not responding\"", 0);
            run("tasklist /fi \"WINDOWTITLE eq TKPROBE-HANG-C\"", 0);
            run("tasklist /fi \"WINDOWTITLE eq *\" /fi \"IMAGENAME eq dwm.exe\"", 0);
            snprintf(c, sizeof c, "taskkill /pid %lu /f", np.dwProcessId);
            run(c, 0);
            CloseHandle(np.hProcess);
        } else {
            printf("SPAWN notepad.exe FAILED %lu\n", GetLastError());
        }
    }

    printf("\n== TASKLIST ==\n");
    tasklist_lines();
    snprintf(c, sizeof c, "tasklist /fi \"PID eq %lu\"", a);
    run(c, 0);
    snprintf(c, sizeof c, "tasklist /fi \"PID eq %lu\" /fo list /v", a);
    run(c, 0);
    snprintf(c, sizeof c, "tasklist /fi \"PID eq %lu\" /fi \"PID eq %lu\" /nh", a, b);
    run(c, 0);
    snprintf(c, sizeof c, "tasklist /fi \"PID ge %lu\" /fi \"PID le %lu\" /fi \"IMAGENAME eq tkchild.exe\"", a, a);
    run(c, 0);

    printf("\n== TASKKILL ==\n");
    run("taskkill", 0);
    run("taskkill /?", 0);
    run("taskkill /pid abc", 0);
    run("taskkill /bogus", 0);
    run("taskkill /pid 999999 /f", 0);
    run("taskkill /im nosuch.exe /f", 0);
    run("taskkill /im nosuch.exe", 0);
    /* No /f: a system process has no window to be asked (never forced). */
    run("taskkill /pid 4", 0);
    /* Without /f a process with no window cannot be asked to close. */
    snprintf(c, sizeof c, "taskkill /pid %lu", d);
    run(c, 0);
    state("D-after-no-f", d);
    /* Window closes; the ignoring one stays. */
    snprintf(c, sizeof c, "taskkill /pid %lu", b);
    run(c, 0);
    state("B-ignores-close", b);
    snprintf(c, sizeof c, "taskkill /pid %lu", a);
    run(c, 0);
    state("A-closed", a);
    snprintf(c, sizeof c, "taskkill /pid %lu", cc);
    run(c, 0);
    state("C-hung-no-f", cc);
    snprintf(c, sizeof c, "taskkill /pid %lu /f", cc);
    run(c, 0);
    state("C-hung-f", cc);
    snprintf(c, sizeof c, "taskkill /pid %lu /f", b);
    run(c, 0);
    state("B-f", b);
    snprintf(c, sizeof c, "taskkill /pid %lu /f", d);
    run(c, 0);
    state("D-f", d);
    snprintf(c, sizeof c, "taskkill /pid %lu /f", a);
    run(c, 0);
    state("A-f-already", a);
    /* Several PIDs on one line; then a tree without /t, and with /t. */
    snprintf(c, sizeof c, "taskkill /pid %lu /pid %lu /f", g, h);
    run(c, 0);
    state("G-multi", g);
    state("H-multi", h);
    snprintf(c, sizeof c, "taskkill /pid %lu /f", e);
    run(c, 0);
    state("E-tree-no-t", e);
    state("F-tree-child-after-no-t", f);
    /* /t takes the children: a second tree. */
    spawn_image(g_child, "tree", 0, 1, &e2);
    f2 = tree_child_pid(g_dir, e2);
    printf("TREE2 child pid %lu\n", f2);
    snprintf(c, sizeof c, "taskkill /pid %lu /f /t", e2);
    run(c, 0);
    state("E2-tree-t", e2);
    state("F2-tree-child-t", f2);
    /* Several /im, with a wildcard and a missing name on one line. */
    hX = spawn_image(g_child, "console", 0, 1, &x);
    hY = spawn_image(g_child, "console", 0, 1, &y);
    run("taskkill /im tkchild.exe /im nosuch.exe /f", 0);
    state("X-multi-im", x);
    state("Y-multi-im", y);
    /* The /fi filter, the window title and a wildcard. */
    run("taskkill /fi \"WINDOWTITLE eq TKPROBE-FI-W\"", 0);
    state("W-fi-title-no-f", w);
    run("taskkill /fi \"IMAGENAME eq nosuch.exe\" /f", 0);
    run("taskkill /fi \"PID eq abc\" /f", 0);
    run("taskkill /fi \"BOGUS eq x\" /f", 0);
    run("taskkill /im \"tkc*\" /f", 0);
    run("taskkill /im \"tkchild.exe\" /f", 0);
    run("taskkill /im tkchild.exe /f", 0);
    if (hX)
        state("X-after-wildcard", x);
    if (hY)
        state("Y-after-wildcard", y);

    /* Round 3: taskkill with /fi (a window title, a wildcard name, with /f
       and without), the exit code of a mix of outcomes, SESSION. */
    printf("\n== TASKKILL FILTERS ==\n");
    {
        DWORD w3 = 0, x3 = 0, y3 = 0, x4 = 0, y4 = 0, lw = 0, lc = 0, a4 = 0;
        HANDLE h1, h2, h3, h4, h5, h6, h7, h8;
        h1 = spawn_image(g_child, "win TKPROBE-FI-W3", 0, 0, &w3);
        h2 = spawn_image(g_child, "console", 0, 1, &x3);
        h3 = spawn_image(g_child, "console", 0, 1, &y3);
        Sleep(1500);
        run("taskkill /fi \"WINDOWTITLE eq TKPROBE-FI-W3\"", 0);
        state("W3-fi-title-no-f", w3);
        run("taskkill /fi \"IMAGENAME eq tkc*\" /f", 0);
        state("X3-fi-wildcard-f", x3);
        state("Y3-fi-wildcard-f", y3);
        h4 = spawn_image(g_child, "console", 0, 1, &x4);
        h5 = spawn_image(g_child, "console", 0, 1, &y4);
        run("taskkill /im \"tkc*\" /fi \"IMAGENAME eq tkchild.exe\" /f", 0);
        state("X4-im-wildcard-with-fi", x4);
        state("Y4-im-wildcard-with-fi", y4);
        run("tasklist /fi \"SESSION eq 2\" /fi \"IMAGENAME eq notepad.exe\"", 0);
        run("tasklist /fi \"SESSION eq 0\" /fi \"PID eq 4\"", 0);
        run("tasklist /fi \"PID gt 4\" /fi \"PID lt 0\"", 0);
        if (g_low) {
            /* A window and a console the unelevated token started, and an
               elevated window: the outcomes of one command differ. */
            h6 = spawn_image(g_child, "win TKPROBE-LOW-W", 1, 0, &lw);
            h7 = spawn_image(g_child, "console", 1, 1, &lc);
            h8 = spawn_image(g_child, "win TKPROBE-ELEV-A4", 0, 0, &a4);
            Sleep(1500);
            run("taskkill /fi \"IMAGENAME eq tkchild.exe\"", 1);
            state("LOW-W-after-mixed", lw);
            state("LC-after-mixed", lc);
            state("A4-elevated-after-mixed", a4);
            run("taskkill /pid 999999 /pid 4", 1);
            if (h6) CloseHandle(h6);
            if (h7) CloseHandle(h7);
            if (h8) CloseHandle(h8);
        }
        run("taskkill /pid 999999 /pid 4", 0);
        if (h1) CloseHandle(h1);
        if (h2) CloseHandle(h2);
        if (h3) CloseHandle(h3);
        if (h4) CloseHandle(h4);
        if (h5) CloseHandle(h5);
        if (a4) {
            snprintf(c, sizeof c, "taskkill /pid %lu /f", a4);
            run(c, 0);
        }
    }

    /* Unelevated lines: the window that an elevated probe started is refused
       by a program without elevation (Task Manager's rule); a process the same
       token started is ended. */
    printf("\n== UNELEVATED ==\n");
    hA2 = spawn_image(g_child, "win TKPROBE-WIN-A2", 0, 0, &a2);
    if (g_low && a2) {
        HANDLE hLow;
        DWORD lp = 0;
        hLow = spawn_image(g_child, "console", 1, 1, &lp);
        snprintf(c, sizeof c, "taskkill /pid %lu /f", a2);
        run(c, 1);
        state("A2-elevated-kept-from-unelevated", a2);
        snprintf(c, sizeof c, "tasklist /fi \"PID eq %lu\"", a2);
        run(c, 1);
        snprintf(c, sizeof c, "taskkill /pid %lu", a2);
        run(c, 1);
        state("A2-unelevated-no-f", a2);
        if (lp) {
            snprintf(c, sizeof c, "taskkill /pid %lu /f", lp);
            run(c, 1);
            state("L-own-token-f", lp);
        }
        if (hLow)
            CloseHandle(hLow);
        run("tasklist /fi \"IMAGENAME eq tkchild.exe\"", 1);
        /* The elevated probe ends the unelevated process. */
        {
            DWORD lp2 = 0;
            HANDLE h2 = spawn_image(g_child, "console", 1, 1, &lp2);
            if (lp2) {
                snprintf(c, sizeof c, "taskkill /pid %lu /f", lp2);
                run(c, 0);
                state("L2-elevated-ends-unelevated", lp2);
            }
            if (h2)
                CloseHandle(h2);
        }
        snprintf(c, sizeof c, "taskkill /pid %lu /f", a2);
        run(c, 0);
        state("A2-elevated-f", a2);
    } else {
        printf("NOT MEASURED: no low token\n");
    }

    /* Clean up what this probe started: nothing else is touched. */
    printf("\n== CLEANUP ==\n");
    {
        HANDLE hs[] = { hA, hB, hC, hD, hE, hG, hH, hW, hA2, hE2, hX, hY };
        size_t i;
        for (i = 0; i < sizeof hs / sizeof hs[0]; i++)
            if (hs[i]) {
                TerminateProcess(hs[i], 1);
                CloseHandle(hs[i]);
            }
    }
    printf("DONE\n");
    fflush(stdout);
    return 0;
}
