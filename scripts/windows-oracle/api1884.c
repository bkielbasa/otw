/* What Windows answers for calls Audacity 4 needs (#1869, #1884, #1853):
 *
 * - pipe-*: GetFileInformationByHandleEx (basic, standard, name,
 *   attribute tag, id) and GetFileInformationByHandle of a named pipe's
 *   ends, an anonymous pipe's ends, an event, a file and no handle; the
 *   name of a server end a child inherited through
 *   PROC_THREAD_ATTRIBUTE_HANDLE_LIST, as Crashpad's handler reads it.
 * - npid-*: GetNamedPipeClientProcessId, GetNamedPipeServerProcessId and
 *   the SessionId pair of either end, before, during and after a client
 *   (in this process and in a child), and of other handles.
 * - ms-*: CreateMailslotA/W, GetMailslotInfo, SetMailslotInfo, ReadFile
 *   and WriteFile of a mailslot and of a handle to write to it.
 * - prio-*: GetPriorityClass of this process, a child, other handles.
 * - tse-*: timeSetEvent / timeKillEvent: periodic and one-shot callbacks,
 *   their arguments and thread, event flags, ids, bad arguments.
 * - rocu-*: RegOpenCurrentUser.
 * - bsd-*: BuildSecurityDescriptorW's self-relative descriptors.
 * - dwm-*: DwmEnableBlurBehindWindow.
 * - bcef-*: BCryptEnumContextFunctions.
 * - wsac-*: WSAConnect.
 * - wcstod-*: _wcstod_l and wcstod.
 *
 * A pid is printed only as its relation to a known one (self, parent,
 * child); a handle as nonzero.
 *
 * cl /nologo /W3 /MT api1884.c
 * `api1884 inherit H` and `api1884 client NAME PID` and `api1884 prio`
 * are the children it starts. `api1884 r2` is round 2 (`r2-*`):
 * SetEntriesInAclW's merge order, audit merges, the pipe-process and
 * mailslot calls of a file, a mailslot's read-only handle, small and
 * other GetFileInformationByHandleEx classes of a pipe, timeSetEvent's
 * other flags, BCryptEnumContextFunctions' other interfaces, wcstod of
 * digits beyond ASCII.
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <aclapi.h>
#include <bcrypt.h>
#include <dwmapi.h>
#include <mmsystem.h>
#include <locale.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "bcrypt.lib")
#pragma comment(lib, "dwmapi.lib")
#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "winmm.lib")
#pragma comment(lib, "ws2_32.lib")

#ifndef NCRYPT_SCHANNEL_INTERFACE
#define NCRYPT_SCHANNEL_INTERFACE 0x00010002
#endif

static DWORD self_pid;
static DWORD parent_pid;
static DWORD child_pid;

static const char *who(DWORD pid)
{
    static char text[32];
    if (pid == self_pid) return "self";
    if (parent_pid && pid == parent_pid) return "parent";
    if (child_pid && pid == child_pid) return "child";
    if (pid == 0) return "0";
    sprintf(text, "other");
    return text;
}

static void hex(const BYTE *b, DWORD n)
{
    DWORD i;
    for (i = 0; i < n; i++) printf("%02x", b[i]);
}

/* ---- pipes: GetFileInformationByHandleEx (#1869) ---- */

static void info_ex(const char *label, HANDLE h)
{
    static const int classes[] = {0, 1, 2, 9, 18};
    int i;
    for (i = 0; i < 5; i++) {
        BYTE buf[1024];
        BOOL r;
        DWORD e;
        memset(buf, 0xcc, sizeof buf);
        SetLastError(0xdead);
        r = GetFileInformationByHandleEx(h, (FILE_INFO_BY_HANDLE_CLASS)classes[i], buf, sizeof buf);
        e = GetLastError();
        printf("pipe-ex %s class=%d ret=%d gle=%lu", label, classes[i], r, r ? 0 : e);
        if (r) {
            if (classes[i] == 0) {
                FILE_BASIC_INFO *b = (FILE_BASIC_INFO *)buf;
                printf(" times=%d,%d,%d,%d attr=0x%lx", b->CreationTime.QuadPart != 0, b->LastAccessTime.QuadPart != 0,
                       b->LastWriteTime.QuadPart != 0, b->ChangeTime.QuadPart != 0, b->FileAttributes);
            } else if (classes[i] == 1) {
                FILE_STANDARD_INFO *s = (FILE_STANDARD_INFO *)buf;
                printf(" alloc=%lld eof=%lld links=%lu delete=%d dir=%d", s->AllocationSize.QuadPart, s->EndOfFile.QuadPart,
                       s->NumberOfLinks, s->DeletePending, s->Directory);
            } else if (classes[i] == 2) {
                FILE_NAME_INFO *n = (FILE_NAME_INFO *)buf;
                printf(" len=%lu name=%.*ls", n->FileNameLength, (int)(n->FileNameLength / 2), n->FileName);
            } else if (classes[i] == 9) {
                FILE_ATTRIBUTE_TAG_INFO *t = (FILE_ATTRIBUTE_TAG_INFO *)buf;
                printf(" attr=0x%lx tag=0x%lx", t->FileAttributes, t->ReparseTag);
            } else {
                FILE_ID_INFO *d = (FILE_ID_INFO *)buf;
                printf(" serial_nonzero=%d id=", d->VolumeSerialNumber != 0);
                hex(d->FileId.Identifier, 16);
            }
        }
        printf("\n");
    }
    {
        /* A name buffer too small for the name. */
        BYTE buf[64];
        BOOL r;
        DWORD e;
        FILE_NAME_INFO *n = (FILE_NAME_INFO *)buf;
        memset(buf, 0xcc, sizeof buf);
        SetLastError(0xdead);
        r = GetFileInformationByHandleEx(h, FileNameInfo, buf, 8);
        e = GetLastError();
        printf("pipe-ex %s name-small ret=%d gle=%lu len=%lu\n", label, r, r ? 0 : e, n->FileNameLength);
    }
    {
        BY_HANDLE_FILE_INFORMATION bi;
        BOOL r;
        DWORD e;
        memset(&bi, 0xcc, sizeof bi);
        SetLastError(0xdead);
        r = GetFileInformationByHandle(h, &bi);
        e = GetLastError();
        printf("pipe-bh %s ret=%d gle=%lu", label, r, r ? 0 : e);
        if (r)
            printf(" attr=0x%lx serial_nonzero=%d size=%lu,%lu links=%lu index=%lu,%lu", bi.dwFileAttributes, bi.dwVolumeSerialNumber != 0,
                   bi.nFileSizeHigh, bi.nFileSizeLow, bi.nNumberOfLinks, bi.nFileIndexHigh, bi.nFileIndexLow);
        printf("\n");
    }
    printf("pipe-type %s %lu\n", label, GetFileType(h));
}

static HANDLE crashpad_pipe(const wchar_t *name, BOOL first)
{
    return CreateNamedPipeW(name, PIPE_ACCESS_DUPLEX | (first ? FILE_FLAG_FIRST_PIPE_INSTANCE : 0),
                            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT, 2, 512, 512, 0, NULL);
}

static BOOL start_child(const char *args, DWORD flags, HANDLE *list, int n, PROCESS_INFORMATION *pi)
{
    char cmd[600], exe[MAX_PATH];
    STARTUPINFOEXA si;
    SIZE_T size = 0;
    BOOL r;
    GetModuleFileNameA(NULL, exe, MAX_PATH);
    sprintf(cmd, "\"%s\" %s", exe, args);
    memset(&si, 0, sizeof si);
    si.StartupInfo.cb = sizeof si;
    if (n) {
        InitializeProcThreadAttributeList(NULL, 1, 0, &size);
        si.lpAttributeList = (LPPROC_THREAD_ATTRIBUTE_LIST)HeapAlloc(GetProcessHeap(), 0, size);
        InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &size);
        UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, list, n * sizeof(HANDLE), NULL, NULL);
        flags |= EXTENDED_STARTUPINFO_PRESENT;
    }
    fflush(stdout);
    r = CreateProcessA(NULL, cmd, NULL, NULL, n != 0, flags, NULL, NULL, &si.StartupInfo, pi);
    if (n) {
        DeleteProcThreadAttributeList(si.lpAttributeList);
        HeapFree(GetProcessHeap(), 0, si.lpAttributeList);
    }
    return r;
}

static void wait_child(PROCESS_INFORMATION *pi)
{
    DWORD code = 0;
    WaitForSingleObject(pi->hProcess, 20000);
    GetExitCodeProcess(pi->hProcess, &code);
    printf("child-exit %lu\n", code);
    CloseHandle(pi->hProcess);
    CloseHandle(pi->hThread);
}

static void pipes(void)
{
    HANDLE server, client, r, w, ev, file, other;
    char path[MAX_PATH], args[64];
    PROCESS_INFORMATION pi;

    server = crashpad_pipe(L"\\\\.\\pipe\\crashpad_1884_ABCDEFGHIJKLMNOP", TRUE);
    printf("pipe-make server ok=%d\n", server != INVALID_HANDLE_VALUE);
    info_ex("server-idle", server);
    client = CreateFileW(L"\\\\.\\pipe\\crashpad_1884_ABCDEFGHIJKLMNOP", GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    printf("pipe-make client ok=%d\n", client != INVALID_HANDLE_VALUE);
    info_ex("server", server);
    info_ex("client", client);
    CreatePipe(&r, &w, NULL, 0);
    info_ex("anon-read", r);
    info_ex("anon-write", w);
    ev = CreateEventW(NULL, TRUE, FALSE, NULL);
    info_ex("event", ev);
    GetTempPathA(MAX_PATH, path);
    strcat(path, "api1884.tmp");
    file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    info_ex("file", file);
    CloseHandle(file);
    DeleteFileA(path);
    info_ex("invalid", INVALID_HANDLE_VALUE);
    info_ex("null", NULL);
    other = CreateNamedPipeW(L"\\\\.\\pipe\\Otw1884.Mixed\\Case", PIPE_ACCESS_INBOUND, PIPE_TYPE_BYTE, 1, 0, 0, 0, NULL);
    info_ex("mixed-case", other);
    CloseHandle(other);

    /* Crashpad's way: a first pipe instance made inheritable with
     * SetHandleInformation, given through the handle list, its number on
     * the command line. */
    other = crashpad_pipe(L"\\\\.\\pipe\\crashpad_1884_inherited", TRUE);
    SetHandleInformation(other, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    sprintf(args, "inherit %llu", (unsigned long long)(ULONG_PTR)other);
    if (start_child(args, 0, &other, 1, &pi)) wait_child(&pi);
    else printf("pipe-child failed gle=%lu\n", GetLastError());
    CloseHandle(other);
    CloseHandle(client);
    CloseHandle(server);
    CloseHandle(r);
    CloseHandle(w);
    CloseHandle(ev);
}

static void child_inherit(const char *value)
{
    HANDLE h = (HANDLE)(ULONG_PTR)_strtoui64(value, NULL, 10);
    info_ex("inherited", h);
}

/* ---- GetNamedPipe*ProcessId / SessionId (#1853) ---- */

static void npid(const char *label, HANDLE h)
{
    ULONG v;
    BOOL r;
    DWORD e, session = 0;
    ProcessIdToSessionId(self_pid, &session);
    v = 0xcccccccc;
    SetLastError(0xdead);
    r = GetNamedPipeClientProcessId(h, &v);
    e = GetLastError();
    printf("npid-cpid %s ret=%d gle=%lu v=%s%s\n", label, r, r ? 0 : e, r ? who(v) : (v == 0xcccccccc ? "untouched" : "written"), "");
    v = 0xcccccccc;
    SetLastError(0xdead);
    r = GetNamedPipeServerProcessId(h, &v);
    e = GetLastError();
    printf("npid-spid %s ret=%d gle=%lu v=%s\n", label, r, r ? 0 : e, r ? who(v) : (v == 0xcccccccc ? "untouched" : "written"));
    v = 0xcccccccc;
    SetLastError(0xdead);
    r = GetNamedPipeClientSessionId(h, &v);
    e = GetLastError();
    printf("npid-csid %s ret=%d gle=%lu v=%s\n", label, r, r ? 0 : e, r ? (v == session ? "own" : "other") : (v == 0xcccccccc ? "untouched" : "written"));
    v = 0xcccccccc;
    SetLastError(0xdead);
    r = GetNamedPipeServerSessionId(h, &v);
    e = GetLastError();
    printf("npid-ssid %s ret=%d gle=%lu v=%s\n", label, r, r ? 0 : e, r ? (v == session ? "own" : "other") : (v == 0xcccccccc ? "untouched" : "written"));
}

static void npids(void)
{
    HANDLE server, client, r, w, ev;
    PROCESS_INFORMATION pi;
    char args[128];
    BOOL ok;

    server = CreateNamedPipeW(L"\\\\.\\pipe\\otw1884-npid", PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 2, 512, 512, 0, NULL);
    npid("server-idle", server);
    client = CreateFileW(L"\\\\.\\pipe\\otw1884-npid", GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    npid("server", server);
    npid("client", client);
    {
        SetLastError(0xdead);
        ok = GetNamedPipeClientProcessId(server, NULL);
        printf("npid-null-out ret=%d gle=%lu\n", ok, ok ? 0 : GetLastError());
    }
    CloseHandle(client);
    npid("server-client-closed", server);
    DisconnectNamedPipe(server);
    npid("server-disconnected", server);
    CloseHandle(server);

    /* A client in a child. */
    server = CreateNamedPipeW(L"\\\\.\\pipe\\otw1884-npid2", PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 1, 512, 512, 0, NULL);
    sprintf(args, "client \\\\.\\pipe\\otw1884-npid2 %lu", self_pid);
    if (start_child(args, 0, NULL, 0, &pi)) {
        child_pid = pi.dwProcessId;
        ConnectNamedPipe(server, NULL);
        npid("server-child", server);
        {
            DWORD n;
            char b[4];
            WriteFile(server, "go", 2, &n, NULL);
            ReadFile(server, b, 4, &n, NULL);
        }
        wait_child(&pi);
        npid("server-child-gone", server);
        child_pid = 0;
    } else {
        printf("npid-child failed gle=%lu\n", GetLastError());
    }
    CloseHandle(server);

    CreatePipe(&r, &w, NULL, 0);
    npid("anon-read", r);
    npid("anon-write", w);
    CloseHandle(r);
    CloseHandle(w);
    ev = CreateEventW(NULL, TRUE, FALSE, NULL);
    npid("event", ev);
    CloseHandle(ev);
    npid("invalid", INVALID_HANDLE_VALUE);
    npid("null", NULL);
}

static void child_client(const char *name, const char *ppid)
{
    HANDLE c;
    char b[4];
    DWORD n;
    parent_pid = strtoul(ppid, NULL, 10);
    c = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    ReadFile(c, b, 2, &n, NULL);
    npid("client-in-child", c);
    WriteFile(c, "ok", 2, &n, NULL);
    CloseHandle(c);
}

/* ---- mailslots (#1853) ---- */

static void ms_info(const char *label, HANDLE h)
{
    DWORD max = 0xcccccccc, next = 0xcccccccc, count = 0xcccccccc, timeout = 0xcccccccc;
    BOOL r;
    DWORD e;
    SetLastError(0xdead);
    r = GetMailslotInfo(h, &max, &next, &count, &timeout);
    e = GetLastError();
    printf("ms-info %s ret=%d gle=%lu max=0x%lx next=0x%lx count=0x%lx timeout=0x%lx\n", label, r, r ? 0 : e, max, next, count, timeout);
}

static void ms_read(const char *label, HANDLE h, DWORD size)
{
    char buf[256];
    DWORD n = 0xcccccccc;
    BOOL r;
    DWORD e, t0 = GetTickCount();
    memset(buf, 0, sizeof buf);
    SetLastError(0xdead);
    r = ReadFile(h, buf, size, &n, NULL);
    e = GetLastError();
    printf("ms-read %s ret=%d gle=%lu n=0x%lx data=%.*s waited=%s\n", label, r, r ? 0 : e, n, (int)(n < 256 ? n : 0), buf,
           GetTickCount() - t0 >= 40 ? "yes" : "no");
}

static void ms_write(const char *label, HANDLE h, const char *text)
{
    DWORD n = 0xcccccccc;
    BOOL r;
    DWORD e;
    SetLastError(0xdead);
    r = WriteFile(h, text, (DWORD)strlen(text), &n, NULL);
    e = GetLastError();
    printf("ms-write %s ret=%d gle=%lu n=0x%lx\n", label, r, r ? 0 : e, n);
}

static void ms_set(const char *label, HANDLE h, DWORD timeout)
{
    BOOL r;
    DWORD e;
    SetLastError(0xdead);
    r = SetMailslotInfo(h, timeout);
    e = GetLastError();
    printf("ms-set %s ret=%d gle=%lu\n", label, r, r ? 0 : e);
}

static void ms_make(const char *label, const wchar_t *name, DWORD max, DWORD timeout, HANDLE *out)
{
    HANDLE h;
    DWORD e;
    SetLastError(0xdead);
    h = CreateMailslotW(name, max, timeout, NULL);
    e = GetLastError();
    printf("ms-make %s ok=%d gle=%lu\n", label, h != INVALID_HANDLE_VALUE, e);
    if (out) *out = h;
    else if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
}

static HANDLE ms_open(const char *label, const wchar_t *name, DWORD access, DWORD share)
{
    HANDLE h;
    DWORD e;
    SetLastError(0xdead);
    h = CreateFileW(name, access, share, NULL, OPEN_EXISTING, 0, NULL);
    e = GetLastError();
    printf("ms-open %s ok=%d gle=%lu\n", label, h != INVALID_HANDLE_VALUE, h != INVALID_HANDLE_VALUE ? 0 : e);
    return h;
}

static void mailslots(void)
{
    HANDLE slot, writer, tiny, ev, a, r, w;
    DWORD e;

    ms_make("w", L"\\\\.\\mailslot\\otw1884", 0, MAILSLOT_WAIT_FOREVER, &slot);
    printf("ms-type slot %lu\n", GetFileType(slot));
    ms_info("fresh", slot);
    ms_make("again", L"\\\\.\\mailslot\\otw1884", 0, 0, NULL);
    ms_make("again-upper", L"\\\\.\\MAILSLOT\\OTW1884", 0, 0, NULL);
    ms_make("no-prefix", L"otw1884", 0, 0, NULL);
    ms_make("pipe-prefix", L"\\\\.\\pipe\\otw1884ms", 0, 0, NULL);
    ms_make("bare-prefix", L"\\\\.\\mailslot\\", 0, 0, NULL);
    ms_make("nested", L"\\\\.\\mailslot\\otw1884\\sub", 0, 0, NULL);
    ms_make("null", NULL, 0, 0, NULL);
    SetLastError(0xdead);
    a = CreateMailslotA("\\\\.\\mailslot\\otw1884a", 16, 0, NULL);
    e = GetLastError();
    printf("ms-make A ok=%d gle=%lu\n", a != INVALID_HANDLE_VALUE, e);
    ms_info("A", a);

    writer = ms_open("writer", L"\\\\.\\mailslot\\otw1884", GENERIC_WRITE, FILE_SHARE_READ);
    printf("ms-type writer %lu\n", GetFileType(writer));
    ms_open("writer-noshare", L"\\\\.\\mailslot\\otw1884", GENERIC_WRITE, 0);
    ms_open("writer-upper", L"\\\\.\\MAILSLOT\\OTW1884", GENERIC_WRITE, FILE_SHARE_READ);
    ms_open("reader", L"\\\\.\\mailslot\\otw1884", GENERIC_READ, FILE_SHARE_READ);
    ms_open("missing", L"\\\\.\\mailslot\\otw1884-none", GENERIC_WRITE, FILE_SHARE_READ);
    ms_open("star", L"\\\\*\\mailslot\\otw1884", GENERIC_WRITE, FILE_SHARE_READ);
    ms_info("writer", writer);
    ms_write("hello", writer, "hello");
    ms_info("one", slot);
    ms_write("ab", writer, "ab");
    ms_write("empty", writer, "");
    ms_info("three", slot);
    ms_read("small", slot, 3);
    ms_info("after-small", slot);
    ms_read("first", slot, 100);
    ms_read("second", slot, 100);
    ms_info("one-left", slot);
    ms_read("third", slot, 100);
    ms_info("empty", slot);
    ms_set("zero", slot, 0);
    ms_info("timeout0", slot);
    ms_read("none-0", slot, 100);
    ms_set("fifty", slot, 50);
    ms_read("none-50", slot, 100);
    ms_set("writer", writer, 0);
    ms_read("writer", writer, 100);
    ms_write("to-slot", slot, "x");
    {
        DWORD avail = 0xcccccccc;
        BOOL ok;
        SetLastError(0xdead);
        ok = PeekNamedPipe(slot, NULL, 0, NULL, &avail, NULL);
        printf("ms-peek slot ret=%d gle=%lu\n", ok, ok ? 0 : GetLastError());
    }
    ms_info("null-outs", slot);
    {
        BOOL ok;
        SetLastError(0xdead);
        ok = GetMailslotInfo(slot, NULL, NULL, NULL, NULL);
        printf("ms-info all-null ret=%d gle=%lu\n", ok, ok ? 0 : GetLastError());
    }

    ms_make("max4", L"\\\\.\\mailslot\\otw1884-small", 4, 0, &tiny);
    {
        HANDLE sw = ms_open("max4-writer", L"\\\\.\\mailslot\\otw1884-small", GENERIC_WRITE, FILE_SHARE_READ);
        ms_write("max4-4", sw, "abcd");
        ms_write("max4-5", sw, "abcde");
        ms_info("max4", tiny);
        CloseHandle(tiny);
        ms_write("after-close", sw, "x");
        CloseHandle(sw);
    }
    ms_open("after-close", L"\\\\.\\mailslot\\otw1884-small", GENERIC_WRITE, FILE_SHARE_READ);

    ev = CreateEventW(NULL, TRUE, FALSE, NULL);
    ms_info("event", ev);
    ms_set("event", ev, 0);
    CreatePipe(&r, &w, NULL, 0);
    ms_info("pipe", r);
    ms_set("pipe", r, 0);
    ms_info("invalid", INVALID_HANDLE_VALUE);
    ms_set("invalid", INVALID_HANDLE_VALUE, 0);
    ms_info("nullh", NULL);
    ms_set("nullh", NULL, 0);
    CloseHandle(ev);
    CloseHandle(r);
    CloseHandle(w);
    CloseHandle(a);
    CloseHandle(writer);
    CloseHandle(slot);
}

/* ---- GetPriorityClass (#1853) ---- */

static void prio(const char *label, HANDLE h)
{
    DWORD v, e;
    SetLastError(0xdead);
    v = GetPriorityClass(h);
    e = GetLastError();
    printf("prio-get %s v=0x%lx gle=%lu\n", label, v, v ? 0 : e);
}

static void priorities(void)
{
    HANDLE ev, q, s;
    PROCESS_INFORMATION pi;
    prio("self", GetCurrentProcess());
    SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    prio("below", GetCurrentProcess());
    SetPriorityClass(GetCurrentProcess(), IDLE_PRIORITY_CLASS);
    prio("idle", GetCurrentProcess());
    if (start_child("prio", 0, NULL, 0, &pi)) wait_child(&pi);
    SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
    prio("high", GetCurrentProcess());
    if (start_child("prio", 0, NULL, 0, &pi)) wait_child(&pi);
    SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    prio("above", GetCurrentProcess());
    SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
    {
        BOOL r;
        SetLastError(0xdead);
        r = SetPriorityClass(GetCurrentProcess(), 0x12345);
        printf("prio-set bad ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
        SetLastError(0xdead);
        r = SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_BEGIN);
        printf("prio-set bgbegin ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
        prio("bg", GetCurrentProcess());
        SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_END);
        prio("bgend", GetCurrentProcess());
    }
    prio("normal", GetCurrentProcess());
    prio("invalid", INVALID_HANDLE_VALUE);
    prio("null", NULL);
    ev = CreateEventW(NULL, TRUE, FALSE, NULL);
    prio("event", ev);
    CloseHandle(ev);
    prio("thread", GetCurrentThread());
    q = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, self_pid);
    prio("limited", q);
    CloseHandle(q);
    s = OpenProcess(SYNCHRONIZE, FALSE, self_pid);
    prio("sync-only", s);
    CloseHandle(s);
    if (start_child("prio", BELOW_NORMAL_PRIORITY_CLASS | CREATE_SUSPENDED, NULL, 0, &pi)) {
        prio("child-below", pi.hProcess);
        ResumeThread(pi.hThread);
        wait_child(&pi);
    }
    if (start_child("prio", IDLE_PRIORITY_CLASS | CREATE_SUSPENDED, NULL, 0, &pi)) {
        prio("child-idle", pi.hProcess);
        TerminateProcess(pi.hProcess, 7);
        prio("child-ended", pi.hProcess);
        wait_child(&pi);
    }
}

/* ---- timeSetEvent (#1884) ---- */

static volatile LONG tse_count;
static volatile DWORD tse_thread, tse_thread2, tse_msg, tse_dw1, tse_dw2, tse_mismatch;
static volatile DWORD_PTR tse_user;
static volatile UINT tse_id_seen;
static volatile UINT tse_kill_ret = 0xcccc;

static void CALLBACK tse_cb(UINT id, UINT msg, DWORD_PTR user, DWORD_PTR dw1, DWORD_PTR dw2)
{
    LONG n = InterlockedIncrement(&tse_count);
    if (n == 1) {
        tse_thread = GetCurrentThreadId();
        tse_id_seen = id;
        tse_msg = msg;
        tse_user = user;
        tse_dw1 = (DWORD)dw1;
        tse_dw2 = (DWORD)dw2;
    } else if (GetCurrentThreadId() != tse_thread) {
        tse_mismatch++;
    }
}

static volatile LONG tse_count2;
static void CALLBACK tse_cb2(UINT id, UINT msg, DWORD_PTR user, DWORD_PTR dw1, DWORD_PTR dw2)
{
    (void)id; (void)msg; (void)user; (void)dw1; (void)dw2;
    if (InterlockedIncrement(&tse_count2) == 1) tse_thread2 = GetCurrentThreadId();
}

static void CALLBACK tse_self_kill(UINT id, UINT msg, DWORD_PTR user, DWORD_PTR dw1, DWORD_PTR dw2)
{
    (void)msg; (void)user; (void)dw1; (void)dw2;
    InterlockedIncrement(&tse_count);
    if (tse_kill_ret == 0xcccc) tse_kill_ret = timeKillEvent(id);
}

static void tse_make(const char *label, UINT delay, UINT res, LPTIMECALLBACK cb, DWORD_PTR user, UINT flags, UINT *out)
{
    UINT id;
    DWORD e;
    SetLastError(0xdead);
    id = timeSetEvent(delay, res, cb, user, flags);
    e = GetLastError();
    printf("tse-make %s nonzero=%d gle=%lu\n", label, id != 0, e);
    if (out) *out = id;
    else if (id) timeKillEvent(id);
}

static void timers(void)
{
    UINT a, b, c, id;
    TIMECAPS caps;
    HANDLE ev;
    MMRESULT m = timeGetDevCaps(&caps, sizeof caps);
    printf("tse-caps ret=%u min=%u max=%u\n", m, caps.wPeriodMin, caps.wPeriodMax);

    tse_count = 0;
    tse_make("periodic", 10, 1, tse_cb, 0x1234, TIME_PERIODIC | TIME_CALLBACK_FUNCTION, &a);
    Sleep(300);
    printf("tse-kill periodic ret=%u\n", timeKillEvent(a));
    {
        LONG n = tse_count;
        Sleep(100);
        printf("tse-periodic count_ge10=%d count_le40=%d after_kill_same=%d thread_other=%d mismatch=%lu id_same=%d msg=%lu user=0x%llx dw1=%lu dw2=%lu\n",
               n >= 10, n <= 40, tse_count == n, tse_thread != GetCurrentThreadId(), tse_mismatch, tse_id_seen == a, tse_msg,
               (unsigned long long)tse_user, tse_dw1, tse_dw2);
    }
    printf("tse-kill again ret=%u\n", timeKillEvent(a));

    tse_count = 0;
    tse_make("oneshot", 20, 0, tse_cb, 7, TIME_ONESHOT, &b);
    Sleep(200);
    printf("tse-oneshot count=%ld\n", tse_count);
    printf("tse-kill oneshot-fired ret=%u\n", timeKillEvent(b));

    tse_count = 0;
    tse_make("oneshot-long", 5000, 0, tse_cb, 7, TIME_ONESHOT, &b);
    printf("tse-kill oneshot-pending ret=%u\n", timeKillEvent(b));
    Sleep(50);
    printf("tse-oneshot-pending count=%ld\n", tse_count);

    /* Ids: one after another, after a kill. */
    tse_make("id1", 1000, 0, tse_cb2, 0, TIME_PERIODIC, &a);
    tse_make("id2", 1000, 0, tse_cb2, 0, TIME_PERIODIC, &b);
    timeKillEvent(a);
    tse_make("id3", 1000, 0, tse_cb2, 0, TIME_PERIODIC, &c);
    printf("tse-ids b-a=%d c-b=%d a_lt_0x10000=%d\n", (int)(b - a), (int)(c - b), a < 0x10000);
    timeKillEvent(b);
    timeKillEvent(c);

    /* Two timers: one callback thread? */
    tse_count = 0;
    tse_count2 = 0;
    tse_thread = 0;
    tse_thread2 = 0;
    tse_make("two-a", 10, 0, tse_cb, 0, TIME_PERIODIC, &a);
    tse_make("two-b", 10, 0, tse_cb2, 0, TIME_PERIODIC, &b);
    Sleep(100);
    timeKillEvent(a);
    timeKillEvent(b);
    printf("tse-two same_thread=%d both=%d\n", tse_thread == tse_thread2, tse_count > 0 && tse_count2 > 0);

    /* Events. */
    ev = CreateEventW(NULL, FALSE, FALSE, NULL);
    tse_make("event-set", 10, 0, (LPTIMECALLBACK)ev, 0, TIME_ONESHOT | TIME_CALLBACK_EVENT_SET, &id);
    printf("tse-event-set wait=%lu\n", WaitForSingleObject(ev, 1000));
    timeKillEvent(id);
    tse_make("event-periodic", 10, 0, (LPTIMECALLBACK)ev, 0, TIME_PERIODIC | TIME_CALLBACK_EVENT_SET, &id);
    printf("tse-event-periodic wait1=%lu wait2=%lu\n", WaitForSingleObject(ev, 1000), WaitForSingleObject(ev, 1000));
    timeKillEvent(id);
    {
        HANDLE manual = CreateEventW(NULL, TRUE, FALSE, NULL);
        tse_make("event-pulse", 10, 0, (LPTIMECALLBACK)manual, 0, TIME_ONESHOT | TIME_CALLBACK_EVENT_PULSE, &id);
        Sleep(100);
        printf("tse-event-pulse after=%lu\n", WaitForSingleObject(manual, 0));
        timeKillEvent(id);
        CloseHandle(manual);
    }
    tse_make("event-bad", 10, 0, (LPTIMECALLBACK)(ULONG_PTR)0x123456, 0, TIME_ONESHOT | TIME_CALLBACK_EVENT_SET, NULL);
    CloseHandle(ev);

    /* Killing itself from its callback; synchronous kill. */
    tse_count = 0;
    tse_kill_ret = 0xcccc;
    tse_make("self-kill", 10, 0, tse_self_kill, 0, TIME_PERIODIC, &id);
    Sleep(150);
    printf("tse-self-kill ret=%u count=%ld\n", tse_kill_ret, tse_count);
    printf("tse-kill after-self ret=%u\n", timeKillEvent(id));
    tse_make("sync", 10, 0, tse_cb2, 0, TIME_PERIODIC | TIME_KILL_SYNCHRONOUS, &id);
    printf("tse-kill sync ret=%u\n", timeKillEvent(id));

    /* Bad arguments. */
    tse_make("delay0", 0, 0, tse_cb2, 0, TIME_ONESHOT, NULL);
    tse_make("delay0-periodic", 0, 0, tse_cb2, 0, TIME_PERIODIC, NULL);
    tse_make("delay-max", caps.wPeriodMax, 0, tse_cb2, 0, TIME_ONESHOT, NULL);
    tse_make("delay-over", caps.wPeriodMax + 1, 0, tse_cb2, 0, TIME_ONESHOT, NULL);
    tse_make("res-big", 10, 100000, tse_cb2, 0, TIME_ONESHOT, NULL);
    tse_make("null-cb", 10, 0, NULL, 0, TIME_ONESHOT, NULL);
    tse_make("flags-junk", 10, 0, tse_cb2, 0, 0x8000, NULL);
    Sleep(100);
    printf("tse-kill zero ret=%u\n", timeKillEvent(0));
    printf("tse-kill junk ret=%u\n", timeKillEvent(0x7fff));
}

/* ---- RegOpenCurrentUser (#1884) ---- */

static void rocu(void)
{
    HKEY k = (HKEY)(ULONG_PTR)0xcccccccc, k2 = NULL, sub = NULL;
    LONG r;
    r = RegOpenCurrentUser(KEY_READ, &k);
    printf("rocu-read ret=%ld hkcu=%d predefined=%d\n", r, k == HKEY_CURRENT_USER, ((ULONG_PTR)k & 0x80000000) != 0);
    printf("rocu-sub ret=%ld\n", RegOpenKeyExW(k, L"Software", 0, KEY_READ, &sub));
    RegCloseKey(sub);
    r = RegOpenCurrentUser(KEY_ALL_ACCESS, &k2);
    printf("rocu-all ret=%ld same=%d\n", r, k2 == k);
    printf("rocu-close ret=%ld\n", RegCloseKey(k));
    printf("rocu-close2 ret=%ld\n", RegCloseKey(k2));
    k = (HKEY)(ULONG_PTR)0xcccccccc;
    r = RegOpenCurrentUser(0, &k);
    printf("rocu-zero ret=%ld hkcu=%d\n", r, k == HKEY_CURRENT_USER);
    if (r == 0) RegCloseKey(k);
    __try {
        r = RegOpenCurrentUser(KEY_READ, NULL);
        printf("rocu-null ret=%ld\n", r);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("rocu-null exception=0x%lx\n", GetExceptionCode());
    }
}

/* ---- BuildSecurityDescriptorW (#1884) ---- */

static void bsd_show(const char *label, DWORD r, ULONG size, PSECURITY_DESCRIPTOR sd)
{
    printf("bsd %s ret=%lu size=%lu", label, r, size);
    if (r == 0 && sd) {
        printf(" valid=%d len=%lu bytes=", IsValidSecurityDescriptor(sd), GetSecurityDescriptorLength(sd));
        hex((BYTE *)sd, size);
    }
    printf("\n");
}

static void bsd(void)
{
    BYTE everyone[SECURITY_MAX_SID_SIZE], admins[SECURITY_MAX_SID_SIZE], system[SECURITY_MAX_SID_SIZE];
    DWORD n;
    ULONG size;
    PSECURITY_DESCRIPTOR sd, sd2;
    EXPLICIT_ACCESS_W ea[2];
    TRUSTEE_W owner, group;
    DWORD r;

    n = sizeof everyone; CreateWellKnownSid(WinWorldSid, NULL, everyone, &n);
    n = sizeof admins; CreateWellKnownSid(WinBuiltinAdministratorsSid, NULL, admins, &n);
    n = sizeof system; CreateWellKnownSid(WinLocalSystemSid, NULL, system, &n);

    size = 0xcccccccc; sd = NULL;
    r = BuildSecurityDescriptorW(NULL, NULL, 0, NULL, 0, NULL, NULL, &size, &sd);
    bsd_show("empty", r, size, sd);
    if (r == 0) LocalFree(sd);

    memset(ea, 0, sizeof ea);
    ea[0].grfAccessPermissions = GENERIC_ALL;
    ea[0].grfAccessMode = SET_ACCESS;
    ea[0].grfInheritance = NO_INHERITANCE;
    ea[0].Trustee.TrusteeForm = TRUSTEE_IS_SID;
    ea[0].Trustee.TrusteeType = TRUSTEE_IS_WELL_KNOWN_GROUP;
    ea[0].Trustee.ptstrName = (LPWSTR)everyone;
    size = 0xcccccccc; sd = NULL;
    r = BuildSecurityDescriptorW(NULL, NULL, 1, ea, 0, NULL, NULL, &size, &sd);
    bsd_show("everyone-all", r, size, sd);

    ea[1] = ea[0];
    ea[1].grfAccessPermissions = GENERIC_READ | 0x1;
    ea[1].grfAccessMode = GRANT_ACCESS;
    ea[1].grfInheritance = CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE;
    ea[1].Trustee.TrusteeType = TRUSTEE_IS_GROUP;
    ea[1].Trustee.ptstrName = (LPWSTR)admins;
    memset(&owner, 0, sizeof owner);
    owner.TrusteeForm = TRUSTEE_IS_SID;
    owner.TrusteeType = TRUSTEE_IS_USER;
    owner.ptstrName = (LPWSTR)system;
    group = owner;
    group.ptstrName = (LPWSTR)admins;
    size = 0xcccccccc; sd2 = NULL;
    r = BuildSecurityDescriptorW(&owner, &group, 2, ea, 0, NULL, NULL, &size, &sd2);
    bsd_show("owner-group-two", r, size, sd2);
    if (r == 0) LocalFree(sd2);

    if (sd) {
        EXPLICIT_ACCESS_W more;
        memset(&more, 0, sizeof more);
        more.grfAccessPermissions = FILE_GENERIC_READ;
        more.grfAccessMode = GRANT_ACCESS;
        more.Trustee.TrusteeForm = TRUSTEE_IS_SID;
        more.Trustee.TrusteeType = TRUSTEE_IS_USER;
        more.Trustee.ptstrName = (LPWSTR)system;
        size = 0xcccccccc; sd2 = NULL;
        r = BuildSecurityDescriptorW(NULL, NULL, 1, &more, 0, NULL, sd, &size, &sd2);
        bsd_show("merge-grant", r, size, sd2);
        if (r == 0) LocalFree(sd2);
        more.grfAccessMode = DENY_ACCESS;
        size = 0xcccccccc; sd2 = NULL;
        r = BuildSecurityDescriptorW(NULL, NULL, 1, &more, 0, NULL, sd, &size, &sd2);
        bsd_show("merge-deny", r, size, sd2);
        if (r == 0) LocalFree(sd2);
        more.grfAccessMode = REVOKE_ACCESS;
        more.Trustee.ptstrName = (LPWSTR)everyone;
        size = 0xcccccccc; sd2 = NULL;
        r = BuildSecurityDescriptorW(NULL, NULL, 1, &more, 0, NULL, sd, &size, &sd2);
        bsd_show("merge-revoke", r, size, sd2);
        if (r == 0) LocalFree(sd2);
        LocalFree(sd);
    }
    /* Audit entries; a bad trustee. */
    memset(ea, 0, sizeof ea);
    ea[0].grfAccessPermissions = GENERIC_WRITE;
    ea[0].grfAccessMode = SET_AUDIT_SUCCESS;
    ea[0].Trustee.TrusteeForm = TRUSTEE_IS_SID;
    ea[0].Trustee.ptstrName = (LPWSTR)everyone;
    size = 0xcccccccc; sd = NULL;
    r = BuildSecurityDescriptorW(NULL, NULL, 0, NULL, 1, ea, NULL, &size, &sd);
    bsd_show("audit", r, size, sd);
    if (r == 0) LocalFree(sd);
    ea[0].grfAccessMode = GRANT_ACCESS;
    ea[0].Trustee.TrusteeForm = TRUSTEE_IS_NAME;
    ea[0].Trustee.ptstrName = L"otw1884-no-such-account";
    size = 0xcccccccc; sd = NULL;
    r = BuildSecurityDescriptorW(NULL, NULL, 1, ea, 0, NULL, NULL, &size, &sd);
    bsd_show("bad-name", r, size, sd);
    if (r == 0) LocalFree(sd);
    ea[0].Trustee.ptstrName = L"Everyone";
    size = 0xcccccccc; sd = NULL;
    r = BuildSecurityDescriptorW(NULL, NULL, 1, ea, 0, NULL, NULL, &size, &sd);
    bsd_show("name-everyone", r, size, sd);
    if (r == 0) LocalFree(sd);
}

/* ---- DwmEnableBlurBehindWindow (#1884) ---- */

static void dwm_one(const char *label, HWND w, DWM_BLURBEHIND *bb)
{
    HRESULT hr = DwmEnableBlurBehindWindow(w, bb);
    printf("dwm %s hr=0x%08lx\n", label, (unsigned long)hr);
}

static void dwm(void)
{
    BOOL on = 2;
    HRESULT hr = DwmIsCompositionEnabled(&on);
    HWND top, child;
    DWM_BLURBEHIND bb;
    HRGN rgn;
    printf("dwm composition hr=0x%08lx on=%d\n", (unsigned long)hr, on);
    top = CreateWindowExW(0, L"STATIC", L"api1884", WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, NULL, NULL, NULL, NULL);
    child = CreateWindowExW(0, L"STATIC", L"c", WS_CHILD, 0, 0, 20, 20, top, NULL, NULL, NULL);
    memset(&bb, 0, sizeof bb);
    bb.dwFlags = DWM_BB_ENABLE;
    bb.fEnable = TRUE;
    dwm_one("hidden-enable", top, &bb);
    ShowWindow(top, SW_SHOWNOACTIVATE);
    dwm_one("shown-enable", top, &bb);
    bb.fEnable = FALSE;
    dwm_one("shown-disable", top, &bb);
    bb.dwFlags = 0;
    dwm_one("flags0", top, &bb);
    bb.dwFlags = DWM_BB_ENABLE | DWM_BB_BLURREGION;
    bb.fEnable = TRUE;
    bb.hRgnBlur = NULL;
    dwm_one("region-null", top, &bb);
    rgn = CreateRectRgn(0, 0, 10, 10);
    bb.hRgnBlur = rgn;
    dwm_one("region", top, &bb);
    bb.dwFlags = DWM_BB_ENABLE | DWM_BB_TRANSITIONONMAXIMIZED;
    bb.fTransitionOnMaximized = TRUE;
    dwm_one("maximized", top, &bb);
    bb.dwFlags = 0x10;
    dwm_one("flags-junk", top, &bb);
    bb.dwFlags = DWM_BB_ENABLE;
    dwm_one("child", child, &bb);
    dwm_one("null-hwnd", NULL, &bb);
    dwm_one("bad-hwnd", (HWND)(ULONG_PTR)0x1234, &bb);
    dwm_one("desktop", GetDesktopWindow(), &bb);
    dwm_one("null-bb", top, NULL);
    DestroyWindow(top);
    DeleteObject(rgn);
}

/* ---- BCryptEnumContextFunctions (#1884) ---- */

static void bcef_one(const char *label, ULONG table, const wchar_t *context, ULONG iface)
{
    ULONG size = 0xcccccccc, i;
    PCRYPT_CONTEXT_FUNCTIONS list = NULL;
    NTSTATUS s = BCryptEnumContextFunctions(table, context, iface, &size, &list);
    printf("bcef %s status=0x%08lx size=%lu", label, (unsigned long)s, size);
    if (s == 0 && list) {
        printf(" count=%lu\n", list->cFunctions);
        for (i = 0; i < list->cFunctions; i++) printf("bcef-name %s %ls\n", label, list->rgpszFunctions[i]);
        BCryptFreeBuffer(list);
    } else {
        printf("\n");
    }
}

static void bcef(void)
{
    BYTE own[4096];
    ULONG size;
    PCRYPT_CONTEXT_FUNCTIONS list;
    NTSTATUS s;
    bcef_one("ssl-schannel", CRYPT_LOCAL, L"SSL", NCRYPT_SCHANNEL_INTERFACE);
    bcef_one("ssl-lower", CRYPT_LOCAL, L"ssl", NCRYPT_SCHANNEL_INTERFACE);
    bcef_one("ssl-cipher", CRYPT_LOCAL, L"SSL", BCRYPT_CIPHER_INTERFACE);
    bcef_one("default-cipher", CRYPT_LOCAL, L"Default", BCRYPT_CIPHER_INTERFACE);
    bcef_one("default-hash", CRYPT_LOCAL, L"Default", BCRYPT_HASH_INTERFACE);
    bcef_one("default-schannel", CRYPT_LOCAL, L"Default", NCRYPT_SCHANNEL_INTERFACE);
    bcef_one("nope", CRYPT_LOCAL, L"Otw1884Nope", NCRYPT_SCHANNEL_INTERFACE);
    bcef_one("domain", CRYPT_DOMAIN, L"SSL", NCRYPT_SCHANNEL_INTERFACE);
    bcef_one("table-junk", 7, L"SSL", NCRYPT_SCHANNEL_INTERFACE);
    bcef_one("iface-junk", CRYPT_LOCAL, L"SSL", 0x777);
    bcef_one("null-context", CRYPT_LOCAL, NULL, NCRYPT_SCHANNEL_INTERFACE);
    /* A buffer of the caller's own: too small, then big enough. */
    list = (PCRYPT_CONTEXT_FUNCTIONS)own;
    size = 8;
    s = BCryptEnumContextFunctions(CRYPT_LOCAL, L"SSL", NCRYPT_SCHANNEL_INTERFACE, &size, &list);
    printf("bcef own-small status=0x%08lx size=%lu same=%d\n", (unsigned long)s, size, list == (PCRYPT_CONTEXT_FUNCTIONS)own);
    list = (PCRYPT_CONTEXT_FUNCTIONS)own;
    size = sizeof own;
    s = BCryptEnumContextFunctions(CRYPT_LOCAL, L"SSL", NCRYPT_SCHANNEL_INTERFACE, &size, &list);
    printf("bcef own-big status=0x%08lx size=%lu same=%d count=%lu first_in_buffer=%d\n", (unsigned long)s, size,
           list == (PCRYPT_CONTEXT_FUNCTIONS)own, s == 0 ? list->cFunctions : 0,
           s == 0 && (BYTE *)list->rgpszFunctions >= own && (BYTE *)list->rgpszFunctions < own + sizeof own);
    s = BCryptEnumContextFunctions(CRYPT_LOCAL, L"SSL", NCRYPT_SCHANNEL_INTERFACE, &size, NULL);
    printf("bcef null-out status=0x%08lx\n", (unsigned long)s);
    s = BCryptEnumContextFunctions(CRYPT_LOCAL, L"SSL", NCRYPT_SCHANNEL_INTERFACE, NULL, &list);
    printf("bcef null-size status=0x%08lx\n", (unsigned long)s);
}

/* ---- WSAConnect (#1884) ---- */

static void wsac(void)
{
    WSADATA wd;
    SOCKET l, s;
    struct sockaddr_in a;
    int len = sizeof a, r;
    WSABUF data;
    char bytes[4] = "abc";
    QOS qos;
    u_long one = 1;

    WSAStartup(MAKEWORD(2, 2), &wd);
    l = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(l, (struct sockaddr *)&a, sizeof a);
    listen(l, 8);
    getsockname(l, (struct sockaddr *)&a, &len);

    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    r = WSAConnect(s, (struct sockaddr *)&a, sizeof a, NULL, NULL, NULL, NULL);
    printf("wsac plain ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    r = WSAConnect(s, (struct sockaddr *)&a, sizeof a, NULL, NULL, NULL, NULL);
    printf("wsac again ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(s);

    data.len = 3;
    data.buf = bytes;
    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    r = WSAConnect(s, (struct sockaddr *)&a, sizeof a, &data, NULL, NULL, NULL);
    printf("wsac callerdata ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(s);

    data.len = 0;
    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    r = WSAConnect(s, (struct sockaddr *)&a, sizeof a, &data, NULL, NULL, NULL);
    printf("wsac callerdata0 ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(s);

    data.len = 16;
    data.buf = bytes;
    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    r = WSAConnect(s, (struct sockaddr *)&a, sizeof a, NULL, &data, NULL, NULL);
    printf("wsac calleedata ret=%d wsa=%d len=%lu\n", r, r ? WSAGetLastError() : 0, data.len);
    closesocket(s);

    memset(&qos, 0, sizeof qos);
    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    r = WSAConnect(s, (struct sockaddr *)&a, sizeof a, NULL, NULL, &qos, NULL);
    printf("wsac qos ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(s);

    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    r = WSAConnect(s, (struct sockaddr *)&a, sizeof a, NULL, NULL, NULL, &qos);
    printf("wsac gqos ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(s);

    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    ioctlsocket(s, FIONBIO, &one);
    r = WSAConnect(s, (struct sockaddr *)&a, sizeof a, NULL, NULL, NULL, NULL);
    printf("wsac nonblocking ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(s);

    closesocket(l);
    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    r = WSAConnect(s, (struct sockaddr *)&a, sizeof a, NULL, NULL, NULL, NULL);
    printf("wsac refused ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(s);

    s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    r = WSAConnect(s, (struct sockaddr *)&a, 4, NULL, NULL, NULL, NULL);
    printf("wsac short ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    r = WSAConnect(s, NULL, sizeof a, NULL, NULL, NULL, NULL);
    printf("wsac null-name ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    closesocket(s);
    r = WSAConnect((SOCKET)0x1234, (struct sockaddr *)&a, sizeof a, NULL, NULL, NULL, NULL);
    printf("wsac not-socket ret=%d wsa=%d\n", r, r ? WSAGetLastError() : 0);
    WSACleanup();
}

/* ---- _wcstod_l (#1884) ---- */

static void wcstods(void)
{
    static const wchar_t *texts[] = {
        L"1.5", L"  -2.5e3x", L"1,5", L"inf", L"-INFINITY", L"nan", L"nan(123)", L"0x1p3", L"0x1.8P-1z",
        L"", L"   ", L"abc", L"+.5", L"5.", L".", L"1e", L"1e+", L"1e400", L"-1e-400", L"4.9e-324",
        L"1.7976931348623157e308", L"123456789012345678901234567890", L"\x0661\x0662", L"\t\n 7", L"1\x00a0", L"0.1",
    };
    _locale_t c = _create_locale(LC_ALL, "C");
    _locale_t de = _create_locale(LC_ALL, "de-DE");
    size_t i;
    printf("wcstod de-locale=%d\n", de != NULL);
    for (i = 0; i < sizeof texts / sizeof texts[0]; i++) {
        wchar_t *end;
        double v;
        int err;
        errno = 0;
        v = _wcstod_l(texts[i], &end, c);
        err = errno;
        printf("wcstod-l-c %u v=%.17g end=%d errno=%d\n", (unsigned)i, v, (int)(end - texts[i]), err);
        if (de) {
            errno = 0;
            v = _wcstod_l(texts[i], &end, de);
            err = errno;
            printf("wcstod-l-de %u v=%.17g end=%d errno=%d\n", (unsigned)i, v, (int)(end - texts[i]), err);
        }
        errno = 0;
        v = _wcstod_l(texts[i], &end, NULL);
        err = errno;
        printf("wcstod-l-null %u v=%.17g end=%d errno=%d\n", (unsigned)i, v, (int)(end - texts[i]), err);
        errno = 0;
        v = wcstod(texts[i], &end);
        err = errno;
        printf("wcstod-plain %u v=%.17g end=%d errno=%d\n", (unsigned)i, v, (int)(end - texts[i]), err);
    }
    {
        double v;
        errno = 0;
        v = _wcstod_l(L"2.25", NULL, c);
        printf("wcstod-l-c null-end v=%.17g errno=%d\n", v, errno);
    }
    _free_locale(c);
    if (de) _free_locale(de);
}

/* ---- `api1884 r2`: what round 1 left open ---- */

static void r2_acl_order(void)
{
    BYTE everyone[SECURITY_MAX_SID_SIZE], system[SECURITY_MAX_SID_SIZE], admins[SECURITY_MAX_SID_SIZE];
    DWORD n, r, i;
    EXPLICIT_ACCESS_W ea[2];
    PACL first = NULL, merged = NULL;
    n = sizeof everyone; CreateWellKnownSid(WinWorldSid, NULL, everyone, &n);
    n = sizeof system; CreateWellKnownSid(WinLocalSystemSid, NULL, system, &n);
    n = sizeof admins; CreateWellKnownSid(WinBuiltinAdministratorsSid, NULL, admins, &n);
    memset(ea, 0, sizeof ea);
    ea[0].grfAccessPermissions = GENERIC_ALL;
    ea[0].grfAccessMode = SET_ACCESS;
    ea[0].Trustee.TrusteeForm = TRUSTEE_IS_SID;
    ea[0].Trustee.ptstrName = (LPWSTR)everyone;
    r = SetEntriesInAclW(1, ea, NULL, &first);
    printf("r2-seia first ret=%lu\n", r);
    ea[0].grfAccessPermissions = FILE_GENERIC_READ;
    ea[0].grfAccessMode = GRANT_ACCESS;
    ea[0].Trustee.ptstrName = (LPWSTR)system;
    ea[1] = ea[0];
    ea[1].grfAccessPermissions = 0x1;
    ea[1].Trustee.ptstrName = (LPWSTR)admins;
    r = SetEntriesInAclW(2, ea, first, &merged);
    printf("r2-seia merge ret=%lu bytes=", r);
    if (r == 0) hex((BYTE *)merged, merged->AclSize);
    printf("\n");
    if (merged) LocalFree(merged);
    /* GRANT to a trustee the old ACL has already. */
    ea[0].grfAccessPermissions = 0x2;
    ea[0].Trustee.ptstrName = (LPWSTR)everyone;
    merged = NULL;
    r = SetEntriesInAclW(1, ea, first, &merged);
    printf("r2-seia grant-same ret=%lu bytes=", r);
    if (r == 0) hex((BYTE *)merged, merged->AclSize);
    printf("\n");
    if (merged) LocalFree(merged);
    for (i = 0; i < 2; i++) {
        PSECURITY_DESCRIPTOR sd = NULL, sd2 = NULL;
        ULONG size = 0;
        EXPLICIT_ACCESS_W audit;
        memset(&audit, 0, sizeof audit);
        audit.grfAccessPermissions = i ? GENERIC_READ : GENERIC_WRITE;
        audit.grfAccessMode = i ? SET_AUDIT_FAILURE : SET_AUDIT_SUCCESS;
        audit.Trustee.TrusteeForm = TRUSTEE_IS_SID;
        audit.Trustee.ptstrName = (LPWSTR)(i ? system : everyone);
        r = BuildSecurityDescriptorW(NULL, NULL, 0, NULL, 1, &audit, NULL, &size, &sd);
        if (r == 0) {
            audit.Trustee.ptstrName = (LPWSTR)admins;
            r = BuildSecurityDescriptorW(NULL, NULL, 0, NULL, 1, &audit, sd, &size, &sd2);
            printf("r2-bsd audit-merge%lu ret=%lu size=%lu bytes=", i, r, size);
            if (r == 0) hex((BYTE *)sd2, size);
            printf("\n");
            if (sd2) LocalFree(sd2);
            LocalFree(sd);
        }
    }
    if (first) LocalFree(first);
}

static void r2_handles(void)
{
    char path[MAX_PATH];
    HANDLE file, slot, reader, server;
    ULONG v;
    DWORD max, next, count, timeout, n;
    BOOL r;
    BYTE buf[64];
    GetTempPathA(MAX_PATH, path);
    strcat(path, "api1884r2.tmp");
    file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE, NULL);
    SetLastError(0xdead);
    r = GetNamedPipeClientProcessId(file, &v);
    printf("r2-file cpid ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
    SetLastError(0xdead);
    r = GetNamedPipeServerSessionId(file, &v);
    printf("r2-file ssid ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
    SetLastError(0xdead);
    r = GetMailslotInfo(file, &max, &next, &count, &timeout);
    printf("r2-file msinfo ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
    SetLastError(0xdead);
    r = SetMailslotInfo(file, 0);
    printf("r2-file msset ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
    SetLastError(0xdead);
    n = GetPriorityClass(file);
    printf("r2-file prio v=0x%lx gle=%lu\n", n, n ? 0 : GetLastError());
    CloseHandle(file);

    slot = CreateMailslotW(L"\\\\.\\mailslot\\otw1884r2", 0, 0, NULL);
    reader = CreateFileW(L"\\\\.\\mailslot\\otw1884r2", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    SetLastError(0xdead);
    r = WriteFile(reader, "abc", 3, &n, NULL);
    printf("r2-ms reader-write ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
    SetLastError(0xdead);
    r = GetMailslotInfo(reader, &max, &next, &count, &timeout);
    printf("r2-ms reader-info ret=%d gle=%lu max=0x%lx next=0x%lx count=0x%lx timeout=0x%lx\n", r, r ? 0 : GetLastError(), max, next, count, timeout);
    SetLastError(0xdead);
    r = GetNamedPipeClientProcessId(slot, &v);
    printf("r2-ms cpid ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
    {
        BYTE info[64];
        SetLastError(0xdead);
        r = GetFileInformationByHandleEx(slot, FileNameInfo, info, sizeof info);
        printf("r2-ms nameinfo ret=%d gle=%lu len=%lu\n", r, r ? 0 : GetLastError(), r ? ((FILE_NAME_INFO *)info)->FileNameLength : 0);
    }
    CloseHandle(reader);
    CloseHandle(slot);

    server = CreateNamedPipeW(L"\\\\.\\pipe\\otw1884r2", PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 1, 100, 200, 0, NULL);
    SetLastError(0xdead);
    r = GetFileInformationByHandleEx(server, FileNameInfo, buf, 2);
    printf("r2-pipe name2 ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
    SetLastError(0xdead);
    r = GetFileInformationByHandleEx(server, FileNameInfo, buf, 4);
    printf("r2-pipe name4 ret=%d gle=%lu len=%lu\n", r, r ? 0 : GetLastError(), *(DWORD *)buf);
    memset(buf, 0, sizeof buf);
    SetLastError(0xdead);
    r = GetFileInformationByHandleEx(server, FileNameInfo, buf, 12);
    printf("r2-pipe name12 ret=%d gle=%lu len=%lu text=%.4ls\n", r, r ? 0 : GetLastError(), *(DWORD *)buf, (wchar_t *)(buf + 4));
    SetLastError(0xdead);
    r = GetFileInformationByHandleEx(server, FileBasicInfo, buf, 8);
    printf("r2-pipe basic8 ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
    SetLastError(0xdead);
    r = GetFileInformationByHandleEx(server, FileStandardInfo, buf, 8);
    printf("r2-pipe standard8 ret=%d gle=%lu\n", r, r ? 0 : GetLastError());
    {
        static const int classes[] = {3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15, 16, 17, 19, 20, 21, 22};
        int i;
        for (i = 0; i < (int)(sizeof classes / sizeof classes[0]); i++) {
            BYTE big[512];
            SetLastError(0xdead);
            r = GetFileInformationByHandleEx(server, (FILE_INFO_BY_HANDLE_CLASS)classes[i], big, sizeof big);
            printf("r2-pipe class=%d ret=%d gle=%lu\n", classes[i], r, r ? 0 : GetLastError());
        }
    }
    {
        HANDLE client = CreateFileW(L"\\\\.\\pipe\\otw1884r2", GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
        FILE_STANDARD_INFO s;
        WriteFile(client, "hello", 5, &n, NULL);
        GetFileInformationByHandleEx(server, FileStandardInfo, &s, sizeof s);
        printf("r2-pipe standard-data alloc=%lld eof=%lld\n", s.AllocationSize.QuadPart, s.EndOfFile.QuadPart);
        GetFileInformationByHandleEx(client, FileStandardInfo, &s, sizeof s);
        printf("r2-pipe standard-data-client alloc=%lld eof=%lld\n", s.AllocationSize.QuadPart, s.EndOfFile.QuadPart);
        CloseHandle(client);
    }
    CloseHandle(server);
}

static void r2_timers(void)
{
    HANDLE ev = CreateEventW(NULL, FALSE, FALSE, NULL);
    UINT id;
    id = timeSetEvent(10, 0, (LPTIMECALLBACK)ev, 0, TIME_ONESHOT | TIME_CALLBACK_EVENT_SET | TIME_CALLBACK_EVENT_PULSE);
    printf("r2-tse both-events nonzero=%d wait=%lu\n", id != 0, id ? WaitForSingleObject(ev, 500) : 0);
    if (id) timeKillEvent(id);
    {
        static const UINT flags[] = {0x2, 0x4, 0x8, 0x40, 0x80, 0x200, 0x101};
        int i;
        for (i = 0; i < 7; i++) {
            id = timeSetEvent(1000, 0, (LPTIMECALLBACK)ev, 0, flags[i] | TIME_CALLBACK_EVENT_SET);
            printf("r2-tse flags=0x%x nonzero=%d\n", flags[i], id != 0);
            if (id) timeKillEvent(id);
        }
    }
    CloseHandle(ev);
}

static void r2_bcrypt(void)
{
    ULONG iface;
    for (iface = 3; iface <= 7; iface++) {
        char label[32];
        sprintf(label, "default-%lu", iface);
        bcef_one(label, CRYPT_LOCAL, L"Default", iface);
    }
    bcef_one("default-keystorage", CRYPT_LOCAL, L"Default", 0x00010001);
    bcef_one("default-schannelsig", CRYPT_LOCAL, L"Default", 0x00010003);
    bcef_one("ssl-keystorage", CRYPT_LOCAL, L"SSL", 0x00010001);
}

static void r2_wcstod(void)
{
    static const wchar_t *texts[] = {
        L"\x0661.\x0665", L"\x06F1\x06F2", L"\x0967\x0968", L"\xFF11\xFF12", L"\x09E7", L"\x0E51", L"\x0130", L"1\x0662" L"3",
        L"-\x0661" L"e\x0662", L"0x\x0661",
    };
    size_t i;
    for (i = 0; i < sizeof texts / sizeof texts[0]; i++) {
        wchar_t *end;
        double v;
        errno = 0;
        v = wcstod(texts[i], &end);
        printf("r2-wcstod %u v=%.17g end=%d errno=%d\n", (unsigned)i, v, (int)(end - texts[i]), errno);
    }
}

int main(int argc, char **argv)
{
    self_pid = GetCurrentProcessId();
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc >= 2 && !strcmp(argv[1], "r2")) {
        r2_acl_order();
        r2_handles();
        r2_timers();
        r2_bcrypt();
        r2_wcstod();
        printf("r2-done\n");
        return 0;
    }
    if (argc >= 3 && !strcmp(argv[1], "inherit")) {
        child_inherit(argv[2]);
        return 0;
    }
    if (argc >= 4 && !strcmp(argv[1], "client")) {
        child_client(argv[2], argv[3]);
        return 0;
    }
    if (argc >= 2 && !strcmp(argv[1], "prio")) {
        prio("in-child", GetCurrentProcess());
        return 0;
    }
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    pipes();
    npids();
    mailslots();
    priorities();
    timers();
    rocu();
    bsd();
    dwm();
    bcef();
    wsac();
    wcstods();
    printf("done\n");
    return 0;
}
