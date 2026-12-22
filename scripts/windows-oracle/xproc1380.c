/* What access a handle has in another process, measured for #1380: one
 * DuplicateHandle put into a child (pushed), one the child duplicated out
 * of its parent (pulled), one the child inherited.
 *
 * Kinds: a paging-file section and a file's (PAGE_READWRITE, 64 KiB), a
 * manual-reset event made signalled, a mutex, a semaphore (count 1 of 10),
 * a handle to the parent process, one to a thread of the parent (asleep)
 * and a file opened for reading and writing. For each kind a fresh full
 * handle (the object's creator's; the process and thread a
 * DUPLICATE_SAME_ACCESS copy of the pseudo handles) and a reduced one (the
 * full one duplicated with the kind's small right R: FILE_MAP_READ,
 * SYNCHRONIZE, PROCESS_QUERY_LIMITED_INFORMATION,
 * THREAD_QUERY_LIMITED_INFORMATION, FILE_GENERIC_READ). One line per case:
 *
 *   KIND | MODE: parent ...; granted 0xMASK; ACTION ok|err N ...;
 *   up 0xMASK ACTION ...; same 0xMASK
 *
 * `parent` notes what the parent saw (DuplicateHandle's error, whether its
 * source handle is still open after DUPLICATE_CLOSE_SOURCE). The rest is
 * the child's: NtQueryObject's GrantedAccess of the handle it got, what
 * the handle lets it do, then the same for its own DuplicateHandle of it
 * with the kind's every right (`up`), and the granted access of its own
 * DUPLICATE_SAME_ACCESS copy (`same`).
 *
 * The child is this program again (`xproc1380.exe child KIND MODE PID`);
 * the handle value travels in xproc1380-h.txt, the child's line in
 * xproc1380-o.txt. GetLastError is set to 0 before each call.
 *
 * Round pull1429 (`xproc1380.exe pull1429`, #1429): only pulls, each kind
 * with the modes of `pulls`: the pseudo handles (GetCurrentProcess,
 * GetCurrentThread) duplicated out of the parent (whose process or thread
 * the copy is: `is self`, `is parent`, `is other`), the parent opened
 * without PROCESS_DUP_HANDLE, and a DUPLICATE_SAME_ACCESS pull with
 * DUPLICATE_CLOSE_SOURCE. (A handle the parent closed before the child
 * pulls it is not measurable so: CreateProcess's handles take its value.)
 *
 * Round pull1450 (`xproc1380.exe pull1450`, #1450): the parent pulls out of
 * a holder (`xproc1380.exe holder KIND MODE`: this program again) a fresh
 * event, mutex, semaphore, waitable timer or process handle the holder
 * made and never shared, the holder asleep (Sleep(INFINITE)), asleep and
 * suspended (SuspendThread on its only thread), or ended (it returns once
 * it wrote the value). One line per case:
 *
 *   KIND | MODE: dup ok; granted 0xMASK   or   KIND | MODE: dup err N
 *
 * cl /nologo /W3 /MT xproc1380.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef LONG (NTAPI *query_fn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
static query_fn query_object;
static FILE *out;

#define SIZE 0x10000

typedef struct { const char *name; DWORD reduced; DWORD all; } KIND;

static const KIND kinds[] = {
    {"section", FILE_MAP_READ, FILE_MAP_ALL_ACCESS},
    {"filesection", FILE_MAP_READ, FILE_MAP_ALL_ACCESS},
    {"event", SYNCHRONIZE, EVENT_ALL_ACCESS},
    {"mutex", SYNCHRONIZE, MUTEX_ALL_ACCESS},
    {"semaphore", SYNCHRONIZE, SEMAPHORE_ALL_ACCESS},
    {"process", PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_ALL_ACCESS},
    {"thread", THREAD_QUERY_LIMITED_INFORMATION, THREAD_ALL_ACCESS},
    {"file", FILE_GENERIC_READ, FILE_ALL_ACCESS},
};

static const char *modes[] = {
    "push reduced", "push same", "push same of reduced", "push zero", "push maximum",
    "push maximum of reduced", "push all of reduced", "push generic read", "push reduced close source",
    "push same of reduced close source", "push pseudo reduced",
    "pull reduced", "pull same", "pull same of reduced", "pull zero", "pull maximum", "pull all of reduced",
    "pull reduced close source",
    "inherit full", "inherit reduced", "inherit list reduced",
};

/* Round pull1429's modes. */
static const char *pulls[] = {
    "pull pseudo reduced", "pull pseudo same", "pull no dup right", "pull same close source",
};

static const KIND *kind_named(const char *name) {
    size_t i;
    for (i = 0; i < sizeof kinds / sizeof kinds[0]; i++)
        if (!strcmp(kinds[i].name, name)) return &kinds[i];
    return NULL;
}

static void granted(const char *label, HANDLE h) {
    ULONG info[16];
    ULONG got = 0;
    LONG s;
    memset(info, 0, sizeof info);
    s = query_object(h, 0, info, 56, &got);
    if (s == 0) fprintf(out, "%s 0x%08lX", label, info[1]);
    else fprintf(out, "%s ? 0x%08lX", label, (unsigned long)s);
}

static void result(const char *name, BOOL ok) {
    if (ok) fprintf(out, "; %s ok", name);
    else fprintf(out, "; %s err %lu", name, GetLastError());
}

static void wait(HANDLE h) {
    DWORD w;
    SetLastError(0);
    w = WaitForSingleObject(h, 0);
    if (w == WAIT_FAILED) fprintf(out, "; wait err %lu", GetLastError());
    else fprintf(out, "; wait 0x%lX", w);
}

/* What `h` lets the child do. */
static void actions(const char *kind, HANDLE h) {
    if (!strcmp(kind, "section") || !strcmp(kind, "filesection")) {
        static const DWORD views[] = {FILE_MAP_READ, FILE_MAP_WRITE, FILE_MAP_COPY};
        static const char *names[] = {"read", "write", "copy"};
        int i;
        for (i = 0; i < 3; i++) {
            void *view;
            SetLastError(0);
            view = MapViewOfFile(h, views[i], 0, 0, 0);
            result(names[i], view != NULL);
            if (view) UnmapViewOfFile(view);
        }
    } else if (!strcmp(kind, "event")) {
        wait(h);
        SetLastError(0);
        result("set", SetEvent(h));
    } else if (!strcmp(kind, "mutex")) {
        wait(h);
        SetLastError(0);
        result("release", ReleaseMutex(h));
    } else if (!strcmp(kind, "semaphore")) {
        LONG previous = -1;
        wait(h);
        SetLastError(0);
        result("release", ReleaseSemaphore(h, 1, &previous));
    } else if (!strcmp(kind, "process")) {
        DWORD code = 0;
        SetLastError(0);
        result("id", GetProcessId(h) != 0);
        SetLastError(0);
        result("exitcode", GetExitCodeProcess(h, &code));
        wait(h);
    } else if (!strcmp(kind, "thread")) {
        DWORD code = 0;
        SetLastError(0);
        result("id", GetThreadId(h) != 0);
        SetLastError(0);
        result("exitcode", GetExitCodeThread(h, &code));
        wait(h);
    } else if (!strcmp(kind, "file")) {
        char byte = 0;
        DWORD done = 0;
        SetFilePointer(h, 0, NULL, FILE_BEGIN);
        SetLastError(0);
        result("read", ReadFile(h, &byte, 1, &done, NULL));
        SetFilePointer(h, 0, NULL, FILE_BEGIN);
        SetLastError(0);
        result("write", WriteFile(h, "x", 1, &done, NULL));
    }
}

static HANDLE read_value(void) {
    unsigned long long v = 0;
    FILE *f = fopen("xproc1380-h.txt", "r");
    if (f) {
        if (fscanf(f, "%llx", &v) != 1) v = 0;
        fclose(f);
    }
    return (HANDLE)(ULONG_PTR)v;
}

static void write_value(HANDLE h) {
    FILE *f = fopen("xproc1380-h.txt", "w");
    fprintf(f, "%llx\n", (unsigned long long)(ULONG_PTR)h);
    fclose(f);
}

static int child(const char *kind_name, const char *mode, DWORD parent_id) {
    const KIND *kind = kind_named(kind_name);
    HANDLE value = read_value(), h = NULL, up = NULL, same = NULL;
    out = fopen("xproc1380-o.txt", "w");
    if (!kind || !out) return 2;
    if (!strncmp(mode, "pull", 4)) {
        BOOL pseudo = strstr(mode, "pseudo") != NULL;
        HANDLE parent = OpenProcess(strstr(mode, "no dup right") ? PROCESS_QUERY_LIMITED_INFORMATION : PROCESS_DUP_HANDLE, FALSE, parent_id);
        DWORD access = 0, options = 0;
        if (pseudo) value = !strcmp(kind->name, "process") ? GetCurrentProcess() : GetCurrentThread();
        if (strstr(mode, "pull reduced") || strstr(mode, "pseudo reduced")) access = kind->reduced;
        else if (strstr(mode, "same") || strstr(mode, "no dup right")) options = DUPLICATE_SAME_ACCESS;
        else if (strstr(mode, "maximum")) access = MAXIMUM_ALLOWED;
        else if (strstr(mode, "all of")) access = kind->all;
        if (strstr(mode, "close source")) options |= DUPLICATE_CLOSE_SOURCE;
        SetLastError(0);
        if (!parent) {
            fprintf(out, "child open parent err %lu\n", GetLastError());
            fclose(out);
            return 0;
        }
        if (!DuplicateHandle(parent, value, GetCurrentProcess(), &h, access, FALSE, options)) {
            fprintf(out, "child dup err %lu\n", GetLastError());
            fclose(out);
            return 0;
        }
        CloseHandle(parent);
        granted("granted", h);
        if (pseudo && !strcmp(kind->name, "process")) {
            DWORD id = GetProcessId(h);
            fprintf(out, "; is %s", id == GetCurrentProcessId() ? "self" : id == parent_id ? "parent" : "other");
        } else if (pseudo) {
            DWORD id = GetThreadId(h), owner = GetProcessIdOfThread(h);
            fprintf(out, "; is %s", id == GetCurrentThreadId() ? "self" : owner == parent_id ? "parent" : "other");
        }
    } else {
        h = value;
        granted("granted", h);
    }
    actions(kind->name, h);
    SetLastError(0);
    if (DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &up, kind->all, FALSE, 0)) {
        fprintf(out, "; ");
        granted("up", up);
        actions(kind->name, up);
        CloseHandle(up);
    } else {
        fprintf(out, "; up err %lu", GetLastError());
    }
    SetLastError(0);
    if (DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &same, 0, FALSE, DUPLICATE_SAME_ACCESS)) {
        fprintf(out, "; ");
        granted("same", same);
        CloseHandle(same);
    } else {
        fprintf(out, "; same err %lu", GetLastError());
    }
    fprintf(out, "\n");
    fclose(out);
    return 0;
}

static DWORD WINAPI sleeper(LPVOID unused) {
    (void)unused;
    Sleep(INFINITE);
    return 0;
}

static HANDLE file_handle;
static HANDLE sleeper_thread;

/* A fresh full handle to an object of `kind`. */
static HANDLE make(const char *kind) {
    HANDLE h = NULL;
    if (!strcmp(kind, "section")) {
        h = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, SIZE, NULL);
    } else if (!strcmp(kind, "filesection")) {
        h = CreateFileMappingW(file_handle, NULL, PAGE_READWRITE, 0, SIZE, NULL);
    } else if (!strcmp(kind, "event")) {
        h = CreateEventW(NULL, TRUE, TRUE, NULL);
    } else if (!strcmp(kind, "mutex")) {
        h = CreateMutexW(NULL, FALSE, NULL);
    } else if (!strcmp(kind, "semaphore")) {
        h = CreateSemaphoreW(NULL, 1, 10, NULL);
    } else if (!strcmp(kind, "process")) {
        DuplicateHandle(GetCurrentProcess(), GetCurrentProcess(), GetCurrentProcess(), &h, 0, FALSE, DUPLICATE_SAME_ACCESS);
    } else if (!strcmp(kind, "thread")) {
        DuplicateHandle(GetCurrentProcess(), sleeper_thread, GetCurrentProcess(), &h, 0, FALSE, DUPLICATE_SAME_ACCESS);
    } else if (!strcmp(kind, "file")) {
        h = CreateFileA("xproc1380-f.bin", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                        OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
        if (h == INVALID_HANDLE_VALUE) h = NULL;
    }
    return h;
}

static HANDLE reduce(HANDLE full, const KIND *kind, BOOL inherit) {
    HANDLE h = NULL;
    DuplicateHandle(GetCurrentProcess(), full, GetCurrentProcess(), &h, kind->reduced, inherit, 0);
    return h;
}

static void print_child_line(void) {
    char text[4096];
    FILE *f = fopen("xproc1380-o.txt", "r");
    if (!f) {
        printf("child wrote nothing\n");
        return;
    }
    if (fgets(text, sizeof text, f)) printf("%s", text);
    else printf("child wrote nothing\n");
    fclose(f);
}

static void run_case(const char *exe, const KIND *kind, const char *mode) {
    char command[MAX_PATH + 128];
    STARTUPINFOEXA si;
    PROCESS_INFORMATION pi;
    HANDLE full = make(kind->name), reduced = NULL, source = NULL, pushed = NULL;
    BOOL inherit = !strncmp(mode, "inherit", 7), list = strstr(mode, "list") != NULL;
    BOOL push = !strncmp(mode, "push", 4), close_source = strstr(mode, "close source") != NULL;
    LPPROC_THREAD_ATTRIBUTE_LIST attributes = NULL;
    SIZE_T attributes_size = 0;
    DWORD flags = 0;
    printf("%s | %s: parent", kind->name, mode);
    if (!full) {
        printf(" make err %lu\n", GetLastError());
        return;
    }
    DeleteFileA("xproc1380-o.txt");
    reduced = reduce(full, kind, inherit);
    if (inherit) {
        if (!strcmp(mode, "inherit full")) {
            SetHandleInformation(full, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            source = full;
        } else {
            source = reduced;
        }
        write_value(source);
    } else if (!push) {
        source = strstr(mode, "of reduced") ? reduced : full;
        write_value(source);
    }
    ZeroMemory(&si, sizeof si);
    si.StartupInfo.cb = sizeof si;
    if (list) {
        InitializeProcThreadAttributeList(NULL, 1, 0, &attributes_size);
        attributes = (LPPROC_THREAD_ATTRIBUTE_LIST)malloc(attributes_size);
        InitializeProcThreadAttributeList(attributes, 1, 0, &attributes_size);
        UpdateProcThreadAttribute(attributes, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &source, sizeof source, NULL, NULL);
        si.StartupInfo.cb = sizeof si;
        si.lpAttributeList = attributes;
        flags |= EXTENDED_STARTUPINFO_PRESENT;
    }
    _snprintf(command, sizeof command, "\"%s\" child %s \"%s\" %lu", exe, kind->name, mode, GetCurrentProcessId());
    if (!CreateProcessA(exe, command, NULL, NULL, inherit, flags | CREATE_SUSPENDED, NULL, NULL, &si.StartupInfo, &pi)) {
        printf(" spawn err %lu\n", GetLastError());
        return;
    }
    if (push) {
        DWORD access = 0, options = 0;
        HANDLE from = full;
        if (strstr(mode, "push reduced")) access = kind->reduced;
        else if (strstr(mode, "same")) options = DUPLICATE_SAME_ACCESS;
        else if (strstr(mode, "maximum")) access = MAXIMUM_ALLOWED;
        else if (strstr(mode, "all of")) access = kind->all;
        else if (strstr(mode, "generic read")) access = GENERIC_READ;
        else if (strstr(mode, "pseudo")) access = kind->reduced;
        if (strstr(mode, "of reduced")) from = reduced;
        if (strstr(mode, "pseudo")) {
            from = !strcmp(kind->name, "process") ? GetCurrentProcess() : !strcmp(kind->name, "thread") ? GetCurrentThread() : NULL;
        }
        if (close_source) options |= DUPLICATE_CLOSE_SOURCE;
        SetLastError(0);
        if (!from) {
            printf(" no pseudo handle");
        } else if (!DuplicateHandle(GetCurrentProcess(), from, pi.hProcess, &pushed, access, FALSE, options)) {
            printf(" dup err %lu", GetLastError());
        }
        write_value(pushed);
        source = from;
    }
    ResumeThread(pi.hThread);
    WaitForSingleObject(pi.hProcess, 30000);
    if (close_source) {
        DWORD flags_now = 0;
        SetLastError(0);
        if (GetHandleInformation(source, &flags_now)) printf(" source open");
        else printf(" source err %lu", GetLastError());
    }
    printf("; ");
    print_child_line();
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    if (attributes) {
        DeleteProcThreadAttributeList(attributes);
        free(attributes);
    }
    if (!(close_source && source == reduced)) CloseHandle(reduced);
    if (!(close_source && source == full)) CloseHandle(full);
}

/* Round pull1450's holder: makes a fresh object of `kind`, shares it with
 * no one, hands its value over (written whole: renamed into place), then
 * sleeps for good or, with MODE "exited", ends. */
static int holder(const char *kind, const char *mode) {
    HANDLE h = NULL;
    FILE *f;
    if (!strcmp(kind, "event")) h = CreateEventW(NULL, FALSE, FALSE, NULL);
    else if (!strcmp(kind, "mutex")) h = CreateMutexW(NULL, TRUE, NULL);
    else if (!strcmp(kind, "semaphore")) h = CreateSemaphoreW(NULL, 0, 10, NULL);
    else if (!strcmp(kind, "timer")) h = CreateWaitableTimerW(NULL, TRUE, NULL);
    else if (!strcmp(kind, "process")) DuplicateHandle(GetCurrentProcess(), GetCurrentProcess(), GetCurrentProcess(), &h, 0, FALSE, DUPLICATE_SAME_ACCESS);
    f = fopen("xproc1450-h.tmp", "w");
    if (!f) return 2;
    fprintf(f, "%llx\n", (unsigned long long)(ULONG_PTR)h);
    fclose(f);
    MoveFileExA("xproc1450-h.tmp", "xproc1380-h.txt", MOVEFILE_REPLACE_EXISTING);
    if (!strcmp(mode, "exited")) return 0;
    Sleep(INFINITE);
    return 0;
}

static void pull_case(const char *exe, const char *kind, const char *mode) {
    char command[MAX_PATH + 128];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    HANDLE value = NULL, h = NULL;
    int tries;
    printf("%s | pull from %s:", kind, mode);
    DeleteFileA("xproc1380-h.txt");
    ZeroMemory(&si, sizeof si);
    si.cb = sizeof si;
    _snprintf(command, sizeof command, "\"%s\" holder %s %s", exe, kind, mode);
    if (!CreateProcessA(exe, command, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        printf(" spawn err %lu\n", GetLastError());
        return;
    }
    for (tries = 0; tries < 200 && !value; tries++) {
        Sleep(50);
        value = read_value();
    }
    if (!value) {
        printf(" no value\n");
        TerminateProcess(pi.hProcess, 1);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        return;
    }
    if (!strcmp(mode, "exited")) {
        printf(" ended 0x%lX;", WaitForSingleObject(pi.hProcess, 10000));
    } else {
        /* (Asleep by now: it slept right after the value was in place.) */
        Sleep(200);
        if (!strcmp(mode, "suspended")) printf(" suspended %lu;", SuspendThread(pi.hThread));
    }
    SetLastError(0);
    if (DuplicateHandle(pi.hProcess, value, GetCurrentProcess(), &h, 0, FALSE, DUPLICATE_SAME_ACCESS)) {
        out = stdout;
        printf(" dup ok; ");
        granted("granted", h);
        printf("\n");
        CloseHandle(h);
    } else {
        printf(" dup err %lu\n", GetLastError());
    }
    TerminateProcess(pi.hProcess, 0);
    WaitForSingleObject(pi.hProcess, 10000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

int main(int argc, char **argv) {
    char exe[MAX_PATH];
    static char zeros[SIZE];
    DWORD written;
    size_t k, m;
    HANDLE file;
    query_object = (query_fn)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryObject");
    if (argc == 5 && !strcmp(argv[1], "child")) return child(argv[2], argv[3], strtoul(argv[4], NULL, 10));
    if (argc == 4 && !strcmp(argv[1], "holder")) return holder(argv[2], argv[3]);
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer size %u\n", (unsigned)sizeof(void *));
    GetModuleFileNameA(NULL, exe, MAX_PATH);
    if (argc == 2 && !strcmp(argv[1], "pull1450")) {
        static const char *held[] = {"event", "mutex", "semaphore", "timer", "process"};
        static const char *states[] = {"sleeping", "suspended", "exited"};
        for (k = 0; k < sizeof held / sizeof held[0]; k++)
            for (m = 0; m < sizeof states / sizeof states[0]; m++) pull_case(exe, held[k], states[m]);
        DeleteFileA("xproc1380-h.txt");
        return 0;
    }
    file = CreateFileA("xproc1380-f.bin", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                       CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    WriteFile(file, zeros, SIZE, &written, NULL);
    file_handle = file;
    sleeper_thread = CreateThread(NULL, 0, sleeper, NULL, 0, NULL);
    {
        BOOL round = argc == 2 && !strcmp(argv[1], "pull1429");
        const char **list = round ? pulls : modes;
        size_t count = round ? sizeof pulls / sizeof pulls[0] : sizeof modes / sizeof modes[0];
        for (k = 0; k < sizeof kinds / sizeof kinds[0]; k++)
            for (m = 0; m < count; m++) {
                if (strstr(list[m], "pseudo") && strcmp(kinds[k].name, "process") && strcmp(kinds[k].name, "thread")) continue;
                run_case(exe, &kinds[k], list[m]);
            }
    }
    CloseHandle(file);
    DeleteFileA("xproc1380-f.bin");
    DeleteFileA("xproc1380-h.txt");
    DeleteFileA("xproc1380-o.txt");
    return 0;
}
