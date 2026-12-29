/* rm1866.c: the Restart Manager (rstrtmgr.dll) as installers and calibre
 * use it (#1866), and NETAPI32's lists of shares, users and groups on a
 * machine in no domain (#2646).
 *
 * rm1866.exe rm      sessions, resources, RmGetList for each way a child
 *                    process holds a file, RmShutdown of each kind of child
 * rm1866.exe more    windowed programs, when the list is made, shutdowns
 *                    tried again
 * rm1866.exe self    RmShutdown of a file this process itself holds
 * rm1866.exe net     NetShareEnum, NetUserEnum, NetGroupEnum,
 *                    NetGroupGetInfo
 * rm1866.exe noshares  every share but IPC$ removed, then the list again
 *                    (the runner is thrown away after)
 * rm1866.exe stopped the list of shares with the Server service stopped
 *
 * Only children of the probe are ever shut down. The user's, computer's
 * and other processes' names are not printed, comments only by length.
 *
 * rc rm1866.rc
 * cl /nologo /W3 /MT rm1866.c rstrtmgr.lib netapi32.lib user32.lib advapi32.lib
 * cl /nologo /W3 /MT /Ferm1866d.exe rm1866.c rm1866.res rstrtmgr.lib ...
 * cl /nologo /W3 /MT /Ferm1866w.exe rm1866.c rstrtmgr.lib ... /link
 *    /SUBSYSTEM:WINDOWS /ENTRY:wmainCRTStartup
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <restartmanager.h>
#include <lm.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

static WCHAR dir[MAX_PATH], self[MAX_PATH], described[MAX_PATH];

static DWORD WINAPI watchdog(void *ms)
{
    Sleep((DWORD)(ULONG_PTR)ms);
    printf("WATCHDOG\n");
    fflush(stdout);
    ExitProcess(99);
}

/* ---- the child --------------------------------------------------------- */

static WCHAR log_path[MAX_PATH];
static const WCHAR *mode;
static HANDLE stop;

static void note(const char *format, ...)
{
    char text[256];
    DWORD wrote;
    HANDLE f;
    va_list args;
    va_start(args, format);
    _vsnprintf(text, sizeof text, format, args);
    va_end(args);
    f = CreateFileW(log_path, FILE_APPEND_DATA, 7, NULL, OPEN_ALWAYS, 0, NULL);
    WriteFile(f, text, (DWORD)strlen(text), &wrote, NULL);
    CloseHandle(f);
}

static BOOL has(WCHAR c) { return wcschr(mode, c) != NULL; }

static LRESULT CALLBACK proc(HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    const char *name = GetPropW(w, L"second") ? "second" : "main";
    switch (m) {
    case WM_QUERYENDSESSION:
        note("  %s WM_QUERYENDSESSION wp=%u lp=0x%lx sent=0x%lx\n", name, (unsigned)wp, (unsigned long)lp, InSendMessageEx(NULL));
        if (has(L'h')) WaitForSingleObject(stop, 90000);
        return has(L'q') ? FALSE : TRUE;
    case WM_ENDSESSION:
        note("  %s WM_ENDSESSION wp=%u lp=0x%lx sent=0x%lx\n", name, (unsigned)wp, (unsigned long)lp, InSendMessageEx(NULL));
        if (has(L'x') && wp) DestroyWindow(w);
        return 0;
    case WM_CLOSE:
        note("  %s WM_CLOSE wp=%u lp=0x%lx sent=0x%lx\n", name, (unsigned)wp, (unsigned long)lp, InSendMessageEx(NULL));
        if (has(L'c')) return 0;
        DestroyWindow(w);
        return 0;
    case WM_DESTROY:
        note("  %s WM_DESTROY\n", name);
        if (strcmp(name, "main") == 0) PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(w, m, wp, lp);
}

static BOOL WINAPI ctrl(DWORD event)
{
    note("  ctrl event %lu\n", event);
    if (has(L'C')) return TRUE;
    return FALSE;
}

/* child MODE FILE READY STOP LOG */
static int child(WCHAR **a)
{
    HANDLE h = INVALID_HANDLE_VALUE, m = NULL;
    void *view = NULL;
    HWND w = NULL;
    MSG msg;
    mode = a[0];
    wcscpy(log_path, a[4]);
    stop = OpenEventW(SYNCHRONIZE, FALSE, a[3]);
    CreateThread(NULL, 0, watchdog, (void *)(ULONG_PTR)180000, 0, NULL);
    if (has(L'o')) h = CreateFileW(a[1], GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    if (has(L'w')) h = CreateFileW(a[1], GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    if (has(L'a')) h = CreateFileW(a[1], FILE_READ_ATTRIBUTES, 7, NULL, OPEN_EXISTING, 0, NULL);
    if (has(L'f')) h = CreateFileW(a[1], GENERIC_READ, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (has(L'm')) {
        h = CreateFileW(a[1], GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
        m = CreateFileMappingW(h, NULL, PAGE_READONLY, 0, 0, NULL);
        view = MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0);
        CloseHandle(m);
        CloseHandle(h);
        if (!view) note("  no view\n");
        h = NULL;
    }
    if (has(L'l') && !LoadLibraryW(a[1])) note("  LoadLibrary failed %lu\n", GetLastError());
    if (has(L'd') && !LoadLibraryExW(a[1], NULL, LOAD_LIBRARY_AS_DATAFILE)) note("  datafile failed %lu\n", GetLastError());
    if (h == INVALID_HANDLE_VALUE && (has(L'o') || has(L'w') || has(L'a') || has(L'f'))) note("  open failed %lu\n", GetLastError());
    if (has(L'r')) {
        WCHAR line[1200];
        swprintf(line, 1200, L"restarted \"%ls\"", log_path);
        note("  RegisterApplicationRestart 0x%lx\n", RegisterApplicationRestart(line, 0));
    }
    if (has(L'k')) SetConsoleCtrlHandler(ctrl, TRUE);
    if (has(L'g') || has(L'G')) {
        WNDCLASSW c = { 0 };
        c.lpfnWndProc = proc;
        c.hInstance = GetModuleHandleW(NULL);
        c.lpszClassName = L"Otw1866";
        RegisterClassW(&c);
        w = CreateWindowW(c.lpszClassName, L"The probe's window", WS_OVERLAPPEDWINDOW, 50, 50, 300, 200, NULL, NULL, c.hInstance, NULL);
        if (has(L'g')) ShowWindow(w, SW_SHOWNOACTIVATE);
        if (has(L'2')) {
            HWND s = CreateWindowW(c.lpszClassName, L"The second window", WS_OVERLAPPEDWINDOW, 90, 90, 300, 200, NULL, NULL, c.hInstance, NULL);
            SetPropW(s, L"second", (HANDLE)1);
            ShowWindow(s, SW_SHOWNOACTIVATE);
        }
    }
    {
        HANDLE ready = OpenEventW(EVENT_MODIFY_STATE, FALSE, a[2]);
        SetEvent(ready);
        CloseHandle(ready);
    }
    if (!w) {
        WaitForSingleObject(stop, 120000);
        return 7;
    }
    for (;;) {
        DWORD r = MsgWaitForMultipleObjects(1, &stop, FALSE, 120000, QS_ALLINPUT);
        if (r != WAIT_OBJECT_0 + 1) return 7;
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
            if (msg.message == WM_QUIT) {
                note("  leaves its loop\n");
                return 3;
            }
            DispatchMessageW(&msg);
        }
    }
}

/* ---- a child as the parent sees it ------------------------------------- */

struct held {
    PROCESS_INFORMATION p;
    HANDLE ready, stop;
    WCHAR log[MAX_PATH];
    const char *name;
};
static int made;

static BOOL start(struct held *k, const char *name, const WCHAR *exe, const WCHAR *modes, const WCHAR *file, DWORD flags)
{
    WCHAR line[2048], ready[64], stopping[64];
    STARTUPINFOW si = { sizeof si };
    memset(k, 0, sizeof *k);
    made++;
    k->name = name;
    swprintf(ready, 64, L"otw1866-ready-%lu-%d", GetCurrentProcessId(), made);
    swprintf(stopping, 64, L"otw1866-stop-%lu-%d", GetCurrentProcessId(), made);
    swprintf(k->log, MAX_PATH, L"%ls\\log-%lu-%d.txt", dir, GetCurrentProcessId(), made);
    k->ready = CreateEventW(NULL, TRUE, FALSE, ready);
    k->stop = CreateEventW(NULL, TRUE, FALSE, stopping);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    swprintf(line, 2048, L"\"%ls\" child %ls \"%ls\" %ls %ls \"%ls\"", exe, modes, file, ready, stopping, k->log);
    if (!CreateProcessW(exe, line, NULL, NULL, FALSE, flags, NULL, NULL, &si, &k->p)) {
        printf("CreateProcess failed %lu\n", GetLastError());
        return FALSE;
    }
    if (WaitForSingleObject(k->ready, 20000)) printf("child %s not ready\n", name);
    return TRUE;
}

static void show_log(struct held *k)
{
    char text[8192];
    DWORD got = 0;
    HANDLE f = CreateFileW(k->log, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    if (f == INVALID_HANDLE_VALUE) {
        printf("  (no log)\n");
        return;
    }
    ReadFile(f, text, sizeof text - 1, &got, NULL);
    text[got] = 0;
    CloseHandle(f);
    printf("%s", text);
}

/* Whether it ran still, its exit code; then it is let go. */
static void finish(struct held *k)
{
    DWORD code = 0, r = WaitForSingleObject(k->p.hProcess, 3000);
    GetExitCodeProcess(k->p.hProcess, &code);
    if (r) printf("  still runs\n");
    else printf("  ended with 0x%lx\n", code);
    SetEvent(k->stop);
    if (WaitForSingleObject(k->p.hProcess, 5000)) TerminateProcess(k->p.hProcess, 8);
    CloseHandle(k->p.hProcess);
    CloseHandle(k->p.hThread);
    CloseHandle(k->ready);
    CloseHandle(k->stop);
    DeleteFileW(k->log);
}

/* ---- the Restart Manager ----------------------------------------------- */

static DWORD own_session(void)
{
    DWORD s = 0xDEAD;
    ProcessIdToSessionId(GetCurrentProcessId(), &s);
    return s;
}

static void unique(HANDLE p, DWORD pid, RM_UNIQUE_PROCESS *u)
{
    FILETIME a, b, c;
    u->dwProcessId = pid;
    GetProcessTimes(p, &u->ProcessStartTime, &a, &b, &c);
}

static void list(const char *label, DWORD session, struct held *k, int count)
{
    static RM_PROCESS_INFO info[64];
    UINT needed = 0xDEAD, n = 64, i;
    DWORD why = 0xDEAD, st;
    int j;
    memset(info, 0xCC, sizeof info);
    st = RmGetList(session, &needed, &n, info, &why);
    printf("RmGetList %s: %lu needed=%u n=%u why=0x%lx\n", label, st, needed, n, why);
    if (st) return;
    for (i = 0; i < n; i++) {
        const char *who = "another";
        BOOL time_ok = FALSE;
        for (j = 0; j < count; j++) {
            if (k[j].p.dwProcessId == info[i].Process.dwProcessId) {
                RM_UNIQUE_PROCESS u;
                unique(k[j].p.hProcess, 0, &u);
                who = k[j].name;
                time_ok = CompareFileTime(&u.ProcessStartTime, &info[i].Process.ProcessStartTime) == 0;
            }
        }
        if (info[i].Process.dwProcessId == GetCurrentProcessId()) {
            RM_UNIQUE_PROCESS u;
            unique(GetCurrentProcess(), 0, &u);
            who = "itself";
            time_ok = CompareFileTime(&u.ProcessStartTime, &info[i].Process.ProcessStartTime) == 0;
        }
        printf("  %s time=%d", who, time_ok);
        if (strcmp(who, "another")) printf(" app=\"%ls\"", info[i].strAppName);
        printf(" service=\"%ls\" type=%d status=0x%lx session=%s restartable=%d\n", strcmp(who, "another") ? info[i].strServiceShortName : L"",
               info[i].ApplicationType, info[i].AppStatus,
               info[i].TSSessionId == own_session() ? "own" : info[i].TSSessionId == (DWORD)-1 ? "-1" : "other", info[i].bRestartable);
    }
}

static DWORD begin(void)
{
    WCHAR key[CCH_RM_SESSION_KEY + 1];
    DWORD s = 0xDEAD, st = RmStartSession(&s, 0, key);
    if (st) printf("RmStartSession failed %lu\n", st);
    return s;
}

static DWORD reg(DWORD s, const WCHAR *file)
{
    DWORD st = RmRegisterResources(s, 1, &file, 0, NULL, 0, NULL);
    if (st) printf("RmRegisterResources: %lu\n", st);
    return st;
}

static UINT told[256];
static int tolds;
static void __cdecl status(UINT percent)
{
    if (tolds < 256) told[tolds++] = percent;
}

static void show_told(void)
{
    int i;
    printf("  told:");
    for (i = 0; i < tolds; i++) printf(" %u", told[i]);
    printf("\n");
    tolds = 0;
}

static void holder(const char *name, const WCHAR *exe, const WCHAR *modes, const WCHAR *held_as, const WCHAR *registered, DWORD flags)
{
    struct held k;
    DWORD s;
    if (!start(&k, name, exe, modes, held_as, flags)) return;
    show_log(&k);
    s = begin();
    reg(s, registered);
    list(name, s, &k, 1);
    printf("RmEndSession %lu\n", RmEndSession(s));
    finish(&k);
}

static void shut(const char *name, const WCHAR *exe, const WCHAR *modes, const WCHAR *file, DWORD creation, ULONG how, BOOL restart)
{
    struct held k;
    DWORD s, st;
    ULONGLONG t;
    printf("-- shutdown %s flags=0x%lx\n", name, how);
    if (!start(&k, name, exe, modes, file, creation)) return;
    Sleep(300);
    s = begin();
    reg(s, file);
    list("before", s, &k, 1);
    t = GetTickCount64();
    st = RmShutdown(s, how, status);
    t = GetTickCount64() - t;
    printf("RmShutdown %lu after about %u s\n", st, (unsigned)((t + 500) / 1000));
    show_told();
    show_log(&k);
    list("after", s, &k, 1);
    if (restart) {
        printf("RmRestart %lu\n", RmRestart(s, 0, status));
        show_told();
        Sleep(3000);
        show_log(&k);
        list("after the restart", s, &k, 1);
    }
    finish(&k);
    list("after its end", s, &k, 0);
    printf("RmEndSession %lu\n", RmEndSession(s));
}

static void sessions(const WCHAR *file)
{
    WCHAR key[64], other[64];
    DWORD s = 0xDEAD, s2 = 0xDEAD, st, all[80], why;
    UINT needed, n;
    int i, bad = 0;
    RM_PROCESS_INFO one;
    RM_UNIQUE_PROCESS gone = { 0xFFFFFFF0, { 1, 1 } }, me;
    const WCHAR *names[3];

    printf("sizes info=%u unique=%u app@%u service@%u type@%u status@%u session@%u restartable@%u filter=%u\n", (unsigned)sizeof one,
           (unsigned)sizeof gone, (unsigned)offsetof(RM_PROCESS_INFO, strAppName), (unsigned)offsetof(RM_PROCESS_INFO, strServiceShortName),
           (unsigned)offsetof(RM_PROCESS_INFO, ApplicationType), (unsigned)offsetof(RM_PROCESS_INFO, AppStatus),
           (unsigned)offsetof(RM_PROCESS_INFO, TSSessionId), (unsigned)offsetof(RM_PROCESS_INFO, bRestartable), (unsigned)sizeof(RM_FILTER_INFO));
    for (i = 0; i < 64; i++) key[i] = 0xCCCC;
    st = RmStartSession(&s, 0, key);
    for (i = 0; i < 32; i++) bad += !((key[i] >= L'0' && key[i] <= L'9') || (key[i] >= L'a' && key[i] <= L'f'));
    printf("RmStartSession %lu handle=%lu key: %d not lower hex, [32]=0x%x [33]=0x%x\n", st, s, bad, key[32], key[33]);
    printf("RmStartSession again %lu", RmStartSession(&s2, 0, other));
    printf(" handle=%lu same key=%d\n", s2, wcscmp(key, other) == 0);
    printf("RmEndSession first %lu\n", RmEndSession(s));
    st = RmStartSession(&s, 0, key);
    printf("RmStartSession third %lu handle=%lu\n", st, s);
    st = RmStartSession(&all[0], 1, other);
    printf("RmStartSession flags=1 %lu\n", st);
    if (!st) RmEndSession(all[0]);
    st = RmStartSession(NULL, 0, other);
    printf("RmStartSession no handle %lu\n", st);
    st = RmStartSession(&all[0], 0, NULL);
    printf("RmStartSession no key %lu\n", st);

    printf("RmJoinSession own key %lu", RmJoinSession(&all[0], key));
    printf(" handle=%lu\n", all[0]);
    printf("RmJoinSession unknown key %lu\n", RmJoinSession(&all[1], L"0123456789abcdef0123456789abcdef"));
    printf("RmJoinSession short key %lu\n", RmJoinSession(&all[1], L"012"));
    printf("RmJoinSession no key %lu\n", RmJoinSession(&all[1], NULL));
    names[0] = file;
    printf("joined RmRegisterResources %lu\n", RmRegisterResources(all[0], 1, names, 0, NULL, 0, NULL));
    n = 1;
    printf("joined RmGetList %lu\n", RmGetList(all[0], &needed, &n, &one, &why));
    printf("joined RmShutdown %lu\n", RmShutdown(all[0], 0, NULL));
    printf("joined RmEndSession %lu\n", RmEndSession(all[0]));

    for (i = 0; i < 80; i++) {
        st = RmStartSession(&all[i], 0, other);
        if (st) break;
    }
    printf("RmStartSession fails after %d more: %lu\n", i, st);
    while (i-- > 0) RmEndSession(all[i]);

    printf("RmRegisterResources nothing %lu\n", RmRegisterResources(s, 0, NULL, 0, NULL, 0, NULL));
    printf("RmRegisterResources 1 file at NULL %lu\n", RmRegisterResources(s, 1, NULL, 0, NULL, 0, NULL));
    printf("RmRegisterResources 1 process at NULL %lu\n", RmRegisterResources(s, 0, NULL, 1, NULL, 0, NULL));
    printf("RmRegisterResources 1 service at NULL %lu\n", RmRegisterResources(s, 0, NULL, 0, NULL, 1, NULL));
    names[0] = NULL;
    printf("RmRegisterResources a NULL name %lu\n", RmRegisterResources(s, 1, names, 0, NULL, 0, NULL));
    list("nothing registered", s, NULL, 0);
    names[0] = L"";
    printf("RmRegisterResources an empty name %lu\n", RmRegisterResources(s, 1, names, 0, NULL, 0, NULL));
    list("an empty name", s, NULL, 0);
    names[0] = L"C:\\no such folder 1866\\x.dll";
    printf("RmRegisterResources a file not there %lu\n", RmRegisterResources(s, 1, names, 0, NULL, 0, NULL));
    list("a file not there", s, NULL, 0);
    names[0] = L"relative.txt";
    printf("RmRegisterResources a relative name %lu\n", RmRegisterResources(s, 1, names, 0, NULL, 0, NULL));
    list("a relative name", s, NULL, 0);
    names[0] = L"C:\\bad|name?.txt";
    printf("RmRegisterResources a bad name %lu\n", RmRegisterResources(s, 1, names, 0, NULL, 0, NULL));
    list("a bad name", s, NULL, 0);
    names[0] = L"NoSuchService1866";
    printf("RmRegisterResources a service not there %lu\n", RmRegisterResources(s, 0, NULL, 0, NULL, 1, names));
    list("a service not there", s, NULL, 0);
    printf("RmRegisterResources a process not there %lu\n", RmRegisterResources(s, 0, NULL, 1, &gone, 0, NULL));
    list("a process not there", s, NULL, 0);
    names[0] = file;
    printf("RmRegisterResources a file nobody has %lu\n", RmRegisterResources(s, 1, names, 0, NULL, 0, NULL));
    list("a file nobody has", s, NULL, 0);
    printf("RmRestart before a shutdown %lu\n", RmRestart(s, 0, NULL));
    printf("RmShutdown nothing held %lu\n", RmShutdown(s, 0, status));
    show_told();
    printf("RmRestart after it %lu\n", RmRestart(s, 0, status));
    show_told();
    printf("RmRestart flags=1 %lu\n", RmRestart(s, 1, NULL));
    printf("RmShutdown flags=0x80 %lu\n", RmShutdown(s, 0x80, NULL));
    printf("RmCancelCurrentTask %lu\n", RmCancelCurrentTask(s));

    RmEndSession(s);
    s = begin();
    printf("fresh RmShutdown %lu\n", RmShutdown(s, 0, NULL));
    printf("fresh RmRestart %lu\n", RmRestart(s, 0, NULL));
    printf("fresh RmCancelCurrentTask %lu\n", RmCancelCurrentTask(s));
    unique(GetCurrentProcess(), GetCurrentProcessId(), &me);
    printf("RmRegisterResources itself %lu\n", RmRegisterResources(s, 0, NULL, 1, &me, 0, NULL));
    list("itself", s, NULL, 0);
    n = 0;
    needed = 0xDEAD;
    why = 0xDEAD;
    st = RmGetList(s, &needed, &n, NULL, &why);
    printf("RmGetList n=0 %lu needed=%u n=%u why=0x%lx\n", st, needed, n, why);
    n = 0;
    st = RmGetList(s, NULL, &n, NULL, &why);
    printf("RmGetList no needed %lu\n", st);
    st = RmGetList(s, &needed, NULL, NULL, &why);
    printf("RmGetList no n %lu\n", st);
    n = 1;
    st = RmGetList(s, &needed, &n, NULL, &why);
    printf("RmGetList n=1 no array %lu\n", st);
    n = 1;
    st = RmGetList(s, &needed, &n, &one, NULL);
    printf("RmGetList no reasons %lu\n", st);

    printf("RmAddFilter %lu\n", RmAddFilter(s, L"x.exe", NULL, NULL, RmNoShutdown));
    n = 0;
    needed = 0xDEAD;
    {
        DWORD bytes = 0xDEAD;
        st = RmGetFilterList(s, NULL, 0, &bytes);
        printf("RmGetFilterList %lu bytes=%lu\n", st, bytes);
    }
    printf("RmRemoveFilter %lu", RmRemoveFilter(s, L"x.exe", NULL, NULL));
    printf(" again %lu\n", RmRemoveFilter(s, L"x.exe", NULL, NULL));
    printf("RmAddFilter nothing named %lu\n", RmAddFilter(s, NULL, NULL, NULL, RmNoShutdown));
    printf("RmEndSession %lu", RmEndSession(s));
    printf(" twice %lu\n", RmEndSession(s));
    names[0] = file;
    printf("ended: RmRegisterResources %lu\n", RmRegisterResources(s, 1, names, 0, NULL, 0, NULL));
    n = 1;
    printf("ended: RmGetList %lu\n", RmGetList(s, &needed, &n, &one, &why));
    printf("ended: RmShutdown %lu\n", RmShutdown(s, 0, NULL));
    printf("ended: RmRestart %lu\n", RmRestart(s, 0, NULL));
    printf("ended: RmCancelCurrentTask %lu\n", RmCancelCurrentTask(s));
    printf("ended: RmAddFilter %lu\n", RmAddFilter(s, L"x.exe", NULL, NULL, RmNoShutdown));
    printf("no session: RmEndSession 0xFFFFFFFF %lu\n", RmEndSession(0xFFFFFFFF));
    if (s2 != 0xDEAD) RmEndSession(s2);
}

static void rm(void)
{
    WCHAR file[MAX_PATH], link[MAX_PATH], dll[MAX_PATH], upper[MAX_PATH], file2[MAX_PATH];
    HANDLE h;
    struct held k[2];
    DWORD s, st;
    UINT needed, n;
    DWORD why;
    RM_PROCESS_INFO one;
    RM_UNIQUE_PROCESS u;
    const WCHAR *names[2];
    const DWORD console = CREATE_NEW_CONSOLE, none = DETACHED_PROCESS;

    swprintf(file, MAX_PATH, L"%ls\\held.txt", dir);
    swprintf(file2, MAX_PATH, L"%ls\\held2.txt", dir);
    swprintf(link, MAX_PATH, L"%ls\\link.txt", dir);
    swprintf(dll, MAX_PATH, L"%ls\\copy.dll", dir);
    h = CreateFileW(file, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, "0123456789", 10, &st, NULL);
    CloseHandle(h);
    CopyFileW(file, file2, FALSE);
    CreateHardLinkW(link, file, NULL);
    CopyFileW(L"C:\\Windows\\System32\\version.dll", dll, FALSE);

    sessions(file);

    holder("reads it", self, L"o", file, file, console);
    holder("reads it, no console", self, L"o", file, file, none);
    holder("reads it, described", described, L"o", file, file, console);
    holder("writes it, sharing nothing", self, L"w", file, file, console);
    holder("has it open for its attributes", self, L"a", file, file, console);
    holder("has a view of it, no handle", self, L"m", file, file, console);
    holder("has it open by another name", self, L"o", link, file, console);
    holder("has loaded the DLL", self, L"l", dll, dll, console);
    holder("has loaded it as data", self, L"d", dll, dll, console);
    holder("runs the program", described, L"-", file, described, console);
    holder("has the folder open", self, L"f", dir, dir, console);
    holder("has a file in the folder open", self, L"o", file, dir, console);
    wcscpy(upper, file);
    CharUpperW(upper);
    holder("reads it, registered in capitals", self, L"o", file, upper, console);
    holder("shows a window", self, L"og", file, file, none);
    holder("shows a window, described", described, L"og", file, file, none);
    holder("shows two windows", self, L"og2", file, file, none);
    holder("has a hidden window", self, L"oG", file, file, none);
    holder("shows a window, on a console", self, L"og", file, file, console);
    holder("will be restarted", self, L"ogr", file, file, none);

    /* Two processes, two files. */
    start(&k[0], "first", self, L"o", file, console);
    start(&k[1], "second", self, L"o", file2, console);
    s = begin();
    names[0] = file2;
    names[1] = file;
    printf("RmRegisterResources two %lu\n", RmRegisterResources(s, 2, names, 0, NULL, 0, NULL));
    list("two files, two processes", s, k, 2);
    n = 1;
    needed = 0xDEAD;
    why = 0xDEAD;
    st = RmGetList(s, &needed, &n, &one, &why);
    printf("RmGetList room for one %lu needed=%u n=%u why=0x%lx\n", st, needed, n, why);
    unique(k[0].p.hProcess, k[0].p.dwProcessId, &u);
    printf("RmRegisterResources the first too %lu\n", RmRegisterResources(s, 0, NULL, 1, &u, 0, NULL));
    list("the first twice", s, k, 2);
    printf("RmAddFilter %lu\n", RmAddFilter(s, NULL, &u, NULL, RmNoShutdown));
    list("the first not to be shut down", s, k, 2);
    RmEndSession(s);
    s = begin();
    u.ProcessStartTime.dwLowDateTime ^= 1;
    RmRegisterResources(s, 0, NULL, 1, &u, 0, NULL);
    list("a process with another start", s, k, 2);
    RmEndSession(s);
    finish(&k[0]);
    finish(&k[1]);

    /* This process's own handle. */
    h = CreateFileW(file, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    s = begin();
    reg(s, file);
    list("this process reads it", s, NULL, 0);
    RmEndSession(s);
    CloseHandle(h);

    /* A file of Windows' own: only why. */
    s = begin();
    reg(s, L"C:\\Windows\\System32\\lsasrv.dll");
    n = 0;
    st = RmGetList(s, &needed, &n, NULL, &why);
    printf("RmGetList lsasrv.dll %lu needed>0=%d why=0x%lx\n", st, needed > 0, why);
    RmEndSession(s);

    shut("window that agrees", self, L"og", file, none, 0, TRUE);
    shut("window that agrees, told", self, L"ogr", file, none, 0, TRUE);
    shut("window that agrees, only those registered", self, L"og", file, none, RmShutdownOnlyRegistered, FALSE);
    shut("registered window, only those registered", self, L"ogr", file, none, RmShutdownOnlyRegistered, FALSE);
    shut("two windows", self, L"og2", file, none, 0, FALSE);
    shut("hidden window", self, L"oG", file, none, 0, FALSE);
    shut("window that goes at WM_ENDSESSION", self, L"ogx", file, none, 0, FALSE);
    shut("window that refuses", self, L"ogq", file, none, 0, TRUE);
    shut("window that refuses", self, L"ogq", file, none, RmForceShutdown, FALSE);
    shut("window that stays at WM_CLOSE", self, L"ogc", file, none, 0, FALSE);
    shut("window that stays at WM_CLOSE", self, L"ogc", file, none, RmForceShutdown, FALSE);
    shut("window that does not answer", self, L"ogh", file, none, 0, FALSE);
    shut("window that does not answer", self, L"ogh", file, none, RmForceShutdown, FALSE);
    shut("console", self, L"ok", file, console, 0, FALSE);
    shut("console that stays", self, L"okC", file, console, 0, FALSE);
    shut("console that stays", self, L"okC", file, console, RmForceShutdown, FALSE);
    shut("neither window nor console", self, L"o", file, none, 0, FALSE);
    shut("neither window nor console", self, L"o", file, none, RmForceShutdown, FALSE);

    /* One that agrees and one that refuses. */
    printf("-- one agrees, one refuses\n");
    start(&k[0], "agrees", self, L"og", file, none);
    start(&k[1], "refuses", self, L"ogq", file, none);
    s = begin();
    reg(s, file);
    printf("RmShutdown %lu\n", RmShutdown(s, 0, status));
    show_told();
    show_log(&k[0]);
    show_log(&k[1]);
    list("after", s, k, 2);
    finish(&k[0]);
    finish(&k[1]);
    RmEndSession(s);
}

static void of_itself(void)
{
    WCHAR file[MAX_PATH];
    HANDLE h;
    DWORD s, wrote;
    swprintf(file, MAX_PATH, L"%ls\\own.txt", dir);
    h = CreateFileW(file, GENERIC_READ | GENERIC_WRITE, 7, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, "x", 1, &wrote, NULL);
    s = begin();
    reg(s, file);
    list("itself before", s, NULL, 0);
    fflush(stdout);
    printf("RmShutdown itself %lu\n", RmShutdown(s, 0, status));
    show_told();
    list("itself after", s, NULL, 0);
    RmEndSession(s);
    CloseHandle(h);
}

/* What the first round left open: windowed programs (rm1866w.exe, the
 * probe linked for the GUI subsystem), when the list is made, which
 * answers last, a shutdown tried again. */
static void more(void)
{
    WCHAR file[MAX_PATH], windowed[MAX_PATH], other[MAX_PATH];
    const WCHAR *names[1];
    struct held k[3];
    RM_UNIQUE_PROCESS me;
    HANDLE h;
    DWORD s, st, wrote, resume, i;
    const DWORD console = CREATE_NEW_CONSOLE, none = DETACHED_PROCESS;

    wcscpy(windowed, self);
    wcscpy(wcsrchr(windowed, L'\\') + 1, L"rm1866w.exe");
    swprintf(file, MAX_PATH, L"%ls\\more.txt", dir);
    swprintf(other, MAX_PATH, L"%ls\\other.txt", dir);
    h = CreateFileW(file, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, "0123456789", 10, &wrote, NULL);
    CloseHandle(h);
    CopyFileW(file, other, FALSE);

    holder("windowed, shows a window", windowed, L"og", file, file, 0);
    holder("windowed, shows two", windowed, L"og2", file, file, 0);
    holder("windowed, hidden window", windowed, L"oG", file, file, 0);
    holder("windowed, no window", windowed, L"o", file, file, 0);
    shut("windowed, shows a window", windowed, L"og", file, 0, 0, FALSE);
    shut("windowed, hidden window", windowed, L"oG", file, 0, 0, FALSE);
    shut("windowed, no window", windowed, L"o", file, 0, 0, FALSE);
    shut("windowed, no window", windowed, L"o", file, 0, RmForceShutdown, FALSE);
    shut("window on a console", self, L"ogk", file, console, 0, FALSE);

    s = begin();
    printf("fresh RmShutdown flags=0x80 %lu\n", RmShutdown(s, 0x80, NULL));
    RmEndSession(s);
    s = begin();
    unique(GetCurrentProcess(), GetCurrentProcessId(), &me);
    printf("fresh RmRegisterResources itself %lu\n", RmRegisterResources(s, 0, NULL, 1, &me, 0, NULL));
    list("itself by its id", s, NULL, 0);
    RmEndSession(s);

    /* Do the errors last? */
    s = begin();
    reg(s, dir);
    list("a folder", s, NULL, 0);
    list("a folder again", s, NULL, 0);
    printf("a folder: RmShutdown %lu\n", RmShutdown(s, 0, NULL));
    RmEndSession(s);
    s = begin();
    reg(s, L"C:\\bad|name?.txt");
    list("a bad name", s, NULL, 0);
    list("a bad name again", s, NULL, 0);
    reg(s, file);
    list("a bad name, then a good one", s, NULL, 0);
    RmEndSession(s);

    /* When is the list made? */
    s = begin();
    reg(s, file);
    list("nobody yet", s, NULL, 0);
    start(&k[0], "later", self, L"o", file, none);
    list("one holds it later", s, k, 1);
    reg(s, file);
    list("registered again", s, k, 1);
    SetEvent(k[0].stop);
    WaitForSingleObject(k[0].p.hProcess, 5000);
    list("it has ended", s, k, 1);
    finish(&k[0]);
    RmEndSession(s);
    s = begin();
    reg(s, file);
    h = CreateFileW(file, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    list("this process has it", s, NULL, 0);
    CloseHandle(h);
    list("and no more", s, NULL, 0);
    RmEndSession(s);
    s = begin();
    reg(s, file);
    start(&k[0], "holder", self, L"og", file, none);
    printf("RmShutdown with no list first %lu\n", RmShutdown(s, 0, NULL));
    list("after it", s, k, 1);
    finish(&k[0]);
    RmEndSession(s);

    /* A shutdown refused, tried again, then forced. */
    start(&k[0], "refuses", self, L"ogq", file, none);
    s = begin();
    reg(s, file);
    printf("RmShutdown refused %lu\n", RmShutdown(s, 0, NULL));
    names[0] = other;
    printf("RmRegisterResources after it %lu\n", RmRegisterResources(s, 1, names, 0, NULL, 0, NULL));
    printf("RmShutdown again %lu\n", RmShutdown(s, 0, NULL));
    printf("RmShutdown forced %lu\n", RmShutdown(s, RmForceShutdown, NULL));
    show_log(&k[0]);
    list("after them", s, k, 1);
    printf("RmShutdown after a success %lu\n", RmShutdown(s, 0, NULL));
    finish(&k[0]);
    RmEndSession(s);

    /* The order: the last started holds the first registered. */
    start(&k[0], "one", self, L"o", file, none);
    start(&k[1], "two", self, L"o", other, none);
    start(&k[2], "three", self, L"o", file, none);
    printf("ids 1<2=%d 2<3=%d 1<3=%d\n", k[0].p.dwProcessId < k[1].p.dwProcessId, k[1].p.dwProcessId < k[2].p.dwProcessId,
           k[0].p.dwProcessId < k[2].p.dwProcessId);
    s = begin();
    reg(s, other);
    reg(s, file);
    list("the order", s, k, 3);
    RmEndSession(s);
    for (i = 0; i < 3; i++) finish(&k[i]);

    /* NetUserEnum's room and where it goes on. */
    for (i = 0; i < 6; i++) {
        static const DWORD rooms[] = { 0, 1, 8, 20, 64, 200 };
        int turn;
        for (turn = 0, resume = 0; turn < 6; turn++) {
            BYTE *b = NULL;
            DWORD read = 0, total = 0;
            st = NetUserEnum(NULL, 1, 2, &b, rooms[i], &read, &total, &resume);
            printf("NetUserEnum level=1 room=%lu turn %d: %lu read=%lu total=%lu resume=%lu\n", rooms[i], turn, st, read, total, resume);
            if (b) NetApiBufferFree(b);
            if (st != ERROR_MORE_DATA) break;
        }
    }
}

/* ---- NETAPI32 ---------------------------------------------------------- */

static WCHAR user[256], computer[256];

static void name_of(const WCHAR *text)
{
    static const WCHAR *known[] = { L"Administrator", L"Guest", L"DefaultAccount", L"WDAGUtilityAccount", L"None", L"ADMIN$", L"IPC$", L"C$", L"D$", L"E$", L"print$", L"" };
    int i;
    if (_wcsicmp(text, user) == 0) {
        printf("<user>");
        return;
    }
    for (i = 0; i < sizeof known / sizeof *known; i++) {
        if (wcscmp(text, known[i]) == 0) {
            printf("%ls", text);
            return;
        }
    }
    printf("(another name)");
}

/* A string field: where it lies, its length, itself if `shown`. */
static void str(const char *field, const BYTE *block, DWORD size, const WCHAR *p, int shown)
{
    printf(" %s=", field);
    if (!p) {
        printf("NULL");
        return;
    }
    printf("%s%u", (const BYTE *)p >= block && (const BYTE *)p < block + size ? "in:" : "out:", (unsigned)wcslen(p));
    if (shown) {
        printf(":");
        name_of(p);
    }
}

static void shares(const char *label, const WCHAR *server, DWORD level, DWORD room, DWORD *resume)
{
    BYTE *b = (BYTE *)1;
    DWORD read = 0xDEAD, total = 0xDEAD, size = 0, i;
    NET_API_STATUS st = NetShareEnum((WCHAR *)server, level, &b, room, &read, &total, resume);
    printf("NetShareEnum %s level=%lu room=%ld st=%lu buf=%s read=%lu total=%lu", label, level, (long)room, st,
           b == NULL ? "NULL" : b == (BYTE *)1 ? "untouched" : "set", read, total);
    if (resume) printf(" resume=%lu", *resume);
    printf("\n");
    if (b == NULL || b == (BYTE *)1) return;
    NetApiBufferSize(b, &size);
    for (i = 0; (st == 0 || st == ERROR_MORE_DATA) && i < read; i++) {
        printf(" [%lu]", i);
        if (level == 0) str("name", b, size, ((SHARE_INFO_0 *)b)[i].shi0_netname, 1);
        if (level == 1) {
            SHARE_INFO_1 *p = (SHARE_INFO_1 *)b + i;
            str("name", b, size, p->shi1_netname, 1);
            printf(" type=0x%lx", p->shi1_type);
            str("remark", b, size, p->shi1_remark, 0);
        }
        if (level == 2) {
            SHARE_INFO_2 *p = (SHARE_INFO_2 *)b + i;
            str("name", b, size, p->shi2_netname, 1);
            printf(" type=0x%lx", p->shi2_type);
            str("remark", b, size, p->shi2_remark, 0);
            printf(" permissions=0x%lx max=0x%lx uses=%lu", p->shi2_permissions, p->shi2_max_uses, p->shi2_current_uses);
            str("path", b, size, p->shi2_path, 0);
            str("passwd", b, size, p->shi2_passwd, 0);
        }
        if (level == 502) {
            SHARE_INFO_502 *p = (SHARE_INFO_502 *)b + i;
            str("name", b, size, p->shi502_netname, 1);
            printf(" type=0x%lx", p->shi502_type);
            str("remark", b, size, p->shi502_remark, 0);
            printf(" permissions=0x%lx max=0x%lx uses=%lu", p->shi502_permissions, p->shi502_max_uses, p->shi502_current_uses);
            str("path", b, size, p->shi502_path, 0);
            str("passwd", b, size, p->shi502_passwd, 0);
            printf(" reserved=%lu security=%s", p->shi502_reserved, p->shi502_security_descriptor ? "set" : "NULL");
        }
        if (level == 503) {
            SHARE_INFO_503 *p = (SHARE_INFO_503 *)b + i;
            str("name", b, size, p->shi503_netname, 1);
            printf(" type=0x%lx", p->shi503_type);
            str("remark", b, size, p->shi503_remark, 0);
            printf(" permissions=0x%lx max=0x%lx uses=%lu", p->shi503_permissions, p->shi503_max_uses, p->shi503_current_uses);
            str("path", b, size, p->shi503_path, 0);
            str("passwd", b, size, p->shi503_passwd, 0);
            str("servername", b, size, p->shi503_servername, 0);
            printf(" reserved=%lu security=%s", p->shi503_reserved, p->shi503_security_descriptor ? "set" : "NULL");
        }
        printf("\n");
    }
    printf(" free=%lu\n", NetApiBufferFree(b));
}

static void users(const char *label, const WCHAR *server, DWORD level, DWORD filter, DWORD room, DWORD *resume)
{
    static const struct { DWORD level; size_t size; size_t flags; } sizes[] = {
        { 0, sizeof(USER_INFO_0), 0 }, { 1, sizeof(USER_INFO_1), offsetof(USER_INFO_1, usri1_flags) },
        { 2, sizeof(USER_INFO_2), offsetof(USER_INFO_2, usri2_flags) }, { 3, sizeof(USER_INFO_3), offsetof(USER_INFO_3, usri3_flags) },
        { 10, sizeof(USER_INFO_10), 0 }, { 11, sizeof(USER_INFO_11), 0 }, { 20, sizeof(USER_INFO_20), offsetof(USER_INFO_20, usri20_flags) },
    };
    BYTE *b = (BYTE *)1;
    DWORD read = 0xDEAD, total = 0xDEAD, size = 0, i, j;
    NET_API_STATUS st = NetUserEnum(server, level, filter, &b, room, &read, &total, resume);
    printf("NetUserEnum %s level=%lu filter=0x%lx room=%ld st=%lu buf=%s read=%lu total=%lu", label, level, filter, (long)room, st,
           b == NULL ? "NULL" : b == (BYTE *)1 ? "untouched" : "set", read, total);
    if (resume) printf(" resume=%s", *resume ? "nonzero" : "0");
    printf("\n");
    if (b == NULL || b == (BYTE *)1) return;
    NetApiBufferSize(b, &size);
    for (j = 0; j < sizeof sizes / sizeof *sizes; j++) {
        if (sizes[j].level != level) continue;
        for (i = 0; (st == 0 || st == ERROR_MORE_DATA) && i < read; i++) {
            const BYTE *p = b + i * sizes[j].size;
            printf(" [%lu]", i);
            str("name", b, size, *(WCHAR **)p, 1);
            if (sizes[j].flags) printf(" flags=0x%lx", *(DWORD *)(p + sizes[j].flags));
            printf("\n");
        }
    }
    printf(" free=%lu\n", NetApiBufferFree(b));
}

static void group_fields(DWORD level, const BYTE *b, DWORD size, DWORD i)
{
    if (level == 0) str("name", b, size, ((GROUP_INFO_0 *)b)[i].grpi0_name, 1);
    if (level == 1) {
        str("name", b, size, ((GROUP_INFO_1 *)b)[i].grpi1_name, 1);
        str("comment", b, size, ((GROUP_INFO_1 *)b)[i].grpi1_comment, 0);
    }
    if (level == 2) {
        const GROUP_INFO_2 *p = (const GROUP_INFO_2 *)b + i;
        str("name", b, size, p->grpi2_name, 1);
        str("comment", b, size, p->grpi2_comment, 0);
        printf(" id=%lu attributes=0x%lx", p->grpi2_group_id, p->grpi2_attributes);
    }
    if (level == 3) {
        const GROUP_INFO_3 *p = (const GROUP_INFO_3 *)b + i;
        str("name", b, size, p->grpi3_name, 1);
        str("comment", b, size, p->grpi3_comment, 0);
        printf(" subs=%u rid=%lu attributes=0x%lx", *GetSidSubAuthorityCount(p->grpi3_group_sid),
               *GetSidSubAuthority(p->grpi3_group_sid, *GetSidSubAuthorityCount(p->grpi3_group_sid) - 1), p->grpi3_attributes);
    }
    printf("\n");
}

static void groups(const char *label, const WCHAR *server, DWORD level, DWORD room, PDWORD_PTR resume)
{
    BYTE *b = (BYTE *)1;
    DWORD read = 0xDEAD, total = 0xDEAD, size = 0, i;
    NET_API_STATUS st = NetGroupEnum(server, level, &b, room, &read, &total, resume);
    printf("NetGroupEnum %s level=%lu room=%ld st=%lu buf=%s read=%lu total=%lu", label, level, (long)room, st,
           b == NULL ? "NULL" : b == (BYTE *)1 ? "untouched" : "set", read, total);
    if (resume) printf(" resume=%s", *resume ? "nonzero" : "0");
    printf("\n");
    if (b == NULL || b == (BYTE *)1) return;
    NetApiBufferSize(b, &size);
    for (i = 0; st == 0 && i < read; i++) {
        printf(" [%lu]", i);
        group_fields(level, b, size, i);
    }
    printf(" free=%lu\n", NetApiBufferFree(b));
}

static void group(const char *label, const WCHAR *server, const WCHAR *name, DWORD level)
{
    BYTE *b = (BYTE *)1;
    DWORD size = 0;
    NET_API_STATUS st = NetGroupGetInfo(server, name, level, &b);
    printf("NetGroupGetInfo %s level=%lu st=%lu buf=%s\n", label, level, st, b == NULL ? "NULL" : b == (BYTE *)1 ? "untouched" : "set");
    if (st || b == NULL || b == (BYTE *)1) return;
    NetApiBufferSize(b, &size);
    printf(" [0]");
    group_fields(level, b, size, 0);
    printf(" free=%lu\n", NetApiBufferFree(b));
}

static void net(void)
{
    static const DWORD share_levels[] = { 0, 1, 2, 502, 503, 501, 3, 99 }, user_levels[] = { 0, 1, 2, 3, 10, 11, 20, 4, 23, 99 }, filters[] = { 1, 2, 8, 0x10, 0x20, 0x40 };
    WCHAR server[300];
    DWORD i, resume;
    DWORD_PTR wide;
    for (i = 0; i < 8; i++) shares("NULL", NULL, share_levels[i], MAX_PREFERRED_LENGTH, NULL);
    resume = 0;
    shares("resumed", NULL, 1, MAX_PREFERRED_LENGTH, &resume);
    shares("resumed again", NULL, 1, MAX_PREFERRED_LENGTH, &resume);
    for (i = 0, resume = 0; i < 6; i++) {
        shares("small", NULL, 1, 40, &resume);
    }
    shares("room 0", NULL, 1, 0, NULL);
    swprintf(server, 300, L"\\\\%ls", computer);
    shares("\\\\computer", server, 1, MAX_PREFERRED_LENGTH, NULL);
    shares("\\\\localhost", L"\\\\localhost", 0, MAX_PREFERRED_LENGTH, NULL);
    shares("localhost", L"localhost", 0, MAX_PREFERRED_LENGTH, NULL);
    shares("empty", L"", 0, MAX_PREFERRED_LENGTH, NULL);
    shares("\\\\nosuchhost", L"\\\\nosuchhost-otw1866", 1, MAX_PREFERRED_LENGTH, NULL);
    shares("\\\\nosuchhost", L"\\\\nosuchhost-otw1866", 99, MAX_PREFERRED_LENGTH, NULL);

    for (i = 0; i < 10; i++) users("NULL", NULL, user_levels[i], 0, MAX_PREFERRED_LENGTH, NULL);
    for (i = 0; i < 6; i++) users("NULL", NULL, 0, filters[i], MAX_PREFERRED_LENGTH, NULL);
    users("NULL", NULL, 0, 0x8000, MAX_PREFERRED_LENGTH, NULL);
    resume = 0;
    users("resumed", NULL, 0, 2, MAX_PREFERRED_LENGTH, &resume);
    users("resumed again", NULL, 0, 2, MAX_PREFERRED_LENGTH, &resume);
    for (i = 0, resume = 0; i < 8; i++) {
        users("small", NULL, 0, 2, 40, &resume);
        if (!resume) break;
    }
    users("room 0", NULL, 0, 2, 0, NULL);
    users("\\\\computer", server, 0, 2, MAX_PREFERRED_LENGTH, NULL);
    users("\\\\nosuchhost", L"\\\\nosuchhost-otw1866", 0, 2, MAX_PREFERRED_LENGTH, NULL);
    users("\\\\nosuchhost", L"\\\\nosuchhost-otw1866", 99, 2, MAX_PREFERRED_LENGTH, NULL);

    for (i = 0; i < 5; i++) groups("NULL", NULL, i, MAX_PREFERRED_LENGTH, NULL);
    wide = 0;
    groups("resumed", NULL, 1, MAX_PREFERRED_LENGTH, &wide);
    groups("resumed again", NULL, 1, MAX_PREFERRED_LENGTH, &wide);
    groups("room 0", NULL, 0, 0, NULL);
    groups("room 1", NULL, 0, 1, NULL);
    groups("\\\\nosuchhost", L"\\\\nosuchhost-otw1866", 0, MAX_PREFERRED_LENGTH, NULL);
    groups("\\\\nosuchhost", L"\\\\nosuchhost-otw1866", 99, MAX_PREFERRED_LENGTH, NULL);
    for (i = 0; i < 5; i++) group("None", NULL, L"None", i);
    group("none", NULL, L"none", 1);
    group("None", NULL, L"None", 1002);
    group("None", NULL, L"None", 1005);
    group("unknown", NULL, L"NoSuchGroup1866", 1);
    group("unknown", NULL, L"NoSuchGroup1866", 99);
    group("a local group", NULL, L"Users", 1);
    group("a user", NULL, user, 1);
    group("empty", NULL, L"", 1);
    group("NULL name", NULL, NULL, 1);
    group("\\\\nosuchhost", L"\\\\nosuchhost-otw1866", L"None", 1);
}

static void noshares(void)
{
    SHARE_INFO_0 *b = NULL;
    DWORD read = 0, total = 0, i, resume = 0;
    NetShareEnum(NULL, 0, (BYTE **)&b, MAX_PREFERRED_LENGTH, &read, &total, NULL);
    for (i = 0; i < read; i++) {
        NET_API_STATUS st = NetShareDel(NULL, b[i].shi0_netname, 0);
        printf("NetShareDel ");
        name_of(b[i].shi0_netname);
        printf(" %lu\n", st);
    }
    NetApiBufferFree(b);
    shares("no shares", NULL, 0, MAX_PREFERRED_LENGTH, NULL);
    shares("no shares", NULL, 1, MAX_PREFERRED_LENGTH, &resume);
    shares("no shares", NULL, 2, MAX_PREFERRED_LENGTH, NULL);
    shares("no shares", NULL, 502, MAX_PREFERRED_LENGTH, NULL);
    shares("no shares", NULL, 503, MAX_PREFERRED_LENGTH, NULL);
    shares("no shares", NULL, 501, MAX_PREFERRED_LENGTH, NULL);
    shares("no shares", NULL, 1, 40, NULL);
    shares("no shares", NULL, 1, 0, NULL);
    shares("no shares \\\\localhost", L"\\\\localhost", 1, MAX_PREFERRED_LENGTH, NULL);
}

static void stopped(void)
{
    shares("stopped", NULL, 1, MAX_PREFERRED_LENGTH, NULL);
    shares("stopped", NULL, 99, MAX_PREFERRED_LENGTH, NULL);
    shares("stopped \\\\localhost", L"\\\\localhost", 1, MAX_PREFERRED_LENGTH, NULL);
}

int wmain(int argc, WCHAR **argv)
{
    DWORD n = 256;
    WCHAR *slash;
    if (argc >= 7 && wcscmp(argv[1], L"child") == 0) return child(argv + 2);
    if (argc >= 3 && wcscmp(argv[1], L"restarted") == 0) {
        wcscpy(log_path, argv[2]);
        note("  restarted with %d arguments\n", argc);
        return 0;
    }
    setvbuf(stdout, NULL, _IONBF, 0);
    CreateThread(NULL, 0, watchdog, (void *)(ULONG_PTR)900000, 0, NULL);
    GetUserNameW(user, &n);
    n = 256;
    GetComputerNameW(computer, &n);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    wcscpy(described, self);
    slash = wcsrchr(described, L'\\');
    wcscpy(slash + 1, L"rm1866d.exe");
    wcscpy(dir, self);
    *wcsrchr(dir, L'\\') = 0;
    wcscat(dir, L"\\held");
    CreateDirectoryW(dir, NULL);
    printf("bits=%u\n", (unsigned)sizeof(void *) * 8);
    if (argc < 2) return 1;
    if (wcscmp(argv[1], L"rm") == 0) rm();
    if (wcscmp(argv[1], L"self") == 0) of_itself();
    if (wcscmp(argv[1], L"more") == 0) more();
    if (wcscmp(argv[1], L"net") == 0) net();
    if (wcscmp(argv[1], L"noshares") == 0) noshares();
    if (wcscmp(argv[1], L"stopped") == 0) stopped();
    printf("done\n");
    return 0;
}
