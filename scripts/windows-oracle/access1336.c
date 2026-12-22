/* Which access right each query of a process or thread handle needs, and
 * what access a handle is granted, measured for #1336.
 *
 * A worker thread of the probe's own (made suspended) and the probe's own
 * process are opened with one right at a time (OpenThread, OpenProcess),
 * and handles are made by CreateThread, the pseudo handles and
 * DuplicateHandle (a mask, or DUPLICATE_SAME_ACCESS). For each handle one
 * line:
 *
 *   thread RIGHT: open ok (or open err N), granted 0xMASK (NtQueryObject's
 *   ObjectBasicInformation, `?` with its status when it fails);
 *   GetThreadId ret NAME err N; GetProcessIdOfThread ...; basic 0xSTATUS
 *   (NtQueryInformationThread class 0); start 0xSTATUS (9); pending
 *   0xSTATUS (16); GetExitCodeThread ret N err N; wait 0xRESULT err N
 *   (WaitForSingleObject, 0 ms)
 *
 *   process RIGHT: open ..., granted ...; GetProcessId ret NAME err N;
 *   basic 0xSTATUS (NtQueryInformationProcess class 0); GetExitCodeProcess
 *   ret N err N; wait 0xRESULT err N
 *
 * Ids are printed as names (`self.pid`, `worker.tid`, `0`, `other`). Each
 * GetLastError is set to 0 before the call.
 *
 * cl /nologo /W3 access1336.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef LONG NTSTATUS_;
typedef NTSTATUS_ (NTAPI *query_fn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
typedef DWORD (WINAPI *pid_of_thread_fn)(HANDLE);

static query_fn query_thread, query_process, query_object;
static pid_of_thread_fn pid_of_thread;
static DWORD worker_tid;

static const char *name(DWORD v) {
    if (v == 0) return "0";
    if (v == GetCurrentProcessId()) return "self.pid";
    if (v == worker_tid) return "worker.tid";
    return "other";
}

static DWORD WINAPI worker(LPVOID p) {
    (void)p;
    return 5;
}

static void granted(HANDLE h) {
    ULONG info[16];
    ULONG got = 0;
    NTSTATUS_ s;
    memset(info, 0, sizeof info);
    s = query_object(h, 0, info, 56, &got);
    if (s == 0) printf("granted 0x%08lX", info[1]);
    else printf("granted ? 0x%08lX", (unsigned long)s);
}

static void common_tail_thread(HANDLE h) {
    BYTE buffer[64];
    ULONG got;
    DWORD r, code;
    printf("; ");
    SetLastError(0);
    r = GetThreadId(h);
    printf("GetThreadId ret %s err %lu; ", name(r), GetLastError());
    SetLastError(0);
    r = pid_of_thread(h);
    printf("GetProcessIdOfThread ret %s err %lu; ", name(r), GetLastError());
    printf("basic 0x%08lX; ", (unsigned long)query_thread(h, 0, buffer, sizeof(void *) == 8 ? 48 : 28, &got));
    printf("start 0x%08lX; ", (unsigned long)query_thread(h, 9, buffer, sizeof(void *), &got));
    printf("pending 0x%08lX; ", (unsigned long)query_thread(h, 16, buffer, 4, &got));
    SetLastError(0);
    code = 0xDEAD;
    r = GetExitCodeThread(h, &code);
    printf("GetExitCodeThread ret %lu err %lu; ", r, GetLastError());
    SetLastError(0);
    r = WaitForSingleObject(h, 0);
    printf("wait 0x%lX err %lu\n", r, GetLastError());
}

static void common_tail_process(HANDLE h) {
    BYTE buffer[64];
    ULONG got;
    DWORD r, code;
    printf("; ");
    SetLastError(0);
    r = GetProcessId(h);
    printf("GetProcessId ret %s err %lu; ", name(r), GetLastError());
    printf("basic 0x%08lX; ", (unsigned long)query_process(h, 0, buffer, sizeof(void *) * 6, &got));
    SetLastError(0);
    code = 0xDEAD;
    r = GetExitCodeProcess(h, &code);
    printf("GetExitCodeProcess ret %lu err %lu; ", r, GetLastError());
    SetLastError(0);
    r = WaitForSingleObject(h, 0);
    printf("wait 0x%lX err %lu\n", r, GetLastError());
}

static void thread_line(const char *what, HANDLE h, DWORD open_error) {
    printf("thread %s: ", what);
    if (!h) {
        printf("open err %lu\n", open_error);
        return;
    }
    printf("open ok, ");
    granted(h);
    common_tail_thread(h);
}

static void process_line(const char *what, HANDLE h, DWORD open_error) {
    printf("process %s: ", what);
    if (!h) {
        printf("open err %lu\n", open_error);
        return;
    }
    printf("open ok, ");
    granted(h);
    common_tail_process(h);
}

typedef struct { const char *name; DWORD mask; } RIGHT;

static HANDLE dup(HANDLE from, DWORD access, DWORD options, DWORD *error) {
    HANDLE to = NULL;
    SetLastError(0);
    if (!DuplicateHandle(GetCurrentProcess(), from, GetCurrentProcess(), &to, access, FALSE, options)) {
        *error = GetLastError();
        return NULL;
    }
    *error = 0;
    return to;
}

int main(void) {
    static const RIGHT thread_rights[] = {
        {"none", 0},
        {"synchronize", SYNCHRONIZE},
        {"query limited", THREAD_QUERY_LIMITED_INFORMATION},
        {"query", THREAD_QUERY_INFORMATION},
        {"set information", THREAD_SET_INFORMATION},
        {"suspend resume", THREAD_SUSPEND_RESUME},
        {"read control", READ_CONTROL},
        {"generic read", GENERIC_READ},
        {"generic write", GENERIC_WRITE},
        {"generic execute", GENERIC_EXECUTE},
        {"generic all", GENERIC_ALL},
        {"maximum allowed", MAXIMUM_ALLOWED},
        {"all access", THREAD_ALL_ACCESS},
    };
    static const RIGHT process_rights[] = {
        {"none", 0},
        {"synchronize", SYNCHRONIZE},
        {"query limited", PROCESS_QUERY_LIMITED_INFORMATION},
        {"query", PROCESS_QUERY_INFORMATION},
        {"vm read", PROCESS_VM_READ},
        {"dup handle", PROCESS_DUP_HANDLE},
        {"terminate", PROCESS_TERMINATE},
        {"read control", READ_CONTROL},
        {"generic read", GENERIC_READ},
        {"generic write", GENERIC_WRITE},
        {"generic execute", GENERIC_EXECUTE},
        {"generic all", GENERIC_ALL},
        {"maximum allowed", MAXIMUM_ALLOWED},
        {"all access", PROCESS_ALL_ACCESS},
    };
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    HANDLE created, h, synch, limited;
    DWORD error;
    size_t i;
    query_thread = (query_fn)GetProcAddress(ntdll, "NtQueryInformationThread");
    query_process = (query_fn)GetProcAddress(ntdll, "NtQueryInformationProcess");
    query_object = (query_fn)GetProcAddress(ntdll, "NtQueryObject");
    pid_of_thread = (pid_of_thread_fn)GetProcAddress(GetModuleHandleA("kernel32.dll"), "GetProcessIdOfThread");
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer size %u\n", (unsigned)sizeof(void *));

    created = CreateThread(NULL, 0, worker, NULL, CREATE_SUSPENDED, &worker_tid);
    thread_line("created", created, 0);
    thread_line("current pseudo", GetCurrentThread(), 0);
    for (i = 0; i < sizeof thread_rights / sizeof thread_rights[0]; i++) {
        SetLastError(0);
        h = OpenThread(thread_rights[i].mask, FALSE, worker_tid);
        error = GetLastError();
        thread_line(thread_rights[i].name, h, error);
        if (h) CloseHandle(h);
    }
    synch = OpenThread(SYNCHRONIZE, FALSE, worker_tid);
    limited = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, worker_tid);
    h = dup(GetCurrentThread(), 0, DUPLICATE_SAME_ACCESS, &error);
    thread_line("dup current same", h, error);
    h = dup(GetCurrentThread(), 0, 0, &error);
    thread_line("dup current none", h, error);
    h = dup(GetCurrentThread(), SYNCHRONIZE, 0, &error);
    thread_line("dup current synchronize", h, error);
    h = dup(created, SYNCHRONIZE, 0, &error);
    thread_line("dup created synchronize", h, error);
    h = dup(created, 0, DUPLICATE_SAME_ACCESS, &error);
    thread_line("dup created same", h, error);
    h = dup(synch, 0, DUPLICATE_SAME_ACCESS, &error);
    thread_line("dup synchronize same", h, error);
    h = dup(synch, THREAD_QUERY_LIMITED_INFORMATION, 0, &error);
    thread_line("dup synchronize to query limited", h, error);
    h = dup(synch, MAXIMUM_ALLOWED, 0, &error);
    thread_line("dup synchronize to maximum allowed", h, error);
    h = dup(limited, 0, DUPLICATE_SAME_ACCESS, &error);
    thread_line("dup query limited same", h, error);
    h = dup(limited, GENERIC_READ, 0, &error);
    thread_line("dup query limited to generic read", h, error);

    process_line("current pseudo", GetCurrentProcess(), 0);
    for (i = 0; i < sizeof process_rights / sizeof process_rights[0]; i++) {
        SetLastError(0);
        h = OpenProcess(process_rights[i].mask, FALSE, GetCurrentProcessId());
        error = GetLastError();
        process_line(process_rights[i].name, h, error);
        if (h) CloseHandle(h);
    }
    synch = OpenProcess(SYNCHRONIZE, FALSE, GetCurrentProcessId());
    limited = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
    h = dup(GetCurrentProcess(), 0, DUPLICATE_SAME_ACCESS, &error);
    process_line("dup current same", h, error);
    h = dup(GetCurrentProcess(), 0, 0, &error);
    process_line("dup current none", h, error);
    h = dup(GetCurrentProcess(), SYNCHRONIZE, 0, &error);
    process_line("dup current synchronize", h, error);
    h = dup(synch, 0, DUPLICATE_SAME_ACCESS, &error);
    process_line("dup synchronize same", h, error);
    h = dup(synch, PROCESS_QUERY_LIMITED_INFORMATION, 0, &error);
    process_line("dup synchronize to query limited", h, error);
    h = dup(synch, MAXIMUM_ALLOWED, 0, &error);
    process_line("dup synchronize to maximum allowed", h, error);
    h = dup(limited, 0, DUPLICATE_SAME_ACCESS, &error);
    process_line("dup query limited same", h, error);
    h = dup(limited, GENERIC_READ, 0, &error);
    process_line("dup query limited to generic read", h, error);
    return 0;
}
