/* What GetProcessId, GetThreadId and GetProcessIdOfThread answer for each
 * kind of handle, and what NtQueryInformationThread answers for
 * ThreadBasicInformation (0), ThreadQuerySetWin32StartAddress (9),
 * ThreadIsIoPending (16) and an unknown class, measured for #1327.
 *
 * The parent starts itself again as a child (`tid1327 child`), suspended,
 * with its standard output a pipe. While the child is suspended the parent
 * asks about the child's process and first-thread handles, the pseudo
 * handles, NULL, a closed handle, a file, an event and handles opened with
 * and without the *_QUERY_LIMITED_INFORMATION right; then it resumes the
 * child, which asks about itself the same way, and prints the child's
 * lines as `child: ...`; then it asks again about the exited child.
 *
 * Ids are printed as names, never as numbers: `self.pid`, `self.tid` (the
 * thread asking), `child.pid`, `child.tid` (PROCESS_INFORMATION's ids, or
 * the child's own when the child prints), `worker.tid` (a thread the
 * asker made), `0`, else `other`. The child's first line gives its ids as
 * numbers; the parent compares them with PROCESS_INFORMATION and prints
 * the answer instead. Each call is `ret NAME` then `err N` (GetLastError,
 * set to 0 before). An NtQueryInformationThread line gives the status,
 * the returned length (`-` when the pointer is NULL, `unset` when not
 * written), `untouched` when no byte of the buffer was written, else the
 * fields as names.
 *
 * cl /nologo /W3 tid1327.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

typedef LONG NTSTATUS_;
typedef NTSTATUS_ (NTAPI *query_thread_fn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
typedef NTSTATUS_ (NTAPI *query_process_fn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
typedef DWORD (WINAPI *pid_of_thread_fn)(HANDLE);

typedef struct {
    LONG ExitStatus;
    PVOID TebBaseAddress;
    HANDLE UniqueProcess;
    HANDLE UniqueThread;
    ULONG_PTR AffinityMask;
    LONG Priority;
    LONG BasePriority;
} TBI;

typedef struct {
    LONG ExitStatus;
    PVOID PebBaseAddress;
    ULONG_PTR AffinityMask;
    LONG BasePriority;
    ULONG_PTR UniqueProcessId;
    ULONG_PTR InheritedFromUniqueProcessId;
} PBI;

static query_thread_fn query_thread;
static query_process_fn query_process;
static pid_of_thread_fn pid_of_thread;
static DWORD child_pid, child_tid, worker_tid;
static ULONG_PTR exe_entry, worker_entry;

static const char *name(ULONG_PTR v) {
    if (v == 0) return "0";
    if (v == GetCurrentProcessId()) return "self.pid";
    if (v == GetCurrentThreadId()) return "self.tid";
    if (child_pid && v == child_pid) return "child.pid";
    if (child_tid && v == child_tid) return "child.tid";
    if (worker_tid && v == worker_tid) return "worker.tid";
    return "other";
}

static const char *address(ULONG_PTR v) {
    if (v == 0) return "0";
    if (v == exe_entry) return "exe.entry";
    if (v == worker_entry) return "worker.entry";
    return "other";
}

static void ids(const char *what, HANDLE h) {
    DWORD r;
    printf("%s:", what);
    SetLastError(0);
    r = GetProcessId(h);
    printf(" GetProcessId ret %s err %lu;", name(r), GetLastError());
    SetLastError(0);
    r = GetThreadId(h);
    printf(" GetThreadId ret %s err %lu;", name(r), GetLastError());
    SetLastError(0);
    r = pid_of_thread(h);
    printf(" GetProcessIdOfThread ret %s err %lu\n", name(r), GetLastError());
}

static int untouched(const unsigned char *b, ULONG n) {
    ULONG i;
    for (i = 0; i < n; i++)
        if (b[i] != 0xCC) return 0;
    return 1;
}

/* One NtQueryInformationThread call: class, buffer length, a NULL return
 * length when `no_len`. */
static void query(const char *what, HANDLE h, ULONG cls, ULONG len, int no_len) {
    union { TBI basic; unsigned char raw[64]; } buf;
    ULONG ret = 0xDEADBEEF;
    NTSTATUS_ st;
    DWORD_PTR process_mask, system_mask;
    memset(&buf, 0xCC, sizeof buf);
    st = query_thread(h, cls, len ? &buf : NULL, len, no_len ? NULL : &ret);
    printf("%s class %lu len %lu: status 0x%08lX, returned ", what, cls, len, (unsigned long)st);
    if (no_len) printf("-");
    else if (ret == 0xDEADBEEF) printf("unset");
    else printf("%lu", ret);
    if (untouched(buf.raw, sizeof buf.raw)) {
        printf(", untouched\n");
        return;
    }
    if (st < 0) {
        printf(", written\n");
        return;
    }
    if (cls == 0) {
        GetProcessAffinityMask(GetCurrentProcess(), &process_mask, &system_mask);
        printf(", exit 0x%lX, teb %s, client %s %s, affinity %s, priority %ld, base %ld",
               (unsigned long)buf.basic.ExitStatus, buf.basic.TebBaseAddress ? "set" : "0",
               name((ULONG_PTR)buf.basic.UniqueProcess), name((ULONG_PTR)buf.basic.UniqueThread),
               buf.basic.AffinityMask == process_mask ? "process" : buf.basic.AffinityMask == system_mask ? "system" : "other",
               buf.basic.Priority, buf.basic.BasePriority);
        if (len > sizeof(TBI))
            printf(", past end %s", untouched(buf.raw + sizeof(TBI), len - sizeof(TBI)) ? "untouched" : "written");
    } else if (cls == 9) {
        printf(", start %s", address(*(ULONG_PTR *)buf.raw));
        if (len > sizeof(ULONG_PTR))
            printf(", past end %s", untouched(buf.raw + sizeof(ULONG_PTR), len - sizeof(ULONG_PTR)) ? "untouched" : "written");
    } else if (cls == 16) {
        printf(", pending %lu", *(ULONG *)buf.raw);
        if (len > 4)
            printf(", past end %s", untouched(buf.raw + 4, len - 4) ? "untouched" : "written");
    } else {
        printf(", written");
    }
    printf("\n");
}

static void classes(const char *what, HANDLE h) {
    char line[96];
    ULONG basic = sizeof(TBI), ptr = sizeof(ULONG_PTR);
    sprintf(line, "%s basic", what);
    query(line, h, 0, basic, 0);
    query(line, h, 0, basic - 1, 0);
    query(line, h, 0, basic + 8, 0);
    query(line, h, 0, basic, 1);
    query(line, h, 0, 0, 0);
    sprintf(line, "%s start", what);
    query(line, h, 9, ptr, 0);
    query(line, h, 9, ptr - 1, 0);
    query(line, h, 9, ptr * 2, 0);
    sprintf(line, "%s io pending", what);
    query(line, h, 16, 4, 0);
    query(line, h, 16, 3, 0);
    query(line, h, 16, 8, 0);
    sprintf(line, "%s unknown", what);
    query(line, h, 200, 16, 0);
}

static void process_basic(const char *what, HANDLE h) {
    PBI pbi;
    ULONG ret = 0;
    NTSTATUS_ st;
    memset(&pbi, 0, sizeof pbi);
    st = query_process(h, 0, &pbi, sizeof pbi, &ret);
    printf("%s process basic: status 0x%08lX, returned %lu, pid %s, exit 0x%lX\n", what,
           (unsigned long)st, ret, name(pbi.UniqueProcessId), (unsigned long)pbi.ExitStatus);
}

static DWORD WINAPI worker(LPVOID arg) {
    (void)arg;
    return 5;
}

/* What both the parent and the child ask about themselves. */
static void self_section(void) {
    HANDLE h, t;
    DWORD id;
    worker_tid = 0;
    ids("current process", GetCurrentProcess());
    ids("current thread", GetCurrentThread());
    ids("null", NULL);
    h = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentThreadId());
    ids("own thread limited", h);
    query("own thread limited basic", h, 0, sizeof(TBI), 0);
    CloseHandle(h);
    h = OpenThread(SYNCHRONIZE, FALSE, GetCurrentThreadId());
    ids("own thread synchronize", h);
    query("own thread synchronize basic", h, 0, sizeof(TBI), 0);
    CloseHandle(h);
    h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
    ids("own process limited", h);
    CloseHandle(h);
    h = OpenProcess(SYNCHRONIZE, FALSE, GetCurrentProcessId());
    ids("own process synchronize", h);
    CloseHandle(h);
    classes("current thread", GetCurrentThread());
    query("current process basic", GetCurrentProcess(), 0, sizeof(TBI), 0);
    query("null basic", NULL, 0, sizeof(TBI), 0);
    process_basic("current process", GetCurrentProcess());
    t = CreateThread(NULL, 0, worker, NULL, CREATE_SUSPENDED, &id);
    worker_tid = id;
    ids("worker", t);
    query("worker suspended basic", t, 0, sizeof(TBI), 0);
    query("worker suspended start", t, 9, sizeof(ULONG_PTR), 0);
    ResumeThread(t);
    WaitForSingleObject(t, INFINITE);
    ids("worker exited", t);
    query("worker exited basic", t, 0, sizeof(TBI), 0);
    query("worker exited start", t, 9, sizeof(ULONG_PTR), 0);
    CloseHandle(t);
}

static int child(void) {
    printf("%lu %lu\n", GetCurrentProcessId(), GetCurrentThreadId());
    self_section();
    fflush(stdout);
    return 7;
}

int main(int argc, char **argv) {
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)GetModuleHandleW(NULL);
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)((char *)dos + dos->e_lfanew);
    SECURITY_ATTRIBUTES sa = { sizeof sa, NULL, TRUE };
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    HANDLE read_end, write_end, h, closed;
    char cmd[MAX_PATH + 16], path[MAX_PATH], out[65536], *line, *next;
    DWORD got = 0, n;
    unsigned long their_pid = 0, their_tid = 0;

    query_thread = (query_thread_fn)GetProcAddress(ntdll, "NtQueryInformationThread");
    query_process = (query_process_fn)GetProcAddress(ntdll, "NtQueryInformationProcess");
    pid_of_thread = (pid_of_thread_fn)GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "GetProcessIdOfThread");
    exe_entry = (ULONG_PTR)dos + nt->OptionalHeader.AddressOfEntryPoint;
    worker_entry = (ULONG_PTR)worker;
    if (argc > 1 && strcmp(argv[1], "child") == 0)
        return child();

    printf("pointer size %u, basic size %u\n", (unsigned)sizeof(void *), (unsigned)sizeof(TBI));
    self_section();

    CreatePipe(&read_end, &write_end, &sa, sizeof out);
    SetHandleInformation(read_end, HANDLE_FLAG_INHERIT, 0);
    GetModuleFileNameA(NULL, path, MAX_PATH);
    sprintf(cmd, "\"%s\" child", path);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = write_end;
    si.hStdError = write_end;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, CREATE_SUSPENDED, NULL, NULL, &si, &pi)) {
        printf("CreateProcess failed %lu\n", GetLastError());
        return 1;
    }
    CloseHandle(write_end);
    child_pid = pi.dwProcessId;
    child_tid = pi.dwThreadId;
    worker_tid = 0;
    printf("dwProcessId %s, dwThreadId %s\n", name(child_pid) , name(child_tid));
    ids("child process", pi.hProcess);
    ids("child thread", pi.hThread);
    h = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, child_tid);
    ids("child thread limited", h);
    query("child thread limited basic", h, 0, sizeof(TBI), 0);
    CloseHandle(h);
    h = OpenThread(THREAD_QUERY_INFORMATION, FALSE, child_tid);
    ids("child thread query", h);
    CloseHandle(h);
    h = OpenThread(SYNCHRONIZE, FALSE, child_tid);
    ids("child thread synchronize", h);
    query("child thread synchronize basic", h, 0, sizeof(TBI), 0);
    query("child thread synchronize start", h, 9, sizeof(ULONG_PTR), 0);
    CloseHandle(h);
    h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, child_pid);
    ids("child process limited", h);
    CloseHandle(h);
    h = OpenProcess(SYNCHRONIZE, FALSE, child_pid);
    ids("child process synchronize", h);
    CloseHandle(h);
    classes("child thread suspended", pi.hThread);
    query("child process basic", pi.hProcess, 0, sizeof(TBI), 0);
    process_basic("child process", pi.hProcess);

    h = CreateEventW(NULL, TRUE, FALSE, NULL);
    ids("event", h);
    query("event basic", h, 0, sizeof(TBI), 0);
    CloseHandle(h);
    h = CreateFileW(L"tid1327.data", GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    ids("file", h);
    query("file basic", h, 0, sizeof(TBI), 0);
    closed = h;
    CloseHandle(h);
    ids("closed", closed);
    query("closed basic", closed, 0, sizeof(TBI), 0);
    DeleteFileW(L"tid1327.data");

    ResumeThread(pi.hThread);
    WaitForSingleObject(pi.hProcess, INFINITE);
    while (got < sizeof out - 1 && ReadFile(read_end, out + got, (DWORD)(sizeof out - 1 - got), &n, NULL) && n)
        got += n;
    out[got] = 0;
    line = out;
    next = strchr(line, '\n');
    if (next) *next++ = 0;
    sscanf(line, "%lu %lu", &their_pid, &their_tid);
    printf("child: own ids == dwProcessId %s, == dwThreadId %s\n",
           their_pid == child_pid ? "yes" : "no", their_tid == child_tid ? "yes" : "no");
    for (line = next; line && *line; line = next) {
        next = strchr(line, '\n');
        if (next) *next++ = 0;
        n = (DWORD)strlen(line);
        if (n && line[n - 1] == '\r') line[n - 1] = 0;
        printf("child: %s\n", line);
    }

    ids("child process exited", pi.hProcess);
    ids("child thread exited", pi.hThread);
    query("child thread exited basic", pi.hThread, 0, sizeof(TBI), 0);
    query("child thread exited start", pi.hThread, 9, sizeof(ULONG_PTR), 0);
    query("child thread exited io pending", pi.hThread, 16, 4, 0);
    process_basic("child process exited", pi.hProcess);
    h = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, child_tid);
    printf("child thread reopened after exit: %s err %lu\n", h ? "handle" : "null", h ? 0 : GetLastError());
    if (h) CloseHandle(h);
    closed = pi.hThread;
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    ids("child thread closed", closed);
    return 0;
}
