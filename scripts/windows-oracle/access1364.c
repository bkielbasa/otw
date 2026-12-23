/* Which right each call on a process or thread handle needs when the
 * handle was put into another process, measured for #1364.
 *
 * The parent starts a victim (this program again, `access1364.exe victim`:
 * Sleep(INFINITE)), allocates a read-write page in it, and starts a child
 * (this program again, `access1364.exe child KIND MODE`) suspended. It puts
 * the victim's process handle (KIND process) or its main thread's handle
 * (KIND thread), the ones CreateProcess returned, into the child with a
 * mask (MODE `push 0xMASK`, DuplicateHandle into the child; `push same`,
 * DUPLICATE_SAME_ACCESS) or lets the child inherit a copy of that mask
 * (MODE `inherit 0xMASK`, bInheritHandles), writes the handle value and the
 * page's address to access1364-h.txt and lets the child go. The child
 * prints the handle's NtQueryObject GrantedAccess, then calls each API on
 * it (GetLastError set to 0 before each) and writes one line to
 * access1364-o.txt, which the parent prints:
 *
 *   KIND | MODE: granted 0xMASK; CALL VALUE err N; ...
 *
 * VALUE is the call's return value (a BOOL 1/0, a wait's or a count's
 * DWORD, a pointer as 1 for non-NULL), `err` its last error. The calls that
 * end the victim (TerminateProcess, TerminateThread) come last; each case
 * has a fresh victim.
 *
 * Round 2 (#1521): the same cases with KIND ntprocess / ntthread, the NTDLL
 * forms of those calls and VirtualFreeEx, printed `LABEL 0xSTATUS` (the
 * NTSTATUS; VirtualFreeEx as `name VALUE err N`). The victim has a second
 * page the parent allocated, for VirtualFreeEx.
 *
 * cl /nologo /W3 /MT access1364.c user32.lib */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef LONG (NTAPI *query_fn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
static query_fn query_object;
static FILE *out;

static const DWORD process_masks[] = {
    0, SYNCHRONIZE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
    PROCESS_VM_WRITE, PROCESS_VM_OPERATION, PROCESS_VM_WRITE | PROCESS_VM_OPERATION, PROCESS_SET_INFORMATION,
    PROCESS_SET_LIMITED_INFORMATION, PROCESS_TERMINATE, PROCESS_DUP_HANDLE, GENERIC_READ, GENERIC_WRITE,
    GENERIC_EXECUTE,
};
static const DWORD thread_masks[] = {
    0, SYNCHRONIZE, THREAD_QUERY_LIMITED_INFORMATION, THREAD_QUERY_INFORMATION, THREAD_SET_LIMITED_INFORMATION,
    THREAD_SET_INFORMATION, THREAD_SUSPEND_RESUME, THREAD_RESUME, THREAD_GET_CONTEXT, THREAD_SET_CONTEXT,
    THREAD_TERMINATE, GENERIC_READ, GENERIC_WRITE, GENERIC_EXECUTE,
};
static const DWORD inherit_masks[] = {SYNCHRONIZE, 0x1000, 0x800, 1, 2};

static void granted(HANDLE h) {
    ULONG info[16];
    ULONG got = 0;
    LONG s;
    memset(info, 0, sizeof info);
    s = query_object(h, 0, info, 56, &got);
    if (s == 0) fprintf(out, "granted 0x%08lX", info[1]);
    else fprintf(out, "granted ? 0x%08lX", (unsigned long)s);
}

static void show(const char *name, DWORD value) {
    fprintf(out, "; %s %lu err %lu", name, value, GetLastError());
}

#define CALL(name, expr) do { DWORD v_; SetLastError(0); v_ = (DWORD)(expr); show(name, v_); } while (0)

static void process_calls(HANDLE h, void *page) {
    DWORD code = 0, cls;
    FILETIME a, b, c, d;
    BOOL wow = FALSE;
    WCHAR path[MAX_PATH];
    DWORD length = MAX_PATH;
    char buffer[4] = {0};
    SIZE_T done = 0;
    MEMORY_BASIC_INFORMATION info;
    DWORD old = 0;
    void *alloc;
    CALL("wait", WaitForSingleObject(h, 0));
    CALL("waitmulti", WaitForMultipleObjects(1, &h, FALSE, 0));
    CALL("msgwait", MsgWaitForMultipleObjects(1, &h, FALSE, 0, QS_ALLINPUT));
    CALL("exitcode", GetExitCodeProcess(h, &code));
    CALL("id", GetProcessId(h) != 0);
    CALL("times", GetProcessTimes(h, &a, &b, &c, &d));
    SetLastError(0);
    cls = GetPriorityClass(h);
    show("getpriority", cls);
    CALL("setpriority", SetPriorityClass(h, NORMAL_PRIORITY_CLASS));
    CALL("wow64", IsWow64Process(h, &wow));
    CALL("imagename", QueryFullProcessImageNameW(h, 0, path, &length));
    CALL("read", ReadProcessMemory(h, page, buffer, 4, &done));
    CALL("write", WriteProcessMemory(h, page, "otw", 4, &done));
    CALL("query", VirtualQueryEx(h, page, &info, sizeof info) != 0);
    CALL("protect", VirtualProtectEx(h, page, 4096, PAGE_READWRITE, &old));
    SetLastError(0);
    alloc = VirtualAllocEx(h, NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    show("alloc", alloc != NULL);
    CALL("terminate", TerminateProcess(h, 7));
}

static void CALLBACK nothing(ULONG_PTR p) { (void)p; }

static void thread_calls(HANDLE h) {
    DWORD code = 0, count;
    FILETIME a, b, c, d;
    CONTEXT context;
    CALL("wait", WaitForSingleObject(h, 0));
    CALL("waitmulti", WaitForMultipleObjects(1, &h, FALSE, 0));
    CALL("msgwait", MsgWaitForMultipleObjects(1, &h, FALSE, 0, QS_ALLINPUT));
    CALL("exitcode", GetExitCodeThread(h, &code));
    CALL("id", GetThreadId(h) != 0);
    CALL("processid", GetProcessIdOfThread(h) != 0);
    CALL("times", GetThreadTimes(h, &a, &b, &c, &d));
    CALL("getpriority", GetThreadPriority(h));
    CALL("setpriority", SetThreadPriority(h, THREAD_PRIORITY_NORMAL));
    SetLastError(0);
    count = SuspendThread(h);
    show("suspend", count);
    CALL("resume", ResumeThread(h));
    memset(&context, 0, sizeof context);
    context.ContextFlags = CONTEXT_CONTROL;
    CALL("getcontext", GetThreadContext(h, &context));
    memset(&context, 0, sizeof context);
#ifdef _WIN64
    context.ContextFlags = CONTEXT_AMD64;
#else
    context.ContextFlags = CONTEXT_i386;
#endif
    CALL("setcontext", SetThreadContext(h, &context));
    CALL("apc", QueueUserAPC(nothing, h, 0));
    CALL("terminate", TerminateThread(h, 7));
}


/* Round 2 (#1521): the NTDLL calls. */
typedef LONG (NTAPI *nt2_t)(ULONG_PTR, ULONG_PTR);
typedef LONG (NTAPI *nt4_t)(ULONG_PTR, ULONG_PTR, ULONG_PTR, ULONG_PTR);
typedef LONG (NTAPI *nt5_t)(ULONG_PTR, ULONG_PTR, ULONG_PTR, ULONG_PTR, ULONG_PTR);
typedef LONG (NTAPI *nt6_t)(ULONG_PTR, ULONG_PTR, ULONG_PTR, ULONG_PTR, ULONG_PTR, ULONG_PTR);
typedef LONG (NTAPI *nt7_t)(ULONG_PTR, ULONG_PTR, ULONG_PTR, ULONG_PTR, ULONG_PTR, ULONG_PTR, ULONG_PTR);
#define U(x) ((ULONG_PTR)(x))
#define NT(label, n, name, ...) do { \
    void *f_ = (void *)GetProcAddress(GetModuleHandleA("ntdll.dll"), name); \
    if (!f_) fprintf(out, "; %s missing", label); \
    else fprintf(out, "; %s 0x%08lX", label, (unsigned long)((nt##n##_t)f_)(__VA_ARGS__)); \
} while (0)

static void nt_process_calls(HANDLE h, void *page, void *page2) {
    char buffer[64] = {0};
    SIZE_T done = 0, size;
    ULONG ret = 0, old = 0;
    MEMORY_BASIC_INFORMATION info;
    PVOID base;
    LONG other = 0;
    HANDLE copy = NULL;
    NT("read", 5, "NtReadVirtualMemory", U(h), U(page), U(buffer), 4, U(&done));
    NT("write", 5, "NtWriteVirtualMemory", U(h), U(page), U("otw"), 4, U(&done));
    NT("query", 6, "NtQueryVirtualMemory", U(h), U(page), 0, U(&info), sizeof info, U(&done));
    base = page; size = 4096;
    NT("protect", 5, "NtProtectVirtualMemory", U(h), U(&base), U(&size), PAGE_READWRITE, U(&old));
    base = NULL; size = 4096;
    NT("alloc", 6, "NtAllocateVirtualMemory", U(h), U(&base), 0, U(&size), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    NT("qipbasic", 5, "NtQueryInformationProcess", U(h), 0, U(buffer), 6 * sizeof(void *), U(&ret));
    NT("qiptimes", 5, "NtQueryInformationProcess", U(h), 4, U(buffer), 32, U(&ret));
    NT("qipwow64", 5, "NtQueryInformationProcess", U(h), 26, U(buffer), sizeof(void *), U(&ret));
    NT("qipimage", 5, "NtQueryInformationProcess", U(h), 27, U(buffer), 64, U(&ret));
    NT("dupfrom", 7, "NtDuplicateObject", U(h), 4, U(GetCurrentProcess()), U(&copy), 0, 0, 2);
    NT("dupto", 7, "NtDuplicateObject", U(GetCurrentProcess()), U(GetCurrentProcess()), U(h), U(&copy), 0, 0, 2);
    (void)other;
    base = page; size = 0;
    NT("free", 4, "NtFreeVirtualMemory", U(h), U(&base), U(&size), MEM_RELEASE);
    {
        DWORD v_;
        SetLastError(0);
        v_ = (DWORD)VirtualFreeEx(h, page2, 0, MEM_RELEASE);
        show("virtualfreeex", v_);
    }
    NT("terminate", 2, "NtTerminateProcess", U(h), 7);
}

static void nt_thread_calls(HANDLE h) {
    char buffer[64] = {0};
    ULONG ret = 0, previous = 0;
    LONG priority = 8;
    CONTEXT context;
    NT("suspend", 2, "NtSuspendThread", U(h), U(&previous));
    NT("resume", 2, "NtResumeThread", U(h), U(&previous));
    memset(&context, 0, sizeof context);
    context.ContextFlags = CONTEXT_CONTROL;
    NT("getcontext", 2, "NtGetContextThread", U(h), U(&context));
    memset(&context, 0, sizeof context);
#ifdef _WIN64
    context.ContextFlags = CONTEXT_AMD64;
#else
    context.ContextFlags = CONTEXT_i386;
#endif
    NT("setcontext", 2, "NtSetContextThread", U(h), U(&context));
    NT("apc", 5, "NtQueueApcThread", U(h), U(nothing), 0, 0, 0);
    NT("qitbasic", 5, "NtQueryInformationThread", U(h), 0, U(buffer), sizeof(void *) == 8 ? 48 : 28, U(&ret));
    NT("qittimes", 5, "NtQueryInformationThread", U(h), 1, U(buffer), 32, U(&ret));
    NT("qitquerystart", 5, "NtQueryInformationThread", U(h), 9, U(buffer), sizeof(void *), U(&ret));
    NT("sitpriority", 4, "NtSetInformationThread", U(h), 2, U(&priority), sizeof priority);
    NT("sitbase", 4, "NtSetInformationThread", U(h), 3, U(&priority), sizeof priority);
    NT("sithide", 4, "NtSetInformationThread", U(h), 17, 0, 0);
    NT("terminate", 2, "NtTerminateThread", U(h), 7);
}

static int child(const char *kind, const char *mode) {
    unsigned long long value = 0, page = 0, page2 = 0;
    FILE *f = fopen("access1364-h.txt", "r");
    HANDLE h;
    if (!f) return 2;
    if (fscanf(f, "%llx %llx %llx", &value, &page, &page2) < 2) value = 0;
    fclose(f);
    out = fopen("access1364-o.txt", "w");
    if (!out) return 2;
    h = (HANDLE)(ULONG_PTR)value;
    fprintf(out, "%s | %s: ", kind, mode);
    granted(h);
    if (!strcmp(kind, "process")) process_calls(h, (void *)(ULONG_PTR)page);
    else if (!strcmp(kind, "thread")) thread_calls(h);
    else if (!strcmp(kind, "ntprocess")) nt_process_calls(h, (void *)(ULONG_PTR)page, (void *)(ULONG_PTR)page2);
    else nt_thread_calls(h);
    fprintf(out, "\n");
    fclose(out);
    return 0;
}

static BOOL start(const char *self, const char *args, BOOL inherit, DWORD flags, PROCESS_INFORMATION *pi) {
    char line[MAX_PATH * 2];
    STARTUPINFOA si;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    sprintf(line, "\"%s\" %s", self, args);
    return CreateProcessA(self, line, NULL, NULL, inherit, flags, NULL, NULL, &si, pi);
}

static void one(const char *self, const char *kind, BOOL inherit, BOOL same, DWORD mask) {
    PROCESS_INFORMATION victim, kid;
    HANDLE source, put = NULL;
    char mode[64], args[128], text[4096];
    void *page, *page2;
    FILE *f;
    if (same) strcpy(mode, "push same");
    else sprintf(mode, "%s 0x%lX", inherit ? "inherit" : "push", mask);
    if (!start(self, "victim", FALSE, 0, &victim)) {
        printf("%s | %s: victim err %lu\n", kind, mode, GetLastError());
        return;
    }
    page = VirtualAllocEx(victim.hProcess, NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    page2 = VirtualAllocEx(victim.hProcess, NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    source = strstr(kind, "process") ? victim.hProcess : victim.hThread;
    if (inherit) DuplicateHandle(GetCurrentProcess(), source, GetCurrentProcess(), &put, mask, TRUE, 0);
    sprintf(args, "child %s \"%s\"", kind, mode);
    if (!start(self, args, inherit, CREATE_SUSPENDED, &kid)) {
        printf("%s | %s: child err %lu\n", kind, mode, GetLastError());
        TerminateProcess(victim.hProcess, 1);
        return;
    }
    if (!inherit && !DuplicateHandle(GetCurrentProcess(), source, kid.hProcess, &put, mask, FALSE, same ? DUPLICATE_SAME_ACCESS : 0)) {
        printf("%s | %s: dup err %lu\n", kind, mode, GetLastError());
        TerminateProcess(kid.hProcess, 1);
        TerminateProcess(victim.hProcess, 1);
        return;
    }
    f = fopen("access1364-h.txt", "w");
    fprintf(f, "%llx %llx %llx\n", (unsigned long long)(ULONG_PTR)put, (unsigned long long)(ULONG_PTR)page, (unsigned long long)(ULONG_PTR)page2);
    fclose(f);
    remove("access1364-o.txt");
    ResumeThread(kid.hThread);
    if (WaitForSingleObject(kid.hProcess, 20000) != WAIT_OBJECT_0) {
        printf("%s | %s: child hung\n", kind, mode);
        TerminateProcess(kid.hProcess, 1);
    } else if ((f = fopen("access1364-o.txt", "r")) != NULL) {
        while (fgets(text, sizeof text, f)) fputs(text, stdout);
        fclose(f);
    } else {
        printf("%s | %s: no output\n", kind, mode);
    }
    if (inherit) CloseHandle(put);
    TerminateProcess(victim.hProcess, 1);
    WaitForSingleObject(victim.hProcess, 5000);
    CloseHandle(victim.hProcess);
    CloseHandle(victim.hThread);
    CloseHandle(kid.hProcess);
    CloseHandle(kid.hThread);
}

int main(int argc, char **argv) {
    char self[MAX_PATH];
    size_t i;
    query_object = (query_fn)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryObject");
    if (argc >= 2 && !strcmp(argv[1], "victim")) {
        Sleep(INFINITE);
        return 0;
    }
    if (argc >= 4 && !strcmp(argv[1], "child")) return child(argv[2], argv[3]);
    GetModuleFileNameA(NULL, self, MAX_PATH);
    printf("pointer %u\n", (unsigned)sizeof(void *));
    for (i = 0; i < sizeof process_masks / sizeof process_masks[0]; i++) one(self, "process", FALSE, FALSE, process_masks[i]);
    one(self, "process", FALSE, TRUE, 0);
    for (i = 0; i < sizeof thread_masks / sizeof thread_masks[0]; i++) one(self, "thread", FALSE, FALSE, thread_masks[i]);
    one(self, "thread", FALSE, TRUE, 0);
    for (i = 0; i < sizeof inherit_masks / sizeof inherit_masks[0]; i++) {
        if (inherit_masks[i] != 0x800 && inherit_masks[i] != 2) one(self, "process", TRUE, FALSE, inherit_masks[i]);
        if (inherit_masks[i] != 0x1000) one(self, "thread", TRUE, FALSE, inherit_masks[i]);
    }
    /* Round 2 (#1521): the NTDLL calls. */
    for (i = 0; i < sizeof process_masks / sizeof process_masks[0]; i++) one(self, "ntprocess", FALSE, FALSE, process_masks[i]);
    one(self, "ntprocess", FALSE, TRUE, 0);
    for (i = 0; i < sizeof thread_masks / sizeof thread_masks[0]; i++) one(self, "ntthread", FALSE, FALSE, thread_masks[i]);
    one(self, "ntthread", FALSE, TRUE, 0);
    for (i = 0; i < sizeof inherit_masks / sizeof inherit_masks[0]; i++) {
        if (inherit_masks[i] != 0x800 && inherit_masks[i] != 2) one(self, "ntprocess", TRUE, FALSE, inherit_masks[i]);
        if (inherit_masks[i] != 0x1000) one(self, "ntthread", TRUE, FALSE, inherit_masks[i]);
    }
    return 0;
}
