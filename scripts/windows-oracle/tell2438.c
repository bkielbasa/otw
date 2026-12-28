/* tell2438: who is told, and how, when one process changes something of
   the session's (#2438): SetSysColors, BroadcastSystemMessageEx,
   SetSystemTime, SetLocalTime, SetTimeZoneInformation, a volume coming
   and going (a virtual disk attached by diskpart), the session locked.

   Process A makes each change. It has AV (a visible top-level window)
   and AM (a message-only one). Process B (this program started with
   "child") only takes messages; it has BV (visible top-level), BH
   (hidden top-level), BO (hidden, owned by BV), BD (hidden, disabled),
   BM (message-only), BC (a child of BV) and, on a second thread, BT
   (hidden top-level).

   Lines:
     ## ...                      what A does next
     NAME(...) -> R err E        a call's answer and GetLastError
     returned while B slept: N   whether the call came back within a
                                 second while B's first thread took no
                                 message for 1.5 s
     P W got MSG w=.. l=.. ismex=F
                                 process P's window W was given MSG;
                                 F is InSendMessageEx (0 posted or sent by
                                 its own thread, 1 sent, 2 notify, 8 the
                                 answer given already)

   cl /MT tell2438.c user32.lib advapi32.lib wtsapi32.lib */
#include <windows.h>
#include <dbt.h>
#include <wtsapi32.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

static char who = 'A';
static UINT R;
static HWND av, am, bv;

static void say(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    fflush(stdout);
}

/* A window's name: its title, if it is one of this probe's. */
static const char *wn(HWND h) {
    static char title[4][16];
    static int next;
    char class[32] = "";
    if (!h)
        return "0";
    GetClassNameA(h, class, sizeof class);
    if (strcmp(class, "tell2438"))
        return "other";
    char *t = title[next++ & 3];
    t[0] = 0;
    GetWindowTextA(h, t, 16);
    return t;
}

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    const char *n = NULL;
    switch (m) {
    case WM_SYSCOLORCHANGE: n = "SYSCOLORCHANGE"; break;
    case WM_SETTINGCHANGE: n = "SETTINGCHANGE"; break;
    case WM_THEMECHANGED: n = "THEMECHANGED"; break;
    case WM_TIMECHANGE: n = "TIMECHANGE"; break;
    case WM_DEVICECHANGE: n = "DEVICECHANGE"; break;
    case WM_WTSSESSION_CHANGE: n = "WTSSESSION_CHANGE"; break;
    case WM_APP + 5: n = "APP5"; break;
    case WM_APP + 2:
        Sleep((DWORD)w);
        return 0;
    }
    if (R && m == R)
        n = "R";
    if (n) {
        DWORD ismex = InSendMessageEx(NULL);
        if (m == WM_SETTINGCHANGE) {
            char text[40] = "";
            if (l)
                lstrcpynA(text, (const char *)l, sizeof text);
            say("%c %s got %s w=%Ix text=%s ismex=%lX\n", who, wn(h), n, w, l ? text : "(none)", ismex);
        } else if (m == WM_DEVICECHANGE && l && (w == DBT_DEVICEARRIVAL || w == DBT_DEVICEREMOVECOMPLETE || w == DBT_DEVICEQUERYREMOVE || w == DBT_DEVICEREMOVEPENDING)) {
            const DEV_BROADCAST_HDR *hdr = (const DEV_BROADCAST_HDR *)l;
            if (hdr->dbch_devicetype == DBT_DEVTYP_VOLUME) {
                const DEV_BROADCAST_VOLUME *v = (const DEV_BROADCAST_VOLUME *)l;
                int bits = 0;
                for (int i = 0; i < 26; i++)
                    bits += (v->dbcv_unitmask >> i) & 1;
                say("%c %s got %s w=%Ix size=%lu type=%lu drives=%d flags=%u ismex=%lX\n", who, wn(h), n, w, hdr->dbch_size, hdr->dbch_devicetype, bits, v->dbcv_flags, ismex);
            } else {
                say("%c %s got %s w=%Ix size>=%d type=%lu ismex=%lX\n", who, wn(h), n, w, hdr->dbch_size >= sizeof *hdr, hdr->dbch_devicetype, ismex);
            }
        } else {
            say("%c %s got %s w=%Ix l=%Ix ismex=%lX\n", who, wn(h), n, w, m == WM_DEVICECHANGE ? (LPARAM)(l != 0) : l, ismex);
        }
        if (R && m == R && w == 7 && !strcmp(wn(h), "BH"))
            return BROADCAST_QUERY_DENY;
        if (R && m == R)
            return TRUE;
    }
    return DefWindowProcA(h, m, w, l);
}

static void pump(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    for (;;) {
        MSG m;
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE))
            DispatchMessageA(&m);
        DWORD now = GetTickCount();
        if ((int)(end - now) <= 0)
            break;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
    }
}

static HWND window(const char *title, DWORD style, HWND parent) {
    return CreateWindowExA(0, "tell2438", title, style, 600, 100, 200, 150, parent, NULL, GetModuleHandleA(NULL), NULL);
}

/* B's first thread takes no message for 1.5 s from now. */
static DWORD b_sleeps(void) {
    PostMessageA(bv, WM_APP + 2, 1500, 0);
    Sleep(200);
    return GetTickCount();
}

static void b_slept(DWORD since) {
    say("returned while B slept: %d\n", GetTickCount() - since < 1000);
    pump(2000);
}

static void answer(const char *call, BOOL ok) {
    DWORD err = GetLastError();
    say("%s -> %d err %lu\n", call, ok, ok ? 0 : err);
}

static void privilege(const char *name) {
    HANDLE token;
    TOKEN_PRIVILEGES tp = {0};
    OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &token);
    LookupPrivilegeValueA(NULL, name, &tp.Privileges[0].Luid);
    tp.PrivilegeCount = 1;
    tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    AdjustTokenPrivileges(token, FALSE, &tp, 0, NULL, NULL);
    say("== privilege %s: %lu\n", name, GetLastError());
    CloseHandle(token);
}

static void colours(void) {
    INT index = COLOR_3DFACE;
    COLORREF colour = GetSysColor(index), other = colour ^ 1;
    say("## SetSysColors: the colour it has\n");
    SetLastError(0);
    answer("SetSysColors(1)", SetSysColors(1, &index, &colour));
    pump(700);
    say("## SetSysColors: another colour\n");
    SetLastError(0);
    answer("SetSysColors(1)", SetSysColors(1, &index, &other));
    pump(700);
    say("## SetSysColors: back\n");
    SetLastError(0);
    answer("SetSysColors(1)", SetSysColors(1, &index, &colour));
    pump(700);
    say("## SetSysColors: no colours\n");
    SetLastError(0);
    answer("SetSysColors(0)", SetSysColors(0, &index, &colour));
    pump(700);
    say("## SetSysColors: B's first thread asleep\n");
    DWORD since = b_sleeps();
    SetSysColors(1, &index, &colour);
    b_slept(since);
}

#define NONE 0xFFFFFFFF

static void bsm(DWORD flags, DWORD recipients, UINT msg, WPARAM w) {
    BSMINFO info = {sizeof info};
    DWORD r = recipients;
    SetLastError(0);
    long ret = BroadcastSystemMessageExA(flags, recipients == NONE ? NULL : &r, msg, w, 0x1234, &info);
    DWORD err = GetLastError();
    say("bsm flags=%04lX recipients=%lX msg=%s w=%Ix -> %ld err %lu, recipients %lX, info window %s\n", flags, recipients, msg == R ? "R" : "APP5", w, ret, ret > 0 ? 0 : err, r,
        wn(info.hwnd));
}

static void broadcasts(void) {
    static const struct {
        const char *what;
        DWORD flags, recipients;
        int app;
    } rounds[] = {
        {"posted", BSF_POSTMESSAGE, BSM_APPLICATIONS, 0},
        {"sent", 0, BSM_APPLICATIONS, 0},
        {"a query all allow", BSF_QUERY, BSM_APPLICATIONS, 0},
        {"sent, not the caller's windows", BSF_IGNORECURRENTTASK, BSM_APPLICATIONS, 0},
        {"posted, not the caller's windows", BSF_POSTMESSAGE | BSF_IGNORECURRENTTASK, BSM_APPLICATIONS, 0},
        {"BSF_SENDNOTIFYMESSAGE", BSF_SENDNOTIFYMESSAGE, BSM_APPLICATIONS, 0},
        {"a query BH denies", BSF_QUERY, BSM_APPLICATIONS, 0},
        {"a query BH denies, posted", BSF_QUERY | BSF_POSTMESSAGE, BSM_APPLICATIONS, 0},
        {"WM_APP+5 sent", 0, BSM_APPLICATIONS, 1},
        {"WM_APP+5 posted", BSF_POSTMESSAGE, BSM_APPLICATIONS, 1},
        {"posted to all components", BSF_POSTMESSAGE, BSM_ALLCOMPONENTS, 0},
        {"posted, no recipients named", BSF_POSTMESSAGE, NONE, 0},
        {"BSF_NOHANG", BSF_NOHANG, BSM_APPLICATIONS, 0},
        {"BSF_FORCEIFHUNG", BSF_FORCEIFHUNG, BSM_APPLICATIONS, 0},
    };
    for (int i = 0; i < (int)(sizeof rounds / sizeof rounds[0]); i++) {
        say("## BroadcastSystemMessageEx: %s\n", rounds[i].what);
        /* (wParam 7: the one BH denies.) */
        WPARAM w = strstr(rounds[i].what, "denies") ? 7 : (WPARAM)(20 + i);
        bsm(rounds[i].flags, rounds[i].recipients, rounds[i].app ? WM_APP + 5 : R, w);
        pump(700);
    }
    static const struct {
        const char *what;
        DWORD flags;
    } asleep[] = {{"sent", 0}, {"posted", BSF_POSTMESSAGE}, {"BSF_NOHANG", BSF_NOHANG}, {"a query", BSF_QUERY}, {"a query, BSF_NOHANG", BSF_QUERY | BSF_NOHANG}, {"BSF_SENDNOTIFYMESSAGE", BSF_SENDNOTIFYMESSAGE}};
    for (int i = 0; i < 6; i++) {
        say("## BroadcastSystemMessageEx, B's first thread asleep: %s\n", asleep[i].what);
        DWORD since = b_sleeps();
        bsm(asleep[i].flags, BSM_APPLICATIONS, R, (WPARAM)(40 + i));
        b_slept(since);
    }
}

static void times(void) {
    SYSTEMTIME st;
    privilege("SeSystemtimePrivilege");
    say("## SetSystemTime: the time it is\n");
    GetSystemTime(&st);
    SetLastError(0);
    answer("SetSystemTime", SetSystemTime(&st));
    pump(900);
    say("## SetLocalTime: the time it is\n");
    GetLocalTime(&st);
    SetLastError(0);
    answer("SetLocalTime", SetLocalTime(&st));
    pump(900);
    privilege("SeTimeZonePrivilege");
    say("## SetTimeZoneInformation: the zone it has\n");
    TIME_ZONE_INFORMATION tz;
    GetTimeZoneInformation(&tz);
    SetLastError(0);
    answer("SetTimeZoneInformation", SetTimeZoneInformation(&tz));
    pump(900);
    say("## SetDynamicTimeZoneInformation: the zone it has\n");
    DYNAMIC_TIME_ZONE_INFORMATION dtz;
    GetDynamicTimeZoneInformation(&dtz);
    SetLastError(0);
    answer("SetDynamicTimeZoneInformation", SetDynamicTimeZoneInformation(&dtz));
    pump(900);
    say("## SetSystemTime: B's first thread asleep\n");
    DWORD since = b_sleeps();
    GetSystemTime(&st);
    SetSystemTime(&st);
    b_slept(since);
}

static const GUID volume_interface = {0x53F5630D, 0xB6BF, 0x11D0, {0x94, 0xF2, 0x00, 0xA0, 0xC9, 0x1E, 0xFB, 0x8B}};

static HDEVNOTIFY device_reg(const char *what, HANDLE to, void *filter, DWORD flags) {
    SetLastError(0);
    HDEVNOTIFY h = RegisterDeviceNotificationA(to, filter, flags);
    DWORD err = GetLastError();
    say("RegisterDeviceNotification(%s) -> %d err %lu\n", what, h != NULL, h ? 0 : err);
    return h;
}

static void run_diskpart(const char *script) {
    char path[MAX_PATH], command[MAX_PATH + 64];
    GetTempPathA(MAX_PATH, path);
    strcat(path, "tell2438.txt");
    FILE *f = fopen(path, "w");
    if (!f) {
        say("== no script file\n");
        return;
    }
    fputs(script, f);
    fclose(f);
    snprintf(command, sizeof command, "diskpart.exe /s \"%s\"", path);
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    si.dwFlags = STARTF_USESTDHANDLES;
    if (!CreateProcessA(NULL, command, NULL, NULL, FALSE, CREATE_NO_WINDOW, NULL, NULL, &si, &pi)) {
        say("== no diskpart: %lu\n", GetLastError());
        return;
    }
    DWORD end = GetTickCount() + 90000;
    for (;;) {
        MSG m;
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE))
            DispatchMessageA(&m);
        DWORD now = GetTickCount();
        if ((int)(end - now) <= 0)
            break;
        if (MsgWaitForMultipleObjects(1, &pi.hProcess, FALSE, end - now, QS_ALLINPUT) == WAIT_OBJECT_0)
            break;
    }
    DWORD code = 0;
    GetExitCodeProcess(pi.hProcess, &code);
    say("== diskpart ended: %lu\n", code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    DeleteFileA(path);
    pump(1500);
}

static void devices(void) {
    say("## RegisterDeviceNotification\n");
    DEV_BROADCAST_DEVICEINTERFACE_A filter = {0};
    filter.dbcc_size = sizeof filter;
    filter.dbcc_devicetype = DBT_DEVTYP_DEVICEINTERFACE;
    filter.dbcc_classguid = volume_interface;
    DEV_BROADCAST_HDR bad_type = {sizeof bad_type, 0x77, 0};
    DEV_BROADCAST_HDR four = {4, DBT_DEVTYP_DEVICEINTERFACE, 0};
    DEV_BROADCAST_VOLUME volume = {sizeof volume, DBT_DEVTYP_VOLUME, 0, 0, 0};
    HDEVNOTIFY h;
    if ((h = device_reg("AV, no filter", av, NULL, DEVICE_NOTIFY_WINDOW_HANDLE)) != NULL)
        UnregisterDeviceNotification(h);
    if ((h = device_reg("AV, a type that is none", av, &bad_type, DEVICE_NOTIFY_WINDOW_HANDLE)) != NULL)
        UnregisterDeviceNotification(h);
    if ((h = device_reg("AV, a size of 4", av, &four, DEVICE_NOTIFY_WINDOW_HANDLE)) != NULL)
        UnregisterDeviceNotification(h);
    if ((h = device_reg("AV, DBT_DEVTYP_VOLUME", av, &volume, DEVICE_NOTIFY_WINDOW_HANDLE)) != NULL)
        UnregisterDeviceNotification(h);
    if ((h = device_reg("no window", NULL, &filter, DEVICE_NOTIFY_WINDOW_HANDLE)) != NULL)
        UnregisterDeviceNotification(h);
    if ((h = device_reg("a window that is none", (HANDLE)(UINT_PTR)0x12345, &filter, DEVICE_NOTIFY_WINDOW_HANDLE)) != NULL)
        UnregisterDeviceNotification(h);
    if ((h = device_reg("BV, another process's", bv, &filter, DEVICE_NOTIFY_WINDOW_HANDLE)) != NULL)
        UnregisterDeviceNotification(h);
    if ((h = device_reg("AV, flags 8", av, &filter, 8)) != NULL)
        UnregisterDeviceNotification(h);
    if ((h = device_reg("AV, every interface class", av, &filter, DEVICE_NOTIFY_WINDOW_HANDLE | DEVICE_NOTIFY_ALL_INTERFACE_CLASSES)) != NULL)
        UnregisterDeviceNotification(h);
    h = device_reg("AV, volumes", av, &filter, DEVICE_NOTIFY_WINDOW_HANDLE);
    HDEVNOTIFY again = device_reg("AV, volumes again", av, &filter, DEVICE_NOTIFY_WINDOW_HANDLE);
    say("the two handles differ: %d\n", h != again);
    SetLastError(0);
    answer("UnregisterDeviceNotification(the second)", UnregisterDeviceNotification(again));
    SetLastError(0);
    answer("UnregisterDeviceNotification(the second again)", UnregisterDeviceNotification(again));
    SetLastError(0);
    answer("UnregisterDeviceNotification(NULL)", UnregisterDeviceNotification(NULL));
    HDEVNOTIFY m = device_reg("AM, volumes", am, &filter, DEVICE_NOTIFY_WINDOW_HANDLE);
    say("## a volume comes (a virtual disk attached, a partition made and given the letter Q)\n");
    run_diskpart("create vdisk file=\"C:\\tell2438.vhd\" maximum=40 type=fixed\nattach vdisk\ncreate partition primary\nformat fs=fat quick label=TELL\nassign letter=Q\n");
    say("## the volume goes (the virtual disk detached)\n");
    run_diskpart("select vdisk file=\"C:\\tell2438.vhd\"\ndetach vdisk\n");
    DeleteFileA("C:\\tell2438.vhd");
    SetLastError(0);
    answer("UnregisterDeviceNotification(AV's)", UnregisterDeviceNotification(h));
    SetLastError(0);
    answer("UnregisterDeviceNotification(AM's)", UnregisterDeviceNotification(m));
}

static void wts(const char *call, BOOL ok) { answer(call, ok); }

static void sessions(void) {
    say("## WTSRegisterSessionNotification\n");
    SetLastError(0);
    wts("register AV, this session", WTSRegisterSessionNotification(av, NOTIFY_FOR_THIS_SESSION));
    SetLastError(0);
    wts("register AV again", WTSRegisterSessionNotification(av, NOTIFY_FOR_THIS_SESSION));
    SetLastError(0);
    wts("register AV, all sessions", WTSRegisterSessionNotification(av, NOTIFY_FOR_ALL_SESSIONS));
    SetLastError(0);
    wts("register AV, flags 2", WTSRegisterSessionNotification(av, 2));
    SetLastError(0);
    wts("register a window that is none", WTSRegisterSessionNotification((HWND)(UINT_PTR)0x12345, NOTIFY_FOR_THIS_SESSION));
    SetLastError(0);
    wts("register no window", WTSRegisterSessionNotification(NULL, NOTIFY_FOR_THIS_SESSION));
    SetLastError(0);
    wts("register BH, another process's", WTSRegisterSessionNotification(FindWindowA("tell2438", "BH"), NOTIFY_FOR_THIS_SESSION));
    SetLastError(0);
    wts("register AM", WTSRegisterSessionNotification(am, NOTIFY_FOR_THIS_SESSION));
    for (int i = 0; i < 4; i++) {
        SetLastError(0);
        wts("unregister AV", WTSUnRegisterSessionNotification(av));
    }
    SetLastError(0);
    wts("unregister a window that is none", WTSUnRegisterSessionNotification((HWND)(UINT_PTR)0x12345));
    SetLastError(0);
    wts("register AV, this session", WTSRegisterSessionNotification(av, NOTIFY_FOR_THIS_SESSION));
    say("## the session locked\n");
    SetLastError(0);
    answer("LockWorkStation", LockWorkStation());
    pump(5000);
    say("== after the lock: foreground %s\n", wn(GetForegroundWindow()));
}

static DWORD WINAPI second_thread_of_b(void *ready) {
    window("BT", WS_OVERLAPPED, NULL);
    SetEvent((HANDLE)ready);
    MSG m;
    while (GetMessageA(&m, NULL, 0, 0) > 0)
        DispatchMessageA(&m);
    return 0;
}

static int child(void) {
    who = 'B';
    bv = window("BV", WS_OVERLAPPEDWINDOW | WS_VISIBLE, NULL);
    window("BH", WS_OVERLAPPEDWINDOW, NULL);
    window("BO", WS_POPUP, bv);
    window("BD", WS_OVERLAPPED | WS_DISABLED, NULL);
    window("BM", 0, HWND_MESSAGE);
    window("BC", WS_CHILD | WS_VISIBLE, bv);
    SetLastError(0);
    BOOL ok = WTSRegisterSessionNotification(bv, NOTIFY_FOR_THIS_SESSION);
    say("B registers BV for the session's changes: %d err %lu\n", ok, ok ? 0 : GetLastError());
    HANDLE ready = CreateEventA(NULL, TRUE, FALSE, NULL);
    CloseHandle(CreateThread(NULL, 0, second_thread_of_b, ready, 0, NULL));
    WaitForSingleObject(ready, 10000);
    SetEvent(OpenEventA(EVENT_ALL_ACCESS, FALSE, "tell2438-started"));
    MSG m;
    while (GetMessageA(&m, NULL, 0, 0) > 0)
        DispatchMessageA(&m);
    return 0;
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(280000);
    printf("== watchdog: still running after 280 s\n");
    fflush(stdout);
    ExitProcess(3);
}

int main(int argc, char **argv) {
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "tell2438";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    R = RegisterWindowMessageA("tell2438");
    if (argc == 2 && !strcmp(argv[1], "child"))
        return child();
    char exe[MAX_PATH], command[MAX_PATH + 16];
    GetModuleFileNameA(NULL, exe, MAX_PATH);
    av = window("AV", WS_OVERLAPPEDWINDOW | WS_VISIBLE, NULL);
    am = window("AM", 0, HWND_MESSAGE);
    HANDLE started = CreateEventA(NULL, TRUE, FALSE, "tell2438-started");
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    snprintf(command, sizeof command, "\"%s\" child", exe);
    if (!CreateProcessA(exe, command, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        say("== no child: %lu\n", GetLastError());
        return 1;
    }
    if (WaitForSingleObject(started, 15000) != WAIT_OBJECT_0)
        say("== B did not start\n");
    bv = FindWindowA("tell2438", "BV");
    pump(500);
    say("== pointer size %d, B's window found %d\n", (int)sizeof(void *), bv != NULL);
    colours();
    broadcasts();
    times();
    devices();
    sessions();
    TerminateProcess(pi.hProcess, 0);
    return 0;
}
