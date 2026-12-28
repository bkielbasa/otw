// Which processes a Ctrl event reaches and how they end (#2404), and what
// NtCreateNamedPipeFile answers for an instance a pipe has no room for
// (#2405):
//
//   ctrl2404 pgid      the process group id a process finds in its process
//                      parameters (where: found by a child made with
//                      CREATE_NEW_PROCESS_GROUP looking for its own id):
//                      a process in a new console, its children made with
//                      no flags, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS,
//                      CREATE_NEW_CONSOLE and CREATE_NO_WINDOW, and a child
//                      of a group's leader
//   ctrl2404 grp       GenerateConsoleCtrlEvent(Ctrl+C or Ctrl+Break) to
//                      group 0, to the child's id and to the group the
//                      sender itself is in (its process parameters'), the
//                      child a console or a GUI program made with each of
//                      those flags that left the Ctrl+C handling alone,
//                      turned it on or set a handler: the answer, how the
//                      child ended and what the sender's handler saw
//   ctrl2404 lead      the same, the sender made with
//                      CREATE_NEW_PROCESS_GROUP (it leads the group it is in)
//   ctrl2404 nocon     a sender without a console (DETACHED_PROCESS, after
//                      FreeConsole) and one that attached to its parent's
//   ctrl2404 close     a console that closes (WM_CLOSE to its window, and
//                      ClosePseudoConsole) with a program in it that has no
//                      handler, one that returns TRUE and one that returns
//                      FALSE: the exit code and whether the handler ran
//   ctrl2404 ntpipe    NtCreateNamedPipeFile of an instance past the pipe's
//                      count, with another access, type or count, and of a
//                      first instance with a count of 0, -1, 255, 256, 1000
//
// A child is a copy of the probe (`ctrl2404-ARCH.exe`, or the same source
// linked as a GUI program, `ctrl2404-ARCHg.exe`). It ends by itself with
// 7, +0x10 for each Ctrl+C a handler of it saw, +0x40 for each
// Ctrl+Break, +0x200 when a handler ran on its main thread. A watchdog
// ends a section that stalls (exit 3). Each line: `SECTION case: values`.
//
//   cl /nologo /W3 /MT ctrl2404.c
//   cl /nologo /W3 /MT ctrl2404.c /Fectrl2404g.exe /link /SUBSYSTEM:WINDOWS /ENTRY:mainCRTStartup
#include <windows.h>
#include <winternl.h>
#include <tlhelp32.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#pragma comment(lib, "user32.lib")

static DWORD watchdog_ms = 60000;

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(watchdog_ms);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

static char self[400], self_gui[400];
// Where the process parameters keep the process group id.
static DWORD pgid_at;
static volatile LONG seen[2];
static volatile LONG on_main;
static DWORD main_thread;
// The events a child's handlers set for each Ctrl event they get:
// `BASE-cN`.
static char saw_base[100];

static DWORD my_group(void) {
    BYTE *params = (BYTE *)NtCurrentTeb()->ProcessEnvironmentBlock->ProcessParameters;
    return pgid_at ? *(DWORD *)(params + pgid_at) : 0xFFFFFFFF;
}

static void note(DWORD event) {
    if (event < 2)
        InterlockedIncrement(&seen[event]);
    if (GetCurrentThreadId() == main_thread)
        InterlockedExchange(&on_main, 1);
    if (event < 8 && saw_base[0]) {
        char name[140];
        HANDLE e;
        sprintf(name, "%s-c%lu", saw_base, event);
        e = OpenEventA(EVENT_MODIFY_STATE, FALSE, name);
        if (e) {
            SetEvent(e);
            CloseHandle(e);
        }
    }
}

static BOOL WINAPI take_handler(DWORD event) {
    note(event);
    return TRUE;
}

static BOOL WINAPI pass_handler(DWORD event) {
    note(event);
    return FALSE;
}

static int own_code(void) {
    return 7 + 0x10 * seen[0] + 0x40 * seen[1] + (on_main ? 0x200 : 0);
}

static const struct {
    DWORD flags;
    const char *label;
} FLAGS[6] = {{0, "no flags"}, {CREATE_NEW_PROCESS_GROUP, "new group"}, {DETACHED_PROCESS, "detached"}, {CREATE_NEW_CONSOLE, "new console"}, {CREATE_NO_WINDOW, "no window"}, {0, "of a group's leader"}};

static const char *relation(DWORD group, DWORD parent, DWORD parent_group) {
    if (group == 0)
        return "0";
    if (group == GetCurrentProcessId())
        return "its own id";
    if (group == parent)
        return "its parent's id";
    if (group == parent_group)
        return "its parent's group";
    return "another";
}

// A copy of the probe: `child MODE READY EXTRA`, told where the group id
// is and its parent's id and group. NULL when it did not start.
static HANDLE start(const char *exe, char mode, const char *ready_name, DWORD extra, DWORD flags, DWORD *pid) {
    char cmd[900];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    sprintf(cmd, "\"%s\" child %c %s %lu %lu %lu %lu", exe, mode, ready_name, pgid_at, GetCurrentProcessId(), my_group(), extra);
    fflush(stdout);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, flags, NULL, NULL, &si, &pi)) {
        printf("child not started, error %lu\n", GetLastError());
        return NULL;
    }
    CloseHandle(pi.hThread);
    if (pid)
        *pid = pi.dwProcessId;
    return pi.hProcess;
}

static DWORD ended(HANDLE process, DWORD wait_ms) {
    DWORD code = 0xAAAA;
    if (!process)
        return 0xBBBB;
    if (WaitForSingleObject(process, wait_ms) == WAIT_OBJECT_0)
        GetExitCodeProcess(process, &code);
    else
        TerminateProcess(process, 99);
    CloseHandle(process);
    return code;
}

static void send_event(const char *who, const char *what, DWORD event, DWORD group) {
    BOOL ok;
    DWORD error;
    SetLastError(0xDEAD);
    ok = GenerateConsoleCtrlEvent(event, group);
    error = GetLastError();
    printf("nocon %s, %s: %d error %lu\n", who, what, ok, error);
    fflush(stdout);
}

// `ctrl2404 child MODE READY OFFSET PARENT PARENT_GROUP EXTRA`.
//   d: leaves the Ctrl+C handling alone; e: SetConsoleCtrlHandler(NULL,
//   FALSE); i: (NULL, TRUE); h: a handler that returns TRUE; f: one that
//   returns FALSE (EXTRA: how long it lives, ms; 0: 700)
//   p: prints its group (EXTRA: which label); q: the same, then a child
//   of its own that prints its group
//   s: sends Ctrl events as it is; r: after FreeConsole; a: after
//   FreeConsole and AttachConsole of its parent
//   x, y, z: no handler, one returning TRUE, one returning FALSE; then
//   WM_CLOSE to its console's window
//   n: ends at once with its offset of its own id (0: not found)
static int child(int argc, char **argv) {
    char mode = argv[2][0];
    const char *ready_name = argv[3];
    HANDLE ready = OpenEventA(EVENT_MODIFY_STATE, FALSE, ready_name);
    DWORD parent, parent_group, extra;
    pgid_at = strtoul(argv[4], NULL, 10);
    parent = strtoul(argv[5], NULL, 10);
    parent_group = strtoul(argv[6], NULL, 10);
    extra = argc > 7 ? strtoul(argv[7], NULL, 10) : 0;
    main_thread = GetCurrentThreadId();
    strcpy(saw_base, ready_name);
    if (mode == 'n') {
        BYTE *params = (BYTE *)NtCurrentTeb()->ProcessEnvironmentBlock->ProcessParameters;
        DWORD at;
        for (at = 0x100; at < 0x480; at += 4)
            if (*(DWORD *)(params + at) == GetCurrentProcessId())
                return (int)at;
        return 0;
    }
    if (!ready)
        return 90;
    switch (mode) {
    case 'e':
        SetConsoleCtrlHandler(NULL, FALSE);
        break;
    case 'i':
        SetConsoleCtrlHandler(NULL, TRUE);
        break;
    case 'h':
    case 'y':
    case 's':
    case 'r':
    case 'a':
        SetConsoleCtrlHandler(take_handler, TRUE);
        break;
    case 'f':
    case 'z':
        SetConsoleCtrlHandler(pass_handler, TRUE);
        break;
    }
    if (mode == 'p' || mode == 'q') {
        printf("pgid a child %s: its group is %s, it has a console %d\n", FLAGS[extra < 6 ? extra : 0].label, relation(my_group(), parent, parent_group), GetConsoleCP() != 0);
        fflush(stdout);
        if (mode == 'q') {
            // Its child signals the event.
            HANDLE grandchild = start(self, 'p', ready_name, 5, 0, NULL);
            ended(grandchild, 5000);
            return 7;
        }
        SetEvent(ready);
        return 7;
    }
    if (mode == 's' || mode == 'r' || mode == 'a') {
        const char *who = mode == 's' ? "a detached sender" : mode == 'r' ? "a sender after FreeConsole" : "a sender that attached to its parent's console";
        if (mode != 's')
            printf("nocon %s, FreeConsole: %d\n", who, FreeConsole());
        if (mode == 'a') {
            BOOL ok;
            SetLastError(0xDEAD);
            ok = AttachConsole(parent);
            printf("nocon %s, AttachConsole: %d error %lu\n", who, ok, GetLastError());
            SetConsoleCtrlHandler(take_handler, TRUE);
        }
        printf("nocon %s: it has a console %d, its group is %s\n", who, GetConsoleCP() != 0, relation(my_group(), parent, parent_group));
        SetEvent(ready);
        Sleep(200);
        send_event(who,"Ctrl+C to group 0", CTRL_C_EVENT, 0);
        send_event(who,"Ctrl+Break to group 0", CTRL_BREAK_EVENT, 0);
        send_event(who,"Ctrl+Break to its group", CTRL_BREAK_EVENT, my_group());
        send_event(who,"Ctrl+Break to its parent's id", CTRL_BREAK_EVENT, parent);
        Sleep(500);
        printf("nocon %s: it saw C %ld Break %ld\n", who, seen[0], seen[1]);
        fflush(stdout);
        return 7;
    }
    SetEvent(ready);
    if (mode == 'x' || mode == 'y' || mode == 'z') {
        HWND window = GetConsoleWindow();
        if (!window)
            return 91;
        Sleep(200);
        PostMessageA(window, WM_CLOSE, 0, 0);
        Sleep(4000);
        return own_code();
    }
    Sleep(extra ? extra : 700);
    return own_code();
}

// ── pgid ──

static void ancestors(void) {
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    DWORD at = GetCurrentProcessId(), group = my_group();
    int depth, found = -1;
    printf("pgid raw: the host's ancestors:");
    for (depth = 0; depth < 12 && snap != INVALID_HANDLE_VALUE; depth++) {
        PROCESSENTRY32 entry;
        BOOL more, here = FALSE;
        entry.dwSize = sizeof entry;
        for (more = Process32First(snap, &entry); more; more = Process32Next(snap, &entry))
            if (entry.th32ProcessID == at) {
                here = TRUE;
                break;
            }
        if (!here)
            break;
        if (at == group)
            found = depth;
        printf(" %s", entry.szExeFile);
        at = entry.th32ParentProcessID;
    }
    printf("\npgid raw: the host's group is its ancestor number %d\n", found);
}

static void host_pgid(const char *ready_name, HANDLE ready, DWORD parent, DWORD parent_group) {
    int i;
    printf("pgid the group id is at %lX of the process parameters\n", pgid_at);
    printf("pgid a process in a new console: its group is %s\n", relation(my_group(), parent, parent_group));
    ancestors();
    for (i = 0; i < 5; i++) {
        HANDLE process;
        ResetEvent(ready);
        process = start(self, i == 1 ? 'q' : 'p', ready_name, (DWORD)i, FLAGS[i].flags, NULL);
        if (WaitForSingleObject(ready, 8000) != WAIT_OBJECT_0)
            printf("pgid: the child %s is not ready\n", FLAGS[i].label);
        ended(process, 8000);
    }
}

// ── grp, lead ──

static void grp_case(const char *section, const char *ready_name, HANDLE ready, int gui, int flags, char mode, DWORD event, int target) {
    static const char *targets[3] = {"0", "the child", "the sender's"};
    DWORD pid = 0, error, to, code;
    BOOL ok;
    HANDLE process;
    ResetEvent(ready);
    process = start(gui ? self_gui : self, mode, ready_name, 0, FLAGS[flags].flags, &pid);
    if (WaitForSingleObject(ready, 8000) != WAIT_OBJECT_0)
        printf("%s: the child is not ready\n", section);
    Sleep(80);
    seen[0] = seen[1] = 0;
    to = target == 0 ? 0 : target == 1 ? pid : my_group();
    SetLastError(0xDEAD);
    ok = GenerateConsoleCtrlEvent(event, to);
    error = GetLastError();
    code = ended(process, 5000);
    Sleep(50);
    printf("%s %s child, %s, mode %c, %s to group %s: %d error %lu, child ended %lX, sender saw C %ld Break %ld\n", section, gui ? "gui" : "con", FLAGS[flags].label, mode, event == CTRL_C_EVENT ? "Ctrl+C" : "Ctrl+Break",
           targets[target], ok, error, code, seen[0], seen[1]);
    fflush(stdout);
}

static void host_grp(const char *section, const char *ready_name, HANDLE ready, DWORD parent, DWORD parent_group) {
    static const char modes[3] = {'e', 'h', 'd'};
    int gui, flags, m, target;
    DWORD event;
    // A group's leader starts with Ctrl+C ignored; its children would too.
    SetConsoleCtrlHandler(NULL, FALSE);
    SetConsoleCtrlHandler(take_handler, TRUE);
    printf("%s the sender: its group is %s\n", section, relation(my_group(), parent, parent_group));
    for (gui = 0; gui < 2; gui++)
        for (flags = 0; flags < (gui ? 3 : 5); flags++)
            for (m = 0; m < (gui ? 2 : 3); m++)
                for (event = 0; event < 2; event++)
                    for (target = 0; target < 3; target++)
                        grp_case(section, ready_name, ready, gui, flags, modes[m], event, target);
}

// ── nocon ──

static void host_nocon(const char *ready_name, HANDLE ready) {
    static const char modes[3] = {'s', 'r', 'a'};
    static const char *who[3] = {"a detached sender", "a sender after FreeConsole", "a sender that attached to its parent's console"};
    int i;
    SetConsoleCtrlHandler(take_handler, TRUE);
    for (i = 0; i < 3; i++) {
        HANDLE process;
        DWORD code;
        seen[0] = seen[1] = 0;
        ResetEvent(ready);
        process = start(self, modes[i], ready_name, 0, i == 0 ? DETACHED_PROCESS : 0, NULL);
        if (WaitForSingleObject(ready, 8000) != WAIT_OBJECT_0)
            printf("nocon: %s is not ready\n", who[i]);
        code = ended(process, 8000);
        Sleep(100);
        printf("nocon %s: it ended %lX, its parent saw C %ld Break %ld\n", who[i], code, seen[0], seen[1]);
        fflush(stdout);
    }
}

// ── close ──

static HANDLE saw[8];

static void saw_make(const char *base) {
    int i;
    for (i = 0; i < 8; i++) {
        char name[140];
        sprintf(name, "%s-c%d", base, i);
        saw[i] = CreateEventA(NULL, TRUE, FALSE, name);
    }
}

// What the child's handlers saw since the last time, as a list of the
// events' numbers.
static const char *saw_take(void) {
    static char text[40];
    int i;
    text[0] = 0;
    for (i = 0; i < 8; i++)
        if (WaitForSingleObject(saw[i], 0) == WAIT_OBJECT_0) {
            sprintf(text + strlen(text), "%s%d", text[0] ? "," : "", i);
            ResetEvent(saw[i]);
        }
    return text[0] ? text : "nothing";
}

static DWORD WINAPI drain(void *pipe) {
    char buffer[512];
    DWORD got;
    while (ReadFile((HANDLE)pipe, buffer, sizeof buffer, &got, NULL) && got)
        ;
    return 0;
}

typedef void *PCON;
typedef HRESULT(WINAPI *create_pcon_fn)(COORD, HANDLE, HANDLE, DWORD, PCON *);
typedef void(WINAPI *close_pcon_fn)(PCON);
static close_pcon_fn close_pcon;

static DWORD WINAPI closer(void *pcon) {
    close_pcon((PCON)pcon);
    return 0;
}

static void pcon_case(const char *ready_name, HANDLE ready, char mode) {
    HMODULE kernel32 = GetModuleHandleA("kernel32.dll");
    create_pcon_fn create_pcon = (create_pcon_fn)GetProcAddress(kernel32, "CreatePseudoConsole");
    HANDLE in_read, in_write, out_read, out_write, drainer, closing;
    PCON pcon = NULL;
    COORD size;
    STARTUPINFOEXA six;
    PROCESS_INFORMATION pi;
    SIZE_T bytes = 0;
    char cmd[900];
    DWORD code;
    HRESULT hr;
    close_pcon = (close_pcon_fn)GetProcAddress(kernel32, "ClosePseudoConsole");
    if (!create_pcon || !close_pcon) {
        printf("close: no pseudoconsoles here\n");
        return;
    }
    size.X = 80;
    size.Y = 25;
    CreatePipe(&in_read, &in_write, NULL, 0);
    CreatePipe(&out_read, &out_write, NULL, 0);
    hr = create_pcon(size, in_read, out_write, 0, &pcon);
    if (hr < 0) {
        printf("close: CreatePseudoConsole %08lX\n", hr);
        return;
    }
    drainer = CreateThread(NULL, 0, drain, out_read, 0, NULL);
    memset(&six, 0, sizeof six);
    six.StartupInfo.cb = sizeof six;
    InitializeProcThreadAttributeList(NULL, 1, 0, &bytes);
    six.lpAttributeList = (LPPROC_THREAD_ATTRIBUTE_LIST)malloc(bytes);
    InitializeProcThreadAttributeList(six.lpAttributeList, 1, 0, &bytes);
    // PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE
    UpdateProcThreadAttribute(six.lpAttributeList, 0, 0x00020016, pcon, sizeof pcon, NULL, NULL);
    sprintf(cmd, "\"%s\" child %c %s %lu %lu %lu 5000", self, mode, ready_name, pgid_at, GetCurrentProcessId(), my_group());
    ResetEvent(ready);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, FALSE, EXTENDED_STARTUPINFO_PRESENT, NULL, NULL, &six.StartupInfo, &pi)) {
        printf("close: child not started, error %lu\n", GetLastError());
        return;
    }
    CloseHandle(pi.hThread);
    if (WaitForSingleObject(ready, 8000) != WAIT_OBJECT_0)
        printf("close: the child is not ready\n");
    Sleep(200);
    saw_take();
    closing = CreateThread(NULL, 0, closer, pcon, 0, NULL);
    code = ended(pi.hProcess, 4000);
    printf("close a program in a pseudoconsole, mode %c, ClosePseudoConsole: it ended %lX, its handler saw %s\n", mode, code, saw_take());
    fflush(stdout);
    WaitForSingleObject(closing, 20000);
    CloseHandle(in_write);
    CloseHandle(in_read);
    CloseHandle(out_write);
    WaitForSingleObject(drainer, 2000);
    CloseHandle(out_read);
}

static void section_close(void) {
    static const char window_modes[3] = {'x', 'y', 'z'};
    static const char pcon_modes[3] = {'d', 'h', 'f'};
    char ready_name[64];
    HANDLE ready;
    int i;
    sprintf(ready_name, "otw-ctrl2404-ready-%lu", GetCurrentProcessId());
    ready = CreateEventA(NULL, TRUE, FALSE, ready_name);
    saw_make(ready_name);
    for (i = 0; i < 3; i++) {
        HANDLE process;
        DWORD code;
        ResetEvent(ready);
        saw_take();
        process = start(self, window_modes[i], ready_name, 0, CREATE_NEW_CONSOLE, NULL);
        if (WaitForSingleObject(ready, 8000) != WAIT_OBJECT_0)
            printf("close: the child is not ready\n");
        code = ended(process, 12000);
        printf("close a program in a console of its own, mode %c, WM_CLOSE to the console's window: it ended %lX, its handler saw %s\n", window_modes[i], code, saw_take());
        fflush(stdout);
    }
    for (i = 0; i < 3; i++)
        pcon_case(ready_name, ready, pcon_modes[i]);
}

// ── ntpipe ──

typedef LONG(NTAPI *create_pipe_fn)(HANDLE *, ULONG, OBJECT_ATTRIBUTES *, IO_STATUS_BLOCK *, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, LARGE_INTEGER *);
static create_pipe_fn create_pipe;
#define SHARE_RW (FILE_SHARE_READ | FILE_SHARE_WRITE)
#define DISP_OPEN 1
#define DISP_CREATE 2
#define DISP_OPEN_IF 3

static void pipe_names(int number, wchar_t *native, wchar_t *win32) {
    swprintf(native, 100, L"\\??\\pipe\\otw-ctrl2404-%lu-%d", GetCurrentProcessId(), number);
    swprintf(win32, 100, L"\\\\.\\pipe\\otw-ctrl2404-%lu-%d", GetCurrentProcessId(), number);
}

// NtCreateNamedPipeFile of pipe `number`: the handle, NULL when refused.
static HANDLE nt(const char *label, int number, ULONG share, ULONG disposition, ULONG type, ULONG read_mode, ULONG completion, ULONG instances) {
    wchar_t native[100], win32[100];
    UNICODE_STRING name;
    OBJECT_ATTRIBUTES attributes;
    IO_STATUS_BLOCK io, untouched;
    LARGE_INTEGER timeout;
    HANDLE handle = NULL;
    LONG status;
    ULONG access = SYNCHRONIZE | (share & FILE_SHARE_WRITE ? GENERIC_READ : 0) | (share & FILE_SHARE_READ ? GENERIC_WRITE : 0);
    pipe_names(number, native, win32);
    name.Buffer = native;
    name.Length = (USHORT)(wcslen(native) * 2);
    name.MaximumLength = name.Length;
    memset(&attributes, 0, sizeof attributes);
    attributes.Length = sizeof attributes;
    attributes.ObjectName = &name;
    attributes.Attributes = 0x40; // OBJ_CASE_INSENSITIVE
    timeout.QuadPart = -500000;
    memset(&io, 0x5A, sizeof io);
    memset(&untouched, 0x5A, sizeof untouched);
    // FILE_SYNCHRONOUS_IO_NONALERT
    status = create_pipe(&handle, access, &attributes, &io, share, disposition, 0x20, type, read_mode, completion, instances, 1024, 1024, &timeout);
    printf("ntpipe %s: status %08lX", label, status);
    if (io.Information == untouched.Information)
        printf(" information untouched");
    else
        printf(" information %lu", (ULONG)io.Information);
    if (status >= 0 && handle) {
        DWORD flags = 0xAAAA, most = 0xAAAA, count = 0xAAAA;
        GetNamedPipeInfo(handle, &flags, NULL, NULL, &most);
        GetNamedPipeHandleStateA(handle, NULL, &count, NULL, NULL, NULL, 0);
        printf(" flags %lu most %lu instances %lu", flags, most, count);
    } else {
        handle = NULL;
    }
    printf("\n");
    fflush(stdout);
    return handle;
}

// The same, closed at once when made.
static void nt_try(const char *label, int number, ULONG share, ULONG disposition, ULONG type, ULONG read_mode, ULONG completion, ULONG instances) {
    HANDLE handle = nt(label, number, share, disposition, type, read_mode, completion, instances);
    if (handle)
        CloseHandle(handle);
}

static void win_try(const char *label, int number, DWORD open_mode, DWORD instances) {
    wchar_t native[100], win32[100];
    HANDLE handle;
    DWORD error;
    pipe_names(number, native, win32);
    SetLastError(0xDEAD);
    handle = CreateNamedPipeW(win32, open_mode, 0, instances, 1024, 1024, 0, NULL);
    error = GetLastError();
    printf("ntpipe %s: %d error %lu\n", label, handle != INVALID_HANDLE_VALUE, error);
    if (handle != INVALID_HANDLE_VALUE)
        CloseHandle(handle);
}

static void section_ntpipe(void) {
    wchar_t native[100], win32[100];
    HANDLE a, b, client;
    create_pipe = (create_pipe_fn)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtCreateNamedPipeFile");
    if (!create_pipe) {
        printf("ntpipe: no NtCreateNamedPipeFile\n");
        return;
    }
    // A pipe of one instance.
    a = nt("one of 1", 1, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 1);
    nt_try("two of 1, open if", 1, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 1);
    nt_try("two of 1, open", 1, SHARE_RW, DISP_OPEN, 0, 0, 0, 1);
    nt_try("two of 1, create", 1, SHARE_RW, DISP_CREATE, 0, 0, 0, 1);
    nt_try("two of 1 asking for 2", 1, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 2);
    nt_try("two of 1, inbound", 1, FILE_SHARE_WRITE, DISP_OPEN_IF, 0, 0, 0, 1);
    nt_try("two of 1, message type", 1, SHARE_RW, DISP_OPEN_IF, 1, 0, 0, 1);
    win_try("two of 1, CreateNamedPipeW", 1, PIPE_ACCESS_DUPLEX, 1);
    pipe_names(1, native, win32);
    client = CreateFileW(win32, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    printf("ntpipe one of 1 client: %d\n", client != INVALID_HANDLE_VALUE);
    nt_try("two of 1, the first connected", 1, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 1);
    if (client != INVALID_HANDLE_VALUE)
        CloseHandle(client);
    if (a)
        CloseHandle(a);
    nt_try("one of 1 again", 1, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 1);

    // A pipe of two.
    a = nt("one of 2", 2, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 2);
    b = nt("two of 2", 2, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 2);
    nt_try("three of 2, open if", 2, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 2);
    nt_try("three of 2, open", 2, SHARE_RW, DISP_OPEN, 0, 0, 0, 2);
    nt_try("three of 2 asking for 3", 2, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 3);
    nt_try("three of 2, inbound", 2, FILE_SHARE_WRITE, DISP_OPEN_IF, 0, 0, 0, 2);
    if (b)
        CloseHandle(b);
    b = nt("two of 2 again, one closed", 2, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 2);
    nt_try("three of 2 again", 2, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 2);
    if (b)
        CloseHandle(b);
    if (a)
        CloseHandle(a);

    // A second instance that differs from the first (a duplex byte pipe
    // of four).
    a = nt("first, duplex bytes of 4", 3, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 4);
    nt_try("second the same", 3, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 4);
    nt_try("second, open", 3, SHARE_RW, DISP_OPEN, 0, 0, 0, 4);
    nt_try("second, create", 3, SHARE_RW, DISP_CREATE, 0, 0, 0, 4);
    nt_try("second inbound of duplex", 3, FILE_SHARE_WRITE, DISP_OPEN_IF, 0, 0, 0, 4);
    nt_try("second outbound of duplex", 3, FILE_SHARE_READ, DISP_OPEN_IF, 0, 0, 0, 4);
    nt_try("second message type of byte", 3, SHARE_RW, DISP_OPEN_IF, 1, 0, 0, 4);
    nt_try("second message type and read mode of byte", 3, SHARE_RW, DISP_OPEN_IF, 1, 1, 0, 4);
    nt_try("second no wait", 3, SHARE_RW, DISP_OPEN_IF, 0, 0, 1, 4);
    nt_try("second asking for 1", 3, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 1);
    nt_try("second asking for 2", 3, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 2);
    nt_try("second asking for 255", 3, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 255);
    nt_try("second asking for -1", 3, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 0xFFFFFFFF);
    nt_try("second asking for 0", 3, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 0);
    if (a)
        CloseHandle(a);

    a = nt("first, duplex messages of 4", 4, SHARE_RW, DISP_OPEN_IF, 1, 1, 0, 4);
    nt_try("second byte type of message", 4, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 4);
    nt_try("second byte read mode of message", 4, SHARE_RW, DISP_OPEN_IF, 1, 0, 0, 4);
    if (a)
        CloseHandle(a);

    a = nt("first, inbound of 4", 5, FILE_SHARE_WRITE, DISP_OPEN_IF, 0, 0, 0, 4);
    nt_try("second duplex of inbound", 5, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 4);
    nt_try("second outbound of inbound", 5, FILE_SHARE_READ, DISP_OPEN_IF, 0, 0, 0, 4);
    nt_try("second inbound of inbound", 5, FILE_SHARE_WRITE, DISP_OPEN_IF, 0, 0, 0, 4);
    if (a)
        CloseHandle(a);

    // The count of a first instance.
    nt_try("first asking for 0", 6, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 0);
    nt_try("first asking for 255", 7, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 255);
    nt_try("first asking for 256", 8, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 256);
    nt_try("first asking for 1000", 9, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 1000);
    nt_try("first asking for -2", 10, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 0xFFFFFFFE);
    a = nt("first asking for -1", 11, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 0xFFFFFFFF);
    b = nt("second of -1", 11, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 0xFFFFFFFF);
    nt_try("third of -1 asking for 1", 11, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 1);
    win_try("fourth of -1, CreateNamedPipeW of 1", 11, PIPE_ACCESS_DUPLEX, 1);
    if (b)
        CloseHandle(b);
    if (a)
        CloseHandle(a);

    // A pipe CreateNamedPipeW made, of one.
    pipe_names(12, native, win32);
    a = CreateNamedPipeW(win32, PIPE_ACCESS_DUPLEX, 0, 1, 1024, 1024, 0, NULL);
    printf("ntpipe CreateNamedPipeW's one of 1: %d\n", a != INVALID_HANDLE_VALUE);
    nt_try("two of CreateNamedPipeW's 1", 12, SHARE_RW, DISP_OPEN_IF, 0, 0, 0, 1);
    nt_try("two of CreateNamedPipeW's 1, inbound", 12, FILE_SHARE_WRITE, DISP_OPEN_IF, 0, 0, 0, 1);
    if (a != INVALID_HANDLE_VALUE)
        CloseHandle(a);
}

// ── The sections that need a console of their own ──

// `ctrl2404 host SECTION OFFSET PARENT PARENT_GROUP`.
static void host(int argc, char **argv) {
    const char *section = argv[2];
    char ready_name[64];
    HANDLE ready;
    DWORD parent, parent_group;
    if (argc < 6)
        return;
    pgid_at = strtoul(argv[3], NULL, 10);
    parent = strtoul(argv[4], NULL, 10);
    parent_group = strtoul(argv[5], NULL, 10);
    sprintf(ready_name, "otw-ctrl2404-ready-%lu", GetCurrentProcessId());
    ready = CreateEventA(NULL, TRUE, FALSE, ready_name);
    if (!strcmp(section, "pgid"))
        host_pgid(ready_name, ready, parent, parent_group);
    else if (!strcmp(section, "grp") || !strcmp(section, "lead"))
        host_grp(section, ready_name, ready, parent, parent_group);
    else if (!strcmp(section, "nocon"))
        host_nocon(ready_name, ready);
}

// The host of `section`, started in a new console with this process's
// output.
static void in_a_console(const char *section) {
    char cmd[900];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD code = 0xAAAA;
    // Where the group id is: a group's leader looks for its own id.
    pgid_at = ended(start(self, 'n', "none", 0, CREATE_NEW_PROCESS_GROUP, NULL), 8000);
    if (pgid_at < 0x100 || pgid_at >= 0x480) {
        printf("%s: the group id was not found (%lX)\n", section, pgid_at);
        pgid_at = 0;
        return;
    }
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    sprintf(cmd, "\"%s\" host %s %lu %lu %lu", self, section, pgid_at, GetCurrentProcessId(), my_group());
    fflush(stdout);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, CREATE_NEW_CONSOLE | (strcmp(section, "lead") ? 0 : CREATE_NEW_PROCESS_GROUP), NULL, NULL, &si, &pi)) {
        printf("%s: host not started, error %lu\n", section, GetLastError());
        return;
    }
    CloseHandle(pi.hThread);
    if (WaitForSingleObject(pi.hProcess, 560000) != WAIT_OBJECT_0) {
        printf("%s: the host runs on\n", section);
        TerminateProcess(pi.hProcess, 99);
    }
    GetExitCodeProcess(pi.hProcess, &code);
    printf("%s host ended: %lu\n", section, code);
}

int main(int argc, char **argv) {
    const char *section = argc > 1 ? argv[1] : "";
    char *dot;
    GetModuleFileNameA(NULL, self, sizeof self);
    // The GUI build: `NAMEg.exe` next to `NAME.exe` (a GUI child's own
    // children are not asked for).
    strcpy(self_gui, self);
    dot = strrchr(self_gui, '.');
    if (dot)
        strcpy(dot, "g.exe");
    if (!strcmp(section, "child") && argc > 6)
        return child(argc, argv);
    watchdog_ms = 600000;
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    if (!strcmp(section, "host"))
        host(argc, argv);
    else if (!strcmp(section, "pgid") || !strcmp(section, "grp") || !strcmp(section, "lead") || !strcmp(section, "nocon"))
        in_a_console(section);
    else if (!strcmp(section, "close"))
        section_close();
    else if (!strcmp(section, "ntpipe"))
        section_ntpipe();
    else
        printf("ctrl2404 pgid|grp|lead|nocon|close|ntpipe\n");
    fflush(stdout);
    return 0;
}
