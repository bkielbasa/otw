/* What DuplicateHandle grants on a file mapping (section) made with an
 * empty DACL, a NULL DACL or the default security, measured for #2045.
 *
 * Chromium makes its shared memory this way (base::subtle::
 * PlatformSharedMemoryRegion::Create): CreateFileMapping of the paging
 * file, PAGE_READWRITE, no name, a security descriptor whose DACL is empty;
 * then a copy with FILE_MAP_READ | FILE_MAP_WRITE | SECTION_QUERY |
 * READ_CONTROL (the "rw" handle) and, for a read-only region, a copy of
 * that with FILE_MAP_READ | SECTION_QUERY (the "ro" handle). A process
 * taking a region checks that DuplicateHandle of the handle to
 * FILE_MAP_WRITE fails for a read-only one and works for a writable one.
 *
 * For each security (empty, null, default) and name (unnamed, named), one
 * line per handle made:
 *
 *   SECURITY NAME HANDLE: ok 0xGRANTED | err N
 *
 * (granted: NtQueryObject's ObjectBasicInformation), then for each of the
 * "rw" and "ro" handles one line per DuplicateHandle within the process:
 *
 *   SECURITY NAME dup SOURCE DESIRED: ok 0xGRANTED | err N
 *
 * and for a named mapping, OpenFileMapping's with each right. Then the
 * "ro" handle of each security goes to a child process, inherited
 * (bInheritHandles and PROC_THREAD_ATTRIBUTE_HANDLE_LIST) and put there
 * by DuplicateHandle with DUPLICATE_SAME_ACCESS; the child duplicates it
 * within itself with each right (lines `child SECURITY HOW dup ro
 * DESIRED: ...`). The parent's DuplicateHandle of "ro" into the child with
 * FILE_MAP_WRITE is `put SECURITY write: ...`.
 *
 * GetLastError is set to 0 before each call.
 *
 * cl /nologo /W3 /MT dacl2045.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#pragma comment(lib, "advapi32.lib")

typedef LONG (NTAPI *query_fn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
static query_fn query_object;

typedef struct { const char *name; DWORD mask; DWORD options; } RIGHT;

static const RIGHT rights[] = {
    {"write", FILE_MAP_WRITE, 0},
    {"read", FILE_MAP_READ, 0},
    {"read|write", FILE_MAP_READ | FILE_MAP_WRITE, 0},
    {"query", SECTION_QUERY, 0},
    {"read|query", FILE_MAP_READ | SECTION_QUERY, 0},
    {"execute", SECTION_MAP_EXECUTE, 0},
    {"extend", SECTION_EXTEND_SIZE, 0},
    {"read_control", READ_CONTROL, 0},
    {"write_dac", WRITE_DAC, 0},
    {"write_owner", WRITE_OWNER, 0},
    {"delete", DELETE, 0},
    {"synchronize", SYNCHRONIZE, 0},
    {"all", FILE_MAP_ALL_ACCESS, 0},
    {"generic read", GENERIC_READ, 0},
    {"generic write", GENERIC_WRITE, 0},
    {"generic all", GENERIC_ALL, 0},
    {"maximum allowed", MAXIMUM_ALLOWED, 0},
    {"none", 0, 0},
    {"same access", 0, DUPLICATE_SAME_ACCESS},
};
#define RIGHTS (sizeof(rights) / sizeof(rights[0]))

static const char *securities[] = {"empty", "null", "default"};

static DWORD granted(HANDLE h) {
    ULONG info[14] = {0};
    ULONG got = 0;
    if (query_object(h, 0, info, sizeof(info), &got) != 0)
        return 0xFFFFFFFF;
    return info[1];
}

static void show(const char *prefix, HANDLE h, BOOL ok) {
    if (ok && h)
        printf("%s: ok 0x%lx\n", prefix, granted(h));
    else
        printf("%s: err %lu\n", prefix, GetLastError());
}

static HANDLE dup(HANDLE source, const RIGHT *right, BOOL *ok) {
    HANDLE out = NULL;
    SetLastError(0);
    *ok = DuplicateHandle(GetCurrentProcess(), source, GetCurrentProcess(), &out, right->mask, FALSE, right->options);
    return out;
}

static void dups(const char *prefix, const char *source_name, HANDLE source) {
    char line[200];
    for (size_t i = 0; i < RIGHTS; i++) {
        BOOL ok;
        HANDLE copy = dup(source, &rights[i], &ok);
        snprintf(line, sizeof(line), "%s dup %s %s", prefix, source_name, rights[i].name);
        show(line, copy, ok);
        if (ok)
            CloseHandle(copy);
    }
}

/* The security attributes of `security` (0 empty DACL, 1 NULL DACL, 2
 * default), inheritable as asked. */
static SECURITY_ATTRIBUTES *attributes(int security, BOOL inherit) {
    static ACL dacl;
    static SECURITY_DESCRIPTOR sd;
    static SECURITY_ATTRIBUTES sa;
    InitializeAcl(&dacl, sizeof(dacl), ACL_REVISION);
    InitializeSecurityDescriptor(&sd, SECURITY_DESCRIPTOR_REVISION);
    SetSecurityDescriptorDacl(&sd, TRUE, security == 0 ? &dacl : NULL, FALSE);
    sa.nLength = sizeof(sa);
    sa.lpSecurityDescriptor = security == 2 ? NULL : &sd;
    sa.bInheritHandle = inherit;
    return &sa;
}

/* Chromium's "rw" and "ro" handles of a new mapping. */
static void make(int security, const wchar_t *name, const char *prefix, HANDLE *rw, HANDLE *ro, BOOL print) {
    char line[200];
    SetLastError(0);
    HANDLE h = CreateFileMappingW(INVALID_HANDLE_VALUE, attributes(security, FALSE), PAGE_READWRITE, 0, 0x10000, name);
    snprintf(line, sizeof(line), "%s create", prefix);
    if (print)
        show(line, h, h != NULL);
    RIGHT r1 = {"", FILE_MAP_READ | FILE_MAP_WRITE | SECTION_QUERY | READ_CONTROL, 0};
    RIGHT r2 = {"", FILE_MAP_READ | SECTION_QUERY, 0};
    BOOL ok;
    *rw = dup(h, &r1, &ok);
    snprintf(line, sizeof(line), "%s rw", prefix);
    if (print)
        show(line, *rw, ok);
    CloseHandle(h);
    *ro = dup(*rw, &r2, &ok);
    snprintf(line, sizeof(line), "%s ro", prefix);
    if (print)
        show(line, *ro, ok);
}

static int child(int argc, char **argv) {
    /* child SECURITY HOW HANDLE */
    if (argc < 5)
        return 2;
    char value[32] = {0};
    if (strcmp(argv[4], "stdin") == 0) {
        DWORD got = 0;
        ReadFile(GetStdHandle(STD_INPUT_HANDLE), value, sizeof(value) - 1, &got, NULL);
    } else {
        strncpy(value, argv[4], sizeof(value) - 1);
    }
    HANDLE ro = (HANDLE)(ULONG_PTR)strtoull(value, NULL, 16);
    char prefix[100];
    snprintf(prefix, sizeof(prefix), "child %s %s", argv[2], argv[3]);
    char line[200];
    snprintf(line, sizeof(line), "%s ro", prefix);
    show(line, ro, TRUE);
    dups(prefix, "ro", ro);
    return 0;
}

static void run_child(const char *self, int security, const char *how) {
    HANDLE rw, ro;
    make(security, NULL, "", &rw, &ro, FALSE);
    STARTUPINFOEXA si;
    PROCESS_INFORMATION pi;
    ZeroMemory(&si, sizeof(si));
    si.StartupInfo.cb = sizeof(si);
    SIZE_T size = 0;
    InitializeProcThreadAttributeList(NULL, 1, 0, &size);
    si.lpAttributeList = (LPPROC_THREAD_ATTRIBUTE_LIST)malloc(size);
    InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &size);
    HANDLE handles[1];
    char cmd[400];
    BOOL inherit = strcmp(how, "put") != 0;
    if (inherit) {
        SetHandleInformation(ro, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
        handles[0] = ro;
        UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles, sizeof(handles), NULL, NULL);
        snprintf(cmd, sizeof(cmd), "\"%s\" child %s %s %llx", self, securities[security], how, (unsigned long long)(ULONG_PTR)ro);
        fflush(stdout);
        if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, EXTENDED_STARTUPINFO_PRESENT, NULL, NULL, &si.StartupInfo, &pi)) {
            printf("child %s %s: CreateProcess err %lu\n", securities[security], how, GetLastError());
            return;
        }
    } else {
        /* The child reads the value of the handle put into it from its
         * standard input, a pipe it inherits. */
        HANDLE pipe_read, pipe_write;
        SECURITY_ATTRIBUTES psa = {sizeof(psa), NULL, TRUE};
        CreatePipe(&pipe_read, &pipe_write, &psa, 0);
        SetHandleInformation(pipe_write, HANDLE_FLAG_INHERIT, 0);
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = pipe_read;
        si.StartupInfo.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        si.StartupInfo.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        snprintf(cmd, sizeof(cmd), "\"%s\" child %s put stdin", self, securities[security]);
        fflush(stdout);
        if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si.StartupInfo, &pi)) {
            printf("child %s %s: CreateProcess err %lu\n", securities[security], how, GetLastError());
            return;
        }
        CloseHandle(pipe_read);
        HANDLE there = NULL;
        SetLastError(0);
        BOOL ok = DuplicateHandle(GetCurrentProcess(), ro, pi.hProcess, &there, FILE_MAP_WRITE, FALSE, 0);
        printf("put %s write: %s %lu\n", securities[security], ok ? "ok" : "err", ok ? 0 : GetLastError());
        if (ok)
            DuplicateHandle(pi.hProcess, there, NULL, NULL, 0, FALSE, DUPLICATE_CLOSE_SOURCE);
        there = NULL;
        DuplicateHandle(GetCurrentProcess(), ro, pi.hProcess, &there, 0, FALSE, DUPLICATE_SAME_ACCESS);
        char value[32];
        int n = snprintf(value, sizeof(value), "%llx\n", (unsigned long long)(ULONG_PTR)there);
        DWORD written;
        WriteFile(pipe_write, value, n, &written, NULL);
        CloseHandle(pipe_write);
    }
    WaitForSingleObject(pi.hProcess, 30000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    CloseHandle(rw);
    CloseHandle(ro);
}

int main(int argc, char **argv) {
    query_object = (query_fn)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryObject");
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 1 && strcmp(argv[1], "child") == 0)
        return child(argc, argv);
    printf("pointer %u\n", (unsigned)sizeof(void *));
    for (int security = 0; security < 3; security++) {
        for (int named = 0; named < 2; named++) {
            wchar_t name[64];
            swprintf(name, 64, L"dacl2045_%d_%lu", security, GetCurrentProcessId());
            char prefix[64];
            snprintf(prefix, sizeof(prefix), "%s %s", securities[security], named ? "named" : "unnamed");
            HANDLE rw, ro;
            make(security, named ? name : NULL, prefix, &rw, &ro, TRUE);
            dups(prefix, "rw", rw);
            dups(prefix, "ro", ro);
            if (named) {
                for (size_t i = 0; i < RIGHTS; i++) {
                    if (rights[i].options)
                        continue;
                    char line[200];
                    snprintf(line, sizeof(line), "%s open %s", prefix, rights[i].name);
                    SetLastError(0);
                    HANDLE h = OpenFileMappingW(rights[i].mask, FALSE, name);
                    show(line, h, h != NULL);
                    if (h)
                        CloseHandle(h);
                }
            }
            CloseHandle(rw);
            CloseHandle(ro);
        }
    }
    for (int security = 0; security < 3; security++) {
        run_child(argv[0], security, "inherited");
        run_child(argv[0], security, "put");
    }
    return 0;
}
